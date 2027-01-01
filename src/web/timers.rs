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
use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child, Event, NewEvent, NursingSession};
use crate::push;
use crate::domain::tz_offset;

fn timer_bad_request(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, message.to_string()).into_response()
}

fn validate_nursing_span(started_at: i64, ended_at: i64) -> Result<(), String> {
    if ended_at <= started_at {
        return Err(i18n::tr("timers.end_time_must_be_after_the_start_time"));
    }
    if ended_at - started_at > 24 * 3600 {
        return Err(i18n::tr("timers.a_nursing_session_longer_than_24_hours_looks_wrong_check_the_times"));
    }
    Ok(())
}

/// Validates a client-submitted sleep span. Returns `Ok(true)` when the sleep
/// should be saved, `Ok(false)` for a same-second double-tap that should be
/// discarded, and `Err` for invalid spans.
fn validate_sleep_commit_span(started_at: i64, ended_at: i64) -> Result<bool, String> {
    if ended_at < started_at {
        return Err(i18n::tr("common.wake_up_time_must_be_after_the_sleep_start_time"));
    }
    if ended_at == started_at {
        return Ok(false);
    }
    if ended_at - started_at > 24 * 3600 {
        return Err(i18n::tr("common.a_sleep_longer_than_24_hours_looks_wrong_check_the_times"));
    }
    Ok(true)
}

fn nursing_session_event(
    state_user: &CurrentUser,
    child: &Child,
    session: &NursingSession,
    ended_at: Option<i64>,
    occurred_at: i64,
) -> Event {
    Event {
        id: 0,
        family_id: state_user.family_id,
        child_id: child.id,
        kind: "nursing".to_string(),
        started_at: session.started_at,
        ended_at,
        amount_ml: None,
        duration_minutes: None,
        left_minutes: Some(seconds_to_minutes(session.left_seconds)),
        right_minutes: Some(seconds_to_minutes(session.right_seconds)),
        label: None,
        dose: None,
        subtype: None,
        note: None,
        weight_g: None,
        height_mm: None,
        head_mm: None,
        temperature_c: None,
        created_by: state_user.id,
        created_at: occurred_at,
        created_by_name: session.created_by_name.clone(),
    }
}

async fn enqueue_nursing_timer_started(
    state: &AppState,
    user: &CurrentUser,
    child: &Child,
    session: &NursingSession,
    headers: &HeaderMap,
    occurred_at: i64,
) {
    let event = nursing_session_event(user, child, session, None, occurred_at);
    let mut context = push::NotificationContext::for_event(
        &event,
        &child.name,
        push::ACTION_STARTED,
        push::SOURCE_WEB,
        super::push::device_id_from_headers(headers),
        occurred_at,
    );
    context.dedupe_seed = Some(format!("nursing:{}:{}", child.id, session.started_at));
    if let Err(err) = push::enqueue_context(&state.db, &context).await {
        tracing::warn!(error = %err, "push nursing-started enqueue failed");
    }
}

