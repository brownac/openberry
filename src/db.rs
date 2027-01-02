use crate::i18n;
use std::sync::Arc;
use std::time::Duration;

use libsql::{params, Builder, Connection, Database, Row};
use serde::Serialize;

pub const DEFAULT_URL: &str = "file:openberry.db";

/// Database filename used before the rename to OpenBerry. Adopted
/// automatically on first boot — see `adopt_legacy_database`.
const LEGACY_DB_FILE: &str = "huckleberry.db";

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS families (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    invite_code TEXT NOT NULL UNIQUE,
    units TEXT NOT NULL DEFAULT 'imperial',
    tracked_kinds TEXT NOT NULL DEFAULT 'sleep,nursing,bottle,diaper,pumping,solids,growth,medicine,temperature,vaccination,milestone,activity',
    day_start_hour INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    family_id INTEGER NOT NULL REFERENCES families(id),
    name TEXT NOT NULL,
    email TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT 'owner',
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_users_email ON users(email COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS sessions (
    token TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(user_id);

CREATE TABLE IF NOT EXISTS children (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    family_id INTEGER NOT NULL REFERENCES families(id),
    name TEXT NOT NULL,
    birth_date TEXT NOT NULL,
    sleep_goal_day_minutes INTEGER,
    sleep_goal_night_minutes INTEGER,
    wake_window_override_minutes INTEGER,
    sex TEXT,
    avatar_data_url TEXT,
    feed_interval_minutes INTEGER,
    feed_goal_ml INTEGER,
    medicine_interval_minutes INTEGER,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_children_family ON children(family_id);

CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    family_id INTEGER NOT NULL REFERENCES families(id),
    child_id INTEGER NOT NULL REFERENCES children(id),
    kind TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    amount_ml INTEGER,
    duration_minutes INTEGER,
    left_minutes INTEGER,
    right_minutes INTEGER,
    label TEXT,
    dose TEXT,
    subtype TEXT,
    note TEXT,
    weight_g INTEGER,
    height_mm INTEGER,
    head_mm INTEGER,
    temperature_c REAL,
    client_key TEXT,
    created_by INTEGER NOT NULL REFERENCES users(id),
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_events_child_started ON events(child_id, started_at DESC);
CREATE INDEX IF NOT EXISTS idx_events_family ON events(family_id, child_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_events_client_key ON events(family_id, client_key);

CREATE TABLE IF NOT EXISTS nursing_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    family_id INTEGER NOT NULL REFERENCES families(id),
    child_id INTEGER NOT NULL REFERENCES children(id),
    started_at INTEGER NOT NULL,
    left_seconds INTEGER NOT NULL DEFAULT 0,
    right_seconds INTEGER NOT NULL DEFAULT 0,
    active_side TEXT,
    side_since INTEGER,
    created_by INTEGER NOT NULL REFERENCES users(id),
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_nursing_sessions_child ON nursing_sessions(child_id);

CREATE TABLE IF NOT EXISTS import_previews (
    token TEXT PRIMARY KEY,
    family_id INTEGER NOT NULL REFERENCES families(id),
    user_id INTEGER NOT NULL REFERENCES users(id),
    child_id INTEGER NOT NULL REFERENCES children(id),
    csv_text TEXT NOT NULL,
    tz_offset INTEGER NOT NULL,
    format TEXT NOT NULL DEFAULT 'huckleberry',
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_import_previews_expires ON import_previews(expires_at);

CREATE TABLE IF NOT EXISTS jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    dedupe_key TEXT NOT NULL UNIQUE,
    family_id INTEGER NOT NULL REFERENCES families(id),
    user_id INTEGER NOT NULL REFERENCES users(id),
    child_id INTEGER NOT NULL REFERENCES children(id),
    payload TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    attempts INTEGER NOT NULL DEFAULT 0,
    result TEXT,
    error TEXT,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    finished_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_jobs_status ON jobs(status, id);
CREATE INDEX IF NOT EXISTS idx_jobs_family ON jobs(family_id, id DESC);

CREATE TABLE IF NOT EXISTS push_subscriptions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id),
    family_id INTEGER NOT NULL REFERENCES families(id),
    device_id TEXT NOT NULL,
    endpoint TEXT NOT NULL UNIQUE,
    p256dh TEXT NOT NULL,
    auth_secret TEXT NOT NULL,
    label TEXT NOT NULL DEFAULT 'This device',
    enabled INTEGER NOT NULL DEFAULT 1,
    notify_others INTEGER NOT NULL DEFAULT 1,
    notify_self_other_devices INTEGER NOT NULL DEFAULT 0,
    notify_origin_device INTEGER NOT NULL DEFAULT 0,
    notify_external_self INTEGER NOT NULL DEFAULT 1,
    notify_import_summary INTEGER NOT NULL DEFAULT 0,
    child_ids TEXT NOT NULL DEFAULT '',
    detail_level TEXT NOT NULL DEFAULT 'standard',
    show_child_name INTEGER NOT NULL DEFAULT 1,
    show_actor_name INTEGER NOT NULL DEFAULT 1,
    show_details INTEGER NOT NULL DEFAULT 1,
    show_free_text INTEGER NOT NULL DEFAULT 0,
    time_style TEXT NOT NULL DEFAULT 'clock',
    badge_mode TEXT NOT NULL DEFAULT 'count',
    badge_count INTEGER NOT NULL DEFAULT 0,
    quiet_start_minutes INTEGER,
    quiet_end_minutes INTEGER,
    quiet_mode TEXT NOT NULL DEFAULT 'defer',
    tz_offset_minutes INTEGER NOT NULL DEFAULT 0,
    daily_recap_enabled INTEGER NOT NULL DEFAULT 0,
    daily_recap_time_minutes INTEGER NOT NULL DEFAULT 1140,
    weekly_digest_enabled INTEGER NOT NULL DEFAULT 0,
    weekly_digest_day INTEGER NOT NULL DEFAULT 1,
    weekly_digest_time_minutes INTEGER NOT NULL DEFAULT 540,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    UNIQUE(user_id, device_id)
);
CREATE INDEX IF NOT EXISTS idx_push_subscriptions_family ON push_subscriptions(family_id, enabled);
CREATE INDEX IF NOT EXISTS idx_push_subscriptions_user ON push_subscriptions(user_id, last_seen_at DESC);

CREATE TABLE IF NOT EXISTS push_rules (
    subscription_id INTEGER NOT NULL REFERENCES push_subscriptions(id),
    kind TEXT NOT NULL,
    action TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 0,
    delay_minutes INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(subscription_id, kind, action)
);

CREATE TABLE IF NOT EXISTS push_deliveries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    subscription_id INTEGER NOT NULL REFERENCES push_subscriptions(id),
    family_id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    child_id INTEGER NOT NULL,
    event_id INTEGER,
    kind TEXT NOT NULL,
    action TEXT NOT NULL,
    source TEXT NOT NULL,
    snapshot_json TEXT NOT NULL,
    dedupe_key TEXT NOT NULL UNIQUE,
    deliver_at INTEGER NOT NULL,
    next_attempt_at INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at INTEGER NOT NULL,
    sent_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_push_deliveries_due ON push_deliveries(status, next_attempt_at, deliver_at, id);
CREATE INDEX IF NOT EXISTS idx_push_deliveries_event ON push_deliveries(family_id, event_id, status);
CREATE INDEX IF NOT EXISTS idx_push_deliveries_subscription ON push_deliveries(subscription_id, status, created_at DESC);

CREATE TABLE IF NOT EXISTS push_clears (
    user_id INTEGER PRIMARY KEY REFERENCES users(id),
    cleared_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS oauth_clients (
    client_id TEXT PRIMARY KEY,
    client_secret_hash TEXT,
    name TEXT NOT NULL,
    redirect_uris TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'read write',
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS oauth_grants (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id),
    client_id TEXT NOT NULL REFERENCES oauth_clients(client_id),
    scope TEXT NOT NULL,
    resource TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    refresh_expires_at INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_oauth_grants_user ON oauth_grants(user_id, client_id);

CREATE TABLE IF NOT EXISTS oauth_auth_codes (
    code_hash TEXT PRIMARY KEY,
    client_id TEXT NOT NULL,
    user_id INTEGER NOT NULL REFERENCES users(id),
    grant_id INTEGER NOT NULL REFERENCES oauth_grants(id),
    redirect_uri TEXT NOT NULL,
    code_challenge TEXT NOT NULL,
    scope TEXT NOT NULL,
    resource TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    used_at INTEGER
);

CREATE TABLE IF NOT EXISTS oauth_access_tokens (
    token_hash TEXT PRIMARY KEY,
    grant_id INTEGER NOT NULL REFERENCES oauth_grants(id),
    scope TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    revoked_at INTEGER,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_oauth_access_grant ON oauth_access_tokens(grant_id);

CREATE TABLE IF NOT EXISTS oauth_refresh_tokens (
    token_hash TEXT PRIMARY KEY,
    grant_id INTEGER NOT NULL REFERENCES oauth_grants(id),
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    used_at INTEGER,
    revoked_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_oauth_refresh_grant ON oauth_refresh_tokens(grant_id);

CREATE TABLE IF NOT EXISTS backup_previews (
    token TEXT PRIMARY KEY,
    family_id INTEGER NOT NULL REFERENCES families(id),
    user_id INTEGER NOT NULL REFERENCES users(id),
    snapshot TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_backup_previews_expires ON backup_previews(expires_at);

CREATE TABLE IF NOT EXISTS passkeys (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id),
    family_id INTEGER NOT NULL REFERENCES families(id),
    credential_id BLOB NOT NULL UNIQUE,
    name TEXT NOT NULL,
    passkey_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_passkeys_user ON passkeys(user_id, id);

CREATE TABLE IF NOT EXISTS passkey_challenges (
    token TEXT PRIMARY KEY,
    user_id INTEGER,
    kind TEXT NOT NULL,
    state_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_passkey_challenges_expires ON passkey_challenges(expires_at);

CREATE TABLE IF NOT EXISTS reminder_settings (
    family_id INTEGER PRIMARY KEY REFERENCES families(id),
    feeding_enabled INTEGER NOT NULL DEFAULT 0,
    feeding_interval_minutes INTEGER NOT NULL DEFAULT 180,
    sleep_enabled INTEGER NOT NULL DEFAULT 0,
    delay_minutes INTEGER NOT NULL DEFAULT 0,
    backup_reminder_enabled INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS event_attachments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    family_id INTEGER NOT NULL REFERENCES families(id),
    event_id INTEGER NOT NULL REFERENCES events(id),
    kind TEXT NOT NULL DEFAULT 'photo',
    stored_name TEXT NOT NULL,
    content_type TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_event_attachments_event_kind ON event_attachments(event_id, kind);
CREATE INDEX IF NOT EXISTS idx_event_attachments_family ON event_attachments(family_id);

CREATE TABLE IF NOT EXISTS schema_migrations (
    name TEXT PRIMARY KEY,
    applied_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS child_access (
    family_id INTEGER NOT NULL REFERENCES families(id),
    user_id INTEGER NOT NULL REFERENCES users(id),
    child_id INTEGER NOT NULL REFERENCES children(id),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, child_id)
);
CREATE INDEX IF NOT EXISTS idx_child_access_family_user ON child_access(family_id, user_id);
CREATE INDEX IF NOT EXISTS idx_child_access_child ON child_access(child_id);
"#;

/// Every log kind a family can choose to track. Stored on the family as a
/// comma-separated list in `tracked_kinds`; a kind absent from the list is
/// hidden everywhere and new logs of that kind are refused. Existing events
/// are kept, so turning a tracker back on brings its history back.
pub const TRACKABLE_KINDS: &[&str] = &[
    "sleep",
    "nursing",
    "bottle",
    "diaper",
    "pumping",
    "solids",
    "growth",
    "medicine",
    "temperature",
    "vaccination",
    "milestone",
    "activity",
];

pub const DEFAULT_TRACKED_KINDS: &str =
    "sleep,nursing,bottle,diaper,pumping,solids,growth,medicine,temperature,vaccination,milestone,activity";

pub fn default_tracked_kinds() -> Vec<String> {
    parse_tracked_kinds(DEFAULT_TRACKED_KINDS)
}

/// Parses a stored `tracked_kinds` value. Unknown entries are ignored and
/// the result is in canonical [`TRACKABLE_KINDS`] order; an empty stored
/// value means the family turned every tracker off.
pub fn parse_tracked_kinds(raw: &str) -> Vec<String> {
    let wanted: Vec<&str> = raw.split(',').map(str::trim).collect();
    TRACKABLE_KINDS
        .iter()
        .filter(|kind| wanted.iter().any(|entry| entry == *kind))
        .map(|kind| kind.to_string())
        .collect()
}

/// Validates a submitted tracker selection and renders it for storage, in
/// canonical order with duplicates removed.
pub fn format_tracked_kinds(kinds: &[String]) -> Result<String, String> {
    for kind in kinds {
        let kind = kind.trim();
        if !kind.is_empty() && !TRACKABLE_KINDS.contains(&kind) {
            return Err(i18n::trf("common.unknown_tracker_kind", &[("kind", kind.to_string())]));
        }
    }
    let cleaned: Vec<String> = kinds
        .iter()
        .map(|kind| kind.trim().to_string())
        .filter(|kind| !kind.is_empty())
        .collect();
    Ok(parse_tracked_kinds(&cleaned.join(",")).join(","))
}

pub async fn get_family_tracked_kinds(
    conn: &Connection,
    family_id: i64,
) -> libsql::Result<Vec<String>> {
    let mut rows = conn
        .query(
            "SELECT tracked_kinds FROM families WHERE id = ?1 LIMIT 1",
            [family_id],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(parse_tracked_kinds(row.get::<String>(0)?.as_str())),
        None => Ok(default_tracked_kinds()),
    }
}

pub async fn get_family_day_start_hour(
    conn: &Connection,
    family_id: i64,
) -> libsql::Result<u32> {
    let mut rows = conn
        .query(
            "SELECT day_start_hour FROM families WHERE id = ?1 LIMIT 1",
            [family_id],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(normalize_day_start_hour(row.get::<i64>(0).unwrap_or(0))),
        None => Ok(0),
    }
}

#[derive(Clone, Debug)]
pub struct FamilyBackupRow {
    pub id: i64,
    pub name: String,
    pub units: String,
    pub tracked_kinds: Vec<String>,
}

pub async fn list_families_for_backup(conn: &Connection) -> libsql::Result<Vec<FamilyBackupRow>> {
    let mut rows = conn
        .query(
            "SELECT id, name, units, tracked_kinds FROM families ORDER BY id",
            (),
        )
        .await?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await? {
        let tracked_raw: String = row.get(3)?;
        out.push(FamilyBackupRow {
            id: row.get(0)?,
            name: row.get(1)?,
            units: row.get(2)?,
            tracked_kinds: parse_tracked_kinds(&tracked_raw),
        });
    }
    Ok(out)
}

/// Allowed report-day boundary hours (local clock). 0 = midnight (default).
pub const DAY_START_HOUR_CHOICES: &[u32] = &[0, 1, 2, 3, 4, 5, 6];

pub fn normalize_day_start_hour(raw: i64) -> u32 {
    let raw = raw.clamp(0, 23) as u32;
    if DAY_START_HOUR_CHOICES.contains(&raw) { raw } else { 0 }
}

pub fn day_start_hour_label(hour: u32) -> &'static str {
    match hour {
        1 => "1:00 AM",
        2 => "2:00 AM",
        3 => "3:00 AM",
        4 => "4:00 AM",
        5 => "5:00 AM",
        6 => "6:00 AM",
        _ => "12:00 AM (midnight)",
    }
}

pub async fn set_family_day_start_hour(
    conn: &Connection,
    family_id: i64,
    hour: u32,
) -> libsql::Result<()> {
    let hour = normalize_day_start_hour(hour as i64) as i64;
    conn.execute(
        "UPDATE families SET day_start_hour = ?1 WHERE id = ?2",
        params![hour, family_id],
    )
    .await?;
    Ok(())
}

#[derive(Clone)]
pub struct Db {
    inner: Arc<Database>,
    pub remote: bool,
    pub label: String,
}

impl Db {
    pub async fn connect_from_env() -> Result<Self, String> {
        let url = std::env::var("TURSO_DATABASE_URL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_URL.to_string());
        let token = std::env::var("TURSO_AUTH_TOKEN").unwrap_or_default();
        // On hosts with an ephemeral filesystem a local SQLite file would
        // silently lose data between invocations. OPENBERRY_REQUIRE_REMOTE_DB=1
        // refuses to start in that case and requires the remote database.
        let remote = url.starts_with("libsql://")
            || url.starts_with("https://")
            || url.starts_with("http://");
        let require_remote = std::env::var("OPENBERRY_REQUIRE_REMOTE_DB")
            .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes"))
            .unwrap_or(false);
        if require_remote && !remote {
            return Err(
                "TURSO_DATABASE_URL must be a remote Turso URL (libsql://...) when \
                 OPENBERRY_REQUIRE_REMOTE_DB is set; local database files are not \
                 persistent on an ephemeral filesystem"
                    .to_string(),
            );
        }
        Self::connect(&url, &token).await
    }

    pub async fn connect(url: &str, token: &str) -> Result<Self, String> {
        let url = url.trim();
        if url.is_empty() {
            return Err("TURSO_DATABASE_URL is empty".to_string());
        }

        let remote = url.starts_with("libsql://")
            || url.starts_with("https://")
            || url.starts_with("http://");

        let database = if remote {
            let token = token.trim();
            if token.is_empty() {
                return Err("TURSO_AUTH_TOKEN is required for a remote Turso database".to_string());
            }
            Builder::new_remote(url.to_string(), token.to_string())
                .build()
                .await
                .map_err(|err| format!("could not open remote database: {err}"))?
        } else {
            let path = url.strip_prefix("file:").unwrap_or(url);
            adopt_legacy_database(path);
            Builder::new_local(path)
                .build()
                .await
                .map_err(|err| format!("could not open local database: {err}"))?
        };

        let db = Db {
            inner: Arc::new(database),
            remote,
            label: redact(url),
        };
        db.migrate().await?;
        Ok(db)
    }

    pub fn conn(&self) -> libsql::Result<Connection> {
        let conn = self.inner.connect()?;
        let _ = conn.busy_timeout(Duration::from_secs(5));
        Ok(conn)
    }

    async fn migrate(&self) -> Result<(), String> {
        let conn = self
            .inner
            .connect()
            .map_err(|err| format!("could not connect for migration: {err}"))?;
        conn.execute_batch(SCHEMA)
            .await
            .map_err(|err| format!("could not apply database schema: {err}"))?;
        // Families created before tracked_kinds/day_start_hour existed gain the
        // columns with defaults (all trackers on, midnight day boundary).
        let mut has_tracked_kinds = false;
        let mut has_day_start_hour = false;
        let mut columns = conn
            .query("PRAGMA table_info(families)", ())
            .await
            .map_err(|err| format!("could not inspect families table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect families table: {err}"))?
        {
            let name: String = row.get(1).unwrap_or_default();
            if name == "tracked_kinds" {
                has_tracked_kinds = true;
            }
            if name == "day_start_hour" {
                has_day_start_hour = true;
            }
        }
        if !has_tracked_kinds {
            conn.execute_batch(&format!(
                "ALTER TABLE families ADD COLUMN tracked_kinds TEXT NOT NULL DEFAULT '{DEFAULT_TRACKED_KINDS}'"
            ))
            .await
            .map_err(|err| format!("could not add tracked_kinds column: {err}"))?;
        }
        if !has_day_start_hour {
            conn.execute_batch(
                "ALTER TABLE families ADD COLUMN day_start_hour INTEGER NOT NULL DEFAULT 0"
            )
            .await
            .map_err(|err| format!("could not add day_start_hour column: {err}"))?;
        }
        // Caregivers created before roles existed become family owners, so
        // nobody loses access when roles are introduced.
        let mut has_role = false;
        let mut columns = conn
            .query("PRAGMA table_info(users)", ())
            .await
            .map_err(|err| format!("could not inspect users table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect users table: {err}"))?
        {
            let name: String = row.get(1).unwrap_or_default();
            if name == "role" {
                has_role = true;
            }
        }
        if !has_role {
            conn.execute_batch("ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'owner'")
                .await
                .map_err(|err| format!("could not add role column: {err}"))?;
        }

        // Import previews created before multi-format support gain a format column.
        let mut has_import_format = false;
        let mut columns = conn
            .query("PRAGMA table_info(import_previews)", ())
            .await
            .map_err(|err| format!("could not inspect import_previews table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect import_previews table: {err}"))?
        {
            let name: String = row.get(1).unwrap_or_default();
            if name == "format" {
                has_import_format = true;
            }
        }
        if !has_import_format {
            conn.execute_batch("ALTER TABLE import_previews ADD COLUMN format TEXT NOT NULL DEFAULT 'huckleberry'")
                .await
                .map_err(|err| format!("could not add import_previews.format column: {err}"))?;
        }
        // Children created before sleep goals existed gain optional columns;
        // NULL means the age-based default is used.
        let mut child_columns: Vec<String> = Vec::new();
        let mut columns = conn
            .query("PRAGMA table_info(children)", ())
            .await
            .map_err(|err| format!("could not inspect children table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect children table: {err}"))?
        {
            child_columns.push(row.get(1).unwrap_or_default());
        }
        for column in [
            "sleep_goal_day_minutes",
            "sleep_goal_night_minutes",
            "wake_window_override_minutes",
            "feed_goal_ml",
        ] {
            if !child_columns.iter().any(|name| name == column) {
                conn.execute_batch(&format!(
                    "ALTER TABLE children ADD COLUMN {column} INTEGER"
                ))
                .await
                .map_err(|err| format!("could not add {column} column: {err}"))?;
            }
        }
        if !child_columns.iter().any(|name| name == "sex") {
            conn.execute_batch("ALTER TABLE children ADD COLUMN sex TEXT")
                .await
                .map_err(|err| format!("could not add sex column: {err}"))?;
        }
        if !child_columns.iter().any(|name| name == "avatar_data_url") {
            conn.execute_batch("ALTER TABLE children ADD COLUMN avatar_data_url TEXT")
                .await
                .map_err(|err| format!("could not add avatar_data_url column: {err}"))?;
        }
        if !child_columns
            .iter()
            .any(|name| name == "feed_interval_minutes")
        {
            conn.execute_batch("ALTER TABLE children ADD COLUMN feed_interval_minutes INTEGER")
                .await
                .map_err(|err| format!("could not add feed_interval_minutes column: {err}"))?;
            // Preserve existing family-level feeding reminders by copying the
            // interval to each child when the family had feeding reminders on.
            conn.execute_batch(
                "UPDATE children SET feed_interval_minutes = (
                    SELECT rs.feeding_interval_minutes
                    FROM reminder_settings rs
                    WHERE rs.family_id = children.family_id
                      AND rs.feeding_enabled = 1
                )
                WHERE feed_interval_minutes IS NULL
                  AND EXISTS (
                    SELECT 1 FROM reminder_settings rs
                    WHERE rs.family_id = children.family_id
                      AND rs.feeding_enabled = 1
                  )",
            )
            .await
            .map_err(|err| format!("could not migrate feeding reminder settings: {err}"))?;
        }
        if !child_columns
            .iter()
            .any(|name| name == "medicine_interval_minutes")
        {
            conn.execute_batch("ALTER TABLE children ADD COLUMN medicine_interval_minutes INTEGER")
                .await
                .map_err(|err| format!("could not add medicine_interval_minutes column: {err}"))?;
        }
        // Offline queue idempotency: a client-supplied key per logged event.
        let mut event_columns: Vec<String> = Vec::new();
        let mut columns = conn
            .query("PRAGMA table_info(events)", ())
            .await
            .map_err(|err| format!("could not inspect events table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect events table: {err}"))?
        {
            event_columns.push(row.get(1).unwrap_or_default());
        }
        if !event_columns.iter().any(|name| name == "client_key") {
            conn.execute_batch("ALTER TABLE events ADD COLUMN client_key TEXT")
                .await
                .map_err(|err| format!("could not add client_key column: {err}"))?;
        }
        conn.execute_batch(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_events_client_key ON events(family_id, client_key)",
        )
        .await
        .map_err(|err| format!("could not create client_key index: {err}"))?;
        // Reminder settings gained a configurable delay (0 = send on time).
        let mut reminder_columns: Vec<String> = Vec::new();
        let mut columns = conn
            .query("PRAGMA table_info(reminder_settings)", ())
            .await
            .map_err(|err| format!("could not inspect reminder_settings table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect reminder_settings table: {err}"))?
        {
            reminder_columns.push(row.get(1).unwrap_or_default());
        }
        if !reminder_columns
            .iter()
            .any(|name| name == "delay_minutes")
        {
            conn.execute_batch(
                "ALTER TABLE reminder_settings ADD COLUMN delay_minutes INTEGER NOT NULL DEFAULT 0",
            )
            .await
            .map_err(|err| format!("could not add reminder_settings.delay_minutes column: {err}"))?;
        }
        // Push rules gained a configurable delay (0 = send on time).
        let mut push_rule_columns: Vec<String> = Vec::new();
        let mut columns = conn
            .query("PRAGMA table_info(push_rules)", ())
            .await
            .map_err(|err| format!("could not inspect push_rules table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect push_rules table: {err}"))?
        {
            push_rule_columns.push(row.get(1).unwrap_or_default());
        }
        if !push_rule_columns
            .iter()
            .any(|name| name == "delay_minutes")
        {
            conn.execute_batch(
                "ALTER TABLE push_rules ADD COLUMN delay_minutes INTEGER NOT NULL DEFAULT 0",
            )
            .await
            .map_err(|err| format!("could not add push_rules.delay_minutes column: {err}"))?;
        }
        // Devices saved under the old elapsed-time default now show clock time.
        // Run this once: users may later choose elapsed time on purpose, and a
        // repeated update on every boot would silently reset that choice.
        let marked = conn
            .execute(
                "INSERT INTO schema_migrations (name, applied_at) VALUES (?1, ?2)
                 ON CONFLICT(name) DO NOTHING",
                params!["push_time_style_clock", chrono::Utc::now().timestamp()],
            )
            .await
            .map_err(|err| format!("could not record migration: {err}"))?;
        if marked > 0 {
            conn.execute_batch(
                "UPDATE push_subscriptions SET time_style = 'clock' WHERE time_style = 'relative'",
            )
            .await
            .map_err(|err| format!("could not migrate push time display: {err}"))?;
        }
        // Per-device daily recap notification (opt-in).
        let mut push_sub_columns: Vec<String> = Vec::new();
        let mut columns = conn
            .query("PRAGMA table_info(push_subscriptions)", ())
            .await
            .map_err(|err| format!("could not inspect push_subscriptions table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect push_subscriptions table: {err}"))?
        {
            push_sub_columns.push(row.get(1).unwrap_or_default());
        }
        if !push_sub_columns.iter().any(|name| name == "daily_recap_enabled") {
            conn.execute_batch(
                "ALTER TABLE push_subscriptions ADD COLUMN daily_recap_enabled INTEGER NOT NULL DEFAULT 0",
            )
            .await
            .map_err(|err| {
                format!("could not add push_subscriptions.daily_recap_enabled column: {err}")
            })?;
        }
        if !push_sub_columns
            .iter()
            .any(|name| name == "daily_recap_time_minutes")
        {
            conn.execute_batch(
                "ALTER TABLE push_subscriptions ADD COLUMN daily_recap_time_minutes INTEGER NOT NULL DEFAULT 1140",
            )
            .await
            .map_err(|err| {
                format!(
                    "could not add push_subscriptions.daily_recap_time_minutes column: {err}"
                )
            })?;
        }
        let mut reminder_columns: Vec<String> = Vec::new();
        let mut columns = conn
            .query("PRAGMA table_info(reminder_settings)", ())
            .await
            .map_err(|err| format!("could not inspect reminder_settings table: {err}"))?;
        while let Some(row) = columns
            .next()
            .await
            .map_err(|err| format!("could not inspect reminder_settings table: {err}"))?
        {
            reminder_columns.push(row.get(1).unwrap_or_default());
        }
        if !reminder_columns
            .iter()
            .any(|name| name == "backup_reminder_enabled")
        {
            conn.execute_batch(
                "ALTER TABLE reminder_settings ADD COLUMN backup_reminder_enabled INTEGER NOT NULL DEFAULT 0",
            )
            .await
            .map_err(|err| {
                format!(
                    "could not add reminder_settings.backup_reminder_enabled column: {err}"
                )
            })?;
        }
        if !push_sub_columns
            .iter()
            .any(|name| name == "weekly_digest_enabled")
        {
            conn.execute_batch(
                "ALTER TABLE push_subscriptions ADD COLUMN weekly_digest_enabled INTEGER NOT NULL DEFAULT 0",
            )
            .await
            .map_err(|err| {
                format!(
                    "could not add push_subscriptions.weekly_digest_enabled column: {err}"
                )
            })?;
        }
        if !push_sub_columns
            .iter()
            .any(|name| name == "weekly_digest_day")
        {
            conn.execute_batch(
                "ALTER TABLE push_subscriptions ADD COLUMN weekly_digest_day INTEGER NOT NULL DEFAULT 1",
            )
            .await
            .map_err(|err| {
                format!("could not add push_subscriptions.weekly_digest_day column: {err}")
            })?;
        }
        if !push_sub_columns
            .iter()
            .any(|name| name == "weekly_digest_time_minutes")
        {
            conn.execute_batch(
                "ALTER TABLE push_subscriptions ADD COLUMN weekly_digest_time_minutes INTEGER NOT NULL DEFAULT 540",
            )
            .await
            .map_err(|err| {
                format!(
                    "could not add push_subscriptions.weekly_digest_time_minutes column: {err}"
                )
            })?;
        }
        Ok(())
    }
}

/// If the database at `path` does not exist yet but a pre-rename database
/// sits next to it under the legacy filename, rename it (plus any -wal/-shm
/// sidecars) so an upgraded install keeps its data instead of starting empty.
fn adopt_legacy_database(path: &str) {
    use std::path::Path;

    let target = Path::new(path);
    if target.exists() || target.file_name().is_none() {
        return;
    }
    let Some(dir) = target.parent() else {
        return;
    };
    let legacy = dir.join(LEGACY_DB_FILE);
    if !legacy.exists() {
        return;
    }
    for suffix in ["", "-wal", "-shm"] {
        let from = if suffix.is_empty() {
            legacy.clone()
        } else {
            let mut name = legacy.clone().into_os_string();
            name.push(suffix);
            std::path::PathBuf::from(name)
        };
        if !from.exists() {
            continue;
        }
        let to_name = format!(
            "{}{}",
            target.file_name().unwrap().to_string_lossy(),
            suffix
        );
        let to = dir.join(to_name);
        match std::fs::rename(&from, &to) {
            Ok(()) => tracing::info!(
                from = %from.display(),
                to = %to.display(),
                "adopted pre-rename database file"
            ),
            Err(err) => tracing::warn!(
                from = %from.display(),
                error = %err,
                "could not adopt pre-rename database file; starting with a new database"
            ),
        }
    }
}

fn redact(url: &str) -> String {
    match url.split_once("authToken=") {
        Some((head, _)) => format!("{head}authToken=<redacted>"),
        None => url.to_string(),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Child {
    pub id: i64,
    pub family_id: i64,
    pub name: String,
    pub birth_date: String,
    pub sleep_goal_day_minutes: Option<i64>,
    pub sleep_goal_night_minutes: Option<i64>,
    pub wake_window_override_minutes: Option<i64>,
    pub sex: Option<String>,
    pub avatar_data_url: Option<String>,
    /// Minutes between feeds for the optional next-feed reminder. NULL/0 = off.
    /// Nursing and bottle events count as feeds; solids do not.
    pub feed_interval_minutes: Option<i64>,
    /// Optional daily bottle volume goal in ml (canonical). NULL = no goal.
    pub feed_goal_ml: Option<i64>,
    /// Minutes between medicine doses for the optional next-dose reminder. NULL/0 = off.
    pub medicine_interval_minutes: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Member {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub role: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct Event {
    pub id: i64,
    pub family_id: i64,
    pub child_id: i64,
    pub kind: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub amount_ml: Option<i64>,
    pub duration_minutes: Option<i64>,
    pub left_minutes: Option<i64>,
    pub right_minutes: Option<i64>,
    pub label: Option<String>,
    pub dose: Option<String>,
    pub subtype: Option<String>,
    pub note: Option<String>,
    pub weight_g: Option<i64>,
    pub height_mm: Option<i64>,
    pub head_mm: Option<i64>,
    pub temperature_c: Option<f64>,
    pub created_by: i64,
    pub created_at: i64,
    pub created_by_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct NewEvent {
    pub family_id: i64,
    pub child_id: i64,
    pub kind: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub amount_ml: Option<i64>,
    pub duration_minutes: Option<i64>,
    pub left_minutes: Option<i64>,
    pub right_minutes: Option<i64>,
    pub label: Option<String>,
    pub dose: Option<String>,
    pub subtype: Option<String>,
    pub note: Option<String>,
    pub weight_g: Option<i64>,
    pub height_mm: Option<i64>,
    pub head_mm: Option<i64>,
    pub temperature_c: Option<f64>,
    pub client_key: Option<String>,
    pub created_by: i64,
    pub created_at: i64,
}

const EVENT_SELECT: &str = "SELECT e.id, e.family_id, e.child_id, e.kind, e.started_at, e.ended_at,
    e.amount_ml, e.duration_minutes, e.left_minutes, e.right_minutes, e.label, e.dose,
    e.subtype, e.note, e.weight_g, e.height_mm, e.head_mm, e.temperature_c, e.created_by,
    e.created_at, COALESCE(u.name, 'Caregiver')
    FROM events e LEFT JOIN users u ON u.id = e.created_by";

fn event_from_row(row: &Row) -> libsql::Result<Event> {
    Ok(Event {
        id: row.get(0)?,
        family_id: row.get(1)?,
        child_id: row.get(2)?,
        kind: row.get(3)?,
        started_at: row.get(4)?,
        ended_at: row.get(5)?,
        amount_ml: row.get(6)?,
        duration_minutes: row.get(7)?,
        left_minutes: row.get(8)?,
        right_minutes: row.get(9)?,
        label: row.get(10)?,
        dose: row.get(11)?,
        subtype: row.get(12)?,
        note: row.get(13)?,
        weight_g: row.get(14)?,
        height_mm: row.get(15)?,
        head_mm: row.get(16)?,
        temperature_c: row.get(17)?,
        created_by: row.get(18)?,
        created_at: row.get(19)?,
        created_by_name: row.get(20)?,
    })
}

async fn collect_events(mut rows: libsql::Rows) -> libsql::Result<Vec<Event>> {
    let mut events = Vec::new();
    while let Some(row) = rows.next().await? {
        events.push(event_from_row(&row)?);
    }
    Ok(events)
}

const CHILD_SELECT: &str = "SELECT id, family_id, name, birth_date,
    sleep_goal_day_minutes, sleep_goal_night_minutes, wake_window_override_minutes,
    sex, avatar_data_url, feed_interval_minutes, feed_goal_ml, medicine_interval_minutes
    FROM children";

fn child_from_row(row: &Row) -> libsql::Result<Child> {
    Ok(Child {
        id: row.get(0)?,
        family_id: row.get(1)?,
        name: row.get(2)?,
        birth_date: row.get(3)?,
        sleep_goal_day_minutes: row.get(4)?,
        sleep_goal_night_minutes: row.get(5)?,
        wake_window_override_minutes: row.get(6)?,
        sex: row.get(7)?,
        avatar_data_url: row.get(8)?,
        feed_interval_minutes: row.get(9)?,
        feed_goal_ml: row.get(10)?,
        medicine_interval_minutes: row.get(11)?,
    })
}

pub async fn list_children(
    conn: &Connection,
    family_id: i64,
) -> libsql::Result<Vec<Child>> {
    let sql = format!(
        "{CHILD_SELECT} WHERE family_id = ?1 ORDER BY created_at ASC, id ASC"
    );
    let mut rows = conn.query(&sql, [family_id]).await?;
    let mut children = Vec::new();
    while let Some(row) = rows.next().await? {
        children.push(child_from_row(&row)?);
    }
    Ok(children)
}

pub async fn get_child(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<Option<Child>> {
    let sql = format!("{CHILD_SELECT} WHERE id = ?1 AND family_id = ?2 LIMIT 1");
    let mut rows = conn.query(&sql, [child_id, family_id]).await?;
    match rows.next().await? {
        Some(row) => Ok(Some(child_from_row(&row)?)),
        None => Ok(None),
    }
}

/// Returns true when a caregiver has explicit per-child access rows.
/// No rows means unrestricted access (backward compatible default).
pub async fn child_access_is_restricted(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
) -> libsql::Result<bool> {
    let mut rows = conn
        .query(
            "SELECT 1 FROM child_access WHERE family_id = ?1 AND user_id = ?2 LIMIT 1",
            params![family_id, user_id],
        )
        .await?;
    Ok(rows.next().await?.is_some())
}

pub async fn list_child_access_grants(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
) -> libsql::Result<Vec<i64>> {
    let mut rows = conn
        .query(
            "SELECT child_id FROM child_access WHERE family_id = ?1 AND user_id = ?2 ORDER BY child_id ASC",
            params![family_id, user_id],
        )
        .await?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next().await? {
        ids.push(row.get::<i64>(0)?);
    }
    Ok(ids)
}

fn role_is_owner(role: &str) -> bool {
    role == "owner"
}

/// Lists children visible to a user. Owners and users with no explicit
/// access rows see all family children (backward compatible).
pub async fn list_accessible_children(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    role: &str,
) -> libsql::Result<Vec<Child>> {
    if role_is_owner(role) || !child_access_is_restricted(conn, family_id, user_id).await? {
        return list_children(conn, family_id).await;
    }
    let sql = format!(
        "{CHILD_SELECT}
         WHERE family_id = ?1
           AND id IN (SELECT child_id FROM child_access WHERE family_id = ?1 AND user_id = ?2)
         ORDER BY created_at ASC, id ASC"
    );
    let mut rows = conn.query(&sql, params![family_id, user_id]).await?;
    let mut children = Vec::new();
    while let Some(row) = rows.next().await? {
        children.push(child_from_row(&row)?);
    }
    Ok(children)
}

pub async fn user_can_access_child(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    role: &str,
    child_id: i64,
) -> libsql::Result<bool> {
    if role_is_owner(role) {
        // Owner must still belong to family/child family; caller checks family via get_child when needed.
        return Ok(get_child(conn, family_id, child_id).await?.is_some());
    }
    if !child_access_is_restricted(conn, family_id, user_id).await? {
        return Ok(get_child(conn, family_id, child_id).await?.is_some());
    }
    let mut rows = conn
        .query(
            "SELECT 1
             FROM child_access ca
             JOIN children c ON c.id = ca.child_id AND c.family_id = ca.family_id
             WHERE ca.family_id = ?1 AND ca.user_id = ?2 AND ca.child_id = ?3
             LIMIT 1",
            params![family_id, user_id, child_id],
        )
        .await?;
    Ok(rows.next().await?.is_some())
}

/// Checks per-child access when the caller has not loaded the user's role.
pub async fn user_id_can_access_child(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    child_id: i64,
) -> libsql::Result<bool> {
    let role = member_role_for_family(conn, family_id, user_id)
        .await?
        .unwrap_or_default();
    user_can_access_child(conn, family_id, user_id, &role, child_id).await
}

pub async fn get_accessible_child(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    role: &str,
    child_id: i64,
) -> libsql::Result<Option<Child>> {
    if !user_can_access_child(conn, family_id, user_id, role, child_id).await? {
        return Ok(None);
    }
    get_child(conn, family_id, child_id).await
}

/// Replaces a caregiver's per-child access grants. An empty `child_ids`
/// list removes restrictions (meaning access to all children).
pub async fn set_child_access(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    child_ids: &[i64],
    created_at: i64,
) -> libsql::Result<()> {
    conn.execute(
        "DELETE FROM child_access WHERE family_id = ?1 AND user_id = ?2",
        params![family_id, user_id],
    )
    .await?;
    for child_id in child_ids {
        conn.execute(
            "INSERT OR IGNORE INTO child_access (family_id, user_id, child_id, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![family_id, user_id, child_id, created_at],
        )
        .await?;
    }
    Ok(())
}

pub async fn clear_child_access_for_user(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
) -> libsql::Result<()> {
    conn.execute(
        "DELETE FROM child_access WHERE family_id = ?1 AND user_id = ?2",
        params![family_id, user_id],
    )
    .await?;
    Ok(())
}

pub async fn earliest_event_started_at(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<Option<i64>> {
    let mut rows = conn
        .query(
            "SELECT MIN(started_at) FROM events WHERE family_id = ?1 AND child_id = ?2",
            params![family_id, child_id],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(row.get::<Option<i64>>(0)?),
        None => Ok(None),
    }
}

pub async fn create_child(
    conn: &Connection,
    family_id: i64,
    name: &str,
    birth_date: &str,
    created_at: i64,
) -> libsql::Result<i64> {
    conn.execute(
        "INSERT INTO children (family_id, name, birth_date, created_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![family_id, name, birth_date, created_at],
    )
    .await?;
    Ok(conn.last_insert_rowid())
}

pub async fn update_child(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    name: &str,
    birth_date: &str,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "UPDATE children SET name = ?1, birth_date = ?2
             WHERE id = ?3 AND family_id = ?4",
            params![name, birth_date, child_id, family_id],
        )
        .await?;
    Ok(changed > 0)
}

pub async fn update_child_sex(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    sex: Option<&str>,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "UPDATE children SET sex = ?1 WHERE id = ?2 AND family_id = ?3",
            params![sex, child_id, family_id],
        )
        .await?;
    Ok(changed > 0)
}

pub async fn update_child_avatar(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    avatar_data_url: Option<&str>,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "UPDATE children SET avatar_data_url = ?1
             WHERE id = ?2 AND family_id = ?3",
            params![avatar_data_url, child_id, family_id],
        )
        .await?;
    Ok(changed > 0)
}

pub async fn update_child_sleep_plan(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    day_goal_minutes: Option<i64>,
    night_goal_minutes: Option<i64>,
    wake_window_override_minutes: Option<i64>,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "UPDATE children SET sleep_goal_day_minutes = ?1,
                 sleep_goal_night_minutes = ?2, wake_window_override_minutes = ?3
             WHERE id = ?4 AND family_id = ?5",
            params![
                day_goal_minutes,
                night_goal_minutes,
                wake_window_override_minutes,
                child_id,
                family_id
            ],
        )
        .await?;
    Ok(changed > 0)
}

pub async fn update_child_feed_interval(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    feed_interval_minutes: Option<i64>,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "UPDATE children SET feed_interval_minutes = ?1
             WHERE id = ?2 AND family_id = ?3",
            params![feed_interval_minutes, child_id, family_id],
        )
        .await?;
    Ok(changed > 0)
}

pub async fn update_child_medicine_interval(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    medicine_interval_minutes: Option<i64>,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "UPDATE children SET medicine_interval_minutes = ?1
             WHERE id = ?2 AND family_id = ?3",
            params![medicine_interval_minutes, child_id, family_id],
        )
        .await?;
    Ok(changed > 0)
}

pub async fn update_child_feed_goal(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    feed_goal_ml: Option<i64>,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "UPDATE children SET feed_goal_ml = ?1
             WHERE id = ?2 AND family_id = ?3",
            params![feed_goal_ml, child_id, family_id],
        )
        .await?;
    Ok(changed > 0)
}

/// Deletes a child profile and all child-owned rows. Scoped to the family;
/// returns `Ok(false)` when the child does not belong to the family.
pub async fn delete_child(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<bool> {
    // Ensure the child belongs to this family before touching dependent rows.
    if get_child(conn, family_id, child_id).await?.is_none() {
        return Ok(false);
    }

    conn.execute("BEGIN IMMEDIATE", ()).await?;
    let result: libsql::Result<()> = async {
        conn.execute(
            "DELETE FROM event_attachments WHERE family_id = ?1 AND event_id IN (SELECT id FROM events WHERE family_id = ?1 AND child_id = ?2)",
            params![family_id, child_id],
        )
        .await?;
        conn.execute(
            "DELETE FROM events WHERE family_id = ?1 AND child_id = ?2",
            params![family_id, child_id],
        )
        .await?;
        conn.execute(
            "DELETE FROM nursing_sessions WHERE family_id = ?1 AND child_id = ?2",
            params![family_id, child_id],
        )
        .await?;
        conn.execute(
            "DELETE FROM import_previews WHERE family_id = ?1 AND child_id = ?2",
            params![family_id, child_id],
        )
        .await?;
        conn.execute(
            "DELETE FROM jobs WHERE family_id = ?1 AND child_id = ?2",
            params![family_id, child_id],
        )
        .await?;
        conn.execute(
            "DELETE FROM push_deliveries WHERE family_id = ?1 AND child_id = ?2",
            params![family_id, child_id],
        )
        .await?;
        conn.execute(
            "DELETE FROM child_access WHERE family_id = ?1 AND child_id = ?2",
            params![family_id, child_id],
        )
        .await?;

        // Remove the deleted child from any push subscription child filters.
        let mut rows = conn
            .query(
                "SELECT id, child_ids FROM push_subscriptions WHERE family_id = ?1 AND child_ids <> ''",
                [family_id],
            )
            .await?;
        let mut updates: Vec<(i64, String)> = Vec::new();
        while let Some(row) = rows.next().await? {
            let sub_id: i64 = row.get(0)?;
            let raw: String = row.get::<String>(1).unwrap_or_default();
            let filtered: Vec<String> = raw
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .filter(|value| value.parse::<i64>().ok() != Some(child_id))
                .map(|value| value.to_string())
                .collect();
            let next = filtered.join(",");
            if next != raw {
                updates.push((sub_id, next));
            }
        }
        for (sub_id, next) in updates {
            conn.execute(
                "UPDATE push_subscriptions SET child_ids = ?1 WHERE id = ?2 AND family_id = ?3",
                params![next, sub_id, family_id],
            )
            .await?;
        }

        conn.execute(
            "DELETE FROM children WHERE id = ?1 AND family_id = ?2",
            params![child_id, family_id],
        )
        .await?;
        Ok(())
    }
    .await;

    match result {
        Ok(()) => {
            conn.execute("COMMIT", ()).await?;
            Ok(true)
        }
        Err(err) => {
            let _ = conn.execute("ROLLBACK", ()).await;
            Err(err)
        }
    }
}

pub async fn member_role_for_family(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
) -> libsql::Result<Option<String>> {
    let mut rows = conn
        .query(
            "SELECT role FROM users WHERE family_id = ?1 AND id = ?2 LIMIT 1",
            params![family_id, user_id],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(row.get::<String>(0)?)),
        None => Ok(None),
    }
}

pub async fn list_members(
    conn: &Connection,
    family_id: i64,
) -> libsql::Result<Vec<Member>> {
    let mut rows = conn
        .query(
            "SELECT id, name, email, role FROM users WHERE family_id = ?1 ORDER BY created_at ASC, id ASC",
            [family_id],
        )
        .await?;
    let mut members = Vec::new();
    while let Some(row) = rows.next().await? {
        members.push(Member {
            id: row.get(0)?,
            name: row.get(1)?,
            email: row.get(2)?,
            role: row.get(3)?,
        });
    }
    Ok(members)
}

pub async fn active_sleep(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<Option<Event>> {
    let sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2
         AND e.kind = 'sleep' AND e.ended_at IS NULL
         ORDER BY e.started_at DESC, e.id DESC LIMIT 1"
    );
    let mut rows = conn.query(&sql, [family_id, child_id]).await?;
    match rows.next().await? {
        Some(row) => Ok(Some(event_from_row(&row)?)),
        None => Ok(None),
    }
}

#[derive(Clone, Debug, Default)]
pub struct NursingSession {
    pub started_at: i64,
    pub left_seconds: i64,
    pub right_seconds: i64,
    pub active_side: Option<String>,
    pub side_since: Option<i64>,
    pub created_by_name: String,
}

pub async fn active_nursing(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<Option<NursingSession>> {
    let mut rows = conn
        .query(
            "SELECT s.started_at, s.left_seconds, s.right_seconds, s.active_side, s.side_since,
                    COALESCE(u.name, 'Caregiver')
             FROM nursing_sessions s LEFT JOIN users u ON u.id = s.created_by
             WHERE s.family_id = ?1 AND s.child_id = ?2
             ORDER BY s.id DESC LIMIT 1",
            [family_id, child_id],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(NursingSession {
            started_at: row.get(0)?,
            left_seconds: row.get(1)?,
            right_seconds: row.get(2)?,
            active_side: row.get(3)?,
            side_since: row.get(4)?,
            created_by_name: row.get(5)?,
        })),
        None => Ok(None),
    }
}

/// Totals including the in-progress side segment, computed against `now`.
fn nursing_accumulated(session: &NursingSession, now: i64) -> (i64, i64) {
    let mut left = session.left_seconds.max(0);
    let mut right = session.right_seconds.max(0);
    if let (Some(side), Some(since)) = (session.active_side.as_deref(), session.side_since) {
        let elapsed = (now - since).max(0);
        match side {
            "left" => left += elapsed,
            "right" => right += elapsed,
            _ => {}
        }
    }
    (left, right)
}

fn seconds_to_minutes(seconds: i64) -> i64 {
    if seconds <= 0 {
        0
    } else {
        (seconds + 59) / 60
    }
}

/// Starts the shared sleep timer for a child, or returns the one already
/// running (started from any device in the family). The timer is the open
/// `sleep` event row (`ended_at IS NULL`), so SweetSpot and daily totals
/// see it exactly as they saw the old server-side timer.
pub async fn start_sleep(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    user_id: i64,
    started_at: i64,
    now: i64,
) -> libsql::Result<Event> {
    if let Some(active) = active_sleep(conn, family_id, child_id).await? {
        return Ok(active);
    }
    insert_event(
        conn,
        &NewEvent {
            family_id,
            child_id,
            kind: "sleep".to_string(),
            started_at,
            ended_at: None,
            created_by: user_id,
            created_at: now,
            ..Default::default()
        },
    )
    .await?;
    // Two devices starting at the same moment can both pass the check
    // above; keep only the earliest open row.
    let sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2
         AND e.kind = 'sleep' AND e.ended_at IS NULL
         ORDER BY e.started_at ASC, e.id ASC"
    );
    let rows = conn.query(&sql, [family_id, child_id]).await?;
    let opens = collect_events(rows).await?;
    for extra in opens.iter().skip(1) {
        delete_event(conn, family_id, extra.id).await?;
    }
    match active_sleep(conn, family_id, child_id).await? {
        Some(active) => Ok(active),
        None => Err(libsql::Error::QueryReturnedNoRows),
    }
}

pub enum SleepWakeOutcome {
    Woke,
    /// Woken within a second of starting — treated as a double-tap.
    Discarded,
    /// Running for over 24 hours; the timer is discarded so it cannot get stuck.
    TooLong,
    /// End time would be before the start time (clock skew / bad data); discarded.
    EndedBeforeStart,
    /// No timer was running (another device already woke the child).
    None,
}

/// Ends the shared sleep timer, whoever started it.
pub async fn wake_sleep(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    now: i64,
) -> libsql::Result<SleepWakeOutcome> {
    let Some(active) = active_sleep(conn, family_id, child_id).await? else {
        return Ok(SleepWakeOutcome::None);
    };
    let duration = now - active.started_at;
    if duration < 0 {
        delete_event(conn, family_id, active.id).await?;
        return Ok(SleepWakeOutcome::EndedBeforeStart);
    }
    if duration < 1 {
        delete_event(conn, family_id, active.id).await?;
        return Ok(SleepWakeOutcome::Discarded);
    }
    if duration > 24 * 3600 {
        delete_event(conn, family_id, active.id).await?;
        return Ok(SleepWakeOutcome::TooLong);
    }
    let changed = conn
        .execute(
            "UPDATE events SET ended_at = ?1
             WHERE id = ?2 AND family_id = ?3 AND ended_at IS NULL",
            params![now, active.id, family_id],
        )
        .await?;
    if changed == 0 {
        // Another device woke the child first.
        return Ok(SleepWakeOutcome::None);
    }
    Ok(SleepWakeOutcome::Woke)
}

/// Starts the shared nursing timer, or returns the one already running.
/// `side` is the initially active side (`None` starts paused); the
/// remaining arguments let a device adopt a timer it started offline
/// under the previous local-only flow.
#[allow(clippy::too_many_arguments)]
pub async fn start_nursing(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    user_id: i64,
    side: Option<&str>,
    started_at: i64,
    left_seconds: i64,
    right_seconds: i64,
    side_since: Option<i64>,
    now: i64,
) -> libsql::Result<NursingSession> {
    if let Some(existing) = active_nursing(conn, family_id, child_id).await? {
        return Ok(existing);
    }
    let inserted = conn
        .execute(
            "INSERT INTO nursing_sessions (
                family_id, child_id, started_at, left_seconds, right_seconds,
                active_side, side_since, created_by, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                family_id,
                child_id,
                started_at,
                left_seconds.max(0),
                right_seconds.max(0),
                side,
                side_since,
                user_id,
                now,
            ],
        )
        .await;
    if inserted.is_err() {
        // Lost a race with another device's start; return theirs.
        if let Some(existing) = active_nursing(conn, family_id, child_id).await? {
            return Ok(existing);
        }
    }
    match active_nursing(conn, family_id, child_id).await? {
        Some(session) => Ok(session),
        None => Err(libsql::Error::QueryReturnedNoRows),
    }
}

/// Tapping a side: switches to it, or pauses when it is already active.
/// Elapsed time is folded into the stored totals server-side, so every
/// device accumulates the same numbers regardless of its clock.
pub async fn toggle_nursing_side(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    side: &str,
    now: i64,
) -> libsql::Result<Option<NursingSession>> {
    let Some(session) = active_nursing(conn, family_id, child_id).await? else {
        return Ok(None);
    };
    let (left, right) = nursing_accumulated(&session, now);
    let (active_side, side_since) = if session.active_side.as_deref() == Some(side) {
        (None, None)
    } else {
        (Some(side), Some(now))
    };
    conn.execute(
        "UPDATE nursing_sessions
         SET left_seconds = ?1, right_seconds = ?2, active_side = ?3, side_since = ?4
         WHERE family_id = ?5 AND child_id = ?6",
        params![left, right, active_side, side_since, family_id, child_id],
    )
    .await?;
    active_nursing(conn, family_id, child_id).await
}

pub enum NursingFinishOutcome {
    Saved(i64),
    Empty,
    /// Per-side time exceeded 600 minutes; the stuck session is discarded.
    TooLong,
    /// Session spanned over 24 hours; the stuck session is discarded.
    SpanTooLong,
    /// End time would be before the start time (clock skew / bad data); discarded.
    EndedBeforeStart,
    None,
}

/// Saves the shared nursing timer as a log event and clears the session,
/// whoever started it.
pub async fn finish_nursing(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    user_id: i64,
    now: i64,
    note: Option<String>,
) -> libsql::Result<NursingFinishOutcome> {
    let Some(session) = active_nursing(conn, family_id, child_id).await? else {
        return Ok(NursingFinishOutcome::None);
    };
    let outcome = if now < session.started_at {
        NursingFinishOutcome::EndedBeforeStart
    } else {
        let (left_seconds, right_seconds) = nursing_accumulated(&session, now);
        if left_seconds + right_seconds <= 0 || now == session.started_at {
            NursingFinishOutcome::Empty
        } else {
            let left_minutes = seconds_to_minutes(left_seconds);
            let right_minutes = seconds_to_minutes(right_seconds);
            if left_minutes > 600 || right_minutes > 600 {
                NursingFinishOutcome::TooLong
            } else if now - session.started_at > 24 * 3600 {
                NursingFinishOutcome::SpanTooLong
            } else {
                NursingFinishOutcome::Saved(0)
            }
        }
    };

    // Claim the session before writing the event so concurrent finishers cannot
    // both log the same timer.
    let claimed = conn
        .execute(
            "DELETE FROM nursing_sessions WHERE family_id = ?1 AND child_id = ?2 AND started_at = ?3",
            params![family_id, child_id, session.started_at],
        )
        .await?;
    if claimed == 0 {
        return Ok(NursingFinishOutcome::None);
    }

    match outcome {
        NursingFinishOutcome::Saved(_) => {
            let (left_seconds, right_seconds) = nursing_accumulated(&session, now);
            let left_minutes = seconds_to_minutes(left_seconds);
            let right_minutes = seconds_to_minutes(right_seconds);
            let event_id = insert_event(
                conn,
                &NewEvent {
                    family_id,
                    child_id,
                    kind: "nursing".to_string(),
                    started_at: session.started_at,
                    ended_at: Some(now),
                    left_minutes: Some(left_minutes),
                    right_minutes: Some(right_minutes),
                    note,
                    created_by: user_id,
                    created_at: now,
                    ..Default::default()
                },
            )
            .await?;
            Ok(NursingFinishOutcome::Saved(event_id))
        }
        other => Ok(other),
    }
}

pub async fn delete_nursing_for_child(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "DELETE FROM nursing_sessions WHERE family_id = ?1 AND child_id = ?2",
            [family_id, child_id],
        )
        .await?;
    Ok(changed > 0)
}

pub async fn recent_sleeps(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    since_ts: i64,
) -> libsql::Result<Vec<Event>> {
    let sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2
         AND e.kind = 'sleep' AND e.started_at >= ?3
         ORDER BY e.started_at ASC, e.id ASC"
    );
    let rows = conn
        .query(&sql, params![family_id, child_id, since_ts])
        .await?;
    collect_events(rows).await
}


pub async fn list_events_overlapping_day(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    day_start: i64,
    day_end: i64,
    now: i64,
) -> libsql::Result<Vec<Event>> {
    let sql = format!(
        "{EVENT_SELECT}
         WHERE e.family_id = ?1 AND e.child_id = ?2
           AND (
             (e.started_at >= ?3 AND e.started_at < ?4)
             OR (e.kind = 'sleep' AND e.started_at < ?4 AND COALESCE(e.ended_at, ?5) > ?3)
           )
         ORDER BY e.started_at ASC, e.id ASC"
    );
    let rows = conn
        .query(&sql, params![family_id, child_id, day_start, day_end, now])
        .await?;
    collect_events(rows).await
}

pub async fn latest_by_kind(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    kind: &str,
) -> libsql::Result<Option<Event>> {
    let sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2 AND e.kind = ?3
         ORDER BY e.started_at DESC, e.id DESC LIMIT 1"
    );
    let mut rows = conn
        .query(&sql, params![family_id, child_id, kind])
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(event_from_row(&row)?)),
        None => Ok(None),
    }
}

pub async fn latest_completed_by_kind(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    kind: &str,
) -> libsql::Result<Option<Event>> {
    let sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2 AND e.kind = ?3
         AND e.ended_at IS NOT NULL
         ORDER BY e.started_at DESC, e.id DESC LIMIT 1"
    );
    let mut rows = conn
        .query(&sql, params![family_id, child_id, kind])
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(event_from_row(&row)?)),
        None => Ok(None),
    }
}

