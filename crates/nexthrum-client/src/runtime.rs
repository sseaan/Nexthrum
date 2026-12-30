//! Serialized background runtime actor and event delivery.

use crate::credential::{self, CredentialStore, MemoryCredentialStore, PlatformVault};
use crate::paths;
use crate::transport::{self, NetworkPolicy};
use crate::{Command, Connection, Event};
use chrono::{Local, Utc};
use nexthrum_core::message_policy::local_minute_of_day;
use nexthrum_core::message_service::{
    clear_messages_snapshot, delete_message_snapshot, get_message_snapshot,
    mark_message_read_snapshot, receive_message, search_messages, MessageRepository,
};
use nexthrum_core::{AppSettings, GotifyApplication};
use nexthrum_gotify::GotifyEvent;
use nexthrum_storage::{SqliteMessageRepository, StoragePaths};
use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::{mpsc as tokio_mpsc, watch};

const COMMAND_CAPACITY: usize = 256;
const EVENT_CAPACITY: usize = 256;
const OUTBOUND_QUEUE_CAPACITY: usize = 256;
const INTERNAL_CAPACITY: usize = 256;
const GOTIFY_EVENT_CAPACITY: usize = 64;
const MAX_INBOUND_BATCH: usize = 128;
const INBOUND_BATCH_YIELDS: usize = 3;
const FLUSH_RETRY_DELAY: Duration = Duration::from_millis(25);
const CLEANUP_INTERVAL: Duration = Duration::from_secs(3600);

/// Startup configuration. Tests construct this directly to inject a fake
/// credential store and temporary paths.
pub(crate) struct Startup {
    pub(crate) paths: StoragePaths,
    pub(crate) vault: Arc<dyn CredentialStore>,
    pub(crate) network: NetworkPolicy,
}

impl Startup {
    pub(crate) fn platform() -> Result<Self, String> {
        Ok(Self {
            paths: paths::platform_storage_paths()?,
            vault: Arc::new(PlatformVault),
            network: NetworkPolicy::Platform,
        })
    }

    pub(crate) fn isolated(root: PathBuf) -> Result<Self, String> {
        Ok(Self {
            paths: paths::storage_paths_in(&root)?,
            vault: Arc::new(MemoryCredentialStore::new()),
            network: NetworkPolicy::Disabled,
        })
    }

    pub(crate) fn loopback(root: PathBuf) -> Result<Self, String> {
        Ok(Self {
            paths: paths::storage_paths_in(&root)?,
            vault: Arc::new(MemoryCredentialStore::new()),
            network: NetworkPolicy::Loopback127,
        })
    }
}

pub(crate) struct ClientHandle {
    commands: async_channel::Sender<Command>,
    shutdown: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl ClientHandle {
    pub(crate) fn send(&self, command: Command) -> Result<(), String> {
        self.commands
            .try_send(command)
            .map_err(|error| match error {
                async_channel::TrySendError::Full(_) => "Client command queue is full".to_string(),
                async_channel::TrySendError::Closed(_) => "Client runtime is stopped".to_string(),
            })
    }
}

impl Drop for ClientHandle {
    fn drop(&mut self) {
        // Never join the runtime thread from the UI thread: shutdown is
        // signalled and the thread exits on its own.
        let _ = self.shutdown.send(true);
        self.commands.close();
        let _ = self.thread.take();
    }
}

pub(crate) fn start(
    startup: Startup,
) -> Result<(ClientHandle, async_channel::Receiver<Event>), String> {
    let (command_tx, command_rx) = async_channel::bounded(COMMAND_CAPACITY);
    let (event_tx, event_rx) = async_channel::bounded(EVENT_CAPACITY);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let panic_event_tx = event_tx.clone();

    let thread = std::thread::Builder::new()
        .name("nexthrum-client".into())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                runtime_main(startup, command_rx, event_tx, shutdown_rx);
            }));
            if outcome.is_err() {
                log::error!("{RUNTIME_STOPPED}");
                let _ = panic_event_tx.try_send(Event::Error(RUNTIME_STOPPED.to_string()));
            }
        })
        .map_err(|error| format!("Failed to start the Nexthrum client thread: {error}"))?;

    Ok((
        ClientHandle {
            commands: command_tx,
            shutdown: shutdown_tx,
            thread: Some(thread),
        },
        event_rx,
    ))
}