async fn cancel_nursing_started(
    state: &AppState,
    child_id: i64,
    started_at: i64,
    reason: &str,
) {
    let needle = format!(":nursing:{child_id}:{started_at}:{}:", push::ACTION_STARTED);
    if let Err(err) = push::cancel_pending_for_dedupe_contains(&state.db, &needle, reason).await {
        tracing::warn!(error = %err, "push cancellation failed");
    }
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
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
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
    let started_at = match parse_epoch(form.started_ts.as_deref(), "timers.field_sleep_start") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let ended_at = match parse_epoch(form.ended_ts.as_deref(), "timers.field_wake_up") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    if started_at < earliest {
        return timer_bad_request(&i18n::tr("timers.error_sleep_before_birth"));
    }
    if started_at > now + 300 {
        return timer_bad_request(&i18n::tr("common.sleep_start_time_cannot_be_in_the_future"));
    }
    if ended_at > now + 300 {
        return timer_bad_request(&i18n::tr("common.wake_up_time_cannot_be_in_the_future"));
    }
    match validate_sleep_commit_span(started_at, ended_at) {
        Ok(true) => {}
        Ok(false) => {
            // Same-second double-tap: discard like the server-side wake timer does.
            if let Ok(Some(active)) = db::active_sleep(&conn, user.family_id, child.id).await {
                push::cancel_for_event(
                    &state.db,
                    user.family_id,
                    active.id,
                    "sleep timer discarded (double-tap)",
                )
                .await;
            }
            if let Err(err) = db::delete_open_sleeps(&conn, user.family_id, child.id).await {
                tracing::warn!(error = %err, "sleep double-tap discard: failed to clear open sleeps");
            }
            return home_after_nursing(
                &state,
                &user,
                &headers,
                &child,
                Some(i18n::tr("timers.that_was_a_double_tap_so_the_sleep_was_not_saved").as_str()),
            )
            .await;
        }
        Err(message) => return timer_bad_request(&message),
    }

    // Save the completed sleep first so a transient DB error cannot lose it.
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
    let event_id = match db::insert_event(&conn, &event).await {
        Ok(id) => id,
        Err(err) => return AppError::from(err).into_response(),
    };
    // Clear any timer row left by an older server-side timer after saving.
    if let Ok(Some(active)) = db::active_sleep(&conn, user.family_id, child.id).await {
        push::cancel_for_event(
            &state.db,
            user.family_id,
            active.id,
            "sleep timer superseded by commit",
        )
        .await;
    }
    if let Err(err) = db::delete_open_sleeps(&conn, user.family_id, child.id).await {
        tracing::warn!(error = %err, "sleep commit: saved event but failed to clear open sleeps");
    }
    if let Ok(Some(saved)) = db::get_event(&conn, user.family_id, event_id).await {
        push::enqueue_for_event(
            &state.db,
            &saved,
            &child.name,
            push::ACTION_FINISHED,
            push::SOURCE_WEB,
            super::push::device_id_from_headers(&headers),
            now,
        )
        .await;
    }
    home_after_nursing(&state, &user, &headers, &child, Some(i18n::tr("timers.wake_up_logged").as_str())).await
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
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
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
    let started_at = match parse_epoch(form.started_ts.as_deref(), "timers.field_nursing_start") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let ended_at = match parse_epoch(form.ended_ts.as_deref(), "timers.field_nursing_end") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let left_seconds = match parse_timer_seconds(form.left_seconds.as_deref(), "timers.field_left_time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let right_seconds = match parse_timer_seconds(form.right_seconds.as_deref(), "timers.field_right_time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    if started_at < earliest {
        return timer_bad_request(&i18n::tr("timers.error_nursing_before_birth"));
    }
    if started_at > now + 300 {
        return timer_bad_request(&i18n::tr("timers.nursing_start_time_cannot_be_in_the_future"));
    }
    if ended_at > now + 300 {
        return timer_bad_request(&i18n::tr("timers.error_nursing_future"));
    }
    let note = match clean_note(form.note.as_deref()) {
        Ok(note) => note,
        Err(message) => return timer_bad_request(&message),
    };

    let active_session = db::active_nursing(&conn, user.family_id, child.id)
        .await
        .ok()
        .flatten();

    if let Err(message) = validate_nursing_span(started_at, ended_at) {
        return timer_bad_request(&message);
    }

    if left_seconds + right_seconds <= 0 {
        if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
            return AppError::from(err).into_response();
        }
        if let Some(session) = &active_session {
            cancel_nursing_started(&state, child.id, session.started_at, "nursing timer empty").await;
        }
        return home_after_nursing(
            &state,
            &user,
            &headers,
            &child,
            Some(i18n::tr("timers.that_nursing_session_was_empty_so_it_was_not_saved").as_str()),
        )
        .await;
    }

    let left_minutes = seconds_to_minutes(left_seconds);
    let right_minutes = seconds_to_minutes(right_seconds);
    if left_minutes > 600 || right_minutes > 600 {
        return timer_bad_request(&i18n::tr("common.nursing_time_must_be_600_minutes_or_less_per_side"));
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
    let event_id = match db::insert_event(&conn, &event).await {
        Ok(id) => id,
        Err(err) => return AppError::from(err).into_response(),
    };
    if let Some(session) = &active_session {
        cancel_nursing_started(&state, child.id, session.started_at, "nursing timer finished").await;
    }
    if let Ok(Some(saved)) = db::get_event(&conn, user.family_id, event_id).await {
        push::enqueue_for_event(
            &state.db,
            &saved,
            &child.name,
            push::ACTION_FINISHED,
            push::SOURCE_WEB,
            super::push::device_id_from_headers(&headers),
            now,
        )
        .await;
    }
    if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        tracing::warn!(error = %err, "nursing save: saved event but failed to clear timer session");
    }
    home_after_nursing(&state, &user, &headers, &child, Some(i18n::tr("events.logged_nursing").as_str())).await
}