pub async fn recent_by_kind(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    kind: &str,
    limit: i64,
) -> libsql::Result<Vec<Event>> {
    let sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2 AND e.kind = ?3
         ORDER BY e.started_at DESC, e.id DESC LIMIT ?4"
    );
    let rows = conn
        .query(&sql, params![family_id, child_id, kind, limit])
        .await?;
    collect_events(rows).await
}

pub async fn get_event(
    conn: &Connection,
    family_id: i64,
    event_id: i64,
) -> libsql::Result<Option<Event>> {
    let sql = format!("{EVENT_SELECT} WHERE e.family_id = ?1 AND e.id = ?2 LIMIT 1");
    let mut rows = conn.query(&sql, params![family_id, event_id]).await?;
    match rows.next().await? {
        Some(row) => Ok(Some(event_from_row(&row)?)),
        None => Ok(None),
    }
}

pub async fn events_in_range(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    from_ts: i64,
    to_ts: i64,
) -> libsql::Result<Vec<Event>> {
    // Include sleeps that started before the window but still overlap it
    // (open or ended after from_ts). Callers still apply their own overlap
    // filtering, but this keeps the DB from dropping long-running sleeps.
    let sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2
         AND (
            (e.started_at >= ?3 AND e.started_at < ?4)
            OR (e.kind = 'sleep' AND e.started_at < ?3 AND (e.ended_at IS NULL OR e.ended_at > ?3))
         )
         ORDER BY e.started_at ASC, e.id ASC"
    );
    let rows = conn
        .query(&sql, params![family_id, child_id, from_ts, to_ts])
        .await?;
    collect_events(rows).await
}

