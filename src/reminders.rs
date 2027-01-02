//! Optional feeding and sleep reminders. A small worker evaluates due
//! reminders and enqueues them into the existing durable push outbox, so
//! per-device quiet hours, child filters, retries and deduplication all use
//! the same delivery path as normal notifications.

use std::time::Duration;

use libsql::{params, Connection};
use serde::Serialize;

use crate::i18n;
use crate::auth;
use crate::db::{self, Db};
use crate::domain;
use crate::push;

pub const DEFAULT_FEEDING_INTERVAL_MINUTES: i64 = 180;
pub const MIN_FEEDING_INTERVAL_MINUTES: i64 = 60;
pub const MAX_FEEDING_INTERVAL_MINUTES: i64 = 720;
const POLL_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Serialize)]
pub struct ReminderSettings {
    pub feeding_enabled: bool,
    pub feeding_interval_minutes: i64,
    pub sleep_enabled: bool,
    pub delay_minutes: i64,
    pub backup_reminder_enabled: bool,
}

impl Default for ReminderSettings {
    fn default() -> Self {
        Self {
            feeding_enabled: false,
            feeding_interval_minutes: DEFAULT_FEEDING_INTERVAL_MINUTES,
            sleep_enabled: false,
            delay_minutes: 0,
            backup_reminder_enabled: false,
        }
    }
}

pub fn valid_interval(minutes: i64) -> bool {
    (MIN_FEEDING_INTERVAL_MINUTES..=MAX_FEEDING_INTERVAL_MINUTES).contains(&minutes)
        && minutes % 30 == 0
}

pub fn parse_interval(raw: Option<&str>) -> Result<i64, String> {
    let Some(text) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(DEFAULT_FEEDING_INTERVAL_MINUTES);
    };
    let minutes = text
        .parse::<i64>()
        .map_err(|_| i18n::tr("reminders.choose_a_feeding_reminder_interval_between_1_and_12_hours"))?;
    if !valid_interval(minutes) {
        return Err(i18n::tr("reminders.choose_a_feeding_reminder_interval_between_1_and_12_hours"));
    }
    Ok(minutes)
}

