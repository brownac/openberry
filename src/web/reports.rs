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
    pub(crate) week: Vec<DayBar>,
    pub(crate) week_sleep_total: String,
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
) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("{} — {}", child_name, format_date_long(date)));

    let mut totals: Vec<String> = Vec::new();
    if tracking.sleep {
        totals.push(format!("Sleep: {} ({})", summary.sleep, summary.sleep_hint));
    }
    if tracking.feeds {
        totals.push(format!("Feeds: {} ({})", summary.feeds, summary.feeds_hint));
    }
    if tracking.diaper {
        totals.push(format!("Diapers: {} ({})", summary.diapers, summary.diapers_hint));
    }
    if tracking.pumping {
        totals.push(format!(
            "Pumping: {} ({})",
            summary.pumping, summary.pumping_hint
        ));
    }
    if !totals.is_empty() {
        lines.push(String::new());
        lines.extend(totals);
    }

    if !day_events_asc.is_empty() {
        lines.push(String::new());
        lines.push("Logs:".to_string());
        for event in day_events_asc {
            let view = event_view(event, offset, now, metric);
            let mut line = format!("- {}  {}  {}", view.when_label, view.title, view.summary);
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
    let logs = day_events_desc
        .iter()
        .map(|event| event_view(event, offset, now, metric))
        .collect();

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
    let week_sleep_total = if tracking.sleep {
        let total_secs: i64 = (0..7)
            .map(|index| {
                let date = week_start_date + Duration::days(index);
                let (start, end) = day_bounds(date, offset);
                domain::sleep_secs_in_range(&sleep_events, start, end, now)
            })
            .sum();
        if total_secs <= 0 {
            "0m".to_string()
        } else {
            domain::format_duration_short(total_secs)
        }
    } else {
        String::new()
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
    );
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
        week,
        week_sleep_total,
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
    match render_reports_page(&state, &user, &headers, query.date.as_deref()).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_reports_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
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
    let reports = match selected.as_ref() {
        Some(child) => Some(build_reports_view(&conn, user, child, selected_date, offset, now).await?),
        None => None,
    };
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

fn export_filename(child_name: &str, date: Option<NaiveDate>) -> String {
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
        Some(date) => format!("{base}-logs-{}.csv", date.format("%Y-%m-%d")),
        None => format!("{base}-logs.csv"),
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
    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let selected_date = date_raw.and_then(parse_date);
    let events = if let Some(selected_date) = selected_date {
        let (day_start, day_end) = day_bounds(selected_date, offset);
        let raw = db::events_in_range(
            &conn,
            user.family_id,
            child.id,
            day_start - 2 * 86400,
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
            export_filename(&child.name, selected_date)
        ),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::export_filename;
    use crate::db::Event;
    use crate::domain::{events_csv, filter_tracked_events, TrackingFlags};
    use chrono::NaiveDate;

    #[test]
    fn export_filename_is_plain_ascii() {
        assert_eq!(export_filename("Berry", None), "openberry-berry-logs.csv");
        assert_eq!(
            export_filename("Anne Marie / O'Neil", None),
            "openberry-anne-marie-o-neil-logs.csv"
        );
        assert_eq!(export_filename("   ", None), "openberry-logs.csv");
    }

    #[test]
    fn export_filename_includes_date_when_scoped() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        assert_eq!(
            export_filename("Berry", Some(date)),
            "openberry-berry-logs-2026-12-24.csv"
        );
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
}
