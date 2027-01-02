use axum::{
    extract::{Extension, Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};

use super::error::{render, AppError};
use super::helpers::{maybe_fragment, pick_selected_child, tracker_title};
use super::AppState;
use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child};
use crate::push::{
    self, PushPreferences, PushRule, PushSubscription, ACTION_CREATED, ACTION_DELETED,
    ACTION_FINISHED, ACTION_STARTED, ACTION_UPDATED,
};

#[derive(Clone, Debug, Serialize)]
pub(super) struct PushDeviceView {
    pub id: i64,
    pub label: String,
    pub is_current: bool,
    pub enabled: bool,
    pub last_seen_label: String,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct PushRuleView {
    pub kind: String,
    pub action: String,
    pub kind_label: String,
    pub action_label: String,
    pub enabled: bool,
    pub delay_minutes: i64,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct PushSettingsView {
    pub configured: bool,
    pub vapid_public_key: Option<String>,
    pub subscribed: bool,
    pub current_id: i64,
    pub prefs: PushSubscription,
    pub quiet_start_label: String,
    pub quiet_end_label: String,
    pub daily_recap_time_label: String,
    pub weekly_digest_time_label: String,
    pub devices: Vec<PushDeviceView>,
    pub rules: Vec<PushRuleView>,
}

fn valid_device_id(value: &str) -> bool {
    (8..=80).contains(&value.len())
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

pub(super) fn device_id_from_headers(headers: &HeaderMap) -> Option<String> {
    auth::cookie_value(headers, "device_id").filter(|value| valid_device_id(value))
}

fn action_label(action: &str) -> String {
    i18n::tr(match action {
        ACTION_STARTED => "push.action_started",
        ACTION_FINISHED => "push.action_finished",
        ACTION_CREATED => "push.action_logged",
        ACTION_UPDATED => "push.action_edited",
        ACTION_DELETED => "push.action_deleted",
        _ => "push.action_updated",
    })
}

pub(super) async fn settings_view(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    _children: &[Child],
) -> Result<PushSettingsView, String> {
    let configured = state.push.is_some();
    let vapid_public_key = state.push.as_ref().map(|config| config.public_key.clone());
    let conn = state.db.conn().map_err(|err| err.to_string())?;
    let device_id = device_id_from_headers(headers);
    let current = match &device_id {
        Some(device_id) => {
            push::get_subscription_by_user_device(&conn, user.id, device_id).await?
        }
        None => None,
    };
    let devices_all = push::list_user_subscriptions(&conn, user.id).await.unwrap_or_default();
    let now = auth::now_ts();
    let devices = devices_all
        .iter()
        .map(|device| PushDeviceView {
            id: device.id,
            label: device.label.clone(),
            is_current: device_id.as_deref() == Some(device.device_id.as_str()),
            enabled: device.enabled,
            last_seen_label: crate::domain::time_ago(device.last_seen_at, now),
        })
        .collect();
    let prefs = current.clone().unwrap_or_else(push::default_subscription_view);
    let rule_map: std::collections::BTreeMap<(String, String), PushRule> = prefs
        .rules
        .iter()
        .map(|rule| ((rule.kind.clone(), rule.action.clone()), rule.clone()))
        .collect();
    let mut rules = Vec::new();
    for kind in push::rule_kinds() {
        for action in push::RULE_ACTIONS {
            let rule = rule_map
                .get(&(kind.to_string(), action.to_string()))
                .cloned()
                .unwrap_or(PushRule {
                    kind: kind.to_string(),
                    action: action.to_string(),
                    enabled: push::default_rule_enabled(kind, action),
                    delay_minutes: 0,
                });
            rules.push(PushRuleView {
                kind: kind.to_string(),
                action: action.to_string(),
                kind_label: tracker_title(kind).to_string(),
                action_label: action_label(action).to_string(),
                enabled: rule.enabled,
                delay_minutes: rule.delay_minutes,
            });
        }
    }
    let quiet_label = |minutes: Option<i64>| match minutes {
        Some(value) if (0..1440).contains(&value) => {
            format!("{:02}:{:02}", value / 60, value % 60)
        }
        _ => String::new(),
    };
    let quiet_start_label = quiet_label(prefs.quiet_start_minutes);
    let quiet_end_label = quiet_label(prefs.quiet_end_minutes);
    let recap_minutes = prefs.daily_recap_time_minutes.clamp(0, 23 * 60 + 59);
    let daily_recap_time_label = format!("{:02}:{:02}", recap_minutes / 60, recap_minutes % 60);
    let digest_minutes = prefs.weekly_digest_time_minutes.clamp(0, 23 * 60 + 59);
    let weekly_digest_time_label = format!("{:02}:{:02}", digest_minutes / 60, digest_minutes % 60);
    Ok(PushSettingsView {
        configured,
        vapid_public_key,
        subscribed: current.is_some(),
        current_id: current.map(|sub| sub.id).unwrap_or(0),
        prefs,
        quiet_start_label,
        quiet_end_label,
        daily_recap_time_label,
        weekly_digest_time_label,
        devices,
        rules,
    })
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct ReminderIntervalView {
    pub minutes: i64,
    pub label: String,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct WeekdayOption {
    pub value: i64,
    pub label: String,
}

#[derive(Clone, Debug, Serialize)]
struct NotificationItemView {
    title: String,
    body: String,
    time_label: String,
    icon_kind: String,
}

#[derive(Debug, Deserialize, Default)]
pub(super) struct ReminderForm {
    feeding_enabled: Option<String>,
    feeding_interval_minutes: Option<String>,
    sleep_enabled: Option<String>,
    delay_minutes: Option<String>,
    backup_reminder_enabled: Option<String>,
}

pub(super) async fn update_reminders(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Form(form): Form<ReminderForm>,
) -> Result<Response, AppError> {
    if !user.can_write() {
        return Err(AppError::Forbidden(
            i18n::tr("common.only_owners_and_editors_can_change_reminders").into(),
        ));
    }
    let minutes = crate::reminders::parse_interval(form.feeding_interval_minutes.as_deref())
        .map_err(AppError::BadRequest)?;
    let settings = crate::reminders::ReminderSettings {
        feeding_enabled: form.feeding_enabled.is_some(),
        feeding_interval_minutes: minutes,
        sleep_enabled: form.sleep_enabled.is_some(),
        delay_minutes: form.delay_minutes.as_deref().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0),
        backup_reminder_enabled: form.backup_reminder_enabled.is_some(),
    };
    let conn = state.db.conn()?;
    crate::reminders::save_settings(&conn, user.family_id, &settings, auth::now_ts())
        .await
        .map_err(AppError::Internal)?;
    Ok(Redirect::to("/notifications#reminders").into_response())
}

pub(super) async fn notifications_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    match render_notifications_page(&state, &user, &headers).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_notifications_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = crate::domain::tz_offset(headers);
    let conn = state.db.conn()?;
    let children_raw = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let selected = pick_selected_child(&children_raw, headers);
    let children = crate::domain::child_views(
        &children_raw,
        selected.as_ref().map(|child| child.id),
        offset,
        now,
        user.is_metric(),
    );
    let selected_view = selected
        .as_ref()
        .and_then(|child| children.iter().find(|view| view.id == child.id).cloned());
    let push_view = settings_view(state, user, headers, &children_raw)
        .await
        .map_err(AppError::Internal)?;
    let recent_raw = push::recent_notifications_for_user(&conn, user.id, 40)
        .await
        .unwrap_or_default();
    let metric = user.is_metric();
    let notification_prefs = &push_view.prefs;
    let recent = recent_raw
        .into_iter()
        .take(20)
        .map(|item| {
            let (title, body) = push::render_notification(
                &item.snapshot,
                &item.action,
                notification_prefs,
                user.id,
                metric,
                now,
            );
            let icon_kind = match item.kind.as_str() {
                "sleep" | "nursing" | "bottle" | "diaper" | "pumping" | "solids" | "growth"
                | "medicine" | "vaccination" | "temperature" | "milestone" | "activity" => item.kind.clone(),
                _ => "bell".to_string(),
            };
            NotificationItemView {
                title,
                body,
                time_label: crate::domain::when_label(
                    &item.snapshot.as_event(),
                    offset,
                    now,
                ),
                icon_kind,
            }
        })
        .collect::<Vec<_>>();
    let reminder_settings = crate::reminders::load_settings(&conn, user.family_id)
        .await
        .map_err(AppError::Internal)?;
    let reminder_intervals = (1..=12)
        .map(|hours| ReminderIntervalView {
            minutes: hours * 60,
            label: i18n::trn("push.1_hour", hours),
        })
        .collect::<Vec<_>>();
    let weekdays = [
        (0, "time.sunday"),
        (1, "time.monday"),
        (2, "time.tuesday"),
        (3, "time.wednesday"),
        (4, "time.thursday"),
        (5, "time.friday"),
        (6, "time.saturday"),
    ]
    .into_iter()
    .map(|(value, key)| WeekdayOption {
        value,
        label: i18n::tr(key),
    })
    .collect::<Vec<_>>();
    let ctx = context! {
        title => "common.notifications",
        active_nav => "notifications",
        user => Serde(user),
        children => Serde(children.clone()),
        selected_child => Serde(selected_view),
        push => Serde(push_view),
        reminders => Serde(reminder_settings),
        reminder_intervals => Serde(reminder_intervals),
        weekdays => Serde(weekdays),
        can_write => user.can_write(),
        recent => Serde(recent),
    };
    let html = maybe_fragment(headers, render(state, "notifications.html", ctx)?);
    Ok((StatusCode::OK, Html(html)).into_response())
}

fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

fn json_ok<T: Serialize>(value: T) -> Response {
    (StatusCode::OK, Json(value)).into_response()
}

#[derive(Debug, Deserialize)]
pub(super) struct SubscriptionKeysInput {
    p256dh: String,
    auth: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct SubscribeRequest {
    endpoint: String,
    keys: SubscriptionKeysInput,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    tz_offset_minutes: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub(super) struct DeviceRequest {
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    tz_offset_minutes: Option<i32>,
    #[serde(default)]
    clear_badge: bool,
    #[serde(default)]
    clear_notifications: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct RuleInput {
    kind: String,
    action: String,
    enabled: bool,
    #[serde(default)]
    delay_minutes: i64,
}

#[derive(Debug, Deserialize)]
pub(super) struct PreferencesRequest {
    #[serde(default)]
    device_id: Option<String>,
    enabled: bool,
    notify_others: bool,
    notify_self_other_devices: bool,
    notify_origin_device: bool,
    notify_external_self: bool,
    notify_import_summary: bool,
    #[serde(default)]
    child_ids: Vec<i64>,
    detail_level: String,
    show_child_name: bool,
    show_actor_name: bool,
    show_details: bool,
    show_free_text: bool,
    time_style: String,
    badge_mode: String,
    #[serde(default)]
    quiet_start: Option<String>,
    #[serde(default)]
    quiet_end: Option<String>,
    quiet_mode: String,
    #[serde(default)]
    tz_offset_minutes: Option<i32>,
    #[serde(default)]
    daily_recap_enabled: bool,
    #[serde(default)]
    daily_recap_time: Option<String>,
    #[serde(default)]
    weekly_digest_enabled: bool,
    #[serde(default = "default_weekly_digest_day")]
    weekly_digest_day: i64,
    #[serde(default)]
    weekly_digest_time: Option<String>,
    #[serde(default)]
    rules: Vec<RuleInput>,
}

fn default_weekly_digest_day() -> i64 {
    1
}

#[derive(Debug, Deserialize)]
pub(super) struct CurrentQuery {
    #[serde(default)]
    device_id: Option<String>,
}

fn resolve_device_id(body: Option<&str>, headers: &HeaderMap) -> Option<String> {
    body.filter(|value| valid_device_id(value))
        .map(|value| value.to_string())
        .or_else(|| device_id_from_headers(headers))
}

fn decode_key(value: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(value.trim().trim_end_matches('='))
        .ok()
}

fn clean_label(raw: Option<&str>, headers: &HeaderMap) -> String {
    let supplied = raw.map(str::trim).filter(|v| !v.is_empty());
    let text = supplied
        .map(|v| v.to_string())
        .unwrap_or_else(|| guess_device_label(headers));
    let cleaned: String = text.chars().take(80).collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        i18n::tr("push.this_device")
    } else {
        cleaned
    }
}

fn guess_device_label(headers: &HeaderMap) -> String {
    let ua = headers
        .get("user-agent")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let os = if ua.contains("iPhone") {
        "iPhone".to_string()
    } else if ua.contains("iPad") {
        "iPad".to_string()
    } else if ua.contains("Android") {
        "Android".to_string()
    } else if ua.contains("Windows") {
        "Windows".to_string()
    } else if ua.contains("Macintosh") || ua.contains("Mac OS") {
        "Mac".to_string()
    } else if ua.contains("Linux") {
        "Linux".to_string()
    } else {
        i18n::tr("push.this_device")
    };
    let browser = if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("Firefox/") {
        "Firefox"
    } else if ua.contains("CriOS") || ua.contains("Chrome/") {
        "Chrome"
    } else if ua.contains("Safari/") {
        "Safari"
    } else {
        ""
    };
    if browser.is_empty() {
        os
    } else {
        format!("{os} · {browser}")
    }
}

pub(super) async fn current_subscription(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<CurrentQuery>,
) -> Response {
    let Some(device_id) = resolve_device_id(query.device_id.as_deref(), &headers) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.missing_device_id"));
    };
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    match push::get_subscription_by_user_device(&conn, user.id, &device_id).await {
        Ok(Some(subscription)) => json_ok(subscription),
        Ok(None) => json_error(StatusCode::NOT_FOUND, &i18n::tr("push.no_subscription_on_this_device")),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }
}

pub(super) async fn subscribe(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Json(body): Json<SubscribeRequest>,
) -> Response {
    if state.push.is_none() {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            &i18n::tr("push.push_notifications_are_not_configured_on_this_server"),
        );
    }
    let Some(device_id) = resolve_device_id(body.device_id.as_deref(), &headers) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.missing_device_id"));
    };
    if body.endpoint.len() > 2000 {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_push_endpoint"));
    }
    let endpoint = match url::Url::parse(&body.endpoint) {
        Ok(url) if url.scheme() == "https" && url.host().is_some() => body.endpoint.clone(),
        _ => return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_push_endpoint")),
    };
    let Some(p256dh) = decode_key(&body.keys.p256dh) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_p256dh_key"));
    };
    if p256dh.len() != 65 || p256dh.first() != Some(&4) {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_p256dh_key"));
    }
    let Some(auth_secret) = decode_key(&body.keys.auth) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_auth_key"));
    };
    if !(16..=64).contains(&auth_secret.len()) {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_auth_key"));
    }
    let tz_offset = body
        .tz_offset_minutes
        .filter(|value| (-840..=840).contains(value))
        .unwrap_or_else(|| crate::domain::tz_offset(&headers));
    let input = push::UpsertSubscription {
        user_id: user.id,
        family_id: user.family_id,
        device_id,
        endpoint,
        p256dh: body.keys.p256dh.trim().trim_end_matches('=').to_string(),
        auth_secret: body.keys.auth.trim().trim_end_matches('=').to_string(),
        label: clean_label(body.label.as_deref(), &headers),
        tz_offset_minutes: tz_offset,
        now: auth::now_ts(),
    };
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    match push::upsert_subscription(&conn, &input).await {
        Ok(subscription) => json_ok(subscription),
        Err(err) => json_error(StatusCode::BAD_REQUEST, &err),
    }
}

