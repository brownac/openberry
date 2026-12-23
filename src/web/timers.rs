use axum::{
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Extension,
};
use libsql::Connection;
use serde::{Deserialize, Serialize};

use super::error::AppError;
use super::events::{birth_start_ts, clean_note, clean_opt, parse_epoch, parse_timer_seconds};
use super::helpers::{
    current_child_for, error_redirect, is_htmx, set_header, tracker_off_message,
};
use super::home::{home_content_partial, seconds_to_minutes};
use super::AppState;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child, NewEvent};
use crate::domain::tz_offset;

fn timer_bad_request(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, message.to_string()).into_response()
}

#[derive(Deserialize, Default)]
pub(super) struct SleepCommitForm {
    started_ts: Option<String>,
    ended_ts: Option<String>,
}

pub(super) async fn sleep_commit(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<SleepCommitForm>,
) -> Response {
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let child = match current_child_for(&conn, &user, &headers).await {
        Ok(Some(child)) => child,
        Ok(None) => return error_redirect(&state, &headers, "/app"),
        Err(err) => return err.into_response(),
    };

    if !user.tracks("sleep") {
        return timer_bad_request(&tracker_off_message("sleep"));
    }
    let started_at = match parse_epoch(form.started_ts.as_deref(), "sleep start time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let ended_at = match parse_epoch(form.ended_ts.as_deref(), "wake-up time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    if started_at < earliest {
        return timer_bad_request("Sleep time cannot be before the birth date.");
    }
    if ended_at > now + 300 {
        return timer_bad_request("Wake-up time cannot be in the future.");
    }
    if ended_at <= started_at {
        return timer_bad_request("Wake-up time must be after the sleep start time.");
    }
    if ended_at - started_at > 24 * 3600 {
        return timer_bad_request("A sleep longer than 24 hours looks wrong. Check the times.");
    }

    // Clear any timer row left by an older server-side timer before saving.
    if let Err(err) = db::delete_open_sleeps(&conn, user.family_id, child.id).await {
        return AppError::from(err).into_response();
    }
    let event = NewEvent {
        family_id: user.family_id,
        child_id: child.id,
        kind: "sleep".to_string(),
        started_at,
        ended_at: Some(ended_at),
        created_by: user.id,
        created_at: now,
        ..Default::default()
    };
    if let Err(err) = db::insert_event(&conn, &event).await {
        return AppError::from(err).into_response();
    }
    home_after_nursing(&state, &user, &headers, &child, Some("Wake-up logged.")).await
}

#[derive(Deserialize, Default)]
pub(super) struct NursingSaveForm {
    started_ts: Option<String>,
    ended_ts: Option<String>,
    left_seconds: Option<String>,
    right_seconds: Option<String>,
    note: Option<String>,
}

async fn home_after_nursing(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    child: &Child,
    message: Option<&str>,
) -> Response {
    if is_htmx(headers) {
        match home_content_partial(state, user, child, headers, message).await {
            Ok(response) => response,
            Err(err) => err.into_response(),
        }
    } else {
        Redirect::to("/app").into_response()
    }
}

pub(super) async fn nursing_save(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<NursingSaveForm>,
) -> Response {
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let child = match current_child_for(&conn, &user, &headers).await {
        Ok(Some(child)) => child,
        Ok(None) => return error_redirect(&state, &headers, "/app"),
        Err(err) => return err.into_response(),
    };

    if !user.tracks("nursing") {
        return timer_bad_request(&tracker_off_message("nursing"));
    }
    let started_at = match parse_epoch(form.started_ts.as_deref(), "nursing start time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let ended_at = match parse_epoch(form.ended_ts.as_deref(), "nursing end time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let left_seconds = match parse_timer_seconds(form.left_seconds.as_deref(), "left time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let right_seconds = match parse_timer_seconds(form.right_seconds.as_deref(), "right time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    if started_at < earliest {
        return timer_bad_request("Nursing time cannot be before the birth date.");
    }
    if ended_at > now + 300 {
        return timer_bad_request("Nursing time cannot be in the future.");
    }
    if ended_at < started_at {
        return timer_bad_request("End time must be after the start time.");
    }
    let note = match clean_note(form.note.as_deref()) {
        Ok(note) => note,
        Err(message) => return timer_bad_request(&message),
    };

    if left_seconds + right_seconds <= 0 {
        if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
            return AppError::from(err).into_response();
        }
        return home_after_nursing(
            &state,
            &user,
            &headers,
            &child,
            Some("That nursing session was empty, so it was not saved."),
        )
        .await;
    }

    let left_minutes = seconds_to_minutes(left_seconds);
    let right_minutes = seconds_to_minutes(right_seconds);
    if left_minutes > 600 || right_minutes > 600 {
        return timer_bad_request("Nursing time must be 600 minutes or less per side.");
    }

    let event = NewEvent {
        family_id: user.family_id,
        child_id: child.id,
        kind: "nursing".to_string(),
        started_at,
        ended_at: Some(ended_at),
        left_minutes: Some(left_minutes),
        right_minutes: Some(right_minutes),
        note,
        created_by: user.id,
        created_at: now,
        ..Default::default()
    };
    if let Err(err) = db::insert_event(&conn, &event).await {
        return AppError::from(err).into_response();
    }
    if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        return AppError::from(err).into_response();
    }
    home_after_nursing(&state, &user, &headers, &child, Some("Nursing logged.")).await
}

pub(super) async fn nursing_discard(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let child = match current_child_for(&conn, &user, &headers).await {
        Ok(Some(child)) => child,
        Ok(None) => return error_redirect(&state, &headers, "/app"),
        Err(err) => return err.into_response(),
    };
    if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        return AppError::from(err).into_response();
    }
    home_after_nursing(&state, &user, &headers, &child, None).await
}

