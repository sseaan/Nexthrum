//! Deterministic storage baseline benchmark (core + storage, existing deps only).

use chrono::{DateTime, Utc};
use nexthrum_core::message_service::{
    get_message_snapshot, get_unread_count, mark_message_read_snapshot, receive_message,
    search_messages, MessageRepository,
};
use nexthrum_core::{AppSettings, GotifyMessage};
use nexthrum_storage::{SqliteMessageRepository, StoragePaths};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const UNREAD_PER_100: i64 = 35;
const APP_COUNT: i64 = 200;
const SPAN_DAYS: i64 = 90;
const COMMON_QUERY: &str = "DEPLOY";
const NO_RESULT_QUERY: &str = "no-such-term-zzz-9f3a7c";
const DND_MINUTE: u32 = 12 * 60;
const TITLES: [&str; 8] = [
    "Deploy finished",
    "构建完成 build ok",
    "Nightly report",
    "磁盘告警 disk alert",
    "Deploy failed",
    "用户反馈 user feedback",
    "回滚完成 rollback done",
    "系统通知 system notice",
];
const BODIES: [&str; 8] = [
    "production deploy rollout completed 部署完成",
    "构建日志正常 build log ok",
    "nightly report: all systems healthy 夜间报告正常",
    "磁盘使用率 92%，请检查空间",
    "deploy script exited with code 1",
    "用户反馈：搜索与通知工作正常",
    "rollback completed 回滚完成",
    "系统通知：计划任务已运行",
];

struct Config {
    sizes: Vec<i64>,
    iterations: usize,
    warmup: usize,
    work_dir: PathBuf,
    temp_guard: Option<tempfile::TempDir>,
}
struct Dataset {
    size: i64,
    anchor: i64,
    template: PathBuf,
    unread: i64,
    newest_unread: i64,
    dup_target: i64,
    dup_received: String,
    reused: bool,
}

fn ensure(cond: bool, msg: impl Into<String>) -> R<()> {
    if cond {
        Ok(())
    } else {
        Err(msg.into().into())
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn iso(secs: i64) -> String {
    DateTime::<Utc>::from_timestamp(secs, 0)
        .unwrap()
        .to_rfc3339()
}

fn is_unread(id: i64) -> bool {
    (id - 1).rem_euclid(100) < UNREAD_PER_100
}
fn expected_unread(size: i64) -> i64 {
    (size / 100) * UNREAD_PER_100 + (size % 100).min(UNREAD_PER_100)
}
fn newest_id(size: i64, unread: bool) -> i64 {
    (1..=size)
        .rev()
        .find(|&id| is_unread(id) == unread)
        .expect("matching dataset row")
}

fn timestamp_for_id(anchor: i64, size: i64, id: i64) -> String {
    let span = SPAN_DAYS * 86_400;
    let offset = if size <= 1 {
        0
    } else {
        span - span * (id - 1) / (size - 1)
    };
    iso(anchor - offset)
}

fn parse_args() -> R<Config> {
    let mut cfg = Config {
        sizes: vec![1000, 50_000],
        iterations: 31,
        warmup: 5,
        work_dir: PathBuf::new(),
        temp_guard: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("missing value for {arg}"))
        };
        match arg.as_str() {
            "--sizes" => {
                let raw = value()?;
                cfg.sizes = raw
                    .split(',')
                    .map(|p| p.trim().parse::<i64>().map_err(|e| e.to_string()))
                    .collect::<Result<_, _>>()?;
                ensure(
                    cfg.sizes.iter().all(|&size| size >= 36),
                    "dataset sizes must all be >= 36 (needs at least one read row)",
                )?;
            }
            "--iterations" => {
                cfg.iterations = value()?.parse()?;
                ensure(cfg.iterations > 0, "--iterations must be > 0")?;
            }
            "--warmup" => cfg.warmup = value()?.parse()?,
            "--work-dir" => cfg.work_dir = PathBuf::from(value()?),
            other => return Err(format!("unknown argument: {other}").into()),
        }
    }
    if cfg.work_dir.as_os_str().is_empty() {
        let temp = tempfile::Builder::new()
            .prefix("nexthrum-bench-")
            .tempdir()?;
        cfg.work_dir = temp.path().to_path_buf();
        cfg.temp_guard = Some(temp);
    }
    Ok(cfg)
}

