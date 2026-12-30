//! Stream-path benchmark harness (new `nexthrum-client` runtime).
//!
//! Copied into an isolated workspace snapshot of the working tree and built
//! against the public `nexthrum_client::Client::start_loopback` +
//! `Command::Save(AppSettings)` event channel API. Storage lives in a process
//! tempdir, credentials are the runtime's in-memory vault (never Keychain), and
//! the Gotify server binds only to 127.0.0.1; loopback policy rejects anything
//! else. Timings measure runtime processing + channel delivery to the final
//! authoritative snapshot event, not UI frame time.

mod common;

use async_channel::Receiver;
use chrono::{SecondsFormat, Utc};
use nexthrum_client::{AppSettings, Client, Command, Connection, Event, MessageSnapshot};
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::{
    build_burst, collect_environment, ensure_temp_root, median, settings_path_in,
    settings_token_scrubbed, start_server, stats, write_report_json, Burst, BurstConfig,
    Environment, IsolationReport, Stats, DND_END, DND_START, RETENTION_DAYS, SETTINGS_TOKEN,
};

#[derive(Clone)]
struct Config {
    revision: String,
    messages: usize,
    duplicate_every: usize,
    rounds: usize,
    warmup: usize,
    rustc_version: String,
    output: PathBuf,
}

struct ConsumerState {
    connected: bool,
    channel_closed: bool,
    errors: Vec<String>,
    connection_errors: Vec<String>,
    connection_events: u64,
    applications_events: u64,
    loaded_events: u64,
    saved_events: u64,
    burst_active: bool,
    done_at: Option<Instant>,
    final_snapshot: Option<MessageSnapshot>,
    notify_events_burst: u64,
    snapshot_events_burst: u64,
    first_notify_burst_at: Option<Instant>,
    last_notify_burst_at: Option<Instant>,
    first_snapshot_burst_at: Option<Instant>,
}

impl ConsumerState {
    fn new() -> Self {
        Self {
            connected: false,
            channel_closed: false,
            errors: Vec::new(),
            connection_errors: Vec::new(),
            connection_events: 0,
            applications_events: 0,
            loaded_events: 0,
            saved_events: 0,
            burst_active: false,
            done_at: None,
            final_snapshot: None,
            notify_events_burst: 0,
            snapshot_events_burst: 0,
            first_notify_burst_at: None,
            last_notify_burst_at: None,
            first_snapshot_burst_at: None,
        }
    }
}

struct ConsumerShared {
    state: Mutex<ConsumerState>,
    condvar: Condvar,
}

#[derive(Serialize)]
struct RoundResult {
    round: usize,
    total_ms: f64,
    first_notify_ms: Option<f64>,
    last_notify_ms: Option<f64>,
    first_snapshot_ms: f64,
    notify_events: u64,
    snapshot_events: u64,
    final_snapshot_messages: usize,
    final_snapshot_unread_count: i64,
    final_snapshot_unique_ids: usize,
    final_snapshot_all_unread: bool,
    final_snapshot_ids_match: bool,
    settings_token_scrubbed: bool,
    connection_events_startup: u64,
    applications_events_total: u64,
    validation_failures: Vec<String>,
    valid: bool,
}

#[derive(Serialize)]
struct Summary {
    total_ms: Stats,
    first_snapshot_ms: Stats,
    first_notify_ms: Option<Stats>,
    last_notify_ms: Option<Stats>,
    notify_events_median: f64,
    snapshot_events_median: f64,
}

#[derive(Serialize)]
struct Report {
    schema: &'static str,
    generated_at: String,
    commit: String,
    mode: &'static str,
    implementation: &'static str,
    simulation_note: &'static str,
    environment: Environment,
    burst: BurstConfig,
    warmup_ms: Option<f64>,
    rounds: Vec<RoundResult>,
    summary: Summary,
    validated: bool,
    isolation: IsolationReport,
}