pub async fn events_for_child(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<Vec<Event>> {
    let sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2
         ORDER BY e.started_at ASC, e.id ASC"
    );
    let rows = conn.query(&sql, [family_id, child_id]).await?;
    collect_events(rows).await
}

/// Events for one child, newest first, with optional kind and `started_at`
/// range filters. Used by the MCP `list_events` tool.
#[allow(clippy::too_many_arguments)]
pub async fn list_events_filtered(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    kind: Option<&str>,
    allowed_kinds: Option<&[String]>,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
    limit: i64,
    offset: i64,
) -> libsql::Result<Vec<Event>> {
    let mut sql = format!(
        "{EVENT_SELECT} WHERE e.family_id = ?1 AND e.child_id = ?2"
    );
    let mut params: Vec<libsql::Value> = vec![
        libsql::Value::Integer(family_id),
        libsql::Value::Integer(child_id),
    ];
    let mut next = 3;
    if let Some(kind) = kind {
        sql.push_str(&format!(" AND e.kind = ?{next}"));
        params.push(libsql::Value::Text(kind.to_string()));
        next += 1;
    } else if let Some(allowed) = allowed_kinds {
        if allowed.is_empty() {
            sql.push_str(" AND 0");
        } else {
            let mut placeholders = Vec::with_capacity(allowed.len());
            for value in allowed {
                placeholders.push(format!("?{next}"));
                params.push(libsql::Value::Text(value.clone()));
                next += 1;
            }
            sql.push_str(&format!(" AND e.kind IN ({})", placeholders.join(",")));
        }
    }
    if from_ts.is_some() {
        sql.push_str(&format!(" AND e.started_at >= ?{next}"));
        params.push(libsql::Value::Integer(from_ts.unwrap()));
        next += 1;
    }
    if to_ts.is_some() {
        sql.push_str(&format!(" AND e.started_at < ?{next}"));
        params.push(libsql::Value::Integer(to_ts.unwrap()));
        next += 1;
    }
    sql.push_str(&format!(
        " ORDER BY e.started_at DESC, e.id DESC LIMIT ?{next} OFFSET ?{}",
        next + 1
    ));
    params.push(libsql::Value::Integer(limit));
    params.push(libsql::Value::Integer(offset));
    let rows = conn.query(&sql, libsql::params::Params::Positional(params)).await?;
    collect_events(rows).await
}