// ---------------------------------------------------------------------------
// Shared timers: start, pause and finish from any device in the family.
// The server owns the timer state (open sleep event / nursing session);
// clients poll GET /timers/state and render whatever the server reports.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
struct SleepTimerJson {
    event_id: i64,
    started_at: i64,
    started_by: String,
}

#[derive(Clone, Debug, Serialize)]
struct NursingTimerJson {
    started_at: i64,
    left_seconds: i64,
    right_seconds: i64,
    active_side: Option<String>,
    side_since: Option<i64>,
    started_by: String,
}

#[derive(Clone, Debug, Serialize)]
struct TimerStateJson {
    child_id: i64,
    server_now: i64,
    sleep: Option<SleepTimerJson>,
    nursing: Option<NursingTimerJson>,
    toast: Option<String>,
}

fn timer_json(state: &TimerStateJson) -> Response {
    let body = serde_json::to_string(state).unwrap_or_else(|_| "{}".to_string());
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(&mut response, "cache-control", "no-store");
    response
}

fn timer_json_error(message: &str) -> Response {
    let body = serde_json::json!({ "error": message }).to_string();
    let mut response = (StatusCode::BAD_REQUEST, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(&mut response, "cache-control", "no-store");
    response
}

async fn timer_context(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<(Connection, Child), Response> {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return Err(AppError::from(err).into_response()),
    };
    match current_child_for(&conn, user, headers).await {
        Ok(Some(child)) => Ok((conn, child)),
        Ok(None) => Err(timer_json_error("No child is selected.")),
        Err(err) => Err(err.into_response()),
    }
}

async fn build_timer_state(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    now: i64,
    toast: Option<String>,
) -> Result<TimerStateJson, AppError> {
    // Timers for trackers the family turned off are cleared when the setting
    // changes; never surface one here either, so a stray timer cannot show
    // up on a page that no longer has its tile.
    let sleep = if user.tracks("sleep") {
        db::active_sleep(conn, user.family_id, child.id)
            .await?
            .map(|event| SleepTimerJson {
                event_id: event.id,
                started_at: event.started_at,
                started_by: event.created_by_name,
            })
    } else {
        None
    };
    let nursing = if user.tracks("nursing") {
        db::active_nursing(conn, user.family_id, child.id)
            .await?
            .map(|session| NursingTimerJson {
                started_at: session.started_at,
                left_seconds: session.left_seconds.max(0),
                right_seconds: session.right_seconds.max(0),
                active_side: session.active_side,
                side_since: session.side_since,
                started_by: session.created_by_name,
            })
    } else {
        None
    };
    Ok(TimerStateJson {
        child_id: child.id,
        server_now: now,
        sleep,
        nursing,
        toast,
    })
}

async fn timer_state_response(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    toast: Option<String>,
) -> Response {
    match build_timer_state(conn, user, child, auth::now_ts(), toast).await {
        Ok(state) => timer_json(&state),
        Err(err) => err.into_response(),
    }
}

/// Optional client-supplied timestamp (used only when a device adopts a
/// timer it started offline). Future values clamp to the server time.
fn timer_hint_ts(
    raw: Option<&str>,
    name: &str,
    now: i64,
    earliest: i64,
    pre_birth_message: &str,
) -> Result<Option<i64>, Response> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    let Ok(value) = text.parse::<i64>() else {
        return Err(timer_json_error(&format!("Invalid {name}.")));
    };
    if value < earliest {
        return Err(timer_json_error(pre_birth_message));
    }
    Ok(Some(value.min(now)))
}

