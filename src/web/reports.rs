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
    print: Option<String>,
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
    pub(crate) sleep_goal_line: String,
    pub(crate) lanes: Vec<TimelineLane>,
    pub(crate) logs: Vec<EventView>,
    pub(crate) total_logs: usize,
    pub(crate) query: String,
    pub(crate) query_encoded: String,
    pub(crate) return_path: String,
    pub(crate) return_path_encoded: String,
    pub(crate) week: Vec<DayBar>,
    pub(crate) week_range: String,
    pub(crate) week_sleep_total: String,
    pub(crate) week_sleep_avg: String,
    pub(crate) week_feeds_total: i64,
    pub(crate) week_feeds_avg: String,
    pub(crate) week_nursing_total: String,
    pub(crate) week_bottle_total: String,
    pub(crate) week_diapers_total: i64,
    pub(crate) week_diapers_avg: String,
    pub(crate) week_pumping_total: i64,
    pub(crate) week_pumping_volume: String,
    pub(crate) week_solids_total: i64,
    pub(crate) week_medicines_total: i64,
    pub(crate) now_pct: Option<String>,
    pub(crate) has_events: bool,
    pub(crate) summary_text: String,
}

fn build_summary_text(
    child_name: &str,
    date: NaiveDate,
    tracking: &TrackingFlags,
    summary: &TodaySummary,
    day_events_asc: &[Event],
    offset: i32,
    now: i64,
    metric: bool,
    birth_date: Option<&str>,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("👶 {} — {}", child_name, format_date_long(date)));

    let mut totals: Vec<String> = Vec::new();
    if tracking.sleep {
        totals.push(format!("😴 Sleep: {} ({})", summary.sleep, summary.sleep_hint));
    }
    if tracking.feeds {
        totals.push(format!("🍼 Feeds: {} ({})", summary.feeds, summary.feeds_hint));
    }
    if tracking.diaper {
        totals.push(format!("🧷 Diapers: {} ({})", summary.diapers, summary.diapers_hint));
    }
    if tracking.pumping {
        totals.push(format!(
            "🥛 Pumping: {} ({})",
            summary.pumping, summary.pumping_hint
        ));
    }
    if tracking.solids {
        totals.push(format!("🥣 Solids: {} ({})", summary.solids, summary.solids_hint));
    }
    if tracking.medicine {
        totals.push(format!(
            "💊 Medicine: {} ({})",
            summary.medicines, summary.medicines_hint
        ));
    }
    if tracking.temperature {
        totals.push(format!(
            "🌡️ Temperature: {} ({})",
            summary.temperature, summary.temperature_hint
        ));
    }
    if !totals.is_empty() {
        lines.push(String::new());
        lines.extend(totals);
    }

    if !day_events_asc.is_empty() {
        lines.push(String::new());
        lines.push(format!("📋 Logs ({}):", day_events_asc.len()));
        for event in day_events_asc {
            let view = event_view(event, offset, now, metric, birth_date);
            let mut line = format!("- {}  {}  {}", view.when_label, view.title, view.summary);
            if event.kind == "milestone" && !view.age_at.is_empty() {
                line.push_str(&format!(" ({})", view.age_at));
            }
            if !view.note.is_empty() {
                line.push_str(&format!(" — Note: {}", view.note));
            }
            lines.push(line);
        }
    } else {
        lines.push(String::new());
        lines.push("No logs for this day.".to_string());
    }

    lines.join("\n")
}

fn format_avg_per_day(total: i64, days: i64) -> String {
    if days <= 0 {
        return "0/day".to_string();
    }
    let avg = total as f64 / days as f64;
    if (avg - avg.round()).abs() < 0.05 {
        format!("{:.0}/day", avg)
    } else {
        format!("{:.1}/day", avg)
    }
}

