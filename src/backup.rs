//! Portable full-family backup: a versioned JSON snapshot of family settings,
//! children and logs. Caregiver accounts, sessions, push devices and OAuth
//! connections are device/account-specific and are deliberately excluded.

use chrono::NaiveDate;
use libsql::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Event, NewEvent};

pub const BACKUP_FORMAT: &str = "openberry-backup";
pub const BACKUP_VERSION: u32 = 1;
pub const BACKUP_MAX_BYTES: usize = 50 * 1024 * 1024;
const PREVIEW_TTL_SECS: i64 = 60 * 60;

/// Minimal family info needed to build a backup snapshot.
#[derive(Clone, Debug)]
pub struct FamilyBackupInfo {
    pub id: i64,
    pub name: String,
    pub units: String,
    pub tracked_kinds: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupSnapshot {
    pub format: String,
    pub version: u32,
    pub exported_at: i64,
    pub family: BackupFamily,
    pub children: Vec<BackupChild>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupFamily {
    pub name: String,
    pub units: String,
    pub tracked_kinds: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupChild {
    pub name: String,
    pub birth_date: String,
    #[serde(default)]
    pub sleep_goal_day_minutes: Option<i64>,
    #[serde(default)]
    pub sleep_goal_night_minutes: Option<i64>,
    #[serde(default)]
    pub wake_window_override_minutes: Option<i64>,
    #[serde(default)]
    pub sex: Option<String>,
    #[serde(default)]
    pub avatar_data_url: Option<String>,
    #[serde(default)]
    pub feed_goal_ml: Option<i64>,
    #[serde(default)]
    pub medicine_interval_minutes: Option<i64>,
    #[serde(default)]
    pub events: Vec<BackupEvent>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupEvent {
    pub kind: String,
    pub started_at: i64,
    #[serde(default)]
    pub ended_at: Option<i64>,
    #[serde(default)]
    pub amount_ml: Option<i64>,
    #[serde(default)]
    pub duration_minutes: Option<i64>,
    #[serde(default)]
    pub left_minutes: Option<i64>,
    #[serde(default)]
    pub right_minutes: Option<i64>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub dose: Option<String>,
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub weight_g: Option<i64>,
    #[serde(default)]
    pub height_mm: Option<i64>,
    #[serde(default)]
    pub head_mm: Option<i64>,
    #[serde(default)]
    pub temperature_c: Option<f64>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub photo_base64: Option<String>,
    #[serde(default)]
    pub photo_content_type: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct RestoreSummary {
    pub children: usize,
    pub events: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct BackupPreviewChild {
    pub name: String,
    pub birth_date: String,
    pub event_count: usize,
}

fn event_to_backup(event: &Event, photo: Option<(String, String)>) -> BackupEvent {
    let (photo_base64, photo_content_type) = match photo {
        Some((b64, ct)) => (Some(b64), Some(ct)),
        None => (None, None),
    };
    BackupEvent {
        kind: event.kind.clone(),
        started_at: event.started_at,
        ended_at: event.ended_at,
        amount_ml: event.amount_ml,
        duration_minutes: event.duration_minutes,
        left_minutes: event.left_minutes,
        right_minutes: event.right_minutes,
        label: event.label.clone(),
        dose: event.dose.clone(),
        subtype: event.subtype.clone(),
        note: event.note.clone(),
        weight_g: event.weight_g,
        height_mm: event.height_mm,
        head_mm: event.head_mm,
        temperature_c: event.temperature_c,
        created_at: event.created_at,
        photo_base64,
        photo_content_type,
    }
}

pub async fn build_snapshot(conn: &Connection, user: &CurrentUser) -> Result<BackupSnapshot, String> {
    build_snapshot_for_family(
        conn,
        &FamilyBackupInfo {
            id: user.family_id,
            name: user.family_name.clone(),
            units: user.units.clone(),
            tracked_kinds: user.tracked_kinds.clone(),
        },
    )
    .await
}

pub async fn build_snapshot_for_family(
    conn: &Connection,
    family: &FamilyBackupInfo,
) -> Result<BackupSnapshot, String> {
    use base64::Engine as _;
    let children = db::list_children(conn, family.id)
        .await
        .map_err(|err| format!("database: {err}"))?;
    let mut out_children = Vec::with_capacity(children.len());
    for child in &children {
        let events = db::events_for_child(conn, family.id, child.id)
            .await
            .map_err(|err| format!("database: {err}"))?;
        let event_ids: Vec<i64> = events.iter().map(|e| e.id).collect();
        let photo_map = db::attachment_photo_ids_for_events(conn, family.id, &event_ids)
            .await
            .map_err(|err| format!("database: {err}"))?;
        let mut backup_events = Vec::with_capacity(events.len());
        for event in &events {
            let photo = if let Some(att_id) = photo_map.get(&event.id).copied() {
                match db::get_attachment_by_id(conn, family.id, att_id).await {
                    Ok(Some(att)) => {
                        let path = crate::storage::photo_path(&att.stored_name);
                        match std::fs::read(&path) {
                            Ok(bytes) => Some((
                                base64::engine::general_purpose::STANDARD.encode(bytes),
                                att.content_type,
                            )),
                            Err(_) => None,
                        }
                    }
                    _ => None,
                }
            } else {
                None
            };
            backup_events.push(event_to_backup(event, photo));
        }
        out_children.push(BackupChild {
            name: child.name.clone(),
            birth_date: child.birth_date.clone(),
            sleep_goal_day_minutes: child.sleep_goal_day_minutes,
            sleep_goal_night_minutes: child.sleep_goal_night_minutes,
            wake_window_override_minutes: child.wake_window_override_minutes,
            sex: child.sex.clone(),
            avatar_data_url: child.avatar_data_url.clone(),
            feed_goal_ml: child.feed_goal_ml,
            medicine_interval_minutes: child.medicine_interval_minutes,
            events: backup_events,
        });
    }
    Ok(BackupSnapshot {
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        exported_at: auth::now_ts(),
        family: BackupFamily {
            name: family.name.clone(),
            units: family.units.clone(),
            tracked_kinds: family.tracked_kinds.join(","),
        },
        children: out_children,
    })
}

fn valid_event_kind(kind: &str) -> bool {
    kind == "activity" || db::TRACKABLE_KINDS.contains(&kind)
}

pub fn validate_snapshot(snapshot: &BackupSnapshot) -> Result<(), String> {
    if snapshot.format != BACKUP_FORMAT {
        return Err(i18n::tr("backup.that_file_is_not_an_openberry_backup"));
    }
    if snapshot.version != BACKUP_VERSION {
        return Err(i18n::trf(
            "backup.this_backup_uses_version_version_but_this_app_can_restore_version_6d353e",
            &[
                ("version", snapshot.version.to_string()),
                ("supported", BACKUP_VERSION.to_string()),
            ],
        ));
    }
    let name = snapshot.family.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(i18n::tr("backup.the_backup_has_an_invalid_family_name"));
    }
    if !matches!(snapshot.family.units.as_str(), "metric" | "imperial") {
        return Err(i18n::tr("backup.the_backup_has_an_invalid_unit_setting"));
    }
    let tracked: Vec<String> = snapshot
        .family
        .tracked_kinds
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect();
    db::format_tracked_kinds(&tracked)
        .map_err(|_| i18n::tr("backup.the_backup_has_an_invalid_tracked_kinds_setting"))?;
    if snapshot.children.len() > 100 {
        return Err(i18n::tr("backup.that_backup_has_too_many_children_to_restore_in_one_go"));
    }
    let mut event_total = 0usize;
    for child in &snapshot.children {
        let child_name = child.name.trim();
        if child_name.is_empty() || child_name.chars().count() > 60 {
            return Err(i18n::tr("backup.a_child_in_the_backup_has_an_invalid_name"));
        }
        let birth = NaiveDate::parse_from_str(child.birth_date.trim(), "%Y-%m-%d")
            .map_err(|_| {
                i18n::trf(
                    "backup.child_has_an_invalid_birth_date_in_the_backup",
                    &[("child", child_name.to_string())],
                )
            })?;
        if birth > NaiveDate::from_ymd_opt(2100, 1, 1).unwrap() {
            return Err(i18n::trf(
                "backup.child_has_an_invalid_birth_date_in_the_backup",
                &[("child", child_name.to_string())],
            ));
        }
        for value in [
            child.sleep_goal_day_minutes,
            child.sleep_goal_night_minutes,
            child.wake_window_override_minutes,
        ]
        .into_iter()
        .flatten()
        {
            if value < 0 || value > 24 * 60 {
                return Err(i18n::trf(
                    "backup.child_has_an_invalid_sleep_goal_in_the_backup",
                    &[("child", child_name.to_string())],
                ));
            }
        }
        if let Some(value) = child.feed_goal_ml {
            if !(1..=10_000).contains(&value) {
                return Err(i18n::trf(
                    "backup.child_has_an_invalid_feeding_goal_in_the_backup",
                    &[("child", child_name.to_string())],
                ));
            }
        }
        if let Some(sex) = child.sex.as_deref() {
            if !matches!(crate::domain::parse_child_sex(sex), Ok(Some(_))) {
                return Err(i18n::trf(
                    "backup.child_has_an_invalid_sex_in_the_backup",
                    &[("child", child_name.to_string())],
                ));
            }
        }
        if let Some(avatar) = child.avatar_data_url.as_deref() {
            if !matches!(
                crate::domain::validate_avatar_data_url(avatar),
                Ok(Some(_))
            ) {
                return Err(i18n::trf(
                    "backup.child_has_an_invalid_photo_in_the_backup",
                    &[("child", child_name.to_string())],
                ));
            }
        }
        event_total += child.events.len();
        if event_total > 200_000 {
            return Err(i18n::tr("backup.that_backup_has_too_many_log_entries_to_restore"));
        }
        for event in &child.events {
            if !valid_event_kind(&event.kind) {
                return Err(i18n::trf(
                    "backup.the_backup_contains_an_unknown_log_type_kind",
                    &[("kind", event.kind.clone())],
                ));
            }
            if event.started_at <= 0 {
                return Err(i18n::tr("backup.the_backup_contains_a_log_with_an_invalid_time"));
            }
            if let Some(end) = event.ended_at {
                if end < event.started_at {
                    return Err(i18n::tr("backup.the_backup_contains_a_log_that_ends_before_it_starts"));
                }
            }
        }
    }
    Ok(())
}

/// Summary counts for the dry-run review screen.
pub fn preview_children(snapshot: &BackupSnapshot) -> Vec<BackupPreviewChild> {
    snapshot
        .children
        .iter()
        .map(|child| BackupPreviewChild {
            name: child.name.trim().to_string(),
            birth_date: child.birth_date.clone(),
            event_count: child.events.len(),
        })
        .collect()
}

/// Replaces the family's children, logs and family settings with the snapshot.
/// Caregiver accounts, sessions, push devices and OAuth connections are kept.
pub async fn restore_snapshot(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    snapshot: &BackupSnapshot,
    now: i64,
) -> Result<RestoreSummary, String> {
    validate_snapshot(snapshot)?;
    conn.execute("BEGIN IMMEDIATE", ())
        .await
        .map_err(|err| format!("database: {err}"))?;
    let result: Result<RestoreSummary, String> = async {
        for table in [
            "event_attachments",
            "events",
            "nursing_sessions",
            "import_previews",
            "jobs",
            "push_deliveries",
        ] {
            conn.execute(
                &format!("DELETE FROM {table} WHERE family_id = ?1"),
                [family_id],
            )
            .await
            .map_err(|err| format!("database: {err}"))?;
        }
        conn.execute("DELETE FROM children WHERE family_id = ?1", [family_id])
            .await
            .map_err(|err| format!("database: {err}"))?;
        conn.execute(
            "UPDATE push_subscriptions SET child_ids = '' WHERE family_id = ?1",
            [family_id],
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
        let tracked = db::format_tracked_kinds(
            &snapshot
                .family
                .tracked_kinds
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
        .map_err(|_| i18n::tr("backup.the_backup_has_an_invalid_tracked_kinds_setting"))?;
        conn.execute(
            "UPDATE families SET name = ?1, units = ?2, tracked_kinds = ?3 WHERE id = ?4",
            params![
                snapshot.family.name.trim(),
                snapshot.family.units.as_str(),
                tracked,
                family_id
            ],
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
        let mut summary = RestoreSummary::default();
        for child in &snapshot.children {
            let child_id = db::create_child(
                conn,
                family_id,
                child.name.trim(),
                child.birth_date.trim(),
                now,
            )
            .await
            .map_err(|err| format!("database: {err}"))?;
            db::update_child_sleep_plan(
                conn,
                family_id,
                child_id,
                child.sleep_goal_day_minutes,
                child.sleep_goal_night_minutes,
                child.wake_window_override_minutes,
            )
            .await
            .map_err(|err| format!("database: {err}"))?;
            db::update_child_feed_goal(conn, family_id, child_id, child.feed_goal_ml)
                .await
                .map_err(|err| format!("database: {err}"))?;
            db::update_child_medicine_interval(conn, family_id, child_id, child.medicine_interval_minutes)
                .await
                .map_err(|err| format!("database: {err}"))?;
            if let Some(sex) = child.sex.as_deref() {
                let normalized = crate::domain::parse_child_sex(sex)
                    .map_err(|message| message.to_string())?
                    .map(str::to_string);
                db::update_child_sex(conn, family_id, child_id, normalized.as_deref())
                    .await
                    .map_err(|err| format!("database: {err}"))?;
            }
            if let Some(avatar) = child.avatar_data_url.as_deref() {
                let avatar = crate::domain::validate_avatar_data_url(avatar)
                    .map_err(|err| err.to_string())?;
                db::update_child_avatar(conn, family_id, child_id, avatar.as_deref())
                    .await
                    .map_err(|err| format!("database: {err}"))?;
            }
            summary.children += 1;
            for event in &child.events {
                let event_id = db::insert_event(
                    conn,
                    &NewEvent {
                        family_id,
                        child_id,
                        kind: event.kind.clone(),
                        started_at: event.started_at,
                        ended_at: event.ended_at,
                        amount_ml: event.amount_ml,
                        duration_minutes: event.duration_minutes,
                        left_minutes: event.left_minutes,
                        right_minutes: event.right_minutes,
                        label: event.label.clone(),
                        dose: event.dose.clone(),
                        subtype: event.subtype.clone(),
                        note: event.note.clone(),
                        weight_g: event.weight_g,
                        height_mm: event.height_mm,
                        head_mm: event.head_mm,
                        temperature_c: event.temperature_c,
                        client_key: None,
                        created_by: user_id,
                        created_at: if event.created_at > 0 { event.created_at } else { now },
                    },
                )
                .await
                .map_err(|err| format!("database: {err}"))?;
                if let (Some(b64), Some(ct)) = (&event.photo_base64, &event.photo_content_type) {
                    if let Some(ext) = crate::storage::allowed_content_type(ct) {
                        use base64::Engine as _;
                        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
                            if bytes.len() <= crate::storage::MAX_PHOTO_BYTES {
                                if let Ok(stored_name) = crate::storage::save_photo_bytes(&bytes, ext) {
                                    let _ = db::upsert_event_photo(
                                        conn,
                                        family_id,
                                        event_id,
                                        &stored_name,
                                        crate::storage::content_type_for_name(&stored_name),
                                        bytes.len() as i64,
                                        now,
                                    )
                                    .await;
                                }
                            }
                        }
                    }
                }
                summary.events += 1;
            }
        }
        Ok(summary)
    }
    .await;
    match result {
        Ok(summary) => {
            conn.execute("COMMIT", ())
                .await
                .map_err(|err| format!("database: {err}"))?;
            Ok(summary)
        }
        Err(message) => {
            let _ = conn.execute("ROLLBACK", ()).await;
            Err(message)
        }
    }
}

pub async fn create_preview(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    snapshot_json: &str,
    now: i64,
) -> Result<String, String> {
    let _ = conn
        .execute("DELETE FROM backup_previews WHERE expires_at <= ?1", [now])
        .await;
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    conn.execute(
        "INSERT INTO backup_previews (token, family_id, user_id, snapshot, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            token.as_str(),
            family_id,
            user_id,
            snapshot_json,
            now,
            now + PREVIEW_TTL_SECS,
        ],
    )
    .await
    .map_err(|err| format!("database: {err}"))?;
    Ok(token)
}

pub async fn load_preview(
    conn: &Connection,
    token: &str,
    family_id: i64,
    user_id: i64,
    now: i64,
) -> Result<Option<String>, String> {
    let mut rows = conn
        .query(
            "SELECT snapshot FROM backup_previews
             WHERE token = ?1 AND family_id = ?2 AND user_id = ?3 AND expires_at > ?4 LIMIT 1",
            params![token, family_id, user_id, now],
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
    match rows.next().await.map_err(|err| format!("database: {err}"))? {
        Some(row) => Ok(Some(row.get(0).map_err(|err| format!("database: {err}"))?)),
        None => Ok(None),
    }
}

pub async fn delete_preview(conn: &Connection, token: &str) -> Result<(), String> {
    conn.execute("DELETE FROM backup_previews WHERE token = ?1", [token])
        .await
        .map_err(|err| format!("database: {err}"))?;
    Ok(())
}

pub async fn verify_user_password(
    conn: &Connection,
    user_id: i64,
    password: &str,
) -> Result<bool, String> {
    if password.is_empty() {
        return Ok(false);
    }
    let mut rows = conn
        .query(
            "SELECT password_hash FROM users WHERE id = ?1 LIMIT 1",
            [user_id],
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
    match rows.next().await.map_err(|err| format!("database: {err}"))? {
        Some(row) => {
            let hash: String = row.get(0).map_err(|err| format!("database: {err}"))?;
            Ok(auth::verify_password(&hash, password))
        }
        None => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn sample_snapshot() -> BackupSnapshot {
        BackupSnapshot {
            format: BACKUP_FORMAT.to_string(),
            version: BACKUP_VERSION,
            exported_at: 1_700_000_000,
            family: BackupFamily {
                name: "Family".to_string(),
                units: "metric".to_string(),
                tracked_kinds: "sleep,bottle".to_string(),
            },
            children: vec![BackupChild {
                name: "Berry".to_string(),
                birth_date: "2026-01-01".to_string(),
                sleep_goal_day_minutes: Some(180),
                sleep_goal_night_minutes: None,
                wake_window_override_minutes: None,
                sex: Some("female".to_string()),
                avatar_data_url: None,
                feed_goal_ml: None,
            medicine_interval_minutes: None,
                events: vec![BackupEvent {
                    kind: "bottle".to_string(),
                    started_at: 1_700_000_100,
                    ended_at: None,
                    amount_ml: Some(120),
                    duration_minutes: None,
                    left_minutes: None,
                    right_minutes: None,
                    label: None,
                    dose: None,
                    subtype: None,
                    note: Some("milk".to_string()),
                    weight_g: None,
                    height_mm: None,
                    head_mm: None,
                    temperature_c: None,
                    created_at: 1_700_000_200,
                    photo_base64: None,
                    photo_content_type: None,
                }],
            }],
        }
    }

    #[test]
    fn snapshot_round_trips_and_validates() {
        let snapshot = sample_snapshot();
        let json = serde_json::to_string(&snapshot).unwrap();
        let parsed: BackupSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.format, BACKUP_FORMAT);
        assert_eq!(parsed.children.len(), 1);
        assert_eq!(parsed.children[0].events.len(), 1);
        assert!(validate_snapshot(&parsed).is_ok());
        assert_eq!(preview_children(&parsed)[0].event_count, 1);
    }

    #[test]
    fn validation_rejects_bad_files() {
        let mut snapshot = sample_snapshot();
        snapshot.version = 99;
        assert!(validate_snapshot(&snapshot).is_err());
        let mut snapshot = sample_snapshot();
        snapshot.format = "other".to_string();
        assert!(validate_snapshot(&snapshot).is_err());
        let mut snapshot = sample_snapshot();
        snapshot.family.units = "furlongs".to_string();
        assert!(validate_snapshot(&snapshot).is_err());
        let mut snapshot = sample_snapshot();
        snapshot.children[0].birth_date = "not-a-date".to_string();
        assert!(validate_snapshot(&snapshot).is_err());
        let mut snapshot = sample_snapshot();
        snapshot.children[0].events[0].kind = "teleport".to_string();
        assert!(validate_snapshot(&snapshot).is_err());
        let mut snapshot = sample_snapshot();
        snapshot.children[0].events[0].ended_at = Some(1);
        assert!(validate_snapshot(&snapshot).is_err());
    }

    #[tokio::test]
    async fn restore_replaces_family_data_and_keeps_other_families() {
        let path = format!(
            "file:/tmp/openberry-backup-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;
        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'Old', 'c1', 'imperial', 'sleep', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (2, 'Other', 'c2', 'imperial', 'sleep', ?1)",
            [now],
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
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'Old kid', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (20, 2, 'Other kid', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, created_by, created_at) VALUES (1, 10, 'bottle', ?1, 1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, created_by, created_at) VALUES (2, 20, 'bottle', ?1, 1, ?1)",
            [now],
        )
        .await
        .unwrap();

        let snapshot = sample_snapshot();
        let summary = restore_snapshot(&conn, 1, 1, &snapshot, now)
            .await
            .expect("restore");
        assert_eq!(summary.children, 1);
        assert_eq!(summary.events, 1);

        let children = db::list_children(&conn, 1).await.unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].name, "Berry");
        assert_eq!(children[0].sleep_goal_day_minutes, Some(180));
        assert_eq!(children[0].sex.as_deref(), Some("female"));
        let restored = db::events_for_child(&conn, 1, children[0].id)
            .await
            .unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].kind, "bottle");
        assert_eq!(restored[0].amount_ml, Some(120));

        let other_children = db::list_children(&conn, 2).await.unwrap();
        assert_eq!(other_children.len(), 1);
        assert_eq!(other_children[0].name, "Other kid");
        let other_events = db::events_for_child(&conn, 2, 20).await.unwrap();
        assert_eq!(other_events.len(), 1);

        let mut rows = conn
            .query("SELECT name, units, tracked_kinds FROM families WHERE id = 1", ())
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<String>(0).unwrap(), "Family");
        assert_eq!(row.get::<String>(1).unwrap(), "metric");
        assert_eq!(row.get::<String>(2).unwrap(), "sleep,bottle");
    }
}