/// A staged tracker import awaiting review by the user who uploaded it.
/// The CSV text is held only until the preview expires or is confirmed.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct ImportPreview {
    pub token: String,
    pub family_id: i64,
    pub user_id: i64,
    pub child_id: i64,
    pub csv_text: String,
    pub tz_offset: i32,
    pub format: String,
    pub created_at: i64,
    pub expires_at: i64,
}

pub async fn create_import_preview(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    child_id: i64,
    csv_text: &str,
    tz_offset: i32,
    format: &str,
    now: i64,
    expires_at: i64,
) -> libsql::Result<String> {
    let _ = conn
        .execute("DELETE FROM import_previews WHERE expires_at <= ?1", [now])
        .await;
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    conn.execute(
        "INSERT INTO import_previews (
            token, family_id, user_id, child_id, csv_text, tz_offset, format, created_at, expires_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            token.as_str(),
            family_id,
            user_id,
            child_id,
            csv_text,
            tz_offset,
            format,
            now,
            expires_at,
        ],
    )
    .await?;
    Ok(token)
}

pub async fn get_import_preview(
    conn: &Connection,
    token: &str,
    family_id: i64,
    user_id: i64,
    now: i64,
) -> libsql::Result<Option<ImportPreview>> {
    let mut rows = conn
        .query(
            "SELECT token, family_id, user_id, child_id, csv_text, tz_offset, format, created_at, expires_at
             FROM import_previews
             WHERE token = ?1 AND family_id = ?2 AND user_id = ?3 AND expires_at > ?4
             LIMIT 1",
            params![token, family_id, user_id, now],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(ImportPreview {
            token: row.get(0)?,
            family_id: row.get(1)?,
            user_id: row.get(2)?,
            child_id: row.get(3)?,
            csv_text: row.get(4)?,
            tz_offset: row.get(5)?,
            format: row.get::<String>(6).unwrap_or_else(|_| "huckleberry".to_string()),
            created_at: row.get(7)?,
            expires_at: row.get(8)?,
        })),
        None => Ok(None),
    }
}

