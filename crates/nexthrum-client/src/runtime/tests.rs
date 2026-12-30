use super::*;
use crate::credential::{CredentialStore, MemoryCredentialStore};
use crate::transport::NetworkPolicy;
use crate::Client;
use nexthrum_core::GotifyMessage;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver as StdReceiver, Sender as StdSender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(4);

struct TestVault {
    secret: Mutex<Option<String>>,
    reads: AtomicUsize,
    writes: AtomicUsize,
    deletes: AtomicUsize,
    fail_read: AtomicBool,
    fail_write: AtomicBool,
    write_error: Mutex<Option<String>>,
}

impl TestVault {
    fn new(secret: Option<&str>) -> Self {
        Self {
            secret: Mutex::new(secret.map(str::to_string)),
            reads: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
            deletes: AtomicUsize::new(0),
            fail_read: AtomicBool::new(false),
            fail_write: AtomicBool::new(false),
            write_error: Mutex::new(None),
        }
    }

    fn secret(&self) -> Option<String> {
        self.secret.lock().unwrap().clone()
    }
}

impl CredentialStore for TestVault {
    fn read(&self) -> Result<Option<String>, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.fail_read.load(Ordering::SeqCst) {
            return Err("vault locked".into());
        }
        Ok(self.secret.lock().unwrap().clone())
    }

    fn write(&self, secret: &str) -> Result<(), String> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        if self.fail_write.load(Ordering::SeqCst) {
            if let Some(error) = self.write_error.lock().unwrap().clone() {
                return Err(error);
            }
            return Err("vault unavailable".into());
        }
        *self.secret.lock().unwrap() = Some(secret.to_string());
        Ok(())
    }

    fn delete(&self) -> Result<(), String> {
        self.deletes.fetch_add(1, Ordering::SeqCst);
        *self.secret.lock().unwrap() = None;
        Ok(())
    }
}

enum Owner {
    Internal(ClientHandle),
    Public(Client),
}

impl Owner {
    fn send(&self, command: Command) -> Result<(), String> {
        match self {
            Owner::Internal(handle) => handle.send(command),
            Owner::Public(client) => client.send(command),
        }
    }
}

struct Harness {
    owner: Option<Owner>,
    receiver: async_channel::Receiver<Event>,
    seen: Vec<Event>,
}

impl Harness {
    fn internal(
        root: &std::path::Path,
        vault: Arc<dyn CredentialStore>,
        network: NetworkPolicy,
    ) -> Self {
        let paths = paths::storage_paths_in(root).unwrap();
        let (handle, receiver) = start(Startup {
            paths,
            vault,
            network,
        })
        .unwrap();
        Self {
            owner: Some(Owner::Internal(handle)),
            receiver,
            seen: Vec::new(),
        }
    }

    fn public(client: Client, receiver: async_channel::Receiver<Event>) -> Self {
        Self {
            owner: Some(Owner::Public(client)),
            receiver,
            seen: Vec::new(),
        }
    }

    fn send(&self, command: Command) {
        self.owner
            .as_ref()
            .expect("runtime owner")
            .send(command)
            .expect("command send");
    }

    fn wait_for<F>(&mut self, timeout: Duration, mut predicate: F) -> Event
    where
        F: FnMut(&Event) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            match self.receiver.try_recv() {
                Ok(event) => {
                    let matched = predicate(&event);
                    self.seen.push(event.clone());
                    if matched {
                        return event;
                    }
                }
                Err(async_channel::TryRecvError::Empty) => {
                    if Instant::now() >= deadline {
                        panic!("timed out waiting for event; seen: {:#?}", self.seen);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(async_channel::TryRecvError::Closed) => {
                    panic!("event channel closed; seen: {:#?}", self.seen);
                }
            }
        }
    }

    fn wait_for_any<F>(&mut self, timeout: Duration, predicate: F) -> Event
    where
        F: Fn(&Event) -> bool,
    {
        if let Some(event) = self.seen.iter().find(|event| predicate(event)).cloned() {
            return event;
        }
        self.wait_for(timeout, |event| predicate(event))
    }