fn open_ro(path: &Path) -> R<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

fn scalar<P: rusqlite::Params>(conn: &Connection, sql: &str, params: P) -> R<i64> {
    Ok(conn.query_row(sql, params, |row| row.get(0))?)
}

fn expired_count(conn: &Connection, days: u32) -> R<i64> {
    scalar(
        conn,
        "SELECT COUNT(*) FROM messages WHERE received_at < datetime('now', ?1)",
        params![format!("-{days} days")],
    )
}

fn load_dataset(work_dir: &Path, size: i64, fallback_anchor: i64) -> R<Dataset> {
    let dir = work_dir.join("fixtures");
    std::fs::create_dir_all(&dir)?;
    let template = dir.join(format!("bench_{size}.sqlite"));
    let meta = dir.join(format!("bench_{size}.meta"));
    ensure(
        template.exists() == meta.exists(),
        "incomplete fixture in work dir; use a fresh --work-dir",
    )?;
    let (anchor, reused) = if template.exists() {
        let text = std::fs::read_to_string(&meta)?;
        (
            text.lines()
                .find_map(|l| l.strip_prefix("anchor_unix="))
                .ok_or("meta missing anchor_unix")?
                .parse::<i64>()?,
            true,
        )
    } else {
        let anchor = fallback_anchor;
        let staging = tempfile::Builder::new()
            .prefix("fixture-")
            .tempdir_in(&dir)?;
        let staged_db = staging.path().join("bench.sqlite");
        let paths = StoragePaths::new(staged_db.clone(), staging.path().join("settings.json"));
        // Real storage write path creates/migrates the schema before measured runs.
        let seed = GotifyMessage {
            id: -1,
            appid: 1,
            message: "schema seed".into(),
            title: "schema seed".into(),
            priority: 0,
            date: iso(anchor),
            extras: None,
            read: false,
            received_at: iso(anchor),
        };
        nexthrum_storage::save_message(&paths, &seed)?;
        let mut conn = Connection::open(&staged_db)?;
        conn.execute("DELETE FROM messages", [])?;
        {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            {
                let mut stmt = tx.prepare("INSERT INTO messages (id, appid, message, title, priority, date, extras, read, received_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)")?;
                for id in 1..=size {
                    let t = ((id - 1) % TITLES.len() as i64) as usize;
                    let extras = if id % 10 == 0 {
                        format!("{{\"bench_index\":{id}}}")
                    } else {
                        String::new()
                    };
                    let ts = timestamp_for_id(anchor, size, id);
                    stmt.execute(params![
                        id,
                        (id - 1) % APP_COUNT + 1,
                        BODIES[t],
                        TITLES[t],
                        (id * 7) % 11,
                        ts,
                        extras,
                        (!is_unread(id)) as i64,
                        ts
                    ])?;
                }
            }
            tx.commit()?;
        }
        drop(conn);
        std::fs::rename(&staged_db, &template)?;
        std::fs::write(&meta, format!("size={size}\nanchor_unix={anchor}\nspan_days={SPAN_DAYS}\nunread_per_100={UNREAD_PER_100}\napp_count={APP_COUNT}\n"))?;
        (anchor, false)
    };
    let conn = open_ro(&template)?;
    let unread = scalar(
        &conn,
        "SELECT COUNT(*) FROM messages WHERE read = 0",
        params![],
    )?;
    ensure(
        scalar(&conn, "SELECT COUNT(*) FROM messages", params![])? == size
            && unread == expected_unread(size),
        "fixture row/unread invariant",
    )?;
    let dup_target = newest_id(size, false);
    Ok(Dataset {
        size,
        anchor,
        template,
        unread,
        newest_unread: newest_id(size, true),
        dup_target,
        dup_received: timestamp_for_id(anchor, size, dup_target),
        reused,
    })
}

fn fresh_repo(
    template: &Path,
    root: &Path,
    prefix: &str,
) -> R<(SqliteMessageRepository, tempfile::TempDir)> {
    let tmp = tempfile::Builder::new().prefix(prefix).tempdir_in(root)?;
    let db = tmp.path().join("messages.sqlite");
    std::fs::copy(template, &db)?;
    let repo = SqliteMessageRepository {
        paths: StoragePaths::new(db, tmp.path().join("settings.json")),
    };
    Ok((repo, tmp))
}