pub async fn delete_import_preview(
    conn: &Connection,
    token: &str,
    family_id: i64,
    user_id: i64,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "DELETE FROM import_previews
             WHERE token = ?1 AND family_id = ?2 AND user_id = ?3",
            params![token, family_id, user_id],
        )
        .await?;
    Ok(changed > 0)
}

/// A background job. `status` is one of `pending`, `running`, `done` or `failed`.
/// `dedupe_key` is unique, so queueing the same job twice returns the same row.
#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub dedupe_key: String,
    pub family_id: i64,
    pub user_id: i64,
    pub child_id: i64,
    pub payload: String,
    pub status: String,
    pub attempts: i64,
    pub result: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

const JOB_SELECT: &str = "SELECT id, kind, dedupe_key, family_id, user_id, child_id, payload,
    status, attempts, result, error, created_at, started_at, finished_at FROM jobs";

fn job_from_row(row: &Row) -> libsql::Result<Job> {
    Ok(Job {
        id: row.get(0)?,
        kind: row.get(1)?,
        dedupe_key: row.get(2)?,
        family_id: row.get(3)?,
        user_id: row.get(4)?,
        child_id: row.get(5)?,
        payload: row.get(6)?,
        status: row.get(7)?,
        attempts: row.get(8)?,
        result: row.get(9)?,
        error: row.get(10)?,
        created_at: row.get(11)?,
        started_at: row.get(12)?,
        finished_at: row.get(13)?,
    })
}