pub(super) async fn nursing_discard(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    if !user.tracks("nursing") {
        return timer_bad_request(&tracker_off_message("nursing"));
    }
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let child = match current_child_for(&conn, &user, &headers).await {
        Ok(Some(child)) => child,
        Ok(None) => return error_redirect(&state, &headers, "/app"),
        Err(err) => return err.into_response(),
    };
    let active_session = db::active_nursing(&conn, user.family_id, child.id)
        .await
        .ok()
        .flatten();
    if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        return AppError::from(err).into_response();
    }
    if let Some(session) = &active_session {
        cancel_nursing_started(&state, child.id, session.started_at, "nursing timer discarded").await;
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
        Ok(None) => Err(timer_json_error(&i18n::tr("timers.no_child_is_selected"))),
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
        return Err(timer_json_error(&i18n::trf(
            "common.invalid_name",
            &[("name", i18n::tr(name))],
        )));
    };
    if value < earliest {
        return Err(timer_json_error(&i18n::tr(pre_birth_message)));
    }
    Ok(Some(value.min(now)))
}

fn timer_hint_seconds(raw: Option<&str>, name: &str) -> Result<Option<i64>, Response> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    match text.parse::<i64>() {
        Ok(value) if (0..=600 * 60).contains(&value) => Ok(Some(value)),
        _ => Err(timer_json_error(&i18n::trf(
            "common.invalid_name",
            &[("name", i18n::tr(name))],
        ))),
    }
}

fn timer_side(raw: Option<&str>, required: bool) -> Result<Option<String>, Response> {
    match raw.map(str::trim).unwrap_or("") {
        "left" => Ok(Some("left".to_string())),
        "right" => Ok(Some("right".to_string())),
        "" if !required => Ok(None),
        _ => Err(timer_json_error(&i18n::tr("timers.choose_a_valid_side"))),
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
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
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
        "timers.field_sleep_start",
        now,
        earliest,
        "timers.error_sleep_before_birth",
    ) {
        Ok(value) => value.unwrap_or(now),
        Err(response) => return response,
    };
    match db::start_sleep(&conn, user.family_id, child.id, user.id, started_at, now).await {
        Ok(event) => {
            push::enqueue_for_event(
                &state.db,
                &event,
                &child.name,
                push::ACTION_STARTED,
                push::SOURCE_WEB,
                super::push::device_id_from_headers(&headers),
                now,
            )
            .await;
            timer_state_response(&conn, &user, &child, None).await
        }
        Err(err) => AppError::from(err).into_response(),
    }
}