fn parse_hhmm(value: &str) -> Option<i64> {
    let (hour, minute) = value.split_once(':')?;
    let hour: i64 = hour.parse().ok()?;
    let minute: i64 = minute.parse().ok()?;
    if (0..24).contains(&hour) && (0..60).contains(&minute) {
        Some(hour * 60 + minute)
    } else {
        None
    }
}

pub(super) async fn update_preferences(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Json(body): Json<PreferencesRequest>,
) -> Response {
    let Some(device_id) = resolve_device_id(body.device_id.as_deref(), &headers) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.missing_device_id"));
    };
    if !matches!(body.detail_level.as_str(), "minimal" | "standard" | "detailed")
        || !matches!(body.time_style.as_str(), "relative" | "clock")
        || !matches!(body.badge_mode.as_str(), "off" | "one" | "count")
        || !matches!(body.quiet_mode.as_str(), "defer" | "drop")
    {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_notification_preference"));
    }
    let quiet_start = match body.quiet_start.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(value) => match parse_hhmm(value) {
            Some(minutes) => Some(minutes),
            None => return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_quiet_hours_start")),
        },
    };
    let quiet_end = match body.quiet_end.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(value) => match parse_hhmm(value) {
            Some(minutes) => Some(minutes),
            None => return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.invalid_quiet_hours_end")),
        },
    };
    let daily_recap_time_minutes = match body.daily_recap_time.as_deref().map(str::trim) {
        None | Some("") => 19 * 60,
        Some(value) => match parse_hhmm(value) {
            Some(minutes) => minutes,
            None => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    &i18n::tr("push.invalid_daily_recap_time"),
                )
            }
        },
    };
    if !(0..=6).contains(&body.weekly_digest_day) {
        return json_error(
            StatusCode::BAD_REQUEST,
            &i18n::tr("push.invalid_weekly_digest_day"),
        );
    }
    let weekly_digest_time_minutes = match body.weekly_digest_time.as_deref().map(str::trim) {
        None | Some("") => 9 * 60,
        Some(value) => match parse_hhmm(value) {
            Some(minutes) => minutes,
            None => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    &i18n::tr("push.invalid_weekly_digest_time"),
                )
            }
        },
    };

    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    let Some(current) = (match push::get_subscription_by_user_device(&conn, user.id, &device_id).await {
        Ok(current) => current,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }) else {
        return json_error(StatusCode::NOT_FOUND, &i18n::tr("push.enable_notifications_on_this_device_first"));
    };

    let children = match db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await {
        Ok(children) => children,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    let valid_child_ids: std::collections::BTreeSet<i64> =
        children.iter().map(|child| child.id).collect();
    if body.child_ids.iter().any(|id| !valid_child_ids.contains(id)) {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.unknown_child_in_notification_scope"));
    }

    let mut rule_map: std::collections::BTreeMap<(String, String), PushRule> =
        std::collections::BTreeMap::new();
    for kind in push::rule_kinds() {
        for action in push::RULE_ACTIONS {
            rule_map.insert(
                (kind.to_string(), action.to_string()),
                PushRule {
                    kind: kind.to_string(),
                    action: action.to_string(),
                    enabled: false,
                    delay_minutes: 0,
                },
            );
        }
    }
    for rule in &body.rules {
        if !push::valid_rule_kind(&rule.kind) || !push::valid_rule_action(&rule.action) {
            return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.unknown_notification_rule"));
        }
        if !(0..=10_080).contains(&rule.delay_minutes) {
            return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.notification_delay_must_be_0_10080_minutes"));
        }
        rule_map.insert(
            (rule.kind.clone(), rule.action.clone()),
            PushRule {
                kind: rule.kind.clone(),
                action: rule.action.clone(),
                enabled: rule.enabled,
                delay_minutes: rule.delay_minutes,
            },
        );
    }
    let rules: Vec<PushRule> = rule_map.into_values().collect();

    let prefs = PushPreferences {
        enabled: body.enabled,
        notify_others: body.notify_others,
        notify_self_other_devices: body.notify_self_other_devices,
        notify_origin_device: body.notify_origin_device,
        notify_external_self: body.notify_external_self,
        notify_import_summary: body.notify_import_summary,
        child_ids: body.child_ids.clone(),
        detail_level: body.detail_level.clone(),
        show_child_name: body.show_child_name,
        show_actor_name: body.show_actor_name,
        show_details: body.show_details,
        show_free_text: body.show_free_text,
        time_style: body.time_style.clone(),
        badge_mode: body.badge_mode.clone(),
        quiet_start_minutes: quiet_start,
        quiet_end_minutes: quiet_end,
        quiet_mode: body.quiet_mode.clone(),
        tz_offset_minutes: body
            .tz_offset_minutes
            .filter(|value| (-840..=840).contains(value))
            .unwrap_or(current.tz_offset_minutes),
        daily_recap_enabled: body.daily_recap_enabled,
        daily_recap_time_minutes,
        weekly_digest_enabled: body.weekly_digest_enabled,
        weekly_digest_day: body.weekly_digest_day,
        weekly_digest_time_minutes,
    };
    match push::update_subscription_preferences(&conn, current.id, &prefs, &rules).await {
        Ok(subscription) => json_ok(subscription),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }
}