pub async fn load_settings(
    conn: &Connection,
    family_id: i64,
) -> Result<ReminderSettings, String> {
    let mut rows = conn
        .query(
            "SELECT feeding_enabled, feeding_interval_minutes, sleep_enabled, delay_minutes, backup_reminder_enabled
             FROM reminder_settings WHERE family_id = ?1 LIMIT 1",
            [family_id],
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
    match rows.next().await.map_err(|err| format!("database: {err}"))? {
        Some(row) => Ok(ReminderSettings {
            feeding_enabled: row.get::<i64>(0).unwrap_or(0) != 0,
            feeding_interval_minutes: row.get::<i64>(1).unwrap_or(DEFAULT_FEEDING_INTERVAL_MINUTES),
            sleep_enabled: row.get::<i64>(2).unwrap_or(0) != 0,
            delay_minutes: row.get::<i64>(3).unwrap_or(0),
            backup_reminder_enabled: row.get::<i64>(4).unwrap_or(0) != 0,
        }),
        None => Ok(ReminderSettings::default()),
    }
}

pub async fn save_settings(
    conn: &Connection,
    family_id: i64,
    settings: &ReminderSettings,
    now: i64,
) -> Result<(), String> {
    if !valid_interval(settings.feeding_interval_minutes) {
        return Err(i18n::tr("reminders.choose_a_feeding_reminder_interval_between_1_and_12_hours"));
    }
    conn.execute(
        "INSERT INTO reminder_settings (family_id, feeding_enabled, feeding_interval_minutes, sleep_enabled, delay_minutes, backup_reminder_enabled, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(family_id) DO UPDATE SET
           feeding_enabled = excluded.feeding_enabled,
           feeding_interval_minutes = excluded.feeding_interval_minutes,
           sleep_enabled = excluded.sleep_enabled,
           delay_minutes = excluded.delay_minutes,
           backup_reminder_enabled = excluded.backup_reminder_enabled,
           updated_at = excluded.updated_at",
        params![
            family_id,
            settings.feeding_enabled as i64,
            settings.feeding_interval_minutes,
            settings.sleep_enabled as i64,
            settings.delay_minutes,
            settings.backup_reminder_enabled as i64,
            now,
        ],
    )
    .await
    .map_err(|err| format!("database: {err}"))?;
    Ok(())
}

fn elapsed_label(seconds: i64) -> String {
    let minutes = (seconds / 60).max(0);
    let hours = minutes / 60;
    let rem_minutes = minutes % 60;
    if hours > 0 && rem_minutes > 0 {
        i18n::trf(
            "common.hours_h_minutes_m",
            &[
                ("hours", hours.to_string()),
                ("minutes", rem_minutes.to_string()),
            ],
        )
    } else if hours > 0 {
        i18n::trf("common.hours_h", &[("hours", hours.to_string())])
    } else {
        i18n::trf("common.minutes_m", &[("minutes", minutes.max(1).to_string())])
    }
}

async fn family_tz_offset(conn: &Connection, family_id: i64) -> i32 {
    let mut rows = match conn
        .query(
            "SELECT tz_offset_minutes FROM push_subscriptions
             WHERE family_id = ?1 AND enabled = 1
             ORDER BY last_seen_at DESC, id DESC LIMIT 1",
            [family_id],
        )
        .await
    {
        Ok(rows) => rows,
        Err(_) => return 0,
    };
    match rows.next().await {
        Ok(Some(row)) => row.get::<i64>(0).unwrap_or(0) as i32,
        _ => 0,
    }
}

#[derive(Debug)]
struct LastFeed {
    event_id: i64,
    at: i64,
}

async fn last_feed(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    now: i64,
) -> Result<Option<LastFeed>, String> {
    let mut rows = conn
        .query(
            "SELECT id, started_at, ended_at FROM events
             WHERE family_id = ?1 AND child_id = ?2
               AND kind IN ('bottle', 'nursing') AND started_at <= ?3
             ORDER BY COALESCE(ended_at, started_at) DESC, id DESC LIMIT 1",
            params![family_id, child_id, now],
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
    match rows.next().await.map_err(|err| format!("database: {err}"))? {
        Some(row) => {
            let event_id: i64 = row.get(0).map_err(|err| format!("database: {err}"))?;
            let started_at: i64 = row.get(1).map_err(|err| format!("database: {err}"))?;
            let ended_at: Option<i64> = row.get(2).map_err(|err| format!("database: {err}"))?;
            Ok(Some(LastFeed {
                event_id,
                at: ended_at.unwrap_or(started_at),
            }))
        }
        None => Ok(None),
    }
}

#[derive(Debug)]
struct LastMedicine {
    event_id: i64,
    at: i64,
}

async fn last_medicine(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    now: i64,
) -> Result<Option<LastMedicine>, String> {
    let mut rows = conn
        .query(
            "SELECT id, started_at FROM events
             WHERE family_id = ?1 AND child_id = ?2
               AND kind = 'medicine' AND started_at <= ?3
             ORDER BY started_at DESC, id DESC LIMIT 1",
            params![family_id, child_id, now],
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
    match rows.next().await.map_err(|err| format!("database: {err}"))? {
        Some(row) => {
            let event_id: i64 = row.get(0).map_err(|err| format!("database: {err}"))?;
            let started_at: i64 = row.get(1).map_err(|err| format!("database: {err}"))?;
            Ok(Some(LastMedicine {
                event_id,
                at: started_at,
            }))
        }
        None => Ok(None),
    }
}

async fn check_family(
    conn: &Connection,
    family_id: i64,
    settings: &ReminderSettings,
    now: i64,
) -> Result<usize, String> {
    let tracked = db::get_family_tracked_kinds(conn, family_id)
        .await
        .map_err(|err| format!("database: {err}"))?;
    let tracks_feeding = tracked.iter().any(|kind| kind == "bottle" || kind == "nursing");
    let tracks_sleep = tracked.iter().any(|kind| kind == "sleep");
    let tracks_medicine = tracked.iter().any(|kind| kind == "medicine");
    let offset = family_tz_offset(conn, family_id).await;
    let children = db::list_children(conn, family_id)
        .await
        .map_err(|err| format!("database: {err}"))?;
    let mut enqueued = 0;

    for child in &children {
        // Per-child next-feed reminder (preferred). Falls back to the legacy
        // family-level setting when a child has no per-child value.
        let feed_interval_minutes = child
            .feed_interval_minutes
            .filter(|m| *m > 0)
            .or_else(|| {
                if settings.feeding_enabled {
                    Some(settings.feeding_interval_minutes)
                } else {
                    None
                }
            });
        if tracks_feeding {
            if let Some(feed_interval_minutes) = feed_interval_minutes {
                let interval_seconds = feed_interval_minutes * 60;
                let active_nursing = db::active_nursing(conn, family_id, child.id)
                    .await
                    .map_err(|err| format!("database: {err}"))?
                    .is_some();
                if !active_nursing {
                    if let Some(feed) = last_feed(conn, family_id, child.id, now).await? {
                        let elapsed = now - feed.at;
                        if elapsed >= interval_seconds {
                            let message = i18n::trf(
                                "reminders.it_s_been_elapsed_since_the_last_feed",
                                &[("elapsed", elapsed_label(elapsed))],
                            );
                            let dedupe = format!(
                                "remind-feed-{}-{}-{}",
                                child.id, feed.event_id, feed_interval_minutes
                            );
                            match push::enqueue_reminder(
                                conn,
                                family_id,
                                child.id,
                                &child.name,
                                push::ACTION_REMINDER_FEED,
                                &message,
                                &dedupe,
                                now,
                                settings.delay_minutes,
                            )
                            .await
                            {
                                Ok(count) => enqueued += count,
                                Err(err) => {
                                    tracing::warn!(error = %err, child = child.id, "feeding reminder failed")
                                }
                            }
                        }
                    }
                }
            }
        }

        // Per-child next-dose medicine reminder (opt-in). Reminder aid only,
        // not medical advice.
        if tracks_medicine {
            if let Some(med_interval_minutes) = child.medicine_interval_minutes.filter(|m| *m > 0) {
                let interval_seconds = med_interval_minutes * 60;
                if let Some(last) = last_medicine(conn, family_id, child.id, now).await? {
                    let elapsed = now - last.at;
                    if elapsed >= interval_seconds {
                        let message = i18n::trf(
                            "reminders.it_s_been_elapsed_since_the_last_medicine_dose",
                            &[("elapsed", elapsed_label(elapsed))],
                        );
                        let dedupe = format!(
                            "remind-medicine-{}-{}-{}",
                            child.id, last.event_id, med_interval_minutes
                        );
                        match push::enqueue_reminder(
                            conn,
                            family_id,
                            child.id,
                            &child.name,
                            push::ACTION_REMINDER_MEDICINE,
                            &message,
                            &dedupe,
                            now,
                            settings.delay_minutes,
                        )
                        .await
                        {
                            Ok(count) => enqueued += count,
                            Err(err) => {
                                tracing::warn!(error = %err, child = child.id, "medicine reminder failed")
                            }
                        }
                    }
                }
            }
        }

        if settings.sleep_enabled && tracks_sleep {
            let active = db::active_sleep(conn, family_id, child.id)
                .await
                .map_err(|err| format!("database: {err}"))?;
            let sleeps = db::recent_sleeps(conn, family_id, child.id, now - 14 * 86400)
                .await
                .map_err(|err| format!("database: {err}"))?;
            let today = domain::local_date(now, offset);
            let days = domain::age_days(&child.birth_date, today);
            let view = domain::sweetspot_with_window(
                days,
                &sleeps,
                active.as_ref(),
                now,
                offset,
                child.wake_window_override_minutes,
            );
            if view.status == "open" {
                let Some(last_wake) = sleeps.iter().filter_map(|event| event.ended_at).max() else {
                    continue;
                };
                let dedupe = format!("remind-sleep-{}-{}", child.id, last_wake);
                let message = i18n::tr("reminders.wake_window_is_open_watch_for_tired_signs");
                match push::enqueue_reminder(
                    conn,
                    family_id,
                    child.id,
                    &child.name,
                    push::ACTION_REMINDER_SLEEP,
                    &message,
                    &dedupe,
                    now,
                    settings.delay_minutes,
                )
                .await
                {
                    Ok(count) => enqueued += count,
                    Err(err) => {
                        tracing::warn!(error = %err, child = child.id, "sleep reminder failed")
                    }
                }
            }
        }
    }

    // Family-wide weekly reminder to download a backup. No data leaves the
    // server; this only queues a push notification. Dedupe by ISO week in the
    // family's local time zone so the worker only sends it once per week.
    if settings.backup_reminder_enabled {
        let local_date = domain::local_date(now, offset);
        let week = local_date.format("%G-%V").to_string();
        let dedupe = format!("remind-backup-{family_id}-{week}");
        let message = i18n::tr("reminders.time_to_download_a_backup");
        match push::enqueue_reminder(
            conn,
            family_id,
            0,
            "",
            push::ACTION_REMINDER_BACKUP,
            &message,
            &dedupe,
            now,
            settings.delay_minutes,
        )
        .await
        {
            Ok(count) => enqueued += count,
            Err(err) => {
                tracing::warn!(error = %err, family = family_id, "backup reminder failed")
            }
        }
    }
    Ok(enqueued)
}

/// Evaluates all families with reminders turned on and queues any due
/// reminders. Safe to call repeatedly: the push outbox dedupe key stops
/// repeat reminders for the same feeding gap or wake window.
pub async fn check_due_reminders(db: &Db, now: i64) -> Result<usize, String> {
    let conn = db.conn().map_err(|err| err.to_string())?;

    // Families with family-level sleep/feeding settings.
    let mut rows = conn
        .query(
            "SELECT family_id, feeding_enabled, feeding_interval_minutes, sleep_enabled, delay_minutes, backup_reminder_enabled
             FROM reminder_settings
             WHERE feeding_enabled = 1 OR sleep_enabled = 1 OR backup_reminder_enabled = 1",
            (),
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
    let mut settings_map: std::collections::BTreeMap<i64, ReminderSettings> =
        std::collections::BTreeMap::new();
    while let Some(row) = rows.next().await.map_err(|err| format!("database: {err}"))? {
        settings_map.insert(
            row.get::<i64>(0).map_err(|err| format!("database: {err}"))?,
            ReminderSettings {
                feeding_enabled: row.get::<i64>(1).unwrap_or(0) != 0,
                feeding_interval_minutes: row
                    .get::<i64>(2)
                    .unwrap_or(DEFAULT_FEEDING_INTERVAL_MINUTES),
                sleep_enabled: row.get::<i64>(3).unwrap_or(0) != 0,
                delay_minutes: row.get::<i64>(4).unwrap_or(0),
                backup_reminder_enabled: row.get::<i64>(5).unwrap_or(0) != 0,
            },
        );
    }
    drop(rows);

    // Families with per-child next-feed reminders configured.
    let mut rows = conn
        .query(
            "SELECT DISTINCT family_id FROM children WHERE feed_interval_minutes > 0",
            (),
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
    while let Some(row) = rows.next().await.map_err(|err| format!("database: {err}"))? {
        let family_id: i64 = row.get(0).map_err(|err| format!("database: {err}"))?;
        settings_map
            .entry(family_id)
            .or_insert_with(ReminderSettings::default);
    }
    drop(rows);

    // Families with per-child medicine reminders configured.
    let mut rows = conn
        .query(
            "SELECT DISTINCT family_id FROM children WHERE medicine_interval_minutes > 0",
            (),
        )
        .await
        .map_err(|err| format!("database: {err}"))?;
    while let Some(row) = rows.next().await.map_err(|err| format!("database: {err}"))? {
        let family_id: i64 = row.get(0).map_err(|err| format!("database: {err}"))?;
        settings_map
            .entry(family_id)
            .or_insert_with(ReminderSettings::default);
    }
    drop(rows);

    let mut total = 0;
    for (family_id, settings) in settings_map {
        total += check_family(&conn, family_id, &settings, now).await?;
    }
    Ok(total)
}

pub fn spawn_worker(db: Db) {
    tokio::spawn(async move {
        loop {
            if let Err(err) = check_due_reminders(&db, auth::now_ts()).await {
                tracing::warn!(error = %err, "reminder worker pass failed");
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn interval_validation_and_defaults() {
        assert!(valid_interval(120));
        assert!(valid_interval(180));
        assert!(valid_interval(240));
        assert!(!valid_interval(30));
        assert!(!valid_interval(100));
        assert!(!valid_interval(1000));
        assert_eq!(parse_interval(None).unwrap(), 180);
        assert_eq!(parse_interval(Some("240")).unwrap(), 240);
        assert!(parse_interval(Some("nonsense")).is_err());
        let settings = ReminderSettings::default();
        assert!(!settings.feeding_enabled);
        assert!(!settings.sleep_enabled);
        assert_eq!(settings.feeding_interval_minutes, 180);
    }

    #[tokio::test]
    async fn due_reminders_are_queued_once_and_respect_tracker_settings() {
        let path = format!(
            "file:/tmp/openberry-reminders-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;
        let birth = domain::local_date(now, 0) - chrono::Duration::days(10);
        let birth_date = birth.format("%Y-%m-%d").to_string();
        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'c1', 'imperial', 'sleep,nursing,bottle', ?1)",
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
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'Berry', ?1, ?2)",
            params![birth_date.as_str(), now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, label, created_at, last_seen_at) VALUES (5, 1, 1, 'device-1', 'https://example.com/push', 'x', 'y', 'Phone', ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, amount_ml, created_by, created_at) VALUES (1, 10, 'bottle', ?1, 120, 1, ?2)",
            params![now - 4 * 3600, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, ended_at, created_by, created_at) VALUES (1, 10, 'sleep', ?1, ?2, 1, ?3)",
            params![now - 5 * 3600, now - 3 * 3600, now],
        )
        .await
        .unwrap();
        let settings = ReminderSettings {
            feeding_enabled: true,
            feeding_interval_minutes: 180,
            sleep_enabled: true,
            delay_minutes: 0,
            backup_reminder_enabled: false,
        };
        save_settings(&conn, 1, &settings, now).await.unwrap();
        let loaded = load_settings(&conn, 1).await.unwrap();
        assert!(loaded.feeding_enabled && loaded.sleep_enabled);

        let first = check_due_reminders(&db, now).await.unwrap();
        assert_eq!(first, 2);
        let second = check_due_reminders(&db, now).await.unwrap();
        assert_eq!(second, 0);

        let mut rows = conn
            .query(
                "SELECT kind, action, snapshot_json FROM push_deliveries WHERE family_id = 1 ORDER BY action",
                (),
            )
            .await
            .unwrap();
        let mut deliveries = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            deliveries.push((
                row.get::<String>(0).unwrap(),
                row.get::<String>(1).unwrap(),
                row.get::<String>(2).unwrap(),
            ));
        }
        assert_eq!(deliveries.len(), 2);
        assert_eq!(deliveries[0].0, "reminder");
        assert_eq!(deliveries[0].1, "feed");
        assert_eq!(deliveries[1].1, "sleep");
        assert!(deliveries[0].2.contains("since the last feed"));
        assert!(deliveries[1].2.contains("Wake window is open"));

        // Turning trackers off stops new reminders.
        conn.execute(
            "UPDATE families SET tracked_kinds = 'diaper' WHERE id = 1",
            (),
        )
        .await
        .unwrap();
        assert_eq!(check_due_reminders(&db, now + 60).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn medicine_reminder_is_queued_once_when_due() {
        let path = format!(
            "file:/tmp/openberry-reminders-med-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;
        let birth = domain::local_date(now, 0) - chrono::Duration::days(10);
        let birth_date = birth.format("%Y-%m-%d").to_string();
        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'c1', 'imperial', 'sleep,nursing,bottle,medicine', ?1)",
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
            "INSERT INTO children (id, family_id, name, birth_date, medicine_interval_minutes, created_at) VALUES (10, 1, 'Berry', ?1, ?2, ?3)",
            params![birth_date.as_str(), 480i64, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, label, created_at, last_seen_at) VALUES (5, 1, 1, 'device-1', 'https://example.com/push', 'x', 'y', 'Phone', ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        // Last dose 9 hours ago, interval 8 hours => due.
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, label, dose, created_by, created_at) VALUES (1, 10, 'medicine', ?1, 'Tylenol', '5ml', 1, ?2)",
            params![now - 9 * 3600, now],
        )
        .await
        .unwrap();

        let first = check_due_reminders(&db, now).await.unwrap();
        assert_eq!(first, 1);
        let second = check_due_reminders(&db, now).await.unwrap();
        assert_eq!(second, 0, "dedupe should prevent repeat reminder for same dose");

        let mut rows = conn
            .query(
                "SELECT kind, action, snapshot_json FROM push_deliveries WHERE family_id = 1",
                (),
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        let kind: String = row.get(0).unwrap();
        let action: String = row.get(1).unwrap();
        let snapshot: String = row.get(2).unwrap();
        assert_eq!(kind, "reminder");
        assert_eq!(action, "medicine");
        assert!(snapshot.contains("since the last medicine dose"));
        assert!(snapshot.contains("Reminder aid, not medical advice"));
    }

    #[tokio::test]
    async fn backup_reminder_is_queued_once_per_week_for_every_device() {
        let path = format!(
            "file:/tmp/openberry-reminders-backup-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;
        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'c1', 'imperial', 'diaper', ?1)",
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
        // Device only wants child 99, but backup reminders are family-wide.
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, child_ids, created_at, last_seen_at) VALUES (5, 1, 1, 'device-1', 'https://example.com/push', 'x', 'y', '99', ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        let settings = ReminderSettings {
            backup_reminder_enabled: true,
            ..ReminderSettings::default()
        };
        save_settings(&conn, 1, &settings, now).await.unwrap();
        let loaded = load_settings(&conn, 1).await.unwrap();
        assert!(loaded.backup_reminder_enabled);

        assert_eq!(check_due_reminders(&db, now).await.unwrap(), 1);
        assert_eq!(
            check_due_reminders(&db, now + 60).await.unwrap(),
            0,
            "dedupe should prevent a second reminder in the same week"
        );
        assert_eq!(
            check_due_reminders(&db, now + 7 * 86400).await.unwrap(),
            1,
            "next week queues a new reminder"
        );

        let mut rows = conn
            .query(
                "SELECT kind, action, snapshot_json FROM push_deliveries WHERE family_id = 1 ORDER BY id LIMIT 1",
                (),
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<String>(0).unwrap(), "reminder");
        assert_eq!(row.get::<String>(1).unwrap(), "backup");
        let snapshot: String = row.get(2).unwrap();
        assert!(snapshot.contains("download a full family backup"));

        // Turning the reminder off stops new reminders.
        let off = ReminderSettings::default();
        save_settings(&conn, 1, &off, now).await.unwrap();
        assert_eq!(
            check_due_reminders(&db, now + 14 * 86400).await.unwrap(),
            0
        );
    }
}
