use axum::{
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    Extension,
};
use chrono::NaiveDate;
use libsql::Connection;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};

use super::error::{render, AppError};
use super::reports::BottleBreakdownRow;
use super::helpers::{
    child_cookie, current_path, error_redirect, htmx_redirect, is_htmx, maybe_fragment,
    pick_selected_child, redirect_with_cookie, set_header, trigger,
};
use super::settings::render_settings_page;
use super::AppState;
use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child};
use crate::domain::{
    self, age_days, child_views, day_bounds_with_start, day_window_label, event_view,
    events_for_day, filter_tracked_events, format_date_long, format_duration_short,
    format_local_input, input_temperature_from_c, input_volume_from_ml, local_date,
    logical_local_date, parse_date, sweetspot_with_window, tile_summary, today_summary,
    today_summary_text, tz_offset, EventView, SweetSpotView, TileView, TodaySummary,
    TrackingFlags,
};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SleepTileView {
    headline: String,
    summary: String,
    timer_started_at: Option<i64>,
    timer_started_by: String,
}

#[derive(Clone, Debug, Serialize)]
struct TimerNursingView {
    started_at: i64,
    left_seconds: i64,
    right_seconds: i64,
    active_side: String,
    side_since: Option<i64>,
    started_by: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct NursingTileView {
    summary: String,
    timer: Option<TimerNursingView>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct HomeView {
    pub(crate) child_id: i64,
    pub(crate) units: String,
    pub(crate) is_metric: bool,
    pub(crate) now_local: String,
    pub(crate) sleep_start_default: String,
    pub(crate) sleep_end_default: String,
    pub(crate) age_label: String,
    pub(crate) today_label: String,
    /// Non-empty when the family uses a non-midnight day boundary (e.g. "4:00 AM – 4:00 AM").
    pub(crate) day_window_label: String,
    pub(crate) tracking: TrackingFlags,
    pub(crate) sweetspot: SweetSpotView,
    pub(crate) sleep_goal_line: String,
    pub(crate) feed_goal_line: String,
    pub(crate) sleep: SleepTileView,
    pub(crate) nursing: NursingTileView,
    pub(crate) tiles: Vec<TileView>,
    pub(crate) today: TodaySummary,
    pub(crate) today_summary_text: String,
    pub(crate) recent: Vec<EventView>,
    pub(crate) bottle_breakdown: Vec<BottleBreakdownRow>,
    pub(crate) bottle_last_amount: String,
    pub(crate) bottle_last_subtype: String,
    pub(crate) pumping_last_amount: String,
    pub(crate) pumping_last_duration: String,
    pub(crate) medicine_last_name: String,
    pub(crate) medicine_last_dose: String,
    pub(crate) vaccination_last_name: String,
    pub(crate) diaper_last_subtype: String,
    pub(crate) solids_last_foods: String,
    pub(crate) temperature_last_value: String,
    pub(crate) feed_reminder_line: String,
    pub(crate) feed_reminder_due: bool,
    pub(crate) medicine_reminder_line: String,
    pub(crate) medicine_reminder_due: bool,
}

/// Kinds visible on the home page: the family's enabled trackers plus
/// imported activities, matching `TrackingFlags::contains`.
fn tracked_event_kinds(tracking: &TrackingFlags) -> Vec<String> {
    let mut kinds: Vec<String> = db::TRACKABLE_KINDS
        .iter()
        .filter(|kind| **kind != "activity" && tracking.contains(kind))
        .map(|kind| (*kind).to_string())
        .collect();
    // Imported activities predate tracker choices; always show them.
    kinds.push("activity".to_string());
    kinds
}

pub(super) fn seconds_to_minutes(seconds: i64) -> i64 {
    if seconds <= 0 {
        0
    } else {
        (seconds + 59) / 60
    }
}

pub(crate) async fn build_home_view(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    now: i64,
) -> Result<HomeView, AppError> {
    let metric = user.is_metric();
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let day_start_hour = user.day_start_hour();
    let today = logical_local_date(now, offset, day_start_hour);
    let (day_start, day_end) = day_bounds_with_start(today, offset, day_start_hour);

    let active = db::active_sleep(conn, user.family_id, child.id).await?;
    let recent_sleeps = if tracking.sleep {
        db::recent_sleeps(conn, user.family_id, child.id, now - 14 * 86400).await?
    } else {
        Vec::new()
    };
    let age_days_value = age_days(&child.birth_date, today);
    let sweetspot_view = if tracking.sleep {
        sweetspot_with_window(
            age_days_value,
            &recent_sleeps,
            active.as_ref(),
            now,
            offset,
            child.wake_window_override_minutes,
        )
    } else {
        // Do not build a prediction from sleep logs the family turned off.
        sweetspot_with_window(age_days_value, &[], None, now, offset, None)
    };

    // A disabled tracker never surfaces its timer to the page, even if a
    // device still has one running; turning it off clears open timers.
    let timer_sleep_start = if tracking.sleep {
        active.as_ref().map(|sleep| sleep.started_at)
    } else {
        None
    };
    let timer_sleep_by = if tracking.sleep {
        active
            .as_ref()
            .map(|sleep| sleep.created_by_name.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let latest_sleep =
        db::latest_completed_by_kind(conn, user.family_id, child.id, "sleep").await?;
    let sleep_tile = if let Some(sleep) = latest_sleep.as_ref() {
        let end = sleep.ended_at.unwrap_or(sleep.started_at);
        let awake_for = (now - end).max(0);
        SleepTileView {
            headline: i18n::tr("home.start_sleep"),
            summary: i18n::trf(
                "home.awake_for_awake_last_sleep_sleep",
                &[
                    ("awake", format_duration_short(awake_for)),
                    ("sleep", format_duration_short(end - sleep.started_at)),
                ],
            ),
            timer_started_at: timer_sleep_start,
            timer_started_by: timer_sleep_by,
        }
    } else {
        SleepTileView {
            headline: i18n::tr("home.start_sleep"),
            summary: i18n::tr("home.no_sleep_logged_yet"),
            timer_started_at: timer_sleep_start,
            timer_started_by: timer_sleep_by,
        }
    };

    let active_nursing = db::active_nursing(conn, user.family_id, child.id).await?;
    let latest_nursing = db::latest_by_kind(conn, user.family_id, child.id, "nursing").await?;
    let nursing_timer = if tracking.nursing {
        active_nursing.as_ref().map(|session| TimerNursingView {
            started_at: session.started_at,
            left_seconds: session.left_seconds.max(0),
            right_seconds: session.right_seconds.max(0),
            active_side: session.active_side.clone().unwrap_or_default(),
            side_since: session.side_since,
            started_by: session.created_by_name.clone(),
        })
    } else {
        None
    };
    let mut nursing_tile = NursingTileView {
        summary: tile_summary("nursing", latest_nursing.as_ref(), now, metric),
        timer: nursing_timer,
    };

    let mut tiles = Vec::new();
    let mut bottle_last_amount = String::new();
    let mut bottle_last_subtype = String::new();
    let mut last_bottle_at: Option<i64> = None;
    let mut pumping_last_amount = String::new();
    let mut pumping_last_duration = String::new();
    let mut medicine_last_name = String::new();
    let mut medicine_last_dose = String::new();
    let mut vaccination_last_name = String::new();
    let mut last_medicine_at: Option<i64> = None;
    let mut diaper_last_subtype = String::new();
    let mut solids_last_foods = String::new();
    let mut temperature_last_value = String::new();
    for (kind, title) in [
        ("bottle", "tracker.bottle"),
        ("diaper", "tracker.diaper"),
        ("pumping", "tracker.pumping"),
        ("solids", "tracker.solids"),
        ("growth", "tracker.growth"),
        ("medicine", "tracker.medicine"),
        ("temperature", "tracker.temperature"),
        ("vaccination", "tracker.vaccination"),
        ("milestone", "tracker.milestone"),
        ("activity", "tracker.activity"),
    ] {
        if !tracking.contains(kind) {
            continue;
        }
        let latest = db::latest_by_kind(conn, user.family_id, child.id, kind).await?;
        if kind == "bottle" {
            if let Some(event) = latest.as_ref() {
                last_bottle_at = Some(event.started_at);
                if let Some(ml) = event.amount_ml {
                    bottle_last_amount = input_volume_from_ml(ml, metric);
                }
                bottle_last_subtype = event.subtype.clone().unwrap_or_default();
            }
        } else if kind == "pumping" {
            if let Some(event) = latest.as_ref() {
                if let Some(ml) = event.amount_ml {
                    pumping_last_amount = input_volume_from_ml(ml, metric);
                }
                if let Some(mins) = event.duration_minutes {
                    if mins > 0 {
                        pumping_last_duration = mins.to_string();
                    }
                }
            }
        } else if kind == "medicine" {
            if let Some(event) = latest.as_ref() {
                medicine_last_name = event.label.clone().unwrap_or_default();
                medicine_last_dose = event.dose.clone().unwrap_or_default();
                last_medicine_at = Some(event.started_at);
            }
        } else if kind == "vaccination" {
            if let Some(event) = latest.as_ref() {
                vaccination_last_name = event.label.clone().unwrap_or_default();
            }
        } else if kind == "diaper" {
            if let Some(event) = latest.as_ref() {
                diaper_last_subtype = event.subtype.clone().unwrap_or_default();
            }
        } else if kind == "solids" {
            if let Some(event) = latest.as_ref() {
                solids_last_foods = event.label.clone().unwrap_or_default();
            }
        } else if kind == "temperature" {
            if let Some(event) = latest.as_ref() {
                if let Some(celsius) = event.temperature_c {
                    temperature_last_value = input_temperature_from_c(celsius, metric);
                }
            }
        }
        tiles.push(TileView {
            kind: kind.to_string(),
            title: i18n::tr(title),
            summary: tile_summary(kind, latest.as_ref(), now, metric),
        });
    }

    let raw_today_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        day_start - 14 * 86400,
        day_end + 60,
    )
    .await?;
    let today_events = filter_tracked_events(
        &events_for_day(&raw_today_events, day_start, day_end, now),
        &tracking,
    );
    let summary = today_summary(&today_events, day_start, day_end, now, metric);
    let sleep_goal_line = if tracking.sleep {
        let (day_secs, night_secs) = domain::day_night_sleep_secs(&today_events, day_start, now, day_start_hour);
        domain::sleep_goal_line(child, day_secs, night_secs).unwrap_or_default()
    } else {
        String::new()
    };

    // Show today's bottle total and goal progress on the bottle tile so caregivers
    // can see daily intake at a glance.
    let mut feed_goal_line = String::new();
    let mut bottle_breakdown: Vec<BottleBreakdownRow> = Vec::new();
    if tracking.bottle {
        let bottle_ml_today = domain::bottle_ml_in_range(&today_events, day_start, day_end);
        feed_goal_line = domain::feed_goal_line(child, bottle_ml_today, metric).unwrap_or_default();
        bottle_breakdown = super::reports::bottle_breakdown_for_events(&today_events, metric);
        if let Some(tile) = tiles.iter_mut().find(|tile| tile.kind == "bottle") {
            if tile.summary != i18n::tr("common.tap_to_log") {
                if !feed_goal_line.is_empty() {
                    tile.summary = i18n::trf(
                        "home.summary_detail",
                        &[("summary", tile.summary.clone()), ("detail", feed_goal_line.clone())],
                    );
                } else if bottle_ml_today > 0 {
                    tile.summary = i18n::trf(
                        "home.summary_detail_today",
                        &[
                            ("summary", tile.summary.clone()),
                            ("detail", domain::volume_ml_text(bottle_ml_today, metric)),
                        ],
                    );
                }
            }
        }
    }

    // Show today's wet/dirty diaper breakdown on the diaper tile so caregivers can see the day at a glance.
    if tracking.diaper {
        let diaper_events_today: Vec<_> = today_events
            .iter()
            .filter(|event| event.kind == "diaper")
            .collect();
        if !diaper_events_today.is_empty() {
            let wet = diaper_events_today
                .iter()
                .filter(|event| matches!(event.subtype.as_deref(), Some("wet") | Some("both")))
                .count();
            let dirty = diaper_events_today
                .iter()
                .filter(|event| matches!(event.subtype.as_deref(), Some("dirty") | Some("both")))
                .count();
            let mut parts: Vec<String> = Vec::new();
            if wet > 0 {
                parts.push(i18n::trf("home.count_wet", &[("count", wet.to_string())]));
            }
            if dirty > 0 {
                parts.push(i18n::trf("home.count_dirty", &[("count", dirty.to_string())]));
            }
            if !parts.is_empty() {
                if let Some(tile) = tiles.iter_mut().find(|tile| tile.kind == "diaper") {
                    if tile.summary != i18n::tr("common.tap_to_log") {
                        tile.summary = i18n::trf(
                            "home.summary_detail_today",
                            &[
                                ("summary", tile.summary.clone()),
                                ("detail", parts.join(", ")),
                            ],
                        );
                    }
                }
            }
        }
    }

    // Show today's activity count on the activity tile so caregivers can see daily activity at a glance.
    let activity_count_today = today_events
        .iter()
        .filter(|event| event.kind == "activity")
        .count();
    if activity_count_today > 0 {
        if let Some(tile) = tiles.iter_mut().find(|tile| tile.kind == "activity") {
            if tile.summary != i18n::tr("common.tap_to_log") {
                let label = i18n::trn("home.1_activity_today", activity_count_today as i64, );
                tile.summary = i18n::trf(
                    "home.summary_detail",
                    &[("summary", tile.summary.clone()), ("detail", label)],
                );
            }
        }
    }

    // Show today's nursing total on the nursing tile so caregivers can see daily feeding time at a glance.
    // Count only sessions that started today, matching the day-summary semantics.
    if tracking.nursing {
        let nursing_minutes_today: i64 = today_events
            .iter()
            .filter(|event| event.kind == "nursing")
            .filter(|event| event.started_at >= day_start && event.started_at < day_end)
            .map(|event| event.left_minutes.unwrap_or(0) + event.right_minutes.unwrap_or(0))
            .sum();
        if nursing_minutes_today > 0 && nursing_tile.summary != i18n::tr("common.tap_to_log") {
            nursing_tile.summary = i18n::trf(
                "home.summary_detail_today",
                &[
                    ("summary", nursing_tile.summary.clone()),
                    (
                        "detail",
                        format_duration_short(nursing_minutes_today * 60),
                    ),
                ],
            );
        }
    }

    // Show today's pumping total on the pumping tile so caregivers can see daily output at a glance.
    if tracking.pumping {
        let pump_events_today: Vec<_> = today_events
            .iter()
            .filter(|event| event.kind == "pumping")
            .collect();
        if !pump_events_today.is_empty() {
            let pump_ml_today: i64 = pump_events_today
                .iter()
                .filter_map(|event| event.amount_ml)
                .sum();
            let pump_minutes_today: i64 = pump_events_today
                .iter()
                .filter_map(|event| event.duration_minutes)
                .sum();
            let today_total = if pump_ml_today > 0 {
                domain::volume_ml_text(pump_ml_today, metric)
            } else if pump_minutes_today > 0 {
                format_duration_short(pump_minutes_today * 60)
            } else {
                String::new()
            };
            if !today_total.is_empty() {
                if let Some(tile) = tiles.iter_mut().find(|tile| tile.kind == "pumping") {
                    if tile.summary != i18n::tr("common.tap_to_log") {
                        tile.summary = i18n::trf(
                            "home.summary_detail_today",
                            &[
                                ("summary", tile.summary.clone()),
                                ("detail", today_total.clone()),
                            ],
                        );
                    }
                }
            }
        }
    }

    // Show today's solids count on the solids tile so caregivers can see meal frequency at a glance.
    if tracking.solids {
        let solids_count_today = today_events
            .iter()
            .filter(|event| event.kind == "solids")
            .count();
        if solids_count_today > 0 {
            if let Some(tile) = tiles.iter_mut().find(|tile| tile.kind == "solids") {
                if tile.summary != i18n::tr("common.tap_to_log") {
                    let label = i18n::trn("home.1_meal_today", solids_count_today as i64, );
                    tile.summary = i18n::trf(
                        "home.summary_detail",
                        &[("summary", tile.summary.clone()), ("detail", label)],
                    );
                }
            }
        }
    }

    // Show today's medicine count on the medicine tile so caregivers can see doses at a glance.
    if tracking.medicine {
        let medicine_count_today = today_events
            .iter()
            .filter(|event| event.kind == "medicine")
            .count();
        if medicine_count_today > 0 {
            if let Some(tile) = tiles.iter_mut().find(|tile| tile.kind == "medicine") {
                if tile.summary != i18n::tr("common.tap_to_log") {
                    let label = i18n::trn("home.1_dose_today", medicine_count_today as i64, );
                    tile.summary = i18n::trf(
                        "home.summary_detail",
                        &[("summary", tile.summary.clone()), ("detail", label)],
                    );
                }
            }
        }
    }

    // Show today's vaccination count on the vaccination tile.
    if tracking.vaccination {
        let vaccination_count_today = today_events
            .iter()
            .filter(|event| event.kind == "vaccination")
            .count();
        if vaccination_count_today > 0 {
            if let Some(tile) = tiles.iter_mut().find(|tile| tile.kind == "vaccination") {
                if tile.summary != i18n::tr("common.tap_to_log") {
                    let label =
                        i18n::trn("home.1_vaccination_today", vaccination_count_today as i64);
                    tile.summary = i18n::trf(
                        "home.summary_detail",
                        &[("summary", tile.summary.clone()), ("detail", label)],
                    );
                }
            }
        }
    }

    // Show today's temperature reading count on the temperature tile so caregivers can see check-ins at a glance.
    if tracking.temperature {
        let temp_count_today = today_events
            .iter()
            .filter(|event| event.kind == "temperature")
            .count();
        if temp_count_today > 0 {
            if let Some(tile) = tiles.iter_mut().find(|tile| tile.kind == "temperature") {
                if tile.summary != i18n::tr("common.tap_to_log") {
                    let label = i18n::trn("home.1_reading_today", temp_count_today as i64, );
                    tile.summary = i18n::trf(
                        "home.summary_detail",
                        &[("summary", tile.summary.clone()), ("detail", label)],
                    );
                }
            }
        }
    }

    let recent_kinds = tracked_event_kinds(&tracking);
    let recent_events = db::list_events_filtered(
        conn,
        user.family_id,
        child.id,
        None,
        Some(&recent_kinds),
        None,
        None,
        5,
        0,
    )
    .await?;
    let recent_ids: Vec<i64> = recent_events.iter().map(|e| e.id).collect();
    let photo_map = db::attachment_photo_ids_for_events(conn, user.family_id, &recent_ids)
        .await
        .unwrap_or_default();
    let recent = recent_events
        .iter()
        .map(|event| {
            event_view(
                event,
                offset,
                now,
                metric,
                Some(&child.birth_date),
                photo_map.get(&event.id).copied(),
            )
        })
        .collect();

    let (feed_reminder_line, feed_reminder_due) = if (tracking.nursing || tracking.bottle)
        && child.feed_interval_minutes.unwrap_or(0) > 0
    {
        let interval_minutes = child.feed_interval_minutes.unwrap_or(0);
        let last_nursing_at = if tracking.nursing {
            latest_nursing
                .as_ref()
                .map(|event| event.ended_at.unwrap_or(event.started_at))
        } else {
            None
        };
        let last_bottle_at = if tracking.bottle {
            if last_bottle_at.is_some() {
                last_bottle_at
            } else {
                db::latest_by_kind(conn, user.family_id, child.id, "bottle")
                    .await?
                    .map(|event| event.started_at)
            }
        } else {
            None
        };
        let last_feed_at = [last_nursing_at, last_bottle_at].into_iter().flatten().max();
        let nursing_active = tracking.nursing && active_nursing.is_some();
        if nursing_active {
            (
                i18n::trf(
                    "home.feeding_now_next_due_when_after_this_feed",
                    &[("when", format_duration_short(interval_minutes * 60))],
                ),
                false,
            )
        } else if let Some(last_feed_at) = last_feed_at {
            let due_at = last_feed_at + interval_minutes * 60;
            if now >= due_at {
                let overdue = domain::time_ago(due_at, now);
                let line = if overdue == i18n::tr("common.just_now") {
                    i18n::tr("home.feed_due_now")
                } else {
                    i18n::trf("home.feed_due_overdue", &[("overdue", overdue)])
                };
                (line, true)
            } else {
                (
                    i18n::trf(
                        "home.next_feed_around_when",
                        &[("when", domain::format_time(due_at, offset))],
                    ),
                    false,
                )
            }
        } else {
            (i18n::tr("home.next_feed_reminder_on_log_a_feed_to_start"), false)
        }
    } else {
        (String::new(), false)
    };

    let (medicine_reminder_line, medicine_reminder_due) = if tracking.medicine
        && child.medicine_interval_minutes.unwrap_or(0) > 0
    {
        let interval_minutes = child.medicine_interval_minutes.unwrap_or(0);
        if let Some(last_at) = last_medicine_at {
            let due_at = last_at + interval_minutes * 60;
            if now >= due_at {
                let overdue = domain::time_ago(due_at, now);
                let line = if overdue == i18n::tr("common.just_now") {
                    i18n::tr("home.medicine_due_now")
                } else {
                    i18n::trf("home.medicine_due_overdue", &[("overdue", overdue)])
                };
                (line, true)
            } else {
                (
                    i18n::trf(
                        "home.next_medicine_around_when",
                        &[("when", domain::format_time(due_at, offset))],
                    ),
                    false,
                )
            }
        } else {
            (
                i18n::tr("home.next_medicine_reminder_on_log_a_dose_to_start"),
                false,
            )
        }
    } else {
        (String::new(), false)
    };

    let bottle_breakdown_lines: Vec<String> = if tracking.bottle {
        bottle_breakdown.iter().map(|row| row.text.clone()).collect()
    } else {
        Vec::new()
    };
    let today_summary_text = today_summary_text(
        &child.name,
        &format_date_long(today),
        &summary,
        &tracking,
        if tracking.sleep { sleep_goal_line.as_str() } else { "" },
        if tracking.bottle { feed_goal_line.as_str() } else { "" },
        &bottle_breakdown_lines,
    );

    Ok(HomeView {
        child_id: child.id,
        units: user.units.clone(),
        is_metric: metric,
        now_local: format_local_input(now, offset),
        sleep_start_default: format_local_input(now - 3600, offset),
        sleep_end_default: format_local_input(now, offset),
        age_label: domain::age_label(&child.birth_date, today),
        today_label: format_date_long(today),
        day_window_label: day_window_label(day_start_hour),
        tracking,
        sweetspot: sweetspot_view,
        sleep_goal_line,
        feed_goal_line,
        sleep: sleep_tile,
        nursing: nursing_tile,
        tiles,
        today: summary,
        today_summary_text,
        recent,
        bottle_breakdown,
        bottle_last_amount,
        bottle_last_subtype,
        pumping_last_amount,
        pumping_last_duration,
        medicine_last_name,
        medicine_last_dose,
        vaccination_last_name,
        diaper_last_subtype,
        solids_last_foods,
        temperature_last_value,
        feed_reminder_line,
        feed_reminder_due,
        medicine_reminder_line,
        medicine_reminder_due,
    })
}

async fn render_home_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    home_error: &str,
    child_error: &str,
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
    let home = match selected.as_ref() {
        Some(child) => Some(build_home_view(&conn, user, child, offset, now).await?),
        None => None,
    };
    let today_date = local_date(now, offset).format("%Y-%m-%d").to_string();
    let ctx = context! {
        title => "common.today",
        active_nav => "home",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        home => Serde(home),
        can_write => user.can_write(),
        child_error => child_error,
        home_error => home_error,
        today_date => today_date,
    };
    let html = maybe_fragment(headers, render(state, "home.html", ctx)?);
    Ok((status, Html(html)).into_response())
}

pub(super) async fn app_home(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(user): Extension<CurrentUser>,
) -> Response {
    match render_home_page(&state, &user, &headers, "", "", StatusCode::OK).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

pub(super) async fn home_content_partial(
    state: &AppState,
    user: &CurrentUser,
    child: &Child,
    headers: &HeaderMap,
    toast: Option<&str>,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let home = build_home_view(&conn, user, child, offset, now).await?;
    let html = render(
        state,
        "home_content.html",
        context! { home => Serde(home), can_write => user.can_write() },
    )?;
    let mut response = Html(html).into_response();
    if let Some(message) = toast {
        set_header(&mut response, "hx-trigger", &trigger(message, true));
    }
    Ok(response)
}

#[derive(Deserialize, Default)]
pub(super) struct ChildForm {
    name: Option<String>,
    birth_date: Option<String>,
    next: Option<String>,
}

/// Validates and normalizes a child name and birth date. Shared by the add
/// and edit child forms.
pub(crate) fn validate_child_profile(
    name: &str,
    birth_raw: &str,
    today: NaiveDate,
) -> Result<(String, String), String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(i18n::tr("home.enter_your_child_s_name"));
    }
    if name.chars().count() > 40 {
        return Err(i18n::tr("home.name_must_be_40_characters_or_fewer"));
    }
    match parse_date(birth_raw) {
        None => Err(i18n::tr("home.enter_a_valid_birth_date")),
        Some(date) if date > today => Err(i18n::tr("home.birth_date_cannot_be_in_the_future")),
        Some(date) if date < NaiveDate::from_ymd_opt(1990, 1, 1).unwrap() => {
            Err(i18n::tr("home.enter_a_valid_birth_date"))
        }
        Some(date) => Ok((name, date.format("%Y-%m-%d").to_string())),
    }
}

pub(super) async fn create_child(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<ChildForm>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let wants_settings = form.next.as_deref() == Some("/settings");
    let birth_raw = form.birth_date.unwrap_or_default();
    let offset = tz_offset(&headers);
    let today = local_date(auth::now_ts(), offset);
    let validated = validate_child_profile(
        form.name.as_deref().unwrap_or_default(),
        &birth_raw,
        today,
    );

    let (name, birth_date) = match validated {
        Ok(values) => values,
        Err(message) => {
            let response = if wants_settings {
                render_settings_page(&state, &user, &headers, &message, "", StatusCode::BAD_REQUEST).await
            } else {
                render_home_page(&state, &user, &headers, "", &message, StatusCode::BAD_REQUEST).await
            };
            return match response {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        }
    };

    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    match db::create_child(&conn, user.family_id, &name, &birth_date, auth::now_ts()).await {
        Ok(child_id) => {
            // A restricted caregiver must be able to see the child they created.
            if let Ok(true) =
                db::child_access_is_restricted(&conn, user.family_id, user.id).await
            {
                if !user.is_owner() {
                    let mut grants = db::list_child_access_grants(&conn, user.family_id, user.id)
                        .await
                        .unwrap_or_default();
                    if !grants.contains(&child_id) {
                        grants.push(child_id);
                    }
                    let _ = db::set_child_access(
                        &conn,
                        user.family_id,
                        user.id,
                        &grants,
                        auth::now_ts(),
                    )
                    .await;
                }
            }
            let location = if wants_settings { "/settings" } else { "/app" };
            redirect_with_cookie(location, &child_cookie(child_id))
        }
        Err(err) => AppError::from(err).into_response(),
    }
}

#[derive(Deserialize, Default)]
pub(super) struct SelectChildForm {
    child_id: Option<String>,
}

pub(super) async fn select_child(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<SelectChildForm>,
) -> Response {
    let Some(child_id) = form.child_id.and_then(|value| value.parse::<i64>().ok()) else {
        return error_redirect(&state, &headers, "/app");
    };
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    match db::get_accessible_child(&conn, user.family_id, user.id, &user.role, child_id).await {
        Ok(Some(_)) => {
            let target = current_path(&headers);
            if is_htmx(&headers) {
                let mut response = htmx_redirect(&target);
                set_header(&mut response, "set-cookie", &child_cookie(child_id));
                response
            } else {
                redirect_with_cookie(&target, &child_cookie(child_id))
            }
        }
        Ok(None) => error_redirect(&state, &headers, "/app"),
        Err(err) => AppError::from(err).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::{tracked_event_kinds, validate_child_profile};
    use crate::domain::TrackingFlags;
    use chrono::NaiveDate;

    #[test]
    fn home_recent_kinds_include_enabled_trackers_and_activity() {
        let tracking = TrackingFlags::from_kinds(&["sleep".to_string(), "bottle".to_string()]);
        let kinds = tracked_event_kinds(&tracking);
        assert_eq!(kinds, vec!["sleep".to_string(), "bottle".to_string(), "activity".to_string()]);
        assert!(!kinds.iter().any(|kind| kind == "diaper"));
    }

    #[test]
    fn child_profile_validation_normalizes_and_rejects_bad_values() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        assert_eq!(
            validate_child_profile("  Anne   Marie ", "2026-12-20", today).unwrap(),
            ("Anne Marie".to_string(), "2026-12-20".to_string())
        );
        assert!(validate_child_profile("", "2026-12-20", today).is_err());
        assert!(validate_child_profile(&"a".repeat(41), "2026-12-20", today).is_err());
        assert!(validate_child_profile("Berry", "not-a-date", today).is_err());
        assert!(validate_child_profile("Berry", "2026-12-25", today).is_err());
        assert!(validate_child_profile("Berry", "1989-12-31", today).is_err());
    }
}