fn timer_hint_seconds(raw: Option<&str>, name: &str) -> Result<Option<i64>, Response> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    match text.parse::<i64>() {
        Ok(value) if (0..=600 * 60).contains(&value) => Ok(Some(value)),
        _ => Err(timer_json_error(&format!("Invalid {name}."))),
    }
}

fn timer_side(raw: Option<&str>, required: bool) -> Result<Option<String>, Response> {
    match raw.map(str::trim).unwrap_or("") {
        "left" => Ok(Some("left".to_string())),
        "right" => Ok(Some("right".to_string())),
        "" if !required => Ok(None),
        _ => Err(timer_json_error("Choose a valid side.")),
    }
}

pub(super) async fn timer_state(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    timer_state_response(&conn, &user, &child, None).await
}

#[derive(Deserialize, Default)]
pub(super) struct SleepStartForm {
    started_ts: Option<String>,
}

pub(super) async fn sleep_start(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<SleepStartForm>,
) -> Response {
    if !user.tracks("sleep") {
        return timer_json_error(&tracker_off_message("sleep"));
    }
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_json_error(&message),
    };
    let started_at = match timer_hint_ts(
        form.started_ts.as_deref(),
        "sleep start time",
        now,
        earliest,
        "Sleep time cannot be before the birth date.",
    ) {
        Ok(value) => value.unwrap_or(now),
        Err(response) => return response,
    };
    match db::start_sleep(&conn, user.family_id, child.id, user.id, started_at, now).await {
        Ok(_) => timer_state_response(&conn, &user, &child, None).await,
        Err(err) => AppError::from(err).into_response(),
    }
}

pub(super) async fn sleep_wake(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let toast = match db::wake_sleep(&conn, user.family_id, child.id, now).await {
        Ok(db::SleepWakeOutcome::Woke) => "Wake-up logged.".to_string(),
        Ok(db::SleepWakeOutcome::Discarded) => {
            "That was a double-tap, so the sleep was not saved.".to_string()
        }
        Ok(db::SleepWakeOutcome::TooLong) => {
            return timer_json_error("A sleep longer than 24 hours looks wrong. Check the times.")
        }
        Ok(db::SleepWakeOutcome::None) => "Wake-up already logged.".to_string(),
        Err(err) => return AppError::from(err).into_response(),
    };
    timer_state_response(&conn, &user, &child, Some(toast)).await
}

