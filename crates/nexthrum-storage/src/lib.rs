use nexthrum_core::{AppSettings, GotifyMessage, MessageListItem, MessageSnapshot};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

/// Host-provided persistence locations. Keeping paths explicit makes the repository portable.
#[derive(Debug, Clone)]
pub struct StoragePaths {
    pub database_file: PathBuf,
    pub settings_file: PathBuf,
}

impl StoragePaths {
    /// Create explicit storage locations supplied by the platform host.
    pub fn new(database_file: PathBuf, settings_file: PathBuf) -> Self {
        Self {
            database_file,
            settings_file,
        }
    }

    pub fn ensure_parent(path: &Path) -> Result<(), String> {
        let parent = path
            .parent()
            .ok_or_else(|| "Storage path has no parent directory".to_string())?;
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create storage directory: {e}"))
    }
}

const SCHEMA_VERSION: i64 = 2;

fn open_db(paths: &StoragePaths) -> Result<Connection, String> {
    StoragePaths::ensure_parent(&paths.database_file)?;
    let mut conn = Connection::open(&paths.database_file)
        .map_err(|e| format!("Failed to open database: {e}"))?;
    migrate_schema(&mut conn)?;
    // Cap memory-mapped I/O at 32 MiB for on-disk databases only.
    if let Some(path) = conn.path() {
        if !path.is_empty() && path != ":memory:" {
            conn.pragma_update(None, "mmap_size", 32 * 1024 * 1024_i64)
                .map_err(|e| format!("Failed to configure database mmap size: {e}"))?;
        }
    }
    Ok(conn)
}

fn migrate_schema(conn: &mut Connection) -> Result<(), String> {
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|e| format!("Failed to read database schema version: {e}"))?;

    if version > SCHEMA_VERSION {
        return Err(format!(
            "Database schema version {version} is newer than supported version {SCHEMA_VERSION}"
        ));
    }
    if version == SCHEMA_VERSION {
        return Ok(());
    }

    let transaction = conn
        .transaction()
        .map_err(|e| format!("Failed to start database migration: {e}"))?;
    if version < 1 {
        // Idempotent on legacy installations where these tables already exist but
        // PRAGMA user_version has not been set by an earlier application release.
        transaction
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS messages (
                    id INTEGER PRIMARY KEY,
                    appid INTEGER NOT NULL,
                    message TEXT NOT NULL,
                    title TEXT NOT NULL,
                    priority INTEGER NOT NULL DEFAULT 0,
                    date TEXT NOT NULL,
                    extras TEXT,
                    read INTEGER NOT NULL DEFAULT 0,
                    received_at TEXT NOT NULL DEFAULT (datetime('now'))
                );",
            )
            .map_err(|e| format!("Failed to apply database migration 1: {e}"))?;
        // Early schemas lack the local-only columns; reconcile before indexing.
        ensure_local_columns(&transaction)?;
        transaction
            .execute_batch(
                "CREATE INDEX IF NOT EXISTS idx_messages_date ON messages(date DESC);
                CREATE INDEX IF NOT EXISTS idx_messages_read ON messages(read);
                PRAGMA user_version = 1;",
            )
            .map_err(|e| format!("Failed to finish database migration 1: {e}"))?;
    }
    if version < 2 {
        // Index the original received_at text for expiry range scans and keep
        // an exact unread counter in sync through triggers.
        transaction
            .execute_batch(
                "CREATE INDEX IF NOT EXISTS idx_messages_received_at ON messages(received_at);
                CREATE TABLE IF NOT EXISTS message_stats (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    unread_count INTEGER NOT NULL CHECK (unread_count >= 0)
                );
                DELETE FROM message_stats;
                INSERT INTO message_stats (id, unread_count)
                SELECT 1, COUNT(*) FROM messages WHERE read = 0;
                CREATE TRIGGER IF NOT EXISTS trg_messages_unread_insert
                AFTER INSERT ON messages WHEN NEW.read = 0
                BEGIN
                    UPDATE message_stats SET unread_count = unread_count + 1 WHERE id = 1;
                END;
                CREATE TRIGGER IF NOT EXISTS trg_messages_unread_delete
                AFTER DELETE ON messages WHEN OLD.read = 0
                BEGIN
                    UPDATE message_stats SET unread_count = unread_count - 1 WHERE id = 1;
                END;
                CREATE TRIGGER IF NOT EXISTS trg_messages_unread_update
                AFTER UPDATE OF read ON messages
                WHEN (OLD.read = 0) != (NEW.read = 0)
                BEGIN
                    UPDATE message_stats
                    SET unread_count = unread_count + CASE WHEN NEW.read = 0 THEN 1 ELSE -1 END
                    WHERE id = 1;
                END;
                PRAGMA user_version = 2;",
            )
            .map_err(|e| format!("Failed to apply database migration 2: {e}"))?;
    }
    transaction
        .commit()
        .map_err(|e| format!("Failed to commit database migration: {e}"))
}