fn main() {
    match run() {
        Ok(()) => {}
        Err(error) => {
            eprintln!("stream benchmark failed: {error}");
            std::process::exit(1);
        }
    }
}

fn run() -> Result<(), String> {
    let config = parse_args()?;
    if config.messages == 0 || config.messages > common::SNAPSHOT_LIMIT {
        return Err(format!(
            "--messages must be in 1..={} so the final snapshot is not truncated",
            common::SNAPSHOT_LIMIT
        ));
    }
    if config.duplicate_every < 2 {
        return Err("--duplicate-every must be >= 2".into());
    }
    if config.rounds == 0 {
        return Err("--rounds must be >= 1".into());
    }

    let burst = build_burst(config.messages, config.duplicate_every);
    let mut warmup_ms = None;
    for _ in 0..config.warmup {
        let warmup = run_round(&burst, 0)?;
        if !warmup.valid {
            return Err(format!(
                "warmup failed validation: {}",
                warmup.validation_failures.join("; ")
            ));
        }
        warmup_ms = Some(warmup.total_ms);
    }

    let mut rounds = Vec::with_capacity(config.rounds);
    for index in 0..config.rounds {
        rounds.push(run_round(&burst, index + 1)?);
    }
    let validated = rounds.iter().all(|round| round.valid);
    let summary = summarize(&rounds);

    let report = Report {
        schema: "nexthrum-stream-benchmark-v1",
        generated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        commit: config.revision.clone(),
        mode: "new",
        implementation: "nexthrum-client Client::start_loopback(root) + Command::Save(AppSettings), async_channel Event consumer draining immediately (no polling), final authority from Event::Snapshot after last unique frame",
        simulation_note: "measures new shared runtime processing + push-channel delivery to the final authoritative snapshot; not UI frame time or rendering latency",
        environment: collect_environment(&config.rustc_version),
        burst: burst.config(config.duplicate_every),
        warmup_ms,
        rounds,
        summary,
        validated,
        isolation: IsolationReport {
            server_bind: "127.0.0.1:0 (loopback only, NetworkPolicy::Loopback127)".into(),
            storage: "process tempdir SQLite + settings.json only; in-memory credential vault"
                .into(),
            token_persisted: false,
            keychain_accessed: false,
            real_server_accessed: false,
        },
    };

    let json = serde_json::to_string_pretty(&report)
        .map_err(|error| format!("serialize report: {error}"))?;
    write_report_json(&config.output, &json)?;

    if !validated {
        return Err("one or more rounds failed validation (see report JSON)".into());
    }
    Ok(())
}

