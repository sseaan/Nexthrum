//! Stream-path benchmark harness (baseline 527b020, `nexthrum-ffi`).
//!
//! Copied into an isolated `git archive 527b020` checkout and built against the
//! old public `BridgeService` + `poll_event` API. Storage is process-local temp
//! SQLite and the Gotify server binds only to 127.0.0.1; no real app data,
//! Keychain, or real server is touched.

mod common;

use chrono::{SecondsFormat, Utc};
use nexthrum_ffi::{BridgeEvent, BridgeService, BridgeSettings, ConnectionState};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use common::{
    build_burst, collect_environment, ensure_temp_root, median, path_to_string, settings_path_in,
    settings_token_scrubbed, start_server, stats, write_report_json, Burst, BurstConfig,
    Environment, IsolationReport, Stats, DND_END, DND_START, RETENTION_DAYS, SETTINGS_TOKEN,
};

#[derive(Clone)]
struct Config {
    commit: String,
    messages: usize,
    duplicate_every: usize,
    rounds: usize,
    warmup: usize,
    poll_intervals_ms: Vec<u64>,
    rustc_version: String,
    output: PathBuf,
}

#[derive(Serialize)]
struct VariantConfig {
    rounds: usize,
    warmup_rounds: usize,
    trigger_phases_ms: Vec<u64>,
}

#[derive(Serialize)]
struct RoundResult {
    round: usize,
    poll_interval_ms: u64,
    configured_phase_ms: u64,
    actual_phase_ms: f64,
    total_ms: f64,
    first_event_ms: f64,
    last_event_ms: f64,
    snapshot_call_ms: f64,
    poll_ticks: u64,
    poll_calls: u64,
    message_events: u64,
    duplicate_events: u64,
    host_unique_messages: usize,
    host_unread_count: i64,
    snapshot_messages: usize,
    snapshot_unread_count: i64,
    snapshot_unique_ids: usize,
    snapshot_all_unread: bool,
    snapshot_ids_match: bool,
    settings_token_scrubbed: bool,
    startup_poll_ticks: u64,
    startup_events: u64,
    validation_failures: Vec<String>,
    valid: bool,
}

#[derive(Serialize)]
struct Summary {
    total_ms: Stats,
    first_event_ms: Stats,
    last_event_ms: Stats,
    snapshot_call_ms: Stats,
    poll_ticks_median: f64,
    poll_calls_median: f64,
}

#[derive(Serialize)]
struct VariantReport {
    variant: String,
    polling_interval_ms: u64,
    config: VariantConfig,
    warmup_ms: Option<f64>,
    rounds: Vec<RoundResult>,
    summary: Summary,
    validated: bool,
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
    variants: Vec<VariantReport>,
    validated: bool,
    isolation: IsolationReport,
}

#[derive(Default)]
struct HostState {
    ids: Vec<i64>,
    seen: HashSet<i64>,
    unread: i64,
    message_events: u64,
    duplicate_events: u64,
    total_events: u64,
    errors: Vec<String>,
    first_message_at: Option<Instant>,
    last_message_at: Option<Instant>,
}

impl HostState {
    fn handle_event(&mut self, event: BridgeEvent, now: Instant) {
        self.total_events += 1;
        if let Some(error) = &event.error {
            self.errors.push(error.clone());
        }
        // Mirrors MacSettingsPolicy.shouldReplaceUnreadCount in AppModel.
        if event.message.is_some()
            || event.error.is_some()
            || event.state == ConnectionState::Connecting
        {
            self.unread = event.unread_count;
        }
        if let Some(message) = event.message {
            self.message_events += 1;
            if self.first_message_at.is_none() {
                self.first_message_at = Some(now);
            }
            self.last_message_at = Some(now);
            if !self.seen.insert(message.id) {
                self.duplicate_events += 1;
            }
            // Mirrors AppModel.pollEvents: removeAll { id == ... } + insert(at: 0).
            if let Some(position) = self.ids.iter().position(|id| *id == message.id) {
                self.ids.remove(position);
            }
            self.ids.insert(0, message.id);
        }
    }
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
    if config.poll_intervals_ms.is_empty() {
        return Err("--poll-intervals needs at least one interval".into());
    }

    let burst = build_burst(config.messages, config.duplicate_every);
    let mut variants = Vec::new();
    let mut all_valid = true;

