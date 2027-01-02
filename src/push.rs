//! Web Push delivery: per-device subscriptions, per-device rules, and a
//! durable delayed outbox. A log mutation only enqueues deliveries; a small
//! worker renders and sends them when they are due.

use crate::i18n;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use libsql::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::auth;
use crate::db::{self, Db, Event};
use crate::domain;

pub const SOURCE_WEB: &str = "web";
pub const SOURCE_MCP: &str = "mcp";
pub const SOURCE_IMPORT: &str = "import";
pub const SOURCE_TEST: &str = "test";
pub const SOURCE_REMINDER: &str = "reminder";

pub const KIND_REMINDER: &str = "reminder";
pub const ACTION_REMINDER_FEED: &str = "feed";
pub const ACTION_REMINDER_SLEEP: &str = "sleep";
pub const ACTION_REMINDER_MEDICINE: &str = "medicine";
pub const ACTION_REMINDER_BACKUP: &str = "backup";
pub const ACTION_DAILY_RECAP: &str = "daily_recap";
pub const ACTION_WEEKLY_DIGEST: &str = "weekly_digest";

pub const ACTION_STARTED: &str = "started";
pub const ACTION_FINISHED: &str = "finished";
pub const ACTION_CREATED: &str = "created";
pub const ACTION_UPDATED: &str = "updated";
pub const ACTION_DELETED: &str = "deleted";
pub const ACTION_TEST: &str = "test";

pub const RULE_ACTIONS: &[&str] = &[
    ACTION_STARTED,
    ACTION_FINISHED,
    ACTION_CREATED,
    ACTION_UPDATED,
    ACTION_DELETED,
];

pub fn rule_kinds() -> Vec<&'static str> {
    let mut kinds: Vec<&'static str> = db::TRACKABLE_KINDS.to_vec();
    if !kinds.contains(&"activity") {
        kinds.push("activity");
    }
    kinds
}

pub fn valid_rule_kind(kind: &str) -> bool {
    rule_kinds().contains(&kind)
}

pub fn valid_rule_action(action: &str) -> bool {
    RULE_ACTIONS.contains(&action)
}