/// Add columns that older schemas may be missing. `ALTER TABLE` cannot use a
/// non-constant default, so `received_at` is backfilled from the server date to
/// keep retention cleanup from deleting legacy messages immediately.
fn ensure_local_columns(conn: &Connection) -> Result<(), String> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(messages)")
        .map_err(|e| format!("Failed to inspect messages table: {e}"))?;
    let existing = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("Failed to read messages columns: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to read messages columns: {e}"))?;
    drop(stmt);

    let required = [
        ("priority", "INTEGER NOT NULL DEFAULT 0"),
        ("extras", "TEXT"),
        ("read", "INTEGER NOT NULL DEFAULT 0"),
        ("received_at", "TEXT NOT NULL DEFAULT ''"),
    ];
    for (name, definition) in required {
        if existing.iter().any(|column| column == name) {
            continue;
        }
        conn.execute_batch(&format!(
            "ALTER TABLE messages ADD COLUMN {name} {definition}"
        ))
        .map_err(|e| format!("Failed to add messages column {name}: {e}"))?;
    }

    conn.execute(
        "UPDATE messages SET received_at = date WHERE received_at = ''",
        [],
    )
    .map_err(|e| format!("Failed to backfill received_at: {e}"))?;
    Ok(())
}

fn write_message(conn: &Connection, msg: &GotifyMessage) -> Result<bool, String> {
    let extras = msg
        .extras
        .as_ref()
        .map(|v| v.to_string())
        .unwrap_or_default();
    let inserted = conn
        .execute(
            "INSERT OR IGNORE INTO messages (id, appid, message, title, priority, date, extras, read, received_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![msg.id, msg.appid, msg.message, msg.title, msg.priority, msg.date, extras, msg.read as i32, msg.received_at],
        )
        .map_err(|e| format!("Failed to insert message: {e}"))?;
    if inserted == 0 {
        // Duplicate delivery refreshes server fields but preserves local read
        // state and the first received_at.
        conn.execute(
            "UPDATE messages SET appid = ?2, message = ?3, title = ?4, priority = ?5,
             date = ?6, extras = ?7 WHERE id = ?1",
            params![
                msg.id,
                msg.appid,
                msg.message,
                msg.title,
                msg.priority,
                msg.date,
                extras
            ],
        )
        .map_err(|e| format!("Failed to update duplicate message: {e}"))?;
    }
    Ok(inserted == 1)
}

pub fn save_message(paths: &StoragePaths, msg: &GotifyMessage) -> Result<bool, String> {
    let mut conn = open_db(paths)?;
    let transaction = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| format!("Failed to start message transaction: {e}"))?;
    let is_new = write_message(&transaction, msg)?;
    transaction
        .commit()
        .map_err(|e| format!("Failed to commit message transaction: {e}"))?;
    Ok(is_new)
}

fn cleanup_expired_in(conn: &Connection, settings: &AppSettings) -> Result<(), String> {
    // Keep the original text predicate (including legacy timestamp formats);
    // idx_messages_received_at turns it into a range scan.
    conn.execute(
        "DELETE FROM messages WHERE received_at < datetime('now', ?1)",
        params![format!("-{} days", settings.history_retention_days)],
    )
    .map_err(|e| format!("Failed to clean old messages: {e}"))?;
    Ok(())
}

fn unread_count_in(conn: &Connection) -> Result<i64, String> {
    conn.query_row(
        "SELECT unread_count FROM message_stats WHERE id = 1",
        [],
        |row| row.get(0),
    )
    .map_err(|e| format!("Failed to read unread count: {e}"))
}

fn save_incoming_in(
    conn: &Connection,
    settings: &AppSettings,
    message: &GotifyMessage,
) -> Result<(bool, i64), String> {
    let is_new = write_message(conn, message)?;
    cleanup_expired_in(conn, settings)?;
    let unread_count = unread_count_in(conn)?;
    Ok((is_new, unread_count))
}

pub fn get_message_snapshot(paths: &StoragePaths) -> Result<MessageSnapshot, String> {
    let mut conn = open_db(paths)?;
    let transaction = conn
        .transaction()
        .map_err(|e| format!("Failed to start message snapshot: {e}"))?;
    let messages = {
        let mut stmt = transaction
            .prepare(
                "SELECT id, appid, message, title, priority, date, read, received_at \
                 FROM messages ORDER BY date DESC LIMIT 1000",
            )
            .map_err(|e| format!("Failed to prepare message snapshot: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(MessageListItem {
                    id: row.get(0)?,
                    appid: row.get(1)?,
                    message: row.get(2)?,
                    title: row.get(3)?,
                    priority: row.get(4)?,
                    date: row.get(5)?,
                    read: row.get::<_, i32>(6)? != 0,
                    received_at: row.get(7)?,
                })
            })
            .map_err(|e| format!("Failed to query message snapshot: {e}"))?;
        rows.map(|row| row.map_err(|e| format!("Failed to read message snapshot row: {e}")))
            .collect::<Result<Vec<_>, _>>()?
    };
    let unread_count = unread_count_in(&transaction)?;
    transaction
        .commit()
        .map_err(|e| format!("Failed to finish message snapshot: {e}"))?;
    Ok(MessageSnapshot {
        messages,
        unread_count,
    })
}