fn week_feed_totals(
    events: &[Event],
    week_start: i64,
    day_end: i64,
    tracking: &TrackingFlags,
) -> (i64, i64, i64) {
    let mut feeds_total = 0i64;
    let mut nursing_minutes = 0i64;
    let mut bottle_ml = 0i64;
    for event in events {
        if event.started_at < week_start || event.started_at >= day_end {
            continue;
        }
        match event.kind.as_str() {
            "nursing" if tracking.nursing => {
                feeds_total += 1;
                nursing_minutes +=
                    event.left_minutes.unwrap_or(0) + event.right_minutes.unwrap_or(0);
            }
            "bottle" if tracking.bottle => {
                feeds_total += 1;
                bottle_ml += event.amount_ml.unwrap_or(0);
            }
            _ => {}
        }
    }
    (feeds_total, nursing_minutes, bottle_ml)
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
    let mut tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let today = local_date(now, offset);
    let (day_start, day_end) = day_bounds(selected_date, offset);

    let raw_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        day_start - 14 * 86400,
        day_end + 60,
    )
    .await?;
    let day_events_asc = filter_tracked_events(
        &events_for_day(&raw_events, day_start, day_end, now),
        &tracking,
    );
    let summary = today_summary(&day_events_asc, day_start, day_end, now, metric);
    let sleep_goal_line = if tracking.sleep {
        let (day_secs, night_secs) =
            domain::day_night_sleep_secs(&day_events_asc, day_start, now);
        domain::sleep_goal_line(child, day_secs, night_secs).unwrap_or_default()
    } else {
        String::new()
    };
    let lanes = build_timeline(
        &day_events_asc,
        day_start,
        day_end,
        now,
        metric,
        offset,
        &tracking,
    );
    // The Other lane is shown when it has content (e.g. imported activities)
    // even if no "other" tracker is enabled, so keep the legend in sync.
    if lanes.iter().any(|lane| lane.name == "Other") {
        tracking.other = true;
    }

    let mut day_events_desc = day_events_asc.clone();
    day_events_desc.sort_by(|left, right| {
        right
            .started_at
            .cmp(&left.started_at)
            .then(right.id.cmp(&left.id))
    });
    let logs: Vec<EventView> = day_events_desc
        .iter()
        .map(|event| event_view(event, offset, now, metric, Some(&child.birth_date)))
        .collect();
    let total_logs = logs.len();

    let week_start_date = selected_date - Duration::days(6);
    let week_range = format!(
        "{} – {}",
        week_start_date.format("%b %-d"),
        selected_date.format("%b %-d")
    );
    let (week_start, _) = day_bounds(week_start_date, offset);
    let sleep_raw = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        week_start - 14 * 86400,
        day_end + 60,
    )
    .await?;

    let (week_feeds_total, week_nursing_minutes, week_bottle_ml) =
        week_feed_totals(&sleep_raw, week_start, day_end, &tracking);
    let week_diapers_total = if tracking.diaper {
        sleep_raw
            .iter()
            .filter(|event| {
                event.kind == "diaper"
                    && event.started_at >= week_start
                    && event.started_at < day_end
            })
            .count() as i64
    } else {
        0
    };
    let (week_pumping_total, week_pumping_volume) = if tracking.pumping {
        let events: Vec<&Event> = sleep_raw
            .iter()
            .filter(|event| {
                event.kind == "pumping"
                    && event.started_at >= week_start
                    && event.started_at < day_end
            })
            .collect();
        let total = events.len() as i64;
        let ml: i64 = events.iter().filter_map(|event| event.amount_ml).sum();
        let volume = if ml > 0 {
            domain::volume_ml_text(ml, metric)
        } else {
            String::new()
        };
        (total, volume)
    } else {
        (0, String::new())
    };
    let week_solids_total = if tracking.solids {
        sleep_raw
            .iter()
            .filter(|event| {
                event.kind == "solids"
                    && event.started_at >= week_start
                    && event.started_at < day_end
            })
            .count() as i64
    } else {
        0
    };
    let week_medicines_total = if tracking.medicine {
        sleep_raw
            .iter()
            .filter(|event| {
                event.kind == "medicine"
                    && event.started_at >= week_start
                    && event.started_at < day_end
            })
            .count() as i64
    } else {
        0
    };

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
    let (week_sleep_total, week_sleep_avg) = if tracking.sleep {
        let total_secs: i64 = (0..7)
            .map(|index| {
                let date = week_start_date + Duration::days(index);
                let (start, end) = day_bounds(date, offset);
                domain::sleep_secs_in_range(&sleep_events, start, end, now)
            })
            .sum();
        let total = if total_secs <= 0 {
            "0m".to_string()
        } else {
            domain::format_duration_short(total_secs)
        };
        let avg_secs = total_secs / 7;
        let avg = if avg_secs <= 0 {
            "0m".to_string()
        } else {
            domain::format_duration_short(avg_secs)
        };
        (total, avg)
    } else {
        (String::new(), String::new())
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
    let summary_text = build_summary_text(
        &child.name,
        selected_date,
        &tracking,
        &summary,
        &day_events_asc,
        offset,
        now,
        metric,
        Some(&child.birth_date),
    );
    let date_short = selected_date.format("%m/%d").to_string();
    let date_label = if selected_date == today_for_age {
        format!("Today · {date_short}")
    } else if selected_date + Duration::days(1) == today_for_age {
        format!("Yesterday · {date_short}")
    } else {
        format!("{} · {date_short}", selected_date.format("%a"))
    };
    Ok(ReportsView {
        date_value: selected_date.format("%Y-%m-%d").to_string(),
        date_label,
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
        sleep_goal_line,
        lanes,
        logs,
        total_logs,
        query: String::new(),
        query_encoded: String::new(),
        return_path: format!("/reports?date={}", selected_date.format("%Y-%m-%d")),
        return_path_encoded: url::form_urlencoded::byte_serialize(
            format!("/reports?date={}", selected_date.format("%Y-%m-%d")).as_bytes(),
        )
        .collect(),
        week,
        week_range,
        week_sleep_total,
        week_sleep_avg,
        week_feeds_total,
        week_feeds_avg: format_avg_per_day(week_feeds_total, 7),
        week_nursing_total: domain::format_minutes_short(week_nursing_minutes),
        week_bottle_total: domain::volume_ml_text(week_bottle_ml, metric),
        week_diapers_total,
        week_diapers_avg: format_avg_per_day(week_diapers_total, 7),
        week_pumping_total,
        week_pumping_volume,
        week_solids_total,
        week_medicines_total,
        now_pct,
        summary_text,
    })
}