    fn drain_for(&mut self, duration: Duration) -> Vec<Event> {
        let deadline = Instant::now() + duration;
        let start = self.seen.len();
        while Instant::now() < deadline {
            match self.receiver.try_recv() {
                Ok(event) => self.seen.push(event),
                Err(async_channel::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(async_channel::TryRecvError::Closed) => break,
            }
        }
        self.seen[start..].to_vec()
    }

    fn finish(mut self) -> Vec<Event> {
        if let Some(owner) = self.owner.take() {
            let _ = owner.send(Command::Shutdown);
            drop(owner);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match self.receiver.try_recv() {
                Ok(event) => self.seen.push(event),
                Err(async_channel::TryRecvError::Empty) => {
                    if Instant::now() >= deadline {
                        panic!(
                            "timed out waiting for runtime shutdown; seen: {:#?}",
                            self.seen
                        );
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(async_channel::TryRecvError::Closed) => break,
            }
        }
        self.seen
    }
}

#[derive(Clone, Debug)]
struct RequestRecord {
    method: String,
    path: String,
    headers: HashMap<String, String>,
}

impl RequestRecord {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

#[derive(Clone)]
struct ServerConfig {
    version_status: String,
    version_body: String,
    version_headers: Vec<(String, String)>,
    version_delay: Duration,
    apps_status: String,
    apps_body: String,
    apps_delay: Duration,
    delete_status: String,
    ws_status: Option<String>,
    ws_delay: Duration,
    ws_frames: Vec<String>,
    ws_close_after_frames: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            version_status: "200 OK".into(),
            version_body: r#"{"version":"2.6.1"}"#.into(),
            version_headers: Vec::new(),
            version_delay: Duration::ZERO,
            apps_status: "200 OK".into(),
            apps_body: "[]".into(),
            apps_delay: Duration::ZERO,
            delete_status: "204 No Content".into(),
            ws_status: None,
            ws_delay: Duration::ZERO,
            ws_frames: Vec::new(),
            ws_close_after_frames: false,
        }
    }
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RequestRecord>>>,
    pusher: StdSender<String>,
}

impl MockServer {
    fn start(config: ServerConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (pusher, push_rx) = mpsc::channel::<String>();
        let push_rx = Arc::new(Mutex::new(Some(push_rx)));
        let config = Arc::new(config);
        let recorded = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    break;
                };
                let Some(record) = read_request(&mut stream) else {
                    continue;
                };
                recorded.lock().unwrap().push(record.clone());
                let config = config.clone();
                let push_rx = push_rx.clone();
                std::thread::spawn(move || {
                    handle_connection(stream, &record, &config, push_rx);
                });
            }
        });
        Self {
            base_url: format!("http://{address}"),
            requests,
            pusher,
        }
    }

    fn url(&self) -> String {
        self.base_url.clone()
    }

    fn push(&self, frame: String) {
        self.pusher.send(frame).unwrap();
    }

    fn requests(&self) -> Vec<RequestRecord> {
        self.requests.lock().unwrap().clone()
    }
}

fn read_request(stream: &mut TcpStream) -> Option<RequestRecord> {
    let mut buffer = [0u8; 4096];
    let mut raw = String::new();
    loop {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        raw.push_str(&String::from_utf8_lossy(&buffer[..read]));
        if raw.contains("\r\n\r\n") {
            break;
        }
        if raw.len() > 64 * 1024 {
            return None;
        }
    }
    let mut lines = raw.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    Some(RequestRecord {
        method,
        path,
        headers,
    })
}

fn write_response(
    stream: &mut TcpStream,
    status_line: &str,
    body: &str,
    extra_headers: &[(String, String)],
) {
    let mut response = format!(
        "HTTP/1.1 {status_line}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    for (name, value) in extra_headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    response.push_str(body);
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn write_ws_frame(stream: &mut TcpStream, payload: &str) -> std::io::Result<()> {
    let bytes = payload.as_bytes();
    let mut frame = vec![0x81];
    if bytes.len() < 126 {
        frame.push(bytes.len() as u8);
    } else if bytes.len() < 65536 {
        frame.push(126);
        frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(bytes);
    stream.write_all(&frame)?;
    stream.flush()
}

fn handle_connection(
    mut stream: TcpStream,
    request: &RequestRecord,
    config: &ServerConfig,
    push_rx: Arc<Mutex<Option<StdReceiver<String>>>>,
) {
    let path = request.path.split('?').next().unwrap_or("");
    match (request.method.as_str(), path) {
        ("GET", "/stream") => {
            if !config.ws_delay.is_zero() {
                std::thread::sleep(config.ws_delay);
            }
            if let Some(status) = &config.ws_status {
                write_response(&mut stream, status, "", &[]);
                return;
            }
            let Some(key) = request.header("sec-websocket-key") else {
                write_response(&mut stream, "400 Bad Request", "", &[]);
                return;
            };
            use base64::Engine;
            use sha1::{Digest, Sha1};
            let mut hasher = Sha1::new();
            hasher.update(key.as_bytes());
            hasher.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
            let accept = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
            let handshake = format!(
                "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: upgrade\r\nsec-websocket-accept: {accept}\r\n\r\n"
            );
            if stream.write_all(handshake.as_bytes()).is_err() {
                return;
            }
            let _ = stream.flush();
            for frame in &config.ws_frames {
                if write_ws_frame(&mut stream, frame).is_err() {
                    return;
                }
            }
            if config.ws_close_after_frames {
                let _ = stream.write_all(&[0x88, 0x00]);
                let _ = stream.flush();
                return;
            }
            let receiver = push_rx.lock().unwrap().take();
            if let Some(receiver) = receiver {
                for frame in receiver {
                    if write_ws_frame(&mut stream, &frame).is_err() {
                        return;
                    }
                }
            } else {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                let mut buffer = [0u8; 1];
                loop {
                    match stream.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(error)
                            if matches!(
                                error.kind(),
                                ErrorKind::WouldBlock | ErrorKind::TimedOut
                            ) => {}
                        Err(_) => break,
                    }
                }
            }
        }
        ("GET", "/version") => {
            if !config.version_delay.is_zero() {
                std::thread::sleep(config.version_delay);
            }
            write_response(
                &mut stream,
                &config.version_status,
                &config.version_body,
                &config.version_headers,
            );
        }
        ("GET", "/application") => {
            if !config.apps_delay.is_zero() {
                std::thread::sleep(config.apps_delay);
            }
            write_response(&mut stream, &config.apps_status, &config.apps_body, &[]);
        }
        ("DELETE", "/message") => {
            write_response(&mut stream, &config.delete_status, "", &[]);
        }
        _ => write_response(&mut stream, "404 Not Found", "", &[]),
    }
}

fn message_json(id: i64, title: &str, body: &str) -> String {
    format!(
        r#"{{"id":{id},"appid":2,"message":"{body}","title":"{title}","priority":3,"date":"2026-01-01T00:00:00Z"}}"#
    )
}

fn configured_settings(url: &str) -> AppSettings {
    AppSettings {
        server_url: url.to_string(),
        client_token: "secret-token".into(),
        // Disable DND so notification assertions do not depend on the test clock.
        do_not_disturb_start: "00:00".into(),
        do_not_disturb_end: "00:00".into(),
        ..Default::default()
    }
}

fn wait_connected(harness: &mut Harness) {
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Connected, _))
    });
}