    for poll_ms in &config.poll_intervals_ms {
        let poll_interval = Duration::from_millis(*poll_ms);
        let phases: Vec<u64> = (0..config.rounds)
            .map(|round| (round as u64 * poll_ms) / config.rounds as u64)
            .collect();

        let mut warmup_ms = None;
        for _ in 0..config.warmup {
            let warmup = run_round(&burst, poll_interval, *poll_ms, 0, 0)?;
            if !warmup.valid {
                return Err(format!(
                    "warmup for poll {}ms failed validation: {}",
                    poll_ms,
                    warmup.validation_failures.join("; ")
                ));
            }
            warmup_ms = Some(warmup.total_ms);
        }

        let mut rounds = Vec::with_capacity(config.rounds);
        for (index, phase) in phases.iter().enumerate() {
            let result = run_round(&burst, poll_interval, *poll_ms, index + 1, *phase)?;
            if !result.valid {
                all_valid = false;
            }
            rounds.push(result);
        }

        let validated = rounds.iter().all(|round| round.valid);
        variants.push(VariantReport {
            variant: format!("simulated_old_host_poll_{}ms", poll_ms),
            polling_interval_ms: *poll_ms,
            config: VariantConfig {
                rounds: config.rounds,
                warmup_rounds: config.warmup,
                trigger_phases_ms: phases,
            },
            warmup_ms,
            summary: summarize(&rounds),
            rounds,
            validated,
        });
    }

    let report = Report {
        schema: "nexthrum-stream-benchmark-v1",
        generated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        commit: config.commit.clone(),
        mode: "baseline",
        implementation: "git archive 527b020 nexthrum-ffi BridgeService + poll_event; simulates AppModel timer drain, MacSettingsPolicy unread rule, remove/insert host list, initial + final authoritative snapshot",
        simulation_note: "simulates the old host receive path (poll_event cadence + snapshot); does not measure UI frame time or rendering latency",
        environment: collect_environment(&config.rustc_version),
        burst: burst.config(config.duplicate_every),
        variants,
        validated: all_valid,
        isolation: IsolationReport {
            server_bind: "127.0.0.1:0 (loopback only)".into(),
            storage: "process tempdir SQLite + settings.json only".into(),
            token_persisted: false,
            keychain_accessed: false,
            real_server_accessed: false,
        },
    };

    let json = serde_json::to_string_pretty(&report)
        .map_err(|error| format!("serialize report: {error}"))?;
    write_report_json(&config.output, &json)?;

    if !all_valid {
        return Err("one or more rounds failed validation (see report JSON)".into());
    }
    Ok(())
}