pub async fn get_job(
    conn: &Connection,
    id: i64,
) -> libsql::Result<Option<Job>> {
    let sql = format!("{JOB_SELECT} WHERE id = ?1 LIMIT 1");
    let mut rows = conn.query(&sql, [id]).await?;
    match rows.next().await? {
        Some(row) => Ok(Some(job_from_row(&row)?)),
        None => Ok(None),
    }
}

pub async fn get_job_by_dedupe_key(
    conn: &Connection,
    dedupe_key: &str,
) -> libsql::Result<Option<Job>> {
    let sql = format!("{JOB_SELECT} WHERE dedupe_key = ?1 LIMIT 1");
    let mut rows = conn.query(&sql, [dedupe_key]).await?;
    match rows.next().await? {
        Some(row) => Ok(Some(job_from_row(&row)?)),
        None => Ok(None),
    }
}

/// Adds a job, or returns the existing job with the same `dedupe_key`.
#[allow(clippy::too_many_arguments)]
pub async fn enqueue_job(
    conn: &Connection,
    kind: &str,
    dedupe_key: &str,
    family_id: i64,
    user_id: i64,
    child_id: i64,
    payload: &str,
    now: i64,
) -> libsql::Result<Option<Job>> {
    conn.execute(
        "INSERT INTO jobs (
            kind, dedupe_key, family_id, user_id, child_id, payload, status, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7)
         ON CONFLICT(dedupe_key) DO NOTHING",
        params![kind, dedupe_key, family_id, user_id, child_id, payload, now],
    )
    .await?;
    get_job_by_dedupe_key(conn, dedupe_key).await
}