pub(super) async fn sleep_wake(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    if !user.tracks("sleep") {
        return timer_json_error(&tracker_off_message("sleep"));
    }
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let before = db::active_sleep(&conn, user.family_id, child.id).await.ok().flatten();
    let toast = match db::wake_sleep(&conn, user.family_id, child.id, now).await {
        Ok(db::SleepWakeOutcome::Woke) => {
            if let Some(event) = &before {
                push::cancel_for_event(&state.db, user.family_id, event.id, "sleep timer finished").await;
            }
            if let Some(mut event) = before.clone() {
                event.ended_at = Some(now);
                push::enqueue_for_event(
                    &state.db,
                    &event,
                    &child.name,
                    push::ACTION_FINISHED,
                    push::SOURCE_WEB,
                    super::push::device_id_from_headers(&headers),
                    now,
                )
                .await;
            }
            i18n::tr("timers.wake_up_logged")
        }
        Ok(db::SleepWakeOutcome::Discarded) => {
            if let Some(event) = &before {
                push::cancel_for_event(&state.db, user.family_id, event.id, "sleep timer discarded").await;
            }
            i18n::tr("timers.that_was_a_double_tap_so_the_sleep_was_not_saved")
        }
        Ok(db::SleepWakeOutcome::TooLong) => {
            if let Some(event) = &before {
                push::cancel_for_event(&state.db, user.family_id, event.id, "sleep timer too long").await;
            }
            let _ = db::delete_open_sleeps(&conn, user.family_id, child.id).await;
            i18n::tr("timers.that_sleep_was_running_for_over_24_hours_so_it_was_discarded_log_it_fc9a75")
        }
        Ok(db::SleepWakeOutcome::EndedBeforeStart) => {
            if let Some(event) = &before {
                push::cancel_for_event(&state.db, user.family_id, event.id, "sleep timer invalid").await;
            }
            let _ = db::delete_open_sleeps(&conn, user.family_id, child.id).await;
            i18n::tr("timers.that_sleep_timer_had_an_invalid_time_and_was_discarded_log_it_manually_64e07e")
        }
        Ok(db::SleepWakeOutcome::None) => i18n::tr("timers.wake_up_already_logged"),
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
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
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
        "timers.field_nursing_start",
        now,
        earliest,
        "timers.error_nursing_before_birth",
    ) {
        Ok(value) => value.unwrap_or(now),
        Err(response) => return response,
    };
    let left_seconds = match timer_hint_seconds(form.left_seconds.as_deref(), "timers.field_left_time") {
        Ok(value) => value.unwrap_or(0),
        Err(response) => return response,
    };
    let right_seconds = match timer_hint_seconds(form.right_seconds.as_deref(), "timers.field_right_time") {
        Ok(value) => value.unwrap_or(0),
        Err(response) => return response,
    };
    let side_since_hint = match timer_hint_ts(
        form.side_since.as_deref(),
        "timers.field_nursing_side_time",
        now,
        earliest,
        "timers.error_nursing_before_birth",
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
        Ok(session) => {
            enqueue_nursing_timer_started(&state, &user, &child, &session, &headers, now).await;
            timer_state_response(&conn, &user, &child, None).await
        }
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
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    if !user.tracks("nursing") {
        return timer_json_error(&tracker_off_message("nursing"));
    }
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let side = match timer_side(form.side.as_deref(), true) {
        Ok(Some(side)) => side,
        Ok(None) => return timer_json_error(&i18n::tr("timers.choose_a_valid_side")),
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
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    if !user.tracks("nursing") {
        return timer_json_error(&tracker_off_message("nursing"));
    }
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let note = match clean_note(form.note.as_deref()) {
        Ok(note) => note,
        Err(message) => return timer_json_error(&message),
    };
    let now = auth::now_ts();
    let before = db::active_nursing(&conn, user.family_id, child.id).await.ok().flatten();
    let toast = match db::finish_nursing(&conn, user.family_id, child.id, user.id, now, note).await {
        Ok(db::NursingFinishOutcome::Saved(event_id)) => {
            if let Some(session) = &before {
                cancel_nursing_started(&state, child.id, session.started_at, "nursing timer finished").await;
            }
            if let Ok(Some(saved)) = db::get_event(&conn, user.family_id, event_id).await {
                push::enqueue_for_event(
                    &state.db,
                    &saved,
                    &child.name,
                    push::ACTION_FINISHED,
                    push::SOURCE_WEB,
                    super::push::device_id_from_headers(&headers),
                    now,
                )
                .await;
            }
            i18n::tr("events.logged_nursing")
        }
        Ok(db::NursingFinishOutcome::Empty) => {
            if let Some(session) = &before {
                cancel_nursing_started(&state, child.id, session.started_at, "nursing timer empty").await;
            }
            i18n::tr("timers.that_nursing_session_was_empty_so_it_was_not_saved")
        }
        Ok(db::NursingFinishOutcome::TooLong) => {
            if let Some(session) = &before {
                cancel_nursing_started(&state, child.id, session.started_at, "nursing timer too long").await;
            }
            let _ = db::delete_nursing_for_child(&conn, user.family_id, child.id).await;
            i18n::tr("timers.that_nursing_session_was_too_long_per_side_and_was_discarded_log_it_d9bd91")
        }
        Ok(db::NursingFinishOutcome::SpanTooLong) => {
            if let Some(session) = &before {
                cancel_nursing_started(&state, child.id, session.started_at, "nursing timer too long").await;
            }
            let _ = db::delete_nursing_for_child(&conn, user.family_id, child.id).await;
            i18n::tr("timers.that_nursing_session_ran_over_24_hours_and_was_discarded_log_it_e5b311")
        }
        Ok(db::NursingFinishOutcome::EndedBeforeStart) => {
            if let Some(session) = &before {
                cancel_nursing_started(&state, child.id, session.started_at, "nursing timer invalid").await;
            }
            let _ = db::delete_nursing_for_child(&conn, user.family_id, child.id).await;
            i18n::tr("timers.that_nursing_timer_had_an_invalid_time_and_was_discarded_log_it_cda51b")
        }
        Ok(db::NursingFinishOutcome::None) => i18n::tr("timers.nursing_session_already_saved"),
        Err(err) => return AppError::from(err).into_response(),
    };
    timer_state_response(&conn, &user, &child, Some(toast)).await
}

pub(super) async fn nursing_timer_discard(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    if !user.tracks("nursing") {
        return timer_json_error(&tracker_off_message("nursing"));
    }
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let before = db::active_nursing(&conn, user.family_id, child.id).await.ok().flatten();
    let toast = match db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        Ok(true) => {
            if let Some(session) = &before {
                cancel_nursing_started(&state, child.id, session.started_at, "nursing timer discarded").await;
            }
            Some(i18n::tr("timers.nursing_discarded"))
        }
        Ok(false) => None,
        Err(err) => return AppError::from(err).into_response(),
    };
    timer_state_response(&conn, &user, &child, toast).await
}

#[cfg(test)]
mod tests {
    use super::{validate_nursing_span, validate_sleep_commit_span};

    #[test]
    fn nursing_span_rejects_end_before_start() {
        let err = validate_nursing_span(100, 99).unwrap_err();
        assert!(err.contains("after the start time"));
    }

    #[test]
    fn nursing_span_rejects_zero_length_session() {
        let err = validate_nursing_span(100, 100).unwrap_err();
        assert!(err.contains("after the start time"));
    }

    #[test]
    fn nursing_span_rejects_implausibly_long_session() {
        let start = 1_700_000_000;
        let end = start + 24 * 3600 + 1;
        let err = validate_nursing_span(start, end).unwrap_err();
        assert!(err.contains("24 hours"));
    }

    #[test]
    fn nursing_span_accepts_valid_range() {
        let start = 1_700_000_000;
        let end = start + 45 * 60;
        assert!(validate_nursing_span(start, end).is_ok());
        // exactly 24h is allowed (not longer than 24h)
        assert!(validate_nursing_span(start, start + 24 * 3600).is_ok());
    }

    #[test]
    fn sleep_commit_span_discards_same_second_double_tap() {
        // Same-second tap is a double-tap: discard without error.
        assert_eq!(validate_sleep_commit_span(100, 100).unwrap(), false);
    }

    #[test]
    fn sleep_commit_span_rejects_end_before_start() {
        let err = validate_sleep_commit_span(100, 99).unwrap_err();
        assert!(err.contains("after the sleep start time"));
    }

    #[test]
    fn sleep_commit_span_rejects_implausibly_long_session() {
        let start = 1_700_000_000;
        let end = start + 24 * 3600 + 1;
        let err = validate_sleep_commit_span(start, end).unwrap_err();
        assert!(err.contains("24 hours"));
    }

    #[test]
    fn sleep_commit_span_accepts_valid_range() {
        let start = 1_700_000_000;
        assert_eq!(validate_sleep_commit_span(start, start + 1).unwrap(), true);
        assert_eq!(
            validate_sleep_commit_span(start, start + 24 * 3600).unwrap(),
            true
        );
    }
}