fn run_case<O>(
    ds: &Dataset,
    cfg: &Config,
    name: &str,
    mut op: impl FnMut(&mut SqliteMessageRepository) -> Result<O, String>,
    mut validate: impl FnMut(&SqliteMessageRepository, &O) -> R<String>,
) -> R<()> {
    let root = cfg.work_dir.join("cases").join(ds.size.to_string());
    std::fs::create_dir_all(&root)?;
    let prefix = format!("{name}-");
    for _ in 0..cfg.warmup {
        let (mut repo, _tmp) = fresh_repo(&ds.template, &root, &prefix)?;
        black_box(op(&mut repo)?);
    }
    let (mut repo, _tmp) = fresh_repo(&ds.template, &root, &prefix)?;
    let out = op(&mut repo)?;
    let detail = validate(&repo, &out)?;
    drop((repo, _tmp));
    let mut samples = Vec::with_capacity(cfg.iterations);
    for _ in 0..cfg.iterations {
        let (mut repo, _tmp) = fresh_repo(&ds.template, &root, &prefix)?;
        let start = Instant::now();
        let out = op(&mut repo)?;
        let elapsed = start.elapsed();
        black_box(out);
        samples.push(elapsed.as_secs_f64() * 1_000_000.0);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rank =
        |p: f64| (((p / 100.0) * samples.len() as f64).ceil() as usize).clamp(1, samples.len()) - 1;
    let (p50, p95) = (samples[rank(50.0)], samples[rank(95.0)]);
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    println!(
        "dataset={} case={} iterations={} warmup={} p50_us={:.2} p95_us={:.2} min_us={:.2} max_us={:.2} mean_us={:.2} check=ok db_root={} detail=\"{}\"",
        ds.size, name, samples.len(), cfg.warmup, p50, p95, samples[0], samples[samples.len() - 1], mean, root.display(), detail
    );
    Ok(())
}

fn run_cases(ds: &Dataset, cfg: &Config, now: i64) -> R<()> {
    let steady = AppSettings {
        history_retention_days: 120,
        ..Default::default()
    };
    let bulk = AppSettings {
        history_retention_days: 7,
        ..Default::default()
    };
    let now_str = iso(now);
    let now_dt = DateTime::<Utc>::from_timestamp(now, 0).unwrap();
    let expected = expected_unread(ds.size);
    let new_id = ds.size + 10;

    let new_msg = GotifyMessage {
        id: new_id,
        appid: 42,
        message: "hello from benchmark 基准入站".into(),
        title: "Inbound new message 新入站消息".into(),
        priority: 5,
        date: now_str.clone(),
        extras: Some(serde_json::json!({"source": "bench"})),
        read: false,
        received_at: String::new(),
    };
    run_case(
        ds,
        cfg,
        "inbound_new",
        |repo| receive_message(repo, &steady, new_msg.clone(), now_dt, DND_MINUTE),
        |repo, out| {
            ensure(
                out.should_notify && !out.message.read && out.message.id == new_id,
                "inbound_new flags/id",
            )?;
            let conn = open_ro(&repo.paths.database_file)?;
            let (title, body, read, received): (String, String, i64, String) = conn.query_row(
                "SELECT title,message,read,received_at FROM messages WHERE id=?1",
                params![new_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            ensure(
                title == out.message.title
                    && body == out.message.message
                    && read == 0
                    && received == now_str
                    && received == out.message.received_at,
                "inbound_new stored row",
            )?;
            ensure(
                out.unread_count == expected + 1
                    && scalar(
                        &conn,
                        "SELECT COUNT(*) FROM messages WHERE read=0",
                        params![],
                    )? == out.unread_count
                    && get_unread_count(repo)? == out.unread_count,
                "inbound_new unread",
            )?;
            ensure(
                scalar(&conn, "SELECT COUNT(*) FROM messages", params![])? == ds.size + 1
                    && expired_count(&conn, 120)? == 0,
                "inbound_new rows/retention",
            )?;
            Ok(format!(
                "rows={} unread={} notify=true",
                ds.size + 1,
                out.unread_count
            ))
        },
    )?;

    let dup_msg = GotifyMessage {
        id: ds.dup_target,
        appid: 99,
        message: "updated payload 已更新".into(),
        title: "Duplicate updated 重复更新".into(),
        priority: 9,
        date: now_str.clone(),
        extras: Some(serde_json::json!({"duplicate": true})),
        read: false,
        received_at: String::new(),
    };
    run_case(
        ds,
        cfg,
        "inbound_duplicate",
        |repo| receive_message(repo, &steady, dup_msg.clone(), now_dt, DND_MINUTE),
        |repo, out| {
            ensure(
                !out.should_notify && out.message.id == ds.dup_target,
                "duplicate flags",
            )?;
            let conn = open_ro(&repo.paths.database_file)?;
            let (title, body, read, received): (String, String, i64, String) = conn.query_row(
                "SELECT title,message,read,received_at FROM messages WHERE id=?1",
                params![ds.dup_target],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            ensure(
                title == "Duplicate updated 重复更新"
                    && body == "updated payload 已更新"
                    && read == 1
                    && received == ds.dup_received,
                "duplicate stored row",
            )?;
            ensure(
                out.unread_count == expected
                    && scalar(
                        &conn,
                        "SELECT COUNT(*) FROM messages WHERE read=0",
                        params![],
                    )? == out.unread_count
                    && get_unread_count(repo)? == out.unread_count,
                "duplicate unread",
            )?;
            ensure(
                scalar(&conn, "SELECT COUNT(*) FROM messages", params![])? == ds.size
                    && expired_count(&conn, 120)? == 0,
                "duplicate rows/retention",
            )?;
            Ok(format!(
                "target_id={} read_preserved=true received_preserved=true unread={} notify=false",
                ds.dup_target, out.unread_count
            ))
        },
    )?;

    run_case(
        ds,
        cfg,
        "cleanup_retention",
        |repo| repo.cleanup_expired(&steady),
        |repo, _| {
            let conn = open_ro(&repo.paths.database_file)?;
            let remaining = scalar(&conn, "SELECT COUNT(*) FROM messages", params![])?;
            ensure(
                remaining == ds.size && expired_count(&conn, 120)? == 0,
                format!("steady cleanup changed rows: remaining={remaining}"),
            )?;
            ensure(
                get_unread_count(repo)? == expected
                    && scalar(
                        &conn,
                        "SELECT COUNT(*) FROM messages WHERE read=0",
                        params![],
                    )? == expected,
                "steady cleanup unread",
            )?;
            Ok(format!(
                "rows_before={} rows_after={} removed=0 unread={}",
                ds.size, remaining, expected
            ))
        },
    )?;

    run_case(
        ds,
        cfg,
        "cleanup_expired_bulk",
        |repo| repo.cleanup_expired(&bulk),
        |repo, _| {
            let conn = open_ro(&repo.paths.database_file)?;
            let remaining = scalar(&conn, "SELECT COUNT(*) FROM messages", params![])?;
            let removed = ds.size - remaining;
            ensure(
                remaining > 0 && removed > 0 && expired_count(&conn, 7)? == 0,
                format!("bulk cleanup counts removed={removed} remaining={remaining}"),
            )?;
            ensure(
                scalar(
                    &conn,
                    "SELECT COUNT(*) FROM messages WHERE received_at >= datetime('now', ?1)",
                    params![format!("-{} days", bulk.history_retention_days)],
                )? == remaining,
                "bulk cleanup kept count",
            )?;
            let unread = scalar(
                &conn,
                "SELECT COUNT(*) FROM messages WHERE read=0",
                params![],
            )?;
            ensure(unread == get_unread_count(repo)?, "bulk cleanup unread")?;
            Ok(format!(
                "rows_before={} rows_after={} removed={} unread_after={}",
                ds.size, remaining, removed, unread
            ))
        },
    )?;

    run_case(
        ds,
        cfg,
        "unread",
        |repo| get_unread_count(repo),
        |repo, out| {
            let conn = open_ro(&repo.paths.database_file)?;
            ensure(
                *out == expected
                    && scalar(
                        &conn,
                        "SELECT COUNT(*) FROM messages WHERE read=0",
                        params![],
                    )? == *out
                    && get_unread_count(repo)? == *out,
                format!("unread mismatch expected={expected} got={out}"),
            )?;
            Ok(format!("unread={out} expected={expected}"))
        },
    )?;

    run_case(
        ds,
        cfg,
        "snapshot",
        |repo| get_message_snapshot(repo),
        |repo, out| {
            let len = ds.size.min(1000) as usize;
            let oldest = ds.size - len as i64 + 1;
            ensure(
                out.messages.len() == len && out.unread_count == expected,
                "snapshot shape",
            )?;
            ensure(
                out.messages.first().map(|m| m.id) == Some(ds.size)
                    && out.messages.last().map(|m| m.id) == Some(oldest)
                    && out.messages.windows(2).all(|p| p[0].date >= p[1].date),
                "snapshot order",
            )?;
            ensure(
                get_unread_count(repo)? == out.unread_count,
                "snapshot unread",
            )?;
            Ok(format!(
                "messages={} unread={} newest_id={} oldest_id={}",
                out.messages.len(),
                out.unread_count,
                ds.size,
                oldest
            ))
        },
    )?;

    run_case(
        ds,
        cfg,
        "mark_read_snapshot",
        |repo| mark_message_read_snapshot(repo, ds.newest_unread),
        |repo, out| {
            let after = expected - 1;
            let item = out
                .messages
                .iter()
                .find(|m| m.id == ds.newest_unread)
                .ok_or("marked row missing from snapshot")?;
            ensure(
                out.unread_count == after
                    && out.messages.len() == ds.size.min(1000) as usize
                    && item.read,
                "mark snapshot shape",
            )?;
            let conn = open_ro(&repo.paths.database_file)?;
            ensure(
                scalar(
                    &conn,
                    "SELECT read FROM messages WHERE id=?1",
                    params![ds.newest_unread],
                )? == 1
                    && get_unread_count(repo)? == after,
                "mark stored state",
            )?;
            Ok(format!(
                "target_id={} unread_before={} unread_after={} messages={}",
                ds.newest_unread,
                expected,
                out.unread_count,
                out.messages.len()
            ))
        },
    )?;

    let search_count_sql = "SELECT COUNT(*) FROM messages WHERE instr(lower(title),lower(?1))>0 OR instr(lower(message),lower(?1))>0";
    run_case(
        ds,
        cfg,
        "search_common",
        |repo| search_messages(repo, COMMON_QUERY),
        |repo, out| {
            let conn = open_ro(&repo.paths.database_file)?;
            let total = scalar(&conn, search_count_sql, params![COMMON_QUERY])?;
            let needle = COMMON_QUERY.to_lowercase();
            ensure(
                total > 0
                    && out.messages.len() == total.min(500) as usize
                    && out.unread_count == expected,
                format!(
                    "common search counts total={total} returned={}",
                    out.messages.len()
                ),
            )?;
            ensure(
                out.messages.iter().all(|m| {
                    m.title.to_lowercase().contains(&needle)
                        || m.message.to_lowercase().contains(&needle)
                }) && out.messages.windows(2).all(|p| p[0].date >= p[1].date),
                "common search content/order",
            )?;
            ensure(get_unread_count(repo)? == expected, "common search unread")?;
            Ok(format!(
                "query={} total_matches={} returned={} unread={}",
                COMMON_QUERY,
                total,
                out.messages.len(),
                out.unread_count
            ))
        },
    )?;

    run_case(
        ds,
        cfg,
        "search_no_result",
        |repo| search_messages(repo, NO_RESULT_QUERY),
        |repo, out| {
            ensure(
                out.messages.is_empty()
                    && out.unread_count == expected
                    && get_unread_count(repo)? == expected,
                "no-result shape",
            )?;
            let conn = open_ro(&repo.paths.database_file)?;
            ensure(
                scalar(&conn, search_count_sql, params![NO_RESULT_QUERY])? == 0,
                "no-result SQL count",
            )?;
            Ok(format!(
                "query={} returned=0 unread={}",
                NO_RESULT_QUERY, out.unread_count
            ))
        },
    )?;
    Ok(())
}

fn print_plans(ds: &Dataset) -> R<()> {
    let conn = open_ro(&ds.template)?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let has_stats = scalar(
        &conn,
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'message_stats'",
        params![],
    )? > 0;
    println!(
        "== explain query plan dataset={} user_version={} has_message_stats={} ==",
        ds.size, version, has_stats
    );
    let idx: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT name, COALESCE(sql,'') FROM sqlite_master WHERE type='index' AND tbl_name='messages' ORDER BY name")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    for (name, sql) in idx {
        println!("index name={name} sql={sql}");
    }
    macro_rules! plan {
        ($label:expr, $sql:expr $(, $param:expr)*) => {{
            println!("plan {}: sql={}", $label, $sql);
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {}", $sql))?;
            let rows = stmt.query_map(rusqlite::params![$($param),*], |r| r.get::<_, String>(3))?;
            for row in rows { println!("  {}", row?); }
        }};
    }
    plan!("snapshot_select", "SELECT id, appid, message, title, priority, date, read, received_at FROM messages ORDER BY date DESC LIMIT 1000");
    if has_stats {
        plan!(
            "unread_count",
            "SELECT unread_count FROM message_stats WHERE id = 1"
        );
    } else {
        plan!(
            "unread_count",
            "SELECT COUNT(*) FROM messages WHERE read = 0"
        );
    }
    plan!("search", "SELECT id, appid, message, title, priority, date, read, received_at FROM messages WHERE instr(lower(title), lower(?1)) > 0 OR instr(lower(message), lower(?1)) > 0 ORDER BY date DESC LIMIT 500", COMMON_QUERY);
    plan!(
        "cleanup_delete",
        "DELETE FROM messages WHERE received_at < datetime('now', ?1)",
        "-7 days"
    );
    plan!("insert_message", "INSERT OR IGNORE INTO messages (id, appid, message, title, priority, date, extras, read, received_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)", 999_999_i64, 1_i64, "m", "t", 0_i64, "2026-01-01T00:00:00+00:00", "", 0_i64, "2026-01-01T00:00:00+00:00");
    plan!("duplicate_update", "UPDATE messages SET appid=?2, message=?3, title=?4, priority=?5, date=?6, extras=?7 WHERE id=?1", 1_i64, 1_i64, "m", "t", 0_i64, "2026-01-01T00:00:00+00:00", "");
    plan!(
        "mark_read_update",
        "UPDATE messages SET read = 1 WHERE id = ?1",
        1_i64
    );
    Ok(())
}

fn main() -> R {
    let cfg = parse_args()?;
    let _temp_guard = &cfg.temp_guard;
    std::fs::create_dir_all(&cfg.work_dir)?;
    let now = unix_now();
    println!("== nexthrum storage baseline benchmark ==");
    println!("time_utc={}", iso(now));
    println!(
        "git_head={}",
        std::env::var("NEXTHRUM_GIT_HEAD").unwrap_or_else(|_| "unknown".into())
    );
    println!(
        "os={} arch={}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "rustc={}",
        std::env::var("NEXTHRUM_RUSTC").unwrap_or_else(|_| "unknown".into())
    );
    println!("sqlite_lib_version={}", rusqlite::version());
    println!("work_dir={}", cfg.work_dir.display());
    println!(
        "config=sizes:{:?} warmup:{} iterations:{}",
        cfg.sizes, cfg.warmup, cfg.iterations
    );
    let mut datasets = Vec::new();
    for &size in &cfg.sizes {
        let ds = load_dataset(&cfg.work_dir, size, now)?;
        println!(
            "dataset=size:{} rows:{} unread:{} unread_pct:35 anchor_unix:{} span_days:{} apps:{} db_bytes:{} fixture:{} reused:{}",
            ds.size, ds.size, ds.unread, ds.anchor, SPAN_DAYS, APP_COUNT, std::fs::metadata(&ds.template)?.len(), ds.template.display(), ds.reused
        );
        datasets.push(ds);
    }
    for ds in &datasets {
        run_cases(ds, &cfg, now)?;
    }
    if let Some(ds) = datasets.iter().max_by_key(|d| d.size) {
        print_plans(ds)?;
    }
    println!("== done ==");
    Ok(())
}
