//! Shared benchmark infrastructure: loopback Gotify WebSocket/HTTP server,
//! burst generator, environment reporting, and temp-data isolation helpers.
//!
//! Both the baseline (`nexthrum-ffi` BridgeService) and new (`nexthrum-client`
//! Client) harnesses compile this same file into their isolated checkouts.

use base64::Engine;
use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use serde::Serialize;
use sha1::{Digest, Sha1};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const SETTINGS_TOKEN: &str = "bench-token";
pub const RETENTION_DAYS: u32 = 7;
pub const SNAPSHOT_LIMIT: usize = 1000;
/// Equal start/end means DND is never active, keeping notification behavior
/// deterministic regardless of the wall-clock time when the benchmark runs.
pub const DND_START: &str = "00:00";
pub const DND_END: &str = "00:00";

#[derive(Serialize)]
pub struct Environment {
    pub os: String,
    pub arch: String,
    pub os_version: String,
    pub cpu: String,
    pub rustc: String,
    pub profile: String,
}

#[derive(Serialize)]
pub struct BurstConfig {
    pub messages: usize,
    pub duplicates: usize,
    pub duplicate_every: usize,
    pub total_frames: usize,
    pub retention_days: u32,
    pub snapshot_limit: usize,
    pub do_not_disturb: &'static str,
}

#[derive(Serialize)]
pub struct IsolationReport {
    pub server_bind: String,
    pub storage: &'static str,
    pub token_persisted: bool,
    pub keychain_accessed: bool,
    pub real_server_accessed: bool,
}

#[derive(Serialize)]
pub struct Stats {
    pub min_ms: f64,
    pub median_ms: f64,
    pub max_ms: f64,
}

pub struct Burst {
    pub frames: Arc<Vec<u8>>,
    pub unique: usize,
    pub duplicates: usize,
    pub total_frames: usize,
}

impl Burst {
    pub fn config(&self, duplicate_every: usize) -> BurstConfig {
        BurstConfig {
            messages: self.unique,
            duplicates: self.duplicates,
            duplicate_every,
            total_frames: self.total_frames,
            retention_days: RETENTION_DAYS,
            snapshot_limit: SNAPSHOT_LIMIT,
            do_not_disturb: "00:00-00:00 (disabled)",
        }
    }
}

pub struct ServerShared {
    burst: Arc<Vec<u8>>,
    start_gate: (Mutex<bool>, Condvar),
    stop: AtomicBool,
}

impl ServerShared {
    fn release_burst(&self) {
        let (lock, condvar) = &self.start_gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
}

pub struct ServerHandle {
    pub address: SocketAddr,
    shared: Arc<ServerShared>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ServerHandle {
    pub fn release_burst(&self) {
        self.shared.release_burst();
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.release_burst();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

pub fn start_server(burst: Arc<Vec<u8>>) -> Result<ServerHandle, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("bind loopback server: {error}"))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("server local_addr: {error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("server set_nonblocking: {error}"))?;
    let shared = Arc::new(ServerShared {
        burst,
        start_gate: (Mutex::new(false), Condvar::new()),
        stop: AtomicBool::new(false),
    });
    let thread_shared = Arc::clone(&shared);
    let thread = thread::spawn(move || {
        while !thread_shared.stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _peer)) => {
                    let connection_shared = Arc::clone(&thread_shared);
                    thread::spawn(move || handle_connection(stream, connection_shared));
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    Ok(ServerHandle {
        address,
        shared,
        thread: Some(thread),
    })
}

fn handle_connection(mut stream: TcpStream, shared: Arc<ServerShared>) {
    // Accepted sockets can inherit non-blocking mode on some platforms.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let request = read_http_request(&mut stream);
    if request.is_empty() {
        return;
    }
    let text = String::from_utf8_lossy(&request);
    let first_line = text.lines().next().unwrap_or("");
    let path = first_line.split_whitespace().nth(1).unwrap_or("/");
    if path.starts_with("/stream") {
        let Some(key) = text.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("sec-websocket-key") {
                Some(value.trim().to_string())
            } else {
                None
            }
        }) else {
            return;
        };
        let mut hasher = Sha1::new();
        hasher.update(key.as_bytes());
        hasher.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
        let accept = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        if stream.write_all(response.as_bytes()).is_err() {
            return;
        }
        let _ = stream.flush();
        {
            let (lock, condvar) = &shared.start_gate;
            let mut started = lock.lock().unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !*started && !shared.stop.load(Ordering::SeqCst) {
                let (guard, timeout) = condvar
                    .wait_timeout(started, Duration::from_millis(50))
                    .unwrap();
                started = guard;
                if timeout.timed_out() && Instant::now() >= deadline {
                    return;
                }
            }
            if !*started || shared.stop.load(Ordering::SeqCst) {
                return;
            }
        }
        if stream.write_all(&shared.burst).is_err() {
            return;
        }
        let _ = stream.flush();
        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
        let mut buffer = [0u8; 512];
        while !shared.stop.load(Ordering::SeqCst) {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) if error.kind() == ErrorKind::TimedOut => {}
                Err(_) => break,
            }
        }
    } else if path.starts_with("/application") {
        let body = r#"[{"id":1,"name":"Bench"}]"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(response.as_bytes());
    } else if path.starts_with("/version") {
        let body = r#"{"version":"bench"}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(response.as_bytes());
    } else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
}