pub(super) async fn reports_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    match render_reports_page(
        &state,
        &user,
        &headers,
        query.date.as_deref(),
        query.q.as_deref(),
        query.print.as_deref(),
    )
    .await
    {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

pub(super) async fn reports_export_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    match render_reports_export_page(&state, &user, &headers, query.date.as_deref()).await {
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
    print_raw: Option<&str>,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = local_date(now, offset);
    let selected_date = date_raw
        .and_then(parse_date)
        .filter(|date| *date <= today)
        .unwrap_or(today);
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
        let mut return_path = format!("/reports?date={}", view.date_value);
        let query_encoded = url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>();
        if !query.is_empty() {
            return_path.push_str("&q=");
            return_path.push_str(&query_encoded);
        }
        view.return_path = return_path.clone();
        view.return_path_encoded = url::form_urlencoded::byte_serialize(return_path.as_bytes()).collect();
        view.query_encoded = query_encoded;
        view.query = query;
    }
    let print_requested = matches!(print_raw, Some("1") | Some("true"));
    let ctx = context! {
        title => "Reports",
        active_nav => "reports",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        reports => Serde(reports),
        can_write => user.can_write(),
        today_date => today.format("%Y-%m-%d").to_string(),
        print_requested => print_requested,
    };
    let html = maybe_fragment(headers, render(state, "reports.html", ctx)?);
    Ok(Html(html).into_response())
}

async fn render_reports_export_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = local_date(now, offset);
    let selected_date = date_raw
        .and_then(parse_date)
        .filter(|date| *date <= today)
        .unwrap_or(today);
    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now);
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let reports = match selected.as_ref() {
        Some(child) => Some(build_reports_view(&conn, user, child, selected_date, offset, now).await?),
        None => None,
    };
    let ctx = context! {
        title => "Export & share",
        active_nav => "reports",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        reports => Serde(reports),
        can_write => user.can_write(),
        today_date => today.format("%Y-%m-%d").to_string(),
    };
    let html = maybe_fragment(headers, render(state, "reports_export.html", ctx)?);
    Ok(Html(html).into_response())
}