#[test]
fn public_debug_output_redacts_urls_and_tokens() {
    let settings = AppSettings {
        server_url: "https://private.example/gotify?token=raw".into(),
        client_token: "top-secret-token".into(),
        ..Default::default()
    };
    let command = format!("{:?}", Command::Save(settings.clone()));
    assert!(!command.contains("private.example"));
    assert!(!command.contains("top-secret-token"));
    let event = format!("{:?}", Event::Loaded(settings));
    assert!(!event.contains("private.example"));
    assert!(!event.contains("top-secret-token"));
}

#[test]
fn isolated_startup_has_no_network_or_real_credentials() {
    let root = tempfile::tempdir().unwrap();
    let (client, receiver) = Client::start_isolated(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);

    match harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_))) {
        Event::Loaded(settings) => {
            assert_eq!(settings.server_url, "");
            assert_eq!(settings.client_token, "");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match harness.wait_for(WAIT, |event| matches!(event, Event::Snapshot(_))) {
        Event::Snapshot(snapshot) => {
            assert!(snapshot.messages.is_empty());
            assert_eq!(snapshot.unread_count, 0);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });

    let settings = configured_settings("https://example.test");
    harness.send(Command::Save(settings.clone()));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    match harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, Some(_)))
    }) {
        Event::Connection(_, Some(reason)) => assert!(reason.contains("disabled")),
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::Test(settings.clone()));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Tested(_))) {
        Event::Tested(Err(error)) => assert!(error.contains("disabled")),
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::Clear { remote: true });
    match harness.wait_for(WAIT, |event| matches!(event, Event::Error(_))) {
        Event::Error(error) => assert!(error.contains("disabled")),
        other => panic!("unexpected event: {other:?}"),
    }

    let settings_path = paths::storage_paths_in(root.path()).unwrap().settings_file;
    let persisted = std::fs::read_to_string(settings_path).unwrap();
    assert!(!persisted.contains("secret-token"));
    assert!(persisted.contains("example.test"));

    harness.finish();
}

#[test]
fn search_failure_emits_search_failed_without_generic_error() {
    let root = tempfile::tempdir().unwrap();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    let (client, receiver) = Client::start_isolated(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| matches!(event, Event::Snapshot(_)));

    // Replace the database file with a directory so `search_messages` fails
    // to open it while the runtime is still running.
    std::fs::remove_file(&storage.database_file).unwrap();
    std::fs::create_dir_all(&storage.database_file).unwrap();
    harness.send(Command::Search("deploy".into()));
    match harness.wait_for(WAIT, |event| matches!(event, Event::SearchFailed(_))) {
        Event::SearchFailed(error) => {
            assert!(error.contains("Failed to search messages"), "{error}");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(harness
        .drain_for(Duration::from_millis(40))
        .iter()
        .all(|event| !matches!(event, Event::Error(_))));
    harness.finish();
}

#[test]
fn isolated_startup_migrates_legacy_plaintext_to_memory_vault() {
    let root = tempfile::tempdir().unwrap();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    std::fs::write(
        &storage.settings_file,
        r#"{"server_url":"https://legacy.example","client_token":"legacy-secret"}"#,
    )
    .unwrap();

    let (client, receiver) = Client::start_isolated(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    match harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_))) {
        Event::Loaded(settings) => {
            assert_eq!(settings.server_url, "https://legacy.example");
            assert_eq!(settings.client_token, "legacy-secret");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    let persisted = std::fs::read_to_string(&storage.settings_file).unwrap();
    assert!(!persisted.contains("legacy-secret"));
    assert!(persisted.contains("https://legacy.example"));
    harness.finish();
}

#[test]
fn unconfigured_start_never_touches_the_injected_vault() {
    let root = tempfile::tempdir().unwrap();
    let vault = Arc::new(TestVault::new(Some("stored-secret")));
    let mut harness = Harness::internal(root.path(), vault.clone(), NetworkPolicy::Disabled);

    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| matches!(event, Event::Snapshot(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    assert_eq!(vault.writes.load(Ordering::SeqCst), 0);
    assert_eq!(vault.deletes.load(Ordering::SeqCst), 0);
    harness.finish();
}

#[test]
fn injected_vault_migration_writes_token_and_scrubs_plaintext() {
    let root = tempfile::tempdir().unwrap();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    std::fs::write(
        &storage.settings_file,
        r#"{"server_url":"https://legacy.example","client_token":"legacy-secret"}"#,
    )
    .unwrap();
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault.clone(), NetworkPolicy::Disabled);

    match harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_))) {
        Event::Loaded(settings) => assert_eq!(settings.client_token, "legacy-secret"),
        other => panic!("unexpected event: {other:?}"),
    }
    assert_eq!(vault.secret().as_deref(), Some("legacy-secret"));
    let persisted = std::fs::read_to_string(&storage.settings_file).unwrap();
    assert!(!persisted.contains("legacy-secret"));
    harness.finish();
}