#[derive(Deserialize, Default)]
pub(super) struct NursingTimerStartForm {
    side: Option<String>,
    started_ts: Option<String>,
    left_seconds: Option<String>,
    right_seconds: Option<String>,
    side_since: Option<String>,
}

pub(super) async fn nursing_timer_start(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<NursingTimerStartForm>,
) -> Response {
    if !user.tracks("nursing") {
        return timer_json_error(&tracker_off_message("nursing"));
    }
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_json_error(&message),
    };
    let side = match timer_side(form.side.as_deref(), false) {
        Ok(side) => side,
        Err(response) => return response,
    };
    let started_at = match timer_hint_ts(
        form.started_ts.as_deref(),
        "nursing start time",
        now,
        earliest,
        "Nursing time cannot be before the birth date.",
    ) {
        Ok(value) => value.unwrap_or(now),
        Err(response) => return response,
    };
    let left_seconds = match timer_hint_seconds(form.left_seconds.as_deref(), "left time") {
        Ok(value) => value.unwrap_or(0),
        Err(response) => return response,
    };
    let right_seconds = match timer_hint_seconds(form.right_seconds.as_deref(), "right time") {
        Ok(value) => value.unwrap_or(0),
        Err(response) => return response,
    };
    let side_since_hint = match timer_hint_ts(
        form.side_since.as_deref(),
        "nursing side time",
        now,
        earliest,
        "Nursing time cannot be before the birth date.",
    ) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let side_since = side.as_ref().map(|_| {
        side_since_hint
            .unwrap_or(now)
            .clamp(started_at, now)
    });
    match db::start_nursing(
        &conn,
        user.family_id,
        child.id,
        user.id,
        side.as_deref(),
        started_at,
        left_seconds,
        right_seconds,
        side_since,
        now,
    )
    .await
    {
        Ok(_) => timer_state_response(&conn, &user, &child, None).await,
        Err(err) => AppError::from(err).into_response(),
    }
}

#[derive(Deserialize, Default)]
pub(super) struct NursingTimerSideForm {
    side: Option<String>,
}

pub(super) async fn nursing_timer_side(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<NursingTimerSideForm>,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let side = match timer_side(form.side.as_deref(), true) {
        Ok(Some(side)) => side,
        Ok(None) => return timer_json_error("Choose a valid side."),
        Err(response) => return response,
    };
    match db::toggle_nursing_side(&conn, user.family_id, child.id, &side, auth::now_ts()).await {
        Ok(_) => timer_state_response(&conn, &user, &child, None).await,
        Err(err) => AppError::from(err).into_response(),
    }
}

#[derive(Deserialize, Default)]
pub(super) struct NursingTimerSaveForm {
    note: Option<String>,
}

pub(super) async fn nursing_timer_save(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<NursingTimerSaveForm>,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let note = match clean_note(form.note.as_deref()) {
        Ok(note) => note,
        Err(message) => return timer_json_error(&message),
    };
    let toast = match db::finish_nursing(&conn, user.family_id, child.id, user.id, auth::now_ts(), note).await {
        Ok(db::NursingFinishOutcome::Saved) => "Nursing logged.".to_string(),
        Ok(db::NursingFinishOutcome::Empty) => {
            "That nursing session was empty, so it was not saved.".to_string()
        }
        Ok(db::NursingFinishOutcome::TooLong) => {
            return timer_json_error("Nursing time must be 600 minutes or less per side.")
        }
        Ok(db::NursingFinishOutcome::None) => "Nursing session already saved.".to_string(),
        Err(err) => return AppError::from(err).into_response(),
    };
    timer_state_response(&conn, &user, &child, Some(toast)).await
}

pub(super) async fn nursing_timer_discard(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let toast = match db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        Ok(true) => Some("Nursing discarded.".to_string()),
        Ok(false) => None,
        Err(err) => return AppError::from(err).into_response(),
    };
    timer_state_response(&conn, &user, &child, toast).await
}
