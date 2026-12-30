//! Shared background runtime for the pure-Rust Nexthrum desktop clients.
//!
//! The UI owns no storage and performs no polling: it sends [`Command`] values
//! through [`Client::send`] and receives authoritative [`Event`] values from the
//! returned `async_channel::Receiver`. A single runtime actor exclusively owns
//! the SQLite repository, serializes commands and inbound stream events, and
//! keeps network I/O off the UI and message paths.

use std::fmt;
use std::path::PathBuf;

mod credential;
mod paths;
mod runtime;
mod transport;

pub use nexthrum_core::{AppSettings, GotifyApplication, GotifyMessage, MessageSnapshot};

/// Connection state reported by the runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    Disconnected,
    Connecting,
    Connected,
}

/// Commands accepted by the runtime. `send` never blocks the caller.
#[derive(Clone)]
pub enum Command {
    Save(AppSettings),
    Test(AppSettings),
    Reconnect,
    Disconnect,
    Search(String),
    MarkRead(i64),
    Delete(i64),
    Clear { remote: bool },
    Shutdown,
}

/// Authoritative events pushed to the UI. The UI never has to poll storage.
#[derive(Clone)]
pub enum Event {
    Loaded(AppSettings),
    Saved(AppSettings),
    /// Saving settings or credentials failed. The payload is already redacted.
    SaveFailed(String),
    Snapshot(MessageSnapshot),
    Search {
        query: String,
        snapshot: MessageSnapshot,
    },
    /// A search query failed; payload is descriptive and contains no secrets.
    SearchFailed(String),
    Applications(Vec<GotifyApplication>),
    Connection(Connection, Option<String>),
    Notify(GotifyMessage),
    Tested(Result<String, String>),
    Error(String),
}

/// Handle to the shared runtime.
pub struct Client {
    inner: runtime::ClientHandle,
}

impl Client {
    /// Start the production runtime using the platform data directory,
    /// platform credential vault (Windows Credential Manager / macOS Keychain)
    /// and normal network access.
    pub fn start() -> Result<(Client, async_channel::Receiver<Event>), String> {
        let (inner, events) = runtime::start(runtime::Startup::platform()?)?;
        Ok((Client { inner }, events))
    }

    /// Start a fully isolated runtime rooted at `root` for GUI smoke tests.
    ///
    /// It uses a fresh in-memory credential store only (never the system
    /// vault), stores data beneath `root`, and disables all network access.
    pub fn start_isolated(
        root: PathBuf,
    ) -> Result<(Client, async_channel::Receiver<Event>), String> {
        let (inner, events) = runtime::start(runtime::Startup::isolated(root)?)?;
        Ok((Client { inner }, events))
    }

    /// Start an isolated runtime for local WebSocket end-to-end benchmarks.
    ///
    /// Uses a fresh in-memory credential store and data beneath `root` like
    /// [`Client::start_isolated`], but allows direct connections **only** to
    /// `127.0.0.1`. Proxies are ignored and HTTP redirects are never followed,
    /// so no traffic can leave the loopback interface.
    pub fn start_loopback(
        root: PathBuf,
    ) -> Result<(Client, async_channel::Receiver<Event>), String> {
        let (inner, events) = runtime::start(runtime::Startup::loopback(root)?)?;
        Ok((Client { inner }, events))
    }

    /// Queue a command without blocking. Returns an error if the command queue
    /// is full or the runtime has already shut down.
    pub fn send(&self, command: Command) -> Result<(), String> {
        self.inner.send(command)
    }
}

fn redacted_settings(settings: &AppSettings) -> String {
    format!(
        "AppSettings {{ server_url: {}, client_token: {}, auto_start: {}, start_hidden: {}, \
         minimize_to_tray: {}, history_retention_days: {}, do_not_disturb_start: {:?}, \
         do_not_disturb_end: {:?} }}",
        if settings.server_url.is_empty() {
            "\"\""
        } else {
            "\"[redacted]\""
        },
        if settings.client_token.is_empty() {
            "\"\""
        } else {
            "\"[redacted]\""
        },
        settings.auto_start,
        settings.start_hidden,
        settings.minimize_to_tray,
        settings.history_retention_days,
        settings.do_not_disturb_start,
        settings.do_not_disturb_end,
    )
}

impl fmt::Debug for Command {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Command::Save(settings) => formatter
                .debug_tuple("Save")
                .field(&RedactedSettings(settings))
                .finish(),
            Command::Test(settings) => formatter
                .debug_tuple("Test")
                .field(&RedactedSettings(settings))
                .finish(),
            Command::Reconnect => formatter.write_str("Reconnect"),
            Command::Disconnect => formatter.write_str("Disconnect"),
            Command::Search(query) => formatter.debug_tuple("Search").field(query).finish(),
            Command::MarkRead(id) => formatter.debug_tuple("MarkRead").field(id).finish(),
            Command::Delete(id) => formatter.debug_tuple("Delete").field(id).finish(),
            Command::Clear { remote } => formatter
                .debug_struct("Clear")
                .field("remote", remote)
                .finish(),
            Command::Shutdown => formatter.write_str("Shutdown"),
        }
    }
}

impl fmt::Debug for Event {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Loaded(settings) => formatter
                .debug_tuple("Loaded")
                .field(&RedactedSettings(settings))
                .finish(),
            Event::Saved(settings) => formatter
                .debug_tuple("Saved")
                .field(&RedactedSettings(settings))
                .finish(),
            Event::SaveFailed(error) => formatter.debug_tuple("SaveFailed").field(error).finish(),
            Event::Snapshot(snapshot) => formatter.debug_tuple("Snapshot").field(snapshot).finish(),
            Event::Search { query, snapshot } => formatter
                .debug_struct("Search")
                .field("query", query)
                .field("snapshot", snapshot)
                .finish(),
            Event::SearchFailed(error) => {
                formatter.debug_tuple("SearchFailed").field(error).finish()
            }
            Event::Applications(applications) => formatter
                .debug_tuple("Applications")
                .field(applications)
                .finish(),
            Event::Connection(connection, reason) => formatter
                .debug_tuple("Connection")
                .field(connection)
                .field(reason)
                .finish(),
            Event::Notify(message) => formatter.debug_tuple("Notify").field(message).finish(),
            Event::Tested(result) => formatter.debug_tuple("Tested").field(result).finish(),
            Event::Error(error) => formatter.debug_tuple("Error").field(error).finish(),
        }
    }
}

struct RedactedSettings<'a>(&'a AppSettings);

impl fmt::Debug for RedactedSettings<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&redacted_settings(self.0))
    }
}