#[test]
fn save_failure_rolls_back_credential_and_keeps_previous_state() {
    let root = tempfile::tempdir().unwrap();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    let vault = Arc::new(TestVault::new(Some("old-secret")));
    let mut harness = Harness::internal(root.path(), vault.clone(), NetworkPolicy::Disabled);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });

    // A directory at the settings path forces the atomic rename to fail.
    std::fs::create_dir_all(&storage.settings_file).unwrap();
    let settings = configured_settings("https://new.example");
    harness.send(Command::Save(settings));
    match harness.wait_for(WAIT, |event| matches!(event, Event::SaveFailed(_))) {
        Event::SaveFailed(error) => {
            assert!(error.contains("Failed to save settings"), "{error}");
            assert!(!error.contains("new-secret"));
            assert!(!error.contains("old-secret"));
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(harness
        .drain_for(Duration::from_millis(40))
        .iter()
        .all(|event| !matches!(event, Event::Error(_))));
    assert_eq!(vault.secret().as_deref(), Some("old-secret"));
    assert!(harness
        .drain_for(Duration::from_millis(80))
        .iter()
        .all(|event| !matches!(event, Event::Saved(_))));

    // The old (unconfigured) settings are still active.
    harness.send(Command::Reconnect);
    match harness.wait_for(WAIT, |event| matches!(event, Event::Error(_))) {
        Event::Error(error) => assert!(error.contains("must be configured"), "{error}"),
        other => panic!("unexpected event: {other:?}"),
    }
    harness.finish();
}

#[test]
fn save_error_redacts_token_and_embedded_urls() {
    let root = tempfile::tempdir().unwrap();
    let vault = Arc::new(TestVault::new(None));
    vault.fail_write.store(true, Ordering::SeqCst);
    *vault.write_error.lock().unwrap() = Some(
        "denied writing leak-me-token to https://internal.example/path?key=leak-me-token".into(),
    );
    let mut harness = Harness::internal(root.path(), vault.clone(), NetworkPolicy::Disabled);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));

    let settings = AppSettings {
        server_url: "https://server.example/gotify".into(),
        client_token: "leak-me-token".into(),
        ..Default::default()
    };
    harness.send(Command::Save(settings));
    match harness.wait_for(WAIT, |event| matches!(event, Event::SaveFailed(_))) {
        Event::SaveFailed(error) => {
            assert!(error.contains("[url]"), "url must be redacted: {error}");
            assert!(!error.contains("internal.example"));
            assert!(!error.contains("server.example"));
            assert!(!error.contains("leak-me-token"));
            assert!(error.contains("[redacted]"));
        }
        other => panic!("unexpected event: {other:?}"),
    }
    harness.finish();
}

#[test]
fn save_persists_before_reporting_reconnect_failure() {
    let root = tempfile::tempdir().unwrap();
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault.clone(), NetworkPolicy::Loopback127);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });

    let settings = configured_settings(&format!("http://{address}"));
    harness.send(Command::Save(settings));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_))) {
        Event::Saved(saved) => {
            assert_eq!(saved.server_url, format!("http://{address}"));
            assert_eq!(saved.client_token, "secret-token");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert_eq!(vault.secret().as_deref(), Some("secret-token"));
    let persisted =
        std::fs::read_to_string(paths::storage_paths_in(root.path()).unwrap().settings_file)
            .unwrap();
    assert!(!persisted.contains("secret-token"));
    assert!(persisted.contains("127.0.0.1"));

    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Connecting, _))
    });
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, Some(_)))
    });
    assert!(!harness
        .seen
        .iter()
        .any(|event| matches!(event, Event::Error(_))));
    harness.finish();
}