fn run_round(burst: &Burst, round: usize) -> Result<RoundResult, String> {
    let tempdir = tempfile::Builder::new()
        .prefix("nexthrum-stream-bench-new-")
        .tempdir_in(std::env::temp_dir())
        .map_err(|error| format!("create tempdir: {error}"))?;
    let root = tempdir.path();
    ensure_temp_root(root)?;
    let settings_path = settings_path_in(root);
    let server = start_server(burst.frames.clone())?;
    if !server.address.ip().is_loopback() {
        return Err(format!(
            "server bound to non-loopback address {}",
            server.address
        ));
    }

    let (client, events) = Client::start_loopback(root.to_path_buf())
        .map_err(|error| format!("Client::start_loopback: {error}"))?;
    let shared = Arc::new(ConsumerShared {
        state: Mutex::new(ConsumerState::new()),
        condvar: Condvar::new(),
    });
    let consumer_shared = Arc::clone(&shared);
    let expected_unique = burst.unique;
    let consumer_thread = thread::spawn(move || {
        consumer_loop(events, consumer_shared, expected_unique);
    });

    let settings = AppSettings {
        server_url: format!("http://{}", server.address),
        client_token: SETTINGS_TOKEN.into(),
        auto_start: false,
        start_hidden: false,
        minimize_to_tray: false,
        history_retention_days: RETENTION_DAYS,
        do_not_disturb_start: DND_START.into(),
        do_not_disturb_end: DND_END.into(),
    };
    client
        .send(Command::Save(settings))
        .map_err(|error| format!("Command::Save: {error}"))?;

    let connected_deadline = Instant::now() + Duration::from_secs(15);
    {
        let mut state = shared.state.lock().unwrap();
        loop {
            if state.connected {
                break;
            }
            if !state.connection_errors.is_empty() {
                return Err(format!(
                    "connection failed before burst: {:?}",
                    state.connection_errors
                ));
            }
            if !state.errors.is_empty() {
                return Err(format!("runtime errors before burst: {:?}", state.errors));
            }
            if state.channel_closed {
                return Err("event channel closed before Connected".into());
            }
            let now = Instant::now();
            if now >= connected_deadline {
                return Err("timed out waiting for Event::Connection(Connected)".into());
            }
            let (next, _timeout) = shared
                .condvar
                .wait_timeout(state, connected_deadline - now)
                .unwrap();
            state = next;
        }
    }

    let trigger_instant;
    {
        let mut state = shared.state.lock().unwrap();
        trigger_instant = Instant::now();
        state.burst_active = true;
    }
    server.release_burst();

    let burst_deadline = Instant::now() + Duration::from_secs(60);
    let (final_snapshot, state_snapshot) = {
        let mut state = shared.state.lock().unwrap();
        loop {
            if state.done_at.is_some() {
                let snapshot = state
                    .final_snapshot
                    .clone()
                    .ok_or_else(|| "completion without final snapshot".to_string())?;
                break (snapshot, snapshot_state(&state));
            }
            if !state.errors.is_empty() {
                return Err(format!("runtime errors during burst: {:?}", state.errors));
            }
            if !state.connection_errors.is_empty() {
                return Err(format!(
                    "connection errors during burst: {:?}",
                    state.connection_errors
                ));
            }
            if state.channel_closed {
                return Err("event channel closed before final snapshot".into());
            }
            let now = Instant::now();
            if now >= burst_deadline {
                return Err(format!(
                    "timed out waiting for final snapshot: snapshot_events={} notify_events={}",
                    state.snapshot_events_burst, state.notify_events_burst
                ));
            }
            let (next, _timeout) = shared
                .condvar
                .wait_timeout(state, burst_deadline - now)
                .unwrap();
            state = next;
        }
    };
    let done_at = state_snapshot
        .done_at
        .ok_or_else(|| "missing completion timestamp".to_string())?;
    let total_ms = done_at.duration_since(trigger_instant).as_secs_f64() * 1000.0;
    let first_snapshot_ms = state_snapshot
        .first_snapshot_burst_at
        .ok_or_else(|| "missing first snapshot timestamp".to_string())?
        .duration_since(trigger_instant)
        .as_secs_f64()
        * 1000.0;
    let first_notify_ms = state_snapshot
        .first_notify_burst_at
        .map(|time| time.duration_since(trigger_instant).as_secs_f64() * 1000.0);
    let last_notify_ms = state_snapshot
        .last_notify_burst_at
        .map(|time| time.duration_since(trigger_instant).as_secs_f64() * 1000.0);

    let token_scrubbed = settings_token_scrubbed(&settings_path);
    let expected_ids: BTreeSet<i64> = (1..=burst.unique as i64).collect();
    let snapshot_ids: BTreeSet<i64> = final_snapshot
        .messages
        .iter()
        .map(|message| message.id)
        .collect();
    let snapshot_unique_ids = snapshot_ids.len();
    let snapshot_all_unread = final_snapshot.messages.iter().all(|message| !message.read);
    let snapshot_ids_match = snapshot_ids == expected_ids;

    let mut validation_failures = Vec::new();
    if final_snapshot.messages.len() != burst.unique {
        validation_failures.push(format!(
            "final snapshot message count {} != expected {}",
            final_snapshot.messages.len(),
            burst.unique
        ));
    }
    if final_snapshot.unread_count != burst.unique as i64 {
        validation_failures.push(format!(
            "final snapshot unread count {} != expected {}",
            final_snapshot.unread_count, burst.unique
        ));
    }
    if snapshot_unique_ids != final_snapshot.messages.len() {
        validation_failures.push(format!(
            "final snapshot contains duplicate ids: rows={} unique={}",
            final_snapshot.messages.len(),
            snapshot_unique_ids
        ));
    }
    if !snapshot_ids_match {
        validation_failures.push("final snapshot ids do not match expected 1..=N".into());
    }
    if !snapshot_all_unread {
        validation_failures.push("final snapshot contains a read message".into());
    }
    if !state_snapshot.errors.is_empty() {
        validation_failures.push(format!("runtime errors: {:?}", state_snapshot.errors));
    }
    if !state_snapshot.connection_errors.is_empty() {
        validation_failures.push(format!(
            "connection errors: {:?}",
            state_snapshot.connection_errors
        ));
    }
    if !token_scrubbed {
        validation_failures.push("settings token was not scrubbed".into());
    }
    let valid = validation_failures.is_empty();

    let _ = client.send(Command::Shutdown);
    drop(client);
    let _ = consumer_thread.join();
    drop(server);

    Ok(RoundResult {
        round,
        total_ms,
        first_notify_ms,
        last_notify_ms,
        first_snapshot_ms,
        notify_events: state_snapshot.notify_events_burst,
        snapshot_events: state_snapshot.snapshot_events_burst,
        final_snapshot_messages: final_snapshot.messages.len(),
        final_snapshot_unread_count: final_snapshot.unread_count,
        final_snapshot_unique_ids: snapshot_unique_ids,
        final_snapshot_all_unread: snapshot_all_unread,
        final_snapshot_ids_match: snapshot_ids_match,
        settings_token_scrubbed: token_scrubbed,
        connection_events_startup: state_snapshot.connection_events,
        applications_events_total: state_snapshot.applications_events,
        validation_failures,
        valid,
    })
}