pub fn default_rule_enabled(kind: &str, action: &str) -> bool {
    match (kind, action) {
        ("sleep", ACTION_STARTED | ACTION_FINISHED | ACTION_CREATED) => true,
        ("nursing", ACTION_FINISHED | ACTION_CREATED) => true,
        ("bottle", ACTION_CREATED) => true,
        ("pumping", ACTION_CREATED) => true,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// VAPID configuration
// ---------------------------------------------------------------------------

fn valid_vapid_subject(subject: &str) -> bool {
    if subject.is_empty() || subject.len() > 200 {
        return false;
    }
    let Ok(url) = url::Url::parse(subject) else {
        return false;
    };
    match url.scheme() {
        "mailto" => {
            let email = subject.trim_start_matches("mailto:").trim_start_matches("MAILTO:");
            if email.is_empty() || email.chars().any(char::is_whitespace) {
                return false;
            }
            let Some((local, domain)) = email.rsplit_once('@') else {
                return false;
            };
            if local.is_empty() || domain.is_empty() || domain.contains('@') {
                return false;
            }
            let host = domain.to_ascii_lowercase();
            !(host == "localhost" || host.ends_with(".localhost"))
        }
        "https" => {
            let Some(host) = url.host_str() else {
                return false;
            };
            let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
            !(host == "localhost"
                || host.ends_with(".localhost")
                || host == "127.0.0.1"
                || host == "0.0.0.0"
                || host == "::1")
        }
        _ => false,
    }
}

#[derive(Clone)]
pub struct PushConfig {
    pub public_key: String,
    client: webpush::Client,
    http: reqwest::Client,
}

impl PushConfig {
    pub fn from_env() -> Option<Arc<Self>> {
        let public_key = std::env::var("VAPID_PUBLIC_KEY").unwrap_or_default();
        let private_key = std::env::var("VAPID_PRIVATE_KEY").unwrap_or_default();
        let subject = std::env::var("VAPID_SUBJECT").unwrap_or_default();
        Self::from_parts(&public_key, &private_key, &subject)
    }

    pub fn from_parts(public_key: &str, private_key: &str, subject: &str) -> Option<Arc<Self>> {
        let public_key = public_key.trim().trim_end_matches('=').to_string();
        let private_key = private_key.trim();
        let subject = subject.trim().to_string();
        if public_key.is_empty() || private_key.is_empty() {
            tracing::info!("web push disabled: VAPID_PUBLIC_KEY/VAPID_PRIVATE_KEY are not set");
            return None;
        }
        if subject.is_empty() {
            tracing::warn!("web push disabled: VAPID_SUBJECT is not set");
            return None;
        }
        if !valid_vapid_subject(&subject) {
            tracing::warn!("web push disabled: VAPID_SUBJECT must be a real mailto: email or https:// URL (localhost is rejected by Apple's push service)");
            return None;
        }
        let vapid_key = match webpush::VapidKey::from_str(private_key) {
            Ok(key) => key,
            Err(err) => {
                tracing::warn!(error = %err, "web push disabled: invalid VAPID_PRIVATE_KEY");
                return None;
            }
        };
        if vapid_key.public_key() != public_key {
            tracing::warn!("web push disabled: VAPID_PUBLIC_KEY does not match VAPID_PRIVATE_KEY");
            return None;
        }
        let client = match webpush::Client::new(vapid_key, subject.clone()) {
            Ok(client) => client,
            Err(err) => {
                tracing::warn!(error = %err, "web push disabled: invalid VAPID_SUBJECT");
                return None;
            }
        };
        let http = match reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("OpenBerry-WebPush")
            .build()
        {
            Ok(http) => http,
            Err(err) => {
                tracing::warn!(error = %err, "web push disabled: could not build HTTP client");
                return None;
            }
        };
        tracing::info!("web push enabled");
        Some(Arc::new(Self {
            public_key,
            client,
            http,
        }))
    }
}

// ---------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushRule {
    pub kind: String,
    pub action: String,
    pub enabled: bool,
    pub delay_minutes: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushSubscription {
    pub id: i64,
    pub user_id: i64,
    pub family_id: i64,
    pub device_id: String,
    #[serde(skip_serializing)]
    pub endpoint: String,
    #[serde(skip_serializing)]
    pub p256dh: String,
    #[serde(skip_serializing)]
    pub auth_secret: String,
    pub label: String,
    pub enabled: bool,
    pub notify_others: bool,
    pub notify_self_other_devices: bool,
    pub notify_origin_device: bool,
    pub notify_external_self: bool,
    pub notify_import_summary: bool,
    /// Empty means every child in the family.
    pub child_ids: Vec<i64>,
    pub detail_level: String,
    pub show_child_name: bool,
    pub show_actor_name: bool,
    pub show_details: bool,
    pub show_free_text: bool,
    pub time_style: String,
    pub badge_mode: String,
    pub badge_count: i64,
    pub quiet_start_minutes: Option<i64>,
    pub quiet_end_minutes: Option<i64>,
    pub quiet_mode: String,
    pub tz_offset_minutes: i32,
    pub daily_recap_enabled: bool,
    pub daily_recap_time_minutes: i64,
    pub weekly_digest_enabled: bool,
    /// 0 = Sunday, 1 = Monday, ... 6 = Saturday.
    pub weekly_digest_day: i64,
    pub weekly_digest_time_minutes: i64,
    pub created_at: i64,
    pub last_seen_at: i64,
    #[serde(default)]
    pub rules: Vec<PushRule>,
}

impl PushSubscription {
    pub fn preferences(&self) -> PushPreferences {
        PushPreferences {
            enabled: self.enabled,
            notify_others: self.notify_others,
            notify_self_other_devices: self.notify_self_other_devices,
            notify_origin_device: self.notify_origin_device,
            notify_external_self: self.notify_external_self,
            notify_import_summary: self.notify_import_summary,
            child_ids: self.child_ids.clone(),
            detail_level: self.detail_level.clone(),
            show_child_name: self.show_child_name,
            show_actor_name: self.show_actor_name,
            show_details: self.show_details,
            show_free_text: self.show_free_text,
            time_style: self.time_style.clone(),
            badge_mode: self.badge_mode.clone(),
            quiet_start_minutes: self.quiet_start_minutes,
            quiet_end_minutes: self.quiet_end_minutes,
            quiet_mode: self.quiet_mode.clone(),
            tz_offset_minutes: self.tz_offset_minutes,
            daily_recap_enabled: self.daily_recap_enabled,
            daily_recap_time_minutes: self.daily_recap_time_minutes,
            weekly_digest_enabled: self.weekly_digest_enabled,
            weekly_digest_day: self.weekly_digest_day,
            weekly_digest_time_minutes: self.weekly_digest_time_minutes,
        }
    }

    pub fn rule(&self, kind: &str, action: &str) -> Option<&PushRule> {
        self.rules
            .iter()
            .find(|rule| rule.kind == kind && rule.action == action)
    }

    pub fn wants_child(&self, child_id: i64) -> bool {
        self.child_ids.is_empty() || self.child_ids.contains(&child_id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushPreferences {
    pub enabled: bool,
    pub notify_others: bool,
    pub notify_self_other_devices: bool,
    pub notify_origin_device: bool,
    pub notify_external_self: bool,
    pub notify_import_summary: bool,
    pub child_ids: Vec<i64>,
    pub detail_level: String,
    pub show_child_name: bool,
    pub show_actor_name: bool,
    pub show_details: bool,
    pub show_free_text: bool,
    pub time_style: String,
    pub badge_mode: String,
    pub quiet_start_minutes: Option<i64>,
    pub quiet_end_minutes: Option<i64>,
    pub quiet_mode: String,
    pub tz_offset_minutes: i32,
    pub daily_recap_enabled: bool,
    pub daily_recap_time_minutes: i64,
    pub weekly_digest_enabled: bool,
    pub weekly_digest_day: i64,
    pub weekly_digest_time_minutes: i64,
}

impl Default for PushPreferences {
    fn default() -> Self {
        Self {
            enabled: true,
            notify_others: true,
            notify_self_other_devices: false,
            notify_origin_device: false,
            notify_external_self: true,
            notify_import_summary: false,
            child_ids: Vec::new(),
            detail_level: "standard".into(),
            show_child_name: true,
            show_actor_name: true,
            show_details: true,
            show_free_text: false,
            time_style: "clock".into(),
            badge_mode: "count".into(),
            quiet_start_minutes: None,
            quiet_end_minutes: None,
            quiet_mode: "defer".into(),
            tz_offset_minutes: 0,
            daily_recap_enabled: false,
            daily_recap_time_minutes: 19 * 60,
            weekly_digest_enabled: false,
            weekly_digest_day: 1,
            weekly_digest_time_minutes: 9 * 60,
        }
    }
}

pub fn default_rules() -> Vec<PushRule> {
    let mut rules = Vec::new();
    for kind in rule_kinds() {
        for action in RULE_ACTIONS {
            rules.push(PushRule {
                kind: kind.to_string(),
                action: action.to_string(),
                enabled: default_rule_enabled(kind, action),
                delay_minutes: 0,
            });
        }
    }
    rules
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct EventSnapshot {
    pub event_id: Option<i64>,
    pub child_id: i64,
    pub child_name: String,
    pub actor_user_id: i64,
    pub actor_name: String,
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
    pub weight_g: Option<i64>,
    pub height_mm: Option<i64>,
    pub head_mm: Option<i64>,
    pub temperature_c: Option<f64>,
    pub import_count: Option<i64>,
    #[serde(default)]
    pub url: Option<String>,
}

impl EventSnapshot {
    pub fn from_event(event: &Event, child_name: &str) -> Self {
        Self {
            event_id: if event.id > 0 { Some(event.id) } else { None },
            child_id: event.child_id,
            child_name: child_name.to_string(),
            actor_user_id: event.created_by,
            actor_name: event.created_by_name.clone(),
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
            weight_g: event.weight_g,
            height_mm: event.height_mm,
            head_mm: event.head_mm,
            temperature_c: event.temperature_c,
            import_count: None,
            url: None,
        }
    }

    pub(crate) fn as_event(&self) -> Event {
        Event {
            id: self.event_id.unwrap_or(0),
            family_id: 0,
            child_id: self.child_id,
            kind: self.kind.clone(),
            started_at: self.started_at,
            ended_at: self.ended_at,
            amount_ml: self.amount_ml,
            duration_minutes: self.duration_minutes,
            left_minutes: self.left_minutes,
            right_minutes: self.right_minutes,
            label: self.label.clone(),
            dose: self.dose.clone(),
            subtype: self.subtype.clone(),
            note: None,
            weight_g: self.weight_g,
            height_mm: self.height_mm,
            head_mm: self.head_mm,
            temperature_c: self.temperature_c,
            created_by: self.actor_user_id,
            created_at: self.started_at,
            created_by_name: self.actor_name.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct NotificationContext {
    pub family_id: i64,
    pub child_id: i64,
    pub actor_user_id: i64,
    pub kind: String,
    pub action: String,
    pub source: String,
    pub origin_device_id: Option<String>,
    pub snapshot: EventSnapshot,
    pub occurred_at: i64,
    pub dedupe_seed: Option<String>,
    /// Override delay in minutes for this notification (0 = use rule default / source default)
    pub delay_minutes: i64,
}

impl NotificationContext {
    pub fn for_event(
        event: &Event,
        child_name: &str,
        action: &str,
        source: &str,
        origin_device_id: Option<String>,
        occurred_at: i64,
    ) -> Self {
        Self {
            family_id: event.family_id,
            child_id: event.child_id,
            actor_user_id: event.created_by,
            kind: event.kind.clone(),
            action: action.to_string(),
            source: source.to_string(),
            origin_device_id,
            snapshot: EventSnapshot::from_event(event, child_name),
            occurred_at,
            dedupe_seed: None,
            delay_minutes: 0,
        }
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct PushDelivery {
    pub id: i64,
    pub subscription_id: i64,
    pub family_id: i64,
    pub user_id: i64,
    pub child_id: i64,
    pub event_id: Option<i64>,
    pub kind: String,
    pub action: String,
    pub source: String,
    pub snapshot: EventSnapshot,
    pub dedupe_key: String,
    pub deliver_at: i64,
    pub next_attempt_at: i64,
    pub attempts: i64,
}

// ---------------------------------------------------------------------------
// Database access
// ---------------------------------------------------------------------------

const SUBSCRIPTION_SELECT: &str = "SELECT id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, label, enabled, notify_others, notify_self_other_devices, notify_origin_device, notify_external_self, notify_import_summary, child_ids, detail_level, show_child_name, show_actor_name, show_details, show_free_text, time_style, badge_mode, badge_count, quiet_start_minutes, quiet_end_minutes, quiet_mode, tz_offset_minutes, daily_recap_enabled, daily_recap_time_minutes, weekly_digest_enabled, weekly_digest_day, weekly_digest_time_minutes, created_at, last_seen_at FROM push_subscriptions";

fn bool_from(row: &libsql::Row, index: usize) -> bool {
    let index = i32::try_from(index).unwrap_or(i32::MAX);
    row.get::<i64>(index).unwrap_or(0) != 0
}

fn parse_child_ids(raw: &str) -> Vec<i64> {
    raw.split(',')
        .filter_map(|part| part.trim().parse::<i64>().ok())
        .collect()
}

fn child_ids_csv(ids: &[i64]) -> String {
    ids.iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn subscription_from_row(row: &libsql::Row) -> libsql::Result<PushSubscription> {
    Ok(PushSubscription {
        id: row.get(0)?,
        user_id: row.get(1)?,
        family_id: row.get(2)?,
        device_id: row.get(3)?,
        endpoint: row.get(4)?,
        p256dh: row.get(5)?,
        auth_secret: row.get(6)?,
        label: row.get(7)?,
        enabled: bool_from(row, 8),
        notify_others: bool_from(row, 9),
        notify_self_other_devices: bool_from(row, 10),
        notify_origin_device: bool_from(row, 11),
        notify_external_self: bool_from(row, 12),
        notify_import_summary: bool_from(row, 13),
        child_ids: parse_child_ids(&row.get::<String>(14).unwrap_or_default()),
        detail_level: row.get(15)?,
        show_child_name: bool_from(row, 16),
        show_actor_name: bool_from(row, 17),
        show_details: bool_from(row, 18),
        show_free_text: bool_from(row, 19),
        time_style: row.get(20)?,
        badge_mode: row.get(21)?,
        badge_count: row.get(22)?,
        quiet_start_minutes: row.get(23)?,
        quiet_end_minutes: row.get(24)?,
        quiet_mode: row.get(25)?,
        tz_offset_minutes: row.get::<i64>(26).unwrap_or(0) as i32,
        daily_recap_enabled: bool_from(row, 27),
        daily_recap_time_minutes: row.get::<i64>(28).unwrap_or(19 * 60),
        weekly_digest_enabled: bool_from(row, 29),
        weekly_digest_day: row.get::<i64>(30).unwrap_or(1),
        weekly_digest_time_minutes: row.get::<i64>(31).unwrap_or(9 * 60),
        created_at: row.get(32)?,
        last_seen_at: row.get(33)?,
        rules: Vec::new(),
    })
}

async fn load_rules(conn: &Connection, subscription_id: i64) -> Result<Vec<PushRule>, String> {
    let mut rows = conn
        .query(
            "SELECT kind, action, enabled, delay_minutes FROM push_rules WHERE subscription_id = ?1 ORDER BY kind, action",
            [subscription_id],
        )
        .await
        .map_err(|err| err.to_string())?;
    let mut rules = Vec::new();
    while let Some(row) = rows.next().await.map_err(|err| err.to_string())? {
        rules.push(PushRule {
            kind: row.get(0).map_err(|err| err.to_string())?,
            action: row.get(1).map_err(|err| err.to_string())?,
            enabled: bool_from(&row, 2),
            delay_minutes: row.get(3).map_err(|err| err.to_string())?,
        });
    }
    Ok(rules)
}

async fn attach_rules(
    conn: &Connection,
    mut subscriptions: Vec<PushSubscription>,
) -> Result<Vec<PushSubscription>, String> {
    for subscription in &mut subscriptions {
        subscription.rules = load_rules(conn, subscription.id).await?;
    }
    Ok(subscriptions)
}

pub async fn get_subscription_by_id(
    conn: &Connection,
    id: i64,
) -> Result<Option<PushSubscription>, String> {
    let sql = format!("{SUBSCRIPTION_SELECT} WHERE id = ?1 LIMIT 1");
    let mut rows = conn.query(&sql, [id]).await.map_err(|err| err.to_string())?;
    match rows.next().await.map_err(|err| err.to_string())? {
        Some(row) => {
            let mut subscription = subscription_from_row(&row).map_err(|err| err.to_string())?;
            subscription.rules = load_rules(conn, id).await?;
            Ok(Some(subscription))
        }
        None => Ok(None),
    }
}

pub async fn get_subscription_by_endpoint(
    conn: &Connection,
    endpoint: &str,
) -> Result<Option<PushSubscription>, String> {
    let sql = format!("{SUBSCRIPTION_SELECT} WHERE endpoint = ?1 LIMIT 1");
    let mut rows = conn
        .query(&sql, [endpoint])
        .await
        .map_err(|err| err.to_string())?;
    match rows.next().await.map_err(|err| err.to_string())? {
        Some(row) => {
            let subscription = subscription_from_row(&row).map_err(|err| err.to_string())?;
            Ok(Some(subscription))
        }
        None => Ok(None),
    }
}

pub async fn get_subscription_by_user_device(
    conn: &Connection,
    user_id: i64,
    device_id: &str,
) -> Result<Option<PushSubscription>, String> {
    let sql = format!("{SUBSCRIPTION_SELECT} WHERE user_id = ?1 AND device_id = ?2 LIMIT 1");
    let mut rows = conn
        .query(&sql, params![user_id, device_id])
        .await
        .map_err(|err| err.to_string())?;
    match rows.next().await.map_err(|err| err.to_string())? {
        Some(row) => {
            let mut subscription = subscription_from_row(&row).map_err(|err| err.to_string())?;
            subscription.rules = load_rules(conn, subscription.id).await?;
            Ok(Some(subscription))
        }
        None => Ok(None),
    }
}

pub async fn list_family_subscriptions(
    conn: &Connection,
    family_id: i64,
) -> Result<Vec<PushSubscription>, String> {
    let sql = format!("{SUBSCRIPTION_SELECT} WHERE family_id = ?1 ORDER BY user_id, id");
    let mut rows = conn
        .query(&sql, [family_id])
        .await
        .map_err(|err| err.to_string())?;
    let mut subscriptions = Vec::new();
    while let Some(row) = rows.next().await.map_err(|err| err.to_string())? {
        subscriptions.push(subscription_from_row(&row).map_err(|err| err.to_string())?);
    }
    attach_rules(conn, subscriptions).await
}

pub async fn list_user_subscriptions(
    conn: &Connection,
    user_id: i64,
) -> Result<Vec<PushSubscription>, String> {
    let sql = format!("{SUBSCRIPTION_SELECT} WHERE user_id = ?1 ORDER BY last_seen_at DESC, id DESC");
    let mut rows = conn
        .query(&sql, [user_id])
        .await
        .map_err(|err| err.to_string())?;
    let mut subscriptions = Vec::new();
    while let Some(row) = rows.next().await.map_err(|err| err.to_string())? {
        subscriptions.push(subscription_from_row(&row).map_err(|err| err.to_string())?);
    }
    attach_rules(conn, subscriptions).await
}

#[derive(Clone, Debug)]
pub struct RecentNotification {
    pub kind: String,
    pub action: String,
    pub snapshot: EventSnapshot,
}

/// Sent notifications for this user's devices, newest first. Notifications
/// sent to several of the user's devices for the same event are shown once.
pub async fn recent_notifications_for_user(
    conn: &Connection,
    user_id: i64,
    limit: i64,
) -> Result<Vec<RecentNotification>, String> {
    let mut rows = conn
        .query(
            "SELECT d.id, d.event_id, d.kind, d.action, d.snapshot_json
             FROM push_deliveries d
             JOIN push_subscriptions s ON s.id = d.subscription_id
             LEFT JOIN push_clears c ON c.user_id = s.user_id
             WHERE s.user_id = ?1 AND d.status = 'sent'
               AND COALESCE(d.sent_at, d.deliver_at) > COALESCE(c.cleared_at, 0)
             ORDER BY COALESCE(d.sent_at, d.deliver_at) DESC, d.id DESC
             LIMIT ?2",
            params![user_id, limit],
        )
        .await
        .map_err(|err| err.to_string())?;
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    while let Some(row) = rows.next().await.map_err(|err| err.to_string())? {
        let id: i64 = row.get(0).map_err(|err| err.to_string())?;
        let event_id: Option<i64> = row.get(1).map_err(|err| err.to_string())?;
        let kind: String = row.get(2).map_err(|err| err.to_string())?;
        let action: String = row.get(3).map_err(|err| err.to_string())?;
        let snapshot_json: String = row.get(4).map_err(|err| err.to_string())?;
        let snapshot: EventSnapshot = serde_json::from_str(&snapshot_json).unwrap_or_default();
        let key = match event_id {
            Some(event_id) => format!("e{event_id}:{kind}:{action}"),
            None => format!("d{id}"),
        };
        if !seen.insert(key) {
            continue;
        }
        items.push(RecentNotification {
            kind,
            action,
            snapshot,
        });
        if items.len() as i64 >= limit {
            break;
        }
    }
    Ok(items)
}

pub async fn mark_notifications_cleared(
    conn: &Connection,
    user_id: i64,
    now: i64,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO push_clears (user_id, cleared_at) VALUES (?1, ?2)
         ON CONFLICT(user_id) DO UPDATE SET cleared_at = excluded.cleared_at",
        params![user_id, now],
    )
    .await
    .map(|_| ())
    .map_err(|err| err.to_string())
}

async fn seed_default_rules(conn: &Connection, subscription_id: i64) -> Result<(), String> {
    for rule in default_rules() {
        conn.execute(
            "INSERT OR IGNORE INTO push_rules (subscription_id, kind, action, enabled, delay_minutes) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![subscription_id, rule.kind, rule.action.as_str(), rule.enabled as i64, rule.delay_minutes],
        )
        .await
        .map_err(|err| err.to_string())?;
    }
    Ok(())
}

pub struct UpsertSubscription {
    pub user_id: i64,
    pub family_id: i64,
    pub device_id: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth_secret: String,
    pub label: String,
    pub tz_offset_minutes: i32,
    pub now: i64,
}

pub async fn upsert_subscription(
    conn: &Connection,
    input: &UpsertSubscription,
) -> Result<PushSubscription, String> {
    let existing = get_subscription_by_endpoint(conn, &input.endpoint).await?;
    let prefs = PushPreferences::default();
    let subscription_id = match existing {
        Some(existing) if existing.user_id == input.user_id && existing.family_id == input.family_id => {
            conn.execute(
                "UPDATE push_subscriptions SET device_id = ?1, p256dh = ?2, auth_secret = ?3, label = ?4, enabled = 1, tz_offset_minutes = ?5, last_seen_at = ?6 WHERE id = ?7",
                params![
                    input.device_id.as_str(),
                    input.p256dh.as_str(),
                    input.auth_secret.as_str(),
                    input.label.as_str(),
                    input.tz_offset_minutes,
                    input.now,
                    existing.id
                ],
            )
            .await
            .map_err(|err| err.to_string())?;
            existing.id
        }
        Some(existing) => {
            // The same browser subscription has been claimed by a different
            // account. Never carry the previous account's preferences or
            // queued/sent delivery history over.
            conn.execute("DELETE FROM push_deliveries WHERE subscription_id = ?1", [existing.id])
                .await
                .map_err(|err| err.to_string())?;
            conn.execute("DELETE FROM push_rules WHERE subscription_id = ?1", [existing.id])
                .await
                .map_err(|err| err.to_string())?;
            update_preferences_columns(conn, existing.id, &prefs, true)
                .await
                .map_err(|err| err.to_string())?;
            conn.execute(
                "UPDATE push_subscriptions SET user_id = ?1, family_id = ?2, device_id = ?3, p256dh = ?4, auth_secret = ?5, label = ?6, tz_offset_minutes = ?7, last_seen_at = ?8, badge_count = 0 WHERE id = ?9",
                params![
                    input.user_id,
                    input.family_id,
                    input.device_id.as_str(),
                    input.p256dh.as_str(),
                    input.auth_secret.as_str(),
                    input.label.as_str(),
                    input.tz_offset_minutes,
                    input.now,
                    existing.id
                ],
            )
            .await
            .map_err(|err| err.to_string())?;
            seed_default_rules(conn, existing.id).await?;
            existing.id
        }
        None => {
            let mut rows = conn
                .query(
                    "SELECT COUNT(*) FROM push_subscriptions WHERE user_id = ?1",
                    [input.user_id],
                )
                .await
                .map_err(|err| err.to_string())?;
            let count: i64 = rows
                .next()
                .await
                .map_err(|err| err.to_string())?
                .and_then(|row| row.get::<i64>(0).ok())
                .unwrap_or(0);
            if count >= 10 {
                return Err(i18n::tr("push.this_account_already_has_10_notification_devices").into());
            }
            conn.execute(
                "INSERT INTO push_subscriptions (user_id, family_id, device_id, endpoint, p256dh, auth_secret, label, tz_offset_minutes, created_at, last_seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    input.user_id,
                    input.family_id,
                    input.device_id.as_str(),
                    input.endpoint.as_str(),
                    input.p256dh.as_str(),
                    input.auth_secret.as_str(),
                    input.label.as_str(),
                    input.tz_offset_minutes,
                    input.now,
                    input.now
                ],
            )
            .await
            .map_err(|err| err.to_string())?;
            let id = conn.last_insert_rowid();
            seed_default_rules(conn, id).await?;
            id
        }
    };
    get_subscription_by_id(conn, subscription_id)
        .await?
        .ok_or_else(|| "subscription disappeared".to_string())
}

async fn update_preferences_columns(
    conn: &Connection,
    subscription_id: i64,
    prefs: &PushPreferences,
    reset_badge: bool,
) -> libsql::Result<u64> {
    let sql = if reset_badge {
        "UPDATE push_subscriptions SET enabled = ?1, notify_others = ?2, notify_self_other_devices = ?3, notify_origin_device = ?4, notify_external_self = ?5, notify_import_summary = ?6, child_ids = ?7, detail_level = ?8, show_child_name = ?9, show_actor_name = ?10, show_details = ?11, show_free_text = ?12, time_style = ?13, badge_mode = ?14, badge_count = 0, quiet_start_minutes = ?15, quiet_end_minutes = ?16, quiet_mode = ?17, tz_offset_minutes = ?18, daily_recap_enabled = ?19, daily_recap_time_minutes = ?20, weekly_digest_enabled = ?21, weekly_digest_day = ?22, weekly_digest_time_minutes = ?23 WHERE id = ?24"
    } else {
        "UPDATE push_subscriptions SET enabled = ?1, notify_others = ?2, notify_self_other_devices = ?3, notify_origin_device = ?4, notify_external_self = ?5, notify_import_summary = ?6, child_ids = ?7, detail_level = ?8, show_child_name = ?9, show_actor_name = ?10, show_details = ?11, show_free_text = ?12, time_style = ?13, badge_mode = ?14, quiet_start_minutes = ?15, quiet_end_minutes = ?16, quiet_mode = ?17, tz_offset_minutes = ?18, daily_recap_enabled = ?19, daily_recap_time_minutes = ?20, weekly_digest_enabled = ?21, weekly_digest_day = ?22, weekly_digest_time_minutes = ?23 WHERE id = ?24"
    };
    conn.execute(
        sql,
        params![
            prefs.enabled as i64,
            prefs.notify_others as i64,
            prefs.notify_self_other_devices as i64,
            prefs.notify_origin_device as i64,
            prefs.notify_external_self as i64,
            prefs.notify_import_summary as i64,
            child_ids_csv(&prefs.child_ids).as_str(),
            prefs.detail_level.as_str(),
            prefs.show_child_name as i64,
            prefs.show_actor_name as i64,
            prefs.show_details as i64,
            prefs.show_free_text as i64,
            prefs.time_style.as_str(),
            prefs.badge_mode.as_str(),
            prefs.quiet_start_minutes,
            prefs.quiet_end_minutes,
            prefs.quiet_mode.as_str(),
            prefs.tz_offset_minutes,
            prefs.daily_recap_enabled as i64,
            prefs.daily_recap_time_minutes,
            prefs.weekly_digest_enabled as i64,
            prefs.weekly_digest_day.clamp(0, 6),
            prefs.weekly_digest_time_minutes.clamp(0, 23 * 60 + 59),
            subscription_id
        ],
    )
    .await
}

pub async fn update_subscription_preferences(
    conn: &Connection,
    subscription_id: i64,
    prefs: &PushPreferences,
    rules: &[PushRule],
) -> Result<PushSubscription, String> {
    update_preferences_columns(conn, subscription_id, prefs, false)
        .await
        .map_err(|err| err.to_string())?;
    conn.execute(
        "DELETE FROM push_rules WHERE subscription_id = ?1",
        [subscription_id],
    )
    .await
    .map_err(|err| err.to_string())?;
    for rule in rules {
        conn.execute(
            "INSERT INTO push_rules (subscription_id, kind, action, enabled, delay_minutes) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![subscription_id, rule.kind.as_str(), rule.action.as_str(), rule.enabled as i64, rule.delay_minutes],
        )
        .await
        .map_err(|err| err.to_string())?;
    }
    get_subscription_by_id(conn, subscription_id)
        .await?
        .ok_or_else(|| "subscription disappeared".to_string())
}

pub async fn touch_subscription(
    conn: &Connection,
    subscription_id: i64,
    tz_offset_minutes: i32,
    clear_badge: bool,
    now: i64,
) -> Result<(), String> {
    if clear_badge {
        conn.execute(
            "UPDATE push_subscriptions SET tz_offset_minutes = ?1, badge_count = 0, last_seen_at = ?2 WHERE id = ?3",
            params![tz_offset_minutes, now, subscription_id],
        )
        .await
    } else {
        conn.execute(
            "UPDATE push_subscriptions SET tz_offset_minutes = ?1, last_seen_at = ?2 WHERE id = ?3",
            params![tz_offset_minutes, now, subscription_id],
        )
        .await
    }
    .map(|_| ())
    .map_err(|err| err.to_string())
}

pub async fn delete_subscription(conn: &Connection, subscription_id: i64) -> Result<(), String> {
    conn.execute(
        "DELETE FROM push_deliveries WHERE subscription_id = ?1",
        [subscription_id],
    )
    .await
    .map_err(|err| err.to_string())?;
    conn.execute(
        "DELETE FROM push_rules WHERE subscription_id = ?1",
        [subscription_id],
    )
    .await
    .map_err(|err| err.to_string())?;
    conn.execute(
        "DELETE FROM push_subscriptions WHERE id = ?1",
        [subscription_id],
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

pub async fn apply_preferences_to_my_devices(
    conn: &Connection,
    current: &PushSubscription,
) -> Result<usize, String> {
    let prefs = current.preferences();
    let devices = list_user_subscriptions(conn, current.user_id).await?;
    let mut changed = 0;
    for device in devices {
        if device.id == current.id {
            continue;
        }
        update_subscription_preferences(conn, device.id, &prefs, &current.rules).await?;
        changed += 1;
    }
    Ok(changed)
}

async fn insert_delivery(
    conn: &Connection,
    subscription_id: i64,
    context: &NotificationContext,
    deliver_at: i64,
    dedupe_key: &str,
) -> Result<bool, String> {
    let snapshot_json = serde_json::to_string(&context.snapshot).map_err(|err| err.to_string())?;
    let changed = conn
        .execute(
            "INSERT OR IGNORE INTO push_deliveries (subscription_id, family_id, user_id, child_id, event_id, kind, action, source, snapshot_json, dedupe_key, deliver_at, next_attempt_at, status, attempts, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, 'pending', 0, ?12)",
            params![
                subscription_id,
                context.family_id,
                context.actor_user_id,
                context.child_id,
                context.snapshot.event_id,
                context.kind.as_str(),
                context.action.as_str(),
                context.source.as_str(),
                snapshot_json.as_str(),
                dedupe_key,
                deliver_at,
                context.occurred_at
            ],
        )
        .await
        .map_err(|err| err.to_string())?;
    Ok(changed > 0)
}

pub async fn cancel_pending_for_event(
    conn: &Connection,
    family_id: i64,
    event_id: i64,
    reason: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE push_deliveries SET status = 'cancelled', last_error = ?1 WHERE family_id = ?2 AND event_id = ?3 AND status = 'pending'",
        params![reason, family_id, event_id],
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

pub async fn cancel_pending_for_kind(
    conn: &Connection,
    family_id: i64,
    kind: &str,
    reason: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE push_deliveries SET status = 'cancelled', last_error = ?1 WHERE family_id = ?2 AND kind = ?3 AND status = 'pending'",
        params![reason, family_id, kind],
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

pub async fn cancel_pending_for_dedupe_contains(
    db: &Db,
    needle: &str,
    reason: &str,
) -> Result<(), String> {
    let conn = db.conn().map_err(|err| err.to_string())?;
    conn.execute(
        "UPDATE push_deliveries SET status = 'cancelled', last_error = ?1 WHERE instr(dedupe_key, ?2) > 0 AND status = 'pending'",
        params![reason, needle],
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

const DELIVERY_SELECT: &str = "SELECT id, subscription_id, family_id, user_id, child_id, event_id, kind, action, source, snapshot_json, dedupe_key, deliver_at, next_attempt_at, attempts FROM push_deliveries";

fn delivery_from_row(row: &libsql::Row) -> Result<PushDelivery, String> {
    let snapshot_json: String = row.get(9).map_err(|err| err.to_string())?;
    let snapshot: EventSnapshot =
        serde_json::from_str(&snapshot_json).unwrap_or_default();
    Ok(PushDelivery {
        id: row.get(0).map_err(|err| err.to_string())?,
        subscription_id: row.get(1).map_err(|err| err.to_string())?,
        family_id: row.get(2).map_err(|err| err.to_string())?,
        user_id: row.get(3).map_err(|err| err.to_string())?,
        child_id: row.get(4).map_err(|err| err.to_string())?,
        event_id: row.get(5).map_err(|err| err.to_string())?,
        kind: row.get(6).map_err(|err| err.to_string())?,
        action: row.get(7).map_err(|err| err.to_string())?,
        source: row.get(8).map_err(|err| err.to_string())?,
        snapshot,
        dedupe_key: row.get(10).map_err(|err| err.to_string())?,
        deliver_at: row.get(11).map_err(|err| err.to_string())?,
        next_attempt_at: row.get(12).map_err(|err| err.to_string())?,
        attempts: row.get(13).map_err(|err| err.to_string())?,
    })
}

async fn claim_due_deliveries(
    conn: &Connection,
    now: i64,
    limit: i64,
) -> Result<Vec<PushDelivery>, String> {
    let sql = format!(
        "{DELIVERY_SELECT} WHERE status = 'pending' AND next_attempt_at <= ?1 ORDER BY deliver_at ASC, id ASC LIMIT ?2"
    );
    let mut rows = conn
        .query(&sql, params![now, limit])
        .await
        .map_err(|err| err.to_string())?;
    let mut deliveries = Vec::new();
    while let Some(row) = rows.next().await.map_err(|err| err.to_string())? {
        deliveries.push(delivery_from_row(&row)?);
    }
    drop(rows);
    let mut claimed = Vec::new();
    for delivery in deliveries {
        let changed = conn
            .execute(
                "UPDATE push_deliveries SET status = 'sending' WHERE id = ?1 AND status = 'pending'",
                [delivery.id],
            )
            .await
            .map_err(|err| err.to_string())?;
        if changed > 0 {
            claimed.push(delivery);
        }
    }
    Ok(claimed)
}

async fn mark_delivery_sent(conn: &Connection, id: i64, now: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE push_deliveries SET status = 'sent', attempts = attempts + 1, sent_at = ?1, last_error = NULL WHERE id = ?2",
        params![now, id],
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

async fn reschedule_delivery(
    conn: &Connection,
    id: i64,
    deliver_at: i64,
    next_attempt_at: i64,
    attempts: i64,
    error: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE push_deliveries SET status = 'pending', deliver_at = ?1, next_attempt_at = ?2, attempts = ?3, last_error = ?4 WHERE id = ?5",
        params![deliver_at, next_attempt_at, attempts, error, id],
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

async fn finish_delivery_failed(
    conn: &Connection,
    id: i64,
    attempts: i64,
    status: &str,
    error: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE push_deliveries SET status = ?1, attempts = ?2, last_error = ?3 WHERE id = ?4",
        params![status, attempts, error, id],
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

async fn increment_badge(conn: &Connection, subscription_id: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE push_subscriptions SET badge_count = badge_count + 1 WHERE id = ?1",
        [subscription_id],
    )
    .await
    .map_err(|err| err.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Recipient resolution and quiet hours
// ---------------------------------------------------------------------------

fn recipient_allowed(
    subscription: &PushSubscription,
    context: &NotificationContext,
    origin_subscription_id: Option<i64>,
) -> bool {
    if !subscription.enabled {
        return false;
    }
    if context.source == SOURCE_TEST {
        return true;
    }
    if context.source == SOURCE_IMPORT && !subscription.notify_import_summary {
        return false;
    }
    if context.source == SOURCE_REMINDER {
        // Reminders follow the device's enabled state and quiet hours, not
        // the per-actor notification switches.
        return subscription.enabled;
    }
    if context.source != SOURCE_WEB {
        return if subscription.user_id == context.actor_user_id {
            subscription.notify_external_self
        } else {
            subscription.notify_others
        };
    }
    if subscription.user_id != context.actor_user_id {
        subscription.notify_others
    } else if origin_subscription_id == Some(subscription.id) {
        subscription.notify_origin_device
    } else {
        subscription.notify_self_other_devices
    }
}

fn quiet_adjust(ts: i64, subscription: &PushSubscription) -> Option<i64> {
    let (Some(start), Some(end)) = (
        subscription.quiet_start_minutes,
        subscription.quiet_end_minutes,
    ) else {
        return Some(ts);
    };
    if start == end {
        return Some(ts);
    }
    let offset = subscription.tz_offset_minutes;
    let local = domain::local_dt(ts, offset);
    let minute = local.format("%H").to_string().parse::<i64>().unwrap_or(0) * 60
        + local.format("%M").to_string().parse::<i64>().unwrap_or(0);
    let in_quiet = if start < end {
        minute >= start && minute < end
    } else {
        minute >= start || minute < end
    };
    if !in_quiet {
        return Some(ts);
    }
    if subscription.quiet_mode == "drop" {
        return None;
    }
    let mut date = local.date_naive();
    if start > end && minute >= start {
        date += chrono::Duration::days(1);
    }
    let naive = date.and_hms_opt(
        (end / 60) as u32,
        (end % 60) as u32,
        0,
    )?;
    Some(naive.and_utc().timestamp() + offset as i64 * 60)
}

fn dedupe_key(subscription_id: i64, context: &NotificationContext) -> String {
    let event_part = match context.snapshot.event_id {
        Some(id) => format!("event-{id}"),
        None => context.dedupe_seed.clone().unwrap_or_else(|| {
            format!(
                "child-{}-{}-{}-{}",
                context.child_id, context.kind, context.action, context.snapshot.started_at
            )
        }),
    };
    let mut key = format!(
        "{}:{}:{}:{}:{}",
        subscription_id, event_part, context.kind, context.action, context.source
    );
    if matches!(context.action.as_str(), ACTION_UPDATED | ACTION_DELETED) {
        key.push_str(&format!(":{}", context.occurred_at));
    }
    key
}

pub async fn enqueue_context(db: &Db, context: &NotificationContext) -> Result<usize, String> {
    let conn = db.conn().map_err(|err| err.to_string())?;
    enqueue_context_conn(&conn, context).await
}

async fn enqueue_context_conn(conn: &Connection, context: &NotificationContext) -> Result<usize, String> {
    let subscriptions = list_family_subscriptions(conn, context.family_id).await?;
    let origin_subscription_id = context.origin_device_id.as_deref().and_then(|device_id| {
        subscriptions
            .iter()
            .find(|sub| sub.user_id == context.actor_user_id && sub.device_id == device_id)
            .map(|sub| sub.id)
    });

    let mut inserted = 0;
    for subscription in &subscriptions {
        // child_id 0 is a family-wide notification (for example a backup reminder).
        if context.child_id > 0 && !subscription.wants_child(context.child_id) {
            continue;
        }
        // Restricted caregivers only receive notifications for children they
        // can access, even when their device filter is empty (all children).
        if context.source != SOURCE_TEST
            && context.child_id > 0
            && !db::user_id_can_access_child(
                conn,
                context.family_id,
                subscription.user_id,
                context.child_id,
            )
            .await
            .map_err(|err| err.to_string())?
        {
            continue;
        }
        if !recipient_allowed(subscription, context, origin_subscription_id) {
            continue;
        }

        let delay_minutes = if context.delay_minutes > 0 {
            context.delay_minutes
        } else if matches!(context.source.as_str(), SOURCE_IMPORT | SOURCE_TEST) {
            0
        } else if context.source == SOURCE_REMINDER {
            // For reminders without an explicit delay, default to 0 (immediate)
            0
        } else {
            let Some(rule) = subscription.rule(&context.kind, &context.action) else {
                continue;
            };
            if !rule.enabled {
                continue;
            }
            rule.delay_minutes.clamp(0, 10_080)
        };
        let wanted_at = context.occurred_at + delay_minutes * 60;
        let Some(deliver_at) = quiet_adjust(wanted_at, subscription) else {
            continue;
        };
        let key = dedupe_key(subscription.id, context);
        if insert_delivery(&conn, subscription.id, context, deliver_at, &key).await? {
            inserted += 1;
        }
    }
    Ok(inserted)
}

pub async fn enqueue_for_event(
    db: &Db,
    event: &Event,
    child_name: &str,
    action: &str,
    source: &str,
    origin_device_id: Option<String>,
    occurred_at: i64,
) {
    let context = NotificationContext::for_event(
        event,
        child_name,
        action,
        source,
        origin_device_id,
        occurred_at,
    );
    if let Err(err) = enqueue_context(db, &context).await {
        tracing::warn!(error = %err, kind = %event.kind, action = action, "push enqueue failed");
    }
}

pub async fn cancel_for_event(db: &Db, family_id: i64, event_id: i64, reason: &str) {
    if let Ok(conn) = db.conn() {
        if let Err(err) = cancel_pending_for_event(&conn, family_id, event_id, reason).await {
            tracing::warn!(error = %err, "push cancellation failed");
        }
    }
}

pub async fn enqueue_reminder(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    child_name: &str,
    action: &str,
    message: &str,
    dedupe_seed: &str,
    occurred_at: i64,
    delay_minutes: i64,
) -> Result<usize, String> {
    let context = NotificationContext {
        family_id,
        child_id,
        actor_user_id: 0,
        kind: KIND_REMINDER.to_string(),
        action: action.to_string(),
        source: SOURCE_REMINDER.to_string(),
        origin_device_id: None,
        snapshot: EventSnapshot {
            event_id: None,
            child_id,
            child_name: child_name.to_string(),
            actor_user_id: 0,
            actor_name: String::new(),
            kind: KIND_REMINDER.to_string(),
            started_at: occurred_at,
            label: Some(message.to_string()),
            ..Default::default()
        },
        occurred_at,
        dedupe_seed: Some(dedupe_seed.to_string()),
        delay_minutes,
    };
    enqueue_context_conn(conn, &context).await
}

pub async fn enqueue_daily_recap_for_subscription(
    conn: &Connection,
    subscription: &PushSubscription,
    family_id: i64,
    child_id: i64,
    child_name: &str,
    message: &str,
    local_date: &str,
    occurred_at: i64,
) -> Result<bool, String> {
    if !subscription.enabled || !subscription.daily_recap_enabled {
        return Ok(false);
    }
    if !subscription.wants_child(child_id) {
        return Ok(false);
    }
    if !db::user_id_can_access_child(conn, family_id, subscription.user_id, child_id)
        .await
        .map_err(|err| err.to_string())?
    {
        return Ok(false);
    }
    let context = NotificationContext {
        family_id,
        child_id,
        actor_user_id: 0,
        kind: KIND_REMINDER.to_string(),
        action: ACTION_DAILY_RECAP.to_string(),
        source: SOURCE_REMINDER.to_string(),
        origin_device_id: None,
        snapshot: EventSnapshot {
            event_id: None,
            child_id,
            child_name: child_name.to_string(),
            actor_user_id: 0,
            actor_name: String::new(),
            kind: KIND_REMINDER.to_string(),
            started_at: occurred_at,
            label: Some(message.to_string()),
            url: Some(format!("/reports?date={local_date}")),
            ..Default::default()
        },
        occurred_at,
        dedupe_seed: Some(format!("recap-{child_id}-{local_date}")),
        delay_minutes: 0,
    };
    let Some(deliver_at) = quiet_adjust(occurred_at, subscription) else {
        return Ok(false);
    };
    let key = dedupe_key(subscription.id, &context);
    insert_delivery(conn, subscription.id, &context, deliver_at, &key).await
}

#[allow(clippy::too_many_arguments)]
pub async fn enqueue_weekly_digest_for_subscription(
    conn: &Connection,
    subscription: &PushSubscription,
    family_id: i64,
    child_id: i64,
    child_name: &str,
    message: &str,
    local_date: &str,
    occurred_at: i64,
) -> Result<bool, String> {
    if !subscription.enabled || !subscription.weekly_digest_enabled {
        return Ok(false);
    }
    if !subscription.wants_child(child_id) {
        return Ok(false);
    }
    if !db::user_id_can_access_child(conn, family_id, subscription.user_id, child_id)
        .await
        .map_err(|err| err.to_string())?
    {
        return Ok(false);
    }
    let context = NotificationContext {
        family_id,
        child_id,
        actor_user_id: 0,
        kind: KIND_REMINDER.to_string(),
        action: ACTION_WEEKLY_DIGEST.to_string(),
        source: SOURCE_REMINDER.to_string(),
        origin_device_id: None,
        snapshot: EventSnapshot {
            event_id: None,
            child_id,
            child_name: child_name.to_string(),
            actor_user_id: 0,
            actor_name: String::new(),
            kind: KIND_REMINDER.to_string(),
            started_at: occurred_at,
            label: Some(message.to_string()),
            url: Some("/insights".to_string()),
            ..Default::default()
        },
        occurred_at,
        dedupe_seed: Some(format!("weekly-digest-{child_id}-{local_date}")),
        delay_minutes: 0,
    };
    let Some(deliver_at) = quiet_adjust(occurred_at, subscription) else {
        return Ok(false);
    };
    let key = dedupe_key(subscription.id, &context);
    insert_delivery(conn, subscription.id, &context, deliver_at, &key).await
}

pub async fn enqueue_test(db: &Db, subscription: &PushSubscription) -> Result<i64, String> {
    let now = auth::now_ts();
    let snapshot = EventSnapshot {
        child_id: 0,
        child_name: "OpenBerry".into(),
        actor_user_id: subscription.user_id,
        actor_name: "OpenBerry".into(),
        kind: "test".into(),
        started_at: now,
        ..Default::default()
    };
    let context = NotificationContext {
        family_id: subscription.family_id,
        child_id: 0,
        actor_user_id: subscription.user_id,
        kind: "test".into(),
        action: ACTION_TEST.into(),
        source: SOURCE_TEST.into(),
        origin_device_id: Some(subscription.device_id.clone()),
        snapshot,
        occurred_at: now,
        dedupe_seed: Some(format!("test-{}-{now}", subscription.id)),
        delay_minutes: 0,
    };
    let conn = db.conn().map_err(|err| err.to_string())?;
    let key = dedupe_key(subscription.id, &context);
    insert_delivery(&conn, subscription.id, &context, now, &key).await?;
    let mut rows = conn
        .query(
            "SELECT id FROM push_deliveries WHERE dedupe_key = ?1 LIMIT 1",
            [key.as_str()],
        )
        .await
        .map_err(|err| err.to_string())?;
    rows.next()
        .await
        .map_err(|err| err.to_string())?
        .and_then(|row| row.get::<i64>(0).ok())
        .ok_or_else(|| "test notification delivery not found".to_string())
}

pub async fn delivery_status(
    db: &Db,
    delivery_id: i64,
) -> Result<Option<(String, Option<String>)>, String> {
    let conn = db.conn().map_err(|err| err.to_string())?;
    let mut rows = conn
        .query(
            "SELECT status, last_error FROM push_deliveries WHERE id = ?1 LIMIT 1",
            [delivery_id],
        )
        .await
        .map_err(|err| err.to_string())?;
    match rows.next().await.map_err(|err| err.to_string())? {
        Some(row) => Ok(Some((
            row.get(0).map_err(|err| err.to_string())?,
            row.get(1).map_err(|err| err.to_string())?,
        ))),
        None => Ok(None),
    }
}

pub async fn enqueue_import_summary(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    child_name: &str,
    actor_user_id: i64,
    actor_name: &str,
    count: i64,
    occurred_at: i64,
) {
    let snapshot = EventSnapshot {
        child_id,
        child_name: child_name.to_string(),
        actor_user_id,
        actor_name: actor_name.to_string(),
        kind: "import".into(),
        started_at: occurred_at,
        import_count: Some(count),
        ..Default::default()
    };
    let context = NotificationContext {
        family_id,
        child_id,
        actor_user_id,
        kind: "import".into(),
        action: ACTION_FINISHED.into(),
        source: SOURCE_IMPORT.into(),
        origin_device_id: None,
        snapshot,
        occurred_at,
        dedupe_seed: Some(format!("import-{child_id}-{occurred_at}")),
        delay_minutes: 0,
    };
    if let Err(err) = enqueue_context_conn(conn, &context).await {
        tracing::warn!(error = %err, "push import enqueue failed");
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn first_name(name: &str) -> String {
    name.split_whitespace()
        .next()
        .map(str::to_string)
        .unwrap_or_else(|| i18n::tr("push.caregiver"))
}

fn action_text(
    snapshot: &EventSnapshot,
    action: &str,
    details: bool,
    free_text: bool,
    metric: bool,
) -> String {
    let event = snapshot.as_event();
    let described = domain::describe_event(&event, metric, 0);
    match snapshot.kind.as_str() {
        "sleep" => match action {
            ACTION_STARTED => {
                if details {
                    described.summary
                } else {
                    i18n::tr("push.sleep_started")
                }
            }
            ACTION_FINISHED => {
                if let Some(end) = snapshot.ended_at {
                    i18n::trf(
                        "push.woke_up_slept_duration",
                        &[(
                            "duration",
                            domain::format_duration_short((end - snapshot.started_at).max(0)),
                        )],
                    )
                } else {
                    i18n::tr("push.woke_up")
                }
            }
            _ => {
                if details {
                    described.summary
                } else {
                    i18n::tr("push.sleep_logged")
                }
            }
        },
        "nursing" => {
            if action == ACTION_STARTED {
                i18n::tr("push.nursing_started")
            } else if details {
                described.summary
            } else {
                i18n::tr("push.nursing_logged")
            }
        }
        "bottle" => {
            if details {
                described.summary
            } else {
                i18n::tr("push.bottle_logged")
            }
        }
        "diaper" => {
            if details {
                described.summary
            } else {
                i18n::tr("push.diaper_changed")
            }
        }
        "pumping" => {
            if details {
                described.summary
            } else {
                i18n::tr("push.pumping_logged")
            }
        }
        "solids" => {
            if details && free_text {
                described.summary
            } else {
                i18n::tr("push.meal_logged")
            }
        }
        "growth" => {
            if details {
                described.summary
            } else {
                i18n::tr("push.growth_logged")
            }
        }
        "medicine" => {
            if details && free_text {
                described.summary
            } else {
                i18n::tr("push.medicine_logged")
            }
        }
        "vaccination" => {
            if details && free_text {
                described.summary
            } else {
                i18n::tr("push.vaccination_logged")
            }
        }
        "temperature" => {
            if details {
                described.summary
            } else {
                i18n::tr("push.temperature_logged")
            }
        }
        "milestone" => {
            if details && free_text {
                described.summary
            } else {
                i18n::tr("push.new_milestone")
            }
        }
        "activity" => {
            if details && free_text {
                described.summary
            } else {
                i18n::tr("push.activity_logged")
            }
        }
        _ => {
            if action == ACTION_UPDATED {
                i18n::tr("push.entry_updated")
            } else if action == ACTION_DELETED {
                i18n::tr("push.entry_deleted")
            } else {
                i18n::tr("push.log_updated")
            }
        }
    }
}

pub fn render_notification(
    snapshot: &EventSnapshot,
    action: &str,
    subscription: &PushSubscription,
    recipient_user_id: i64,
    metric: bool,
    now: i64,
) -> (String, String) {
    let title = if subscription.show_child_name && !snapshot.child_name.is_empty() {
        snapshot.child_name.clone()
    } else {
        "OpenBerry".into()
    };

    if action == ACTION_TEST {
        return ("OpenBerry".into(), i18n::tr("push.test_notification_from_openberry"));
    }
    if snapshot.kind == KIND_REMINDER {
        let body = snapshot.label.clone().unwrap_or_else(|| match action {
            ACTION_REMINDER_FEED => i18n::tr("push.time_for_a_feed"),
            ACTION_REMINDER_SLEEP => i18n::tr("push.wake_window_is_open"),
            ACTION_REMINDER_MEDICINE => i18n::tr("push.time_for_medicine"),
            ACTION_REMINDER_BACKUP => i18n::tr("push.time_to_download_a_backup"),
            _ => i18n::tr("push.reminder_from_openberry"),
        });
        return (title, body);
    }
    if snapshot.kind == "import" {
        let count = snapshot.import_count.unwrap_or(0);
        return (
            title,
            i18n::trn("push.imported_count_entry_from_huckleberry", count, ),
        );
    }
    if subscription.detail_level == "minimal" {
        return (title, i18n::tr("push.new_openberry_update"));
    }

    let details = subscription.detail_level == "detailed"
        || (subscription.detail_level == "standard" && subscription.show_details);
    let free_text = details && subscription.show_free_text;
    let mut text = action_text(snapshot, action, details, free_text, metric);

    if matches!(action, ACTION_UPDATED | ACTION_DELETED) && !matches!(snapshot.kind.as_str(), "sleep" | "nursing" | "bottle" | "diaper" | "pumping" | "solids" | "growth" | "medicine" | "vaccination" | "temperature" | "milestone" | "activity") {
        // action_text already handled the generic wording.
    } else if action == ACTION_UPDATED {
        text = i18n::trf("push.updated_text", &[("text", text)]);
    } else if action == ACTION_DELETED {
        text = i18n::trf("push.deleted_text", &[("text", text)]);
    }

    let actor = if subscription.show_actor_name && !snapshot.actor_name.is_empty() {
        if snapshot.actor_user_id == recipient_user_id {
            Some(i18n::tr("push.you"))
        } else {
            Some(first_name(&snapshot.actor_name))
        }
    } else {
        None
    };
    let mut body = match actor {
        Some(actor) => i18n::trf(
            "push.actor_text",
            &[("actor", actor), ("text", capitalize(&text))],
        ),
        None => capitalize(&text),
    };
    let reference = if action == ACTION_FINISHED {
        snapshot.ended_at.unwrap_or(snapshot.started_at)
    } else {
        snapshot.started_at
    };
    if subscription.time_style == "clock" {
        let event_at = Event {
            started_at: reference,
            ..snapshot.as_event()
        };
        body.push_str(&i18n::trf(
            "push.when",
            &[
                ("when", domain::when_label(&event_at, subscription.tz_offset_minutes, now)),
            ],
        ));
    } else {
        body.push_str(&i18n::trf(
            "push.when",
            &[("when", domain::time_ago(reference, now))],
        ));
    }
    (title, body)
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------
// Sending
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum SendOutcome {
    Sent,
    Gone(String),
    Retryable(String, Option<Duration>),
    Fatal(String),
}

async fn send_push(
    config: &PushConfig,
    subscription: &PushSubscription,
    payload: &[u8],
    delivery_id: i64,
) -> SendOutcome {
    let web_subscription = webpush::Subscription {
        endpoint: subscription.endpoint.clone(),
        keys: webpush::Keys {
            p256dh: subscription.p256dh.clone(),
            auth: subscription.auth_secret.clone(),
        },
    };
    let request = match config
        .client
        .clone()
        .with_ttl(Duration::from_secs(3600))
        .with_urgency(webpush::Urgency::High)
        .with_topic(format!("o{delivery_id}"))
        .request(&web_subscription, payload)
    {
        Ok(request) => request,
        Err(err) => {
            return if err.is_permanent() {
                SendOutcome::Gone(format!("build push: {err}"))
            } else {
                SendOutcome::Fatal(format!("build push: {err}"))
            }
        }
    };
    let request = match reqwest::Request::try_from(request) {
        Ok(request) => request,
        Err(err) => return SendOutcome::Fatal(format!("build http request: {}", err.without_url())),
    };
    let response = match config.http.execute(request).await {
        Ok(response) => response,
        Err(err) => {
            return SendOutcome::Retryable(format!("http: {}", err.without_url()), None);
        }
    };
    let status = response.status();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let body = response.bytes().await.unwrap_or_default();
    match webpush::check_response(status, &body) {
        Ok(()) => SendOutcome::Sent,
        Err(err) if err.is_permanent() => SendOutcome::Gone(format!("http {}: {err}", status.as_u16())),
        Err(err) => match status.as_u16() {
            429 => SendOutcome::Retryable(err.to_string(), retry_after),
            500..=599 => SendOutcome::Retryable(err.to_string(), retry_after),
            _ => SendOutcome::Fatal(err.to_string()),
        },
    }
}

fn truncate(text: &str, max: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= max {
        one_line
    } else {
        one_line.chars().take(max).collect()
    }
}

async fn process_delivery(
    db: &Db,
    config: &PushConfig,
    delivery: &PushDelivery,
) -> Result<(), String> {
    let now = auth::now_ts();
    let conn = db.conn().map_err(|err| err.to_string())?;
    let Some(subscription) = get_subscription_by_id(&conn, delivery.subscription_id).await? else {
        tracing::info!(delivery_id = delivery.id, subscription_id = delivery.subscription_id, reason = "subscription missing", "push delivery dropped");
        return finish_delivery_failed(&conn, delivery.id, delivery.attempts, "dropped", "subscription missing").await;
    };
    if subscription.family_id != delivery.family_id {
        tracing::info!(delivery_id = delivery.id, subscription_id = subscription.id, reason = "family changed", "push delivery dropped");
        return finish_delivery_failed(&conn, delivery.id, delivery.attempts, "dropped", "family changed").await;
    }
    if !subscription.enabled {
        tracing::info!(delivery_id = delivery.id, subscription_id = subscription.id, reason = "subscription paused", "push delivery dropped");
        return finish_delivery_failed(&conn, delivery.id, delivery.attempts, "dropped", "subscription paused").await;
    }
    if delivery.child_id > 0
        && !subscription.wants_child(delivery.child_id)
        && delivery.action != ACTION_TEST
    {
        tracing::info!(delivery_id = delivery.id, subscription_id = subscription.id, reason = "child muted", "push delivery dropped");
        return finish_delivery_failed(&conn, delivery.id, delivery.attempts, "dropped", "child muted").await;
    }
    if delivery.action != ACTION_TEST && delivery.source != SOURCE_IMPORT && delivery.source != SOURCE_REMINDER {
        let Some(rule) = subscription.rule(&delivery.kind, &delivery.action) else {
            tracing::info!(delivery_id = delivery.id, subscription_id = subscription.id, reason = "rule missing", "push delivery dropped");
            return finish_delivery_failed(&conn, delivery.id, delivery.attempts, "dropped", "rule missing").await;
        };
        if !rule.enabled {
            tracing::info!(delivery_id = delivery.id, subscription_id = subscription.id, reason = "rule disabled", "push delivery dropped");
            return finish_delivery_failed(&conn, delivery.id, delivery.attempts, "dropped", "rule disabled").await;
        }
    }
    match quiet_adjust(now, &subscription) {
        None => {
            tracing::info!(delivery_id = delivery.id, subscription_id = subscription.id, reason = "quiet hours", "push delivery dropped");
            return finish_delivery_failed(&conn, delivery.id, delivery.attempts, "dropped", "quiet hours").await;
        }
        Some(adjusted) if adjusted > now => {
            tracing::info!(delivery_id = delivery.id, subscription_id = subscription.id, until = adjusted, reason = "quiet hours", "push delivery deferred");
            return reschedule_delivery(&conn, delivery.id, adjusted, adjusted, delivery.attempts, "quiet hours").await;
        }
        _ => {}
    }

    let metric = match auth::load_user_by_id_conn(&conn, subscription.user_id).await {
        Ok(Some(user)) => user.is_metric(),
        _ => false,
    };
    let badge_count = match subscription.badge_mode.as_str() {
        "off" => None,
        "one" => Some(1),
        _ => Some(subscription.badge_count + 1),
    };
    let (title, body) = render_notification(
        &delivery.snapshot,
        &delivery.action,
        &subscription,
        subscription.user_id,
        metric,
        now,
    );
    let url = delivery
        .snapshot
        .url
        .clone()
        .unwrap_or_else(|| "/app".to_string());
    let payload = serde_json::json!({
        "title": title,
        "body": body,
        "tag": format!("openberry-{}-{}-{}", delivery.child_id, delivery.kind, delivery.action),
        "renotify": true,
        "badge_count": badge_count,
        "url": url,
        "data": {
            "url": url,
            "child_id": delivery.child_id,
            "event_id": delivery.event_id,
            "kind": delivery.kind,
            "action": delivery.action
        }
    });
    let payload_bytes = serde_json::to_vec(&payload).map_err(|err| err.to_string())?;

    match send_push(config, &subscription, &payload_bytes, delivery.id).await {
        SendOutcome::Sent => {
            mark_delivery_sent(&conn, delivery.id, now).await?;
            if subscription.badge_mode == "count" {
                increment_badge(&conn, subscription.id).await?;
            }
            tracing::info!(
                delivery_id = delivery.id,
                subscription_id = subscription.id,
                kind = %delivery.kind,
                action = %delivery.action,
                source = %delivery.source,
                "push delivery sent"
            );
            Ok(())
        }
        SendOutcome::Gone(message) => {
            tracing::warn!(
                delivery_id = delivery.id,
                subscription_id = subscription.id,
                kind = %delivery.kind,
                action = %delivery.action,
                error = %message,
                "push subscription gone; removing device"
            );
            delete_subscription(&conn, subscription.id).await?;
            Ok(())
        }
        SendOutcome::Fatal(message) => {
            tracing::warn!(
                delivery_id = delivery.id,
                subscription_id = subscription.id,
                kind = %delivery.kind,
                action = %delivery.action,
                error = %message,
                "push delivery failed permanently"
            );
            finish_delivery_failed(&conn, delivery.id, delivery.attempts + 1, "failed", &message).await
        }
        SendOutcome::Retryable(message, retry_after) => {
            let attempts = delivery.attempts + 1;
            if attempts >= 5 {
                tracing::warn!(
                    delivery_id = delivery.id,
                    subscription_id = subscription.id,
                    kind = %delivery.kind,
                    action = %delivery.action,
                    attempts,
                    error = %message,
                    "push delivery failed after max attempts"
                );
                finish_delivery_failed(&conn, delivery.id, attempts, "failed", &message).await
            } else {
                let backoff = retry_after.unwrap_or_else(|| {
                    Duration::from_secs(match attempts {
                        1 => 30,
                        2 => 120,
                        3 => 600,
                        _ => 1800,
                    })
                });
                let next = now + backoff.as_secs() as i64;
                tracing::warn!(
                    delivery_id = delivery.id,
                    subscription_id = subscription.id,
                    kind = %delivery.kind,
                    action = %delivery.action,
                    attempts,
                    retry_in_secs = next - now,
                    error = %message,
                    "push delivery retry scheduled"
                );
                reschedule_delivery(&conn, delivery.id, delivery.deliver_at, next, attempts, &message).await
            }
        }
    }
}

async fn run_worker_once(db: &Db, config: &PushConfig) -> Result<bool, String> {
    let conn = db.conn().map_err(|err| err.to_string())?;
    let deliveries = claim_due_deliveries(&conn, auth::now_ts(), 20).await?;
    if deliveries.is_empty() {
        return Ok(false);
    }
    for delivery in &deliveries {
        if let Err(err) = process_delivery(db, config, delivery).await {
            tracing::warn!(error = %err, delivery_id = delivery.id, "push delivery failed");
            if let Ok(conn) = db.conn() {
                let _ = reschedule_delivery(
                    &conn,
                    delivery.id,
                    delivery.deliver_at,
                    auth::now_ts() + 60,
                    delivery.attempts + 1,
                    &truncate(&err, 300),
                )
                .await;
            }
        }
    }
    Ok(true)
}

pub async fn flush_due_now(db: &Db, config: &PushConfig) -> Result<(), String> {
    for _ in 0..10 {
        if !run_worker_once(db, config).await? {
            break;
        }
    }
    Ok(())
}

fn build_daily_recap_message(
    tracking: &domain::TrackingFlags,
    events: &[db::Event],
    day_start: i64,
    day_end: i64,
    now: i64,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if tracking.sleep {
        let sleep_secs = domain::sleep_secs_in_range(events, day_start, day_end, now);
        let sleep_count = events
            .iter()
            .filter(|e| {
                if e.kind != "sleep" {
                    return false;
                }
                let end = e.ended_at.unwrap_or(now).min(day_end);
                let start = e.started_at.max(day_start);
                end > start
            })
            .count();
        if sleep_count > 0 {
            parts.push(i18n::trf(
                "reminders.recap_sleep",
                &[
                    ("duration", domain::format_duration_short(sleep_secs)),
                    ("count", sleep_count.to_string()),
                ],
            ));
        }
    }
    if tracking.feeds {
        let feed_count = events
            .iter()
            .filter(|e| {
                (e.kind == "bottle" || e.kind == "nursing")
                    && e.started_at >= day_start
                    && e.started_at < day_end
            })
            .count();
        if feed_count > 0 {
            parts.push(i18n::trf(
                "reminders.recap_feeds",
                &[("count", feed_count.to_string())],
            ));
        }
    }
    if tracking.diaper {
        let diaper_count = events
            .iter()
            .filter(|e| {
                e.kind == "diaper" && e.started_at >= day_start && e.started_at < day_end
            })
            .count();
        if diaper_count > 0 {
            parts.push(i18n::trf(
                "reminders.recap_diapers",
                &[("count", diaper_count.to_string())],
            ));
        }
    }
    if tracking.pumping {
        let pumping_count = events
            .iter()
            .filter(|e| {
                e.kind == "pumping" && e.started_at >= day_start && e.started_at < day_end
            })
            .count();
        if pumping_count > 0 {
            parts.push(i18n::trf(
                "reminders.recap_pumping",
                &[("count", pumping_count.to_string())],
            ));
        }
    }
    if tracking.solids {
        let solids_count = events
            .iter()
            .filter(|e| {
                e.kind == "solids" && e.started_at >= day_start && e.started_at < day_end
            })
            .count();
        if solids_count > 0 {
            parts.push(i18n::trf(
                "reminders.recap_solids",
                &[("count", solids_count.to_string())],
            ));
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    i18n::trf(
        "reminders.daily_recap_body",
        &[(
            "summary",
            parts.join(&i18n::tr("common.separator_comma_space")),
        )],
    )
}

pub async fn check_due_daily_recaps(db: &Db, now: i64) -> Result<usize, String> {
    let conn = db.conn().map_err(|err| err.to_string())?;
    let sql = format!(
        "{SUBSCRIPTION_SELECT} WHERE daily_recap_enabled = 1 AND enabled = 1 ORDER BY family_id, id"
    );
    let mut rows = conn.query(&sql, ()).await.map_err(|err| err.to_string())?;
    let mut subscriptions = Vec::new();
    while let Some(row) = rows.next().await.map_err(|err| err.to_string())? {
        subscriptions.push(subscription_from_row(&row).map_err(|err| err.to_string())?);
    }
    drop(rows);

    let mut enqueued = 0;
    for subscription in subscriptions {
        let offset = subscription.tz_offset_minutes;
        let local = domain::local_dt(now, offset);
        let local_minutes = local.format("%H").to_string().parse::<i64>().unwrap_or(0) * 60
            + local.format("%M").to_string().parse::<i64>().unwrap_or(0);
        let target_minutes = subscription.daily_recap_time_minutes.clamp(0, 23 * 60 + 59);
        if local_minutes < target_minutes {
            continue;
        }

        let day_start_hour = db::get_family_day_start_hour(&conn, subscription.family_id)
            .await
            .map_err(|err| err.to_string())?;
        let day = domain::logical_local_date(now, offset, day_start_hour);
        let (day_start, day_end) = domain::day_bounds_with_start(day, offset, day_start_hour);
        let local_date = day.format("%Y-%m-%d").to_string();

        let tracked = db::get_family_tracked_kinds(&conn, subscription.family_id)
            .await
            .map_err(|err| err.to_string())?;
        let tracking = domain::TrackingFlags::from_kinds(&tracked);

        let children = db::list_children(&conn, subscription.family_id)
            .await
            .map_err(|err| err.to_string())?;
        for child in children {
            if !subscription.wants_child(child.id) {
                continue;
            }
            let events = db::list_events_overlapping_day(
                &conn,
                subscription.family_id,
                child.id,
                day_start,
                day_end,
                now,
            )
            .await
            .map_err(|err| err.to_string())?;
            let day_events = domain::events_for_day(&events, day_start, day_end, now);
            if day_events.is_empty() {
                continue;
            }
            let message = build_daily_recap_message(&tracking, &events, day_start, day_end, now);
            if message.is_empty() {
                continue;
            }
            match enqueue_daily_recap_for_subscription(
                &conn,
                &subscription,
                subscription.family_id,
                child.id,
                &child.name,
                &message,
                &local_date,
                now,
            )
            .await
            {
                Ok(true) => enqueued += 1,
                Ok(false) => {}
                Err(err) => {
                    tracing::warn!(error = %err, child = child.id, "daily recap enqueue failed")
                }
            }
        }
    }
    Ok(enqueued)
}

/// Summary text for a child's last 7 days. Only tracked categories with data
/// are included, and an empty string means there is nothing worth sending.
fn build_weekly_digest_message(
    tracking: &domain::TrackingFlags,
    events: &[db::Event],
    start_date: chrono::NaiveDate,
    week_start: i64,
    week_end: i64,
    offset: i32,
    now: i64,
    day_start_hour: u32,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if tracking.sleep {
        let sleep_secs =
            domain::sleep_total_secs_for_week(events, start_date, offset, now, day_start_hour);
        if sleep_secs > 0 {
            parts.push(i18n::trf(
                "reminders.digest_sleep",
                &[
                    ("duration", domain::format_duration_short(sleep_secs)),
                    ("avg", domain::format_duration_short(sleep_secs / 7)),
                ],
            ));
        }
    }
    if tracking.feeds {
        let count = events
            .iter()
            .filter(|event| {
                (event.kind == "bottle" || event.kind == "nursing")
                    && event.started_at >= week_start
                    && event.started_at < week_end
            })
            .count();
        if count > 0 {
            parts.push(i18n::trnf("reminders.digest_feeds", count as i64, &[]));
        }
    }
    if tracking.diaper {
        let count = events
            .iter()
            .filter(|event| {
                event.kind == "diaper"
                    && event.started_at >= week_start
                    && event.started_at < week_end
            })
            .count();
        if count > 0 {
            parts.push(i18n::trnf("reminders.digest_diapers", count as i64, &[]));
        }
    }
    if tracking.milestone {
        let count = events
            .iter()
            .filter(|event| {
                event.kind == "milestone"
                    && event.started_at >= week_start
                    && event.started_at < week_end
            })
            .count();
        if count > 0 {
            parts.push(i18n::trnf("reminders.digest_milestones", count as i64, &[]));
        }
    }
    if tracking.growth {
        let count = events
            .iter()
            .filter(|event| {
                event.kind == "growth"
                    && event.started_at >= week_start
                    && event.started_at < week_end
            })
            .count();
        if count > 0 {
            parts.push(i18n::trnf("reminders.digest_growth", count as i64, &[]));
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    i18n::trf(
        "reminders.weekly_digest_body",
        &[(
            "summary",
            parts.join(&i18n::tr("common.separator_comma_space")),
        )],
    )
}

pub async fn check_due_weekly_digests(db: &Db, now: i64) -> Result<usize, String> {
    let conn = db.conn().map_err(|err| err.to_string())?;
    let sql = format!(
        "{SUBSCRIPTION_SELECT} WHERE weekly_digest_enabled = 1 AND enabled = 1 ORDER BY family_id, id"
    );
    let mut rows = conn.query(&sql, ()).await.map_err(|err| err.to_string())?;
    let mut subscriptions = Vec::new();
    while let Some(row) = rows.next().await.map_err(|err| err.to_string())? {
        subscriptions.push(subscription_from_row(&row).map_err(|err| err.to_string())?);
    }
    drop(rows);

    let mut enqueued = 0;
    for subscription in subscriptions {
        let offset = subscription.tz_offset_minutes;
        let local = domain::local_dt(now, offset);
        let weekday = {
            use chrono::Datelike;
            local.weekday().num_days_from_sunday() as i64
        };
        if weekday != subscription.weekly_digest_day.clamp(0, 6) {
            continue;
        }
        let local_minutes = local.format("%H").to_string().parse::<i64>().unwrap_or(0) * 60
            + local.format("%M").to_string().parse::<i64>().unwrap_or(0);
        let target_minutes = subscription
            .weekly_digest_time_minutes
            .clamp(0, 23 * 60 + 59);
        if local_minutes < target_minutes {
            continue;
        }

        let day_start_hour = db::get_family_day_start_hour(&conn, subscription.family_id)
            .await
            .map_err(|err| err.to_string())?;
        let today = domain::logical_local_date(now, offset, day_start_hour);
        let start_date = today - chrono::Duration::days(6);
        let (week_start, _) = domain::day_bounds_with_start(start_date, offset, day_start_hour);
        let (_, week_end) = domain::day_bounds_with_start(today, offset, day_start_hour);
        let local_date = today.format("%Y-%m-%d").to_string();

        let tracked = db::get_family_tracked_kinds(&conn, subscription.family_id)
            .await
            .map_err(|err| err.to_string())?;
        let tracking = domain::TrackingFlags::from_kinds(&tracked);

        let children = db::list_children(&conn, subscription.family_id)
            .await
            .map_err(|err| err.to_string())?;
        for child in children {
            if !subscription.wants_child(child.id) {
                continue;
            }
            if !db::user_id_can_access_child(
                &conn,
                subscription.family_id,
                subscription.user_id,
                child.id,
            )
            .await
            .unwrap_or(false)
            {
                continue;
            }
            let events = db::events_in_range(
                &conn,
                subscription.family_id,
                child.id,
                week_start - 14 * 86400,
                week_end + 60,
            )
            .await
            .map_err(|err| err.to_string())?;
            let message = build_weekly_digest_message(
                &tracking,
                &events,
                start_date,
                week_start,
                week_end,
                offset,
                now,
                day_start_hour,
            );
            if message.is_empty() {
                continue;
            }
            match enqueue_weekly_digest_for_subscription(
                &conn,
                &subscription,
                subscription.family_id,
                child.id,
                &child.name,
                &message,
                &local_date,
                now,
            )
            .await
            {
                Ok(true) => enqueued += 1,
                Ok(false) => {}
                Err(err) => {
                    tracing::warn!(error = %err, child = child.id, "weekly digest enqueue failed")
                }
            }
        }
    }
    Ok(enqueued)
}

pub fn spawn_worker(db: Db, config: Arc<PushConfig>) {
    tokio::spawn(async move {
        if let Ok(conn) = db.conn() {
            let _ = conn
                .execute(
                    "UPDATE push_deliveries SET status = 'pending' WHERE status = 'sending'",
                    (),
                )
                .await;
        }
        let mut last_recap_check = 0i64;
        loop {
            let now = auth::now_ts();
            if now - last_recap_check >= 60 {
                last_recap_check = now;
                if let Err(err) = check_due_daily_recaps(&db, now).await {
                    tracing::warn!(error = %err, "daily recap check failed");
                }
                if let Err(err) = check_due_weekly_digests(&db, now).await {
                    tracing::warn!(error = %err, "weekly digest check failed");
                }
            }
            match run_worker_once(&db, &config).await {
                Ok(false) => tokio::time::sleep(Duration::from_secs(1)).await,
                Ok(true) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "push worker pass failed");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    });
}

pub fn default_subscription_view() -> PushSubscription {
    PushSubscription {
        id: 0,
        user_id: 0,
        family_id: 0,
        device_id: String::new(),
        endpoint: String::new(),
        p256dh: String::new(),
        auth_secret: String::new(),
        label: i18n::tr("push.this_device"),
        enabled: true,
        notify_others: true,
        notify_self_other_devices: false,
        notify_origin_device: false,
        notify_external_self: true,
        notify_import_summary: false,
        child_ids: Vec::new(),
        detail_level: "standard".into(),
        show_child_name: true,
        show_actor_name: true,
        show_details: true,
        show_free_text: false,
        time_style: "clock".into(),
        badge_mode: "count".into(),
        badge_count: 0,
        quiet_start_minutes: None,
        quiet_end_minutes: None,
        quiet_mode: "defer".into(),
        tz_offset_minutes: 0,
        daily_recap_enabled: false,
        daily_recap_time_minutes: 19 * 60,
        weekly_digest_enabled: false,
        weekly_digest_day: 1,
        weekly_digest_time_minutes: 9 * 60,
        created_at: 0,
        last_seen_at: 0,
        rules: default_rules(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subscription() -> PushSubscription {
        let mut sub = default_subscription_view();
        sub.id = 7;
        sub.user_id = 10;
        sub
    }

    fn context(actor: i64, source: &str) -> NotificationContext {
        let mut snapshot = EventSnapshot::default();
        snapshot.child_id = 3;
        snapshot.kind = "bottle".into();
        snapshot.started_at = 1_700_000_000;
        snapshot.amount_ml = Some(180);
        NotificationContext {
            family_id: 1,
            child_id: 3,
            actor_user_id: actor,
            kind: "bottle".into(),
            action: ACTION_CREATED.into(),
            source: source.into(),
            origin_device_id: Some("phone".into()),
            snapshot,
            occurred_at: 1_700_000_000,
            dedupe_seed: None,
            delay_minutes: 0,
        }
    }

    #[test]
    fn recipient_matrix_covers_partner_self_origin_and_external() {
        let mut sub = subscription();
        assert!(recipient_allowed(&sub, &context(11, SOURCE_WEB), Some(99)));
        assert!(!recipient_allowed(&sub, &context(10, SOURCE_WEB), Some(99)));
        assert!(!recipient_allowed(&sub, &context(10, SOURCE_WEB), Some(7)));
        sub.notify_origin_device = true;
        assert!(recipient_allowed(&sub, &context(10, SOURCE_WEB), Some(7)));
        sub.notify_origin_device = false;
        sub.notify_self_other_devices = true;
        assert!(recipient_allowed(&sub, &context(10, SOURCE_WEB), Some(99)));
        sub.notify_self_other_devices = false;
        assert!(recipient_allowed(&sub, &context(10, SOURCE_MCP), None));
        sub.notify_external_self = false;
        assert!(!recipient_allowed(&sub, &context(10, SOURCE_MCP), None));
    }

    #[tokio::test]
    async fn cancel_pending_for_kind_only_cancels_matching_kind() {
        let path = format!(
            "file:/tmp/openberry-push-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = crate::db::Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;
        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            libsql::params![crate::db::DEFAULT_TRACKED_KINDS, now],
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
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, child_ids, created_at, last_seen_at) VALUES (1, 1, 1, 'dev', 'https://example.test/sub', 'p', 'a', '', ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        for (id, kind, key) in [(1i64, "bottle", "k1"), (2i64, "sleep", "k2")] {
            conn.execute(
                "INSERT INTO push_deliveries (id, subscription_id, family_id, user_id, child_id, event_id, kind, action, source, snapshot_json, dedupe_key, deliver_at, next_attempt_at, status, attempts, created_at) VALUES (?1, 1, 1, 1, 1, ?1, ?2, 'created', 'web', '{}', ?3, ?4, ?4, 'pending', 0, ?4)",
                libsql::params![id, kind, key, now],
            )
            .await
            .unwrap();
        }

        cancel_pending_for_kind(&conn, 1, "bottle", "tracker disabled")
            .await
            .unwrap();

        let mut rows = conn
            .query("SELECT status FROM push_deliveries WHERE id = 1", ())
            .await
            .unwrap();
        let status: String = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(status, "cancelled");

        let mut rows = conn
            .query("SELECT status FROM push_deliveries WHERE id = 2", ())
            .await
            .unwrap();
        let status: String = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(status, "pending");
    }

    #[test]
    fn quiet_hours_defer_and_drop() {
        let mut sub = subscription();
        sub.quiet_start_minutes = Some(22 * 60);
        sub.quiet_end_minutes = Some(7 * 60);
        sub.quiet_mode = "defer".into();
        // 2023-11-14T22:22:20Z in UTC; with offset 0 this is in quiet hours.
        let adjusted = quiet_adjust(1_700_000_540, &sub).expect("deferred");
        assert_eq!(adjusted - 1_700_000_540, 8 * 3600 + 37 * 60 + 40);
        sub.quiet_mode = "drop".into();
        assert_eq!(quiet_adjust(1_700_000_540, &sub), None);
    }

    #[test]
    fn renderer_honours_detail_and_free_text() {
        let mut sub = subscription();
        sub.detail_level = "standard".into();
        sub.show_details = true;
        let mut snapshot = EventSnapshot::default();
        snapshot.child_id = 1;
        snapshot.child_name = "Ava".into();
        snapshot.actor_user_id = 99;
        snapshot.actor_name = "Sam Carter".into();
        snapshot.kind = "medicine".into();
        snapshot.started_at = 1_700_000_000;
        snapshot.label = Some("Vitamin D".into());
        snapshot.dose = Some("1 drop".into());
        let (title, body) = render_notification(&snapshot, ACTION_CREATED, &sub, 10, false, 1_700_000_060);
        assert_eq!(title, "Ava");
        assert!(body.contains("Sam"));
        assert!(body.contains("Medicine logged"));
        assert!(!body.contains("Vitamin D"));
        sub.show_free_text = true;
        let (_, body) = render_notification(&snapshot, ACTION_CREATED, &sub, 10, false, 1_700_000_060);
        assert!(body.contains("Vitamin D"));
        assert_eq!(body.matches("1 drop").count(), 1, "{body}");
        sub.detail_level = "minimal".into();
        let (_, body) = render_notification(&snapshot, ACTION_CREATED, &sub, 10, false, 1_700_000_060);
        assert_eq!(body, "New OpenBerry update");
    }

    #[test]
    fn reminder_renderer_uses_message_and_ignores_detail_privacy() {
        let mut sub = subscription();
        sub.detail_level = "minimal".into();
        sub.show_child_name = true;
        let snapshot = EventSnapshot {
            child_name: "Ava".into(),
            kind: KIND_REMINDER.into(),
            label: Some("It's been 3h since the last feed.".into()),
            ..Default::default()
        };
        let (title, body) =
            render_notification(&snapshot, ACTION_REMINDER_FEED, &sub, 10, false, 1_700_000_000);
        assert_eq!(title, "Ava");
        assert_eq!(body, "It's been 3h since the last feed.");
    }

    #[test]
    fn finished_notification_clock_time_uses_end_time() {
        let mut sub = subscription();
        sub.time_style = "clock".into();
        sub.tz_offset_minutes = 0;
        let mut snapshot = EventSnapshot::default();
        snapshot.child_id = 1;
        snapshot.child_name = "Ava".into();
        snapshot.actor_user_id = 10;
        snapshot.kind = "sleep".into();
        // 22:13:20 UTC start, 23:20:00 UTC end.
        snapshot.started_at = 1_700_000_000;
        snapshot.ended_at = Some(1_700_004_000);
        let (_, body) = render_notification(
            &snapshot,
            ACTION_FINISHED,
            &sub,
            10,
            false,
            1_700_004_060,
        );
        assert!(body.contains("11:20 PM"), "{body}");
        assert!(!body.contains("10:13 PM"), "{body}");
    }

    #[test]
    fn updated_dedupe_includes_occurred_at() {
        let mut ctx = context(11, SOURCE_WEB);
        ctx.action = ACTION_UPDATED.into();
        ctx.snapshot.event_id = Some(42);
        let first = dedupe_key(7, &ctx);
        ctx.occurred_at += 60;
        let second = dedupe_key(7, &ctx);
        assert_ne!(first, second);
    }

    #[test]
    fn default_rules_cover_all_kinds_and_actions() {
        let rules = default_rules();
        assert_eq!(rules.len(), rule_kinds().len() * RULE_ACTIONS.len());
        assert!(rules.iter().any(|rule| rule.kind == "sleep" && rule.action == ACTION_STARTED && rule.enabled));
        assert!(rules.iter().any(|rule| rule.kind == "diaper" && rule.action == ACTION_CREATED && !rule.enabled));
    }

    #[tokio::test]
    async fn daily_recap_sends_once_per_child_day_and_skips_before_time() {
        let path = format!(
            "file:/tmp/openberry-push-test-{}-{}-recap.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = crate::db::Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        // 2023-11-14T22:13:20Z: after the 19:00 recap time.
        let now = 1_700_000_000i64;
        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            libsql::params![crate::db::DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        for (id, name) in [(10i64, "Ava"), (11i64, "Bo")] {
            conn.execute(
                "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (?1, 1, ?2, '2025-01-01', ?3)",
                libsql::params![id, name, now],
            )
            .await
            .unwrap();
        }
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, amount_ml, created_by, created_at) VALUES (1, 10, 'bottle', ?1, 120, 1, ?1)",
            [now - 3600],
        )
        .await
        .unwrap();
        // Device 1: recap due at 19:00. Device 2: recap at 23:59 (not due yet).
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, child_ids, daily_recap_enabled, daily_recap_time_minutes, created_at, last_seen_at) VALUES (1, 1, 1, 'dev1', 'https://example.test/sub1', 'p', 'a', '', 1, 1140, ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, child_ids, daily_recap_enabled, daily_recap_time_minutes, created_at, last_seen_at) VALUES (2, 1, 1, 'dev2', 'https://example.test/sub2', 'p', 'a', '', 1, 1439, ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        // Restricted caregiver (access only to child 11, which has no logs).
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, role, created_at) VALUES (2, 1, 'R', 'r@example.com', 'x', 'editor', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO child_access (family_id, user_id, child_id, created_at) VALUES (1, 2, 11, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, child_ids, daily_recap_enabled, daily_recap_time_minutes, created_at, last_seen_at) VALUES (3, 2, 1, 'dev3', 'https://example.test/sub3', 'p', 'a', '', 1, 1140, ?1, ?1)",
            [now],
        )
        .await
        .unwrap();

        let first = check_due_daily_recaps(&db, now).await.unwrap();
        assert_eq!(first, 1, "only the due device for the child with logs gets a recap");
        let second = check_due_daily_recaps(&db, now + 60).await.unwrap();
        assert_eq!(second, 0, "dedupe prevents repeats for the same child and day");

        let mut rows = conn
            .query(
                "SELECT subscription_id, child_id, action, snapshot_json FROM push_deliveries WHERE action = ?1",
                [ACTION_DAILY_RECAP],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().expect("recap delivery");
        assert_eq!(row.get::<i64>(0).unwrap(), 1);
        assert_eq!(row.get::<i64>(1).unwrap(), 10);
        let snapshot: String = row.get(3).unwrap();
        assert!(snapshot.contains("Today:"), "{snapshot}");
        assert!(snapshot.contains("/reports?date="), "{snapshot}");
        assert!(rows.next().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn weekly_digest_sends_once_on_configured_day_and_respects_access() {
        let path = format!(
            "file:/tmp/openberry-push-digest-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        // Monday 2027-01-04 09:00 UTC.
        let now = 1_799_053_200i64;
        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'c1', 'imperial', 'sleep,nursing,bottle,diaper,growth,milestone', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, role, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', 'owner', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, role, created_at) VALUES (2, 1, 'R', 'r@example.com', 'x', 'editor', ?1)",
            [now],
        )
        .await
        .unwrap();
        for (id, name) in [(10, "Berry"), (11, "Empty")] {
            conn.execute(
                "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (?1, 1, ?2, '2025-01-01', ?3)",
                libsql::params![id, name, now],
            )
            .await
            .unwrap();
        }
        conn.execute(
            "INSERT INTO child_access (family_id, user_id, child_id, created_at) VALUES (1, 2, 11, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, ended_at, created_by, created_at) VALUES (1, 10, 'sleep', ?1, ?2, 1, ?3)",
            libsql::params![now - 3 * 3600, now - 2 * 3600, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, amount_ml, created_by, created_at) VALUES (1, 10, 'bottle', ?1, 120, 1, ?1)",
            [now - 3600],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, created_by, created_at) VALUES (1, 10, 'growth', ?1, 1, ?1)",
            [now - 1800],
        )
        .await
        .unwrap();
        // Device 1 is due Monday 09:00. Device 2 is Tuesday. Device 3 is later
        // on Monday. Device 4 belongs to a caregiver who cannot access child 10.
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, weekly_digest_enabled, weekly_digest_day, weekly_digest_time_minutes, created_at, last_seen_at) VALUES (1, 1, 1, 'dev1', 'https://example.test/sub1', 'p', 'a', 1, 1, 540, ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, weekly_digest_enabled, weekly_digest_day, weekly_digest_time_minutes, created_at, last_seen_at) VALUES (2, 1, 1, 'dev2', 'https://example.test/sub2', 'p', 'a', 1, 2, 540, ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, weekly_digest_enabled, weekly_digest_day, weekly_digest_time_minutes, created_at, last_seen_at) VALUES (3, 1, 1, 'dev3', 'https://example.test/sub3', 'p', 'a', 1, 1, 600, ?1, ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO push_subscriptions (id, user_id, family_id, device_id, endpoint, p256dh, auth_secret, weekly_digest_enabled, weekly_digest_day, weekly_digest_time_minutes, created_at, last_seen_at) VALUES (4, 2, 1, 'dev4', 'https://example.test/sub4', 'p', 'a', 1, 1, 540, ?1, ?1)",
            [now],
        )
        .await
        .unwrap();

        let first = check_due_weekly_digests(&db, now).await.unwrap();
        assert_eq!(first, 1, "only the due device gets a digest");
        let second = check_due_weekly_digests(&db, now + 60).await.unwrap();
        assert_eq!(second, 0, "dedupe prevents repeats for the same child and day");

        let mut rows = conn
            .query(
                "SELECT subscription_id, child_id, snapshot_json FROM push_deliveries WHERE action = ?1",
                [ACTION_WEEKLY_DIGEST],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().expect("weekly digest delivery");
        assert_eq!(row.get::<i64>(0).unwrap(), 1);
        assert_eq!(row.get::<i64>(1).unwrap(), 10);
        let snapshot: String = row.get(2).unwrap();
        assert!(snapshot.contains("This week:"), "{snapshot}");
        assert!(snapshot.contains("1 feed"), "{snapshot}");
        assert!(snapshot.contains("1 growth measurement"), "{snapshot}");
        assert!(snapshot.contains("/insights"), "{snapshot}");
        assert!(rows.next().await.unwrap().is_none());

        // Next Monday sends again when there is activity in that week.
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, amount_ml, created_by, created_at) VALUES (1, 10, 'bottle', ?1, 120, 1, ?1)",
            [now + 7 * 86400 - 3600],
        )
        .await
        .unwrap();
        assert_eq!(
            check_due_weekly_digests(&db, now + 7 * 86400).await.unwrap(),
            1
        );
    }
}