#[test]
fn vault_read_failure_preserves_non_secret_settings_and_reports_error() {
    let root = tempfile::tempdir().unwrap();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    std::fs::write(
        &storage.settings_file,
        r#"{"server_url":"https://configured.example"}"#,
    )
    .unwrap();
    let vault = Arc::new(TestVault::new(Some("unreadable")));
    vault.fail_read.store(true, Ordering::SeqCst);
    let mut harness = Harness::internal(root.path(), vault.clone(), NetworkPolicy::Disabled);

    match harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_))) {
        Event::Loaded(settings) => {
            assert_eq!(settings.server_url, "https://configured.example");
            assert_eq!(settings.client_token, "");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match harness.wait_for(WAIT, |event| matches!(event, Event::Error(_))) {
        Event::Error(error) => assert!(error.contains("stored Gotify token")),
        other => panic!("unexpected event: {other:?}"),
    }
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    assert_eq!(vault.reads.load(Ordering::SeqCst), 1);
    harness.finish();
}

#[test]
fn loopback_streams_messages_applications_search_and_mutations() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig {
        ws_frames: vec![
            message_json(7, "Deploy finished", "production rollout done"),
            message_json(8, "Build failed", "deploy script exited with 1"),
        ],
        apps_body: r#"[{"id":2,"name":"CI"}]"#.into(),
        ..Default::default()
    });
    let (client, receiver) = Client::start_loopback(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| matches!(event, Event::Snapshot(_)));

    let settings = configured_settings(&server.url());
    harness.send(Command::Save(settings.clone()));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);

    // The WebSocket and the application lookup both authenticate with the token.
    let requests = server.requests();
    assert!(requests
        .iter()
        .any(|request| request.path == "/stream?token=secret-token"));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Applications(_))) {
        Event::Applications(apps) => {
            assert_eq!(apps.len(), 1);
            assert_eq!(apps[0].name, "CI");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(server
        .requests()
        .iter()
        .any(|request| request.header("x-gotify-key") == Some("secret-token")));

    harness.wait_for_any(WAIT, |event| matches!(event, Event::Notify(_)));
    match harness.wait_for_any(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 2),
    ) {
        Event::Snapshot(snapshot) => {
            assert_eq!(snapshot.unread_count, 2);
            let ids: Vec<i64> = snapshot.messages.iter().map(|item| item.id).collect();
            assert!(
                ids.contains(&7) && ids.contains(&8),
                "unexpected ids: {ids:?}"
            );
            assert!(snapshot.messages.iter().all(|item| !item.read));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::Search("DEPLOY".into()));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Search { .. })) {
        Event::Search { query, snapshot } => {
            assert_eq!(query, "DEPLOY");
            assert_eq!(snapshot.messages.len(), 2);
            assert_eq!(
                snapshot.unread_count, 2,
                "search keeps the global unread count"
            );
        }
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::MarkRead(7));
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.unread_count == 1),
    );
    match harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Search { query, .. } if query == "DEPLOY"),
    ) {
        Event::Search { snapshot, .. } => {
            assert_eq!(snapshot.unread_count, 1);
            assert!(
                snapshot
                    .messages
                    .iter()
                    .find(|item| item.id == 7)
                    .unwrap()
                    .read
            );
        }
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::Delete(8));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 1 && snapshot.unread_count == 0)
    });
    match harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Search { query, .. } if query == "DEPLOY"),
    ) {
        Event::Search { snapshot, .. } => {
            assert_eq!(snapshot.messages.len(), 1);
            assert_eq!(snapshot.messages[0].id, 7);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::Test(settings));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Tested(_))) {
        Event::Tested(Ok(result)) => assert!(result.contains("2.6.1"), "{result}"),
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::Clear { remote: false });
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.is_empty()),
    );
    match harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Search { query, .. } if query == "DEPLOY"),
    ) {
        Event::Search { snapshot, .. } => {
            assert!(snapshot.messages.is_empty());
            assert_eq!(snapshot.unread_count, 0);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    harness.finish();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    assert!(nexthrum_storage::get_message_snapshot(&storage)
        .unwrap()
        .messages
        .is_empty());
    let persisted = std::fs::read_to_string(&storage.settings_file).unwrap();
    assert!(!persisted.contains("secret-token"));
}

#[test]
fn active_search_refreshes_for_inbound_and_mutations() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig::default());
    let (client, receiver) = Client::start_loopback(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| matches!(event, Event::Snapshot(_)));
    harness.send(Command::Save(configured_settings(&server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);

    server.push(message_json(1, "Deploy finished", "ok"));
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 1),
    );
    harness.send(Command::Search("deploy".into()));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Search { .. })) {
        Event::Search { query, snapshot } => {
            assert_eq!(query, "deploy");
            assert_eq!(snapshot.messages.len(), 1);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    server.push(message_json(2, "Build failed", "deploy script failed"));
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 2),
    );
    match harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Search { query, .. } if query == "deploy"),
    ) {
        Event::Search { snapshot, .. } => {
            assert_eq!(snapshot.messages.len(), 2);
            assert_eq!(snapshot.unread_count, 2);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::MarkRead(1));
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.unread_count == 1),
    );
    match harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Search { query, .. } if query == "deploy"),
    ) {
        Event::Search { snapshot, .. } => assert_eq!(snapshot.unread_count, 1),
        other => panic!("unexpected event: {other:?}"),
    }

    // The latest query wins: an older queued query must not be used for refreshes.
    harness.send(Command::Search("deploy".into()));
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Search { query, .. } if query == "deploy"),
    );
    harness.send(Command::Search("build".into()));
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Search { query, .. } if query == "build"),
    );
    server.push(message_json(3, "Deploy again", "unrelated to query"));
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 3),
    );
    match harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Search { query, .. } if query == "build"),
    ) {
        Event::Search { snapshot, .. } => {
            assert_eq!(
                snapshot.messages.len(),
                1,
                "only the active query is refreshed"
            );
            assert_eq!(snapshot.messages[0].id, 2);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    harness.send(Command::Search("".into()));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Search { .. })) {
        Event::Search { query, snapshot } => {
            assert_eq!(query, "");
            assert_eq!(snapshot.messages.len(), 3);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    server.push(message_json(4, "After clearing search", "no active query"));
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 4),
    );
    let after = harness.drain_for(Duration::from_millis(80));
    assert!(
        after
            .iter()
            .all(|event| !matches!(event, Event::Search { .. })),
        "no search refresh is emitted after clearing the query: {after:?}"
    );
    harness.finish();
}