struct StateSnapshot {
    done_at: Option<Instant>,
    notify_events_burst: u64,
    snapshot_events_burst: u64,
    first_notify_burst_at: Option<Instant>,
    last_notify_burst_at: Option<Instant>,
    first_snapshot_burst_at: Option<Instant>,
    errors: Vec<String>,
    connection_errors: Vec<String>,
    connection_events: u64,
    applications_events: u64,
}

fn snapshot_state(state: &ConsumerState) -> StateSnapshot {
    StateSnapshot {
        done_at: state.done_at,
        notify_events_burst: state.notify_events_burst,
        snapshot_events_burst: state.snapshot_events_burst,
        first_notify_burst_at: state.first_notify_burst_at,
        last_notify_burst_at: state.last_notify_burst_at,
        first_snapshot_burst_at: state.first_snapshot_burst_at,
        errors: state.errors.clone(),
        connection_errors: state.connection_errors.clone(),
        connection_events: state.connection_events,
        applications_events: state.applications_events,
    }
}

fn consumer_loop(events: Receiver<Event>, shared: Arc<ConsumerShared>, expected_unique: usize) {
    loop {
        match events.recv_blocking() {
            Ok(event) => {
                let now = Instant::now();
                let mut stop = false;
                {
                    let mut state = shared.state.lock().unwrap();
                    match event {
                        Event::Loaded(_) => state.loaded_events += 1,
                        Event::Saved(_) => state.saved_events += 1,
                        Event::SaveFailed(error) | Event::SearchFailed(error) => {
                            state.errors.push(error)
                        }
                        Event::Applications(_) => state.applications_events += 1,
                        Event::Connection(connection, reason) => {
                            state.connection_events += 1;
                            if connection == Connection::Connected {
                                state.connected = true;
                            }
                            if connection == Connection::Disconnected {
                                if let Some(reason) = reason {
                                    state.connection_errors.push(reason);
                                }
                            }
                        }
                        Event::Snapshot(snapshot) => {
                            if state.burst_active {
                                state.snapshot_events_burst += 1;
                                if state.first_snapshot_burst_at.is_none() {
                                    state.first_snapshot_burst_at = Some(now);
                                }
                                if snapshot.messages.len() == expected_unique
                                    && snapshot.unread_count == expected_unique as i64
                                {
                                    state.done_at = Some(now);
                                    state.final_snapshot = Some(snapshot);
                                    stop = true;
                                }
                            }
                        }
                        Event::Notify(_) => {
                            if state.burst_active {
                                state.notify_events_burst += 1;
                                if state.first_notify_burst_at.is_none() {
                                    state.first_notify_burst_at = Some(now);
                                }
                                state.last_notify_burst_at = Some(now);
                            }
                        }
                        Event::Error(error) => state.errors.push(error),
                        Event::Search { .. } | Event::Tested(_) => {}
                    }
                    shared.condvar.notify_all();
                }
                if stop {
                    break;
                }
            }
            Err(_) => {
                let mut state = shared.state.lock().unwrap();
                state.channel_closed = true;
                shared.condvar.notify_all();
                break;
            }
        }
    }
}