/// Claims the oldest pending job. Returns `None` when the queue is empty.
pub async fn claim_next_job(
    conn: &Connection,
    now: i64,
) -> libsql::Result<Option<Job>> {
    loop {
        let next_id = {
            let mut rows = conn
                .query(
                    "SELECT id FROM jobs WHERE status = 'pending' ORDER BY id ASC LIMIT 1",
                    (),
                )
                .await?;
            match rows.next().await? {
                Some(row) => Some(row.get::<i64>(0)?),
                None => None,
            }
        };
        let Some(id) = next_id else {
            return Ok(None);
        };
        let changed = conn
            .execute(
                "UPDATE jobs SET status = 'running', attempts = attempts + 1, started_at = ?1
                 WHERE id = ?2 AND status = 'pending'",
                params![now, id],
            )
            .await?;
        if changed == 0 {
            // Another worker claimed this job first. Try the next one.
            continue;
        }
        return get_job(conn, id).await;
    }
}

pub async fn finish_job(
    conn: &Connection,
    id: i64,
    status: &str,
    result: Option<&str>,
    error: Option<&str>,
    now: i64,
) -> libsql::Result<()> {
    conn.execute(
        "UPDATE jobs SET status = ?1, result = ?2, error = ?3, finished_at = ?4 WHERE id = ?5",
        params![status, result, error, now, id],
    )
    .await?;
    Ok(())
}

/// Jobs left in `running` by a stopped process go back to `pending` at startup.
/// Jobs are idempotent, so running one again is safe.
pub async fn reset_running_jobs(conn: &Connection) -> libsql::Result<u64> {
    conn.execute(
        "UPDATE jobs SET status = 'pending', started_at = NULL WHERE status = 'running'",
        (),
    )
    .await
}

pub async fn list_jobs_for_family(
    conn: &Connection,
    family_id: i64,
    limit: i64,
) -> libsql::Result<Vec<Job>> {
    let sql = format!("{JOB_SELECT} WHERE family_id = ?1 ORDER BY id DESC LIMIT ?2");
    let mut rows = conn.query(&sql, params![family_id, limit]).await?;
    let mut jobs = Vec::new();
    while let Some(row) = rows.next().await? {
        jobs.push(job_from_row(&row)?);
    }
    Ok(jobs)
}

pub async fn insert_event(conn: &Connection, event: &NewEvent) -> libsql::Result<i64> {
    conn.execute(
        "INSERT INTO events (
            family_id, child_id, kind, started_at, ended_at, amount_ml, duration_minutes,
            left_minutes, right_minutes, label, dose, subtype, note, weight_g, height_mm,
            head_mm, temperature_c, client_key, created_by, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
        params![
            event.family_id,
            event.child_id,
            event.kind.as_str(),
            event.started_at,
            event.ended_at,
            event.amount_ml,
            event.duration_minutes,
            event.left_minutes,
            event.right_minutes,
            event.label.as_deref(),
            event.dose.as_deref(),
            event.subtype.as_deref(),
            event.note.as_deref(),
            event.weight_g,
            event.height_mm,
            event.head_mm,
            event.temperature_c,
            event.client_key.as_deref(),
            event.created_by,
            event.created_at,
        ],
    )
    .await?;
    Ok(conn.last_insert_rowid())
}

/// Looks up an event previously created with an offline queue idempotency key.
pub async fn find_event_by_client_key(
    conn: &Connection,
    family_id: i64,
    client_key: &str,
) -> libsql::Result<Option<i64>> {
    let mut rows = conn
        .query(
            "SELECT id FROM events WHERE family_id = ?1 AND client_key = ?2 LIMIT 1",
            params![family_id, client_key],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(row.get(0)?)),
        None => Ok(None),
    }
}

pub async fn delete_open_sleeps(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<u64> {
    conn.execute(
        "DELETE FROM events
         WHERE family_id = ?1 AND child_id = ?2 AND kind = 'sleep' AND ended_at IS NULL",
        [family_id, child_id],
    )
    .await
}

pub async fn update_event(
    conn: &Connection,
    family_id: i64,
    event_id: i64,
    event: &NewEvent,
) -> libsql::Result<bool> {
    let changed = conn
        .execute(
            "UPDATE events SET
                started_at = ?1, ended_at = ?2, amount_ml = ?3, duration_minutes = ?4,
                left_minutes = ?5, right_minutes = ?6, label = ?7, dose = ?8,
                subtype = ?9, note = ?10, weight_g = ?11, height_mm = ?12,
                head_mm = ?13, temperature_c = ?14
             WHERE id = ?15 AND family_id = ?16",
            params![
                event.started_at,
                event.ended_at,
                event.amount_ml,
                event.duration_minutes,
                event.left_minutes,
                event.right_minutes,
                event.label.as_deref(),
                event.dose.as_deref(),
                event.subtype.as_deref(),
                event.note.as_deref(),
                event.weight_g,
                event.height_mm,
                event.head_mm,
                event.temperature_c,
                event_id,
                family_id,
            ],
        )
        .await?;
    Ok(changed > 0)
}

pub async fn delete_event(
    conn: &Connection,
    family_id: i64,
    event_id: i64,
) -> libsql::Result<bool> {
    // Remove attachment rows first so event deletion works even when foreign
    // key enforcement is enabled (event_attachments.event_id references events).
    conn.execute(
        "DELETE FROM event_attachments WHERE family_id = ?1 AND event_id = ?2",
        params![family_id, event_id],
    )
    .await?;
    let changed = conn
        .execute(
            "DELETE FROM events WHERE id = ?1 AND family_id = ?2",
            [event_id, family_id],
        )
        .await?;
    Ok(changed > 0)
}

#[derive(Clone, Debug, Serialize)]
pub struct EventAttachment {
    pub id: i64,
    pub family_id: i64,
    pub event_id: i64,
    pub kind: String,
    pub stored_name: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub created_at: i64,
}

fn attachment_from_row(row: &Row) -> libsql::Result<EventAttachment> {
    Ok(EventAttachment {
        id: row.get(0)?,
        family_id: row.get(1)?,
        event_id: row.get(2)?,
        kind: row.get(3)?,
        stored_name: row.get(4)?,
        content_type: row.get(5)?,
        size_bytes: row.get(6)?,
        created_at: row.get(7)?,
    })
}

pub async fn get_event_photo(
    conn: &Connection,
    family_id: i64,
    event_id: i64,
) -> libsql::Result<Option<EventAttachment>> {
    let mut rows = conn
        .query(
            "SELECT id, family_id, event_id, kind, stored_name, content_type, size_bytes, created_at
             FROM event_attachments
             WHERE family_id = ?1 AND event_id = ?2 AND kind = 'photo'
             LIMIT 1",
            params![family_id, event_id],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(attachment_from_row(&row)?)),
        None => Ok(None),
    }
}

pub async fn get_attachment_by_id(
    conn: &Connection,
    family_id: i64,
    attachment_id: i64,
) -> libsql::Result<Option<EventAttachment>> {
    let mut rows = conn
        .query(
            "SELECT id, family_id, event_id, kind, stored_name, content_type, size_bytes, created_at
             FROM event_attachments
             WHERE family_id = ?1 AND id = ?2
             LIMIT 1",
            params![family_id, attachment_id],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(attachment_from_row(&row)?)),
        None => Ok(None),
    }
}

pub async fn upsert_event_photo(
    conn: &Connection,
    family_id: i64,
    event_id: i64,
    stored_name: &str,
    content_type: &str,
    size_bytes: i64,
    created_at: i64,
) -> libsql::Result<Option<String>> {
    // Return previous stored_name if replacing, so caller can delete the old file.
    let previous = get_event_photo(conn, family_id, event_id).await?;
    if let Some(prev) = previous.as_ref() {
        conn.execute(
            "UPDATE event_attachments
             SET stored_name = ?1, content_type = ?2, size_bytes = ?3, created_at = ?4
             WHERE family_id = ?5 AND event_id = ?6 AND kind = 'photo'",
            params![stored_name, content_type, size_bytes, created_at, family_id, event_id],
        )
        .await?;
        return Ok(Some(prev.stored_name.clone()));
    }
    conn.execute(
        "INSERT INTO event_attachments (family_id, event_id, kind, stored_name, content_type, size_bytes, created_at)
         VALUES (?1, ?2, 'photo', ?3, ?4, ?5, ?6)",
        params![family_id, event_id, stored_name, content_type, size_bytes, created_at],
    )
    .await?;
    Ok(None)
}

pub async fn delete_event_photo(
    conn: &Connection,
    family_id: i64,
    event_id: i64,
) -> libsql::Result<Option<String>> {
    let previous = get_event_photo(conn, family_id, event_id).await?;
    let Some(prev) = previous else { return Ok(None); };
    conn.execute(
        "DELETE FROM event_attachments WHERE family_id = ?1 AND event_id = ?2 AND kind = 'photo'",
        params![family_id, event_id],
    )
    .await?;
    Ok(Some(prev.stored_name))
}

pub async fn list_family_attachment_names(
    conn: &Connection,
    family_id: i64,
) -> libsql::Result<Vec<String>> {
    let mut rows = conn
        .query(
            "SELECT stored_name FROM event_attachments WHERE family_id = ?1",
            [family_id],
        )
        .await?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await? {
        out.push(row.get::<String>(0)?);
    }
    Ok(out)
}

pub async fn list_child_attachment_names(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
) -> libsql::Result<Vec<String>> {
    let mut rows = conn
        .query(
            "SELECT a.stored_name
             FROM event_attachments a
             JOIN events e ON e.id = a.event_id
             WHERE a.family_id = ?1 AND e.child_id = ?2",
            params![family_id, child_id],
        )
        .await?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await? {
        out.push(row.get::<String>(0)?);
    }
    Ok(out)
}