/// Case-insensitive substring search over title and body.
///
/// `instr()` is used instead of `LIKE` so `%` and `_` in the query are literal.
/// The unread count is read from the same transaction and stays global.
pub fn search_messages(paths: &StoragePaths, query: &str) -> Result<MessageSnapshot, String> {
    let mut conn = open_db(paths)?;
    let transaction = conn
        .transaction()
        .map_err(|e| format!("Failed to start message search: {e}"))?;

    let messages = {
        let mut stmt = transaction
            .prepare(
                "SELECT id, appid, message, title, priority, date, read, received_at \
                 FROM messages \
                 WHERE instr(lower(title), lower(?1)) > 0 OR instr(lower(message), lower(?1)) > 0 \
                 ORDER BY date DESC LIMIT 500",
            )
            .map_err(|e| format!("Failed to prepare message search: {e}"))?;
        let rows = stmt
            .query_map(params![query], |row| {
                Ok(MessageListItem {
                    id: row.get(0)?,
                    appid: row.get(1)?,
                    message: row.get(2)?,
                    title: row.get(3)?,
                    priority: row.get(4)?,
                    date: row.get(5)?,
                    read: row.get::<_, i32>(6)? != 0,
                    received_at: row.get(7)?,
                })
            })
            .map_err(|e| format!("Failed to run message search: {e}"))?;
        rows.map(|row| row.map_err(|e| format!("Failed to read search row: {e}")))
            .collect::<Result<Vec<_>, _>>()?
    };

    let unread_count = unread_count_in(&transaction)?;
    transaction
        .commit()
        .map_err(|e| format!("Failed to finish message search: {e}"))?;
    Ok(MessageSnapshot {
        messages,
        unread_count,
    })
}

pub fn get_messages(paths: &StoragePaths) -> Result<Vec<MessageListItem>, String> {
    let conn = open_db(paths)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, appid, message, title, priority, date, read, received_at \
             FROM messages ORDER BY date DESC LIMIT 1000",
        )
        .map_err(|e| format!("Failed to prepare query: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(MessageListItem {
                id: row.get(0)?,
                appid: row.get(1)?,
                message: row.get(2)?,
                title: row.get(3)?,
                priority: row.get(4)?,
                date: row.get(5)?,
                read: row.get::<_, i32>(6)? != 0,
                received_at: row.get(7)?,
            })
        })
        .map_err(|e| format!("Failed to query messages: {e}"))?;
    rows.map(|row| row.map_err(|e| format!("Failed to read row: {e}")))
        .collect()
}

pub fn mark_read(paths: &StoragePaths, message_id: i64) -> Result<(), String> {
    let conn = open_db(paths)?;
    conn.execute(
        "UPDATE messages SET read = 1 WHERE id = ?1",
        params![message_id],
    )
    .map_err(|e| format!("Failed to mark read: {e}"))?;
    Ok(())
}

pub fn delete_message(paths: &StoragePaths, message_id: i64) -> Result<(), String> {
    let conn = open_db(paths)?;
    conn.execute("DELETE FROM messages WHERE id = ?1", params![message_id])
        .map_err(|e| format!("Failed to delete message: {e}"))?;
    Ok(())
}

pub fn clear_messages(paths: &StoragePaths) -> Result<(), String> {
    let conn = open_db(paths)?;
    conn.execute("DELETE FROM messages", [])
        .map_err(|e| format!("Failed to clear messages: {e}"))?;
    Ok(())
}

pub fn get_unread_count(paths: &StoragePaths) -> Result<i64, String> {
    let conn = open_db(paths)?;
    unread_count_in(&conn)
}

pub fn cleanup_old_messages(paths: &StoragePaths, settings: &AppSettings) -> Result<(), String> {
    let conn = open_db(paths)?;
    cleanup_expired_in(&conn, settings)
}

pub fn save_settings(paths: &StoragePaths, settings: &AppSettings) -> Result<(), String> {
    StoragePaths::ensure_parent(&paths.settings_file)?;
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("Failed to serialize settings: {e}"))?;
    let temporary = paths
        .settings_file
        .with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&temporary, json)
        .map_err(|e| format!("Failed to write temporary settings file: {e}"))?;
    if let Err(error) = std::fs::rename(&temporary, &paths.settings_file) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("Failed to replace settings file: {error}"));
    }
    Ok(())
}