pub(super) async fn heartbeat(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Json(body): Json<DeviceRequest>,
) -> Response {
    let Some(device_id) = resolve_device_id(body.device_id.as_deref(), &headers) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.missing_device_id"));
    };
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    let now = auth::now_ts();
    let current = match push::get_subscription_by_user_device(&conn, user.id, &device_id).await {
        Ok(current) => current,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    };
    let Some(current) = current else {
        if body.clear_notifications {
            if let Err(err) = push::mark_notifications_cleared(&conn, user.id, now).await {
                return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err);
            }
            return json_ok(serde_json::json!({ "ok": true }));
        }
        return json_error(StatusCode::NOT_FOUND, &i18n::tr("push.no_subscription_on_this_device"));
    };
    let tz = body
        .tz_offset_minutes
        .filter(|value| (-840..=840).contains(value))
        .unwrap_or_else(|| crate::domain::tz_offset(&headers));
    if let Err(err) =
        push::touch_subscription(&conn, current.id, tz, body.clear_badge, now).await
    {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err);
    }
    if body.clear_notifications {
        if let Err(err) = push::mark_notifications_cleared(&conn, user.id, now).await {
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err);
        }
    }
    json_ok(serde_json::json!({ "ok": true }))
}

pub(super) async fn delete_current(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<CurrentQuery>,
) -> Response {
    let Some(device_id) = resolve_device_id(query.device_id.as_deref(), &headers) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.missing_device_id"));
    };
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    let Some(current) = (match push::get_subscription_by_user_device(&conn, user.id, &device_id).await {
        Ok(current) => current,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }) else {
        return json_ok(serde_json::json!({ "ok": true }));
    };
    match push::delete_subscription(&conn, current.id).await {
        Ok(()) => json_ok(serde_json::json!({ "ok": true })),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }
}