fn read_http_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                data.extend_from_slice(&buffer[..read]);
                if data.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
                if data.len() > 32 * 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    data
}

/// Build the fixed burst: each message id 1..=N is sent once in order, and every
/// `duplicate_every`-th message is resent immediately afterwards. The last frame
/// is always a unique message (the final id is never duplicated), so a snapshot
/// containing all N unique ids also proves every duplicate frame was processed.
pub fn build_burst(unique: usize, duplicate_every: usize) -> Burst {
    let now = Utc::now();
    let base = now - ChronoDuration::seconds(unique as i64 + 60);
    let mut frames = Vec::new();
    let mut duplicates = 0usize;
    let mut total_frames = 0usize;
    for id in 1..=unique {
        let date = (base + ChronoDuration::seconds(id as i64))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        let payload = serde_json::json!({
            "id": id as i64,
            "appid": (id % 3) as i64 + 1,
            "message": format!("流式基准正文 #{id} — stream benchmark body payload 0123456789"),
            "title": format!("消息 {id} / message {id}"),
            "priority": 3,
            "date": date,
        })
        .to_string();
        append_text_frame(&mut frames, &payload);
        total_frames += 1;
        if id != unique && id % duplicate_every == 0 {
            append_text_frame(&mut frames, &payload);
            total_frames += 1;
            duplicates += 1;
        }
    }
    Burst {
        frames: Arc::new(frames),
        unique,
        duplicates,
        total_frames,
    }
}

fn append_text_frame(buffer: &mut Vec<u8>, payload: &str) {
    let bytes = payload.as_bytes();
    buffer.push(0x81);
    if bytes.len() < 126 {
        buffer.push(bytes.len() as u8);
    } else if bytes.len() <= u16::MAX as usize {
        buffer.push(126);
        buffer.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    } else {
        buffer.push(127);
        buffer.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    }
    buffer.extend_from_slice(bytes);
}

pub fn collect_environment(rustc_version: &str) -> Environment {
    let os_version = command_output("/usr/bin/sw_vers", &["-productVersion"])
        .or_else(|| command_output("/usr/bin/uname", &["-r"]))
        .unwrap_or_else(|| "unknown".into());
    let cpu = command_output("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"])
        .unwrap_or_else(|| "unknown".into());
    Environment {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os_version,
        cpu,
        rustc: rustc_version.to_string(),
        profile: if cfg!(debug_assertions) {
            "debug".into()
        } else {
            "release".into()
        },
    }
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?.trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

pub fn stats(values: &[f64]) -> Stats {
    let mut sorted = values.to_vec();
    sorted.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    Stats {
        min_ms: sorted.first().copied().unwrap_or(0.0),
        median_ms: median(&sorted),
        max_ms: sorted.last().copied().unwrap_or(0.0),
    }
}

pub fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    }
}

pub fn ensure_temp_root(root: &Path) -> Result<(), String> {
    let temp_root = std::env::temp_dir();
    if !root.starts_with(&temp_root) {
        return Err(format!(
            "refusing to run outside temp directory: root={root:?} temp={temp_root:?}"
        ));
    }
    Ok(())
}

pub fn settings_path_in(root: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        root.join("nexthrum_data").join("settings.json")
    }
    #[cfg(not(target_os = "windows"))]
    {
        root.join("settings.json")
    }
}

pub fn settings_token_scrubbed(settings_path: &Path) -> bool {
    let settings_text = std::fs::read_to_string(settings_path).unwrap_or_default();
    let persisted_token_empty = serde_json::from_str::<serde_json::Value>(&settings_text)
        .ok()
        .and_then(|value| {
            value
                .get("client_token")
                .and_then(|token| token.as_str())
                .map(|token| token.is_empty())
        })
        .unwrap_or(false);
    persisted_token_empty && !settings_text.contains(SETTINGS_TOKEN)
}

pub fn write_report_json(path: &Path, json: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create output directory: {error}"))?;
    }
    std::fs::write(path, format!("{json}\n")).map_err(|error| format!("write report: {error}"))
}

#[allow(dead_code)]
pub fn path_to_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
