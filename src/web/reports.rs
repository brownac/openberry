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
use super::insights::build_insights_view;
use super::AppState;
use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child, Event};
use crate::domain::{
    self, build_timeline, build_week_bars, child_views, day_bounds_with_start, day_window_label,
    event_view, events_for_day, filter_tracked_events, format_date_long, logical_local_date,
    parse_date, today_summary, tz_offset, DayBar, EventView, TimelineLane, TodaySummary,
    TrackingFlags,
};

#[derive(Deserialize, Default)]
pub(super) struct ReportQuery {
    date: Option<String>,
    q: Option<String>,
    kind: Option<String>,
    all: Option<String>,
    print: Option<String>,
    days: Option<String>,
    // Visit range params (used by the export page's visit section).
    range: Option<String>,
    start: Option<String>,
    end: Option<String>,
    // Format for the unified /export form.
    format: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ReportKindOption {
    pub(crate) value: String,
    pub(crate) label: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct GlobalSearchResult {
    pub(crate) log: EventView,
    pub(crate) date_label: String,
    pub(crate) day_url: String,
    pub(crate) date_value: String,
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
    pub(crate) sleep_longest: String,
    pub(crate) sleep_goal_line: String,
    pub(crate) feed_goal_line: String,
    pub(crate) bottle_breakdown: Vec<BottleBreakdownRow>,
    pub(crate) lanes: Vec<TimelineLane>,
    pub(crate) logs: Vec<EventView>,
    pub(crate) total_logs: usize,
    pub(crate) query: String,
    pub(crate) query_encoded: String,
    pub(crate) kind: String,
    pub(crate) kind_encoded: String,
    pub(crate) kind_options: Vec<ReportKindOption>,
    pub(crate) search_all: bool,
    pub(crate) global_results: Vec<GlobalSearchResult>,
    pub(crate) global_total: usize,
    pub(crate) global_truncated: bool,
    pub(crate) return_path: String,
    pub(crate) return_path_encoded: String,
    pub(crate) week: Vec<DayBar>,
    pub(crate) week_range: String,
    pub(crate) week_sleep_total: String,
    pub(crate) week_sleep_avg: String,
    pub(crate) week_sleep_avg_session: String,
    pub(crate) week_sleep_longest: String,
    pub(crate) week_feeds_total: i64,
    pub(crate) week_feeds_avg: String,
    pub(crate) week_nursing_total: String,
    pub(crate) week_bottle_count: i64,
    pub(crate) week_bottle_volume: String,
    pub(crate) week_bottle_breakdown: Vec<BottleBreakdownRow>,
    pub(crate) week_diapers_total: i64,
    pub(crate) week_diapers_avg: String,
    pub(crate) week_diapers_wet: i64,
    pub(crate) week_diapers_dirty: i64,
    pub(crate) week_pumping_total: i64,
    pub(crate) week_pumping_volume: String,
    pub(crate) week_solids_total: i64,
    pub(crate) week_solids_avg: String,
    pub(crate) week_medicines_total: i64,
    pub(crate) week_medicines_avg: String,
    pub(crate) week_vaccinations_total: i64,
    pub(crate) week_vaccinations_avg: String,
    pub(crate) now_pct: Option<String>,
    pub(crate) has_events: bool,
    pub(crate) summary_text: String,
    /// Non-empty when the family uses a non-midnight day boundary (e.g. "4:00 AM – 4:00 AM").
    pub(crate) day_window_label: String,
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
    sleep_goal_line: &str,
    feed_goal_line: &str,
    sleep_longest: &str,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(i18n::trf(
        "reports.child_date",
        &[("child", child_name.to_string()), ("date", format_date_long(date))],
    ));

    let mut totals: Vec<String> = Vec::new();
    if tracking.sleep {
        totals.push(i18n::trf(
            "common.sleep_value_hint",
            &[
                ("value", summary.sleep.clone()),
                ("hint", summary.sleep_hint.clone()),
            ],
        ));
        if !sleep_goal_line.is_empty() {
            totals.push(i18n::trf(
                "common.goal_goal",
                &[("goal", sleep_goal_line.to_string())],
            ));
        }
        if !sleep_longest.is_empty() && sleep_longest != i18n::tr("domain.0m") {
            totals.push(i18n::trf(
                "reports.longest_stretch",
                &[("duration", sleep_longest.to_string())],
            ));
        }
    }
    if tracking.feeds {
        totals.push(i18n::trf(
            "common.feeds_value_hint",
            &[
                ("value", summary.feeds.clone()),
                ("hint", summary.feeds_hint.clone()),
            ],
        ));
        if !feed_goal_line.is_empty() {
            totals.push(i18n::trf(
                "common.bottle_goal_goal",
                &[("goal", feed_goal_line.to_string())],
            ));
        }
        if tracking.bottle {
            for row in bottle_breakdown_for_events(day_events_asc, metric) {
                totals.push(row.text);
            }
        }
    }
    if tracking.diaper {
        totals.push(i18n::trf(
            "common.diapers_value_hint",
            &[
                ("value", summary.diapers.clone()),
                ("hint", summary.diapers_hint.clone()),
            ],
        ));
    }
    if tracking.pumping {
        totals.push(i18n::trf(
            "common.pumping_value_hint",
            &[
                ("value", summary.pumping.clone()),
                ("hint", summary.pumping_hint.clone()),
            ],
        ));
    }
    if tracking.solids {
        totals.push(i18n::trf(
            "common.solids_value_hint",
            &[
                ("value", summary.solids.clone()),
                ("hint", summary.solids_hint.clone()),
            ],
        ));
    }
    if tracking.medicine {
        totals.push(i18n::trf(
            "common.medicine_value_hint",
            &[
                ("value", summary.medicines.clone()),
                ("hint", summary.medicines_hint.clone()),
            ],
        ));
    }
    if tracking.vaccination {
        totals.push(i18n::trf(
            "common.vaccinations_value_hint",
            &[
                ("value", summary.vaccinations.clone()),
                ("hint", summary.vaccinations_hint.clone()),
            ],
        ));
    }
    if tracking.temperature {
        totals.push(i18n::trf(
            "common.temperature_value_hint",
            &[
                ("value", summary.temperature.clone()),
                ("hint", summary.temperature_hint.clone()),
            ],
        ));
    }
    if !totals.is_empty() {
        lines.push(String::new());
        lines.extend(totals);
    } else if !tracking.any {
        lines.push(i18n::tr("common.no_trackers_enabled"));
    }

    if !day_events_asc.is_empty() {
        lines.push(String::new());
        lines.push(i18n::trf(
            "reports.logs_count",
            &[("count", day_events_asc.len().to_string())],
        ));
        for event in day_events_asc {
            let view = event_view(event, offset, now, metric, birth_date, None);
            let mut line = i18n::trf(
                "reports.when_title_summary",
                &[
                    ("when", view.when_label.clone()),
                    ("title", view.title.clone()),
                    ("summary", view.summary.clone()),
                ],
            );
            if event.kind == "milestone" && !view.age_at.is_empty() {
                line.push_str(&i18n::trf(
                    "reports.age",
                    &[("age", view.age_at.clone())],
                ));
            }
            if !view.note.is_empty() {
                let note = view.note.replace("\r\n", " ").replace(['\n', '\r'], " ");
                line.push_str(&i18n::trf("reports.note_note", &[("note", note)]));
            }
            lines.push(line);
        }
    } else {
        lines.push(String::new());
        lines.push(i18n::tr("reports.no_logs_for_this_day"));
    }

    lines.join("\n")
}

fn has_other_lane_events(events: &[Event]) -> bool {
    events.iter().any(|e| {
        !matches!(
            e.kind.as_str(),
            "sleep" | "nursing" | "bottle" | "solids" | "diaper"
        )
    })
}

fn format_avg_per_day(total: i64, days: i64) -> String {
    if days <= 0 {
        return i18n::tr("reports.0_day");
    }
    let avg = total as f64 / days as f64;
    let value = if (avg - avg.round()).abs() < 0.05 {
        format!("{:.0}", avg)
    } else {
        format!("{:.1}", avg)
    };
    i18n::trf("reports.value_day", &[("value", value)])
}

fn week_feed_totals(
    events: &[Event],
    week_start: i64,
    day_end: i64,
    tracking: &TrackingFlags,
) -> (i64, i64, i64, i64) {
    let mut feeds_total = 0i64;
    let mut nursing_minutes = 0i64;
    let mut bottle_count = 0i64;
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
                bottle_count += 1;
                bottle_ml += event.amount_ml.unwrap_or(0);
            }
            _ => {}
        }
    }
    (feeds_total, nursing_minutes, bottle_count, bottle_ml)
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
    let day_start_hour = user.day_start_hour();
    let today = logical_local_date(now, offset, day_start_hour);
    let (day_start, day_end) = day_bounds_with_start(selected_date, offset, day_start_hour);
    let display_now = now.min(day_end);

    let raw_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        day_start - 14 * 86400,
        day_end + 60,
    )
    .await?;
    let day_events_asc = filter_tracked_events(
        &events_for_day(&raw_events, day_start, day_end, display_now),
        &tracking,
    );
    let summary = today_summary(&day_events_asc, day_start, day_end, display_now, metric);
    let sleep_goal_line = if tracking.sleep {
        let (day_secs, night_secs) =
            domain::day_night_sleep_secs(&day_events_asc, day_start, display_now, day_start_hour);
        domain::sleep_goal_line(child, day_secs, night_secs).unwrap_or_default()
    } else {
        String::new()
    };
    let feed_goal_line = if tracking.bottle {
        let bottle_ml_today = domain::bottle_ml_in_range(&day_events_asc, day_start, day_end);
        domain::feed_goal_line(child, bottle_ml_today, metric).unwrap_or_default()
    } else {
        String::new()
    };
    let sleep_longest = if tracking.sleep {
        let secs = domain::longest_sleep_secs_in_range(&day_events_asc, day_start, day_end, display_now);
        if secs > 0 {
            domain::format_duration_short(secs)
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    let bottle_breakdown = if tracking.bottle {
        bottle_breakdown_for_events(&day_events_asc, metric)
    } else {
        Vec::new()
    };
    let lanes = build_timeline(
        &day_events_asc,
        day_start,
        day_end,
        display_now,
        metric,
        offset,
        &tracking,
    );
    // The Other lane is shown when it has content (e.g. imported activities)
    // even if no "other" tracker is enabled, so keep the legend in sync.
    if has_other_lane_events(&day_events_asc) {
        tracking.other = true;
    }

    let mut day_events_desc = day_events_asc.clone();
    day_events_desc.sort_by(|left, right| {
        right
            .started_at
            .cmp(&left.started_at)
            .then(right.id.cmp(&left.id))
    });
    let log_ids: Vec<i64> = day_events_desc.iter().map(|e| e.id).collect();
    let photo_map = db::attachment_photo_ids_for_events(conn, user.family_id, &log_ids)
        .await
        .unwrap_or_default();
    let logs: Vec<EventView> = day_events_desc
        .iter()
        .map(|event| {
            event_view(
                event,
                offset,
                display_now,
                metric,
                Some(&child.birth_date),
                photo_map.get(&event.id).copied(),
            )
        })
        .collect();
    let total_logs = logs.len();

    let week_start_date = selected_date - Duration::days(6);
    let week_range = format!(
        "{} – {}",
        week_start_date.format("%b %-d"),
        selected_date.format("%b %-d")
    );
    let (week_start, _) = day_bounds_with_start(week_start_date, offset, day_start_hour);
    let sleep_raw = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        week_start - 14 * 86400,
        day_end + 60,
    )
    .await?;

    let (week_feeds_total, week_nursing_minutes, week_bottle_count, week_bottle_ml) =
        week_feed_totals(&sleep_raw, week_start, day_end, &tracking);
    let week_bottle_breakdown = if tracking.bottle {
        let week_bottles: Vec<Event> = sleep_raw
            .iter()
            .filter(|event| {
                event.kind == "bottle"
                    && event.started_at >= week_start
                    && event.started_at < day_end
            })
            .cloned()
            .collect();
        bottle_breakdown_for_events(&week_bottles, metric)
    } else {
        Vec::new()
    };
    let (week_diapers_total, week_diapers_wet, week_diapers_dirty) = if tracking.diaper {
        let week_diapers: Vec<&Event> = sleep_raw
            .iter()
            .filter(|event| {
                event.kind == "diaper"
                    && event.started_at >= week_start
                    && event.started_at < day_end
            })
            .collect();
        let wet = week_diapers
            .iter()
            .filter(|event| matches!(event.subtype.as_deref(), Some("wet") | Some("both")))
            .count() as i64;
        let dirty = week_diapers
            .iter()
            .filter(|event| matches!(event.subtype.as_deref(), Some("dirty") | Some("both")))
            .count() as i64;
        (week_diapers.len() as i64, wet, dirty)
    } else {
        (0, 0, 0)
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
    let week_vaccinations_total = if tracking.vaccination {
        sleep_raw
            .iter()
            .filter(|event| {
                event.kind == "vaccination"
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
            display_now,
            Some(selected_date),
            day_start_hour,
        )
    } else {
        Vec::new()
    };
    let (week_sleep_total, week_sleep_avg, week_sleep_avg_session, week_sleep_longest) = if tracking.sleep {
        let total_secs: i64 = (0..7)
            .map(|index| {
                let date = week_start_date + Duration::days(index);
                let (start, end) = day_bounds_with_start(date, offset, user.day_start_hour());
                domain::sleep_secs_in_range(&sleep_events, start, end, display_now)
            })
            .sum();
        let total = if total_secs <= 0 {
            i18n::tr("domain.0m")
        } else {
            domain::format_duration_short(total_secs)
        };
        let avg_secs = total_secs / 7;
        let avg = if avg_secs <= 0 {
            i18n::tr("domain.0m")
        } else {
            domain::format_duration_short(avg_secs)
        };
        let completed_durations: Vec<i64> = sleep_events
            .iter()
            .filter(|event| event.started_at >= week_start && event.started_at < day_end)
            .filter_map(|event| event.ended_at.map(|end| (end - event.started_at).max(0)))
            .filter(|secs| *secs > 0)
            .collect();
        let avg_session = if completed_durations.is_empty() {
            i18n::tr("domain.0m")
        } else {
            let avg_session_secs =
                completed_durations.iter().sum::<i64>() / completed_durations.len() as i64;
            if avg_session_secs <= 0 {
                i18n::tr("domain.0m")
            } else {
                domain::format_duration_short(avg_session_secs)
            }
        };
        let longest_secs = domain::longest_sleep_secs_in_range(&sleep_events, week_start, day_end, display_now);
        let longest = if longest_secs <= 0 {
            i18n::tr("domain.0m")
        } else {
            domain::format_duration_short(longest_secs)
        };
        (total, avg, avg_session, longest)
    } else {
        (String::new(), String::new(), String::new(), String::new())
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

    let today_for_age = logical_local_date(now, offset, user.day_start_hour());
    let summary_text = build_summary_text(
        &child.name,
        selected_date,
        &tracking,
        &summary,
        &day_events_asc,
        offset,
        display_now,
        metric,
        Some(&child.birth_date),
        &sleep_goal_line,
        &feed_goal_line,
        &sleep_longest,
    );
    let date_short = selected_date.format("%m/%d").to_string();
    let date_label = if selected_date == today_for_age {
        i18n::trf("reports.today_date", &[("date", date_short)])
    } else if selected_date + Duration::days(1) == today_for_age {
        i18n::trf("reports.yesterday_date", &[("date", date_short)])
    } else {
        i18n::trf(
            "reports.weekday_date",
            &[
                ("weekday", domain::format_weekday_short(selected_date)),
                ("date", date_short),
            ],
        )
    };
    let kind_options = report_kind_options(&logs);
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
        sleep_longest,
        sleep_goal_line,
        feed_goal_line,
        bottle_breakdown,
        lanes,
        logs,
        total_logs,
        query: String::new(),
        query_encoded: String::new(),
        kind: String::new(),
        kind_encoded: String::new(),
        kind_options,
        search_all: false,
        global_results: Vec::new(),
        global_total: 0,
        global_truncated: false,
        return_path: format!("/reports?date={}", selected_date.format("%Y-%m-%d")),
        return_path_encoded: url::form_urlencoded::byte_serialize(
            format!("/reports?date={}", selected_date.format("%Y-%m-%d")).as_bytes(),
        )
        .collect(),
        week,
        week_range,
        week_sleep_total,
        week_sleep_avg,
        week_sleep_avg_session,
        week_sleep_longest,
        week_feeds_total,
        week_feeds_avg: format_avg_per_day(week_feeds_total, 7),
        week_nursing_total: domain::format_minutes_short(week_nursing_minutes),
        week_bottle_count,
        week_bottle_volume: if week_bottle_ml > 0 {
            domain::volume_ml_text(week_bottle_ml, metric)
        } else {
            String::new()
        },
        week_bottle_breakdown,
        week_diapers_total,
        week_diapers_avg: format_avg_per_day(week_diapers_total, 7),
        week_diapers_wet,
        week_diapers_dirty,
        week_pumping_total,
        week_pumping_volume,
        week_solids_total,
        week_solids_avg: format_avg_per_day(week_solids_total, 7),
        week_medicines_total,
        week_medicines_avg: format_avg_per_day(week_medicines_total, 7),
        week_vaccinations_total,
        week_vaccinations_avg: format_avg_per_day(week_vaccinations_total, 7),
        now_pct,
        summary_text,
        day_window_label: day_window_label(day_start_hour),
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
        query.kind.as_deref(),
        query.all.as_deref(),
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
    match render_reports_export_page(
        &state,
        &user,
        &headers,
        query.date.as_deref(),
        query.range.as_deref(),
        query.start.as_deref(),
        query.end.as_deref(),
    )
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

#[cfg(test)]
mod global_search_tests {
    use super::*;

    fn sample_event(id: i64, kind: &str, started_at: i64, note: &str) -> Event {
        Event {
            id,
            family_id: 1,
            child_id: 10,
            kind: kind.to_string(),
            started_at,
            ended_at: None,
            left_minutes: None,
            right_minutes: None,
            amount_ml: Some(120),
            duration_minutes: None,
            label: None,
            dose: None,
            subtype: None,
            note: Some(note.to_string()),
            weight_g: None,
            height_mm: None,
            head_mm: None,
            temperature_c: None,
            created_by: 1,
            created_at: started_at,
            created_by_name: "Caregiver".to_string(),
        }
    }

    #[test]
    fn global_search_limit_is_positive() {
        assert!(GLOBAL_SEARCH_LIMIT >= 50);
    }

    #[test]
    fn global_search_matches_events_across_dates_and_orders_newest_first() {
        let now = 1_700_000_000i64;
        let events = vec![
            sample_event(1, "bottle", now - 2 * 86400, "rash"),
            sample_event(2, "bottle", now - 3600, "tylenol"),
            sample_event(3, "diaper", now - 60, "rash cream"),
        ];
        let tracking = TrackingFlags::from_kinds(&["bottle".to_string(), "diaper".to_string()]);
        let metric = false;
        let birth = "2025-01-15";
        let mut matched = Vec::new();
        for event in events.iter().filter(|event| tracking.contains(&event.kind) && event.started_at <= now) {
            let view = event_view(event, 0, now, metric, Some(birth), None);
            if log_matches_query(&view, "rash") {
                matched.push(event.id);
            }
        }
        matched.sort_by(|a, b| b.cmp(a));
        assert_eq!(matched, vec![3, 1]);
    }
}

/// Maximum number of cross-day search results returned to the page. The
/// total match count is still reported so caregivers know when results are
/// truncated.
pub(crate) const GLOBAL_SEARCH_LIMIT: usize = 100;

async fn build_global_search_results(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    now: i64,
    query: &str,
    kind: &str,
) -> Result<(Vec<GlobalSearchResult>, usize), AppError> {
    let metric = user.is_metric();
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let day_start_hour = user.day_start_hour();
    let mut events: Vec<Event> = db::events_for_child(conn, user.family_id, child.id)
        .await?
        .into_iter()
        .filter(|event| tracking.contains(&event.kind) && event.started_at <= now)
        .collect();
    if !kind.is_empty() {
        events.retain(|event| event.kind == kind);
    }
    events.sort_by(|left, right| {
        right
            .started_at
            .cmp(&left.started_at)
            .then(right.id.cmp(&left.id))
    });
    let mut matched: Vec<(Event, EventView)> = Vec::new();
    for event in events {
        let view = event_view(&event, offset, now, metric, Some(&child.birth_date), None);
        if query.is_empty() || log_matches_query(&view, query) {
            matched.push((event, view));
        }
    }
    let total = matched.len();
    matched.truncate(GLOBAL_SEARCH_LIMIT);
    let ids: Vec<i64> = matched.iter().map(|(_, view)| view.id).collect();
    let photo_map = db::attachment_photo_ids_for_events(conn, user.family_id, &ids)
        .await
        .unwrap_or_default();
    let results = matched
        .into_iter()
        .map(|(event, mut view)| {
            view.photo_id = photo_map.get(&event.id).copied();
            let date = logical_local_date(event.started_at, offset, day_start_hour);
            GlobalSearchResult {
                log: view,
                date_label: format_date_long(date),
                day_url: format!("/reports?date={}", date.format("%Y-%m-%d")),
                date_value: date.format("%Y-%m-%d").to_string(),
            }
        })
        .collect();
    Ok((results, total))
}

fn normalize_kind_filter(raw: Option<&str>) -> String {
    let kind = raw.unwrap_or("").trim();
    if kind.is_empty() {
        return String::new();
    }
    if db::TRACKABLE_KINDS.iter().any(|k| *k == kind) {
        kind.to_string()
    } else {
        String::new()
    }
}

fn kind_label(kind: &str) -> String {
    match kind {
        "sleep" => i18n::tr("tracker.sleep"),
        "nursing" => i18n::tr("tracker.nursing"),
        "bottle" => i18n::tr("tracker.bottle"),
        "diaper" => i18n::tr("tracker.diaper"),
        "pumping" => i18n::tr("tracker.pumping"),
        "solids" => i18n::tr("tracker.solids"),
        "growth" => i18n::tr("tracker.growth"),
        "medicine" => i18n::tr("tracker.medicine"),
        "temperature" => i18n::tr("tracker.temperature"),
        "vaccination" => i18n::tr("tracker.vaccination"),
        "milestone" => i18n::tr("tracker.milestone"),
        "activity" => i18n::tr("tracker.activity"),
        _ => kind.to_string(),
    }
}

fn report_kind_options(logs: &[EventView]) -> Vec<ReportKindOption> {
    let mut options: Vec<ReportKindOption> = Vec::new();
    for kind in db::TRACKABLE_KINDS.iter() {
        if logs.iter().any(|log| log.kind == *kind) && !options.iter().any(|o| o.value == *kind) {
            options.push(ReportKindOption {
                value: (*kind).to_string(),
                label: kind_label(kind),
            });
        }
    }
    for log in logs {
        if !options.iter().any(|o| o.value == log.kind) {
            options.push(ReportKindOption {
                value: log.kind.clone(),
                label: kind_label(&log.kind),
            });
        }
    }
    options
}

async fn render_reports_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
    query_raw: Option<&str>,
    kind_raw: Option<&str>,
    all_raw: Option<&str>,
    print_raw: Option<&str>,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = logical_local_date(now, offset, user.day_start_hour());
    let selected_date = date_raw
        .and_then(parse_date)
        .filter(|date| *date <= today)
        .unwrap_or(today);
    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now, user.is_metric());
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let query = query_raw.unwrap_or("").trim().to_string();
    let kind = normalize_kind_filter(kind_raw);
    let search_all = matches!(all_raw, Some("1") | Some("true") | Some("on"));
    let mut reports = match selected.as_ref() {
        Some(child) => Some(build_reports_view(&conn, user, child, selected_date, offset, now).await?),
        None => None,
    };
    let global_results = if search_all {
        match selected.as_ref() {
            Some(child) => Some(
                build_global_search_results(&conn, user, child, offset, now, &query, &kind).await?,
            ),
            None => None,
        }
    } else {
        None
    };
    if let Some(view) = reports.as_mut() {
        if !kind.is_empty() {
            if !view.kind_options.iter().any(|o| o.value == kind) {
                view.kind_options.push(ReportKindOption {
                    value: kind.clone(),
                    label: kind_label(&kind),
                });
            }
            view.logs.retain(|log| log.kind == kind);
        }
        if !query.is_empty() {
            view.logs.retain(|log| log_matches_query(log, &query));
        }
        let mut return_path = format!("/reports?date={}", view.date_value);
        let query_encoded = url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>();
        let kind_encoded = url::form_urlencoded::byte_serialize(kind.as_bytes()).collect::<String>();
        if !query.is_empty() {
            return_path.push_str("&q=");
            return_path.push_str(&query_encoded);
        }
        if !kind.is_empty() {
            return_path.push_str("&kind=");
            return_path.push_str(&kind_encoded);
        }
        if search_all {
            return_path.push_str("&all=1");
        }
        view.return_path = return_path.clone();
        view.return_path_encoded = url::form_urlencoded::byte_serialize(return_path.as_bytes()).collect();
        view.query_encoded = query_encoded;
        view.query = query;
        view.kind_encoded = kind_encoded;
        view.kind = kind;
        view.search_all = search_all;
        if let Some((results, total)) = global_results {
            view.global_truncated = total > results.len();
            view.global_total = total;
            view.global_results = results;
        }
    }
    let print_requested = matches!(print_raw, Some("1") | Some("true"));
    let ctx = context! {
        title => "common.reports",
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
    visit_range_raw: Option<&str>,
    visit_start_raw: Option<&str>,
    visit_end_raw: Option<&str>,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = logical_local_date(now, offset, user.day_start_hour());
    let selected_date = date_raw
        .and_then(parse_date)
        .filter(|date| *date <= today)
        .unwrap_or(today);
    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now, user.is_metric());
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let reports = match selected.as_ref() {
        Some(child) => Some(build_reports_view(&conn, user, child, selected_date, offset, now).await?),
        None => None,
    };
    let insights = match selected.as_ref() {
        Some(child) => Some(build_insights_view(&conn, user, child, offset, now).await?),
        None => None,
    };
    let (visit_start, visit_end, _visit_days, _visit_custom) =
        resolve_visit_range(today, visit_range_raw, visit_start_raw, visit_end_raw);
    let export_range = if visit_start_raw.is_some() || visit_end_raw.is_some() {
        "custom".to_string()
    } else {
        match parse_range_days(visit_range_raw) {
            Some(days @ (7 | 14 | 30 | 90)) => days.to_string(),
            _ => "day".to_string(),
        }
    };
    let (export_start, export_end) = if export_range == "custom" {
        (visit_start, visit_end)
    } else {
        (selected_date, selected_date)
    };
    let visit = match selected.as_ref() {
        Some(child) => Some(
            build_visit_summary_view(&conn, user, child, visit_start, visit_end, offset, now)
                .await?,
        ),
        None => None,
    };
    let all_logs_count = match selected.as_ref() {
        Some(child) => {
            let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
            filter_tracked_events(
                &db::events_for_child(&conn, user.family_id, child.id).await?,
                &tracking,
            )
            .len() as i64
        }
        None => 0,
    };
    let ctx = context! {
        title => "common.export_and_share",
        active_nav => "reports",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        reports => Serde(reports),
        insights => Serde(insights),
        visit => Serde(visit),
        all_logs_count => all_logs_count,
        export_range => export_range,
        export_start_date => export_start.format("%Y-%m-%d").to_string(),
        export_end_date => export_end.format("%Y-%m-%d").to_string(),
        can_write => user.can_write(),
        today_date => today.format("%Y-%m-%d").to_string(),
    };
    let html = maybe_fragment(headers, render(state, "reports_export.html", ctx)?);
    Ok(Html(html).into_response())
}


#[derive(Clone, Copy, Debug)]
enum ExportWindow {
    Day(NaiveDate),
    LastDays { start: NaiveDate, end: NaiveDate, days: i64 },
    Range { start: NaiveDate, end: NaiveDate },
    All,
}

fn resolve_export_days(days_raw: Option<&str>) -> Option<i64> {
    let raw = days_raw?.trim();
    let n = raw.strip_suffix('d').unwrap_or(raw).parse::<i64>().ok()?;
    if matches!(n, 7 | 14 | 30 | 90 | 180 | 365) {
        Some(n)
    } else {
        None
    }
}

fn resolve_export_range(start_raw: Option<&str>, end_raw: Option<&str>, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    let start = start_raw.and_then(parse_date)?;
    let end = end_raw.and_then(parse_date)?;
    let end = end.min(today);
    let mut start = start.min(end);
    let max_days = 366i64;
    let days = (end - start).num_days() + 1;
    if days > max_days {
        start = end - Duration::days(max_days - 1);
    }
    Some((start, end))
}

fn resolve_export_window(
    date_raw: Option<&str>,
    days_raw: Option<&str>,
    start_raw: Option<&str>,
    end_raw: Option<&str>,
    today: NaiveDate,
) -> ExportWindow {
    let has_range = start_raw.is_some() || end_raw.is_some();
    if let Some((start, end)) = resolve_export_range(start_raw, end_raw, today) {
        return ExportWindow::Range { start, end };
    }
    if has_range {
        // A present but invalid/incomplete range falls back to today instead of
        // silently exporting the full history.
        return ExportWindow::Day(today);
    }
    let has_days = days_raw.is_some();
    if let Some(days) = resolve_export_days(days_raw) {
        let start = today - Duration::days(days - 1);
        return ExportWindow::LastDays { start, end: today, days };
    }
    // No date param means "all logs". A present but invalid/future date, or an
    // invalid days value with no date, falls back to today instead of silently
    // exporting the full history.
    match date_raw {
        Some(raw) => ExportWindow::Day(parse_date(raw).unwrap_or(today).min(today)),
        None => {
            if has_days {
                ExportWindow::Day(today)
            } else {
                ExportWindow::All
            }
        }
    }
}

fn export_filename(child_name: &str, window: ExportWindow, ext: &str) -> String {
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
    match window {
        ExportWindow::Day(date) => format!("{base}-logs-{}.{ext}", date.format("%Y-%m-%d")),
        ExportWindow::LastDays { days, .. } => format!("{base}-logs-last-{days}-days.{ext}"),
        ExportWindow::Range { start, end } => format!(
            "{base}-logs-{}-to-{}.{ext}",
            start.format("%Y-%m-%d"),
            end.format("%Y-%m-%d")
        ),
        ExportWindow::All => format!("{base}-logs.{ext}"),
    }
}

pub(super) async fn export_dispatch(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    let format = query.format.as_deref().unwrap_or("csv").trim();
    let range = query.range.as_deref().unwrap_or("day").trim();
    let result = match format {
        "insights_csv" => {
            super::insights::render_export_insights_csv(&state, &user, &headers).await
        }
        "insights_json" => {
            super::insights::render_export_insights_json(&state, &user, &headers).await
        }
        "insights_txt" => {
            super::insights::render_export_insights_summary_txt(&state, &user, &headers).await
        }
        "txt" => {
            let offset = tz_offset(&headers);
            let today = logical_local_date(auth::now_ts(), offset, user.day_start_hour());
            if range == "day" {
                render_export_summary_txt(&state, &user, &headers, query.date.as_deref()).await
            } else if range == "custom" {
                if let Some((start, end)) = resolve_export_range(query.start.as_deref(), query.end.as_deref(), today) {
                    render_export_visit_summary_txt_for_range(&state, &user, &headers, start, end).await
                } else {
                    // Invalid/incomplete custom range falls back to the selected day summary.
                    render_export_summary_txt(&state, &user, &headers, query.date.as_deref()).await
                }
            } else if let Some(days) = resolve_export_days(Some(range)) {
                if days <= 90 {
                    render_export_visit_summary_txt(
                        &state,
                        &user,
                        &headers,
                        VisitQuery {
                            range: Some(days.to_string()),
                            start: None,
                            end: None,
                            print: None,
                        },
                    )
                    .await
                } else {
                    let start = today - Duration::days(days - 1);
                    render_export_visit_summary_txt_for_range(&state, &user, &headers, start, today).await
                }
            } else {
                // "All logs" summary: cap to 10 years to avoid pathological day-by-day loops.
                let start = today - Duration::days(3650);
                render_export_visit_summary_txt_for_range(&state, &user, &headers, start, today).await
            }
        }
        other => {
            let (date_arg, days_arg, start_arg, end_arg) = match range {
                "all" => (None, None, None, None),
                "custom" => (
                    None,
                    None,
                    query.start.as_deref(),
                    query.end.as_deref(),
                ),
                _ => match resolve_export_days(Some(range)) {
                    Some(_) => (None, Some(range), None, None),
                    None => (query.date.as_deref(), None, None, None),
                },
            };
            if other == "json" {
                render_export_json(&state, &user, &headers, date_arg, days_arg, start_arg, end_arg)
                    .await
            } else {
                render_export_csv(&state, &user, &headers, date_arg, days_arg, start_arg, end_arg)
                    .await
            }
        }
    };
    match result {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

pub(super) async fn export_csv(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    match render_export_csv(
        &state,
        &user,
        &headers,
        query.date.as_deref(),
        query.days.as_deref(),
        query.start.as_deref(),
        query.end.as_deref(),
    )
    .await
    {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_csv(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
    days_raw: Option<&str>,
    start_raw: Option<&str>,
    end_raw: Option<&str>,
) -> Result<Response, AppError> {
    let offset = tz_offset(headers);
    let today = logical_local_date(auth::now_ts(), offset, user.day_start_hour());
    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let window = resolve_export_window(date_raw, days_raw, start_raw, end_raw, today);
    let now = auth::now_ts();
    let events = match window {
        ExportWindow::Day(selected_date) => {
            let (day_start, day_end) = day_bounds_with_start(selected_date, offset, user.day_start_hour());
            let raw = db::events_in_range(
                &conn,
                user.family_id,
                child.id,
                day_start - 14 * 86400,
                day_end + 60,
            )
            .await?;
            filter_tracked_events(&events_for_day(&raw, day_start, day_end, now), &tracking)
        }
        ExportWindow::LastDays { start, end, .. } | ExportWindow::Range { start, end } => {
            let (range_start, _) = day_bounds_with_start(start, offset, user.day_start_hour());
            let (_, range_end) = day_bounds_with_start(end, offset, user.day_start_hour());
            let raw = db::events_in_range(
                &conn,
                user.family_id,
                child.id,
                range_start - 14 * 86400,
                range_end + 60,
            )
            .await?;
            filter_tracked_events(
                &raw.into_iter()
                    .filter(|event| {
                        if event.kind == "sleep" {
                            let end_ts = event.ended_at.unwrap_or(now);
                            event.started_at < range_end && end_ts > range_start
                        } else {
                            event.started_at >= range_start && event.started_at < range_end
                        }
                    })
                    .collect::<Vec<_>>(),
                &tracking,
            )
        }
        ExportWindow::All => filter_tracked_events(
            &db::events_for_child(&conn, user.family_id, child.id).await?,
            &tracking,
        ),
    };
    let body = domain::events_csv(&events, offset, user.is_metric(), Some(child.birth_date.as_str()));
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "text/csv; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!(
            "attachment; filename=\"{}\"",
            export_filename(&child.name, window, "csv")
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
    age_at: String,
    created_by: String,
}

fn utc_rfc3339(ts: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

fn export_events_json(events: &[Event], offset: i32, birth_date: Option<&str>) -> String {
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
            age_at: birth_date
                .map(|bd| domain::age_at_label(bd, event.started_at, offset))
                .unwrap_or_default(),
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
    match render_export_json(
        &state,
        &user,
        &headers,
        query.date.as_deref(),
        query.days.as_deref(),
        query.start.as_deref(),
        query.end.as_deref(),
    )
    .await
    {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_json(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
    days_raw: Option<&str>,
    start_raw: Option<&str>,
    end_raw: Option<&str>,
) -> Result<Response, AppError> {
    let offset = tz_offset(headers);
    let today = logical_local_date(auth::now_ts(), offset, user.day_start_hour());
    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let window = resolve_export_window(date_raw, days_raw, start_raw, end_raw, today);
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let now = auth::now_ts();
    let events = match window {
        ExportWindow::Day(selected_date) => {
            let (day_start, day_end) = day_bounds_with_start(selected_date, offset, user.day_start_hour());
            let raw = db::events_in_range(
                &conn,
                user.family_id,
                child.id,
                day_start - 14 * 86400,
                day_end + 60,
            )
            .await?;
            filter_tracked_events(&events_for_day(&raw, day_start, day_end, now), &tracking)
        }
        ExportWindow::LastDays { start, end, .. } | ExportWindow::Range { start, end } => {
            let (range_start, _) = day_bounds_with_start(start, offset, user.day_start_hour());
            let (_, range_end) = day_bounds_with_start(end, offset, user.day_start_hour());
            let raw = db::events_in_range(
                &conn,
                user.family_id,
                child.id,
                range_start - 14 * 86400,
                range_end + 60,
            )
            .await?;
            filter_tracked_events(
                &raw.into_iter()
                    .filter(|event| {
                        if event.kind == "sleep" {
                            let end_ts = event.ended_at.unwrap_or(now);
                            event.started_at < range_end && end_ts > range_start
                        } else {
                            event.started_at >= range_start && event.started_at < range_end
                        }
                    })
                    .collect::<Vec<_>>(),
                &tracking,
            )
        }
        ExportWindow::All => filter_tracked_events(
            &db::events_for_child(&conn, user.family_id, child.id).await?,
            &tracking,
        ),
    };
    let body = export_events_json(&events, offset, Some(child.birth_date.as_str()));
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!(
            "attachment; filename=\"{}\"",
            export_filename(&child.name, window, "json")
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
    let today = logical_local_date(now, offset, user.day_start_hour());
    let selected_date = date_raw
        .and_then(parse_date)
        .filter(|date| *date <= today)
        .unwrap_or(today);

    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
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
            export_filename(&child.name, ExportWindow::Day(selected_date), "txt")
        ),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}


#[derive(Deserialize, Default)]
pub(super) struct VisitQuery {
    range: Option<String>,
    start: Option<String>,
    end: Option<String>,
    print: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct VisitDayRow {
    pub(crate) date: String,
    pub(crate) date_label: String,
    pub(crate) is_today: bool,
    pub(crate) sleep: String,
    pub(crate) feeds: String,
    pub(crate) diapers: String,
    pub(crate) pumping: String,
    pub(crate) solids: String,
    pub(crate) medicines: String,
    pub(crate) vaccinations: String,
    pub(crate) temperature: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct BottleBreakdownRow {
    pub(crate) label: String,
    pub(crate) count: i64,
    pub(crate) volume: String,
    pub(crate) text: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct VisitGrowthPercentile {
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) date_label: String,
    pub(crate) percentile: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct VisitSummaryView {
    pub(crate) start_date: String,
    pub(crate) end_date: String,
    pub(crate) range_days: i64,
    pub(crate) range_label: String,
    pub(crate) age_label: String,
    pub(crate) preset_3: bool,
    pub(crate) preset_7: bool,
    pub(crate) preset_14: bool,
    pub(crate) preset_30: bool,
    pub(crate) preset_90: bool,
    pub(crate) preset_180: bool,
    pub(crate) preset_365: bool,
    pub(crate) custom_range: bool,
    pub(crate) tracking: TrackingFlags,
    pub(crate) sleep_total: String,
    pub(crate) sleep_avg: String,
    pub(crate) sleep_longest: String,
    pub(crate) sleep_goal_line: String,
    pub(crate) feed_total: i64,
    pub(crate) feed_avg: String,
    pub(crate) nursing_total: String,
    pub(crate) bottle_count: i64,
    pub(crate) bottle_volume: String,
    pub(crate) bottle_breakdown: Vec<BottleBreakdownRow>,
    pub(crate) diaper_total: i64,
    pub(crate) diaper_avg: String,
    pub(crate) pumping_total: i64,
    pub(crate) pumping_volume: String,
    pub(crate) solids_total: i64,
    pub(crate) medicine_total: i64,
    pub(crate) medicine_names: String,
    pub(crate) vaccination_total: i64,
    pub(crate) vaccination_names: String,
    pub(crate) temp_count: i64,
    pub(crate) temp_summary: String,
    pub(crate) growth_count: i64,
    pub(crate) milestone_count: i64,
    pub(crate) milestones: Vec<EventView>,
    pub(crate) growth_items: Vec<EventView>,
    pub(crate) growth_percentiles: Vec<VisitGrowthPercentile>,
    pub(crate) growth_percentile_hint: Option<String>,
    pub(crate) days: Vec<VisitDayRow>,
    pub(crate) has_any_data: bool,
    pub(crate) generated_at: String,
    pub(crate) summary_text: String,
}

fn growth_percentile_text(estimate: crate::growth_percentiles::Estimate) -> String {
    use crate::growth_percentiles::EstimateBand;
    match estimate.band {
        EstimateBand::Below5 => i18n::tr("growth.percentile_below_5"),
        EstimateBand::Above95 => i18n::tr("growth.percentile_above_95"),
        _ => i18n::trf(
            "growth.percentile_approx",
            &[("percentile", format!("{:.0}", estimate.percentile.round()))],
        ),
    }
}

/// Latest measurement for each growth metric in the visit range, with an
/// approximate WHO percentile when the child has a sex and the measurement
/// is within the 0-24 month reference range.
fn latest_growth_percentiles(
    growth_events: &[&Event],
    sex: Option<&str>,
    birth_date: &str,
    metric: bool,
    offset: i32,
) -> (Vec<VisitGrowthPercentile>, Option<String>) {
    if growth_events.is_empty() {
        return (Vec::new(), None);
    }
    let Some(sex) = sex.map(str::trim).filter(|value| !value.is_empty()) else {
        return (
            Vec::new(),
            Some(i18n::tr("growth.visit_percentile_hint_set_sex")),
        );
    };
    let Some(birth) = domain::parse_date(birth_date) else {
        return (
            Vec::new(),
            Some(i18n::tr("growth.visit_percentile_hint_set_birth_date")),
        );
    };
    let specs: [(&str, &str, fn(&Event) -> Option<i64>, fn(i64, bool) -> String); 3] = [
        ("growth.weight", "weight", |event| event.weight_g, domain::weight_text),
        ("growth.height", "height", |event| event.height_mm, domain::length_text),
        ("growth.head", "head", |event| event.head_mm, domain::length_text),
    ];
    let mut rows = Vec::new();
    let mut had_measurement = false;
    let mut any_shown = false;
    for (label_key, table_metric, field, format) in specs {
        let Some(event) = growth_events.iter().find(|event| field(event).is_some()) else {
            continue;
        };
        had_measurement = true;
        let Some(value) = field(event) else { continue };
        let at = domain::local_date(event.started_at, offset);
        let age_months = crate::growth_percentiles::age_months_at(birth, at);
        let raw_value = if table_metric == "weight" {
            value as f64 / 1000.0
        } else {
            value as f64 / 10.0
        };
        let Some(estimate) = crate::growth_percentiles::estimate(
            table_metric,
            sex,
            age_months,
            raw_value,
        ) else {
            continue;
        };
        any_shown = true;
        rows.push(VisitGrowthPercentile {
            label: i18n::tr(label_key),
            value: format(value, metric),
            date_label: domain::format_date_short(at),
            percentile: growth_percentile_text(estimate),
        });
    }
    let hint = if had_measurement && !any_shown {
        Some(i18n::tr("growth.visit_percentile_hint_age_range"))
    } else {
        None
    };
    (rows, hint)
}

fn parse_range_days(raw: Option<&str>) -> Option<i64> {
    match raw.unwrap_or("").trim() {
        "3" => Some(3),
        "7" => Some(7),
        "14" => Some(14),
        "30" => Some(30),
        "90" => Some(90),
        "180" => Some(180),
        "365" => Some(365),
        _ => None,
    }
}

fn resolve_visit_range(
    today: NaiveDate,
    range_raw: Option<&str>,
    start_raw: Option<&str>,
    end_raw: Option<&str>,
) -> (NaiveDate, NaiveDate, i64, bool) {
    let preset = parse_range_days(range_raw);
    let custom_start = start_raw.and_then(parse_date);
    let custom_end = end_raw.and_then(parse_date);

    let (start, end, custom) = if let (Some(s), Some(e)) = (custom_start, custom_end) {
        let end = e.min(today);
        let mut start = s.min(end);
        // clamp max range to 365 days
        let max_days = 365i64;
        let days = (end - start).num_days() + 1;
        if days > max_days {
            start = end - Duration::days(max_days - 1);
        }
        (start, end, preset.is_none())
    } else if let (Some(s), None) = (custom_start, custom_end) {
        let start = s.min(today);
        let end = today;
        let max_days = 365i64;
        let days = (end - start).num_days() + 1;
        let start = if days > max_days { end - Duration::days(max_days - 1) } else { start };
        (start, end, true)
    } else if let (None, Some(e)) = (custom_start, custom_end) {
        let end = e.min(today);
        let days = preset.unwrap_or(7);
        let start = end - Duration::days(days - 1);
        (start, end, false)
    } else {
        let days = preset.unwrap_or(7);
        let end = today;
        let start = end - Duration::days(days - 1);
        (start, end, false)
    };

    let range_days = (end - start).num_days() + 1;
    (start, end, range_days, custom)
}

pub(crate) async fn build_visit_summary_view(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    start_date: NaiveDate,
    end_date: NaiveDate,
    offset: i32,
    now: i64,
) -> Result<VisitSummaryView, AppError> {
    let metric = user.is_metric();
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let today = logical_local_date(now, offset, user.day_start_hour());
    let (range_start_ts, _) = day_bounds_with_start(start_date, offset, user.day_start_hour());
    let (_, range_end_ts) = day_bounds_with_start(end_date, offset, user.day_start_hour());
    let range_days = (end_date - start_date).num_days() + 1;
    let range_display_now = now.min(range_end_ts);

    // Include lookback for sleeps that started before the range but overlap it.
    let raw_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        range_start_ts - 14 * 86400,
        range_end_ts + 60,
    )
    .await?;
    let tracked: Vec<Event> = raw_events
        .iter()
        .filter(|event| tracking.contains(&event.kind))
        .cloned()
        .collect();

    // Totals across range.
    let mut sleep_total_secs: i64 = 0;
    let mut feed_total: i64 = 0;
    let mut nursing_minutes: i64 = 0;
    let mut bottle_count: i64 = 0;
    let mut bottle_ml: i64 = 0;
    let mut bottle_by_type: std::collections::BTreeMap<String, (i64, i64)> = std::collections::BTreeMap::new();
    let mut diaper_total: i64 = 0;
    let mut pumping_total: i64 = 0;
    let mut pumping_ml: i64 = 0;
    let mut solids_total: i64 = 0;
    let mut medicine_total: i64 = 0;
    let mut medicine_names: Vec<String> = Vec::new();
    let mut vaccination_total: i64 = 0;
    let mut vaccination_names: Vec<String> = Vec::new();
    let mut temp_values: Vec<f64> = Vec::new();
    let mut growth_items: Vec<EventView> = Vec::new();
    let mut milestones: Vec<EventView> = Vec::new();

    for event in &tracked {
        let in_range = event.started_at >= range_start_ts && event.started_at < range_end_ts;
        match event.kind.as_str() {
            "sleep" => {
                // Counted per-day below using sleep_secs_in_range for accuracy.
            }
            "nursing" if in_range => {
                feed_total += 1;
                nursing_minutes += event.left_minutes.unwrap_or(0) + event.right_minutes.unwrap_or(0);
            }
            "bottle" if in_range => {
                feed_total += 1;
                bottle_count += 1;
                let ml = event.amount_ml.unwrap_or(0);
                bottle_ml += ml;
                let subtype = event
                    .subtype
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .unwrap_or("unspecified")
                    .to_string();
                let entry = bottle_by_type.entry(subtype).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += ml;
            }
            "diaper" if in_range => diaper_total += 1,
            "pumping" if in_range => {
                pumping_total += 1;
                pumping_ml += event.amount_ml.unwrap_or(0);
            }
            "solids" if in_range => solids_total += 1,
            "medicine" if in_range => {
                medicine_total += 1;
                if let Some(label) = event.label.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    if !medicine_names.iter().any(|n| n.eq_ignore_ascii_case(label)) {
                        medicine_names.push(label.to_string());
                    }
                }
            }
            "vaccination" if in_range => {
                vaccination_total += 1;
                if let Some(label) = event.label.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    if !vaccination_names.iter().any(|n| n.eq_ignore_ascii_case(label)) {
                        vaccination_names.push(label.to_string());
                    }
                }
            }
            "temperature" if in_range => {
                if let Some(c) = event.temperature_c {
                    temp_values.push(c);
                }
            }
            "growth" if in_range => {
                growth_items.push(event_view(event, offset, range_display_now, metric, Some(&child.birth_date), None));
            }
            "milestone" if in_range => {
                milestones.push(event_view(event, offset, range_display_now, metric, Some(&child.birth_date), None));
            }
            _ => {}
        }
    }

    let mut growth_events_in_range: Vec<&Event> = tracked
        .iter()
        .filter(|event| {
            event.kind == "growth"
                && event.started_at >= range_start_ts
                && event.started_at < range_end_ts
        })
        .collect();
    growth_events_in_range.sort_by(|left, right| {
        right
            .started_at
            .cmp(&left.started_at)
            .then(right.id.cmp(&left.id))
    });

    // Daily breakdown (oldest to newest).
    let mut days: Vec<VisitDayRow> = Vec::new();
    for i in 0..range_days {
        let date = start_date + Duration::days(i);
        let (day_start, day_end) = day_bounds_with_start(date, offset, user.day_start_hour());
        let display_now = now.min(day_end);
        let day_events_asc = filter_tracked_events(&events_for_day(&tracked, day_start, day_end, display_now), &tracking);
        let summary = today_summary(&day_events_asc, day_start, day_end, display_now, metric);
        let day_sleep_secs = domain::sleep_secs_in_range(&tracked, day_start, day_end, display_now);
        sleep_total_secs += day_sleep_secs;

        let date_short = format!(
            "{}, {}",
            domain::format_weekday_short(date),
            domain::format_date_short(date)
        );
        days.push(VisitDayRow {
            date: date.format("%Y-%m-%d").to_string(),
            date_label: date_short,
            is_today: date == today,
            sleep: if tracking.sleep { summary.sleep } else { String::new() },
            feeds: if tracking.feeds { summary.feeds } else { String::new() },
            diapers: if tracking.diaper { summary.diapers } else { String::new() },
            pumping: if tracking.pumping { summary.pumping } else { String::new() },
            solids: if tracking.solids { summary.solids } else { String::new() },
            medicines: if tracking.medicine { summary.medicines } else { String::new() },
            vaccinations: if tracking.vaccination { summary.vaccinations } else { String::new() },
            temperature: if tracking.temperature { summary.temperature } else { String::new() },
        });
    }

    let sleep_total = if sleep_total_secs <= 0 { i18n::tr("domain.0m") } else { domain::format_duration_short(sleep_total_secs) };
    let sleep_avg_secs = if range_days > 0 { sleep_total_secs / range_days } else { 0 };
    let sleep_avg = if sleep_avg_secs <= 0 { i18n::tr("domain.0m") } else { domain::format_duration_short(sleep_avg_secs) };
    let sleep_longest_secs = domain::longest_sleep_secs_in_range(&tracked, range_start_ts, range_end_ts, range_display_now);
    let sleep_longest = if sleep_longest_secs <= 0 { i18n::tr("domain.0m") } else { domain::format_duration_short(sleep_longest_secs) };
    let sleep_goal_line = if tracking.sleep {
        domain::sleep_goal_targets_line(child).unwrap_or_default()
    } else {
        String::new()
    };

    let feed_avg = format_avg_per_day(feed_total, range_days);
    let diaper_avg = format_avg_per_day(diaper_total, range_days);

    let bottle_volume = if bottle_ml > 0 { domain::volume_ml_text(bottle_ml, metric) } else { String::new() };
    let bottle_breakdown = build_bottle_breakdown(&bottle_by_type, metric);
    let pumping_volume = if pumping_ml > 0 { domain::volume_ml_text(pumping_ml, metric) } else { String::new() };

    let temp_count = temp_values.len() as i64;
    let temp_summary = if temp_values.is_empty() {
        "—".to_string()
    } else {
        let mut min = temp_values[0];
        let mut max = temp_values[0];
        for v in &temp_values[1..] {
            if *v < min { min = *v; }
            if *v > max { max = *v; }
        }
        let last = *temp_values.last().unwrap();
        if (min - max).abs() < 0.01 {
            let value = domain::temperature_text(last, metric);
            if temp_count == 1 {
                i18n::trf(
                    "reports.value_count_reading",
                    &[("value", value), ("count", "1".to_string())],
                )
            } else {
                i18n::trf(
                    "reports.value_count_readings",
                    &[("value", value), ("count", temp_count.to_string())],
                )
            }
        } else {
            i18n::trf(
                "reports.last_last_range_min_max_count_readings",
                &[
                    ("last", domain::temperature_text(last, metric)),
                    ("min", domain::temperature_text(min, metric)),
                    ("max", domain::temperature_text(max, metric)),
                    ("count", temp_count.to_string()),
                ],
            )
        }
    };

    // Sort milestones/growth newest first for display.
    milestones.sort_by(|a, b| b.id.cmp(&a.id));
    growth_items.sort_by(|a, b| b.id.cmp(&a.id));

    let growth_count = growth_items.len() as i64;
    let milestone_count = milestones.len() as i64;
    let (growth_percentiles, growth_percentile_hint) = if tracking.growth {
        let sex = child
            .sex
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        latest_growth_percentiles(&growth_events_in_range, sex, &child.birth_date, metric, offset)
    } else {
        (Vec::new(), None)
    };

    let has_any_data = sleep_total_secs > 0
        || feed_total > 0
        || diaper_total > 0
        || pumping_total > 0
        || solids_total > 0
        || medicine_total > 0
        || vaccination_total > 0
        || temp_count > 0
        || growth_count > 0
        || milestone_count > 0;

    let range_label = if range_days == 1 {
        i18n::trf(
            "reports.start_end_1_day",
            &[
                ("start", domain::format_date_month_day_year(start_date)),
                ("end", domain::format_date_month_day_year(end_date)),
            ],
        )
    } else {
        i18n::trf(
            "reports.start_end_count_days",
            &[
                ("start", domain::format_date_month_day_year(start_date)),
                ("end", domain::format_date_month_day_year(end_date)),
                ("count", range_days.to_string()),
            ],
        )
    };

    let generated_at = domain::format_local_input(now, offset);
    let age_label = domain::age_label(&child.birth_date, today);
    let mut summary_text = build_visit_summary_text(
        &child.name,
        &age_label,
        &range_label,
        &tracking,
        &sleep_total,
        &sleep_avg,
        &sleep_longest,
        &sleep_goal_line,
        feed_total,
        &feed_avg,
        &domain::format_minutes_short(nursing_minutes),
        bottle_count,
        &bottle_volume,
        &bottle_breakdown,
        diaper_total,
        &diaper_avg,
        pumping_total,
        &pumping_volume,
        solids_total,
        medicine_total,
        &medicine_names,
        vaccination_total,
        &vaccination_names,
        temp_count,
        &temp_summary,
        growth_count,
        milestone_count,
    );
    if !growth_percentiles.is_empty() {
        for row in &growth_percentiles {
            summary_text.push('\n');
            summary_text.push_str(&i18n::trf(
                "reports_visit.growth_percentile_line",
                &[
                    ("label", row.label.clone()),
                    ("value", row.value.clone()),
                    ("percentile", row.percentile.clone()),
                ],
            ));
        }
        summary_text.push('\n');
        summary_text.push_str(&i18n::tr("growth.visit_percentile_note"));
    }

    let preset = if !matches!(range_days, 3 | 7 | 14 | 30 | 90 | 180 | 365) { 0 } else { range_days };
    let custom_range = !matches!(preset, 3 | 7 | 14 | 30 | 90 | 180 | 365) || (end_date != today);

    Ok(VisitSummaryView {
        start_date: start_date.format("%Y-%m-%d").to_string(),
        end_date: end_date.format("%Y-%m-%d").to_string(),
        range_days,
        range_label,
        age_label,
        preset_3: preset == 3 && end_date == today,
        preset_7: preset == 7 && end_date == today,
        preset_14: preset == 14 && end_date == today,
        preset_30: preset == 30 && end_date == today,
        preset_90: preset == 90 && end_date == today,
        preset_180: preset == 180 && end_date == today,
        preset_365: preset == 365 && end_date == today,
        custom_range,
        tracking,
        sleep_total,
        sleep_avg,
        sleep_longest,
        sleep_goal_line,
        feed_total,
        feed_avg,
        nursing_total: domain::format_minutes_short(nursing_minutes),
        bottle_count,
        bottle_volume,
        bottle_breakdown,
        diaper_total,
        diaper_avg,
        pumping_total,
        pumping_volume,
        solids_total,
        medicine_total,
        medicine_names: if medicine_names.is_empty() {
            String::new()
        } else {
            medicine_names.join(", ")
        },
        vaccination_total,
        vaccination_names: if vaccination_names.is_empty() {
            String::new()
        } else {
            vaccination_names.join(", ")
        },
        temp_count,
        temp_summary,
        growth_count,
        milestone_count,
        milestones,
        growth_items,
        growth_percentiles,
        growth_percentile_hint,
        days,
        has_any_data,
        generated_at,
        summary_text,
    })
}

fn bottle_subtype_label(key: &str) -> String {
    match key {
        "breast_milk" => i18n::tr("common.breast_milk"),
        "formula" => i18n::tr("common.formula"),
        "mixed" => i18n::tr("common.mixed"),
        "unspecified" => i18n::tr("reports.bottle_type_unspecified"),
        other => other.replace('_', " "),
    }
}

pub(crate) fn bottle_breakdown_for_events(events: &[Event], metric: bool) -> Vec<BottleBreakdownRow> {
    let mut by_type: std::collections::BTreeMap<String, (i64, i64)> =
        std::collections::BTreeMap::new();
    for event in events.iter().filter(|e| e.kind == "bottle") {
        let ml = event.amount_ml.unwrap_or(0);
        let subtype = event
            .subtype
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("unspecified")
            .to_string();
        let entry = by_type.entry(subtype).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += ml;
    }
    build_bottle_breakdown(&by_type, metric)
}

fn build_bottle_breakdown(
    by_type: &std::collections::BTreeMap<String, (i64, i64)>,
    metric: bool,
) -> Vec<BottleBreakdownRow> {
    if by_type.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<String> = Vec::new();
    for key in ["breast_milk", "formula", "mixed", "unspecified"] {
        if by_type.contains_key(key) {
            order.push(key.to_string());
        }
    }
    for key in by_type.keys() {
        if !order.iter().any(|k| k == key) {
            order.push(key.clone());
        }
    }
    order
        .into_iter()
        .filter_map(|key| {
            let (count, ml) = by_type.get(&key).copied()?;
            let volume = if ml > 0 {
                crate::domain::volume_ml_text(ml, metric)
            } else {
                String::new()
            };
            let label = bottle_subtype_label(&key);
            let text = if volume.is_empty() {
                i18n::trf(
                    "reports.bottle_breakdown_item_no_volume",
                    &[
                        ("label", label.clone()),
                        ("count", count.to_string()),
                    ],
                )
            } else {
                i18n::trf(
                    "reports.bottle_breakdown_item",
                    &[
                        ("label", label.clone()),
                        ("count", count.to_string()),
                        ("volume", volume.clone()),
                    ],
                )
            };
            Some(BottleBreakdownRow {
                label,
                count,
                volume,
                text,
            })
        })
        .collect()
}

fn build_visit_summary_text(
    child_name: &str,
    age_label: &str,
    range_label: &str,
    tracking: &TrackingFlags,
    sleep_total: &str,
    sleep_avg: &str,
    sleep_longest: &str,
    sleep_goal_line: &str,
    feed_total: i64,
    feed_avg: &str,
    nursing_total: &str,
    bottle_count: i64,
    bottle_volume: &str,
    bottle_breakdown: &[BottleBreakdownRow],
    diaper_total: i64,
    diaper_avg: &str,
    pumping_total: i64,
    pumping_volume: &str,
    solids_total: i64,
    medicine_total: i64,
    medicine_names: &[String],
    vaccination_total: i64,
    vaccination_names: &[String],
    temp_count: i64,
    temp_summary: &str,
    growth_count: i64,
    milestone_count: i64,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(i18n::trf(
        "reports.pediatrician_visit_summary_child",
        &[("child", child_name.to_string())],
    ));
    lines.push(i18n::trf("reports.age_age", &[("age", age_label.to_string())]));
    lines.push(range_label.to_string());
    lines.push(String::new());
    if tracking.sleep {
        let longest = if sleep_longest.is_empty() || sleep_longest == i18n::tr("domain.0m") {
            String::new()
        } else {
            i18n::trf(
                "reports.longest_stretch_duration",
                &[("duration", sleep_longest.to_string())],
            )
        };
        lines.push(i18n::trf(
            "reports.sleep_total_total_avg_avg_day_longest",
            &[
                ("total", sleep_total.to_string()),
                ("avg", sleep_avg.to_string()),
                ("longest", longest),
            ],
        ));
        if !sleep_goal_line.is_empty() {
            lines.push(i18n::trf(
                "reports.sleep_goal_goal",
                &[("goal", sleep_goal_line.to_string())],
            ));
        }
    }
    if tracking.feeds {
        let mut feed_line = i18n::trf(
            "reports.feeds_count_total_avg",
            &[
                ("count", feed_total.to_string()),
                ("avg", feed_avg.to_string()),
            ],
        );
        if tracking.nursing {
            feed_line.push_str(&i18n::trf(
                "reports.nursing_duration",
                &[("duration", nursing_total.to_string())],
            ));
        }
        if tracking.bottle {
            let amount = if !bottle_volume.is_empty() {
                bottle_volume.to_string()
            } else {
                bottle_count.to_string()
            };
            feed_line.push_str(&i18n::trf(
                "reports.bottle_amount",
                &[("amount", amount)],
            ));
        }
        lines.push(feed_line);
        if tracking.bottle && !bottle_breakdown.is_empty() {
            for row in bottle_breakdown {
                if row.volume.is_empty() {
                    lines.push(i18n::trf(
                        "reports.bottle_breakdown_item_no_volume",
                        &[
                            ("label", row.label.clone()),
                            ("count", row.count.to_string()),
                        ],
                    ));
                } else {
                    lines.push(i18n::trf(
                        "reports.bottle_breakdown_item",
                        &[
                            ("label", row.label.clone()),
                            ("count", row.count.to_string()),
                            ("volume", row.volume.clone()),
                        ],
                    ));
                }
            }
        }
    }
    if tracking.diaper {
        lines.push(i18n::trf(
            "reports.diapers_count_total_avg",
            &[
                ("count", diaper_total.to_string()),
                ("avg", diaper_avg.to_string()),
            ],
        ));
    }
    if tracking.pumping {
        let vol = if pumping_volume.is_empty() {
            String::new()
        } else {
            i18n::trf("reports.volume", &[("volume", pumping_volume.to_string())])
        };
        lines.push(i18n::trf(
            "reports.pumping_count_session_s_vol",
            &[
                ("count", pumping_total.to_string()),
                ("vol", vol),
            ],
        ));
    }
    if tracking.solids {
        lines.push(i18n::trf(
            "reports.solids_count",
            &[("count", solids_total.to_string())],
        ));
    }
    if tracking.medicine {
        let names = if medicine_names.is_empty() {
            String::new()
        } else {
            i18n::trf(
                "reports.names",
                &[("names", medicine_names.join(", "))],
            )
        };
        lines.push(i18n::trf(
            "reports.medicines_count_names",
            &[("count", medicine_total.to_string()), ("names", names)],
        ));
    }
    if tracking.vaccination {
        let names = if vaccination_names.is_empty() {
            String::new()
        } else {
            i18n::trf(
                "reports.names",
                &[("names", vaccination_names.join(", "))],
            )
        };
        lines.push(i18n::trf(
            "reports.vaccinations_count_names",
            &[("count", vaccination_total.to_string()), ("names", names)],
        ));
    }
    if tracking.temperature {
        if temp_count > 0 {
            lines.push(i18n::trf(
                "reports.temperatures_summary",
                &[("summary", temp_summary.to_string())],
            ));
        } else {
            lines.push(i18n::tr("reports.temperatures_none_recorded"));
        }
    }
    if tracking.growth {
        lines.push(i18n::trf(
            "reports.growth_measurements_count",
            &[("count", growth_count.to_string())],
        ));
    }
    if tracking.milestone {
        lines.push(i18n::trf(
            "reports.milestones_count",
            &[("count", milestone_count.to_string())],
        ));
    }
    if lines.len() == 3 {
        lines.push(i18n::tr("reports.no_tracked_data_in_this_range"));
    }
    lines.join("\n")
}

pub(super) async fn export_visit_summary_txt(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<VisitQuery>,
) -> Response {
    match render_export_visit_summary_txt(&state, &user, &headers, query).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_visit_summary_txt_for_range(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    start_date: NaiveDate,
    end_date: NaiveDate,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);

    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };

    let visit =
        build_visit_summary_view(&conn, user, &child, start_date, end_date, offset, now).await?;
    let slug: String = {
        let cleaned: String = child
            .name
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let cleaned = cleaned
            .split('-')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        if cleaned.is_empty() {
            "openberry".to_string()
        } else {
            format!("openberry-{cleaned}")
        }
    };
    let filename = format!(
        "{slug}-visit-{}-to-{}.txt",
        start_date.format("%Y-%m-%d"),
        end_date.format("%Y-%m-%d")
    );
    let mut response = (StatusCode::OK, visit.summary_text).into_response();
    set_header(&mut response, "content-type", "text/plain; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!("attachment; filename=\"{filename}\""),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

async fn render_export_visit_summary_txt(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    query: VisitQuery,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = logical_local_date(now, offset, user.day_start_hour());
    let (start_date, end_date, _range_days, _custom) = resolve_visit_range(
        today,
        query.range.as_deref(),
        query.start.as_deref(),
        query.end.as_deref(),
    );
    render_export_visit_summary_txt_for_range(state, user, headers, start_date, end_date).await
}

fn visit_range_export_filename(child_name: &str, start: chrono::NaiveDate, end: chrono::NaiveDate, ext: &str) -> String {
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
    format!("{base}-visit-{}-to-{}.{}", start.format("%Y-%m-%d"), end.format("%Y-%m-%d"), ext)
}

async fn visit_range_events(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    query: VisitQuery,
) -> Result<Option<(Child, chrono::NaiveDate, chrono::NaiveDate, Vec<Event>)>, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = logical_local_date(now, offset, user.day_start_hour());
    let (start_date, end_date, _range_days, _custom) = resolve_visit_range(
        today,
        query.range.as_deref(),
        query.start.as_deref(),
        query.end.as_deref(),
    );

    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(None);
    };

    let (range_start_ts, _) = day_bounds_with_start(start_date, offset, user.day_start_hour());
    let (_, range_end_ts) = day_bounds_with_start(end_date, offset, user.day_start_hour());
    let raw = db::events_in_range(
        &conn,
        user.family_id,
        child.id,
        range_start_ts - 14 * 86400,
        range_end_ts + 60,
    )
    .await?;
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let mut events: Vec<Event> = raw
        .into_iter()
        .filter(|event| {
            if event.kind == "sleep" {
                let end = event.ended_at.unwrap_or(now);
                event.started_at < range_end_ts && end > range_start_ts
            } else {
                event.started_at >= range_start_ts && event.started_at < range_end_ts
            }
        })
        .collect();
    events = filter_tracked_events(&events, &tracking);
    events.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
    Ok(Some((child, start_date, end_date, events)))
}

pub(super) async fn export_visit_csv(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<VisitQuery>,
) -> Response {
    match render_export_visit_csv(&state, &user, &headers, query).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_visit_csv(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    query: VisitQuery,
) -> Result<Response, AppError> {
    let offset = tz_offset(headers);
    let Some((child, start_date, end_date, events)) = visit_range_events(state, user, headers, query).await? else {
        return Ok(Redirect::to("/app").into_response());
    };
    let body = domain::events_csv(&events, offset, user.is_metric(), Some(child.birth_date.as_str()));
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "text/csv; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!(
            "attachment; filename=\"{}\"",
            visit_range_export_filename(&child.name, start_date, end_date, "csv")
        ),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

pub(super) async fn export_visit_json(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<VisitQuery>,
) -> Response {
    match render_export_visit_json(&state, &user, &headers, query).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_export_visit_json(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    query: VisitQuery,
) -> Result<Response, AppError> {
    let offset = tz_offset(headers);
    let Some((child, start_date, end_date, events)) = visit_range_events(state, user, headers, query).await? else {
        return Ok(Redirect::to("/app").into_response());
    };
    let body = export_events_json(&events, offset, Some(child.birth_date.as_str()));
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!(
            "attachment; filename=\"{}\"",
            visit_range_export_filename(&child.name, start_date, end_date, "json")
        ),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

pub(super) async fn reports_visit_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<VisitQuery>,
) -> Response {
    match render_reports_visit_page(&state, &user, &headers, query).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_reports_visit_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    query: VisitQuery,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = logical_local_date(now, offset, user.day_start_hour());
    let (start_date, end_date, _range_days, _custom) = resolve_visit_range(
        today,
        query.range.as_deref(),
        query.start.as_deref(),
        query.end.as_deref(),
    );

    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now, user.is_metric());
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());

    let visit = match selected.as_ref() {
        Some(child) => Some(build_visit_summary_view(&conn, user, child, start_date, end_date, offset, now).await?),
        None => None,
    };

    let print_requested = matches!(query.print.as_deref(), Some("1") | Some("true"));
    let ctx = context! {
        title => "reports.visit_summary_title",
        active_nav => "reports",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        visit => Serde(visit),
        can_write => user.can_write(),
        today_date => today.format("%Y-%m-%d").to_string(),
        print_requested => print_requested,
    };
    let html = maybe_fragment(headers, render(state, "reports_visit.html", ctx)?);
    Ok(Html(html).into_response())
}
#[cfg(test)]
mod tests {
    use super::{
        bottle_breakdown_for_events, build_summary_text, build_visit_summary_text,
        export_events_json, export_filename, parse_range_days, query_matches, resolve_visit_range,
    };
    use crate::db::Event;
    use crate::domain::{events_csv, filter_tracked_events, TrackingFlags};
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
        assert_eq!(export_filename("Berry", super::ExportWindow::All, "csv"), "openberry-berry-logs.csv");
        assert_eq!(
            export_filename("Anne Marie / O'Neil", super::ExportWindow::All, "csv"),
            "openberry-anne-marie-o-neil-logs.csv"
        );
        assert_eq!(export_filename("   ", super::ExportWindow::All, "csv"), "openberry-logs.csv");
    }

    #[test]
    fn export_filename_includes_date_when_scoped() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        assert_eq!(
            export_filename("Berry", super::ExportWindow::Day(date), "csv"),
            "openberry-berry-logs-2026-12-24.csv"
        );
    }

    #[test]
    fn export_filename_includes_range_when_scoped() {
        let start = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        assert_eq!(
            export_filename("Berry", super::ExportWindow::LastDays { start, end, days: 7 }, "csv"),
            "openberry-berry-logs-last-7-days.csv"
        );
    }

    #[test]
    fn resolve_export_window_preserves_all_logs_and_falls_back_for_bad_date() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        assert!(matches!(super::resolve_export_window(None, None, None, None, today), super::ExportWindow::All));
        match super::resolve_export_window(Some("2026-12-20"), None, None, None, today) {
            super::ExportWindow::Day(d) => assert_eq!(d, NaiveDate::from_ymd_opt(2026, 12, 20).unwrap()),
            other => panic!("expected Day, got {:?}", other),
        }
        // Invalid or future dates fall back to today (never all-time export).
        match super::resolve_export_window(Some("not-a-date"), None, None, None, today) {
            super::ExportWindow::Day(d) => assert_eq!(d, today),
            other => panic!("expected Day, got {:?}", other),
        }
        match super::resolve_export_window(Some("2099-01-01"), None, None, None, today) {
            super::ExportWindow::Day(d) => assert_eq!(d, today),
            other => panic!("expected Day, got {:?}", other),
        }
    }

    #[test]
    fn resolve_export_window_invalid_range_falls_back_to_today() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        // A present but invalid/incomplete range should not export all logs.
        for (start, end) in [
            (Some("not-a-date"), Some("2026-12-20")),
            (Some("2026-12-20"), Some("nope")),
            (Some("bad"), Some("worse")),
            (Some("2026-12-20"), None),
            (None, Some("2026-12-20")),
        ] {
            match super::resolve_export_window(None, None, start, end, today) {
                super::ExportWindow::Day(d) => assert_eq!(d, today, "start={start:?} end={end:?}"),
                other => panic!("expected Day fallback for start={start:?} end={end:?}, got {:?}", other),
            }
        }
    }

    #[test]
    fn resolve_export_window_supports_last_days_range() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        match super::resolve_export_window(None, Some("7"), None, None, today) {
            super::ExportWindow::LastDays { start, end, days } => {
                assert_eq!(days, 7);
                assert_eq!(start, NaiveDate::from_ymd_opt(2026, 12, 21).unwrap());
                assert_eq!(end, today);
            }
            other => panic!("expected LastDays, got {:?}", other),
        }
        match super::resolve_export_window(None, Some("365"), None, None, today) {
            super::ExportWindow::LastDays { start, end, days } => {
                assert_eq!(days, 365);
                assert_eq!(start, NaiveDate::from_ymd_opt(2025, 12, 28).unwrap());
                assert_eq!(end, today);
            }
            other => panic!("expected LastDays for 365, got {:?}", other),
        }
        // unknown/invalid days fall back to today (never all-time export)
        match super::resolve_export_window(None, Some("999"), None, None, today) {
            super::ExportWindow::Day(d) => assert_eq!(d, today),
            other => panic!("expected Day fallback for invalid days, got {:?}", other),
        }
    }

    #[test]
    fn resolve_export_window_invalid_days_falls_back_to_today() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        // A present but invalid/unsupported days value should not export all logs.
        for days in [Some("0"), Some("-1"), Some("abc"), Some(""), Some("999"), Some("7days")] {
            match super::resolve_export_window(None, days, None, None, today) {
                super::ExportWindow::Day(d) => assert_eq!(d, today, "days={days:?}"),
                other => panic!("expected Day fallback for days={days:?}, got {:?}", other),
            }
        }
        // Invalid days must not override a valid explicit date.
        match super::resolve_export_window(Some("2026-12-20"), Some("999"), None, None, today) {
            super::ExportWindow::Day(d) => {
                assert_eq!(d, NaiveDate::from_ymd_opt(2026, 12, 20).unwrap())
            }
            other => panic!("expected valid date to win over invalid days, got {:?}", other),
        }
    }

    #[test]
    fn resolve_export_window_supports_custom_date_range() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        match super::resolve_export_window(None, None, Some("2026-12-10"), Some("2026-12-20"), today) {
            super::ExportWindow::Range { start, end } => {
                assert_eq!(start, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
                assert_eq!(end, NaiveDate::from_ymd_opt(2026, 12, 20).unwrap());
            }
            other => panic!("expected Range, got {:?}", other),
        }
        // start/end takes precedence over days/date and clamps future end
        match super::resolve_export_window(Some("2026-12-01"), Some("7"), Some("2026-12-20"), Some("2099-01-01"), today) {
            super::ExportWindow::Range { start, end } => {
                assert_eq!(start, NaiveDate::from_ymd_opt(2026, 12, 20).unwrap());
                assert_eq!(end, today);
            }
            other => panic!("expected Range, got {:?}", other),
        }
    }

    #[test]
    fn export_filename_supports_json_extension() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        assert_eq!(
            export_filename("Berry", super::ExportWindow::Day(date), "json"),
            "openberry-berry-logs-2026-12-24.json"
        );
        assert_eq!(export_filename("Berry", super::ExportWindow::All, "json"), "openberry-berry-logs.json");
    }

    #[test]
    fn export_filename_supports_custom_range() {
        let start = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        assert_eq!(
            export_filename("Berry", super::ExportWindow::Range { start, end }, "csv"),
            "openberry-berry-logs-2026-12-10-to-2026-12-20.csv"
        );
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
        let json = export_events_json(&events, 0, Some("2025-01-01"));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value[0]["id"], 7);
        assert_eq!(value[0]["kind"], "bottle");
        assert_eq!(value[0]["amount_ml"], 120);
        assert_eq!(value[0]["note"], "after nap");
        assert_eq!(value[0]["created_by"], "Sam");
        assert_eq!(value[0]["started_at_utc"], "2025-12-20T20:40:00Z");
        assert!(value[0]["age_at"].as_str().unwrap().len() > 0);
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
        let csv = events_csv(&filtered, 0, true, None);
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
        let json = export_events_json(&filtered, 0, None);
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
        let (feeds, nursing_min, bottle_count, bottle_ml) =
            super::week_feed_totals(&events, 0, 1000, &nursing_only);
        assert_eq!(feeds, 2);
        assert_eq!(nursing_min, 22);
        assert_eq!(bottle_count, 0);
        assert_eq!(bottle_ml, 0);

        let bottle_only = TrackingFlags::from_kinds(&["bottle".to_string()]);
        let (feeds, nursing_min, bottle_count, bottle_ml) =
            super::week_feed_totals(&events, 0, 1000, &bottle_only);
        assert_eq!(feeds, 1);
        assert_eq!(nursing_min, 0);
        assert_eq!(bottle_count, 1);
        assert_eq!(bottle_ml, 120);

        let both = TrackingFlags::from_kinds(&["nursing".to_string(), "bottle".to_string()]);
        let (feeds, nursing_min, bottle_count, bottle_ml) =
            super::week_feed_totals(&events, 0, 1000, &both);
        assert_eq!(feeds, 3);
        assert_eq!(nursing_min, 22);
        assert_eq!(bottle_count, 1);
        assert_eq!(bottle_ml, 120);
    }

    #[test]
    fn has_other_lane_events_detects_non_core_kinds() {
        let core_only = vec![
            Event { id: 1, kind: "sleep".to_string(), ..Default::default() },
            Event { id: 2, kind: "nursing".to_string(), ..Default::default() },
            Event { id: 3, kind: "bottle".to_string(), ..Default::default() },
            Event { id: 4, kind: "solids".to_string(), ..Default::default() },
            Event { id: 5, kind: "diaper".to_string(), ..Default::default() },
        ];
        assert!(!super::has_other_lane_events(&core_only));

        let with_other = vec![
            Event { id: 1, kind: "sleep".to_string(), ..Default::default() },
            Event { id: 2, kind: "bath".to_string(), ..Default::default() },
        ];
        assert!(super::has_other_lane_events(&with_other));
        assert!(!super::has_other_lane_events(&[]));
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
        let text = build_summary_text("Berry", date, &tracking, &summary, &events, 0, day_end, true, None, "", "", "1h");
        assert!(text.contains("😴 Sleep: 2h ("));
        assert!(text.contains("2 sleeps"));
        assert!(text.contains("longest 1h"));
        assert!(text.contains("Longest stretch 1h"));

        let empty: Vec<Event> = vec![];
        let none_summary = crate::domain::today_summary(&empty, day_start, day_end, day_end, true);
        let no_sleep = build_summary_text("Berry", date, &tracking, &none_summary, &empty, 0, day_end, true, None, "", "", "");
        assert!(no_sleep.contains("😴 Sleep: 0m (no sleeps yet)"));
        assert!(!no_sleep.contains("longest"));
        assert!(!no_sleep.contains("Longest stretch"));
    }

    #[test]
    fn build_summary_text_includes_sleep_goal_line_when_present() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let tracking = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let (day_start, day_end) = crate::domain::day_bounds(date, 0);
        let empty: Vec<Event> = vec![];
        let summary = crate::domain::today_summary(&empty, day_start, day_end, day_end, true);
        let text = build_summary_text("Berry", date, &tracking, &summary, &empty, 0, day_end, true, None, "Day goal 12h · 0m done", "", "");
        assert!(text.contains("🌙 Goal: Day goal 12h · 0m done"));

        let no_goal = build_summary_text("Berry", date, &tracking, &summary, &empty, 0, day_end, true, None, "", "", "");
        assert!(!no_goal.contains("🌙 Goal:"));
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
        let text = build_summary_text("Berry", date, &tracking, &summary, &events, 0, day_end, true, Some("2026-01-01"), "", "", "");
        assert!(text.contains("📋 Logs (1):"));
        assert!(text.contains("First smile"));
        assert!(text.contains("(2 wk old)"));
    }

    #[test]
    fn build_summary_text_includes_vaccinations() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let tracking = TrackingFlags::from_kinds(&["vaccination".to_string()]);
        let (day_start, day_end) = crate::domain::day_bounds(date, 0);
        let events = vec![Event {
            id: 1,
            kind: "vaccination".to_string(),
            started_at: day_start + 3600,
            label: Some("DTaP".to_string()),
            ..Default::default()
        }];
        let summary = crate::domain::today_summary(&events, day_start, day_end, day_end, true);
        let text = build_summary_text("Berry", date, &tracking, &summary, &events, 0, day_end, true, None, "", "", "");
        assert!(text.contains("Vaccinations: 1"), "summary should include vaccination total: {text}");
        assert!(text.contains("DTaP"), "summary should include vaccination log: {text}");
    }

    #[test]
    fn build_summary_text_includes_bottle_milk_type_breakdown() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let tracking = TrackingFlags::from_kinds(&["bottle".to_string()]);
        let (day_start, day_end) = crate::domain::day_bounds(date, 0);
        let events = vec![
            Event {
                id: 1,
                kind: "bottle".to_string(),
                started_at: day_start + 3600,
                amount_ml: Some(120),
                subtype: Some("breast_milk".to_string()),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "bottle".to_string(),
                started_at: day_start + 7200,
                amount_ml: Some(60),
                subtype: Some("breast_milk".to_string()),
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "bottle".to_string(),
                started_at: day_start + 10800,
                amount_ml: Some(90),
                subtype: Some("formula".to_string()),
                ..Default::default()
            },
        ];
        let summary = crate::domain::today_summary(&events, day_start, day_end, day_end, true);
        let text = build_summary_text("Berry", date, &tracking, &summary, &events, 0, day_end, true, None, "", "", "");
        assert!(text.contains("  - Breast milk: 2 (180 ml)"), "expected breast milk breakdown, got:\n{text}");
        assert!(text.contains("  - Formula: 1 (90 ml)"), "expected formula breakdown, got:\n{text}");
    }

    #[test]
    fn build_summary_text_omits_bottle_breakdown_when_bottle_not_tracked() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let tracking = TrackingFlags::from_kinds(&["nursing".to_string()]);
        let (day_start, day_end) = crate::domain::day_bounds(date, 0);
        let events = vec![Event {
            id: 1,
            kind: "nursing".to_string(),
            started_at: day_start + 3600,
            left_minutes: Some(10),
            ..Default::default()
        }];
        let summary = crate::domain::today_summary(&events, day_start, day_end, day_end, true);
        let text = build_summary_text("Berry", date, &tracking, &summary, &events, 0, day_end, true, None, "", "", "");
        assert!(!text.contains("Breast milk:"), "should not show bottle breakdown when bottle not tracked:\n{text}");
        assert!(!text.contains("Formula:"), "should not show bottle breakdown when bottle not tracked:\n{text}");
    }

    #[test]
    fn bottle_breakdown_for_events_groups_by_type_and_respects_units() {
        let events = vec![
            Event {
                id: 1,
                kind: "bottle".to_string(),
                started_at: 100,
                amount_ml: Some(120),
                subtype: Some("formula".to_string()),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "bottle".to_string(),
                started_at: 200,
                amount_ml: Some(60),
                subtype: Some("breast_milk".to_string()),
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "bottle".to_string(),
                started_at: 300,
                amount_ml: Some(30),
                subtype: Some("formula".to_string()),
                ..Default::default()
            },
            Event {
                id: 4,
                kind: "bottle".to_string(),
                started_at: 400,
                amount_ml: Some(45),
                subtype: None,
                ..Default::default()
            },
            // Non-bottle events are ignored.
            Event {
                id: 5,
                kind: "nursing".to_string(),
                started_at: 500,
                left_minutes: Some(10),
                ..Default::default()
            },
        ];

        let metric = bottle_breakdown_for_events(&events, true);
        assert_eq!(metric.len(), 3);
        assert_eq!(metric[0].label, "Breast milk");
        assert_eq!(metric[0].count, 1);
        assert_eq!(metric[0].volume, "60 ml");
        assert!(metric[0].text.contains("Breast milk: 1 (60 ml)"));
        assert_eq!(metric[1].label, "Formula");
        assert_eq!(metric[1].count, 2);
        assert_eq!(metric[1].volume, "150 ml");
        assert_eq!(metric[2].label, "Unspecified");
        assert_eq!(metric[2].count, 1);
        assert_eq!(metric[2].volume, "45 ml");

        let imperial = bottle_breakdown_for_events(&events, false);
        assert_eq!(imperial[0].label, "Breast milk");
        assert_eq!(imperial[0].volume, "2 oz");
        assert!(imperial[0].text.contains("2 oz"));
        assert_eq!(imperial[1].volume, "5.1 oz");
    }

    #[test]
    fn bottle_breakdown_for_events_empty_when_no_bottles() {
        let events = vec![Event {
            id: 1,
            kind: "nursing".to_string(),
            started_at: 100,
            left_minutes: Some(10),
            ..Default::default()
        }];
        assert!(bottle_breakdown_for_events(&events, true).is_empty());
        assert!(bottle_breakdown_for_events(&[], true).is_empty());
    }

    #[test]
    fn build_summary_text_shows_no_trackers_enabled_when_none_tracked() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let tracking = TrackingFlags::default();
        let (day_start, day_end) = crate::domain::day_bounds(date, 0);
        let empty: Vec<Event> = vec![];
        let summary = crate::domain::today_summary(&empty, day_start, day_end, day_end, true);
        let text = build_summary_text(
            "Berry",
            date,
            &tracking,
            &summary,
            &empty,
            0,
            day_end,
            true,
            None,
            "",
            "",
            "",
        );
        assert!(text.contains("No trackers enabled."));
    }

    #[test]
    fn build_summary_text_flattens_multiline_notes() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let tracking = TrackingFlags::from_kinds(&["diaper".to_string()]);
        let (day_start, day_end) = crate::domain::day_bounds(date, 0);
        let events = vec![Event {
            id: 1,
            kind: "diaper".to_string(),
            started_at: day_start + 3600,
            subtype: Some("wet".to_string()),
            note: Some("line one\nline two\r\nline three".to_string()),
            ..Default::default()
        }];
        let summary = crate::domain::today_summary(&events, day_start, day_end, day_end, true);
        let text = build_summary_text("Berry", date, &tracking, &summary, &events, 0, day_end, true, None, "", "", "");
        assert!(text.contains("— Note: line one line two line three"));
        assert!(!text.contains("line one\n"));
    }

    #[test]
    fn parse_range_days_accepts_presets_only() {
        assert_eq!(parse_range_days(Some("3")), Some(3));
        assert_eq!(parse_range_days(Some("7")), Some(7));
        assert_eq!(parse_range_days(Some("14")), Some(14));
        assert_eq!(parse_range_days(Some("30")), Some(30));
        assert_eq!(parse_range_days(Some("90")), Some(90));
        assert_eq!(parse_range_days(Some("9")), None);
        assert_eq!(parse_range_days(None), None);
    }

    #[test]
    fn resolve_visit_range_defaults_and_clamps() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
        let (start, end, days, custom) = resolve_visit_range(today, None, None, None);
        assert_eq!(end, today);
        assert_eq!(start, NaiveDate::from_ymd_opt(2026, 3, 4).unwrap());
        assert_eq!(days, 7);
        assert!(!custom);

        let (start, end, days, _) = resolve_visit_range(today, Some("14"), None, None);
        assert_eq!(end, today);
        assert_eq!(start, NaiveDate::from_ymd_opt(2026, 2, 25).unwrap());
        assert_eq!(days, 14);

        let (start, end, days, custom) = resolve_visit_range(today, Some("180"), None, None);
        assert_eq!(end, today);
        assert_eq!(start, NaiveDate::from_ymd_opt(2025, 9, 12).unwrap());
        assert_eq!(days, 180);
        assert!(!custom);

        // custom range clamps to today and max 365 days
        let (start, end, days, custom) = resolve_visit_range(
            today,
            None,
            Some("2024-01-01"),
            Some("2026-12-01"),
        );
        assert_eq!(end, today);
        assert_eq!(days, 365);
        assert_eq!(start, NaiveDate::from_ymd_opt(2025, 3, 11).unwrap());
        assert!(custom);
    }

    #[test]
    fn build_visit_summary_text_respects_tracking() {
        let tracking = TrackingFlags::from_kinds(&["sleep".to_string(), "diaper".to_string()]);
        let text = build_visit_summary_text(
            "Berry",
            "3 months",
            "Mar 4, 2026 – Mar 10, 2026 (7 days)",
            &tracking,
            "14h",
            "2h",
            "4h 30m",
            "",
            0,
            "0/day",
            "0m",
            0,
            "",
            &[],
            21,
            "3/day",
            0,
            "",
            0,
            0,
            &[],
            0,
            &[],
            0,
            "—",
            0,
            0,
        );
        assert!(text.contains("Pediatrician visit summary — Berry"));
        assert!(text.contains("Age: 3 months"));
        assert!(text.contains("Sleep: 14h total (2h avg/day · Longest stretch 4h 30m)"));
        assert!(text.contains("Diapers: 21 total (3/day)"));
        assert!(!text.contains("Feeds:"));
        assert!(!text.contains("Medicines:"));
        assert!(!text.contains("Temperatures:"));
        assert!(!text.contains("Sleep goal:"));
    }

    #[test]
    fn build_visit_summary_text_omits_zero_longest_sleep_stretch() {
        let tracking = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let text = build_visit_summary_text(
            "Berry",
            "3 months",
            "Mar 4, 2026 – Mar 10, 2026 (7 days)",
            &tracking,
            &crate::i18n::tr("domain.0m"),
            &crate::i18n::tr("domain.0m"),
            &crate::i18n::tr("domain.0m"),
            "",
            0,
            "0/day",
            "0m",
            0,
            "",
            &[],
            0,
            "0/day",
            0,
            "",
            0,
            0,
            &[],
            0,
            &[],
            0,
            "—",
            0,
            0,
        );
        assert!(text.contains("Sleep:"));
        assert!(!text.contains("Longest stretch"));
    }

    #[test]
    fn build_visit_summary_text_omits_untracked_feed_subtypes() {
        let nursing_only = TrackingFlags::from_kinds(&["nursing".to_string()]);
        let text = build_visit_summary_text(
            "Berry",
            "3 months",
            "Mar 4, 2026 – Mar 10, 2026 (7 days)",
            &nursing_only,
            "0m",
            "0m",
            "0m",
            "",
            5,
            "0.7/day",
            "2h 30m",
            0,
            "",
            &[],
            0,
            "0/day",
            0,
            "",
            0,
            0,
            &[],
            0,
            &[],
            0,
            "—",
            0,
            0,
        );
        assert!(text.contains("Feeds: 5 total (0.7/day)"));
        assert!(text.contains("Nursing 2h 30m"));
        assert!(!text.contains("Bottle"));

        let bottle_only = TrackingFlags::from_kinds(&["bottle".to_string()]);
        let text = build_visit_summary_text(
            "Berry",
            "3 months",
            "Mar 4, 2026 – Mar 10, 2026 (7 days)",
            &bottle_only,
            "0m",
            "0m",
            "0m",
            "",
            3,
            "0.4/day",
            "0m",
            3,
            "12 oz",
            &[],
            0,
            "0/day",
            0,
            "",
            0,
            0,
            &[],
            0,
            &[],
            0,
            "—",
            0,
            0,
        );
        assert!(text.contains("Feeds: 3 total (0.4/day)"));
        assert!(text.contains("Bottle 12 oz"));
        assert!(!text.contains("Nursing"));
    }

    #[test]
    fn build_visit_summary_text_includes_sleep_goal_targets_when_set() {
        let tracking = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let text = build_visit_summary_text(
            "Berry",
            "3 months",
            "Mar 4, 2026 – Mar 10, 2026 (7 days)",
            &tracking,
            "14h",
            "2h",
            "4h 30m",
            "day 12h, night 10h",
            0,
            "0/day",
            "0m",
            0,
            "",
            &[],
            0,
            "0/day",
            0,
            "",
            0,
            0,
            &[],
            0,
            &[],
            0,
            "—",
            0,
            0,
        );
        assert!(text.contains("Sleep: 14h total (2h avg/day · Longest stretch 4h 30m)"));
        assert!(text.contains("Sleep goal: day 12h, night 10h"));

        let no_goal = build_visit_summary_text(
            "Berry",
            "3 months",
            "Mar 4, 2026 – Mar 10, 2026 (7 days)",
            &tracking,
            "14h",
            "2h",
            "4h 30m",
            "",
            0,
            "0/day",
            "0m",
            0,
            "",
            &[],
            0,
            "0/day",
            0,
            "",
            0,
            0,
            &[],
            0,
            &[],
            0,
            "—",
            0,
            0,
        );
        assert!(!no_goal.contains("Sleep goal:"));
    }

    #[test]
    fn build_visit_summary_text_includes_bottle_milk_type_breakdown() {
        let tracking = TrackingFlags::from_kinds(&["bottle".to_string()]);
        let breakdown = vec![
            super::BottleBreakdownRow {
                label: "Breast milk".to_string(),
                count: 2,
                volume: "120 ml".to_string(),
                text: String::new(),
            },
            super::BottleBreakdownRow {
                label: "Formula".to_string(),
                count: 1,
                volume: "60 ml".to_string(),
                text: String::new(),
            },
        ];
        let text = build_visit_summary_text(
            "Berry",
            "3 months",
            "Mar 4, 2026 – Mar 10, 2026 (7 days)",
            &tracking,
            "0m",
            "0m",
            "0m",
            "",
            3,
            "0.4/day",
            "0m",
            3,
            "180 ml",
            &breakdown,
            0,
            "0/day",
            0,
            "",
            0,
            0,
            &[],
            0,
            &[],
            0,
            "—",
            0,
            0,
        );
        assert!(text.contains("Bottle 180 ml"));
        assert!(text.contains("Breast milk: 2 (120 ml)"));
        assert!(text.contains("Formula: 1 (60 ml)"));
    }
}