fn runtime_main(
    startup: Startup,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    shutdown: watch::Receiver<bool>,
) {
    nexthrum_gotify::ensure_crypto_provider();
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = events.try_send(Event::Error(format!(
                "Failed to start the networking runtime: {error}"
            )));
            return;
        }
    };
    runtime.block_on(async move {
        let (internal_tx, internal_rx) = tokio_mpsc::channel(INTERNAL_CAPACITY);
        let actor = Actor::new(startup, Outbox::new(events), internal_tx, internal_rx);
        actor.run(commands, shutdown).await;
    });
}

const RUNTIME_STOPPED: &str = "The Nexthrum client runtime stopped unexpectedly";
const CONNECTION_STOPPED: &str = "The Gotify client stopped unexpectedly";

#[derive(Clone, Copy, PartialEq, Eq)]
enum EventKind {
    Loaded,
    Saved,
    SaveFailed,
    Snapshot,
    Search,
    SearchFailed,
    Applications,
    Connection,
    Notify,
    Tested,
    Error,
}

impl EventKind {
    fn of(event: &Event) -> Self {
        match event {
            Event::Loaded(_) => Self::Loaded,
            Event::Saved(_) => Self::Saved,
            Event::SaveFailed(_) => Self::SaveFailed,
            Event::Snapshot(_) => Self::Snapshot,
            Event::Search { .. } => Self::Search,
            Event::SearchFailed(_) => Self::SearchFailed,
            Event::Applications(_) => Self::Applications,
            Event::Connection(..) => Self::Connection,
            Event::Notify(_) => Self::Notify,
            Event::Tested(_) => Self::Tested,
            Event::Error(_) => Self::Error,
        }
    }

    fn coalescible(self) -> bool {
        matches!(
            self,
            Self::Snapshot | Self::Search | Self::Applications | Self::Connection
        )
    }
}

/// Bounded outbox between the single-threaded actor and the UI receiver.
///
/// State-like events (snapshots, searches, applications, connection changes)
/// are coalesced to their latest value instead of accumulating. One-shot events
/// are capped and the oldest notification is dropped first if the UI stalls, so
/// memory stays bounded and the runtime never blocks on a slow consumer.
struct Outbox {
    sender: async_channel::Sender<Event>,
    queue: VecDeque<Event>,
    closed: bool,
}

impl Outbox {
    fn new(sender: async_channel::Sender<Event>) -> Self {
        Self {
            sender,
            queue: VecDeque::new(),
            closed: false,
        }
    }

    fn push(&mut self, event: Event) {
        if self.closed {
            return;
        }
        let kind = EventKind::of(&event);
        if kind.coalescible() {
            self.queue
                .retain(|existing| EventKind::of(existing) != kind);
        }
        self.queue.push_back(event);
        while self.queue.len() > OUTBOUND_QUEUE_CAPACITY {
            if let Some(position) = self
                .queue
                .iter()
                .position(|queued| matches!(queued, Event::Notify(_)))
            {
                self.queue.remove(position);
            } else {
                self.queue.pop_front();
            }
        }
    }