fn run_round(
    burst: &Burst,
    poll_interval: Duration,
    poll_interval_ms: u64,
    round: usize,
    configured_phase_ms: u64,
) -> Result<RoundResult, String> {
    let tempdir = tempfile::Builder::new()
        .prefix("nexthrum-stream-bench-")
        .tempdir_in(std::env::temp_dir())
        .map_err(|error| format!("create tempdir: {error}"))?;
    let root = tempdir.path();
    ensure_temp_root(root)?;
    let database_path = root.join("nexthrum_messages.db");
    let settings_path = settings_path_in(root);

    let server = start_server(burst.frames.clone())?;
    if !server.address.ip().is_loopback() {
        return Err(format!(
            "server bound to non-loopback address {}",
            server.address
        ));
    }

    let service = BridgeService::new();
    service
        .set_storage_paths(
            path_to_string(&database_path),
            path_to_string(&settings_path),
        )
        .map_err(|error| format!("set_storage_paths: {error:?}"))?;

    let settings = BridgeSettings {
        server_url: format!("http://{}", server.address),
        client_token: SETTINGS_TOKEN.into(),
        auto_start: false,
        history_retention_days: RETENTION_DAYS,
        do_not_disturb_start: DND_START.into(),
        do_not_disturb_end: DND_END.into(),
    };

    // AppModel-style startup: persist settings (token scrubbed by storage),
    // load settings (token remains empty), read the initial snapshot, then
    // inject the credential from the host vault and start the stream.
    service
        .set_settings(settings.clone())
        .map_err(|error| format!("set_settings: {error:?}"))?;
    let loaded = service
        .load_settings()
        .map_err(|error| format!("load_settings: {error:?}"))?
        .ok_or_else(|| "load_settings returned None".to_string())?;
    if loaded.client_token != "" {
        return Err("settings loader returned a persisted token".into());
    }
    if loaded.server_url != settings.server_url {
        return Err("loaded server_url does not match temp loopback server".into());
    }
    let initial_snapshot = service
        .get_message_snapshot()
        .map_err(|error| format!("initial get_message_snapshot: {error:?}"))?;
    if !initial_snapshot.messages.is_empty() || initial_snapshot.unread_count != 0 {
        return Err(format!(
            "initial snapshot not empty: messages={} unread={}",
            initial_snapshot.messages.len(),
            initial_snapshot.unread_count
        ));
    }
    service
        .set_settings(settings)
        .map_err(|error| format!("set_settings(token re-injected): {error:?}"))?;

    let startup_started = Instant::now();
    service
        .start_connection()
        .map_err(|error| format!("start_connection: {error:?}"))?;
    let mut tick_boundary = startup_started + poll_interval;
    let mut startup_poll_ticks = 0u64;
    let mut startup_events = 0u64;
    let mut startup_errors = Vec::new();
    let mut connected = false;
    let startup_deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let now = Instant::now();
        if tick_boundary > now {
            thread::sleep(tick_boundary - now);
        }
        startup_poll_ticks += 1;
        loop {
            match service.poll_event() {
                Some(event) => {
                    startup_events += 1;
                    if let Some(error) = &event.error {
                        startup_errors.push(error.clone());
                    }
                    if event.state == ConnectionState::Connected {
                        connected = true;
                    }
                    if event.state == ConnectionState::Disconnected && event.error.is_some() {
                        return Err(format!("disconnected before burst: {:?}", startup_errors));
                    }
                }
                None => break,
            }
        }
        if connected {
            break;
        }
        if Instant::now() >= startup_deadline {
            return Err(format!(
                "timed out waiting for Connected (startup errors: {:?})",
                startup_errors
            ));
        }
        tick_boundary += poll_interval;
    }

    let last_tick_boundary = tick_boundary;
    let mut next_tick = tick_boundary + poll_interval;
    let trigger_at = last_tick_boundary + Duration::from_millis(configured_phase_ms);
    let now = Instant::now();
    if trigger_at > now {
        thread::sleep(trigger_at - now);
    }
    let trigger_instant = Instant::now();
    let actual_phase_ms = trigger_instant
        .duration_since(last_tick_boundary)
        .as_secs_f64()
        * 1000.0;
    server.release_burst();

    let mut host = HostState::default();
    let mut poll_ticks = 0u64;
    let mut poll_calls = 0u64;
    let burst_deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let now = Instant::now();
        if next_tick > now {
            thread::sleep(next_tick - now);
        }
        poll_ticks += 1;
        loop {
            poll_calls += 1;
            match service.poll_event() {
                Some(event) => host.handle_event(event, Instant::now()),
                None => break,
            }
        }
        if host.message_events >= burst.total_frames as u64 {
            break;
        }
        if Instant::now() >= burst_deadline {
            return Err(format!(
                "timed out waiting for burst events: got {} of {} (errors: {:?})",
                host.message_events, burst.total_frames, host.errors
            ));
        }
        next_tick += poll_interval;
    }

    let first_event_ms = host
        .first_message_at
        .ok_or_else(|| "no message events consumed".to_string())?
        .duration_since(trigger_instant)
        .as_secs_f64()
        * 1000.0;
    let last_event_ms = host
        .last_message_at
        .ok_or_else(|| "no message events consumed".to_string())?
        .duration_since(trigger_instant)
        .as_secs_f64()
        * 1000.0;

    let snapshot_started = Instant::now();
    let snapshot = service
        .get_message_snapshot()
        .map_err(|error| format!("final get_message_snapshot: {error:?}"))?;
    let snapshot_call_ms = snapshot_started.elapsed().as_secs_f64() * 1000.0;
    let total_ms = trigger_instant.elapsed().as_secs_f64() * 1000.0;

    let token_scrubbed = settings_token_scrubbed(&settings_path);
    let expected_ids: BTreeSet<i64> = (1..=burst.unique as i64).collect();
    let expected_id_set: HashSet<i64> = (1..=burst.unique as i64).collect();
    let snapshot_ids: BTreeSet<i64> = snapshot.messages.iter().map(|message| message.id).collect();
    let snapshot_unique_ids = snapshot_ids.len();
    let snapshot_ids_match = snapshot_ids == expected_ids;
    let snapshot_all_unread = snapshot.messages.iter().all(|message| !message.read);

    let mut validation_failures = Vec::new();
    if snapshot.messages.len() != burst.unique {
        validation_failures.push(format!(
            "snapshot message count {} != expected {}",
            snapshot.messages.len(),
            burst.unique
        ));
    }
    if snapshot.unread_count != burst.unique as i64 {
        validation_failures.push(format!(
            "snapshot unread count {} != expected {}",
            snapshot.unread_count, burst.unique
        ));
    }
    if snapshot_unique_ids != snapshot.messages.len() {
        validation_failures.push(format!(
            "snapshot contains duplicate ids: rows={} unique={}",
            snapshot.messages.len(),
            snapshot_unique_ids
        ));
    }
    if !snapshot_ids_match {
        validation_failures.push("snapshot ids do not match expected 1..=N".into());
    }
    if !snapshot_all_unread {
        validation_failures.push("snapshot contains a read message".into());
    }
    if host.message_events != burst.total_frames as u64 {
        validation_failures.push(format!(
            "host message events {} != sent frames {}",
            host.message_events, burst.total_frames
        ));
    }
    if host.duplicate_events != burst.duplicates as u64 {
        validation_failures.push(format!(
            "host duplicate events {} != expected {}",
            host.duplicate_events, burst.duplicates
        ));
    }
    if host.seen.len() != burst.unique {
        validation_failures.push(format!(
            "host unique messages {} != expected {}",
            host.seen.len(),
            burst.unique
        ));
    }
    if host.seen != expected_id_set {
        validation_failures.push("host seen ids do not match expected 1..=N".into());
    }
    if host.ids.len() != burst.unique {
        validation_failures.push(format!(
            "host list length {} != expected {}",
            host.ids.len(),
            burst.unique
        ));
    }
    if host.unread != burst.unique as i64 {
        validation_failures.push(format!(
            "host unread {} != expected {}",
            host.unread, burst.unique
        ));
    }
    if !host.errors.is_empty() {
        validation_failures.push(format!("backend event errors: {:?}", host.errors));
    }
    if !startup_errors.is_empty() {
        validation_failures.push(format!("startup event errors: {:?}", startup_errors));
    }
    if !token_scrubbed {
        validation_failures.push("settings token was not scrubbed".into());
    }
    let valid = validation_failures.is_empty();

    service.stop_connection();
    drop(service);
    drop(server);

    Ok(RoundResult {
        round,
        poll_interval_ms,
        configured_phase_ms,
        actual_phase_ms,
        total_ms,
        first_event_ms,
        last_event_ms,
        snapshot_call_ms,
        poll_ticks,
        poll_calls,
        message_events: host.message_events,
        duplicate_events: host.duplicate_events,
        host_unique_messages: host.seen.len(),
        host_unread_count: host.unread,
        snapshot_messages: snapshot.messages.len(),
        snapshot_unread_count: snapshot.unread_count,
        snapshot_unique_ids,
        snapshot_all_unread,
        snapshot_ids_match,
        settings_token_scrubbed: token_scrubbed,
        startup_poll_ticks,
        startup_events,
        validation_failures,
        valid,
    })
}

