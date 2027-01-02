use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Extension,
};
use chrono::Duration;
use libsql::Connection;
use minijinja::{context, value::Serde};
use serde::Serialize;

use super::error::{render, AppError};
use super::helpers::{maybe_fragment, pick_selected_child, set_header};
use super::reports::{bottle_breakdown_for_events, BottleBreakdownRow};
use super::AppState;
use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child, Event};
use crate::domain::{
    self, age_days, build_insight_cards, build_week_bars, child_views, day_bounds_with_start,
    day_window_label, event_view, filter_tracked_events, format_local_input, growth_summary_for_child,
    guidance_for_age, local_date, logical_local_date, tz_offset, DayBar, EventView, GrowthSummary,
    Guidance, InsightCard, TrackingFlags,
};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct WeekComparisonItem {
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) direction: String,
}

fn direction_for_delta(delta: i64) -> String {
    if delta > 0 {
        "up".to_string()
    } else if delta < 0 {
        "down".to_string()
    } else {
        "flat".to_string()
    }
}

fn build_insights_summary_text(
    child_name: &str,
    age_label: &str,
    cards: &[InsightCard],
    sleep_enabled: bool,
    week_sleep_total: &str,
    week_sleep_avg: &str,
    week_sleep_longest: &str,
    sleep_goal_line: &str,
    bottle_breakdown: &[BottleBreakdownRow],
    comparison: &[WeekComparisonItem],
) -> String {
    let mut lines = Vec::new();
    lines.push(i18n::trf(
        "insights.child_last_7_days_age",
        &[("child", child_name.to_string()), ("age", age_label.to_string())],
    ));
    for card in cards {
        lines.push(i18n::trf(
            "insights.label_value_hint",
            &[
                ("label", card.label.clone()),
                ("value", card.value.clone()),
                ("hint", card.hint.clone()),
            ],
        ));
    }
    if sleep_enabled && !week_sleep_total.is_empty() {
        lines.push(i18n::trf(
            "insights.sleep_week_total_total_avg_avg_day",
            &[
                ("total", week_sleep_total.to_string()),
                ("avg", week_sleep_avg.to_string()),
            ],
        ));
    }
    if sleep_enabled && !week_sleep_longest.is_empty() && week_sleep_longest != "0m" {
        lines.push(i18n::trf(
            "insights.sleep_longest_stretch_value",
            &[("value", week_sleep_longest.to_string())],
        ));
    }
    if sleep_enabled && !sleep_goal_line.is_empty() {
        lines.push(i18n::trf(
            "insights.sleep_goal_7_day_avg_goal",
            &[("goal", sleep_goal_line.to_string())],
        ));
    }
    if !bottle_breakdown.is_empty() {
        for row in bottle_breakdown {
            lines.push(row.text.clone());
        }
    }
    if !comparison.is_empty() {
        let parts: Vec<String> = comparison
            .iter()
            .map(|item| format!("{} {}", item.label, item.value))
            .collect();
        lines.push(i18n::trf(
            "insights.vs_previous_7_days_comparison",
            &[("comparison", parts.join(" · "))],
        ));
    }
    if lines.len() == 1 {
        lines.push(i18n::tr("insights.no_tracked_insights_yet"));
    }
    lines.join("\n")
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct InsightsView {
    pub(crate) age_label: String,
    /// Non-empty when the family uses a non-midnight day boundary (e.g. "4:00 AM – 4:00 AM").
    pub(crate) day_window_label: String,
    pub(crate) tracking: TrackingFlags,
    pub(crate) cards: Vec<InsightCard>,
    pub(crate) week: Vec<DayBar>,
    pub(crate) week_sleep_total: String,
    pub(crate) week_sleep_avg: String,
    pub(crate) bottle_breakdown: Vec<BottleBreakdownRow>,
    pub(crate) week_comparison: Vec<WeekComparisonItem>,
    pub(crate) guidance: Guidance,
    pub(crate) milestones: Vec<EventView>,
    pub(crate) growth: GrowthSummary,
    pub(crate) growth_logs: Vec<EventView>,
    pub(crate) now_local: String,
    pub(crate) summary_text: String,
}

pub(crate) async fn build_insights_view(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    now: i64,
) -> Result<InsightsView, AppError> {
    let metric = user.is_metric();
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let day_start_hour = user.day_start_hour();
    let today = logical_local_date(now, offset, day_start_hour);
    let start_date = today - Duration::days(6);
    let (week_start, _) = day_bounds_with_start(start_date, offset, day_start_hour);
    let (_, week_end) = day_bounds_with_start(today, offset, day_start_hour);
    let raw_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        week_start - 14 * 86400,
        now + 300,
    )
    .await?;
    let events_for_cards: Vec<Event> = filter_tracked_events(
        &raw_events
            .iter()
            .filter(|event| {
                if event.kind == "sleep" {
                    let end = event.ended_at.unwrap_or(now);
                    event.started_at < week_end && end > week_start
                } else {
                    event.started_at >= week_start && event.started_at < week_end.max(now + 300)
                }
            })
            .cloned()
            .collect::<Vec<_>>(),
        &tracking,
    );
    let cards =
        build_insight_cards(&events_for_cards, today, offset, now, metric, &tracking, day_start_hour);
    let all_sleep_events: Vec<Event> = raw_events
        .iter()
        .filter(|event| event.kind == "sleep")
        .cloned()
        .collect();
    let sleep_events: Vec<Event> = all_sleep_events
        .iter()
        .filter(|event| {
            if event.started_at >= week_end {
                return false;
            }
            let end = event.ended_at.unwrap_or(now);
            end > week_start
        })
        .cloned()
        .collect();
    let week = if tracking.sleep {
        build_week_bars(&sleep_events, today, 7, offset, now, None, day_start_hour)
    } else {
        Vec::new()
    };
    let (week_sleep_total, week_sleep_avg, week_sleep_longest, week_sleep_total_secs) = if tracking.sleep {
        let total_secs = domain::sleep_total_secs_for_week(&sleep_events, start_date, offset, now, day_start_hour);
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
        let longest_secs = domain::longest_sleep_secs_in_range(&sleep_events, week_start, week_end, now);
        let longest = if longest_secs <= 0 {
            "0m".to_string()
        } else {
            domain::format_duration_short(longest_secs)
        };
        (total, avg, longest, total_secs)
    } else {
        (String::new(), String::new(), String::new(), 0i64)
    };

    // Week-over-week comparison (current 7 days vs previous 7 days).
    let prev_start_date = start_date - Duration::days(7);
    let (prev_week_start, _) = day_bounds_with_start(prev_start_date, offset, day_start_hour);
    let prev_week_end = week_start; // exclusive, same as start of current window
    let mut week_comparison: Vec<WeekComparisonItem> = Vec::new();
    if tracking.sleep {
        let prev_sleep_total_secs =
            domain::sleep_total_secs_for_week(&all_sleep_events, prev_start_date, offset, now, day_start_hour);
        let prev_has_sleep = all_sleep_events.iter().any(|event| {
            let end = event.ended_at.unwrap_or(now);
            event.started_at < prev_week_end && end > prev_week_start
        });
        if prev_has_sleep {
            let delta = (week_sleep_total_secs / 7) - (prev_sleep_total_secs / 7);
            week_comparison.push(WeekComparisonItem {
                label: i18n::tr("insights.comparison_sleep_avg_day"),
                value: domain::format_signed_duration_short(delta),
                direction: direction_for_delta(delta),
            });
        }
    }
    if tracking.feeds {
        let cur_feeds = raw_events
            .iter()
            .filter(|event| {
                (event.kind == "nursing" || event.kind == "bottle")
                    && event.started_at >= week_start
                    && event.started_at < week_end.max(now + 300)
            })
            .count() as i64;
        let prev_feeds = raw_events
            .iter()
            .filter(|event| {
                (event.kind == "nursing" || event.kind == "bottle")
                    && event.started_at >= prev_week_start
                    && event.started_at < prev_week_end
            })
            .count() as i64;
        if prev_feeds > 0 {
            let delta = cur_feeds - prev_feeds;
            week_comparison.push(WeekComparisonItem {
                label: i18n::tr("insights.comparison_feeds"),
                value: domain::format_signed_count(delta),
                direction: direction_for_delta(delta),
            });
        }
    }
    if tracking.diaper {
        let cur_diapers = raw_events
            .iter()
            .filter(|event| {
                event.kind == "diaper"
                    && event.started_at >= week_start
                    && event.started_at < week_end.max(now + 300)
            })
            .count() as i64;
        let prev_diapers = raw_events
            .iter()
            .filter(|event| {
                event.kind == "diaper"
                    && event.started_at >= prev_week_start
                    && event.started_at < prev_week_end
            })
            .count() as i64;
        if prev_diapers > 0 {
            let delta = cur_diapers - prev_diapers;
            week_comparison.push(WeekComparisonItem {
                label: i18n::tr("insights.comparison_diapers"),
                value: domain::format_signed_count(delta),
                direction: direction_for_delta(delta),
            });
        }
    }
    let age_days_value = age_days(&child.birth_date, today);
    let guidance = guidance_for_age(age_days_value);
    let milestone_events = if tracking.milestone {
        db::recent_by_kind(conn, user.family_id, child.id, "milestone", 5).await?
    } else {
        Vec::new()
    };
    let milestones = milestone_events
        .iter()
        .map(|event| event_view(event, offset, now, metric, Some(&child.birth_date), None))
        .collect();
    let growth_events = if tracking.growth {
        db::recent_by_kind(conn, user.family_id, child.id, "growth", 50).await?
    } else {
        Vec::new()
    };
    let growth = growth_summary_for_child(
        &growth_events,
        metric,
        offset,
        &child.birth_date,
        child.sex.as_deref(),
    );
    let growth_logs = growth_events
        .iter()
        .take(5)
        .map(|event| event_view(event, offset, now, metric, Some(&child.birth_date), None))
        .collect();

    let sleep_goal_line = if tracking.sleep
        && (child.sleep_goal_day_minutes.is_some() || child.sleep_goal_night_minutes.is_some())
    {
        let mut day_total = 0i64;
        let mut night_total = 0i64;
        for index in 0..7 {
            let date = start_date + Duration::days(index);
            let (ds, de) = day_bounds_with_start(date, offset, day_start_hour);
            let cap = now.min(de);
            let (d, n) = domain::day_night_sleep_secs(&sleep_events, ds, cap, day_start_hour);
            day_total += d;
            night_total += n;
        }
        domain::sleep_goal_line(child, day_total / 7, night_total / 7).unwrap_or_default()
    } else {
        String::new()
    };

    let bottle_breakdown = if tracking.bottle {
        bottle_breakdown_for_events(&events_for_cards, metric)
    } else {
        Vec::new()
    };

    let age_label = domain::age_label(&child.birth_date, today);
    let summary_text = build_insights_summary_text(
        &child.name,
        &age_label,
        &cards,
        tracking.sleep,
        &week_sleep_total,
        &week_sleep_avg,
        &week_sleep_longest,
        &sleep_goal_line,
        &bottle_breakdown,
        &week_comparison,
    );

    Ok(InsightsView {
        age_label,
        day_window_label: day_window_label(day_start_hour),
        tracking,
        cards,
        week,
        week_sleep_total,
        week_sleep_avg,
        bottle_breakdown,
        week_comparison,
        guidance,
        milestones,
        growth,
        growth_logs,
        now_local: format_local_input(now, offset),
        summary_text,
    })
}

