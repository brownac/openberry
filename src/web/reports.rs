use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Extension,
};
use chrono::{Duration, NaiveDate};
use libsql::Connection;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};

use super::error::{render, AppError};
use super::helpers::{maybe_fragment, pick_selected_child, set_header};
use super::AppState;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child, Event};
use crate::domain::{
    self, build_timeline, build_week_bars, child_views, day_bounds, event_view, events_for_day,
    filter_tracked_events, format_date_long, local_date, parse_date, today_summary, tz_offset,
    DayBar, EventView, TimelineLane, TodaySummary, TrackingFlags,
};

#[derive(Deserialize, Default)]
pub(super) struct ReportQuery {
    date: Option<String>,
    q: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ReportsView {
    pub(crate) date_value: String,
    pub(crate) date_label: String,
    pub(crate) prev_date: String,
    pub(crate) next_date: String,
    pub(crate) next_disabled: bool,
    pub(crate) is_today: bool,
    pub(crate) age_label: String,
    pub(crate) tracking: TrackingFlags,
    pub(crate) summary: TodaySummary,
    pub(crate) lanes: Vec<TimelineLane>,
    pub(crate) logs: Vec<EventView>,
    pub(crate) total_logs: usize,
    pub(crate) query: String,
    pub(crate) week: Vec<DayBar>,
    pub(crate) now_pct: Option<String>,
    pub(crate) has_events: bool,
}

pub(crate) async fn build_reports_view(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    selected_date: NaiveDate,
    offset: i32,
    now: i64,
) -> Result<ReportsView, AppError> {
    let metric = user.is_metric();
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let today = local_date(now, offset);
    let (day_start, day_end) = day_bounds(selected_date, offset);

    let raw_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        day_start - 2 * 86400,
        day_end + 60,
    )
    .await?;
    let day_events_asc = filter_tracked_events(
        &events_for_day(&raw_events, day_start, day_end, now),
        &tracking,
    );
    let summary = today_summary(&day_events_asc, day_start, day_end, now, metric);
    let lanes = build_timeline(
        &day_events_asc,
        day_start,
        day_end,
        now,
        metric,
        offset,
        &tracking,
    );

    let mut day_events_desc = day_events_asc.clone();
    day_events_desc.sort_by(|left, right| {
        right
            .started_at
            .cmp(&left.started_at)
            .then(right.id.cmp(&left.id))
    });
    let logs: Vec<EventView> = day_events_desc
        .iter()
        .map(|event| event_view(event, offset, now, metric))
        .collect();
    let total_logs = logs.len();

    let week_start_date = selected_date - Duration::days(6);
    let (week_start, _) = day_bounds(week_start_date, offset);
    let sleep_raw = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        week_start - 2 * 86400,
        day_end + 60,
    )
    .await?;
    let sleep_events: Vec<Event> = sleep_raw
        .into_iter()
        .filter(|event| event.kind == "sleep")
        .collect();
    let week = if tracking.sleep {
        build_week_bars(
            &sleep_events,
            selected_date,
            7,
            offset,
            now,
            Some(selected_date),
        )
    } else {
        Vec::new()
    };

    let now_pct = if selected_date == today {
        let span = (day_end - day_start).max(1) as f64;
        Some(format!(
            "{:.2}",
            (((now - day_start) as f64 / span) * 100.0).clamp(0.0, 100.0)
        ))
    } else {
        None
    };

    let today_for_age = local_date(now, offset);
    Ok(ReportsView {
        date_value: selected_date.format("%Y-%m-%d").to_string(),
        date_label: format_date_long(selected_date),
        prev_date: (selected_date - Duration::days(1))
            .format("%Y-%m-%d")
            .to_string(),
        next_date: (selected_date + Duration::days(1))
            .format("%Y-%m-%d")
            .to_string(),
        next_disabled: selected_date >= today_for_age,
        is_today: selected_date == today_for_age,
        age_label: domain::age_label(&child.birth_date, today_for_age),
        tracking,
        has_events: !day_events_asc.is_empty(),
        summary,
        lanes,
        logs,
        total_logs,
        query: String::new(),
        week,
        now_pct,
    })
}

pub(super) async fn reports_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    match render_reports_page(&state, &user, &headers, query.date.as_deref(), query.q.as_deref())
        .await
    {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

/// Returns true when any of the fields contains the query text, ignoring
/// case and extra spaces. An empty query matches everything.
pub(crate) fn query_matches(query: &str, fields: &[&str]) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    fields
        .iter()
        .any(|field| field.to_lowercase().contains(&needle))
}

fn log_matches_query(log: &EventView, query: &str) -> bool {
    query_matches(
        query,
        &[
            &log.title,
            &log.summary,
            &log.when_label,
            &log.note,
            &log.caregiver,
            &log.kind,
        ],
    )
}

async fn render_reports_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
    query_raw: Option<&str>,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = local_date(now, offset);
    let selected_date = date_raw.and_then(parse_date).unwrap_or(today);
    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now);
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let query = query_raw.unwrap_or("").trim().to_string();
    let mut reports = match selected.as_ref() {
        Some(child) => Some(build_reports_view(&conn, user, child, selected_date, offset, now).await?),
        None => None,
    };
    if let Some(view) = reports.as_mut() {
        if !query.is_empty() {
            view.logs.retain(|log| log_matches_query(log, &query));
        }
        view.query = query;
    }
    let ctx = context! {
        title => "Reports",
        active_nav => "reports",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        reports => Serde(reports),
        today_date => today.format("%Y-%m-%d").to_string(),
    };
    let html = maybe_fragment(headers, render(state, "reports.html", ctx)?);
    Ok(Html(html).into_response())
}

fn export_filename(child_name: &str) -> String {
    let cleaned: String = child_name
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_lowercase() } else { '-' })
        .collect();
    let cleaned = cleaned
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if cleaned.is_empty() {
        "openberry-logs.csv".to_string()
    } else {
        format!("openberry-{cleaned}-logs.csv")
    }
}

pub(super) async fn export_csv(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    match render_export_csv(&state, &user, &headers).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_csv(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<Response, AppError> {
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let events = db::events_for_child(&conn, user.family_id, child.id).await?;
    let body = domain::events_csv(&events, offset, user.is_metric());
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "text/csv; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!("attachment; filename=\"{}\"", export_filename(&child.name)),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::{export_filename, query_matches};

    #[test]
    fn query_matches_is_case_insensitive_and_ignores_blank_queries() {
        assert!(query_matches("", &["Bottle", "4 oz"]));
        assert!(query_matches("   ", &["Bottle", "4 oz"]));
        assert!(query_matches("BOTTLE", &["Bottle", "4 oz"]));
        assert!(query_matches(" rash ", &["Diaper", "Rash cream"]));
        assert!(!query_matches("tylenol", &["Bottle", "4 oz"]));
    }

    #[test]
    fn export_filename_is_plain_ascii() {
        assert_eq!(export_filename("Berry"), "openberry-berry-logs.csv");
        assert_eq!(
            export_filename("Anne Marie / O'Neil"),
            "openberry-anne-marie-o-neil-logs.csv"
        );
        assert_eq!(export_filename("   "), "openberry-logs.csv");
    }
}