fn summarize(rounds: &[RoundResult]) -> Summary {
    let totals: Vec<f64> = rounds.iter().map(|round| round.total_ms).collect();
    let firsts: Vec<f64> = rounds.iter().map(|round| round.first_event_ms).collect();
    let lasts: Vec<f64> = rounds.iter().map(|round| round.last_event_ms).collect();
    let snapshots: Vec<f64> = rounds.iter().map(|round| round.snapshot_call_ms).collect();
    let poll_ticks: Vec<f64> = rounds.iter().map(|round| round.poll_ticks as f64).collect();
    let poll_calls: Vec<f64> = rounds.iter().map(|round| round.poll_calls as f64).collect();
    Summary {
        total_ms: stats(&totals),
        first_event_ms: stats(&firsts),
        last_event_ms: stats(&lasts),
        snapshot_call_ms: stats(&snapshots),
        poll_ticks_median: median(&poll_ticks),
        poll_calls_median: median(&poll_calls),
    }
}

fn parse_args() -> Result<Config, String> {
    let mut commit = "527b020".to_string();
    let mut messages = 500usize;
    let mut duplicate_every = 10usize;
    let mut rounds = 5usize;
    let mut warmup = 1usize;
    let mut poll_intervals_ms = vec![200u64, 1u64];
    let mut rustc_version = "unknown".to_string();
    let mut output: Option<PathBuf> = None;

    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match flag.as_str() {
            "--commit" => commit = value()?,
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
            "--poll-intervals" => {
                let text = value()?;
                let mut intervals = Vec::new();
                for part in text.split(',') {
                    let interval: u64 = part
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid --poll-intervals value: {part}"))?;
                    if interval == 0 || interval > 5000 {
                        return Err(format!(
                            "--poll-intervals values must be in 1..=5000 ms: {interval}"
                        ));
                    }
                    intervals.push(interval);
                }
                poll_intervals_ms = intervals;
            }
            "--rustc-version" => rustc_version = value()?,
            "--output" => output = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    let output = output.ok_or_else(|| "--output is required".to_string())?;
    Ok(Config {
        commit,
        messages,
        duplicate_every,
        rounds,
        warmup,
        poll_intervals_ms,
        rustc_version,
        output,
    })
}