fn resolve_export_date(date_raw: Option<&str>, today: NaiveDate) -> Option<NaiveDate> {
    // No date param means "all logs". A present but invalid/future date falls
    // back to today instead of silently exporting the full history.
    match date_raw {
        Some(raw) => Some(parse_date(raw).unwrap_or(today).min(today)),
        None => None,
    }
}
fn export_filename(child_name: &str, date: Option<NaiveDate>, ext: &str) -> String {
    let cleaned: String = child_name
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_lowercase() } else { '-' })
        .collect();
    let cleaned = cleaned
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = if cleaned.is_empty() {
        "openberry".to_string()
    } else {
        format!("openberry-{cleaned}")
    };
    match date {
        Some(date) => format!("{base}-logs-{}.{ext}", date.format("%Y-%m-%d")),
        None => format!("{base}-logs.{ext}"),
    }
}

pub(super) async fn export_csv(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    match render_export_csv(&state, &user, &headers, query.date.as_deref()).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_csv(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
) -> Result<Response, AppError> {
    let offset = tz_offset(headers);
    let today = local_date(auth::now_ts(), offset);
    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let selected_date = resolve_export_date(date_raw, today);
    let events = if let Some(selected_date) = selected_date {
        let (day_start, day_end) = day_bounds(selected_date, offset);
        let raw = db::events_in_range(
            &conn,
            user.family_id,
            child.id,
            day_start - 14 * 86400,
            day_end + 60,
        )
        .await?;
        let now = auth::now_ts();
        filter_tracked_events(&events_for_day(&raw, day_start, day_end, now), &tracking)
    } else {
        filter_tracked_events(
            &db::events_for_child(&conn, user.family_id, child.id).await?,
            &tracking,
        )
    };
    let body = domain::events_csv(&events, offset, user.is_metric());
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "text/csv; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!(
            "attachment; filename=\"{}\"",
            export_filename(&child.name, selected_date, "csv")
        ),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

#[derive(Serialize)]
struct ExportEvent {
    id: i64,
    kind: String,
    started_at: i64,
    started_at_utc: String,
    started_at_local: String,
    ended_at: Option<i64>,
    ended_at_utc: Option<String>,
    ended_at_local: Option<String>,
    duration_seconds: Option<i64>,
    amount_ml: Option<i64>,
    duration_minutes: Option<i64>,
    left_minutes: Option<i64>,
    right_minutes: Option<i64>,
    label: Option<String>,
    dose: Option<String>,
    subtype: Option<String>,
    note: Option<String>,
    weight_g: Option<i64>,
    height_mm: Option<i64>,
    head_mm: Option<i64>,
    temperature_c: Option<f64>,
    created_by: String,
}

fn utc_rfc3339(ts: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

fn export_events_json(events: &[Event], offset: i32) -> String {
    let items: Vec<ExportEvent> = events
        .iter()
        .map(|event| ExportEvent {
            id: event.id,
            kind: event.kind.clone(),
            started_at: event.started_at,
            started_at_utc: utc_rfc3339(event.started_at),
            started_at_local: domain::format_local_input(event.started_at, offset),
            ended_at: event.ended_at,
            ended_at_utc: event.ended_at.map(utc_rfc3339),
            ended_at_local: event.ended_at.map(|ts| domain::format_local_input(ts, offset)),
            duration_seconds: domain::event_duration_seconds(event),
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
            created_by: event.created_by_name.clone(),
        })
        .collect();
    serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
}

pub(super) async fn export_json(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    match render_export_json(&state, &user, &headers, query.date.as_deref()).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_json(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
) -> Result<Response, AppError> {
    let offset = tz_offset(headers);
    let today = local_date(auth::now_ts(), offset);
    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let selected_date = resolve_export_date(date_raw, today);
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let events = if let Some(selected_date) = selected_date {
        let (day_start, day_end) = day_bounds(selected_date, offset);
        let raw = db::events_in_range(
            &conn,
            user.family_id,
            child.id,
            day_start - 14 * 86400,
            day_end + 60,
        )
        .await?;
        let now = auth::now_ts();
        filter_tracked_events(&events_for_day(&raw, day_start, day_end, now), &tracking)
    } else {
        filter_tracked_events(
            &db::events_for_child(&conn, user.family_id, child.id).await?,
            &tracking,
        )
    };
    let body = export_events_json(&events, offset);
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!(
            "attachment; filename=\"{}\"",
            export_filename(&child.name, selected_date, "json")
        ),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

pub(super) async fn export_summary_txt(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    match render_export_summary_txt(&state, &user, &headers, query.date.as_deref()).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_summary_txt(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = local_date(now, offset);
    let selected_date = date_raw
        .and_then(parse_date)
        .filter(|date| *date <= today)
        .unwrap_or(today);

    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };

    let reports = build_reports_view(&conn, user, &child, selected_date, offset, now).await?;
    let mut response = (StatusCode::OK, reports.summary_text).into_response();
    set_header(&mut response, "content-type", "text/plain; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!(
            "attachment; filename=\"{}\"",
            export_filename(&child.name, Some(selected_date), "txt")
        ),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::{build_summary_text, export_events_json, export_filename, query_matches};
    use crate::db::Event;
    use crate::domain::{events_csv, filter_tracked_events, TodaySummary, TrackingFlags};
    use chrono::NaiveDate;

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
        assert_eq!(export_filename("Berry", None, "csv"), "openberry-berry-logs.csv");
        assert_eq!(
            export_filename("Anne Marie / O'Neil", None, "csv"),
            "openberry-anne-marie-o-neil-logs.csv"
        );
        assert_eq!(export_filename("   ", None, "csv"), "openberry-logs.csv");
    }

    #[test]
    fn export_filename_includes_date_when_scoped() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        assert_eq!(
            export_filename("Berry", Some(date), "csv"),
            "openberry-berry-logs-2026-12-24.csv"
        );
    }

    #[test]
    fn resolve_export_date_preserves_all_logs_and_falls_back_for_bad_date() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        assert_eq!(super::resolve_export_date(None, today), None);
        assert_eq!(
            super::resolve_export_date(Some("2026-12-20"), today),
            NaiveDate::from_ymd_opt(2026, 12, 20)
        );
        // Invalid or future dates fall back to today (never all-time export).
        assert_eq!(
            super::resolve_export_date(Some("not-a-date"), today),
            Some(today)
        );
        assert_eq!(
            super::resolve_export_date(Some("2099-01-01"), today),
            Some(today)
        );
    }

    #[test]
    fn export_filename_supports_json_extension() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        assert_eq!(
            export_filename("Berry", Some(date), "json"),
            "openberry-berry-logs-2026-12-24.json"
        );
        assert_eq!(export_filename("Berry", None, "json"), "openberry-berry-logs.json");
    }

    #[test]
    fn export_events_json_includes_key_fields() {
        let events = vec![Event {
            id: 7,
            kind: "bottle".to_string(),
            started_at: 1_766_263_200,
            amount_ml: Some(120),
            note: Some("after nap".to_string()),
            created_by_name: "Sam".to_string(),
            ..Default::default()
        }];
        let json = export_events_json(&events, 0);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value[0]["id"], 7);
        assert_eq!(value[0]["kind"], "bottle");
        assert_eq!(value[0]["amount_ml"], 120);
        assert_eq!(value[0]["note"], "after nap");
        assert_eq!(value[0]["created_by"], "Sam");
        assert_eq!(value[0]["started_at_utc"], "2025-12-20T20:40:00Z");
    }

    #[test]
    fn export_hides_untracked_kinds() {
        let tracking = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let events = vec![
            Event {
                id: 1,
                family_id: 1,
                child_id: 1,
                kind: "sleep".to_string(),
                started_at: 1_700_000_000,
                ended_at: Some(1_700_003_600),
                created_by: 1,
                created_at: 1_700_000_000,
                created_by_name: "Caregiver".to_string(),
                ..Default::default()
            },
            Event {
                id: 2,
                family_id: 1,
                child_id: 1,
                kind: "diaper".to_string(),
                started_at: 1_700_000_100,
                created_by: 1,
                created_at: 1_700_000_100,
                created_by_name: "Caregiver".to_string(),
                ..Default::default()
            },
        ];
        let filtered = filter_tracked_events(&events, &tracking);
        let csv = events_csv(&filtered, 0, true);
        assert!(csv.contains("sleep"));
        assert!(!csv.contains("diaper"));
    }

    #[test]
    fn export_json_hides_untracked_kinds() {
        let tracking = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let events = vec![
            Event {
                id: 1,
                family_id: 1,
                child_id: 1,
                kind: "sleep".to_string(),
                started_at: 1_700_000_000,
                ended_at: Some(1_700_003_600),
                created_by: 1,
                created_at: 1_700_000_000,
                created_by_name: "Caregiver".to_string(),
                ..Default::default()
            },
            Event {
                id: 2,
                family_id: 1,
                child_id: 1,
                kind: "diaper".to_string(),
                started_at: 1_700_000_100,
                created_by: 1,
                created_at: 1_700_000_100,
                created_by_name: "Caregiver".to_string(),
                ..Default::default()
            },
        ];
        let filtered = filter_tracked_events(&events, &tracking);
        let json = export_events_json(&filtered, 0);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value.as_array().unwrap().len(), 1);
        assert_eq!(value[0]["kind"], "sleep");
        assert!(!json.contains("\"diaper\""));
    }

    #[test]
    fn week_feed_totals_respect_individual_tracking() {
        let events = vec![
            Event {
                id: 1,
                kind: "nursing".to_string(),
                started_at: 100,
                left_minutes: Some(10),
                right_minutes: Some(5),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "bottle".to_string(),
                started_at: 200,
                amount_ml: Some(120),
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "nursing".to_string(),
                started_at: 300,
                left_minutes: Some(7),
                right_minutes: Some(0),
                ..Default::default()
            },
        ];

        let nursing_only = TrackingFlags::from_kinds(&["nursing".to_string()]);
        let (feeds, nursing_min, bottle_ml) = super::week_feed_totals(&events, 0, 1000, &nursing_only);
        assert_eq!(feeds, 2);
        assert_eq!(nursing_min, 22);
        assert_eq!(bottle_ml, 0);

        let bottle_only = TrackingFlags::from_kinds(&["bottle".to_string()]);
        let (feeds, nursing_min, bottle_ml) = super::week_feed_totals(&events, 0, 1000, &bottle_only);
        assert_eq!(feeds, 1);
        assert_eq!(nursing_min, 0);
        assert_eq!(bottle_ml, 120);

        let both = TrackingFlags::from_kinds(&["nursing".to_string(), "bottle".to_string()]);
        let (feeds, nursing_min, bottle_ml) = super::week_feed_totals(&events, 0, 1000, &both);
        assert_eq!(feeds, 3);
        assert_eq!(nursing_min, 22);
        assert_eq!(bottle_ml, 120);
    }

    #[test]
    fn build_summary_text_includes_longest_sleep() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let tracking = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let (day_start, day_end) = crate::domain::day_bounds(date, 0);
        let events = vec![
            Event {
                id: 1,
                kind: "sleep".to_string(),
                started_at: day_start + 3600,
                ended_at: Some(day_start + 7200), // 1h
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "sleep".to_string(),
                started_at: day_start + 10_800,
                ended_at: Some(day_start + 14_400), // 1h
                ..Default::default()
            },
        ];
        // summary comes from domain::today_summary(), which includes longest/last in the hint
        let summary = crate::domain::today_summary(&events, day_start, day_end, day_end, true);
        let text = build_summary_text("Berry", date, &tracking, &summary, &events, 0, day_end, true, None);
        assert!(text.contains("😴 Sleep: 2h ("));
        assert!(text.contains("2 sleeps"));
        assert!(text.contains("longest 1h"));

        let empty: Vec<Event> = vec![];
        let none_summary = crate::domain::today_summary(&empty, day_start, day_end, day_end, true);
        let no_sleep = build_summary_text("Berry", date, &tracking, &none_summary, &empty, 0, day_end, true, None);
        assert!(no_sleep.contains("😴 Sleep: 0m (no sleeps yet)"));
        assert!(!no_sleep.contains("longest"));
    }

    #[test]
    fn build_summary_text_includes_milestone_age() {
        let date = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        let tracking = TrackingFlags::from_kinds(&["milestone".to_string()]);
        let (day_start, day_end) = crate::domain::day_bounds(date, 0);
        let events = vec![Event {
            id: 1,
            kind: "milestone".to_string(),
            started_at: day_start + 3600,
            label: Some("First smile".to_string()),
            ..Default::default()
        }];
        let summary = crate::domain::today_summary(&events, day_start, day_end, day_end, true);
        let text = build_summary_text("Berry", date, &tracking, &summary, &events, 0, day_end, true, Some("2026-01-01"));
        assert!(text.contains("📋 Logs (1):"));
        assert!(text.contains("First smile"));
        assert!(text.contains("(2 wk old)"));
    }
}