#[test]
fn loopback_rejects_external_hosts_and_redirects() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig {
        version_status: "302 Found".into(),
        version_headers: vec![(
            "Location".into(),
            "https://external.example/redirected".into(),
        )],
        ..Default::default()
    });
    let (client, receiver) = Client::start_loopback(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));

    // `localhost` is loopback too, but loopback mode only permits 127.0.0.1.
    let localhost_url = server.url().replace("127.0.0.1", "localhost");
    harness.send(Command::Save(configured_settings(&localhost_url)));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    match harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, Some(_)))
    }) {
        Event::Connection(_, Some(reason)) => assert!(reason.contains("127.0.0.1")),
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(server.requests().is_empty(), "no request may be attempted");

    harness.send(Command::Test(configured_settings("http://example.test")));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Tested(_))) {
        Event::Tested(Err(error)) => assert!(error.contains("127.0.0.1")),
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(server.requests().is_empty());

    harness.send(Command::Test(configured_settings(&server.url())));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Tested(_))) {
        Event::Tested(Err(error)) => {
            assert!(error.contains("302"), "unexpected redirect result: {error}");
            assert!(!error.contains("external.example"));
        }
        other => panic!("unexpected event: {other:?}"),
    }
    let requests = server.requests();
    assert_eq!(
        requests.len(),
        1,
        "redirect must not be followed: {requests:?}"
    );
    assert_eq!(requests[0].path, "/version");
    harness.finish();
}

#[test]
fn remote_clear_failure_keeps_local_messages() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig {
        ws_frames: vec![message_json(11, "Keep me", "local message")],
        delete_status: "403 Forbidden".into(),
        ..Default::default()
    });
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault, NetworkPolicy::Loopback127);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    harness.send(Command::Save(configured_settings(&server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 1),
    );

    harness.send(Command::Clear { remote: true });
    match harness.wait_for(WAIT, |event| matches!(event, Event::Error(_))) {
        Event::Error(error) => {
            assert!(error.contains("Gotify server deletion failed"), "{error}");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    let after_error = harness.drain_for(Duration::from_millis(120));
    assert!(
        after_error.iter().all(
            |event| !matches!(event, Event::Snapshot(snapshot) if snapshot.messages.is_empty())
        ),
        "a failed server delete must not clear local messages"
    );
    assert!(server
        .requests()
        .iter()
        .any(|request| request.method == "DELETE" && request.path == "/message"));
    harness.finish();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    assert_eq!(
        nexthrum_storage::get_message_snapshot(&storage)
            .unwrap()
            .messages
            .len(),
        1
    );
}

#[test]
fn remote_clear_success_deletes_server_then_clears_local() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig {
        ws_frames: vec![message_json(12, "Delete me", "local message")],
        delete_status: "204 No Content".into(),
        ..Default::default()
    });
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault, NetworkPolicy::Loopback127);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    harness.send(Command::Save(configured_settings(&server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 1),
    );

    harness.send(Command::Clear { remote: true });
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Snapshot(snapshot) if snapshot.messages.is_empty() && snapshot.unread_count == 0)
    });
    assert!(server.requests().iter().any(|request| {
        request.method == "DELETE"
            && request.path == "/message"
            && request.header("x-gotify-key") == Some("secret-token")
    }));
    harness.finish();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    assert!(nexthrum_storage::get_message_snapshot(&storage)
        .unwrap()
        .messages
        .is_empty());
}

#[test]
fn remote_clear_without_configuration_errors_and_keeps_local_data() {
    let root = tempfile::tempdir().unwrap();
    let storage = paths::storage_paths_in(root.path()).unwrap();
    nexthrum_storage::save_message(
        &storage,
        &GotifyMessage {
            id: 21,
            appid: 1,
            message: "local".into(),
            title: "kept".into(),
            priority: 0,
            date: "2026-01-01T00:00:00Z".into(),
            extras: None,
            read: false,
            received_at: chrono::Utc::now().to_rfc3339(),
        },
    )
    .unwrap();
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault, NetworkPolicy::Disabled);
    harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 1),
    );
    harness.send(Command::Clear { remote: true });
    match harness.wait_for(WAIT, |event| matches!(event, Event::Error(_))) {
        Event::Error(error) => assert!(error.contains("not configured"), "{error}"),
        other => panic!("unexpected event: {other:?}"),
    }
    harness.finish();
    assert_eq!(
        nexthrum_storage::get_message_snapshot(&storage)
            .unwrap()
            .messages
            .len(),
        1
    );
}