pub fn load_settings(paths: &StoragePaths) -> Option<AppSettings> {
    let json = std::fs::read_to_string(&paths.settings_file).ok()?;
    serde_json::from_str(&json).ok()
}

/// SQLite adapter implementing the Core message repository port.
pub struct SqliteMessageRepository {
    pub paths: StoragePaths,
}

impl nexthrum_core::message_service::MessageRepository for SqliteMessageRepository {
    fn save_message(&mut self, _: &AppSettings, message: &GotifyMessage) -> Result<bool, String> {
        save_message(&self.paths, message)
    }

    fn save_incoming(
        &mut self,
        settings: &AppSettings,
        message: &GotifyMessage,
    ) -> Result<(bool, i64), String> {
        let mut conn = open_db(&self.paths)?;
        let transaction = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| format!("Failed to start message transaction: {e}"))?;
        let result = save_incoming_in(&transaction, settings, message)?;
        transaction
            .commit()
            .map_err(|e| format!("Failed to commit message transaction: {e}"))?;
        Ok(result)
    }

    fn cleanup_expired(&mut self, settings: &AppSettings) -> Result<(), String> {
        cleanup_old_messages(&self.paths, settings)
    }

    fn unread_count(&self) -> Result<i64, String> {
        get_unread_count(&self.paths)
    }

    fn messages(&self) -> Result<Vec<MessageListItem>, String> {
        get_messages(&self.paths)
    }

    fn snapshot(&self) -> Result<MessageSnapshot, String> {
        get_message_snapshot(&self.paths)
    }

    fn search(&self, query: &str) -> Result<MessageSnapshot, String> {
        search_messages(&self.paths, query)
    }

    fn mark_read(&mut self, message_id: i64) -> Result<(), String> {
        mark_read(&self.paths, message_id)
    }

    fn delete_message(&mut self, message_id: i64) -> Result<(), String> {
        delete_message(&self.paths, message_id)
    }

    fn clear_messages(&mut self) -> Result<(), String> {
        clear_messages(&self.paths)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        cleanup_old_messages, clear_messages, delete_message, get_message_snapshot, get_messages,
        get_unread_count, load_settings, mark_read, migrate_schema, open_db, save_message,
        save_settings, search_messages, SqliteMessageRepository, StoragePaths, SCHEMA_VERSION,
    };
    use crate::GotifyMessage;
    use nexthrum_core::message_service::MessageRepository;

    fn paths() -> StoragePaths {
        let dir = tempfile::tempdir().unwrap().keep();
        StoragePaths {
            database_file: dir.join("db/messages.sqlite"),
            settings_file: dir.join("prefs/settings.json"),
        }
    }

    fn message() -> GotifyMessage {
        GotifyMessage {
            id: 9,
            appid: 2,
            message: "hello".into(),
            title: "test".into(),
            priority: 1,
            date: "2026-01-01T00:00:00Z".into(),
            extras: None,
            read: false,
            received_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn legacy_database_is_migrated_without_losing_messages() {
        let paths = paths();
        StoragePaths::ensure_parent(&paths.database_file).unwrap();
        let legacy = rusqlite::Connection::open(&paths.database_file).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE messages (
                id INTEGER PRIMARY KEY, appid INTEGER NOT NULL, message TEXT NOT NULL,
                title TEXT NOT NULL, priority INTEGER NOT NULL DEFAULT 0, date TEXT NOT NULL,
                extras TEXT, read INTEGER NOT NULL DEFAULT 0,
                received_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            INSERT INTO messages (id, appid, message, title, priority, date, read)
            VALUES (3, 1, 'legacy', 'legacy title', 0, '2025-01-01', 1);",
            )
            .unwrap();
        drop(legacy);

        let mut migrated = open_db(&paths).unwrap();
        migrate_schema(&mut migrated).unwrap();
        let version: i64 = migrated
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        drop(migrated);

        let messages = get_messages(&paths).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].id, 3);
        assert_eq!(messages[0].message, "legacy");
        assert!(messages[0].read);
    }

    #[test]
    fn duplicate_delivery_preserves_read_state_and_reports_existing_message() {
        let paths = paths();
        let incoming = message();
        assert!(save_message(&paths, &incoming).unwrap());
        mark_read(&paths, incoming.id).unwrap();

        let mut redelivered = incoming;
        redelivered.message = "updated payload".into();
        redelivered.read = false;
        redelivered.received_at = "2026-01-02T00:00:00Z".into();
        assert!(!save_message(&paths, &redelivered).unwrap());

        let stored = get_messages(&paths).unwrap().remove(0);
        assert_eq!(stored.message, "updated payload");
        assert!(
            stored.read,
            "redelivery must not mark an already-read message unread"
        );
    }

    #[test]
    fn message_snapshot_returns_list_and_unread_count_from_storage() {
        let paths = paths();
        let mut unread = message();
        unread.id = 10;
        save_message(&paths, &message()).unwrap();
        save_message(&paths, &unread).unwrap();
        mark_read(&paths, 9).unwrap();

        let snapshot = get_message_snapshot(&paths).unwrap();
        assert_eq!(snapshot.messages.len(), 2);
        assert_eq!(snapshot.unread_count, 1);
        assert!(snapshot.messages.iter().any(|item| item.id == 10));

        // Snapshot rows must expose server fields instead of placeholders.
        let stored = snapshot.messages.iter().find(|item| item.id == 9).unwrap();
        assert_eq!(stored.priority, 1);
        assert_eq!(stored.received_at, "2026-01-01T00:00:00Z");
    }

    #[test]
    fn search_matches_title_and_body_case_insensitively() {
        let paths = paths();
        let mut deploy = message();
        deploy.title = "Deploy finished".into();
        deploy.message = "production rollout done".into();
        let mut build = message();
        build.id = 11;
        build.title = "Build failed".into();
        build.message = "deploy script exited with 1".into();
        let mut unrelated = message();
        unrelated.id = 12;
        unrelated.title = "Nightly report".into();
        unrelated.message = "all good".into();
        save_message(&paths, &deploy).unwrap();
        save_message(&paths, &build).unwrap();
        save_message(&paths, &unrelated).unwrap();
        mark_read(&paths, 9).unwrap();

        let result = search_messages(&paths, "DEPLOY").unwrap();
        assert_eq!(result.messages.len(), 2, "title and body are both searched");
        assert_eq!(result.unread_count, 2, "unread count stays global");

        let by_title = search_messages(&paths, "nightly").unwrap();
        assert_eq!(by_title.messages.len(), 1);
        assert_eq!(by_title.messages[0].id, 12);

        assert!(search_messages(&paths, "absent")
            .unwrap()
            .messages
            .is_empty());
    }

    #[test]
    fn search_treats_wildcards_as_literal_characters() {
        let paths = paths();
        let mut plain = message();
        plain.title = "100% done".into();
        save_message(&paths, &plain).unwrap();
        let mut other = message();
        other.id = 20;
        other.title = "100 done".into();
        save_message(&paths, &other).unwrap();

        // `%` must not behave as a LIKE wildcard.
        let result = search_messages(&paths, "100%").unwrap();
        assert_eq!(result.messages.len(), 1);
        assert_eq!(result.messages[0].title, "100% done");
    }

    #[test]
    fn delete_and_clear_remove_only_local_messages() {
        let paths = paths();
        let mut second = message();
        second.id = 10;
        save_message(&paths, &message()).unwrap();
        save_message(&paths, &second).unwrap();
        delete_message(&paths, 9).unwrap();
        assert_eq!(get_messages(&paths).unwrap().len(), 1);
        clear_messages(&paths).unwrap();
        assert!(get_messages(&paths).unwrap().is_empty());
        assert_eq!(get_unread_count(&paths).unwrap(), 0);
    }

    #[test]
    fn retention_cleanup_removes_expired_messages() {
        let paths = paths();
        let mut old = message();
        old.received_at = "2020-01-01T00:00:00Z".into();
        save_message(&paths, &old).unwrap();
        let settings = nexthrum_core::AppSettings {
            history_retention_days: 7,
            ..Default::default()
        };
        cleanup_old_messages(&paths, &settings).unwrap();
        assert!(get_messages(&paths).unwrap().is_empty());
    }

    #[test]
    fn settings_round_trip_and_missing_fields_use_defaults() {
        let paths = paths();
        let settings = nexthrum_core::AppSettings {
            server_url: "https://example.test".into(),
            ..Default::default()
        };
        save_settings(&paths, &settings).unwrap();
        assert_eq!(
            load_settings(&paths).unwrap().server_url,
            "https://example.test"
        );

        std::fs::write(
            &paths.settings_file,
            r#"{"server_url":"https://legacy.test"}"#,
        )
        .unwrap();
        let migrated = load_settings(&paths).unwrap();
        assert_eq!(migrated.server_url, "https://legacy.test");
        assert_eq!(migrated.history_retention_days, 7);
        assert!(migrated.minimize_to_tray);
    }
    #[test]
    fn database_with_future_schema_version_is_rejected() {
        let paths = paths();
        StoragePaths::ensure_parent(&paths.database_file).unwrap();
        let conn = rusqlite::Connection::open(&paths.database_file).unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        drop(conn);
        assert!(open_db(&paths)
            .unwrap_err()
            .contains("newer than supported"));
    }

    #[test]
    fn ancient_database_without_local_columns_is_upgraded() {
        let paths = paths();
        StoragePaths::ensure_parent(&paths.database_file).unwrap();
        let ancient = rusqlite::Connection::open(&paths.database_file).unwrap();
        ancient
            .execute_batch(
                "CREATE TABLE messages (
                    id INTEGER PRIMARY KEY, appid INTEGER NOT NULL, message TEXT NOT NULL,
                    title TEXT NOT NULL, date TEXT NOT NULL
                );
                INSERT INTO messages (id, appid, message, title, date)
                VALUES (5, 1, 'ancient', 'old title', '2026-01-02T03:04:05Z');",
            )
            .unwrap();
        drop(ancient);

        // Opens and migrates without losing the legacy row.
        let messages = get_messages(&paths).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].id, 5);
        assert!(!messages[0].read);
        assert_eq!(get_unread_count(&paths).unwrap(), 1);

        // New writes now work against the upgraded schema.
        save_message(&paths, &message()).unwrap();

        let conn = rusqlite::Connection::open(&paths.database_file).unwrap();
        let received_at: String = conn
            .query_row("SELECT received_at FROM messages WHERE id = 5", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(
            received_at, "2026-01-02T03:04:05Z",
            "legacy rows must be backfilled from the server date"
        );
    }

    #[test]
    fn migration_is_idempotent_and_preserves_data() {
        let paths = paths();
        save_message(&paths, &message()).unwrap();
        for _ in 0..3 {
            let conn = open_db(&paths).unwrap();
            let version: i64 = conn
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(version, SCHEMA_VERSION);
        }
        assert_eq!(get_messages(&paths).unwrap().len(), 1);
    }

    #[test]
    fn corrupt_database_reports_an_error_instead_of_panicking() {
        let paths = paths();
        StoragePaths::ensure_parent(&paths.database_file).unwrap();
        std::fs::write(&paths.database_file, b"this is not a sqlite database").unwrap();

        let error = get_message_snapshot(&paths).unwrap_err();
        assert!(!error.is_empty());
        assert!(save_message(&paths, &message()).is_err());
    }

    #[test]
    fn settings_replace_failure_surfaces_and_cleans_up_the_temp_file() {
        let paths = paths();
        // A directory at the settings path makes the atomic rename fail.
        std::fs::create_dir_all(&paths.settings_file).unwrap();
        let error = save_settings(&paths, &nexthrum_core::AppSettings::default()).unwrap_err();
        assert!(error.contains("settings"), "unexpected error: {error}");

        let parent = paths.settings_file.parent().unwrap();
        let leftovers = std::fs::read_dir(parent)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains("tmp-"))
            .count();
        assert_eq!(leftovers, 0, "temporary settings file must be removed");
    }

    #[test]
    fn invalid_settings_json_is_treated_as_missing_configuration() {
        let paths = paths();
        StoragePaths::ensure_parent(&paths.settings_file).unwrap();
        std::fs::write(&paths.settings_file, "not json").unwrap();
        assert!(load_settings(&paths).is_none());
    }

    #[test]
    fn repository_uses_injected_path_and_updates_read_state() {
        let paths = paths();
        save_message(&paths, &message()).unwrap();
        assert_eq!(get_unread_count(&paths).unwrap(), 1);
        mark_read(&paths, 9).unwrap();
        assert_eq!(get_unread_count(&paths).unwrap(), 0);
        assert_eq!(get_messages(&paths).unwrap()[0].id, 9);
    }

    #[test]
    fn incoming_transaction_cleans_expired_and_returns_unread_count() {
        let paths = paths();
        let mut expired = message();
        expired.id = 1;
        expired.received_at = "2020-01-01T00:00:00Z".into();
        let mut recent = message();
        recent.id = 2;
        recent.received_at = "2999-01-01T00:00:00+00:00".into();
        save_message(&paths, &expired).unwrap();
        save_message(&paths, &recent).unwrap();

        let settings = nexthrum_core::AppSettings {
            history_retention_days: 7,
            ..Default::default()
        };
        let mut repository = SqliteMessageRepository {
            paths: paths.clone(),
        };
        let mut incoming = message();
        incoming.id = 3;
        incoming.received_at = "2999-01-02T00:00:00+00:00".into();
        let (is_new, unread) = repository.save_incoming(&settings, &incoming).unwrap();

        assert!(is_new);
        assert_eq!(unread, 2, "expired unread row must be removed");
        let ids: Vec<i64> = get_messages(&paths)
            .unwrap()
            .into_iter()
            .map(|item| item.id)
            .collect();
        assert!(ids.contains(&2) && ids.contains(&3));
        assert!(!ids.contains(&1));
        assert_eq!(get_unread_count(&paths).unwrap(), 2);
    }

    #[test]
    fn incoming_duplicate_preserves_read_and_received_at() {
        let paths = paths();
        let mut original = message();
        original.received_at = "2999-01-01T00:00:00+00:00".into();
        let original_received_at = original.received_at.clone();
        save_message(&paths, &original).unwrap();
        mark_read(&paths, original.id).unwrap();

        let mut redelivered = original;
        redelivered.message = "updated payload".into();
        redelivered.read = false;
        redelivered.received_at = "2999-01-02T00:00:00+00:00".into();
        let settings = nexthrum_core::AppSettings {
            history_retention_days: 7,
            ..Default::default()
        };
        let mut repository = SqliteMessageRepository {
            paths: paths.clone(),
        };
        let (is_new, unread) = repository.save_incoming(&settings, &redelivered).unwrap();

        assert!(!is_new);
        assert_eq!(unread, 0);
        let stored = get_messages(&paths).unwrap().remove(0);
        assert_eq!(stored.message, "updated payload");
        assert!(
            stored.read,
            "duplicate delivery must preserve local read state"
        );
        assert_eq!(stored.received_at, original_received_at);
    }

    #[test]
    fn incoming_transaction_rolls_back_when_unread_count_fails() {
        let paths = paths();
        let mut expired = message();
        expired.id = 1;
        expired.received_at = "2020-01-01T00:00:00Z".into();
        save_message(&paths, &expired).unwrap();
        let conn = open_db(&paths).unwrap();
        conn.execute("DELETE FROM message_stats", []).unwrap();
        drop(conn);

        let settings = nexthrum_core::AppSettings {
            history_retention_days: 7,
            ..Default::default()
        };
        let mut repository = SqliteMessageRepository {
            paths: paths.clone(),
        };
        let mut incoming = message();
        incoming.id = 2;
        incoming.received_at = "2999-01-01T00:00:00+00:00".into();
        let error = repository.save_incoming(&settings, &incoming).unwrap_err();
        assert!(error.contains("unread"), "unexpected error: {error}");

        let ids: Vec<i64> = get_messages(&paths)
            .unwrap()
            .into_iter()
            .map(|item| item.id)
            .collect();
        assert_eq!(ids, vec![1], "insert and cleanup must both roll back");
    }

    #[test]
    fn migration_from_v1_adds_expiry_index_and_unread_stats() {
        let paths = paths();
        StoragePaths::ensure_parent(&paths.database_file).unwrap();
        let legacy = rusqlite::Connection::open(&paths.database_file).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE messages (
                    id INTEGER PRIMARY KEY, appid INTEGER NOT NULL, message TEXT NOT NULL,
                    title TEXT NOT NULL, priority INTEGER NOT NULL DEFAULT 0, date TEXT NOT NULL,
                    extras TEXT, read INTEGER NOT NULL DEFAULT 0,
                    received_at TEXT NOT NULL DEFAULT (datetime('now'))
                );
                CREATE INDEX idx_messages_date ON messages(date DESC);
                CREATE INDEX idx_messages_read ON messages(read);
                INSERT INTO messages (id, appid, message, title, date, read, received_at)
                VALUES (1, 1, 'unread', 't', '2026-01-01', 0, '2026-01-01T00:00:00Z'),
                       (2, 1, 'read', 't', '2026-01-01', 1, '2026-01-01T00:00:00Z');
                PRAGMA user_version = 1;",
            )
            .unwrap();
        drop(legacy);

        assert_eq!(get_unread_count(&paths).unwrap(), 1);
        let conn = open_db(&paths).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let index_sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master
                 WHERE type = 'index' AND name = 'idx_messages_received_at'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            index_sql.contains("ON messages(received_at)"),
            "v1 database must gain the plain received_at index: {index_sql}"
        );
        let mut stmt = conn
            .prepare("EXPLAIN QUERY PLAN SELECT 1 FROM messages WHERE received_at < ?1")
            .unwrap();
        let plans: Vec<String> = stmt
            .query_map(["2026-01-01"], |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plans
                .iter()
                .any(|plan| plan.contains("idx_messages_received_at")),
            "cleanup predicate must use the expiry index: {plans:?}"
        );
        drop(stmt);
        drop(conn);

        mark_read(&paths, 1).unwrap();
        assert_eq!(get_unread_count(&paths).unwrap(), 0);
        save_message(&paths, &message()).unwrap();
        assert_eq!(get_unread_count(&paths).unwrap(), 1);
        delete_message(&paths, 2).unwrap();
        assert_eq!(get_unread_count(&paths).unwrap(), 1);
    }

    #[test]
    fn bulk_cleanup_keeps_unread_count_and_triggers_consistent() {
        let paths = paths();
        for id in 1..=70 {
            let mut old = message();
            old.id = id;
            old.received_at = "2020-01-01T00:00:00Z".into();
            save_message(&paths, &old).unwrap();
        }
        for id in 100..=101 {
            let mut recent = message();
            recent.id = id;
            recent.received_at = "2999-01-01T00:00:00+00:00".into();
            save_message(&paths, &recent).unwrap();
        }
        assert_eq!(get_unread_count(&paths).unwrap(), 72);
        let settings = nexthrum_core::AppSettings {
            history_retention_days: 7,
            ..Default::default()
        };
        cleanup_old_messages(&paths, &settings).unwrap();

        assert_eq!(get_messages(&paths).unwrap().len(), 2);
        assert_eq!(get_unread_count(&paths).unwrap(), 2);

        let mut added = message();
        added.id = 200;
        save_message(&paths, &added).unwrap();
        assert_eq!(get_unread_count(&paths).unwrap(), 3);
        mark_read(&paths, 100).unwrap();
        assert_eq!(get_unread_count(&paths).unwrap(), 2);
        delete_message(&paths, 101).unwrap();
        assert_eq!(get_unread_count(&paths).unwrap(), 1);
    }

    #[test]
    fn cleanup_preserves_legacy_space_timestamp_cutoff_semantics() {
        // Fixed-string boundary checks matching SQLite's BINARY text predicate
        // `received_at < datetime('now', '-7 days')` in cleanup_expired_in.
        let fixed_cutoff = "2026-12-23 05:18:00";
        assert!("2026-12-23 05:17:59" < fixed_cutoff);
        assert!(!("2026-12-23 05:18:00" < fixed_cutoff));
        assert!("2026-12-23 05:18:01" > fixed_cutoff);
        // Date truncation removes the time and sorts before the same-day cutoff.
        assert!("2026-12-23" < fixed_cutoff);
        // `T` sorts after the space separator, so same-day modern ISO strings
        // sort after the space-format cutoff regardless of their clock time.
        assert!("2026-12-23T00:00:00+00:00" > fixed_cutoff);
        assert!("2026-12-23T05:18:00" > fixed_cutoff);
        // Timezone suffixes are compared as ASCII text, not parsed as instants.
        assert!("2026-12-23T05:18:00+00:00" < "2026-12-23T05:18:00-12:00");
        assert!("2026-12-23T05:18:00+14:00" > "2026-12-23T05:18:00+00:00");
        assert!("2026-12-23T05:18:00Z" > "2026-12-23T05:18:00+00:00");
        assert!("2026-12-22T23:59:59+00:00" < fixed_cutoff);

        let paths = paths();
        let conn = open_db(&paths).unwrap();
        let (cutoff, expired_space, kept_space, kept_modern): (String, String, String, String) =
            conn.query_row(
                "SELECT datetime('now', '-7 days'), \
                        datetime('now', '-7 days', '-1 second'), \
                        datetime('now', '-6 days'), \
                        strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now', '+1 hour')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        drop(conn);
        let cutoff_date = cutoff[..10].to_string();
        // The cleanup below evaluates datetime('now', '-7 days') again and can
        // cross a second boundary, so do not expect the previous exact cutoff
        // to survive. Kept rows use wide margins instead: now - 6 days in space
        // format and now + 1 hour in ISO format.
        assert!(kept_space > cutoff);
        assert!(kept_modern > cutoff);

        let expired = [
            "2020-01-01".to_string(),
            "2020-01-01T12:00:00Z".to_string(),
            "2020-01-01 12:00:00".to_string(),
            expired_space,
            cutoff_date,
        ];
        let kept = [kept_space, kept_modern, "2999-01-01 00:00:00".to_string()];
        for (id, received_at) in (1_i64..).zip(expired.iter().chain(kept.iter())) {
            let mut item = message();
            item.id = id;
            item.received_at = received_at.clone();
            save_message(&paths, &item).unwrap();
        }

        let settings = nexthrum_core::AppSettings {
            history_retention_days: 7,
            ..Default::default()
        };
        cleanup_old_messages(&paths, &settings).unwrap();

        let messages = get_messages(&paths).unwrap();
        assert_eq!(messages.len(), kept.len());
        for expected in &kept {
            assert!(messages.iter().any(|item| &item.received_at == expected));
        }
        assert_eq!(get_unread_count(&paths).unwrap(), kept.len() as i64);
    }

    #[test]
    fn search_preserves_underscore_wildcards_and_unicode_substrings() {
        let paths = paths();
        let mut unicode = message();
        unicode.id = 1;
        unicode.title = "构建完成 build ok".into();
        unicode.message = "部署完成".into();
        let mut underscore = message();
        underscore.id = 2;
        underscore.title = "100_ done".into();
        let mut other = message();
        other.id = 3;
        other.title = "100X done".into();
        save_message(&paths, &unicode).unwrap();
        save_message(&paths, &underscore).unwrap();
        save_message(&paths, &other).unwrap();

        let by_title = search_messages(&paths, "构建").unwrap();
        assert_eq!(by_title.messages.len(), 1);
        assert_eq!(by_title.messages[0].id, 1);
        let by_body = search_messages(&paths, "部署").unwrap();
        assert_eq!(by_body.messages.len(), 1);
        assert_eq!(by_body.messages[0].id, 1);

        // `_` is a literal character, not a single-character wildcard.
        let literal = search_messages(&paths, "100_").unwrap();
        assert_eq!(literal.messages.len(), 1);
        assert_eq!(literal.messages[0].id, 2);
        assert_eq!(literal.unread_count, 3);
    }
}