    fn flush(&mut self) {
        if self.closed {
            return;
        }
        while let Some(event) = self.queue.pop_front() {
            match self.sender.try_send(event) {
                Ok(()) => {}
                Err(async_channel::TrySendError::Full(event)) => {
                    self.queue.push_front(event);
                    break;
                }
                Err(async_channel::TrySendError::Closed(_)) => {
                    self.closed = true;
                    self.queue.clear();
                    break;
                }
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

enum Internal {
    Gotify {
        connection_id: u64,
        event: GotifyEvent,
    },
    ConnectionEnded {
        connection_id: u64,
    },
    Applications {
        connection_id: u64,
        result: Result<Vec<GotifyApplication>, String>,
    },
    Tested {
        generation: u64,
        result: Result<String, String>,
    },
    RemoteClear {
        result: Result<(), String>,
    },
    Cleanup,
}

struct ActiveConnection {
    id: u64,
    shutdown: watch::Sender<bool>,
    abort: tokio::task::AbortHandle,
}

struct Actor {
    paths: StoragePaths,
    vault: Arc<dyn CredentialStore>,
    network: NetworkPolicy,
    repository: SqliteMessageRepository,
    settings: AppSettings,
    outbox: Outbox,
    internal_tx: tokio_mpsc::Sender<Internal>,
    internal_rx: tokio_mpsc::Receiver<Internal>,
    active_connection: Option<ActiveConnection>,
    next_connection_id: u64,
    applications_loaded_for: Option<u64>,
    applications_in_flight_for: Option<u64>,
    active_search: Option<String>,
    search_generation: u64,
    test_generation: u64,
}

impl Actor {
    fn new(
        startup: Startup,
        outbox: Outbox,
        internal_tx: tokio_mpsc::Sender<Internal>,
        internal_rx: tokio_mpsc::Receiver<Internal>,
    ) -> Self {
        let repository = SqliteMessageRepository {
            paths: startup.paths.clone(),
        };
        Self {
            paths: startup.paths,
            vault: startup.vault,
            network: startup.network,
            repository,
            settings: AppSettings::default(),
            outbox,
            internal_tx,
            internal_rx,
            active_connection: None,
            next_connection_id: 1,
            applications_loaded_for: None,
            applications_in_flight_for: None,
            active_search: None,
            search_generation: 0,
            test_generation: 0,
        }
    }

    async fn run(
        mut self,
        commands: async_channel::Receiver<Command>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        self.initialize();
        let cleanup_tx = self.internal_tx.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(CLEANUP_INTERVAL);
            interval.tick().await;
            loop {
                interval.tick().await;
                if cleanup_tx.send(Internal::Cleanup).await.is_err() {
                    break;
                }
            }
        });

        loop {
            self.outbox.flush();
            if self.outbox.closed || self.outbox.sender.is_closed() || *shutdown.borrow() {
                break;
            }
            let pending_outbox = !self.outbox.is_empty();
            tokio::select! {
                command = commands.recv() => {
                    match command {
                        Ok(command) => {
                            if !self.handle_command(command) {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                internal = self.internal_rx.recv() => {
                    match internal {
                        Some(internal) => self.handle_internal_batch(internal).await,
                        None => break,
                    }
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                _ = flush_delay(pending_outbox) => {}
            }
        }

        self.stop_connection();
        if !self.outbox.closed && !self.outbox.sender.is_closed() {
            self.outbox.flush();
        }
    }

    fn initialize(&mut self) {
        let outcome = credential::load_settings_with(&self.paths, self.vault.as_ref());
        self.settings = outcome.settings;
        self.outbox.push(Event::Loaded(self.settings.clone()));
        if let Some(error) = outcome.credential_error {
            let message = self.sanitize(
                &format!("Could not read the stored Gotify token: {error}"),
                None,
            );
            self.outbox.push(Event::Error(message));
        }

        if let Err(error) = self.repository.cleanup_expired(&self.settings) {
            let message =
                self.sanitize(&format!("Failed to clean expired messages: {error}"), None);
            self.outbox.push(Event::Error(message));
        }
        match get_message_snapshot(&self.repository) {
            Ok(snapshot) => self.outbox.push(Event::Snapshot(snapshot)),
            Err(error) => {
                let message = self.sanitize(&format!("Failed to load messages: {error}"), None);
                self.outbox.push(Event::Error(message));
            }
        }

        if self.is_configured() {
            self.start_connection();
        } else {
            self.emit_connection(Connection::Disconnected, None);
        }
        self.outbox.flush();
    }

    fn handle_command(&mut self, command: Command) -> bool {
        match command {
            Command::Save(settings) => self.handle_save(settings),
            Command::Test(settings) => self.handle_test(settings),
            Command::Reconnect => self.handle_reconnect(),
            Command::Disconnect => self.handle_disconnect(),
            Command::Search(query) => self.handle_search(query),
            Command::MarkRead(id) => self.handle_mark_read(id),
            Command::Delete(id) => self.handle_delete(id),
            Command::Clear { remote } => self.handle_clear(remote),
            Command::Shutdown => {
                self.stop_connection();
                if !self.outbox.sender.is_closed() {
                    self.outbox.flush();
                }
                return false;
            }
        }
        true
    }

    fn handle_save(&mut self, settings: AppSettings) {
        let old_token = self.settings.client_token.clone();
        let new_token = settings.client_token.clone();
        match credential::save_settings_with(&self.paths, self.vault.as_ref(), &settings) {
            Ok(()) => {
                let url_changed = self.settings.server_url != settings.server_url;
                let token_changed = self.settings.client_token != settings.client_token;
                self.settings = settings.clone();
                self.outbox.push(Event::Saved(settings));
                if url_changed || token_changed {
                    self.outbox.push(Event::Applications(Vec::new()));
                }
                self.stop_connection();
                if self.is_configured() {
                    self.start_connection();
                } else {
                    self.emit_connection(Connection::Disconnected, None);
                }
            }
            Err(error) => {
                let raw = credential::redact_urls(&format!("Failed to save settings: {error}"));
                let sanitized = credential::redact_secret(
                    &credential::redact_secret(&raw, &old_token),
                    &new_token,
                );
                self.outbox.push(Event::SaveFailed(sanitized));
            }
        }
    }

    fn handle_test(&mut self, settings: AppSettings) {
        self.test_generation = self.test_generation.wrapping_add(1);
        let generation = self.test_generation;
        let url = settings.server_url.trim().to_string();
        let token = settings.client_token;
        if url.is_empty() || token.trim().is_empty() {
            self.outbox.push(Event::Tested(Err(
                "Server URL and client token are required".to_string(),
            )));
            return;
        }
        if let Err(error) = self.network.validate_server_url(&url) {
            let sanitized = self.sanitize(&error, Some(&token));
            self.outbox.push(Event::Tested(Err(sanitized)));
            return;
        }
        let network = self.network;
        let internal_tx = self.internal_tx.clone();
        let token_for_task = token.clone();
        tokio::spawn(async move {
            let result = transport::test_connection(network, &url, &token).await;
            let result = result.map_err(|error| credential::redact_secret(&error, &token_for_task));
            let _ = internal_tx
                .send(Internal::Tested { generation, result })
                .await;
        });
    }

    fn handle_reconnect(&mut self) {
        self.stop_connection();
        if !self.is_configured() {
            self.emit_error("Server URL and client token must be configured".to_string());
            self.emit_connection(Connection::Disconnected, None);
            return;
        }
        self.start_connection();
    }

    fn handle_disconnect(&mut self) {
        self.stop_connection();
        self.emit_connection(Connection::Disconnected, None);
    }

    fn handle_search(&mut self, query: String) {
        self.search_generation = self.search_generation.wrapping_add(1);
        let generation = self.search_generation;
        if query.trim().is_empty() {
            self.active_search = None;
        } else {
            self.active_search = Some(query.clone());
        }
        match search_messages(&self.repository, &query) {
            Ok(snapshot) => {
                if generation == self.search_generation {
                    self.outbox.push(Event::Search { query, snapshot });
                }
            }
            Err(error) => {
                if generation == self.search_generation {
                    let message =
                        self.sanitize(&format!("Failed to search messages: {error}"), None);
                    self.outbox.push(Event::SearchFailed(message));
                }
            }
        }
    }

    fn handle_mark_read(&mut self, message_id: i64) {
        match mark_message_read_snapshot(&mut self.repository, message_id) {
            Ok(snapshot) => {
                self.outbox.push(Event::Snapshot(snapshot));
                self.refresh_active_search();
            }
            Err(error) => self.emit_error(format!("Failed to mark message as read: {error}")),
        }
    }

    fn handle_delete(&mut self, message_id: i64) {
        match delete_message_snapshot(&mut self.repository, message_id) {
            Ok(snapshot) => {
                self.outbox.push(Event::Snapshot(snapshot));
                self.refresh_active_search();
            }
            Err(error) => self.emit_error(format!("Failed to delete message: {error}")),
        }
    }

    fn handle_clear(&mut self, remote: bool) {
        if !remote {
            self.clear_local();
            return;
        }
        if !self.is_configured() {
            self.emit_error(
                "Gotify server is not configured; cannot delete server messages".to_string(),
            );
            return;
        }
        let url = self.settings.server_url.trim().to_string();
        if let Err(error) = self.network.validate_server_url(&url) {
            self.emit_error(format!("Gotify server deletion failed: {error}"));
            return;
        }
        let token = self.settings.client_token.clone();
        let network = self.network;
        let internal_tx = self.internal_tx.clone();
        let token_for_task = token.clone();
        tokio::spawn(async move {
            let result = transport::delete_all_messages(network, &url, &token).await;
            let result = result.map_err(|error| credential::redact_secret(&error, &token_for_task));
            let _ = internal_tx.send(Internal::RemoteClear { result }).await;
        });
    }

    fn clear_local(&mut self) {
        match clear_messages_snapshot(&mut self.repository) {
            Ok(snapshot) => {
                self.outbox.push(Event::Snapshot(snapshot));
                self.refresh_active_search();
            }
            Err(error) => self.emit_error(format!("Failed to clear local messages: {error}")),
        }
    }

    async fn handle_internal_batch(&mut self, first: Internal) {
        match first {
            Internal::Gotify {
                connection_id,
                event: GotifyEvent::Message(message),
            } if self.is_active_connection(connection_id) => {
                let mut messages = vec![message];
                let mut deferred = None;
                // Let the network tasks make progress and queue the rest of a
                // burst before refreshing the authoritative snapshot once.
                for _ in 0..INBOUND_BATCH_YIELDS {
                    if messages.len() >= MAX_INBOUND_BATCH {
                        break;
                    }
                    tokio::task::yield_now().await;
                    loop {
                        if messages.len() >= MAX_INBOUND_BATCH {
                            break;
                        }
                        match self.internal_rx.try_recv() {
                            Ok(Internal::Gotify {
                                connection_id: next_id,
                                event: GotifyEvent::Message(next_message),
                            }) if next_id == connection_id => messages.push(next_message),
                            Ok(other) => {
                                deferred = Some(other);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    if deferred.is_some() || messages.len() >= MAX_INBOUND_BATCH {
                        break;
                    }
                }
                self.process_incoming_batch(messages);
                if let Some(other) = deferred {
                    self.handle_internal(other);
                }
            }
            other => self.handle_internal(other),
        }
    }

    fn handle_internal(&mut self, internal: Internal) {
        match internal {
            Internal::Gotify {
                connection_id,
                event,
            } => {
                if !self.is_active_connection(connection_id) {
                    return;
                }
                match event {
                    GotifyEvent::Connecting => {
                        self.emit_connection(Connection::Connecting, None);
                    }
                    GotifyEvent::Connected => {
                        self.emit_connection(Connection::Connected, None);
                        self.maybe_fetch_applications(connection_id);
                    }
                    GotifyEvent::Disconnected { reason } => {
                        self.emit_connection(Connection::Disconnected, reason);
                    }
                    GotifyEvent::Message(message) => {
                        self.process_incoming_batch(vec![message]);
                    }
                }
            }
            Internal::ConnectionEnded { connection_id } => {
                if self.active_connection.as_ref().map(|active| active.id) == Some(connection_id) {
                    self.active_connection = None;
                    self.applications_in_flight_for = None;
                }
            }
            Internal::Applications {
                connection_id,
                result,
            } => {
                if self.applications_in_flight_for == Some(connection_id) {
                    self.applications_in_flight_for = None;
                }
                if !self.is_active_connection(connection_id) {
                    return;
                }
                match result {
                    Ok(applications) => {
                        self.applications_loaded_for = Some(connection_id);
                        self.outbox.push(Event::Applications(applications));
                    }
                    Err(error) => {
                        let message = self.sanitize(
                            &format!("Could not resolve Gotify application names: {error}"),
                            None,
                        );
                        log::warn!("{message}");
                    }
                }
            }
            Internal::Tested { generation, result } => {
                if generation == self.test_generation {
                    let result = result.map_err(|error| self.sanitize(&error, None));
                    self.outbox.push(Event::Tested(result));
                }
            }
            Internal::RemoteClear { result } => match result {
                Ok(()) => self.clear_local(),
                Err(error) => {
                    self.emit_error(format!("Gotify server deletion failed: {error}"));
                }
            },
            Internal::Cleanup => self.handle_cleanup(),
        }
    }

    fn handle_cleanup(&mut self) {
        let before = get_message_snapshot(&self.repository).ok();
        if let Err(error) = self.repository.cleanup_expired(&self.settings) {
            self.emit_error(format!("Failed to clean expired messages: {error}"));
            return;
        }
        match get_message_snapshot(&self.repository) {
            Ok(after) => {
                if before.as_ref() != Some(&after) {
                    self.outbox.push(Event::Snapshot(after));
                    self.refresh_active_search();
                }
            }
            Err(error) => self.emit_error(format!("Failed to load messages: {error}")),
        }
    }

    fn process_incoming_batch(&mut self, messages: Vec<nexthrum_core::GotifyMessage>) {
        let mut any_saved = false;
        for message in messages {
            let received_at = Utc::now();
            let minute = local_minute_of_day(Local::now());
            match receive_message(
                &mut self.repository,
                &self.settings,
                message,
                received_at,
                minute,
            ) {
                Ok(result) => {
                    any_saved = true;
                    if result.should_notify {
                        self.outbox.push(Event::Notify(result.message));
                    }
                }
                Err(error) => {
                    self.emit_error(format!(
                        "Failed to process incoming Gotify message: {error}"
                    ));
                }
            }
        }
        if any_saved {
            self.refresh_snapshot();
        }
    }

    fn refresh_snapshot(&mut self) {
        match get_message_snapshot(&self.repository) {
            Ok(snapshot) => {
                self.outbox.push(Event::Snapshot(snapshot));
                self.refresh_active_search();
            }
            Err(error) => self.emit_error(format!("Failed to load messages: {error}")),
        }
    }

    fn refresh_active_search(&mut self) {
        let Some(query) = self.active_search.clone() else {
            return;
        };
        let generation = self.search_generation;
        match search_messages(&self.repository, &query) {
            Ok(snapshot) => {
                if generation == self.search_generation {
                    self.outbox.push(Event::Search { query, snapshot });
                }
            }
            Err(error) => {
                if generation == self.search_generation {
                    let message =
                        self.sanitize(&format!("Failed to search messages: {error}"), None);
                    self.outbox.push(Event::SearchFailed(message));
                }
            }
        }
    }

    fn is_configured(&self) -> bool {
        !self.settings.server_url.trim().is_empty() && !self.settings.client_token.trim().is_empty()
    }

    fn is_active_connection(&self, connection_id: u64) -> bool {
        self.active_connection
            .as_ref()
            .is_some_and(|active| active.id == connection_id)
    }

    fn start_connection(&mut self) {
        let url = self.settings.server_url.trim().to_string();
        let token = self.settings.client_token.clone();
        if url.is_empty() || token.trim().is_empty() {
            self.emit_connection(Connection::Disconnected, None);
            return;
        }
        if let Err(reason) = self.network.validate_server_url(&url) {
            self.emit_connection(Connection::Disconnected, Some(reason));
            return;
        }

        let connection_id = self.next_connection_id;
        self.next_connection_id = self.next_connection_id.wrapping_add(1);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let forwarder_tx = self.internal_tx.clone();
        let wrapper = tokio::spawn(async move {
            connection_forwarder(connection_id, url, token, forwarder_tx, shutdown_rx).await;
        });
        let abort = wrapper.abort_handle();
        let monitor_tx = self.internal_tx.clone();
        let monitor_shutdown = shutdown_tx.subscribe();
        tokio::spawn(async move {
            let outcome = wrapper.await;
            if *monitor_shutdown.borrow() {
                return;
            }
            if let Err(error) = outcome {
                if error.is_panic() {
                    log::error!("{CONNECTION_STOPPED}");
                    let _ = monitor_tx
                        .send(Internal::Gotify {
                            connection_id,
                            event: GotifyEvent::Disconnected {
                                reason: Some(CONNECTION_STOPPED.to_string()),
                            },
                        })
                        .await;
                }
            }
            let _ = monitor_tx
                .send(Internal::ConnectionEnded { connection_id })
                .await;
        });

        self.active_connection = Some(ActiveConnection {
            id: connection_id,
            shutdown: shutdown_tx,
            abort,
        });
        self.applications_loaded_for = None;
        self.applications_in_flight_for = None;
    }

    fn stop_connection(&mut self) {
        if let Some(active) = self.active_connection.take() {
            let _ = active.shutdown.send(true);
            active.abort.abort();
        }
        self.applications_in_flight_for = None;
    }

    fn maybe_fetch_applications(&mut self, connection_id: u64) {
        if self.applications_in_flight_for == Some(connection_id)
            || self.applications_loaded_for == Some(connection_id)
            || !self.is_configured()
        {
            return;
        }
        let url = self.settings.server_url.trim().to_string();
        if self.network.validate_server_url(&url).is_err() {
            log::debug!("Skipping Gotify application lookup: network policy rejected the request");
            return;
        }
        let token = self.settings.client_token.clone();
        let network = self.network;
        let internal_tx = self.internal_tx.clone();
        let token_for_task = token.clone();
        self.applications_in_flight_for = Some(connection_id);
        tokio::spawn(async move {
            let result = transport::list_applications(network, &url, &token).await;
            let result = result.map_err(|error| credential::redact_secret(&error, &token_for_task));
            let _ = internal_tx
                .send(Internal::Applications {
                    connection_id,
                    result,
                })
                .await;
        });
    }

    fn emit_connection(&mut self, connection: Connection, reason: Option<String>) {
        let reason = reason.map(|reason| self.sanitize(&reason, None));
        self.outbox.push(Event::Connection(connection, reason));
    }

    fn emit_error(&mut self, message: String) {
        let message = self.sanitize(&message, None);
        self.outbox.push(Event::Error(message));
    }

    fn sanitize(&self, message: &str, extra_secret: Option<&str>) -> String {
        let mut sanitized = credential::redact_urls(message);
        sanitized = credential::redact_secret(&sanitized, &self.settings.client_token);
        if let Some(secret) = extra_secret {
            sanitized = credential::redact_secret(&sanitized, secret);
        }
        sanitized
    }
}

async fn connection_forwarder(
    connection_id: u64,
    server_url: String,
    client_token: String,
    internal_tx: tokio_mpsc::Sender<Internal>,
    shutdown_rx: watch::Receiver<bool>,
) {
    let (gotify_tx, mut gotify_rx) = tokio_mpsc::channel::<GotifyEvent>(GOTIFY_EVENT_CAPACITY);
    let client =
        nexthrum_gotify::run_websocket_client(server_url, client_token, gotify_tx, shutdown_rx);
    tokio::pin!(client);

    loop {
        tokio::select! {
            event = gotify_rx.recv() => match event {
                Some(event) => {
                    if internal_tx
                        .send(Internal::Gotify { connection_id, event })
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                None => {
                    let _ = (&mut client).await;
                    return;
                }
            },
            _ = &mut client => {
                while let Ok(event) = gotify_rx.try_recv() {
                    if internal_tx
                        .send(Internal::Gotify { connection_id, event })
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                return;
            }
        }
    }
}

async fn flush_delay(has_pending: bool) {
    if has_pending {
        tokio::time::sleep(FLUSH_RETRY_DELAY).await;
    } else {
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests;