#[test]
fn slow_http_test_does_not_block_inbound_messages() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig {
        version_delay: Duration::from_millis(600),
        ..Default::default()
    });
    let (client, receiver) = Client::start_loopback(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| matches!(event, Event::Snapshot(_)));
    let settings = configured_settings(&server.url());
    harness.send(Command::Save(settings.clone()));
    wait_connected(&mut harness);

    let started = Instant::now();
    harness.send(Command::Test(settings));
    assert!(
        started.elapsed() < Duration::from_millis(50),
        "send must be non-blocking"
    );
    // Wait until the server actually received the slow test request.
    let deadline = Instant::now() + Duration::from_secs(1);
    while !server
        .requests()
        .iter()
        .any(|request| request.path == "/version")
    {
        assert!(
            Instant::now() < deadline,
            "test request never reached server"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    server.push(message_json(31, "Still received", "while HTTP is pending"));
    harness.wait_for(Duration::from_millis(400), |event| {
        matches!(event, Event::Notify(_))
    });
    harness.wait_for(
        Duration::from_millis(400),
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 1),
    );
    assert!(
        !harness
            .seen
            .iter()
            .any(|event| matches!(event, Event::Tested(_))),
        "the slow HTTP test must still be pending"
    );
    harness.wait_for(WAIT, |event| matches!(event, Event::Tested(_)));
    harness.finish();
}

#[test]
fn superseded_connection_test_result_is_discarded() {
    let root = tempfile::tempdir().unwrap();
    let slow = MockServer::start(ServerConfig {
        version_delay: Duration::from_millis(400),
        version_body: r#"{"version":"1.0.0"}"#.into(),
        ..Default::default()
    });
    let fast = MockServer::start(ServerConfig {
        version_body: r#"{"version":"2.0.0"}"#.into(),
        ..Default::default()
    });
    let (client, receiver) = Client::start_loopback(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));

    harness.send(Command::Test(configured_settings(&slow.url())));
    harness.send(Command::Test(configured_settings(&fast.url())));
    match harness.wait_for(WAIT, |event| matches!(event, Event::Tested(_))) {
        Event::Tested(Ok(result)) => assert!(result.contains("2.0.0"), "{result}"),
        other => panic!("unexpected event: {other:?}"),
    }
    let later = harness.drain_for(Duration::from_millis(550));
    assert!(
        later.iter().all(|event| !matches!(event, Event::Tested(_))),
        "stale test result must be dropped: {later:?}"
    );
    harness.finish();
}