#[cfg(test)]
mod visit_growth_percentile_tests {
    use super::latest_growth_percentiles;
    use crate::db::Event;

    fn growth_event(id: i64, started_at: i64, weight_g: Option<i64>, height_mm: Option<i64>) -> Event {
        Event {
            id,
            family_id: 1,
            child_id: 10,
            kind: "growth".to_string(),
            started_at,
            ended_at: None,
            amount_ml: None,
            duration_minutes: None,
            left_minutes: None,
            right_minutes: None,
            label: None,
            dose: None,
            subtype: None,
            note: None,
            weight_g,
            height_mm,
            head_mm: None,
            temperature_c: None,
            created_by: 1,
            created_at: started_at,
            created_by_name: "Caregiver".to_string(),
        }
    }

    #[test]
    fn latest_measurements_get_approximate_percentiles() {
        let first = growth_event(1, 1_743_000_000, Some(6_500), Some(640));
        let latest = growth_event(2, 1_744_000_000, Some(7_200), Some(670));
        let events = vec![&latest, &first];
        let (rows, hint) = latest_growth_percentiles(&events, Some("male"), "2025-01-15", true, 0);
        assert!(hint.is_none());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Weight");
        assert_eq!(rows[0].value, "7.20 kg");
        assert!(rows[0].percentile.contains("percentile"), "{}", rows[0].percentile);
        assert_eq!(rows[1].label, "Height");
        assert!(rows[1].value.contains("cm"));
    }

    #[test]
    fn missing_sex_or_out_of_range_age_shows_hint_instead_of_percentiles() {
        let event = growth_event(1, 1_744_000_000, Some(7_200), None);
        let events = vec![&event];
        let (rows, hint) = latest_growth_percentiles(&events, None, "2025-01-15", true, 0);
        assert!(rows.is_empty());
        assert!(hint.unwrap().contains("sex"));

        let (rows, hint) = latest_growth_percentiles(&events, Some("male"), "2020-01-01", true, 0);
        assert!(rows.is_empty());
        assert!(hint.unwrap().contains("0-24"));
        let (rows, hint) = latest_growth_percentiles(&[], Some("male"), "2025-01-15", true, 0);
        assert!(rows.is_empty());
        assert!(hint.is_none());
    }
}