pub async fn attachment_photo_ids_for_events(
    conn: &Connection,
    family_id: i64,
    event_ids: &[i64],
) -> libsql::Result<std::collections::HashMap<i64, i64>> {
    use std::collections::HashMap;
    let mut map = HashMap::new();
    if event_ids.is_empty() {
        return Ok(map);
    }
    // Simple chunked IN query.
    for chunk in event_ids.chunks(100) {
        let placeholders = (0..chunk.len())
            .map(|i| format!("?{}", i + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT event_id, id FROM event_attachments
             WHERE family_id = ?1 AND kind = 'photo' AND event_id IN ({placeholders})"
        );
        let mut params_vec: Vec<libsql::Value> = vec![libsql::Value::Integer(family_id)];
        for id in chunk {
            params_vec.push(libsql::Value::Integer(*id));
        }
        let mut rows = conn.query(&sql, libsql::params_from_iter(params_vec)).await?;
        while let Some(row) = rows.next().await? {
            let event_id: i64 = row.get(0)?;
            let att_id: i64 = row.get(1)?;
            map.insert(event_id, att_id);
        }
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_default_tracked_kinds_matches_constant() {
        assert!(SCHEMA.contains(&format!(
            "tracked_kinds TEXT NOT NULL DEFAULT '{DEFAULT_TRACKED_KINDS}'"
        )));
    }

    #[test]
    fn tracked_kinds_parse_in_canonical_order() {
        assert_eq!(
            parse_tracked_kinds("diaper,sleep, sleep ,bogus"),
            vec!["sleep".to_string(), "diaper".to_string()]
        );
        assert_eq!(parse_tracked_kinds(""), Vec::<String>::new());
        assert_eq!(default_tracked_kinds().len(), TRACKABLE_KINDS.len());
        assert_eq!(
            format_tracked_kinds(&default_tracked_kinds()).unwrap(),
            DEFAULT_TRACKED_KINDS
        );
    }

    #[test]
    fn tracked_kinds_format_rejects_unknown_and_dedupes() {
        assert_eq!(
            format_tracked_kinds(&["diaper".to_string(), "diaper".to_string()]).unwrap(),
            "diaper"
        );
        assert_eq!(format_tracked_kinds(&[]).unwrap(), "");
        assert!(format_tracked_kinds(&["nonsense".to_string()]).is_err());
    }

    #[tokio::test]
    async fn delete_event_removes_photo_attachment_row() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts() + 1
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (id, family_id, child_id, kind, started_at, created_by, created_at) VALUES (100, 1, 10, 'milestone', ?1, 1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO event_attachments (family_id, event_id, kind, stored_name, content_type, size_bytes, created_at) VALUES (1, 100, 'photo', 'p.jpg', 'image/jpeg', 3, ?1)",
            [now],
        )
        .await
        .unwrap();

        let deleted = delete_event(&conn, 1, 100).await.unwrap();
        assert!(deleted);

        let mut rows = conn
            .query("SELECT COUNT(*) FROM event_attachments WHERE event_id = 100", ())
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        let count: i64 = row.get(0).unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn earliest_event_started_at_returns_min_or_none() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}-birth.db",
            std::process::id(),
            crate::auth::now_ts() + 2
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();

        assert_eq!(earliest_event_started_at(&conn, 1, 10).await.unwrap(), None);

        conn.execute(
            "INSERT INTO events (id, family_id, child_id, kind, started_at, created_by, created_at) VALUES (100, 1, 10, 'sleep', ?1, 1, ?1)",
            [now + 3600],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (id, family_id, child_id, kind, started_at, created_by, created_at) VALUES (101, 1, 10, 'diaper', ?1, 1, ?1)",
            [now + 60],
        )
        .await
        .unwrap();

        assert_eq!(
            earliest_event_started_at(&conn, 1, 10).await.unwrap(),
            Some(now + 60)
        );
    }

    #[tokio::test]
    async fn delete_child_removes_owned_rows_and_keeps_other_children() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (11, 1, 'B', '2025-02-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, created_by, created_at) VALUES (1, 10, 'diaper', ?1, 1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, created_by, created_at) VALUES (1, 11, 'diaper', ?1, 1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO nursing_sessions (family_id, child_id, started_at, left_seconds, right_seconds, created_by, created_at) VALUES (1, 10, ?1, 0, 0, 1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO jobs (kind, dedupe_key, family_id, user_id, child_id, payload, status, created_at) VALUES ('import', 'd1', 1, 1, 10, '{}', 'pending', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO import_previews (token, family_id, user_id, child_id, csv_text, tz_offset, format, created_at, expires_at) VALUES ('t1', 1, 1, 10, 'csv', 0, 'huckleberry', ?1, ?2)",
            params![now, now + 3600],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_subscriptions (user_id, family_id, device_id, endpoint, p256dh, auth_secret, child_ids, created_at, last_seen_at) VALUES (1, 1, 'dev', 'https://example.test/sub', 'p', 'a', '10,11', ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_deliveries (subscription_id, family_id, user_id, child_id, event_id, kind, action, source, snapshot_json, dedupe_key, deliver_at, next_attempt_at, status, attempts, created_at) VALUES (1, 1, 1, 10, 1, 'diaper', 'created', 'web', '{}', 'd10', ?1, ?1, 'pending', 0, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_deliveries (subscription_id, family_id, user_id, child_id, event_id, kind, action, source, snapshot_json, dedupe_key, deliver_at, next_attempt_at, status, attempts, created_at) VALUES (1, 1, 1, 11, 2, 'diaper', 'created', 'web', '{}', 'd11', ?1, ?1, 'pending', 0, ?1)",
            [now],
        )
        .await
        .unwrap();

        let deleted = delete_child(&conn, 1, 10).await.unwrap();
        assert!(deleted);

        let mut rows = conn
            .query("SELECT COUNT(*) FROM children WHERE id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);

        let mut rows = conn
            .query("SELECT COUNT(*) FROM events WHERE child_id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);

        let mut rows = conn
            .query("SELECT COUNT(*) FROM push_deliveries WHERE child_id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0, "deleted child's pending deliveries removed");

        let mut rows = conn
            .query("SELECT COUNT(*) FROM events WHERE child_id = 11", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 1, "other child's events remain");

        let mut rows = conn
            .query("SELECT COUNT(*) FROM push_deliveries WHERE child_id = 11", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 1, "other child's deliveries remain");

        let mut rows = conn
            .query("SELECT COUNT(*) FROM nursing_sessions WHERE child_id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);

        let mut rows = conn
            .query("SELECT COUNT(*) FROM jobs WHERE child_id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);

        let mut rows = conn
            .query("SELECT child_ids FROM push_subscriptions WHERE id = 1", ())
            .await
            .unwrap();
        let child_ids: String = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(child_ids, "11");

        // Family scoping: wrong family cannot delete.
        let deleted = delete_child(&conn, 999, 11).await.unwrap();
        assert!(!deleted);
    }

    #[tokio::test]
    async fn finish_nursing_discards_sessions_longer_than_24_hours() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}-nursing-span.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_800_000_000i64;
        let started_at = now - (24 * 3600 + 60);

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO nursing_sessions (family_id, child_id, started_at, left_seconds, right_seconds, active_side, side_since, created_by, created_at) VALUES (1, 10, ?1, 600, 0, NULL, NULL, 1, ?1)",
            [started_at],
        )
        .await
        .unwrap();

        let outcome = finish_nursing(&conn, 1, 10, 1, now, None).await.unwrap();
        assert!(matches!(outcome, NursingFinishOutcome::SpanTooLong));

        // Invalid timer is discarded so it cannot get stuck.
        let mut rows = conn
            .query("SELECT COUNT(*) FROM nursing_sessions WHERE child_id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn finish_nursing_discards_end_before_start_timer() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}-nursing-end-before-start.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_800_000_000i64;
        let started_at = now + 600; // future start (clock skew)

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO nursing_sessions (family_id, child_id, started_at, left_seconds, right_seconds, active_side, side_since, created_by, created_at) VALUES (1, 10, ?1, 600, 0, NULL, NULL, 1, ?1)",
            [started_at],
        )
        .await
        .unwrap();

        let outcome = finish_nursing(&conn, 1, 10, 1, now, None).await.unwrap();
        assert!(matches!(outcome, NursingFinishOutcome::EndedBeforeStart));

        // Invalid timer is discarded so it cannot get stuck.
        let mut rows = conn
            .query("SELECT COUNT(*) FROM nursing_sessions WHERE child_id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn finish_nursing_rejects_end_before_start_when_timer_is_empty() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}-nursing-end-before-start-empty.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_800_000_000i64;
        let started_at = now + 600; // future start (clock skew)

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO nursing_sessions (family_id, child_id, started_at, left_seconds, right_seconds, active_side, side_since, created_by, created_at) VALUES (1, 10, ?1, 0, 0, NULL, NULL, 1, ?1)",
            [started_at],
        )
        .await
        .unwrap();

        let outcome = finish_nursing(&conn, 1, 10, 1, now, None).await.unwrap();
        assert!(matches!(outcome, NursingFinishOutcome::EndedBeforeStart));

        // Invalid timer is discarded so it cannot get stuck.
        let mut rows = conn
            .query("SELECT COUNT(*) FROM nursing_sessions WHERE child_id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn wake_sleep_discards_end_before_start_timer() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}-sleep-end-before-start.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_800_000_000i64;
        let started_at = now + 600;

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, ended_at, created_by, created_at) VALUES (1, 10, 'sleep', ?1, NULL, 1, ?2)",
            params![started_at, now],
        )
        .await
        .unwrap();

        let outcome = wake_sleep(&conn, 1, 10, now).await.unwrap();
        assert!(matches!(outcome, SleepWakeOutcome::EndedBeforeStart));

        // Invalid timer is discarded so it cannot get stuck.
        let mut rows = conn
            .query("SELECT COUNT(*) FROM events WHERE child_id = 10 AND kind = 'sleep' AND ended_at IS NULL", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn wake_sleep_discards_over_24h_timer() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}-sleep-too-long.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_800_000_000i64;
        let started_at = now - (24 * 3600 + 60);

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, ended_at, created_by, created_at) VALUES (1, 10, 'sleep', ?1, NULL, 1, ?2)",
            params![started_at, now],
        )
        .await
        .unwrap();

        let outcome = wake_sleep(&conn, 1, 10, now).await.unwrap();
        assert!(matches!(outcome, SleepWakeOutcome::TooLong));

        let mut rows = conn
            .query("SELECT COUNT(*) FROM events WHERE child_id = 10 AND kind = 'sleep' AND ended_at IS NULL", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn child_access_limits_visible_and_accessible_children() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}-child-access.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, role, created_at) VALUES (1, 1, 'Owner', 'o@example.com', 'x', 'owner', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, role, created_at) VALUES (2, 1, 'Caregiver', 'c@example.com', 'x', 'editor', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (11, 1, 'B', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();

        // No grants: unrestricted (backward compatible).
        assert!(!child_access_is_restricted(&conn, 1, 2).await.unwrap());
        assert_eq!(list_accessible_children(&conn, 1, 2, "editor").await.unwrap().len(), 2);
        assert!(user_can_access_child(&conn, 1, 2, "editor", 11).await.unwrap());

        // Restrict to child 10 only.
        set_child_access(&conn, 1, 2, &[10], now).await.unwrap();
        assert!(child_access_is_restricted(&conn, 1, 2).await.unwrap());
        let visible = list_accessible_children(&conn, 1, 2, "editor").await.unwrap();
        assert_eq!(visible.iter().map(|c| c.id).collect::<Vec<_>>(), vec![10]);
        assert!(get_accessible_child(&conn, 1, 2, "editor", 10).await.unwrap().is_some());
        assert!(get_accessible_child(&conn, 1, 2, "editor", 11).await.unwrap().is_none());
        assert!(!user_can_access_child(&conn, 1, 2, "editor", 11).await.unwrap());
        assert!(!user_id_can_access_child(&conn, 1, 2, 11).await.unwrap());
        // Owners always see every child.
        assert_eq!(list_accessible_children(&conn, 1, 1, "owner").await.unwrap().len(), 2);
        assert!(user_can_access_child(&conn, 1, 1, "owner", 11).await.unwrap());

        // Clearing grants restores unrestricted access.
        clear_child_access_for_user(&conn, 1, 2).await.unwrap();
        assert!(!child_access_is_restricted(&conn, 1, 2).await.unwrap());
        assert_eq!(list_accessible_children(&conn, 1, 2, "editor").await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn finish_nursing_discards_over_24h_session() {
        let path = format!(
            "file:/tmp/openberry-test-{}-{}-nursing-too-long.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_800_000_000i64;
        let started_at = now - (24 * 3600 + 60);

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            params![DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO nursing_sessions (family_id, child_id, started_at, left_seconds, right_seconds, active_side, side_since, created_by, created_at) VALUES (1, 10, ?1, 600, 0, NULL, NULL, 1, ?1)",
            [started_at],
        )
        .await
        .unwrap();

        let outcome = finish_nursing(&conn, 1, 10, 1, now, None).await.unwrap();
        assert!(matches!(outcome, NursingFinishOutcome::SpanTooLong));

        let mut rows = conn
            .query("SELECT COUNT(*) FROM nursing_sessions WHERE child_id = 10", ())
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 0);
    }
}