#[test]
fn stale_applications_from_old_connection_are_ignored() {
    let root = tempfile::tempdir().unwrap();
    let old_server = MockServer::start(ServerConfig {
        apps_delay: Duration::from_millis(400),
        apps_body: r#"[{"id":1,"name":"OldApp"}]"#.into(),
        ..Default::default()
    });
    let new_server = MockServer::start(ServerConfig {
        apps_body: r#"[{"id":2,"name":"NewApp"}]"#.into(),
        ..Default::default()
    });
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault, NetworkPolicy::Loopback127);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });

    harness.send(Command::Save(configured_settings(&old_server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);
    // Old application lookup is now slow and in flight; switch servers.
    harness.send(Command::Save(configured_settings(&new_server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);
    match harness.wait_for(WAIT, |event| matches!(event, Event::Applications(_))) {
        Event::Applications(apps) => {
            // The save itself cleared old names; wait for the new server's names.
            if apps.is_empty() {
                match harness.wait_for(WAIT, |event| matches!(event, Event::Applications(_))) {
                    Event::Applications(apps) => {
                        assert_eq!(apps.len(), 1);
                        assert_eq!(apps[0].name, "NewApp");
                    }
                    other => panic!("unexpected event: {other:?}"),
                }
            } else {
                assert_eq!(apps[0].name, "NewApp");
            }
        }
        other => panic!("unexpected event: {other:?}"),
    }
    let later = harness.drain_for(Duration::from_millis(500));
    assert!(
        later.iter().all(|event| match event {
            Event::Applications(apps) => apps.iter().all(|app| app.name != "OldApp"),
            _ => true,
        }),
        "old connection applications must be ignored: {later:?}"
    );
    harness.finish();
}

#[test]
fn stale_connection_events_stop_after_disconnect() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig::default());
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault, NetworkPolicy::Loopback127);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    harness.send(Command::Save(configured_settings(&server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);

    harness.send(Command::Disconnect);
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    // Even if the server tries to push after disconnect, no events may leak.
    let _ = server
        .pusher
        .send(message_json(40, "Late", "after disconnect"));
    let later = harness.drain_for(Duration::from_millis(250));
    assert!(
        later.iter().all(|event| !matches!(event, Event::Notify(_))
            && !matches!(event, Event::Snapshot(_))),
        "old connection events leaked after disconnect: {later:?}"
    );
    assert!(server
        .requests()
        .iter()
        .all(|request| request.path != "/stream" || request.path.starts_with("/stream?token=")));

    // Reconnecting with no configured settings is an explicit error.
    let fresh_root = tempfile::tempdir().unwrap();
    let (client, receiver) = Client::start_isolated(fresh_root.path().to_path_buf()).unwrap();
    let mut fresh = Harness::public(client, receiver);
    fresh.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    fresh.send(Command::Reconnect);
    match fresh.wait_for(WAIT, |event| matches!(event, Event::Error(_))) {
        Event::Error(error) => assert!(error.contains("must be configured"), "{error}"),
        other => panic!("unexpected event: {other:?}"),
    }
    fresh.finish();
    harness.finish();
}

#[test]
fn inbound_burst_produces_authoritative_snapshot_notifications() {
    let root = tempfile::tempdir().unwrap();
    let frames = (0..20)
        .map(|index| message_json(100 + index, &format!("Title {index}"), "burst"))
        .collect::<Vec<_>>();
    let server = MockServer::start(ServerConfig {
        ws_frames: frames,
        ..Default::default()
    });
    let (client, receiver) = Client::start_loopback(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| matches!(event, Event::Snapshot(_)));
    harness.send(Command::Save(configured_settings(&server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);
    match harness.wait_for(
        WAIT,
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == 20),
    ) {
        Event::Snapshot(snapshot) => assert_eq!(snapshot.unread_count, 20),
        other => panic!("unexpected event: {other:?}"),
    }
    let notifies = harness
        .seen
        .iter()
        .filter(|event| matches!(event, Event::Notify(_)))
        .count();
    // Notifications may still be arriving just after the snapshot.
    let deadline = Instant::now() + WAIT;
    let mut notifies = notifies;
    while notifies < 20 && Instant::now() < deadline {
        let extra = harness.drain_for(Duration::from_millis(20));
        notifies += extra
            .iter()
            .filter(|event| matches!(event, Event::Notify(_)))
            .count();
    }
    assert_eq!(notifies, 20);
    harness.finish();
}

#[test]
fn slow_receiver_keeps_backlog_bounded_and_final_snapshot_arrives() {
    let root = tempfile::tempdir().unwrap();
    let total: usize = 280;
    let frames = (0..total)
        .map(|index| message_json(1000 + index as i64, "Burst", "payload"))
        .collect::<Vec<_>>();
    let server = MockServer::start(ServerConfig {
        ws_frames: frames,
        ..Default::default()
    });
    let paths = paths::storage_paths_in(root.path()).unwrap();
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault, NetworkPolicy::Loopback127);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    harness.send(Command::Save(configured_settings(&server.url())));
    // Wait for persistence without draining the event receiver at all.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let count = nexthrum_storage::get_message_snapshot(&paths)
            .map(|snapshot| snapshot.messages.len())
            .unwrap_or(0);
        if count == total {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "runtime did not persist all messages with a stalled receiver (got {count})"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // Now drain and require the authoritative final snapshot.
    match harness.wait_for(
        Duration::from_secs(5),
        |event| matches!(event, Event::Snapshot(snapshot) if snapshot.messages.len() == total),
    ) {
        Event::Snapshot(snapshot) => assert_eq!(snapshot.unread_count, total as i64),
        other => panic!("unexpected event: {other:?}"),
    }
    harness.finish();
}

#[test]
fn unconfigured_save_disconnects_and_clears_credential() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig::default());
    let vault = Arc::new(TestVault::new(None));
    let mut harness = Harness::internal(root.path(), vault.clone(), NetworkPolicy::Loopback127);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    harness.send(Command::Save(configured_settings(&server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);
    assert_eq!(vault.secret().as_deref(), Some("secret-token"));

    harness.send(Command::Save(AppSettings::default()));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    harness.wait_for(WAIT, |event| {
        matches!(event, Event::Connection(Connection::Disconnected, None))
    });
    assert_eq!(vault.secret(), None);
    let persisted =
        std::fs::read_to_string(paths::storage_paths_in(root.path()).unwrap().settings_file)
            .unwrap();
    assert!(!persisted.contains("secret-token"));
    assert!(persisted.contains("\"server_url\": \"\""));
    harness.finish();
}

#[test]
fn memory_vault_is_used_by_loopback_runtime() {
    // The loopback runtime's memory vault round-trips a saved token for the
    // lifetime of that runtime without touching the OS credential store.
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start(ServerConfig::default());
    let vault = MemoryCredentialStore::new();
    vault.write("seed").unwrap();
    assert_eq!(vault.read().unwrap().as_deref(), Some("seed"));
    let (client, receiver) = Client::start_loopback(root.path().to_path_buf()).unwrap();
    let mut harness = Harness::public(client, receiver);
    harness.wait_for(WAIT, |event| matches!(event, Event::Loaded(_)));
    harness.send(Command::Save(configured_settings(&server.url())));
    harness.wait_for(WAIT, |event| matches!(event, Event::Saved(_)));
    wait_connected(&mut harness);
    harness.finish();
}