pub(super) async fn delete_by_id(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    let Some(subscription) = (match push::get_subscription_by_id(&conn, id).await {
        Ok(subscription) => subscription,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }) else {
        return json_ok(serde_json::json!({ "ok": true }));
    };
    if subscription.user_id != user.id {
        return json_error(StatusCode::NOT_FOUND, &i18n::tr("push.subscription_not_found"));
    }
    match push::delete_subscription(&conn, id).await {
        Ok(()) => json_ok(serde_json::json!({ "ok": true })),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }
}

pub(super) async fn apply_to_my_devices(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Json(body): Json<DeviceRequest>,
) -> Response {
    let Some(device_id) = resolve_device_id(body.device_id.as_deref(), &headers) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.missing_device_id"));
    };
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    let Some(current) = (match push::get_subscription_by_user_device(&conn, user.id, &device_id).await {
        Ok(current) => current,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }) else {
        return json_error(StatusCode::NOT_FOUND, &i18n::tr("push.no_subscription_on_this_device"));
    };
    match push::apply_preferences_to_my_devices(&conn, &current).await {
        Ok(count) => json_ok(serde_json::json!({ "ok": true, "updated": count })),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }
}

pub(super) async fn test_notification(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Json(body): Json<DeviceRequest>,
) -> Response {
    if state.push.is_none() {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            &i18n::tr("push.push_notifications_are_not_configured_on_this_server"),
        );
    }
    let Some(device_id) = resolve_device_id(body.device_id.as_deref(), &headers) else {
        return json_error(StatusCode::BAD_REQUEST, &i18n::tr("push.missing_device_id"));
    };
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    };
    let Some(current) = (match push::get_subscription_by_user_device(&conn, user.id, &device_id).await {
        Ok(current) => current,
        Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }) else {
        return json_error(StatusCode::NOT_FOUND, &i18n::tr("push.enable_notifications_on_this_device_first"));
    };
    let delivery_id = match push::enqueue_test(&state.db, &current).await {
        Ok(id) => id,
        Err(err) => {
            tracing::warn!(error = %err, subscription_id = current.id, "push test enqueue failed");
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err);
        }
    };
    // Send before responding. On serverless hosts the instance can
    // freeze or stop as soon as the response is sent, so a detached
    // task may never run.
    if let Some(config) = state.push.as_ref() {
        if let Err(err) = push::flush_due_now(&state.db, config).await {
            tracing::warn!(
                error = %err,
                device_id = %current.device_id,
                subscription_id = current.id,
                delivery_id,
                "push test send failed"
            );
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &i18n::tr("push.test_notification_was_queued_but_could_not_be_sent"),
            );
        }
    }
    match push::delivery_status(&state.db, delivery_id).await {
        Ok(Some((status, _))) if status == "sent" => {
            tracing::info!(
                subscription_id = current.id,
                device_id = %current.device_id,
                delivery_id,
                "push test notification sent"
            );
            json_ok(serde_json::json!({ "ok": true }))
        }
        Ok(Some((status, error))) => {
            let message = error
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| i18n::trf("push.test_notification_was_not_sent_status_status", &[("status", status.to_string())]));
            tracing::warn!(
                subscription_id = current.id,
                device_id = %current.device_id,
                delivery_id,
                status = %status,
                error = %message,
                "push test notification failed"
            );
            json_error(StatusCode::INTERNAL_SERVER_ERROR, &message)
        }
        Ok(None) => {
            tracing::warn!(
                subscription_id = current.id,
                delivery_id,
                "push test delivery missing"
            );
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &i18n::tr("push.test_notification_was_queued_but_could_not_be_sent"),
            )
        }
        Err(err) => {
            tracing::warn!(error = %err, delivery_id, "push test status check failed");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, &err)
        }
    }
}