pub(super) async fn insights_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    match render_insights_page(&state, &user, &headers, "", StatusCode::OK).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

pub(super) async fn render_insights_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    error: &str,
    status: StatusCode,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now, user.is_metric());
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let insights = match selected.as_ref() {
        Some(child) => Some(build_insights_view(&conn, user, child, offset, now).await?),
        None => None,
    };
    let ctx = context! {
        title => "common.insights",
        active_nav => "insights",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        insights => Serde(insights),
        can_write => user.can_write(),
        error => error,
        today_date => local_date(now, offset).format("%Y-%m-%d").to_string(),
    };
    let html = maybe_fragment(headers, render(state, "insights.html", ctx)?);
    Ok((status, Html(html)).into_response())
}

pub(super) async fn export_insights_summary_txt(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    match render_export_insights_summary_txt(&state, &user, &headers).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

pub(super) async fn render_export_insights_summary_txt(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let insights = build_insights_view(&conn, user, &child, offset, now).await?;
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
    let filename = format!("{slug}-insights-7-days.txt");
    let mut response = (StatusCode::OK, insights.summary_text).into_response();
    set_header(&mut response, "content-type", "text/plain; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!("attachment; filename=\"{filename}\""),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

#[derive(Serialize)]
struct InsightsExport {
    child_name: String,
    age_label: String,
    window: String,
    day_window_label: String,
    sleep_week_total: String,
    sleep_week_avg: String,
    cards: Vec<InsightCard>,
    week_comparison: Vec<WeekComparisonItem>,
    summary_text: String,
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn insights_csv(child_name: &str, age_label: &str, insights: &InsightsView) -> String {
    let mut out = String::from("child,age,window_days,label,value,hint\n");
    for card in &insights.cards {
        out.push_str(&csv_escape(child_name));
        out.push(',');
        out.push_str(&csv_escape(age_label));
        out.push_str(",7,");
        out.push_str(&csv_escape(&card.label));
        out.push(',');
        out.push_str(&csv_escape(&card.value));
        out.push(',');
        out.push_str(&csv_escape(&card.hint));
        out.push('\n');
    }
    out
}

pub(super) async fn export_insights_csv(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    match render_export_insights_csv(&state, &user, &headers).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

pub(super) async fn render_export_insights_csv(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let insights = build_insights_view(&conn, user, &child, offset, now).await?;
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
    let filename = format!("{slug}-insights-7-days.csv");
    let body = insights_csv(&child.name, &insights.age_label, &insights);
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "text/csv; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!("attachment; filename=\"{filename}\""),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

pub(super) async fn export_insights_json(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    match render_export_insights_json(&state, &user, &headers).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

pub(super) async fn render_export_insights_json(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let Some(child) = pick_selected_child(&children, headers) else {
        return Ok(Redirect::to("/app").into_response());
    };
    let insights = build_insights_view(&conn, user, &child, offset, now).await?;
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
    let filename = format!("{slug}-insights-7-days.json");
    let payload = InsightsExport {
        child_name: child.name.clone(),
        age_label: insights.age_label.clone(),
        window: "last_7_days".to_string(),
        day_window_label: insights.day_window_label.clone(),
        sleep_week_total: insights.week_sleep_total.clone(),
        sleep_week_avg: insights.week_sleep_avg.clone(),
        cards: insights.cards.clone(),
        week_comparison: insights.week_comparison.clone(),
        summary_text: insights.summary_text.clone(),
    };
    let body = serde_json::to_string_pretty(&payload).map_err(|err| {
        AppError::Internal(format!("failed to serialize insights export: {err}"))
    })?;
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!("attachment; filename=\"{filename}\""),
    );
    set_header(&mut response, "cache-control", "no-store");
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(label: &str, value: &str, hint: &str) -> InsightCard {
        InsightCard {
            label: label.to_string(),
            value: value.to_string(),
            hint: hint.to_string(),
        }
    }

    #[test]
    fn insights_summary_includes_sleep_goal_context_when_set() {
        let cards = vec![card("Feeds", "12", "1.7/day")];
        let text = build_insights_summary_text(
            "Berry",
            "3 months",
            &cards,
            true,
            "14h",
            "2h",
            "3h 20m",
            "Day sleep 2h of 3h goal · Night sleep 7h of 10h goal",
            &[],
            &[],
        );
        assert!(text.contains("😴 Sleep week: 14h total · 2h avg/day"));
        assert!(text.contains("🛌 Longest stretch: 3h 20m"));
        assert!(text.contains(
            "🌙 Sleep goal (7-day avg): Day sleep 2h of 3h goal · Night sleep 7h of 10h goal"
        ));

        let no_goal = build_insights_summary_text("Berry", "3 months", &cards, true, "14h", "2h", "0m", "", &[], &[]);
        assert!(!no_goal.contains("Sleep goal"));
    }

    #[test]
    fn insights_summary_omits_sleep_goal_when_sleep_disabled() {
        let cards = vec![card("Feeds", "12", "1.7/day")];
        let text = build_insights_summary_text(
            "Berry",
            "3 months",
            &cards,
            false,
            "",
            "",
            "",
            "Day sleep 2h of 3h goal",
            &[],
            &[],
        );
        assert!(!text.contains("Sleep goal"));
        assert!(!text.contains("Sleep week"));
    }

    #[test]
    fn insights_summary_includes_week_over_week_comparison_when_present() {
        let cards = vec![card("Feeds", "12", "1.7/day")];
        let comparison = vec![
            WeekComparisonItem { label: "Sleep avg/day".to_string(), value: "+30m".to_string(), direction: "up".to_string() },
            WeekComparisonItem { label: "Feeds".to_string(), value: "-2".to_string(), direction: "down".to_string() },
        ];
        let text = build_insights_summary_text("Berry", "3 months", &cards, true, "14h", "2h", "3h", "", &[], &comparison);
        assert!(text.contains("Sleep avg/day +30m"));
        assert!(text.contains("Feeds -2"));
        assert!(text.contains("Vs previous 7 days"));
    }

    #[test]
    fn insights_summary_includes_bottle_breakdown_lines() {
        let cards = vec![card("Feeds", "12", "1.7/day")];
        let breakdown = vec![BottleBreakdownRow {
            label: "Formula".to_string(),
            count: 3,
            volume: "12 oz".to_string(),
            text: "  - Formula: 3 (12 oz)".to_string(),
        }];
        let text = build_insights_summary_text(
            "Berry",
            "3 months",
            &cards,
            false,
            "",
            "",
            "",
            "",
            &breakdown,
            &[],
        );
        assert!(text.contains("  - Formula: 3 (12 oz)"));
    }

    #[test]
    fn comparison_direction_tracks_sign() {
        assert_eq!(direction_for_delta(10), "up");
        assert_eq!(direction_for_delta(-1), "down");
        assert_eq!(direction_for_delta(0), "flat");
    }

    #[test]
    fn insights_csv_includes_header_and_cards() {
        let insights = InsightsView {
            age_label: "3 months".to_string(),
            day_window_label: String::new(),
            tracking: TrackingFlags::from_kinds(&["sleep".to_string()]),
            cards: vec![
                card("Avg sleep / day", "12.5h", "Last 7 days"),
                card("Feeds/day", "8.0", "Last 7 days"),
            ],
            week: Vec::new(),
            week_sleep_total: "87h 30m".to_string(),
            week_sleep_avg: "12h 30m".to_string(),
            bottle_breakdown: Vec::new(),
            week_comparison: Vec::new(),
            guidance: Guidance { title: "t".into(), sleep: "s".into(), feeding: "f".into(), play: "p".into() },
            milestones: Vec::new(),
            growth: GrowthSummary::default(),
            growth_logs: Vec::new(),
            now_local: String::new(),
            summary_text: String::new(),
        };
        let csv = insights_csv("Berry", "3 months", &insights);
        assert!(csv.starts_with("child,age,window_days,label,value,hint\n"));
        assert!(csv.contains("Berry,3 months,7,Avg sleep / day,12.5h,Last 7 days"));
        assert!(csv.contains("Feeds/day,8.0,Last 7 days"));
    }

    #[test]
    fn insights_csv_escapes_commas_and_quotes() {
        let insights = InsightsView {
            age_label: "3 months".to_string(),
            day_window_label: String::new(),
            tracking: TrackingFlags::from_kinds(&[]),
            cards: vec![card("Label, with comma", "1\"2", "hint")],
            week: Vec::new(),
            week_sleep_total: String::new(),
            week_sleep_avg: String::new(),
            bottle_breakdown: Vec::new(),
            week_comparison: Vec::new(),
            guidance: Guidance { title: "t".into(), sleep: "s".into(), feeding: "f".into(), play: "p".into() },
            milestones: Vec::new(),
            growth: GrowthSummary::default(),
            growth_logs: Vec::new(),
            now_local: String::new(),
            summary_text: String::new(),
        };
        let csv = insights_csv("Be,rry", "3 months", &insights);
        assert!(csv.contains("\"Be,rry\""));
        assert!(csv.contains("\"Label, with comma\""));
        assert!(csv.contains("\"1\"\"2\""));
    }
}