fn summarize(rounds: &[RoundResult]) -> Summary {
    let totals: Vec<f64> = rounds.iter().map(|round| round.total_ms).collect();
    let first_snapshots: Vec<f64> = rounds.iter().map(|round| round.first_snapshot_ms).collect();
    let first_notifies: Vec<f64> = rounds
        .iter()
        .filter_map(|round| round.first_notify_ms)
        .collect();
    let last_notifies: Vec<f64> = rounds
        .iter()
        .filter_map(|round| round.last_notify_ms)
        .collect();
    let notify_events: Vec<f64> = rounds
        .iter()
        .map(|round| round.notify_events as f64)
        .collect();
    let snapshot_events: Vec<f64> = rounds
        .iter()
        .map(|round| round.snapshot_events as f64)
        .collect();
    Summary {
        total_ms: stats(&totals),
        first_snapshot_ms: stats(&first_snapshots),
        first_notify_ms: if first_notifies.is_empty() {
            None
        } else {
            Some(stats(&first_notifies))
        },
        last_notify_ms: if last_notifies.is_empty() {
            None
        } else {
            Some(stats(&last_notifies))
        },
        notify_events_median: median(&notify_events),
        snapshot_events_median: median(&snapshot_events),
    }
}

fn parse_args() -> Result<Config, String> {
    let mut revision = "working-tree".to_string();
    let mut messages = 500usize;
    let mut duplicate_every = 10usize;
    let mut rounds = 5usize;
    let mut warmup = 1usize;
    let mut rustc_version = "unknown".to_string();
    let mut output: Option<PathBuf> = None;

    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match flag.as_str() {
            "--revision" => revision = value()?,
            "--messages" => {
                messages = value()?
                    .parse()
                    .map_err(|_| "invalid --messages".to_string())?
            }
            "--duplicate-every" => {
                duplicate_every = value()?
                    .parse()
                    .map_err(|_| "invalid --duplicate-every".to_string())?
            }
            "--rounds" => {
                rounds = value()?
                    .parse()
                    .map_err(|_| "invalid --rounds".to_string())?
            }
            "--warmup" => {
                warmup = value()?
                    .parse()
                    .map_err(|_| "invalid --warmup".to_string())?
            }
            "--rustc-version" => rustc_version = value()?,
            "--output" => output = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    let output = output.ok_or_else(|| "--output is required".to_string())?;
    Ok(Config {
        revision,
        messages,
        duplicate_every,
        rounds,
        warmup,
        rustc_version,
        output,
    })
}
