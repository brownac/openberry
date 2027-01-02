use axum::http::HeaderMap;
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, Timelike, Utc};
use serde::Serialize;

use crate::auth::cookie_value;
use crate::i18n;
use crate::db::{Child, Event};
use crate::growth_percentiles;

pub fn tz_offset(headers: &HeaderMap) -> i32 {
    cookie_value(headers, "tz_offset")
        .and_then(|value| value.parse::<i32>().ok())
        .filter(|value| (-840..=840).contains(value))
        .unwrap_or(0)
}

/// Offset convention matches JavaScript's `getTimezoneOffset()`: positive = west of UTC.
/// e.g. UTC-5 (US Eastern ST) returns +300, UTC+5 returns -300.
pub fn local_dt(ts: i64, offset: i32) -> DateTime<FixedOffset> {
    let tz = FixedOffset::east_opt(-offset * 60).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
    DateTime::<Utc>::from_timestamp(ts, 0)
        .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).unwrap())
        .with_timezone(&tz)
}

pub fn local_date(ts: i64, offset: i32) -> NaiveDate {
    local_dt(ts, offset).date_naive()
}

pub fn parse_date(raw: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok()
}

pub fn parse_local_datetime(raw: &str, offset: i32) -> Option<i64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let naive = NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S"))
        .ok()?;
    Some(naive.and_utc().timestamp() + offset as i64 * 60)
}

pub fn format_local_input(ts: i64, offset: i32) -> String {
    local_dt(ts, offset).format("%Y-%m-%dT%H:%M").to_string()
}

/// Start/end (unix seconds, exclusive end) of a logical "day" for reports.
///
/// `day_start_hour` shifts the boundary from midnight (0) to a caregiver-chosen
/// hour (e.g. 4 means the day runs 04:00 local -> 04:00 local the next day).
/// Values outside 0..=23 are treated as 0.
pub fn day_bounds_with_start(date: NaiveDate, offset: i32, day_start_hour: u32) -> (i64, i64) {
    let hour = if day_start_hour <= 23 { day_start_hour } else { 0 };
    let start_local = date.and_hms_opt(hour, 0, 0).unwrap();
    let end_local = (date + Duration::days(1)).and_hms_opt(hour, 0, 0).unwrap();
    let shift = offset as i64 * 60;
    (
        start_local.and_utc().timestamp() + shift,
        end_local.and_utc().timestamp() + shift,
    )
}

/// Midnight-based day bounds (default behavior).
pub fn day_bounds(date: NaiveDate, offset: i32) -> (i64, i64) {
    day_bounds_with_start(date, offset, 0)
}

/// The logical report date for a timestamp, respecting a non-midnight day start.
/// For example at 02:00 with a 04:00 boundary this returns the previous calendar
/// date, because the 04:00-04:00 "day" has not rolled over yet.
pub fn logical_local_date(ts: i64, offset: i32, day_start_hour: u32) -> NaiveDate {
    let hour = if day_start_hour <= 23 { day_start_hour } else { 0 };
    let shifted = ts - (hour as i64 * 3600);
    local_date(shifted, offset)
}

/// Returns a human label for the configured day window, e.g. "4:00 AM – 4:00 AM".
/// Empty when the boundary is midnight (default).
pub fn day_window_label(day_start_hour: u32) -> String {
    let hour = if day_start_hour <= 23 { day_start_hour } else { 0 };
    if hour == 0 {
        return String::new();
    }
    let label = format_hour_ampm(hour);
    i18n::trf("domain.label_label", &[("label", label)])
}

fn format_hour_ampm(hour: u32) -> String {
    let ampm = i18n::tr(if hour >= 12 { "time.pm" } else { "time.am" });
    let hour12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    i18n::trf(
        "domain.hour_minute_ampm",
        &[
            ("hour", hour12.to_string()),
            ("minute", "00".to_string()),
            ("hour24", format!("{hour:02}")),
            ("ampm", ampm),
        ],
    )
}

pub fn format_time(ts: i64, offset: i32) -> String {
    let dt = local_dt(ts, offset);
    let hour = dt.hour();
    let minute = dt.minute();
    let ampm = i18n::tr(if hour >= 12 { "time.pm" } else { "time.am" });
    let hour12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    i18n::trf(
        "domain.hour_minute_ampm",
        &[
            ("hour", hour12.to_string()),
            ("minute", format!("{minute:02}")),
            ("hour24", format!("{hour:02}")),
            ("ampm", ampm),
        ],
    )
}

fn weekday_name(date: NaiveDate, short: bool) -> String {
    use chrono::Datelike;
    const LONG: [&str; 7] = [
        "time.monday", "time.tuesday", "time.wednesday", "time.thursday", "time.friday", "time.saturday", "time.sunday",
    ];
    const SHORT: [&str; 7] = ["time.mon", "time.tue", "time.wed", "time.thu", "time.fri", "time.sat", "time.sun"];
    let index = date.weekday().num_days_from_monday() as usize;
    i18n::tr(if short { SHORT[index] } else { LONG[index] })
}

fn month_name(date: NaiveDate, short: bool) -> String {
    use chrono::Datelike;
    const LONG: [&str; 12] = [
        "time.january", "time.february", "time.march", "time.april", "time.may", "time.june", "time.july", "time.august",
        "time.september", "time.october", "time.november", "time.december",
    ];
    const SHORT: [&str; 12] = [
        "time.jan", "time.feb", "time.mar", "time.apr", "time.may", "time.jun", "time.jul", "time.aug", "time.sep", "time.oct", "time.nov", "time.dec",
    ];
    let index = date.month0() as usize;
    i18n::tr(if short { SHORT[index] } else { LONG[index] })
}

pub fn format_date_short(date: NaiveDate) -> String {
    i18n::trf(
        "domain.month_day",
        &[
            ("month", month_name(date, true)),
            ("day", date.day().to_string()),
        ],
    )
}

pub fn format_date_month_day_year(date: NaiveDate) -> String {
    i18n::trf(
        "domain.month_day_year",
        &[
            ("month", month_name(date, true)),
            ("day", date.day().to_string()),
            ("year", date.year().to_string()),
        ],
    )
}

pub fn format_weekday_short(date: NaiveDate) -> String {
    weekday_name(date, true)
}

pub fn format_date_long(date: NaiveDate) -> String {
    i18n::trf(
        "domain.weekday_month_day",
        &[
            ("weekday", weekday_name(date, false)),
            ("month", month_name(date, false)),
            ("day", date.day().to_string()),
        ],
    )
}

pub fn format_duration_short(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let minutes = seconds / 60;
    if minutes < 1 {
        return i18n::tr("domain.1m");
    }
    let hours = minutes / 60;
    let rem_minutes = minutes % 60;
    if hours > 0 && rem_minutes > 0 {
        i18n::trf(
            "common.hours_h_minutes_m",
            &[("hours", hours.to_string()), ("minutes", rem_minutes.to_string())],
        )
    } else if hours > 0 {
        i18n::trf("common.hours_h", &[("hours", hours.to_string())])
    } else {
        i18n::trf("common.minutes_m", &[("minutes", rem_minutes.to_string())])
    }
}

/// Formats a whole-minute total as `Xh Ym` / `Xh` / `Ym` (or `0m` for zero).
pub fn format_minutes_short(minutes: i64) -> String {
    let minutes = minutes.max(0);
    if minutes == 0 {
        return i18n::tr("domain.0m");
    }
    format_duration_short(minutes * 60)
}

/// Formats a signed whole-second delta as a compact duration (e.g. `+45m`, `-1h 10m`).
/// Zero returns the localized `0m`.
pub fn format_signed_duration_short(delta_seconds: i64) -> String {
    if delta_seconds == 0 {
        return i18n::tr("domain.0m");
    }
    let sign = if delta_seconds > 0 { "+" } else { "-" };
    format!("{sign}{}", format_duration_short(delta_seconds.abs()))
}

/// Formats a signed integer delta (e.g. `+3`, `-2`, `0`).
pub fn format_signed_count(delta: i64) -> String {
    if delta > 0 {
        format!("+{delta}")
    } else {
        delta.to_string()
    }
}

/// Total logged sleep seconds across a 7-day window starting at `start_date`.
pub fn sleep_total_secs_for_week(
    sleep_events: &[Event],
    start_date: chrono::NaiveDate,
    offset: i32,
    now: i64,
    day_start_hour: u32,
) -> i64 {
    (0..7)
        .map(|index| {
            let date = start_date + chrono::Duration::days(index);
            let (start, end) = day_bounds_with_start(date, offset, day_start_hour);
            sleep_secs_in_range(sleep_events, start, end, now)
        })
        .sum()
}


pub fn time_ago(ts: i64, now: i64) -> String {
    let diff = (now - ts).max(0);
    if diff < 45 {
        return i18n::tr("common.just_now");
    }
    if diff < 3600 {
        let minutes = (diff / 60).max(1);
        return i18n::trn("domain.count_m_ago", minutes);
    }
    if diff < 86400 {
        let hours = diff / 3600;
        let minutes = (diff % 3600) / 60;
        if minutes > 0 {
            i18n::trf(
                "domain.hours_h_minutes_m_ago",
                &[("hours", hours.to_string()), ("minutes", minutes.to_string())],
            )
        } else {
            i18n::trn("domain.count_h_ago", hours)
        }
    } else if diff < 86400 * 7 {
        i18n::trn("domain.count_d_ago", diff / 86400)
    } else {
        i18n::trn("domain.count_w_ago", diff / (86400 * 7))
    }
}

// ---------------------------------------------------------------------------
// Units
// ---------------------------------------------------------------------------

pub fn volume_ml_text(ml: i64, metric: bool) -> String {
    if metric {
        format!("{ml} ml")
    } else {
        let oz = ml as f64 / 29.573_529_562_5;
        let rounded = oz.round();
        if (oz - rounded).abs() < 0.06 {
            format!("{} oz", rounded as i64)
        } else {
            format!("{oz:.1} oz")
        }
    }
}

pub fn weight_text(grams: i64, metric: bool) -> String {
    if metric {
        format!("{:.2} kg", grams as f64 / 1000.0)
    } else {
        format!("{:.1} lb", grams as f64 / 453.592_37)
    }
}

pub fn length_text(mm: i64, metric: bool) -> String {
    if metric {
        format!("{:.1} cm", mm as f64 / 10.0)
    } else {
        format!("{:.1} in", mm as f64 / 25.4)
    }
}

pub fn temperature_text(celsius: f64, metric: bool) -> String {
    if metric {
        format!("{celsius:.1}°C")
    } else {
        format!("{:.1}°F", celsius * 9.0 / 5.0 + 32.0)
    }
}

pub fn input_volume_to_ml(value: f64, metric: bool) -> i64 {
    if metric {
        value.round() as i64
    } else {
        (value * 29.573_529_562_5).round() as i64
    }
}

pub fn feed_goal_input(goal_ml: Option<i64>, metric: bool) -> String {
    match goal_ml.filter(|v| *v > 0) {
        Some(ml) if metric => ml.to_string(),
        Some(ml) => trim_decimal(ml as f64 / 29.573_529_562_5, 1),
        None => String::new(),
    }
}

pub fn feed_goal_label(goal_ml: Option<i64>, metric: bool) -> String {
    match goal_ml.filter(|v| *v > 0) {
        Some(ml) => i18n::trf(
            "domain.daily_bottle_goal_goal",
            &[("goal", volume_ml_text(ml, metric))],
        ),
        None => i18n::tr("domain.no_daily_bottle_goal_set"),
    }
}

pub fn parse_feed_goal_input(raw: &str, metric: bool) -> Result<Option<i64>, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let amount: f64 = value
        .parse()
        .map_err(|_| i18n::tr("domain.daily_bottle_goal_must_be_a_number"))?;
    if !amount.is_finite() || amount <= 0.0 {
        return Err(i18n::tr("domain.daily_bottle_goal_must_be_greater_than_zero"));
    }
    let ml = input_volume_to_ml(amount, metric);
    if !(1..=10_000).contains(&ml) {
        return Err(i18n::tr("domain.daily_bottle_goal_is_out_of_range"));
    }
    Ok(Some(ml))
}

pub fn bottle_ml_in_range(events: &[Event], day_start: i64, day_end: i64) -> i64 {
    events
        .iter()
        .filter(|event| {
            event.kind == "bottle" && event.started_at >= day_start && event.started_at < day_end
        })
        .filter_map(|event| event.amount_ml)
        .sum()
}

/// Describes today's bottle volume against the child's optional daily goal.
/// Returns `None` when the child has no bottle goal set.
pub fn feed_goal_line(child: &Child, bottle_ml_today: i64, metric: bool) -> Option<String> {
    let goal_ml = child.feed_goal_ml.filter(|v| *v > 0)?;
    Some(i18n::trf(
        "domain.amount_goal_today",
        &[
            ("amount", volume_ml_text(bottle_ml_today.max(0), metric)),
            ("goal", volume_ml_text(goal_ml, metric)),
        ],
    ))
}

pub fn input_weight_to_g(value: f64, metric: bool) -> i64 {
    if metric {
        (value * 1000.0).round() as i64
    } else {
        (value * 453.592_37).round() as i64
    }
}

pub fn input_length_to_mm(value: f64, metric: bool) -> i64 {
    if metric {
        (value * 10.0).round() as i64
    } else {
        (value * 25.4).round() as i64
    }
}

pub fn input_temperature_to_c(value: f64, metric: bool) -> f64 {
    if metric {
        value
    } else {
        (value - 32.0) * 5.0 / 9.0
    }
}

fn trim_decimal(value: f64, digits: usize) -> String {
    let mut text = format!("{value:.precision$}", precision = digits);
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if text.is_empty() || text == "-0" {
        "0".to_string()
    } else {
        text
    }
}

/// Stored values formatted back into the unit an edit form shows.
pub fn input_volume_from_ml(ml: i64, metric: bool) -> String {
    if metric {
        ml.to_string()
    } else {
        trim_decimal(ml as f64 / 29.573_529_562_5, 1)
    }
}

pub fn input_weight_from_g(grams: i64, metric: bool) -> String {
    if metric {
        trim_decimal(grams as f64 / 1000.0, 2)
    } else {
        trim_decimal(grams as f64 / 453.592_37, 1)
    }
}

pub fn input_length_from_mm(mm: i64, metric: bool) -> String {
    if metric {
        trim_decimal(mm as f64 / 10.0, 1)
    } else {
        trim_decimal(mm as f64 / 25.4, 1)
    }
}

pub fn input_temperature_from_c(celsius: f64, metric: bool) -> String {
    if metric {
        trim_decimal(celsius, 1)
    } else {
        trim_decimal(celsius * 9.0 / 5.0 + 32.0, 1)
    }
}

// ---------------------------------------------------------------------------
// Which trackers a family has on
// ---------------------------------------------------------------------------

/// Which log kinds a family chose to track, as template-friendly flags.
/// `feeds` covers nursing + bottles, `other` the kinds grouped into the
/// timeline's Other lane, and `any` is whether anything is tracked at all.
#[derive(Clone, Debug, Serialize, Default)]
pub struct TrackingFlags {
    pub sleep: bool,
    pub nursing: bool,
    pub bottle: bool,
    pub diaper: bool,
    pub pumping: bool,
    pub solids: bool,
    pub growth: bool,
    pub medicine: bool,
    pub temperature: bool,
    pub vaccination: bool,
    pub milestone: bool,
    pub activity: bool,
    pub feeds: bool,
    pub other: bool,
    pub any: bool,
}

impl TrackingFlags {
    pub fn from_kinds(kinds: &[String]) -> Self {
        let has = |kind: &str| kinds.iter().any(|tracked| tracked == kind);
        let flags = TrackingFlags {
            sleep: has("sleep"),
            nursing: has("nursing"),
            bottle: has("bottle"),
            diaper: has("diaper"),
            pumping: has("pumping"),
            solids: has("solids"),
            growth: has("growth"),
            medicine: has("medicine"),
            temperature: has("temperature"),
            vaccination: has("vaccination"),
            milestone: has("milestone"),
            activity: has("activity"),
            ..Default::default()
        };
        TrackingFlags {
            feeds: flags.nursing || flags.bottle,
            other: flags.pumping
                || flags.growth
                || flags.medicine
                || flags.temperature
                || flags.vaccination
                || flags.milestone,
            any: flags.sleep
                || flags.nursing
                || flags.bottle
                || flags.diaper
                || flags.pumping
                || flags.solids
                || flags.growth
                || flags.medicine
                || flags.temperature
                || flags.vaccination
                || flags.milestone
                || flags.activity,
            ..flags
        }
    }

    pub fn contains(&self, kind: &str) -> bool {
        match kind {
            "sleep" => self.sleep,
            "nursing" => self.nursing,
            "bottle" => self.bottle,
            "diaper" => self.diaper,
            "pumping" => self.pumping,
            "solids" => self.solids,
            "growth" => self.growth,
            "medicine" => self.medicine,
            "temperature" => self.temperature,
            "vaccination" => self.vaccination,
            "milestone" => self.milestone,
            // Imported activities predate tracker choices; keep showing them.
            "activity" => true,
            _ => false,
        }
    }
}

/// Drops events whose tracker the family turned off. Events are kept in the
/// database, so they reappear if the tracker is turned back on.
pub fn filter_tracked_events(events: &[Event], tracking: &TrackingFlags) -> Vec<Event> {
    events
        .iter()
        .filter(|event| tracking.contains(&event.kind))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Age and child views
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct ChildView {
    pub id: i64,
    pub name: String,
    pub initial: String,
    pub birth_date: String,
    pub age_label: String,
    pub selected: bool,
    pub sleep_plan: SleepPlanForm,
    pub sex: Option<String>,
    pub avatar_url: Option<String>,
    pub feed_interval_hours: String,
    pub feed_interval_label: String,
    pub medicine_interval_hours: String,
    pub medicine_interval_label: String,
    pub feed_goal_input: String,
    pub feed_goal_label: String,
}

/// Validates the optional sex field stored on a child profile.
pub fn parse_child_sex(raw: &str) -> Result<Option<&'static str>, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "female" => Ok(Some("female")),
        "male" => Ok(Some("male")),
        _ => Err(i18n::tr("domain.sex_must_be_female_male_or_left_blank")),
    }
}


/// Largest decoded avatar image accepted from the browser (200 KiB).
pub const MAX_AVATAR_BYTES: usize = 200 * 1024;

/// Checks an image data URL for a child avatar. Returns `Ok(None)` for an
/// empty value, which clears the saved photo.
pub fn validate_avatar_data_url(raw: &str) -> Result<Option<String>, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let Some((header, data)) = value.split_once(',') else {
        return Err(i18n::tr("domain.photo_must_be_a_jpeg_png_or_webp_image"));
    };
    let header = header.to_ascii_lowercase();
    if !matches!(
        header.as_str(),
        "data:image/jpeg;base64" | "data:image/png;base64" | "data:image/webp;base64"
    ) {
        return Err(i18n::tr("domain.photo_must_be_a_jpeg_png_or_webp_image"));
    }
    if data.is_empty()
        || !data
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
    {
        return Err(i18n::tr("domain.photo_data_is_not_valid_image_data"));
    }
    let padding = data.bytes().rev().take_while(|byte| *byte == b'=').count();
    let decoded_bytes = data.len() / 4 * 3 - padding;
    if decoded_bytes > MAX_AVATAR_BYTES {
        return Err(i18n::tr("domain.photo_is_too_large_choose_an_image_under_200_kb"));
    }
    Ok(Some(value.to_string()))
}

/// Form values and labels for a child's optional sleep goals.
#[derive(Clone, Debug, Default, Serialize)]
pub struct SleepPlanForm {
    pub day_goal_hours: String,
    pub night_goal_hours: String,
    pub wake_window_minutes: String,
    pub default_wake_window: String,
    pub status_label: String,
    pub summary: String,
}

/// Validated sleep goals, stored as canonical minutes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SleepPlan {
    pub day_goal_minutes: Option<i64>,
    pub night_goal_minutes: Option<i64>,
    pub wake_window_override_minutes: Option<i64>,
}

pub fn age_days(birth_date: &str, today: NaiveDate) -> i64 {
    let Ok(birth) = NaiveDate::parse_from_str(birth_date, "%Y-%m-%d") else {
        return 0;
    };
    (today - birth).num_days().max(0)
}

pub fn age_label(birth_date: &str, today: NaiveDate) -> String {
    let days = age_days(birth_date, today);
    if days == 0 {
        return i18n::tr("domain.born_today");
    }
    if days < 14 {
        return i18n::trn("domain.count_day_old", days);
    }
    if days < 60 {
        let weeks = days / 7;
        let rem = days % 7;
        return if rem > 0 {
            i18n::trf(
                "domain.weeks_wk_days_d_old",
                &[("weeks", weeks.to_string()), ("days", rem.to_string())],
            )
        } else {
            i18n::trf("domain.weeks_wk_old", &[("weeks", weeks.to_string())])
        };
    }
    if days < 730 {
        let months = (days as f64 / 30.4375).floor() as i64;
        let used = (months as f64 * 30.4375).round() as i64;
        let rem_days = (days - used).max(0);
        let weeks = rem_days / 7;
        return if weeks > 0 {
            i18n::trf(
                "domain.months_mo_weeks_wk_old",
                &[("months", months.to_string()), ("weeks", weeks.to_string())],
            )
        } else {
            i18n::trf("domain.months_mo_old", &[("months", months.to_string())])
        };
    }
    let years = days / 365;
    let rem_days = days % 365;
    let months = rem_days / 30;
    if months > 0 {
        i18n::trf(
            "domain.years_yr_months_mo_old",
            &[("years", years.to_string()), ("months", months.to_string())],
        )
    } else {
        i18n::trf("domain.years_yr_old", &[("years", years.to_string())])
    }
}

pub fn child_views(
    children: &[Child],
    selected_id: Option<i64>,
    offset: i32,
    now: i64,
    metric: bool,
) -> Vec<ChildView> {
    let today = local_date(now, offset);
    children
        .iter()
        .map(|child| ChildView {
            id: child.id,
            name: child.name.clone(),
            initial: child
                .name
                .chars()
                .find(|ch| ch.is_alphanumeric())
                .map(|ch| ch.to_uppercase().to_string())
                .unwrap_or_else(|| "?".to_string()),
            birth_date: child.birth_date.clone(),
            age_label: age_label(&child.birth_date, today),
            selected: Some(child.id) == selected_id,
            sleep_plan: sleep_plan_form(child, today),
            sex: child.sex.clone(),
            avatar_url: child.avatar_data_url.clone(),
            feed_interval_hours: child
                .feed_interval_minutes
                .filter(|m| *m > 0)
                .map(feed_interval_hours_input)
                .unwrap_or_default(),
            feed_interval_label: feed_interval_label(child.feed_interval_minutes),
            medicine_interval_hours: child
                .medicine_interval_minutes
                .filter(|m| *m > 0)
                .map(medicine_interval_hours_input)
                .unwrap_or_default(),
            medicine_interval_label: medicine_interval_label(child.medicine_interval_minutes),
            feed_goal_input: feed_goal_input(child.feed_goal_ml, metric),
            feed_goal_label: feed_goal_label(child.feed_goal_ml, metric),
        })
        .collect()
}

pub fn minutes_to_hours_input(minutes: i64) -> String {
    trim_decimal(minutes as f64 / 60.0, 2)
}

pub fn parse_feed_interval_hours(raw: &str) -> Result<Option<i64>, String> {
    let value = raw.trim();
    if value.is_empty() || value == "0" || value.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    let hours: f64 = value.parse().map_err(|_| {
        i18n::tr("domain.feed_reminder_interval_must_be_a_number_of_hours_for_example_2_5")
    })?;
    if !hours.is_finite() || hours <= 0.0 {
        return Ok(None);
    }
    let minutes = (hours * 60.0).round() as i64;
    if !(60..=720).contains(&minutes) {
        return Err(i18n::tr(
            "domain.choose_a_feed_reminder_interval_between_1_and_12_hours_or_leave_it_off",
        ));
    }
    Ok(Some(minutes))
}

pub fn feed_interval_hours_input(minutes: i64) -> String {
    trim_decimal(minutes as f64 / 60.0, 2)
}

pub fn feed_interval_label(minutes: Option<i64>) -> String {
    match minutes.filter(|m| *m > 0) {
        Some(m) => i18n::trf(
            "domain.next_feed_reminder_every_every",
            &[("every", format_minutes_short(m))],
        ),
        None => i18n::tr("domain.next_feed_reminder_off"),
    }
}

pub fn parse_medicine_interval_hours(raw: &str) -> Result<Option<i64>, String> {
    let value = raw.trim();
    if value.is_empty() || value == "0" || value.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    let hours: f64 = value.parse().map_err(|_| {
        i18n::tr("domain.medicine_reminder_interval_must_be_a_number_of_hours_for_example_6")
    })?;
    if !hours.is_finite() || hours <= 0.0 {
        return Ok(None);
    }
    let minutes = (hours * 60.0).round() as i64;
    if !(60..=1440).contains(&minutes) {
        return Err(i18n::tr(
            "domain.choose_a_medicine_reminder_interval_between_1_and_24_hours_or_leave_it_off",
        ));
    }
    Ok(Some(minutes))
}

pub fn medicine_interval_hours_input(minutes: i64) -> String {
    trim_decimal(minutes as f64 / 60.0, 2)
}

pub fn medicine_interval_label(minutes: Option<i64>) -> String {
    match minutes.filter(|m| *m > 0) {
        Some(m) => i18n::trf(
            "domain.next_medicine_reminder_every_every",
            &[("every", format_minutes_short(m))],
        ),
        None => i18n::tr("domain.next_medicine_reminder_off"),
    }
}

/// Builds the settings form values and status label for a child.
pub fn sleep_plan_form(child: &Child, today: NaiveDate) -> SleepPlanForm {
    let default_window = wake_window_minutes(age_days(&child.birth_date, today));
    let mut parts = Vec::new();
    if let Some(minutes) = child.sleep_goal_day_minutes {
        parts.push(i18n::trf(
            "domain.day_goal_value",
            &[("value", format_minutes_short(minutes))],
        ));
    }
    if let Some(minutes) = child.sleep_goal_night_minutes {
        parts.push(i18n::trf(
            "domain.night_goal_value",
            &[("value", format_minutes_short(minutes))],
        ));
    }
    if let Some(minutes) = child.wake_window_override_minutes {
        parts.push(i18n::trf(
            "domain.wake_window_value",
            &[("value", format_minutes_short(minutes))],
        ));
    }
    let is_custom = !parts.is_empty();
    let default_label = format_minutes_short(default_window);
    SleepPlanForm {
        day_goal_hours: child
            .sleep_goal_day_minutes
            .map(minutes_to_hours_input)
            .unwrap_or_default(),
        night_goal_hours: child
            .sleep_goal_night_minutes
            .map(minutes_to_hours_input)
            .unwrap_or_default(),
        wake_window_minutes: child
            .wake_window_override_minutes
            .map(|minutes| minutes.to_string())
            .unwrap_or_default(),
        default_wake_window: default_label.clone(),
        status_label: if is_custom {
            i18n::tr("domain.custom_sleep_plan")
        } else {
            i18n::tr("domain.using_age_based_default")
        },
        summary: if is_custom {
            i18n::trf(
                "domain.custom_parts",
                &[("parts", parts.join(&i18n::tr("domain.text")))],
            )
        } else {
            i18n::trf(
                "domain.using_the_age_based_default_wake_window_window",
                &[("window", default_label)],
            )
        },
    }
}

fn parse_goal_hours(raw: &str, label: &str) -> Result<Option<i64>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let hours: f64 = raw
        .parse()
        .map_err(|_| i18n::trf("domain.label_must_be_a_number_of_hours", &[("label", label.to_string())]))?;
    if !hours.is_finite() || hours <= 0.0 || hours > 24.0 {
        return Err(i18n::trf(
            "domain.label_must_be_more_than_0_and_at_most_24_hours",
            &[("label", label.to_string())],
        ));
    }
    Ok(Some((hours * 60.0).round() as i64))
}

fn parse_wake_window(raw: &str) -> Result<Option<i64>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let minutes: i64 = raw
        .parse()
        .map_err(|_| i18n::tr("domain.wake_window_must_be_a_whole_number_of_minutes"))?;
    if !(15..=720).contains(&minutes) {
        return Err(i18n::tr("domain.wake_window_must_be_between_15_and_720_minutes"));
    }
    Ok(Some(minutes))
}

/// Validates optional sleep goals from form values. Empty fields clear the
/// override and fall back to the age-based default.
pub fn parse_sleep_plan(
    day_hours: &str,
    night_hours: &str,
    wake_minutes: &str,
) -> Result<SleepPlan, String> {
    Ok(SleepPlan {
        day_goal_minutes: parse_goal_hours(day_hours, &i18n::tr("domain.day_sleep_goal"))?,
        night_goal_minutes: parse_goal_hours(night_hours, &i18n::tr("domain.night_sleep_goal"))?,
        wake_window_override_minutes: parse_wake_window(wake_minutes)?,
    })
}

// ---------------------------------------------------------------------------
// Sleep guidance and SweetSpot
// ---------------------------------------------------------------------------

pub fn wake_window_minutes(age_days: i64) -> i64 {
    if age_days < 28 {
        45
    } else if age_days < 60 {
        75
    } else if age_days < 90 {
        95
    } else if age_days < 120 {
        120
    } else if age_days < 180 {
        150
    } else if age_days < 270 {
        180
    } else if age_days < 365 {
        215
    } else if age_days < 547 {
        270
    } else {
        330
    }
}

pub fn nap_guidance(age_days: i64) -> String {
    i18n::tr(if age_days < 90 {
        "guidance.naps_4_5"
    } else if age_days < 180 {
        "guidance.naps_3_4"
    } else if age_days < 270 {
        "guidance.naps_2_3"
    } else if age_days < 547 {
        "guidance.naps_2"
    } else if age_days < 1095 {
        "guidance.nap_1"
    } else {
        "guidance.quiet_time_1"
    })
}

pub fn typical_sleep_range(age_days: i64) -> String {
    i18n::tr(if age_days < 90 {
        "guidance.sleep_range_14_17"
    } else if age_days < 365 {
        "guidance.sleep_range_12_16"
    } else if age_days < 547 {
        "guidance.sleep_range_11_14"
    } else if age_days < 1095 {
        "guidance.sleep_range_11_14"
    } else {
        "guidance.sleep_range_10_13"
    })
}

fn expected_sleep_secs(start_ts: i64, age_days: i64, offset: i32) -> i64 {
    let hour = local_dt(start_ts, offset).hour();
    let minutes = if hour >= 19 || hour < 6 {
        11 * 60
    } else if age_days < 60 {
        50
    } else if age_days < 120 {
        60
    } else if age_days < 240 {
        75
    } else if age_days < 365 {
        80
    } else {
        90
    };
    minutes * 60
}

fn observed_wake_window_secs(sleeps: &[Event]) -> Option<(i64, usize)> {
    let mut ordered: Vec<&Event> = sleeps.iter().collect();
    ordered.sort_by_key(|event| event.started_at);
    let mut gaps: Vec<i64> = Vec::new();
    for pair in ordered.windows(2) {
        let Some(prev_end) = pair[0].ended_at else {
            continue;
        };
        // Ignore accidental double-taps and other sub-minute sleep rows.
        if prev_end - pair[0].started_at < 60 {
            continue;
        }
        let next_start = pair[1].started_at;
        if next_start <= prev_end {
            continue;
        }
        let gap = next_start - prev_end;
        if (15 * 60..=6 * 3600).contains(&gap) {
            gaps.push(gap);
        }
    }
    if gaps.is_empty() {
        return None;
    }
    let recent = &gaps[gaps.len().saturating_sub(10)..];
    let total: i64 = recent.iter().sum();
    Some((total / recent.len() as i64, recent.len()))
}

fn longest_wake_window_secs(sleeps: &[Event]) -> Option<i64> {
    let mut ordered: Vec<&Event> = sleeps.iter().collect();
    ordered.sort_by_key(|event| event.started_at);
    let mut longest: Option<i64> = None;
    for pair in ordered.windows(2) {
        let Some(prev_end) = pair[0].ended_at else {
            continue;
        };
        // Ignore accidental double-taps and other sub-minute sleep rows.
        if prev_end - pair[0].started_at < 60 {
            continue;
        }
        let next_start = pair[1].started_at;
        if next_start <= prev_end {
            continue;
        }
        let gap = next_start - prev_end;
        if (15 * 60..=6 * 3600).contains(&gap) {
            longest = Some(longest.map_or(gap, |current| current.max(gap)));
        }
    }
    longest
}

#[derive(Clone, Debug, Serialize)]
pub struct SweetSpotView {
    pub status: String,
    pub headline: String,
    pub subline: String,
    pub detail: String,
    pub ring_label: String,
    pub progress: i64,
    pub typical_window: String,
    pub window_label: String,
    pub nap_guidance: String,
    pub sleep_range: String,
}

#[allow(dead_code)]
pub fn sweetspot(
    age_days: i64,
    recent_sleeps: &[Event],
    active: Option<&Event>,
    now: i64,
    offset: i32,
) -> SweetSpotView {
    sweetspot_with_window(age_days, recent_sleeps, active, now, offset, None)
}

/// Same as [`sweetspot`], but a per-child wake-window override replaces the
/// age-based baseline and recent-log blending when set.
pub fn sweetspot_with_window(
    age_days: i64,
    recent_sleeps: &[Event],
    active: Option<&Event>,
    now: i64,
    offset: i32,
    wake_window_override_minutes: Option<i64>,
) -> SweetSpotView {
    let observed = observed_wake_window_secs(recent_sleeps);
    let custom_window = wake_window_override_minutes.filter(|minutes| *minutes > 0);
    let (baseline, source, window_label, adjusted) = match custom_window {
        Some(minutes) => (
            minutes * 60,
            i18n::tr("domain.custom_wake_window_2"),
            i18n::tr("domain.custom_wake_window"),
            minutes * 60,
        ),
        None => {
            let baseline = wake_window_minutes(age_days) * 60;
            let source = match observed {
                Some((_, count)) => i18n::trn("domain.age_and_count_recent_wake_window", count as i64, ),
                None => i18n::tr("domain.age_only"),
            };
            let adjusted = match observed {
                Some((avg, count)) => {
                    let weight = if count >= 3 { 0.5 } else { 0.25 };
                    let blended =
                        (baseline as f64 * (1.0 - weight) + avg as f64 * weight).round() as i64;
                    blended.clamp(baseline * 65 / 100, baseline * 135 / 100)
                }
                None => baseline,
            };
            (
                baseline,
                source,
                i18n::tr("domain.typical_wake_window"),
                adjusted,
            )
        }
    };
    let typical_window = format_duration_short(baseline);

    let mut view = SweetSpotView {
        status: "none".to_string(),
        headline: i18n::tr("domain.no_prediction_yet"),
        subline: i18n::tr("domain.log_a_sleep_and_sweetspot_will_estimate_the_next_nap_from_it"),
        detail: i18n::trf(
            "domain.label_at_this_age_window",
            &[("label", window_label.clone()), ("window", typical_window.clone())],
        ),
        ring_label: format_duration_short(baseline),
        progress: 0,
        typical_window: typical_window.clone(),
        window_label,
        nap_guidance: nap_guidance(age_days),
        sleep_range: typical_sleep_range(age_days),
    };

    if let Some(active) = active {
        let start = active.started_at;
        let elapsed = (now - start).max(0);
        let expected = expected_sleep_secs(start, age_days, offset);
        let wake_at = start + expected;
        let remaining = wake_at - now;
        let progress = if expected > 0 {
            ((elapsed as f64 / expected as f64) * 100.0).clamp(0.0, 100.0) as i64
        } else {
            0
        };
        view.status = "asleep".to_string();
        view.headline = i18n::trf(
            "domain.asleep_for_duration",
            &[("duration", format_duration_short(elapsed))],
        );
        view.subline = if remaining > 0 {
            i18n::trf(
                "domain.usually_wakes_around_time",
                &[("time", format_time(wake_at, offset))],
            )
        } else {
            i18n::trf(
                "domain.was_expected_to_wake_at_time",
                &[("time", format_time(wake_at, offset))],
            )
        };
        view.detail = i18n::trf(
            "domain.fell_asleep_at_time_source",
            &[
                ("time", format_time(start, offset)),
                ("source", source.clone()),
            ],
        );
        view.ring_label = if remaining > 0 {
            format_duration_short(remaining)
        } else {
            i18n::tr("domain.wake")
        };
        view.progress = progress;
        return view;
    }

    let last_completed = recent_sleeps
        .iter()
        .filter_map(|event| event.ended_at.map(|end| (event, end)))
        .filter(|(event, end)| *end - event.started_at >= 60)
        .max_by_key(|(_, end)| *end);

    let Some((last, last_wake)) = last_completed else {
        return view;
    };

    let target = last_wake + adjusted;
    let remaining = target - now;
    let progress = if adjusted > 0 {
        (((now - last_wake) as f64 / adjusted as f64) * 100.0).clamp(0.0, 100.0) as i64
    } else {
        100
    };
    let last_sleep_len = last
        .ended_at
        .map(|end| end - last.started_at)
        .unwrap_or(0);
    view.progress = progress;
    view.detail = i18n::trf(
        "domain.last_sleep_last_last_wake_at_wake_source",
        &[
            ("last", format_duration_short(last_sleep_len)),
            ("wake", format_time(last_wake, offset)),
            ("source", source.clone()),
        ],
    );

    if remaining > 0 {
        let minutes = ((remaining + 59) / 60).max(1);
        view.status = "waiting".to_string();
        view.headline = if remaining < 3600 {
            i18n::trf("domain.in_minutes_min", &[("minutes", minutes.to_string())])
        } else {
            i18n::trf("domain.in_duration", &[("duration", format_duration_short(remaining))])
        };
        let target_hour = local_dt(target, offset).hour();
        let label = if target_hour >= 19 || target_hour < 5 {
            i18n::tr("domain.bedtime_near")
        } else {
            i18n::tr("domain.nap_time_near")
        };
        view.subline = i18n::trf(
            "domain.label_time",
            &[("label", label), ("time", format_time(target, offset))],
        );
        view.ring_label = format_duration_short(remaining);
    } else {
        view.status = "open".to_string();
        view.headline = i18n::tr("domain.sleep_window_is_open");
        view.subline = i18n::trf(
            "domain.opened_when_watch_for_tired_signs",
            &[("when", time_ago(target, now))],
        );
        view.ring_label = i18n::tr("domain.now");
    }
    view
}

// ---------------------------------------------------------------------------
// Event display
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct EventText {
    pub title: String,
    pub summary: String,
}

fn diaper_label(subtype: Option<&str>) -> String {
    match subtype.unwrap_or("") {
        "wet" => i18n::tr("common.wet"),
        "dirty" => i18n::tr("common.dirty"),
        "both" => i18n::tr("common.wet_dirty"),
        _ => i18n::tr("tracker.diaper"),
    }
}

fn bottle_label(subtype: Option<&str>) -> Option<String> {
    match subtype.unwrap_or("") {
        "breast_milk" => Some(i18n::tr("common.breast_milk")),
        "formula" => Some(i18n::tr("common.formula")),
        "mixed" => Some(i18n::tr("common.mixed")),
        _ => None,
    }
}

fn nursing_parts(event: &Event) -> String {
    let left = event.left_minutes.unwrap_or(0);
    let right = event.right_minutes.unwrap_or(0);
    match (left > 0, right > 0) {
        (true, true) => i18n::trf(
            "domain.l_left_m_r_right_m",
            &[("left", left.to_string()), ("right", right.to_string())],
        ),
        (true, false) => i18n::trf("domain.l_left_m", &[("left", left.to_string())]),
        (false, true) => i18n::trf("domain.r_right_m", &[("right", right.to_string())]),
        (false, false) => i18n::tr("tracker.nursing"),
    }
}

pub fn describe_event(event: &Event, metric: bool, offset: i32) -> EventText {
    let sep = i18n::tr("domain.text");
    match event.kind.as_str() {
        "sleep" => {
            let title = i18n::tr("tracker.sleep");
            let summary = match event.ended_at {
                Some(end) => {
                    let duration = format_duration_short(end - event.started_at);
                    i18n::trf(
                        "domain.start_end_duration",
                        &[
                            ("start", format_time(event.started_at, offset)),
                            ("end", format_time(end, offset)),
                            ("duration", duration),
                        ],
                    )
                }
                None => i18n::trf(
                    "domain.asleep_started_time",
                    &[("time", format_time(event.started_at, offset))],
                ),
            };
            EventText { title, summary }
        }
        "nursing" => {
            let total: i64 = event.left_minutes.unwrap_or(0) + event.right_minutes.unwrap_or(0);
            let parts = nursing_parts(event);
            let summary = if total > 0 {
                i18n::trf(
                    "domain.parts_minutes_min_total",
                    &[("parts", parts), ("minutes", total.to_string())],
                )
            } else {
                parts
            };
            EventText {
                title: i18n::tr("tracker.nursing"),
                summary,
            }
        }
        "bottle" => {
            let mut parts = Vec::new();
            if let Some(subtype) = bottle_label(event.subtype.as_deref()) {
                parts.push(subtype);
            }
            if let Some(ml) = event.amount_ml {
                parts.push(volume_ml_text(ml, metric));
            }
            if parts.is_empty() {
                parts.push(i18n::tr("tracker.bottle"));
            }
            EventText {
                title: i18n::tr("tracker.bottle"),
                summary: parts.join(&sep),
            }
        }
        "diaper" => EventText {
            title: i18n::tr("tracker.diaper"),
            summary: diaper_label(event.subtype.as_deref()),
        },
        "pumping" => {
            let mut parts = Vec::new();
            if let Some(ml) = event.amount_ml {
                parts.push(volume_ml_text(ml, metric));
            }
            if let Some(minutes) = event.duration_minutes {
                if minutes > 0 {
                    parts.push(i18n::trf(
                        "domain.minutes_min",
                        &[("minutes", minutes.to_string())],
                    ));
                }
            }
            if parts.is_empty() {
                parts.push(i18n::tr("tracker.pumping"));
            }
            EventText {
                title: i18n::tr("tracker.pumping"),
                summary: parts.join(&sep),
            }
        }
        "solids" => EventText {
            title: i18n::tr("tracker.solids"),
            summary: event
                .label
                .clone()
                .filter(|label| !label.trim().is_empty())
                .unwrap_or_else(|| i18n::tr("domain.meal")),
        },
        "growth" => {
            let mut parts = Vec::new();
            if let Some(grams) = event.weight_g {
                parts.push(i18n::trf(
                    "domain.weight_value",
                    &[("value", weight_text(grams, metric))],
                ));
            }
            if let Some(mm) = event.height_mm {
                parts.push(i18n::trf(
                    "domain.height_value",
                    &[("value", length_text(mm, metric))],
                ));
            }
            if let Some(mm) = event.head_mm {
                parts.push(i18n::trf(
                    "domain.head_value",
                    &[("value", length_text(mm, metric))],
                ));
            }
            if parts.is_empty() {
                parts.push(i18n::tr("domain.growth_check"));
            }
            EventText {
                title: i18n::tr("tracker.growth"),
                summary: parts.join(&sep),
            }
        }
        "medicine" => {
            let mut parts = Vec::new();
            if let Some(label) = event.label.as_deref().filter(|value| !value.trim().is_empty()) {
                parts.push(label.to_string());
            }
            if let Some(dose) = event.dose.as_deref().filter(|value| !value.trim().is_empty()) {
                parts.push(dose.to_string());
            }
            if parts.is_empty() {
                parts.push(i18n::tr("tracker.medicine"));
            }
            EventText {
                title: i18n::tr("tracker.medicine"),
                summary: parts.join(&sep),
            }
        }
        "vaccination" => {
            let name = event
                .label
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr("tracker.vaccination"));
            EventText {
                title: i18n::tr("tracker.vaccination"),
                summary: name,
            }
        }
        "temperature" => EventText {
            title: i18n::tr("tracker.temperature"),
            summary: event
                .temperature_c
                .map(|temp| temperature_text(temp, metric))
                .unwrap_or_else(|| i18n::tr("tracker.temperature")),
        },
        "milestone" => EventText {
            title: i18n::tr("tracker.milestone"),
            summary: event
                .label
                .clone()
                .filter(|label| !label.trim().is_empty())
                .unwrap_or_else(|| i18n::tr("domain.a_new_milestone")),
        },
        "activity" => {
            let fallback = i18n::tr("tracker.activity");
            let label = event
                .label
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(&fallback);
            let subtype = event.subtype.as_deref().unwrap_or("").trim();
            let summary = if subtype.is_empty() {
                label.to_string()
            } else {
                format!("{label}{sep}{subtype}")
            };
            EventText {
                title: i18n::tr("tracker.activity"),
                summary,
            }
        }
        _ => EventText {
            title: i18n::tr("common.log"),
            summary: event.label.clone().unwrap_or_default(),
        },
    }
}

pub fn when_label(event: &Event, offset: i32, now: i64) -> String {
    let event_date = local_date(event.started_at, offset);
    let today = local_date(now, offset);
    let time = format_time(event.started_at, offset);
    if event_date == today {
        i18n::trf(
            "domain.time_ago",
            &[("time", time.clone()), ("ago", time_ago(event.started_at, now))],
        )
    } else if Some(event_date) == today.pred_opt() {
        i18n::trf("domain.yesterday_time", &[("time", time)])
    } else {
        i18n::trf(
            "domain.date_time",
            &[("date", format_date_short(event_date)), ("time", time)],
        )
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EventView {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub when_label: String,
    pub age_at: String,
    pub note: String,
    pub caregiver: String,
    pub photo_id: Option<i64>,
}

fn csv_field(value: &str) -> String {
    if value.contains(['"', ',', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn utc_rfc3339(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

/// Duration of an event in seconds when it can be determined from timestamps
/// or explicit duration fields. Returns `None` for point-in-time events.
pub fn event_duration_seconds(event: &Event) -> Option<i64> {
    if let Some(end) = event.ended_at {
        return Some((end - event.started_at).max(0));
    }
    if event.kind == "nursing" {
        let left = event.left_minutes.unwrap_or(0);
        let right = event.right_minutes.unwrap_or(0);
        let total = left + right;
        if total > 0 {
            return Some(total * 60);
        }
    }
    if let Some(minutes) = event.duration_minutes {
        if minutes > 0 {
            return Some(minutes * 60);
        }
    }
    None
}

/// Export a child's log history as CSV, oldest first, with local date/time
/// and human-readable summaries alongside the UTC timestamps.
pub fn events_csv(events: &[Event], offset: i32, metric: bool, birth_date: Option<&str>) -> String {
    // Import/export format headers stay in English (not localized).
    let mut out = String::from(
        "Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC),Duration (seconds),Age at log",
    );
    out.push('\n');
    for event in events {
        let text = describe_event(event, metric, offset);
        let age_at = birth_date
            .map(|bd| age_at_label(bd, event.started_at, offset))
            .unwrap_or_default();
        let fields = [
            local_date(event.started_at, offset)
                .format("%Y-%m-%d")
                .to_string(),
            format_time(event.started_at, offset),
            event.kind.clone(),
            text.title,
            text.summary,
            event.note.clone().unwrap_or_default(),
            event.created_by_name.clone(),
            utc_rfc3339(event.started_at),
            event.ended_at.map(utc_rfc3339).unwrap_or_default(),
            event_duration_seconds(event)
                .map(|secs| secs.to_string())
                .unwrap_or_default(),
            age_at,
        ];
        let line = fields
            .iter()
            .map(|field| csv_field(field))
            .collect::<Vec<_>>()
            .join(",");
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// Age of the child at the time of an event, for milestone context.
pub fn age_at_label(birth_date: &str, event_ts: i64, offset: i32) -> String {
    let Some(birth) = NaiveDate::parse_from_str(birth_date, "%Y-%m-%d").ok() else {
        return String::new();
    };
    let on = local_date(event_ts, offset);
    let days = (on - birth).num_days();
    if days < 0 {
        return String::new();
    }
    age_label(birth_date, on)
}

pub fn event_view(
    event: &Event,
    offset: i32,
    now: i64,
    metric: bool,
    birth_date: Option<&str>,
    photo_id: Option<i64>,
) -> EventView {
    let text = describe_event(event, metric, offset);
    let age_at = birth_date
        .map(|bd| age_at_label(bd, event.started_at, offset))
        .unwrap_or_default();
    EventView {
        id: event.id,
        kind: event.kind.clone(),
        title: text.title,
        summary: text.summary,
        when_label: when_label(event, offset, now),
        age_at,
        note: event.note.clone().unwrap_or_default(),
        caregiver: event.created_by_name.clone(),
        photo_id,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct TileView {
    pub kind: String,
    pub title: String,
    pub summary: String,
}

pub fn tile_summary(kind: &str, latest: Option<&Event>, now: i64, metric: bool) -> String {
    let Some(event) = latest else {
        return i18n::tr("common.tap_to_log");
    };
    let ago = time_ago(event.started_at, now);
    let with_ago = |value: String| {
        i18n::trf("domain.value_ago", &[("value", value), ("ago", ago.clone())])
    };
    match kind {
        "nursing" => {
            let left = event.left_minutes.unwrap_or(0);
            let right = event.right_minutes.unwrap_or(0);
            let parts = if left > 0 && right > 0 {
                i18n::trf(
                    "domain.l_left_m_r_right_m",
                    &[("left", left.to_string()), ("right", right.to_string())],
                )
            } else if left > 0 {
                i18n::trf("domain.l_left_m", &[("left", left.to_string())])
            } else if right > 0 {
                i18n::trf("domain.r_right_m", &[("right", right.to_string())])
            } else {
                i18n::tr("tracker.nursing")
            };
            with_ago(parts)
        }
        "bottle" => {
            let volume = event
                .amount_ml
                .map(|ml| volume_ml_text(ml, metric))
                .unwrap_or_else(|| i18n::tr("tracker.bottle"));
            with_ago(volume)
        }
        "diaper" => with_ago(diaper_label(event.subtype.as_deref())),
        "pumping" => {
            let value = if let Some(ml) = event.amount_ml {
                volume_ml_text(ml, metric)
            } else if let Some(minutes) = event.duration_minutes {
                i18n::trf("domain.minutes_min", &[("minutes", minutes.to_string())])
            } else {
                i18n::tr("tracker.pumping")
            };
            with_ago(value)
        }
        "solids" => {
            let foods = event
                .label
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr("domain.meal"));
            with_ago(foods)
        }
        "growth" => {
            let measure = if let Some(grams) = event.weight_g {
                weight_text(grams, metric)
            } else if let Some(mm) = event.height_mm {
                length_text(mm, metric)
            } else if let Some(mm) = event.head_mm {
                length_text(mm, metric)
            } else {
                i18n::tr("domain.growth_check")
            };
            with_ago(measure)
        }
        "medicine" => {
            let name = event
                .label
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr("tracker.medicine"));
            with_ago(name)
        }
        "vaccination" => {
            let name = event
                .label
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr("tracker.vaccination"));
            with_ago(name)
        }
        "temperature" => {
            let temp = event
                .temperature_c
                .map(|value| temperature_text(value, metric))
                .unwrap_or_else(|| i18n::tr("tracker.temperature"));
            with_ago(temp)
        }
        "milestone" => {
            let label = event
                .label
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr("tracker.milestone"));
            with_ago(label)
        }
        "activity" => {
            let label = event
                .label
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr("tracker.activity"));
            let subtype = event.subtype.as_deref().unwrap_or("");
            let full = if subtype.is_empty() {
                label
            } else {
                i18n::trf(
                    "domain.label_subtype",
                    &[("label", label), ("subtype", subtype.to_string())],
                )
            };
            with_ago(full)
        }
        _ => ago,
    }
}

// ---------------------------------------------------------------------------
// Growth summary
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct GrowthMetric {
    pub label: String,
    pub value: String,
    pub change: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct GrowthChartPoint {
    pub cx: f64,
    pub cy: f64,
    pub value: String,
    pub date_label: String,
    pub tooltip: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct GrowthPercentileLine {
    pub label: String,
    pub class: String,
    pub polyline: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct GrowthChart {
    pub kind: String,
    pub label: String,
    pub count: usize,
    pub latest: String,
    pub first_date: String,
    pub last_date: String,
    pub points: Vec<GrowthChartPoint>,
    pub polyline: String,
    pub percentile_lines: Vec<GrowthPercentileLine>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct GrowthSummary {
    pub metrics: Vec<GrowthMetric>,
    pub charts: Vec<GrowthChart>,
    pub percentile_note: Option<String>,
}

fn signed_weight_delta(grams: i64, metric: bool) -> Option<String> {
    let (value, unit) = if metric {
        (grams as f64 / 1000.0, "kg")
    } else {
        (grams as f64 / 453.592_37, "lb")
    };
    let scale = if metric { 100.0 } else { 10.0 };
    let rounded = (value * scale).round() / scale;
    if rounded == 0.0 {
        return None;
    }
    Some(if metric {
        format!("{rounded:+.2} {unit}")
    } else {
        format!("{rounded:+.1} {unit}")
    })
}

fn signed_length_delta(mm: i64, metric: bool) -> Option<String> {
    let (value, unit) = if metric {
        (mm as f64 / 10.0, "cm")
    } else {
        (mm as f64 / 25.4, "in")
    };
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 {
        return None;
    }
    Some(format!("{rounded:+.1} {unit}"))
}

fn growth_metric<F, D>(
    label: &str,
    events: &[Event],
    field: F,
    value_text: fn(i64, bool) -> String,
    delta_text: D,
    metric: bool,
    offset: i32,
) -> Option<GrowthMetric>
where
    F: Fn(&Event) -> Option<i64>,
    D: Fn(i64, bool) -> Option<String>,
{
    let (index, value) = events
        .iter()
        .enumerate()
        .find_map(|(index, event)| field(event).map(|value| (index, value)))?;
    let change = if index + 1 < events.len() {
        match events[index + 1..]
            .iter()
            .find_map(|event| field(event).map(|previous| (previous, event.started_at)))
        {
            Some((previous, previous_at)) => {
                let when = format_date_short(local_date(previous_at, offset));
                if value == previous {
                    i18n::trf("domain.no_change_since_when", &[("when", when)])
                } else {
                    match delta_text(value - previous, metric) {
                        Some(text) => {
                            i18n::trf("domain.change_since_when", &[("change", text), ("when", when)])
                        }
                        None => i18n::trf("domain.no_change_since_when", &[("when", when)]),
                    }
                }
            }
            None => i18n::tr("domain.first_measurement"),
        }
    } else {
        i18n::tr("domain.first_measurement")
    };
    Some(GrowthMetric {
        label: i18n::tr(label),
        value: value_text(value, metric),
        change,
    })
}

/// Latest weight, height and head measurement with the change since the
/// previous record of that measurement. Events are newest first.
pub fn growth_summary(events: &[Event], metric: bool, offset: i32) -> GrowthSummary {
    growth_summary_inner(events, metric, offset, None)
}

/// Growth summary with optional WHO percentile curves. Curves are shown for
/// ages 0-24 months when the child's sex is set and measurements fall in
/// that range. Without a sex the charts stay date-scaled as before.
pub fn growth_summary_for_child(
    events: &[Event],
    metric: bool,
    offset: i32,
    birth_date: &str,
    sex: Option<&str>,
) -> GrowthSummary {
    let birth = parse_date(birth_date);
    match birth {
        Some(birth) => growth_summary_inner(events, metric, offset, Some((birth, sex))),
        None => growth_summary_inner(events, metric, offset, None),
    }
}

fn growth_summary_inner(
    events: &[Event],
    metric: bool,
    offset: i32,
    child_ctx: Option<(NaiveDate, Option<&str>)>,
) -> GrowthSummary {
    let mut metrics = Vec::new();
    if let Some(weight) = growth_metric(
        "growth.weight",
        events,
        |event| event.weight_g,
        weight_text,
        signed_weight_delta,
        metric,
        offset,
    ) {
        metrics.push(weight);
    }
    if let Some(height) = growth_metric(
        "growth.height",
        events,
        |event| event.height_mm,
        length_text,
        signed_length_delta,
        metric,
        offset,
    ) {
        metrics.push(height);
    }
    if let Some(head) = growth_metric(
        "growth.head",
        events,
        |event| event.head_mm,
        length_text,
        signed_length_delta,
        metric,
        offset,
    ) {
        metrics.push(head);
    }
    let mut charts = Vec::new();
    if let Some(chart) = growth_chart(
        "weight",
        "growth.weight",
        events,
        |event| event.weight_g,
        weight_text,
        metric,
        offset,
        child_ctx,
    ) {
        charts.push(chart);
    }
    if let Some(chart) = growth_chart(
        "height",
        "growth.height",
        events,
        |event| event.height_mm,
        length_text,
        metric,
        offset,
        child_ctx,
    ) {
        charts.push(chart);
    }
    if let Some(chart) = growth_chart(
        "head",
        "growth.head",
        events,
        |event| event.head_mm,
        length_text,
        metric,
        offset,
        child_ctx,
    ) {
        charts.push(chart);
    }
    let has_percentiles = charts.iter().any(|chart| !chart.percentile_lines.is_empty());
    let percentile_note = if charts.is_empty() {
        None
    } else if has_percentiles {
        Some(i18n::tr(crate::growth_percentiles::SOURCE_NOTE_KEY))
    } else if let Some((_, sex)) = child_ctx {
        Some(if sex.is_none() {
            i18n::tr("domain.set_the_child_s_sex_in_settings_to_show_who_percentile_curves_birth_to_c1016d")
        } else {
            i18n::tr("domain.who_percentile_curves_cover_birth_to_24_months_these_measurements_fall_722ed8")
        })
    } else {
        None
    };
    GrowthSummary {
        metrics,
        charts,
        percentile_note,
    }
}

const GROWTH_CHART_WIDTH: f64 = 320.0;
const GROWTH_CHART_HEIGHT: f64 = 130.0;
const GROWTH_CHART_PAD_X: f64 = 12.0;
const GROWTH_CHART_PAD_Y: f64 = 14.0;
const WHO_MAX_MONTHS: f64 = 24.0;

fn age_months_at(started_at: i64, offset: i32, birth: NaiveDate) -> f64 {
    let days = local_date(started_at, offset)
        .signed_duration_since(birth)
        .num_days()
        .max(0);
    days as f64 / 30.4375
}

/// Builds an SVG chart for one measurement type. Without percentile curves
/// the x-axis follows measurement dates; with WHO curves it follows age in
/// months from birth to 24 months so points line up with the reference lines.
fn growth_chart(
    kind: &str,
    label: &str,
    events: &[Event],
    field: fn(&Event) -> Option<i64>,
    value_text: fn(i64, bool) -> String,
    metric: bool,
    offset: i32,
    child_ctx: Option<(NaiveDate, Option<&str>)>,
) -> Option<GrowthChart> {
    let mut series: Vec<(i64, i64)> = events
        .iter()
        .filter_map(|event| field(event).map(|value| (event.started_at, value)))
        .collect();
    if series.is_empty() {
        return None;
    }
    series.sort_by_key(|(started_at, _)| *started_at);
    let min_time = series.first().map(|(started_at, _)| *started_at).unwrap_or(0);
    let max_time = series.last().map(|(started_at, _)| *started_at).unwrap_or(0);
    let is_weight = kind == "weight";

    // Try to build WHO percentile series for ages 0-24 months.
    let mut age_points: Option<Vec<f64>> = None;
    let mut curve_series: Vec<(growth_percentiles::Percentile, Vec<(f64, f64)>)> = Vec::new();
    if let Some((birth, Some(sex))) = child_ctx {
        if let Some(table) = growth_percentiles::table(kind, sex) {
            let ages: Vec<f64> = series
                .iter()
                .map(|(started_at, _)| age_months_at(*started_at, offset, birth))
                .collect();
            if ages.iter().all(|age| (0.0..=WHO_MAX_MONTHS).contains(age)) {
                for percentile in [
                    growth_percentiles::Percentile::P5,
                    growth_percentiles::Percentile::P50,
                    growth_percentiles::Percentile::P95,
                ] {
                    let mut samples = Vec::new();
                    for month in 0..=24 {
                        if let Some(value) = table.value(percentile, month as f64) {
                            let internal = if is_weight { value * 1000.0 } else { value * 10.0 };
                            samples.push((month as f64, internal));
                        }
                    }
                    if samples.len() == 25 {
                        curve_series.push((percentile, samples));
                    }
                }
                if !curve_series.is_empty() {
                    age_points = Some(ages);
                }
            }
        }
    }
    if age_points.is_none() {
        curve_series.clear();
    }

    let x_range = if age_points.is_some() {
        WHO_MAX_MONTHS
    } else {
        (max_time - min_time) as f64
    };
    let mut min_value = series.iter().map(|(_, value)| *value).min().unwrap_or(0) as f64;
    let mut max_value = series.iter().map(|(_, value)| *value).max().unwrap_or(0) as f64;
    for (_, samples) in &curve_series {
        for (_, value) in samples {
            min_value = min_value.min(*value);
            max_value = max_value.max(*value);
        }
    }
    let value_range = max_value - min_value;
    let plot_width = GROWTH_CHART_WIDTH - 2.0 * GROWTH_CHART_PAD_X;
    let plot_height = GROWTH_CHART_HEIGHT - 2.0 * GROWTH_CHART_PAD_Y;
    let x_at = |x: f64, range: f64| -> f64 {
        if range > 0.0 {
            GROWTH_CHART_PAD_X + ((x / range) * plot_width)
        } else {
            GROWTH_CHART_WIDTH / 2.0
        }
    };
    let y_at = |value: f64| -> f64 {
        if value_range > 0.0 {
            GROWTH_CHART_PAD_Y + (1.0 - ((value - min_value) / value_range)) * plot_height
        } else {
            GROWTH_CHART_PAD_Y + plot_height / 2.0
        }
    };
    let round = |value: f64| (value * 10.0).round() / 10.0;
    let mut points = Vec::with_capacity(series.len());
    for (index, (started_at, value)) in series.iter().enumerate() {
        let x_value = match &age_points {
            Some(ages) => ages[index],
            None => (*started_at - min_time) as f64,
        };
        let cx = if age_points.is_none() && x_range == 0.0 {
            GROWTH_CHART_WIDTH / 2.0
        } else {
            round(x_at(x_value, x_range))
        };
        let cy = round(y_at(*value as f64));
        let value_label = value_text(*value, metric);
        let date_label = format_date_month_day_year(local_date(*started_at, offset));
        let tooltip = i18n::trf(
            "domain.date_value",
            &[("date", date_label.clone()), ("value", value_label.clone())],
        );
        points.push(GrowthChartPoint {
            cx,
            cy,
            value: value_label,
            date_label,
            tooltip,
        });
    }
    let polyline = if points.len() >= 2 {
        points
            .iter()
            .map(|point| format!("{},{}", point.cx, point.cy))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        String::new()
    };
    let percentile_lines = curve_series
        .iter()
        .map(|(percentile, samples)| GrowthPercentileLine {
            label: percentile.label().to_string(),
            class: match percentile {
                growth_percentiles::Percentile::P5 => "p5".to_string(),
                growth_percentiles::Percentile::P50 => "p50".to_string(),
                growth_percentiles::Percentile::P95 => "p95".to_string(),
            },
            polyline: samples
                .iter()
                .map(|(month, value)| {
                    format!(
                        "{},{}",
                        round(x_at(*month, WHO_MAX_MONTHS)),
                        round(y_at(*value))
                    )
                })
                .collect::<Vec<_>>()
                .join(" "),
        })
        .collect();
    let latest = points
        .last()
        .map(|point| point.value.clone())
        .unwrap_or_default();
    let (first_date, last_date) = if age_points.is_some() {
        (i18n::tr("domain.birth"), i18n::tr("domain.24_mo"))
    } else {
        (
            format_date_short(local_date(min_time, offset)),
            format_date_short(local_date(max_time, offset)),
        )
    };
    Some(GrowthChart {
        kind: kind.to_string(),
        label: i18n::tr(label),
        count: points.len(),
        latest,
        first_date,
        last_date,
        points,
        polyline,
        percentile_lines,
    })
}

// ---------------------------------------------------------------------------
// Today / reports / timeline / week chart
// ---------------------------------------------------------------------------

fn overlap_secs(start: i64, end: i64, range_start: i64, range_end: i64) -> i64 {
    let left = start.max(range_start);
    let right = end.min(range_end);
    (right - left).max(0)
}

pub fn sleep_secs_in_range(
    events: &[Event],
    range_start: i64,
    range_end: i64,
    now: i64,
) -> i64 {
    events
        .iter()
        .filter(|event| event.kind == "sleep")
        .map(|event| {
            let end = event.ended_at.unwrap_or(now).min(range_end);
            overlap_secs(event.started_at, end, range_start, range_end)
        })
        .sum()
}

pub fn longest_sleep_secs_in_range(
    events: &[Event],
    range_start: i64,
    range_end: i64,
    now: i64,
) -> i64 {
    events
        .iter()
        .filter(|event| event.kind == "sleep")
        .map(|event| {
            let end = event.ended_at.unwrap_or(now).min(range_end);
            overlap_secs(event.started_at, end, range_start, range_end)
        })
        .max()
        .unwrap_or(0)
}

/// Splits sleep in a local day into day (06:00–19:00 local clock) and night (the rest).
///
/// `day_start_hour` is the family's configured report-day boundary (0 for midnight).
/// Day/night are anchored to local clock hours, not the boundary, so a 4:00 AM
/// boundary still counts daytime sleep as 06:00–19:00.
pub fn day_night_sleep_secs(events: &[Event], day_start: i64, now: i64, day_start_hour: u32) -> (i64, i64) {
    let hour = if day_start_hour <= 23 { day_start_hour as i64 } else { 0 };
    let day_begin = day_start + (6 - hour) * 3600;
    let night_begin = day_start + (19 - hour) * 3600;
    let day_end = day_start + 86400;
    let day_secs = sleep_secs_in_range(events, day_begin, night_begin, now);
    let night_secs = sleep_secs_in_range(events, day_start, day_begin, now)
        + sleep_secs_in_range(events, night_begin, day_end, now);
    (day_secs, night_secs)
}

/// Describes today's day/night sleep against the child's optional goals.
/// Returns `None` when the child has no goals set.
pub fn sleep_goal_line(child: &Child, day_secs: i64, night_secs: i64) -> Option<String> {
    let duration = |secs: i64| {
        if secs <= 0 {
            i18n::tr("domain.0m")
        } else {
            format_duration_short(secs)
        }
    };
    let mut parts = Vec::new();
    if let Some(goal) = child.sleep_goal_day_minutes {
        parts.push(i18n::trf(
            "domain.day_sleep_actual_of_goal_goal",
            &[
                ("actual", duration(day_secs)),
                ("goal", format_minutes_short(goal)),
            ],
        ));
    }
    if let Some(goal) = child.sleep_goal_night_minutes {
        parts.push(i18n::trf(
            "domain.night_sleep_actual_of_goal_goal",
            &[
                ("actual", duration(night_secs)),
                ("goal", format_minutes_short(goal)),
            ],
        ));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(&i18n::tr("domain.text")))
    }
}

/// Formats the child's configured sleep goal targets (no progress), for multi-day summaries.
/// Returns `None` when the child has no goals set.
pub fn sleep_goal_targets_line(child: &Child) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(goal) = child.sleep_goal_day_minutes {
        parts.push(i18n::trf(
            "domain.day_value",
            &[("value", format_minutes_short(goal))],
        ));
    }
    if let Some(goal) = child.sleep_goal_night_minutes {
        parts.push(i18n::trf(
            "domain.night_value",
            &[("value", format_minutes_short(goal))],
        ));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(&i18n::tr("domain.text_2")))
    }
}

fn event_overlaps_day(event: &Event, day_start: i64, day_end: i64, now: i64) -> bool {
    if event.kind == "sleep" {
        let end = event.ended_at.unwrap_or(now);
        event.started_at < day_end && end > day_start
    } else {
        // Point-in-time logs (including nursing) belong to the day they
        // started. Treating nursing as a range like sleep would duplicate a
        // midnight-crossing session into the next day while summary totals
        // only count it on its start day.
        event.started_at >= day_start && event.started_at < day_end
    }
}

pub fn events_for_day(
    events: &[Event],
    day_start: i64,
    day_end: i64,
    now: i64,
) -> Vec<Event> {
    events
        .iter()
        .filter(|event| event_overlaps_day(event, day_start, day_end, now))
        .cloned()
        .collect()
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct TodaySummary {
    pub sleep: String,
    pub sleep_hint: String,
    pub feeds: String,
    pub feeds_hint: String,
    pub diapers: String,
    pub diapers_hint: String,
    pub pumping: String,
    pub pumping_hint: String,
    pub solids: String,
    pub solids_hint: String,
    pub medicines: String,
    pub medicines_hint: String,
    pub vaccinations: String,
    pub vaccinations_hint: String,
    pub temperature: String,
    pub temperature_hint: String,
}

pub fn today_summary_text(
    child_name: &str,
    date_label: &str,
    summary: &TodaySummary,
    tracking: &TrackingFlags,
    sleep_goal_line: &str,
    feed_goal_line: &str,
    bottle_breakdown_lines: &[String],
) -> String {
    let mut lines = Vec::new();
    lines.push(i18n::trf(
        "domain.child_today_so_far_date",
        &[("child", child_name.to_string()), ("date", date_label.to_string())],
    ));
    if tracking.sleep {
        lines.push(i18n::trf(
            "common.sleep_value_hint",
            &[
                ("value", summary.sleep.clone()),
                ("hint", summary.sleep_hint.clone()),
            ],
        ));
        if !sleep_goal_line.is_empty() {
            lines.push(i18n::trf("common.goal_goal", &[("goal", sleep_goal_line.to_string())]));
        }
    }
    if tracking.feeds {
        lines.push(i18n::trf(
            "common.feeds_value_hint",
            &[
                ("value", summary.feeds.clone()),
                ("hint", summary.feeds_hint.clone()),
            ],
        ));
        if !feed_goal_line.is_empty() {
            lines.push(i18n::trf(
                "common.bottle_goal_goal",
                &[("goal", feed_goal_line.to_string())],
            ));
        }
        if tracking.bottle {
            for line in bottle_breakdown_lines {
                if !line.trim().is_empty() {
                    lines.push(line.clone());
                }
            }
        }
    }
    if tracking.diaper {
        lines.push(i18n::trf(
            "common.diapers_value_hint",
            &[
                ("value", summary.diapers.clone()),
                ("hint", summary.diapers_hint.clone()),
            ],
        ));
    }
    if tracking.pumping {
        lines.push(i18n::trf(
            "common.pumping_value_hint",
            &[
                ("value", summary.pumping.clone()),
                ("hint", summary.pumping_hint.clone()),
            ],
        ));
    }
    if tracking.solids {
        lines.push(i18n::trf(
            "common.solids_value_hint",
            &[
                ("value", summary.solids.clone()),
                ("hint", summary.solids_hint.clone()),
            ],
        ));
    }
    if tracking.medicine {
        lines.push(i18n::trf(
            "common.medicine_value_hint",
            &[
                ("value", summary.medicines.clone()),
                ("hint", summary.medicines_hint.clone()),
            ],
        ));
    }
    if tracking.vaccination {
        lines.push(i18n::trf(
            "common.vaccinations_value_hint",
            &[
                ("value", summary.vaccinations.clone()),
                ("hint", summary.vaccinations_hint.clone()),
            ],
        ));
    }
    if tracking.temperature {
        lines.push(i18n::trf(
            "common.temperature_value_hint",
            &[
                ("value", summary.temperature.clone()),
                ("hint", summary.temperature_hint.clone()),
            ],
        ));
    }
    if lines.len() == 1 && !tracking.any {
        lines.push(i18n::tr("common.no_trackers_enabled"));
    }
    lines.join("\n")
}

pub fn today_summary(
    events: &[Event],
    day_start: i64,
    day_end: i64,
    now: i64,
    metric: bool,
) -> TodaySummary {
    let sleep_secs = sleep_secs_in_range(events, day_start, day_end, now);
    let sleep_count = events
        .iter()
        .filter(|event| {
            if event.kind != "sleep" {
                return false;
            }
            let end = event.ended_at.unwrap_or(now).min(day_end);
            let start = event.started_at.max(day_start);
            end > start
        })
        .count();
    let sleep_hint = if sleep_count == 0 {
        i18n::tr("domain.no_sleeps_yet")
    } else {
        let mut parts = vec![i18n::trn("domain.count_sleep", sleep_count as i64)];
        let longest = longest_sleep_secs_in_range(events, day_start, day_end, now);
        if longest > 0 {
            parts.push(i18n::trf(
                "domain.longest_duration",
                &[("duration", format_duration_short(longest))],
            ));
        }
        let last_wake = events
            .iter()
            .filter(|event| event.kind == "sleep")
            .filter_map(|event| {
                let end = event.ended_at?;
                let end = end.min(day_end);
                let start = event.started_at.max(day_start);
                if end > start {
                    Some(end)
                } else {
                    None
                }
            })
            .max();
        if let Some(last) = last_wake {
            parts.push(i18n::trf(
                "domain.last_ago",
                &[("ago", time_ago(last, now))],
            ));
        }
        parts.join(&i18n::tr("domain.text"))
    };
    let feed_events: Vec<&Event> = events
        .iter()
        .filter(|event| {
            matches!(event.kind.as_str(), "nursing" | "bottle")
                && event.started_at >= day_start
                && event.started_at < day_end
        })
        .collect();
    let nursing_count = feed_events
        .iter()
        .filter(|event| event.kind == "nursing")
        .count();
    let bottle_count = feed_events
        .iter()
        .filter(|event| event.kind == "bottle")
        .count();
    let bottle_ml: i64 = feed_events
        .iter()
        .filter(|event| event.kind == "bottle")
        .filter_map(|event| event.amount_ml)
        .sum();
    let nursing_minutes: i64 = feed_events
        .iter()
        .filter(|event| event.kind == "nursing")
        .map(|event| event.left_minutes.unwrap_or(0) + event.right_minutes.unwrap_or(0))
        .sum();
    let feeds_hint = if feed_events.is_empty() {
        i18n::tr("domain.no_feeds_yet")
    } else {
        let mut parts = Vec::new();
        if nursing_count > 0 {
            let label = i18n::trn("common.count_nursing", nursing_count as i64, );
            if nursing_minutes > 0 {
                parts.push(i18n::trf(
                    "domain.label_minutes_min",
                    &[("label", label), ("minutes", nursing_minutes.to_string())],
                ));
            } else {
                parts.push(label);
            }
        }
        if bottle_count > 0 {
            parts.push(i18n::trn("common.count_bottle", bottle_count as i64));
        }
        if bottle_ml > 0 {
            parts.push(volume_ml_text(bottle_ml, metric));
        }
        if let Some(last) = feed_events.iter().map(|event| event.started_at).max() {
            parts.push(i18n::trf(
                "domain.last_ago",
                &[("ago", time_ago(last, now))],
            ));
        }
        parts.join(&i18n::tr("domain.text"))
    };

    let diaper_events: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "diaper"
                && event.started_at >= day_start
                && event.started_at < day_end
        })
        .collect();
    let wet = diaper_events
        .iter()
        .filter(|event| matches!(event.subtype.as_deref(), Some("wet") | Some("both")))
        .count();
    let dirty = diaper_events
        .iter()
        .filter(|event| matches!(event.subtype.as_deref(), Some("dirty") | Some("both")))
        .count();
    let diapers_hint = if diaper_events.is_empty() {
        i18n::tr("domain.no_changes_yet")
    } else {
        let last = diaper_events
            .iter()
            .map(|event| event.started_at)
            .max()
            .unwrap_or(0);
        i18n::trf(
            "domain.wet_wet_dirty_dirty_last_ago",
            &[
                ("wet", wet.to_string()),
                ("dirty", dirty.to_string()),
                ("ago", time_ago(last, now)),
            ],
        )
    };

    let pump_events: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "pumping"
                && event.started_at >= day_start
                && event.started_at < day_end
        })
        .collect();
    let pump_ml: i64 = pump_events.iter().filter_map(|event| event.amount_ml).sum();
    let pumping_hint = if pump_events.is_empty() {
        i18n::tr("domain.no_sessions_yet")
    } else {
        let last = pump_events
            .iter()
            .map(|event| event.started_at)
            .max()
            .unwrap_or(0);
        i18n::trf(
            "domain.sessions_last_ago",
            &[
                (
                    "sessions",
                    i18n::trn("domain.count_session", pump_events.len() as i64, ),
                ),
                ("ago", time_ago(last, now)),
            ],
        )
    };

    let solid_events: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "solids"
                && event.started_at >= day_start
                && event.started_at < day_end
        })
        .collect();
    let solids_hint = if solid_events.is_empty() {
        i18n::tr("domain.no_meals_yet")
    } else {
        let last = solid_events
            .iter()
            .map(|event| event.started_at)
            .max()
            .unwrap_or(0);
        i18n::trf(
            "domain.meals_last_ago",
            &[
                (
                    "meals",
                    i18n::trn("domain.count_meal", solid_events.len() as i64),
                ),
                ("ago", time_ago(last, now)),
            ],
        )
    };

    let medicine_events: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "medicine"
                && event.started_at >= day_start
                && event.started_at < day_end
        })
        .collect();
    let medicines_hint = if medicine_events.is_empty() {
        i18n::tr("domain.no_doses_yet")
    } else {
        let last = medicine_events
            .iter()
            .map(|event| event.started_at)
            .max()
            .unwrap_or(0);
        i18n::trf(
            "domain.doses_last_ago",
            &[
                (
                    "doses",
                    i18n::trn("domain.count_dose", medicine_events.len() as i64, ),
                ),
                ("ago", time_ago(last, now)),
            ],
        )
    };

    let vaccination_events: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "vaccination"
                && event.started_at >= day_start
                && event.started_at < day_end
        })
        .collect();
    let vaccinations_hint = if vaccination_events.is_empty() {
        i18n::tr("domain.no_vaccinations_yet")
    } else {
        let last = vaccination_events
            .iter()
            .map(|event| event.started_at)
            .max()
            .unwrap_or(0);
        let names: Vec<String> = vaccination_events
            .iter()
            .filter_map(|event| {
                event
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            })
            .collect();
        if names.is_empty() {
            i18n::trf(
                "domain.vaccinations_last_ago",
                &[
                    (
                        "vaccinations",
                        i18n::trn("domain.count_vaccination", vaccination_events.len() as i64),
                    ),
                    ("ago", time_ago(last, now)),
                ],
            )
        } else {
            i18n::trf(
                "domain.vaccinations_names_last_ago",
                &[
                    (
                        "vaccinations",
                        i18n::trn("domain.count_vaccination", vaccination_events.len() as i64),
                    ),
                    ("names", names.join(", ")),
                    ("ago", time_ago(last, now)),
                ],
            )
        }
    };

    let temp_events: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "temperature"
                && event.started_at >= day_start
                && event.started_at < day_end
        })
        .collect();
    let (temperature, temperature_hint) = if temp_events.is_empty() {
        (i18n::tr("domain.text_3"), i18n::tr("domain.no_readings_yet"))
    } else {
        let latest = temp_events
            .iter()
            .max_by_key(|event| event.started_at)
            .unwrap();
        let value = latest
            .temperature_c
            .map(|temp| temperature_text(temp, metric))
            .unwrap_or_else(|| i18n::tr("domain.text_3"));
        let hint = i18n::trf(
            "domain.readings_last_ago",
            &[
                (
                    "readings",
                    i18n::trn("domain.count_reading", temp_events.len() as i64, ),
                ),
                ("ago", time_ago(latest.started_at, now)),
            ],
        );
        (value, hint)
    };

    TodaySummary {
        sleep: if sleep_secs > 0 {
            format_duration_short(sleep_secs)
        } else {
            "0m".to_string()
        },
        sleep_hint,
        feeds: feed_events.len().to_string(),
        feeds_hint,
        diapers: diaper_events.len().to_string(),
        diapers_hint,
        pumping: if pump_events.is_empty() {
            "0".to_string()
        } else if pump_ml > 0 {
            volume_ml_text(pump_ml, metric)
        } else {
            let mins: i64 = pump_events
                .iter()
                .filter_map(|event| event.duration_minutes)
                .sum();
            if mins > 0 {
                format_duration_short(mins * 60)
            } else {
                pump_events.len().to_string()
            }
        },
        pumping_hint,
        solids: solid_events.len().to_string(),
        solids_hint,
        medicines: medicine_events.len().to_string(),
        medicines_hint,
        vaccinations: vaccination_events.len().to_string(),
        vaccinations_hint,
        temperature,
        temperature_hint,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct TimelineBlock {
    pub left: String,
    pub width: String,
    pub kind: String,
    pub tooltip: String,
    pub is_dot: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct TimelineLane {
    pub name: String,
    pub blocks: Vec<TimelineBlock>,
}

fn pct_in_day(ts: i64, day_start: i64, day_end: i64) -> f64 {
    let span = (day_end - day_start).max(1) as f64;
    ((ts - day_start) as f64 / span * 100.0).clamp(0.0, 100.0)
}

fn make_block(
    event: &Event,
    day_start: i64,
    day_end: i64,
    now: i64,
    metric: bool,
    offset: i32,
    is_dot: bool,
) -> TimelineBlock {
    let (start, end) = if event.kind == "sleep" {
        (event.started_at, event.ended_at.unwrap_or(now))
    } else if event.kind == "nursing" {
        (event.started_at, event.ended_at.unwrap_or(event.started_at))
    } else {
        (event.started_at, event.started_at)
    };
    let clipped_start = start.max(day_start);
    let clipped_end = end.min(day_end).max(clipped_start);
    let left_pct = pct_in_day(clipped_start, day_start, day_end);
    let mut width_pct = (clipped_end - clipped_start) as f64 / (day_end - day_start).max(1) as f64 * 100.0;
    if width_pct < 0.6 {
        width_pct = 0.6;
    }
    width_pct = width_pct.min((100.0 - left_pct).max(0.6));
    let text = describe_event(event, metric, offset);
    let tooltip = i18n::trf(
        "domain.title_summary_ago",
        &[
            ("title", text.title),
            ("summary", text.summary),
            ("ago", time_ago(event.started_at, now)),
        ],
    );
    TimelineBlock {
        left: format!("{left_pct:.2}"),
        width: format!("{width_pct:.2}"),
        kind: event.kind.clone(),
        tooltip,
        is_dot,
    }
}

pub fn build_timeline(
    day_events: &[Event],
    day_start: i64,
    day_end: i64,
    now: i64,
    metric: bool,
    offset: i32,
    tracking: &TrackingFlags,
) -> Vec<TimelineLane> {
    let mut sleep = Vec::new();
    let mut feeds = Vec::new();
    let mut diapers = Vec::new();
    let mut other = Vec::new();

    for event in day_events {
        match event.kind.as_str() {
            "sleep" => sleep.push(make_block(event, day_start, day_end, now, metric, offset, false)),
            "nursing" => feeds.push(make_block(event, day_start, day_end, now, metric, offset, false)),
            "bottle" | "solids" => {
                feeds.push(make_block(event, day_start, day_end, now, metric, offset, true))
            }
            "diaper" => diapers.push(make_block(event, day_start, day_end, now, metric, offset, true)),
            _ => other.push(make_block(event, day_start, day_end, now, metric, offset, true)),
        }
    }

    let mut lanes = Vec::new();
    if tracking.sleep {
        lanes.push(TimelineLane {
            name: i18n::tr("tracker.sleep"),
            blocks: sleep,
        });
    }
    if tracking.feeds || tracking.solids {
        lanes.push(TimelineLane {
            name: i18n::tr("common.feeds"),
            blocks: feeds,
        });
    }
    if tracking.diaper {
        lanes.push(TimelineLane {
            name: i18n::tr("common.diapers"),
            blocks: diapers,
        });
    }
    // Imported activities always show (see TrackingFlags::contains), so keep
    // the Other lane whenever it holds anything.
    if tracking.other || !other.is_empty() {
        lanes.push(TimelineLane {
            name: i18n::tr("common.other"),
            blocks: other,
        });
    }
    lanes
}

#[derive(Clone, Debug, Serialize)]
pub struct DayBar {
    pub date: String,
    pub label: String,
    pub date_label: String,
    pub hours_label: String,
    pub pct: i64,
    pub is_today: bool,
    pub is_selected: bool,
}

pub fn build_week_bars(
    sleep_events: &[Event],
    end_date: NaiveDate,
    days: i64,
    offset: i32,
    now: i64,
    selected: Option<NaiveDate>,
    day_start_hour: u32,
) -> Vec<DayBar> {
    let today = logical_local_date(now, offset, day_start_hour);
    let start_date = end_date - Duration::days(days - 1);
    let mut hours_per_day = Vec::new();
    let mut max_hours: f64 = 14.0;
    for index in 0..days {
        let date = start_date + Duration::days(index);
        let (start, end) = day_bounds_with_start(date, offset, day_start_hour);
        let secs = sleep_secs_in_range(sleep_events, start, end, now);
        let hours = secs as f64 / 3600.0;
        max_hours = max_hours.max(hours);
        hours_per_day.push((date, hours));
    }
    hours_per_day
        .into_iter()
        .map(|(date, hours)| DayBar {
            date: date.format("%Y-%m-%d").to_string(),
            label: format_weekday_short(date),
            date_label: format_date_long(date),
            hours_label: format!("{hours:.1}"),
            pct: ((hours / max_hours) * 100.0).round().clamp(0.0, 100.0) as i64,
            is_today: date == today,
            is_selected: Some(date) == selected,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Insights
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct InsightCard {
    pub label: String,
    pub value: String,
    pub hint: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Guidance {
    pub title: String,
    pub sleep: String,
    pub feeding: String,
    pub play: String,
}

pub fn guidance_for_age(age_days: i64) -> Guidance {
    let (title, sleep, feeding, play) = if age_days < 90 {
        (
            "guidance.age_newborn",
            "guidance.sleep_newborn",
            "guidance.feeding_newborn",
            "guidance.play_newborn",
        )
    } else if age_days < 180 {
        (
            "guidance.age_3_6",
            "guidance.sleep_3_6",
            "guidance.feeding_3_6",
            "guidance.play_3_6",
        )
    } else if age_days < 270 {
        (
            "guidance.age_6_9",
            "guidance.sleep_6_9",
            "guidance.feeding_6_9",
            "guidance.play_6_9",
        )
    } else if age_days < 365 {
        (
            "guidance.age_9_12",
            "guidance.sleep_9_12",
            "guidance.feeding_9_12",
            "guidance.play_9_12",
        )
    } else if age_days < 548 {
        (
            "guidance.age_12_18",
            "guidance.sleep_12_18",
            "guidance.feeding_12_18",
            "guidance.play_12_18",
        )
    } else if age_days < 1096 {
        (
            "guidance.age_18_36",
            "guidance.sleep_18_36",
            "guidance.feeding_18_36",
            "guidance.play_18_36",
        )
    } else {
        (
            "guidance.age_3_plus",
            "guidance.sleep_3_plus",
            "guidance.feeding_3_plus",
            "guidance.play_3_plus",
        )
    };
    Guidance {
        title: i18n::tr(title),
        sleep: i18n::tr(sleep),
        feeding: i18n::tr(feeding),
        play: i18n::tr(play),
    }
}

pub fn build_insight_cards(
    events: &[Event],
    end_date: NaiveDate,
    offset: i32,
    now: i64,
    metric: bool,
    tracking: &TrackingFlags,
    day_start_hour: u32,
) -> Vec<InsightCard> {
    let days = 7i64;
    let start_date = end_date - Duration::days(days - 1);
    let (_, week_end) = day_bounds_with_start(end_date, offset, day_start_hour);
    let (week_start, _) = day_bounds_with_start(start_date, offset, day_start_hour);

    let total_sleep: i64 = (0..days)
        .map(|index| {
            let date = start_date + Duration::days(index);
            let (start, end) = day_bounds_with_start(date, offset, day_start_hour);
            sleep_secs_in_range(events, start, end, now)
        })
        .sum();
    let avg_sleep_hours = total_sleep as f64 / 3600.0 / days as f64;

    let mut nap_total = 0i64;
    for index in 0..days {
        let date = start_date + Duration::days(index);
        let (start, end) = day_bounds_with_start(date, offset, day_start_hour);
        nap_total += events
            .iter()
            .filter(|event| {
                event.kind == "sleep"
                    && event.started_at >= start
                    && event.started_at < end
                    && local_dt(event.started_at, offset).hour() >= 6
                    && local_dt(event.started_at, offset).hour() < 20
            })
            .count() as i64;
    }
    let avg_naps = nap_total as f64 / days as f64;

    let week_sleeps: Vec<Event> = events
        .iter()
        .filter(|event| {
            if event.kind != "sleep" || event.started_at >= week_end {
                return false;
            }
            let end = event.ended_at.unwrap_or(now);
            end > week_start
        })
        .cloned()
        .collect();
    let avg_wake = observed_wake_window_secs(&week_sleeps)
        .map(|(secs, _)| format_duration_short(secs))
        .unwrap_or_else(|| "—".to_string());
    let longest_wake = longest_wake_window_secs(&week_sleeps)
        .map(format_duration_short)
        .unwrap_or_else(|| "—".to_string());

    let mut week_feed_times: Vec<i64> = events
        .iter()
        .filter(|event| {
            (event.kind == "nursing" || event.kind == "bottle")
                && event.started_at >= week_start
                && event.started_at < week_end
        })
        .map(|event| event.started_at)
        .collect();
    week_feed_times.sort_unstable();
    let feeds_week = week_feed_times.len() as f64;
    let avg_feeds = feeds_week / days as f64;
    let (avg_feed_interval, avg_feed_interval_hint) = if week_feed_times.len() < 2 {
        (i18n::tr("domain.text_4"), i18n::tr("domain.need_2_feeds_to_measure"))
    } else {
        let gaps: Vec<i64> = week_feed_times
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).max(0))
            .collect();
        let avg_gap = gaps.iter().sum::<i64>() / gaps.len() as i64;
        (
            format_duration_short(avg_gap),
            i18n::trn("domain.count_interval_across_feeds_feeds", gaps.len() as i64, )
            .replace("{feeds}", &week_feed_times.len().to_string()),
        )
    };

    let week_nursing: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "nursing"
                && event.started_at >= week_start
                && event.started_at < week_end
        })
        .collect();
    let (avg_nursing_time_day, avg_nursing_time_day_hint, avg_nursing_session, avg_nursing_session_hint) =
        if week_nursing.is_empty() {
            (
                i18n::tr("domain.text_4"),
                i18n::tr("domain.no_nursing_sessions"),
                i18n::tr("domain.text_4"),
                i18n::tr("domain.no_nursing_sessions"),
            )
        } else {
            let total_minutes: i64 = week_nursing
                .iter()
                .map(|event| event.left_minutes.unwrap_or(0) + event.right_minutes.unwrap_or(0))
                .sum();
            let per_day_secs = (total_minutes as f64 / days as f64 * 60.0).round() as i64;
            let avg_session_secs = (total_minutes as f64 / week_nursing.len() as f64 * 60.0).round() as i64;
            let session_hint = i18n::trn("domain.count_nursing_session_total_minutes", week_nursing.len() as i64)
                .replace("{minutes}", &total_minutes.to_string());
            (
                format_duration_short(per_day_secs),
                i18n::tr("common.last_7_days"),
                format_duration_short(avg_session_secs),
                session_hint,
            )
        };

    let week_bottles: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "bottle"
                && event.started_at >= week_start
                && event.started_at < week_end
                && event.amount_ml.is_some()
        })
        .collect();
    let (avg_bottle, bottle_hint, avg_bottle_volume_day, avg_bottle_volume_day_hint) = if week_bottles.is_empty() {
        (
            i18n::tr("domain.text_4"),
            i18n::tr("domain.no_bottle_feeds"),
            i18n::tr("domain.text_4"),
            i18n::tr("domain.no_bottle_feeds"),
        )
    } else {
        let total_ml: i64 = week_bottles.iter().filter_map(|event| event.amount_ml).sum();
        let avg = volume_ml_text((total_ml as f64 / week_bottles.len() as f64).round() as i64, metric);
        let hint = i18n::trn("domain.count_bottle_feed_total_total", week_bottles.len() as i64, )
        .replace("{total}", &volume_ml_text(total_ml, metric));
        let per_day = volume_ml_text((total_ml as f64 / days as f64).round() as i64, metric);
        (avg, hint, per_day, i18n::tr("common.last_7_days"))
    };

    let week_pumping: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "pumping"
                && event.started_at >= week_start
                && event.started_at < week_end
                && event.amount_ml.is_some()
        })
        .collect();
    let (avg_pumping, pumping_hint, avg_pumping_volume_day, avg_pumping_volume_day_hint) =
        if week_pumping.is_empty() {
            (
                i18n::tr("domain.text_4"),
                i18n::tr("domain.no_pumping_sessions"),
                i18n::tr("domain.text_4"),
                i18n::tr("domain.no_pumping_sessions"),
            )
        } else {
            let total_ml: i64 = week_pumping.iter().filter_map(|event| event.amount_ml).sum();
            let avg = volume_ml_text(
                (total_ml as f64 / week_pumping.len() as f64).round() as i64,
                metric,
            );
            let hint = i18n::trn("domain.count_pumping_session_total_total", week_pumping.len() as i64, )
            .replace("{total}", &volume_ml_text(total_ml, metric));
            let per_day = volume_ml_text((total_ml as f64 / days as f64).round() as i64, metric);
            (avg, hint, per_day, i18n::tr("common.last_7_days"))
        };

    let week_diapers: Vec<&Event> = events
        .iter()
        .filter(|event| {
            event.kind == "diaper" && event.started_at >= week_start && event.started_at < week_end
        })
        .collect();
    let diapers_week = week_diapers.len() as f64;
    let avg_diapers = diapers_week / days as f64;
    let week_diapers_wet = week_diapers
        .iter()
        .filter(|event| matches!(event.subtype.as_deref(), Some("wet") | Some("both")))
        .count();
    let week_diapers_dirty = week_diapers
        .iter()
        .filter(|event| matches!(event.subtype.as_deref(), Some("dirty") | Some("both")))
        .count();
    let mut week_diaper_times: Vec<i64> = week_diapers.iter().map(|event| event.started_at).collect();
    week_diaper_times.sort_unstable();
    let (avg_diaper_interval, avg_diaper_interval_hint) = if week_diaper_times.len() < 2 {
        (
            i18n::tr("domain.text_4"),
            i18n::tr("domain.need_2_diaper_changes_to_measure"),
        )
    } else {
        let gaps: Vec<i64> = week_diaper_times
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).max(0))
            .collect();
        let avg_gap = gaps.iter().sum::<i64>() / gaps.len() as i64;
        (
            format_duration_short(avg_gap),
            i18n::trn("domain.count_interval_across_diaper_changes_changes", gaps.len() as i64)
                .replace("{changes}", &week_diaper_times.len().to_string()),
        )
    };

    let total_logs = events
        .iter()
        .filter(|event| event.started_at >= week_start && event.started_at < week_end)
        .count();

    let completed_sleep_durations: Vec<i64> = events
        .iter()
        .filter(|event| {
            event.kind == "sleep"
                && event.started_at >= week_start
                && event.started_at < week_end
        })
        .filter_map(|event| event.ended_at.map(|end| (end - event.started_at).max(0)))
        .filter(|secs| *secs > 0)
        .collect();
    let (avg_sleep_session, avg_sleep_session_hint) = if completed_sleep_durations.is_empty() {
        (i18n::tr("domain.text_4"), i18n::tr("domain.no_completed_sleeps"))
    } else {
        let total: i64 = completed_sleep_durations.iter().sum();
        let avg = total / completed_sleep_durations.len() as i64;
        let hint = i18n::trn("domain.count_completed_sleep", completed_sleep_durations.len() as i64, );
        (format_duration_short(avg), hint)
    };
    let (longest_sleep, longest_sleep_hint) = if completed_sleep_durations.is_empty() {
        (i18n::tr("domain.text_4"), i18n::tr("domain.no_completed_sleeps"))
    } else {
        let longest = completed_sleep_durations.iter().copied().max().unwrap_or(0);
        (
            format_duration_short(longest),
            i18n::tr("domain.longest_stretch_in_last_7_days"),
        )
    };

    let mut cards = Vec::new();
    if tracking.sleep {
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_sleep_day"),
            value: format!("{avg_sleep_hours:.1}h"),
            hint: i18n::tr("common.last_7_days"),
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_sleep_session"),
            value: avg_sleep_session,
            hint: avg_sleep_session_hint,
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.longest_sleep"),
            value: longest_sleep,
            hint: longest_sleep_hint,
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_naps_day"),
            value: format!("{avg_naps:.1}"),
            hint: i18n::tr("domain.daytime_naps_only"),
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_wake_window"),
            value: avg_wake,
            hint: i18n::tr("domain.from_logged_sleeps"),
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.longest_wake_window"),
            value: longest_wake,
            hint: i18n::tr("domain.longest_gap_between_logged_sleeps"),
        });
    }
    if tracking.feeds {
        cards.push(InsightCard {
            label: i18n::tr("domain.feeds_day"),
            value: format!("{avg_feeds:.1}"),
            hint: i18n::tr("domain.nursing_bottles_last_7_days"),
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_feed_interval"),
            value: avg_feed_interval,
            hint: avg_feed_interval_hint,
        });
    }
    if tracking.nursing {
        cards.push(InsightCard {
            label: i18n::tr("domain.nursing_time_day"),
            value: avg_nursing_time_day,
            hint: avg_nursing_time_day_hint,
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_nursing_session"),
            value: avg_nursing_session,
            hint: avg_nursing_session_hint,
        });
    }
    if tracking.bottle {
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_bottle"),
            value: avg_bottle,
            hint: bottle_hint,
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.bottle_volume_day"),
            value: avg_bottle_volume_day,
            hint: avg_bottle_volume_day_hint,
        });
    }
    if tracking.pumping {
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_pumping"),
            value: avg_pumping,
            hint: pumping_hint,
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.pumping_volume_day"),
            value: avg_pumping_volume_day,
            hint: avg_pumping_volume_day_hint,
        });
    }
    if tracking.diaper {
        let diaper_hint = if week_diapers.is_empty() {
            i18n::tr("domain.no_diaper_changes")
        } else {
            i18n::trn("domain.count_change_wet_wet_dirty_dirty", week_diapers.len() as i64, )
            .replace("{wet}", &week_diapers_wet.to_string())
            .replace("{dirty}", &week_diapers_dirty.to_string())
        };
        cards.push(InsightCard {
            label: i18n::tr("domain.diapers_day"),
            value: format!("{avg_diapers:.1}"),
            hint: diaper_hint,
        });
        cards.push(InsightCard {
            label: i18n::tr("domain.avg_diaper_interval"),
            value: avg_diaper_interval,
            hint: avg_diaper_interval_hint,
        });
    }
    if tracking.solids {
        let solids_week = events
            .iter()
            .filter(|event| {
                event.kind == "solids"
                    && event.started_at >= week_start
                    && event.started_at < week_end
            })
            .count() as f64;
        cards.push(InsightCard {
            label: i18n::tr("domain.solids_day"),
            value: format!("{:.1}", solids_week / days as f64),
            hint: i18n::tr("domain.solid_meals_last_7_days"),
        });
    }
    if tracking.medicine {
        let meds_week = events
            .iter()
            .filter(|event| {
                event.kind == "medicine"
                    && event.started_at >= week_start
                    && event.started_at < week_end
            })
            .count() as f64;
        cards.push(InsightCard {
            label: i18n::tr("domain.medicine_day"),
            value: format!("{:.1}", meds_week / days as f64),
            hint: i18n::tr("domain.doses_logged_last_7_days"),
        });
    }
    if tracking.vaccination {
        let vacc_week = events
            .iter()
            .filter(|event| {
                event.kind == "vaccination"
                    && event.started_at >= week_start
                    && event.started_at < week_end
            })
            .count() as f64;
        cards.push(InsightCard {
            label: i18n::tr("domain.vaccinations_day"),
            value: format!("{:.1}", vacc_week / days as f64),
            hint: i18n::tr("domain.vaccinations_logged_last_7_days"),
        });
    }
    cards.push(InsightCard {
        label: i18n::tr("domain.logs_this_week"),
        value: total_logs.to_string(),
        hint: i18n::tr("domain.all_entries_last_7_days"),
    });
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sleep(id: i64, start: i64, end: Option<i64>) -> Event {
        Event {
            id,
            kind: "sleep".to_string(),
            started_at: start,
            ended_at: end,
            ..Default::default()
        }
    }

    #[test]
    fn decimal_formatting_uses_requested_precision() {
        // Regression: format string must compile and produce clean decimals (no double dots / noise).
        assert_eq!(input_volume_from_ml(100, false), "3.4");
        assert_eq!(input_volume_from_ml(30, true), "30");
        assert_eq!(input_weight_from_g(3200, false), "7.1");
        assert_eq!(input_weight_from_g(3200, true), "3.2");
        assert_eq!(input_length_from_mm(254, false), "10");
        assert_eq!(input_length_from_mm(255, true), "25.5");
        assert_eq!(input_temperature_from_c(37.0, false), "98.6");
        assert_eq!(input_temperature_from_c(37.0, true), "37");
    }

    #[test]
    fn time_ago_never_shows_zero_minutes() {
        assert_eq!(time_ago(1_000, 1_044), "just now");
        assert_eq!(time_ago(1_000, 1_045), "1m ago");
        assert_eq!(time_ago(1_000, 1_059), "1m ago");
        assert_eq!(time_ago(1_000, 1_060), "1m ago");
    }

    #[test]
    fn format_time_handles_noon_and_midnight() {
        let noon = parse_local_datetime("2026-12-17T12:30", 0).unwrap();
        let midnight = parse_local_datetime("2026-12-17T00:05", 0).unwrap();
        let one_pm = parse_local_datetime("2026-12-17T13:05", 0).unwrap();
        assert_eq!(format_time(noon, 0), "12:30 PM");
        assert_eq!(format_time(midnight, 0), "12:05 AM");
        assert_eq!(format_time(one_pm, 0), "1:05 PM");
    }

    #[test]
    fn when_label_shows_relative_time_for_today() {
        let now = parse_local_datetime("2026-12-17T10:00", 0).unwrap();
        let event = sleep(1, now - 5 * 60, Some(now));
        assert_eq!(when_label(&event, 0, now), "9:55 AM · 5m ago");
    }

    #[test]
    fn when_label_keeps_yesterday_without_relative_time() {
        let now = parse_local_datetime("2026-12-17T10:00", 0).unwrap();
        let event = sleep(1, now - 26 * 3600, Some(now - 25 * 3600));
        assert_eq!(when_label(&event, 0, now), "Yesterday 8:00 AM");
    }

    #[test]
    fn event_duration_seconds_uses_timestamps_and_minutes() {
        let timed = Event {
            id: 1,
            kind: "sleep".to_string(),
            started_at: 1_000,
            ended_at: Some(1_900),
            ..Default::default()
        };
        assert_eq!(event_duration_seconds(&timed), Some(900));

        let nursing = Event {
            id: 2,
            kind: "nursing".to_string(),
            started_at: 2_000,
            left_minutes: Some(7),
            right_minutes: Some(5),
            ..Default::default()
        };
        assert_eq!(event_duration_seconds(&nursing), Some(720));

        let pumping = Event {
            id: 3,
            kind: "pumping".to_string(),
            started_at: 3_000,
            duration_minutes: Some(15),
            ..Default::default()
        };
        assert_eq!(event_duration_seconds(&pumping), Some(900));

        let point = Event {
            id: 4,
            kind: "diaper".to_string(),
            started_at: 4_000,
            ..Default::default()
        };
        assert_eq!(event_duration_seconds(&point), None);
    }

    #[test]
    fn events_csv_includes_duration_and_age_columns() {
        let events = vec![Event {
            id: 1,
            kind: "sleep".to_string(),
            started_at: 0,
            ended_at: Some(3600),
            note: Some("nap".to_string()),
            created_by_name: "Alex".to_string(),
            ..Default::default()
        }];
        let csv = events_csv(&events, 0, true, Some("1969-12-18"));
        let mut lines = csv.lines();
        assert_eq!(
            lines.next().unwrap(),
            "Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC),Duration (seconds),Age at log"
        );
        let row = lines.next().unwrap();
        assert!(row.contains(",3600,"), "row should include duration: {row}");
        assert!(row.contains("2 wk old"), "row should include age: {row}");
        assert!(row.contains("nap"));
    }

    #[test]
    fn age_at_label_uses_event_local_date() {
        // Born 2026-01-01, milestone on 2026-01-15 local time => 14 days.
        let ts = parse_local_datetime("2026-01-15T10:00", 0).unwrap();
        assert_eq!(age_at_label("2026-01-01", ts, 0), "2 wk old");

        // Future relative to birth returns empty.
        let before = parse_local_datetime("2025-12-31T10:00", 0).unwrap();
        assert_eq!(age_at_label("2026-01-01", before, 0), "");

        // Invalid birth date returns empty.
        assert_eq!(age_at_label("nope", ts, 0), "");
    }

    #[test]
    fn event_view_includes_age_at_for_milestone() {
        let now = parse_local_datetime("2026-03-01T10:00", 0).unwrap();
        let event = Event {
            id: 7,
            kind: "milestone".to_string(),
            started_at: parse_local_datetime("2026-01-15T09:00", 0).unwrap(),
            label: Some("First smile".to_string()),
            ..Default::default()
        };
        let view = event_view(&event, 0, now, false, Some("2026-01-01"), None);
        assert_eq!(view.age_at, "2 wk old");
        assert_eq!(view.title, "Milestone");
        assert_eq!(view.summary, "First smile");

        let no_birth = event_view(&event, 0, now, false, None, None);
        assert_eq!(no_birth.age_at, "");
    }

    #[test]
    fn activity_event_includes_subtype_in_summary() {
        let now = parse_local_datetime("2026-03-01T10:00", 0).unwrap();
        let event = Event {
            id: 8,
            kind: "activity".to_string(),
            started_at: parse_local_datetime("2026-03-01T09:00", 0).unwrap(),
            label: Some("Tummy time".to_string()),
            subtype: Some("tummy_time".to_string()),
            ..Default::default()
        };
        let text = describe_event(&event, true, 0);
        assert_eq!(text.title, "Activity");
        assert_eq!(text.summary, "Tummy time · tummy_time");

        let view = event_view(&event, 0, now, true, None, None);
        assert_eq!(view.summary, "Tummy time · tummy_time");
    }

    #[test]
    fn local_datetime_round_trips_with_offset() {
        // UTC-5: JS getTimezoneOffset() is +300.
        let ts = parse_local_datetime("2026-12-17T09:30", 300).unwrap();
        assert_eq!(format_local_input(ts, 300), "2026-12-17T09:30");
        assert_eq!(format_time(ts, 300), "9:30 AM");
        // UTC+2: JS offset is -120.
        let ts = parse_local_datetime("2026-12-17T09:30", -120).unwrap();
        assert_eq!(format_local_input(ts, -120), "2026-12-17T09:30");
        assert_eq!(format_time(ts, -120), "9:30 AM");
    }

    #[test]
    fn day_bounds_handle_offsets() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let (start, end) = day_bounds(date, 300);
        assert_eq!(end - start, 86400);
        assert_eq!(format_local_input(start, 300), "2026-12-17T00:00");
        assert_eq!(format_local_input(end, 300), "2026-12-18T00:00");
    }

    #[test]
    fn day_bounds_with_start_shifts_window() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let (start, end) = day_bounds_with_start(date, 0, 4);
        assert_eq!(end - start, 86400);
        assert_eq!(format_local_input(start, 0), "2026-12-17T04:00");
        assert_eq!(format_local_input(end, 0), "2026-12-18T04:00");
        // A timestamp before the boundary belongs to the previous logical day.
        let early = parse_local_datetime("2026-12-18T02:00", 0).unwrap();
        assert_eq!(logical_local_date(early, 0, 4), date);
        let after = parse_local_datetime("2026-12-18T05:00", 0).unwrap();
        assert_eq!(logical_local_date(after, 0, 4), date + Duration::days(1));
        assert_eq!(day_window_label(4), "4:00 AM – 4:00 AM");
        assert_eq!(day_window_label(0), "");
    }

    #[test]
    fn day_night_split_keeps_clock_hours_with_shifted_boundary() {
        // Day window starts at 4:00 AM local; day/night still split at 06:00/19:00.
        let day_start = parse_local_datetime("2026-12-17T04:00", 0).unwrap();
        let events = vec![sleep(1, day_start + 3600, Some(day_start + 3 * 3600))];
        let now = day_start + 20 * 3600;
        let (day, night) = day_night_sleep_secs(&events, day_start, now, 4);
        assert_eq!(day, 3600);
        assert_eq!(night, 3600);
    }

    #[test]
    fn sweetspot_waits_after_a_completed_sleep() {
        let now = parse_local_datetime("2026-12-17T10:00", 0).unwrap();
        let last = sleep(1, now - 2 * 3600, Some(now - 3600));
        let view = sweetspot(150, &[last], None, now, 0);
        assert_eq!(view.status, "waiting");
        assert_eq!(view.headline, "In 1h 30m");
        assert!(view.subline.contains("Nap time near"));
    }

    #[test]
    fn sweetspot_opens_when_window_has_passed() {
        let now = parse_local_datetime("2026-12-17T15:00", 0).unwrap();
        let last = sleep(1, now - 4 * 3600, Some(now - 3 * 3600));
        let view = sweetspot(150, &[last], None, now, 0);
        assert_eq!(view.status, "open");
        assert_eq!(view.progress, 100);
    }

    #[test]
    fn sweetspot_shows_active_sleep() {
        let now = parse_local_datetime("2026-12-17T10:30", 0).unwrap();
        let active = sleep(1, now - 30 * 60, None);
        let view = sweetspot(150, &[active.clone()], Some(&active), now, 0);
        assert_eq!(view.status, "asleep");
        assert_eq!(view.headline, "Asleep for 30m");
    }

    #[test]
    fn sweetspot_needs_a_sleep() {
        let now = parse_local_datetime("2026-12-17T10:30", 0).unwrap();
        let view = sweetspot(150, &[], None, now, 0);
        assert_eq!(view.status, "none");
        assert!(view.subline.contains("Log a sleep"));
    }

    #[test]
    fn sweetspot_uses_custom_wake_window_override() {
        let now = parse_local_datetime("2026-12-17T10:00", 0).unwrap();
        let last = sleep(1, now - 2 * 3600, Some(now - 3600));
        // At 150 days the age default is 150m; this child's override is 90m.
        let view = sweetspot_with_window(150, &[last.clone()], None, now, 0, Some(90));
        assert_eq!(view.status, "waiting");
        assert_eq!(view.headline, "In 30 min");
        assert_eq!(view.typical_window, "1h 30m");
        assert_eq!(view.window_label, "Custom wake window");
        assert!(view.detail.contains("custom wake window"));

        // Without an override the age-based default stays unchanged.
        let default = sweetspot_with_window(150, &[last], None, now, 0, None);
        assert_eq!(default.headline, "In 1h 30m");
        assert_eq!(default.window_label, "Typical wake window");
        assert!(default.detail.contains("age only"));
    }

    #[test]
    fn sleep_plan_validation_accepts_and_rejects_bounds() {
        let plan = parse_sleep_plan("12", "10.5", "120").unwrap();
        assert_eq!(plan.day_goal_minutes, Some(720));
        assert_eq!(plan.night_goal_minutes, Some(630));
        assert_eq!(plan.wake_window_override_minutes, Some(120));
        assert_eq!(parse_sleep_plan("", "  ", "").unwrap(), SleepPlan::default());
        assert!(parse_sleep_plan("0", "", "").is_err());
        assert!(parse_sleep_plan("25", "", "").is_err());
        assert!(parse_sleep_plan("abc", "", "").is_err());
        assert!(parse_sleep_plan("", "24", "").is_ok());
        assert!(parse_sleep_plan("", "", "10").is_err());
        assert!(parse_sleep_plan("", "", "721").is_err());
        assert!(parse_sleep_plan("", "", "150.5").is_err());
    }

    #[test]
    fn avatar_data_url_validation_limits_format_and_size() {
        assert_eq!(validate_avatar_data_url("  ").unwrap(), None);
        let ok = format!("data:image/jpeg;base64,{}", "A".repeat(16));
        assert_eq!(validate_avatar_data_url(&ok).unwrap(), Some(ok.clone()));
        assert!(validate_avatar_data_url("data:image/svg+xml;base64,AAAA").is_err());
        assert!(validate_avatar_data_url("data:image/png;base64,not valid!").is_err());
        let huge = format!("data:image/png;base64,{}", "A".repeat(MAX_AVATAR_BYTES * 2));
        assert!(validate_avatar_data_url(&huge).is_err());
    }

    #[test]
    fn sleep_plan_form_shows_default_and_custom_state() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let mut child = Child {
            id: 1,
            family_id: 1,
            name: "Berry".to_string(),
            birth_date: "2026-12-01".to_string(),
            sleep_goal_day_minutes: None,
            sleep_goal_night_minutes: None,
            wake_window_override_minutes: None,
            sex: None,
            avatar_data_url: None,
            feed_interval_minutes: None,
            feed_goal_ml: None,
            medicine_interval_minutes: None,
        };
        let default = sleep_plan_form(&child, today);
        assert_eq!(default.status_label, "Using age-based default");
        assert!(default.day_goal_hours.is_empty());
        assert!(default.wake_window_minutes.is_empty());
        assert_eq!(default.default_wake_window, "45m");

        child.sleep_goal_day_minutes = Some(720);
        child.sleep_goal_night_minutes = Some(600);
        child.wake_window_override_minutes = Some(120);
        let custom = sleep_plan_form(&child, today);
        assert_eq!(custom.status_label, "Custom sleep plan");
        assert_eq!(custom.day_goal_hours, "12");
        assert_eq!(custom.night_goal_hours, "10");
        assert_eq!(custom.wake_window_minutes, "120");
        assert_eq!(
            custom.summary,
            "Custom: day goal 12h · night goal 10h · wake window 2h."
        );
    }

    #[test]
    fn day_night_split_and_goal_line() {
        let day_start = parse_local_datetime("2026-12-17T00:00", 0).unwrap();
        let at = |hour: u32| {
            parse_local_datetime(&format!("2026-12-17T{hour:02}:00"), 0).unwrap()
        };
        let events = vec![
            sleep(1, day_start + 3600, Some(at(6))),
            sleep(2, at(9), Some(at(11))),
            sleep(3, at(20), Some(at(22))),
        ];
        let (day, night) = day_night_sleep_secs(&events, day_start, at(23), 0);
        assert_eq!(day, 7200);
        assert_eq!(night, 5 * 3600 + 7200);

        let mut child = Child {
            id: 1,
            family_id: 1,
            name: "Berry".to_string(),
            birth_date: "2026-12-01".to_string(),
            sleep_goal_day_minutes: Some(180),
            sleep_goal_night_minutes: Some(600),
            wake_window_override_minutes: None,
            sex: None,
            avatar_data_url: None,
            feed_interval_minutes: None,
            feed_goal_ml: None,
            medicine_interval_minutes: None,
        };
        assert_eq!(
            sleep_goal_line(&child, day, night).as_deref(),
            Some("Day sleep 2h of 3h goal · Night sleep 7h of 10h goal")
        );
        child.sleep_goal_day_minutes = None;
        child.sleep_goal_night_minutes = None;
        assert_eq!(sleep_goal_line(&child, day, night), None);
    }

    #[test]
    fn sleep_goal_targets_line_formats_configured_goals() {
        let mut child = Child {
            id: 1,
            family_id: 1,
            name: "Berry".to_string(),
            birth_date: "2026-12-01".to_string(),
            sleep_goal_day_minutes: Some(720),
            sleep_goal_night_minutes: Some(600),
            wake_window_override_minutes: None,
            sex: None,
            avatar_data_url: None,
            feed_interval_minutes: None,
            feed_goal_ml: None,
            medicine_interval_minutes: None,
        };
        assert_eq!(
            sleep_goal_targets_line(&child).as_deref(),
            Some("day 12h, night 10h")
        );
        child.sleep_goal_night_minutes = None;
        assert_eq!(sleep_goal_targets_line(&child).as_deref(), Some("day 12h"));
        child.sleep_goal_day_minutes = None;
        child.sleep_goal_night_minutes = Some(630);
        assert_eq!(
            sleep_goal_targets_line(&child).as_deref(),
            Some("night 10h 30m")
        );
        child.sleep_goal_night_minutes = None;
        assert_eq!(sleep_goal_targets_line(&child), None);
    }

    #[test]
    fn feed_goal_helpers_format_parse_and_describe_progress() {
        assert_eq!(parse_feed_goal_input("", false), Ok(None));
        assert_eq!(parse_feed_goal_input("20", false), Ok(Some(591)));
        assert_eq!(parse_feed_goal_input("120", true), Ok(Some(120)));
        assert!(parse_feed_goal_input("0", false).is_err());
        assert!(parse_feed_goal_input("abc", false).is_err());
        assert_eq!(feed_goal_input(Some(591), false), "20");
        assert_eq!(feed_goal_input(Some(120), true), "120");
        assert_eq!(feed_goal_label(Some(591), false), "Daily bottle goal: 20 oz");
        assert_eq!(feed_goal_label(None, false), "No daily bottle goal set");

        let child = Child {
            id: 1,
            family_id: 1,
            name: "Berry".to_string(),
            birth_date: "2026-12-01".to_string(),
            sleep_goal_day_minutes: None,
            sleep_goal_night_minutes: None,
            wake_window_override_minutes: None,
            sex: None,
            avatar_data_url: None,
            feed_interval_minutes: None,
            feed_goal_ml: Some(591),
            medicine_interval_minutes: None,
        };
        assert_eq!(
            feed_goal_line(&child, 118, false).as_deref(),
            Some("4 oz / 20 oz today")
        );
        let no_goal = Child {
            feed_goal_ml: None,
            medicine_interval_minutes: None,
            ..child
        };
        assert_eq!(feed_goal_line(&no_goal, 118, false), None);
    }

    #[test]
    fn units_convert_between_systems() {
        assert_eq!(input_volume_to_ml(4.0, false), 118);
        assert_eq!(volume_ml_text(118, false), "4 oz");
        assert_eq!(volume_ml_text(120, true), "120 ml");
        assert_eq!(weight_text(6350, true), "6.35 kg");
        assert!(temperature_text(37.0, false).starts_with("98.6"));
    }

    #[test]
    fn tracking_flags_reflect_chosen_kinds() {
        let flags = TrackingFlags::from_kinds(&[
            "nursing".to_string(),
            "bottle".to_string(),
            "diaper".to_string(),
        ]);
        assert!(flags.nursing && flags.bottle && flags.diaper);
        assert!(!flags.sleep && !flags.pumping);
        assert!(flags.feeds && flags.any && !flags.other);
        assert!(flags.contains("activity"));
        assert!(!flags.contains("sleep"));
        assert!(!TrackingFlags::default().any);
    }

    #[test]
    fn tracking_filters_events_to_chosen_kinds() {
        let flags = TrackingFlags::from_kinds(&["bottle".to_string()]);
        let events = vec![
            sleep(1, 100, Some(200)),
            Event {
                id: 2,
                kind: "bottle".to_string(),
                started_at: 150,
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "activity".to_string(),
                started_at: 160,
                ..Default::default()
            },
        ];
        let kept = filter_tracked_events(&events, &flags);
        assert_eq!(
            kept.iter().map(|event| event.id).collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[test]
    fn timeline_only_includes_tracked_lanes() {
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let (start, end) = day_bounds(date, 0);
        let events = vec![sleep(1, start + 3600, Some(start + 7200))];
        let flags = TrackingFlags::from_kinds(&["bottle".to_string()]);
        let lanes = build_timeline(&events, start, end, now, false, 0, &flags);
        assert!(lanes.iter().all(|lane| lane.name != "Sleep"));
        let flags = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let lanes = build_timeline(&events, start, end, now, false, 0, &flags);
        assert_eq!(lanes.len(), 1);
        assert_eq!(lanes[0].name, "Sleep");
    }

    #[test]
    fn insight_cards_skip_untracked_kinds() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let flags = TrackingFlags::from_kinds(&["diaper".to_string()]);
        let cards = build_insight_cards(&[], today, 0, now, false, &flags, 0);
        let labels: Vec<&str> = cards.iter().map(|card| card.label.as_str()).collect();
        assert_eq!(labels, vec!["Diapers / day", "Avg diaper interval", "Logs this week"]);
    }

    #[test]
    fn insight_cards_show_diaper_breakdown() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let (start, _) = day_bounds(today, 0);
        let events = vec![
            Event { id: 1, kind: "diaper".to_string(), started_at: start + 3600, subtype: Some("wet".to_string()), ..Default::default() },
            Event { id: 2, kind: "diaper".to_string(), started_at: start + 7200, subtype: Some("dirty".to_string()), ..Default::default() },
            Event { id: 3, kind: "diaper".to_string(), started_at: start + 10800, subtype: Some("both".to_string()), ..Default::default() },
        ];
        let flags = TrackingFlags::from_kinds(&["diaper".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let diaper = cards.iter().find(|card| card.label == "Diapers / day").unwrap();
        assert_eq!(diaper.hint, "3 changes · 2 wet · 2 dirty");
    }

    #[test]
    fn insight_cards_show_avg_diaper_interval() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let (start, _) = day_bounds(today, 0);
        // 3 changes, 2h apart => avg interval 2h
        let events = vec![
            Event { id: 1, kind: "diaper".to_string(), started_at: start + 3600, subtype: Some("wet".to_string()), ..Default::default() },
            Event { id: 2, kind: "diaper".to_string(), started_at: start + 3600 + 2 * 3600, subtype: Some("dirty".to_string()), ..Default::default() },
            Event { id: 3, kind: "diaper".to_string(), started_at: start + 3600 + 4 * 3600, subtype: Some("wet".to_string()), ..Default::default() },
        ];
        let flags = TrackingFlags::from_kinds(&["diaper".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let interval = cards.iter().find(|card| card.label == "Avg diaper interval").unwrap();
        assert_eq!(interval.value, "2h");
        assert_eq!(interval.hint, "2 intervals across 3 diaper changes");
    }

    #[test]
    fn insight_cards_avg_diaper_interval_needs_two_changes() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let (start, _) = day_bounds(today, 0);
        let events = vec![
            Event { id: 1, kind: "diaper".to_string(), started_at: start + 3600, subtype: Some("wet".to_string()), ..Default::default() },
        ];
        let flags = TrackingFlags::from_kinds(&["diaper".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let interval = cards.iter().find(|card| card.label == "Avg diaper interval").unwrap();
        assert_eq!(interval.value, "—");
        assert_eq!(interval.hint, "Need 2+ diaper changes to measure");
    }

    #[test]
    fn insight_cards_show_nursing_time_and_avg_session() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let (start, _) = day_bounds(today, 0);
        let events = vec![
            Event { id: 1, kind: "nursing".to_string(), started_at: start + 3600, left_minutes: Some(10), right_minutes: Some(5), ..Default::default() },
            Event { id: 2, kind: "nursing".to_string(), started_at: start + 7200, left_minutes: Some(15), right_minutes: Some(0), ..Default::default() },
        ];
        let flags = TrackingFlags::from_kinds(&["nursing".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let per_day = cards.iter().find(|card| card.label == "Nursing / day").unwrap();
        // 30 min total over 7 days = 4.285.. min/day => 4m
        assert_eq!(per_day.value, "4m");
        assert_eq!(per_day.hint, "Last 7 days");
        let avg_session = cards.iter().find(|card| card.label == "Avg nursing session").unwrap();
        // 30 min / 2 sessions = 15m
        assert_eq!(avg_session.value, "15m");
        assert_eq!(avg_session.hint, "2 nursing sessions · 30 min total");
    }

    #[test]
    fn insight_cards_nursing_needs_sessions() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let flags = TrackingFlags::from_kinds(&["nursing".to_string()]);
        let cards = build_insight_cards(&[], today, 0, now, false, &flags, 0);
        let per_day = cards.iter().find(|card| card.label == "Nursing / day").unwrap();
        assert_eq!(per_day.value, "—");
        assert_eq!(per_day.hint, "No nursing sessions");
        let avg_session = cards.iter().find(|card| card.label == "Avg nursing session").unwrap();
        assert_eq!(avg_session.value, "—");
        assert_eq!(avg_session.hint, "No nursing sessions");
    }

    #[test]
    fn insight_cards_include_sleep_that_started_before_week_but_overlaps() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let week_start = day_bounds(today - Duration::days(6), 0).0; // 2026-12-11 00:00Z
        // Started 4 days before the week window and ended 2 hours into the first week day.
        let events = vec![sleep(1, week_start - 4 * 86400, Some(week_start + 2 * 3600))];
        let flags = TrackingFlags::from_kinds(&[
            "sleep".to_string(),
            "nursing".to_string(),
            "bottle".to_string(),
            "diaper".to_string(),
            "pumping".to_string(),
            "solids".to_string(),
            "growth".to_string(),
            "medicine".to_string(),
            "temperature".to_string(),
            "milestone".to_string(),
        ]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let sleep_card = cards.iter().find(|card| card.label == "Avg sleep / day").unwrap();
        // 2 hours overlapped into the 7-day window => 2/7 = 0.2857h/day
        assert_eq!(sleep_card.value, "0.3h");
    }

    #[test]
    fn insight_cards_include_longest_sleep_stretch() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let day = |d: u32, h: u32, m: u32| {
            parse_local_datetime(&format!("2026-12-{d:02}T{h:02}:{m:02}"), 0).unwrap()
        };
        let events = vec![
            sleep(1, day(15, 13, 0), Some(day(15, 14, 30))), // 1h 30m nap
            sleep(2, day(16, 1, 0), Some(day(16, 6, 15))),   // 5h 15m longest stretch
            sleep(3, day(17, 9, 0), Some(day(17, 10, 0))),   // 1h
            // Outside the 7-day window - should not count.
            sleep(4, day(9, 1, 0), Some(day(9, 9, 0))),
        ];
        let flags = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let longest = cards
            .iter()
            .find(|card| card.label == "Longest sleep")
            .expect("longest sleep card");
        assert_eq!(longest.value, "5h 15m");
        assert_eq!(longest.hint, "Longest stretch in last 7 days");
    }

    #[test]
    fn insight_cards_include_longest_wake_window() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let day = |d: u32, h: u32, m: u32| {
            parse_local_datetime(&format!("2026-12-{d:02}T{h:02}:{m:02}"), 0).unwrap()
        };
        let events = vec![
            // Sleep ends 07:00, next starts 09:30 => 2h 30m wake window
            sleep(1, day(16, 6, 0), Some(day(16, 7, 0))),
            sleep(2, day(16, 9, 30), Some(day(16, 10, 0))),
            // Sleep ends 10:00, next starts 13:15 => 3h 15m (longest)
            sleep(3, day(16, 13, 15), Some(day(16, 14, 0))),
        ];
        let flags = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let longest = cards
            .iter()
            .find(|card| card.label == "Longest wake window")
            .expect("longest wake window card");
        assert_eq!(longest.value, "3h 15m");
        assert_eq!(longest.hint, "Longest gap between logged sleeps");
    }

    #[test]
    fn insight_cards_include_average_pumping_amount() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let day = |d: u32| parse_local_datetime(&format!("2026-12-{d:02}T09:00"), 0).unwrap();
        let events = vec![
            Event {
                id: 1,
                kind: "pumping".to_string(),
                started_at: day(15),
                amount_ml: Some(120),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "pumping".to_string(),
                started_at: day(16),
                amount_ml: Some(90),
                ..Default::default()
            },
            // No amount logged: should not affect the average.
            Event {
                id: 3,
                kind: "pumping".to_string(),
                started_at: day(17),
                amount_ml: None,
                ..Default::default()
            },
        ];
        let flags = TrackingFlags::from_kinds(&["pumping".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, true, &flags, 0);
        let pumping = cards
            .iter()
            .find(|card| card.label == "Avg pumping")
            .expect("pumping card");
        assert_eq!(pumping.value, "105 ml");
        assert_eq!(pumping.hint, "2 pumping sessions · 210 ml total");
    }

    #[test]
    fn insight_cards_include_bottle_volume_per_day() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let day = |d: u32| parse_local_datetime(&format!("2026-12-{d:02}T09:00"), 0).unwrap();
        let events = vec![
            Event { id: 1, kind: "bottle".to_string(), started_at: day(17), amount_ml: Some(120), ..Default::default() },
            Event { id: 2, kind: "bottle".to_string(), started_at: day(16), amount_ml: Some(90), ..Default::default() },
            // No amount logged: should not affect totals.
            Event { id: 3, kind: "bottle".to_string(), started_at: day(15), amount_ml: None, ..Default::default() },
        ];
        let flags = TrackingFlags::from_kinds(&["bottle".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, true, &flags, 0);
        let per_day = cards
            .iter()
            .find(|card| card.label == "Bottle volume / day")
            .expect("bottle volume per day card");
        assert_eq!(per_day.value, "30 ml"); // (120+90)/7 = 30 ml/day
        assert_eq!(per_day.hint, "Last 7 days");
        let avg = cards.iter().find(|card| card.label == "Avg bottle").expect("avg bottle");
        assert_eq!(avg.value, "105 ml");
    }

    #[test]
    fn insight_cards_include_feeds_per_day() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let day = |d: u32, h: u32| {
            parse_local_datetime(&format!("2026-12-{d:02}T{h:02}:00"), 0).unwrap()
        };
        let events = vec![
            Event { id: 1, kind: "nursing".to_string(), started_at: day(17, 8), ended_at: Some(day(17, 8) + 600), ..Default::default() },
            Event { id: 2, kind: "bottle".to_string(), started_at: day(17, 12), amount_ml: Some(120), ..Default::default() },
            Event { id: 3, kind: "nursing".to_string(), started_at: day(16, 9), ended_at: Some(day(16, 9) + 600), ..Default::default() },
            // Outside the 7-day window (8 days ago) - should not count.
            Event { id: 4, kind: "bottle".to_string(), started_at: day(9, 9), amount_ml: Some(60), ..Default::default() },
            // Solids are not counted as feeds.
            Event { id: 5, kind: "solids".to_string(), started_at: day(17, 13), ..Default::default() },
        ];
        let flags = TrackingFlags::from_kinds(&["nursing".to_string(), "bottle".to_string(), "solids".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let feeds = cards.iter().find(|card| card.label == "Feeds / day").expect("feeds card");
        assert_eq!(feeds.value, "0.4"); // 3 feeds / 7 days
        assert_eq!(feeds.hint, "Nursing + bottles, last 7 days");
    }

    #[test]
    fn insight_cards_include_average_sleep_session() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let day = |d: u32, h: u32, m: u32| {
            parse_local_datetime(&format!("2026-12-{d:02}T{h:02}:{m:02}"), 0).unwrap()
        };
        let events = vec![
            // Completed sleeps in the week: 45m and 75m => avg 1h.
            sleep(1, day(16, 9, 0), Some(day(16, 9, 45))),
            sleep(2, day(17, 8, 0), Some(day(17, 9, 15))),
            // In-progress sleep should not count as a completed session.
            sleep(3, day(17, 11, 0), None),
            // Outside the 7-day window (started 8 days ago).
            sleep(4, day(9, 9, 0), Some(day(9, 10, 0))),
        ];
        let flags = TrackingFlags::from_kinds(&["sleep".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let avg = cards
            .iter()
            .find(|card| card.label == "Avg sleep session")
            .expect("avg sleep session card");
        assert_eq!(avg.value, "1h");
        assert_eq!(avg.hint, "2 completed sleeps");
    }

    #[test]
    fn insight_cards_include_solids_and_medicine_per_day() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let now = parse_local_datetime("2026-12-17T12:00", 0).unwrap();
        let day = |d: u32, h: u32| {
            parse_local_datetime(&format!("2026-12-{d:02}T{h:02}:00"), 0).unwrap()
        };
        let events = vec![
            Event { id: 1, kind: "solids".to_string(), started_at: day(17, 8), label: Some("Banana".to_string()), ..Default::default() },
            Event { id: 2, kind: "solids".to_string(), started_at: day(16, 12), label: Some("Oats".to_string()), ..Default::default() },
            Event { id: 3, kind: "medicine".to_string(), started_at: day(17, 9), label: Some("Vitamin D".to_string()), ..Default::default() },
            // Outside the 7-day window.
            Event { id: 4, kind: "solids".to_string(), started_at: day(9, 9), ..Default::default() },
        ];
        let flags = TrackingFlags::from_kinds(&["solids".to_string(), "medicine".to_string()]);
        let cards = build_insight_cards(&events, today, 0, now, false, &flags, 0);
        let solids = cards.iter().find(|card| card.label == "Solids / day").expect("solids card");
        assert_eq!(solids.value, "0.3"); // 2 / 7
        assert_eq!(solids.hint, "Solid meals, last 7 days");
        let meds = cards.iter().find(|card| card.label == "Medicine / day").expect("medicine card");
        assert_eq!(meds.value, "0.1"); // 1 / 7
        assert_eq!(meds.hint, "Doses logged, last 7 days");
    }

    #[test]
    fn csv_export_escapes_fields_and_includes_utc_times() {
        let event = Event {
            id: 1,
            kind: "bottle".to_string(),
            started_at: parse_local_datetime("2026-12-17T09:30", 300).unwrap(),
            amount_ml: Some(120),
            note: Some("drank \"all\", then burped\nwell".to_string()),
            created_by_name: "Sam".to_string(),
            ..Default::default()
        };
        let csv = events_csv(&[event], 300, true, None);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC),Duration (seconds),Age at log"
        );
        assert!(lines[1].starts_with("2026-12-17,9:30 AM,bottle,Bottle,120 ml,"));
        // The quoted note keeps its comma, doubled quotes and newline.
        assert_eq!(
            csv,
            "Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC),Duration (seconds),Age at log\n\
             2026-12-17,9:30 AM,bottle,Bottle,120 ml,\"drank \"\"all\"\", then burped\nwell\",Sam,2026-12-17T14:30:00Z,,,\n"
        );
    }

    #[test]
    fn csv_export_has_only_a_header_with_no_events() {
        let csv = events_csv(&[], 0, false, None);
        assert_eq!(
            csv,
            "Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC),Duration (seconds),Age at log\n"
        );
    }

    #[test]
    fn growth_summary_tracks_latest_measurement_and_change() {
        let day = |d: u32| parse_local_datetime(&format!("2026-12-{d:02}T09:00"), 0).unwrap();
        let events = vec![
            Event {
                id: 2,
                kind: "growth".to_string(),
                started_at: day(20),
                weight_g: Some(6500),
                height_mm: Some(640),
                ..Default::default()
            },
            Event {
                id: 1,
                kind: "growth".to_string(),
                started_at: day(10),
                weight_g: Some(6000),
                ..Default::default()
            },
        ];
        let summary = growth_summary(&events, true, 0);
        assert_eq!(summary.metrics.len(), 2);
        assert_eq!(summary.metrics[0].label, "Weight");
        assert_eq!(summary.metrics[0].value, "6.50 kg");
        assert_eq!(summary.metrics[0].change, "+0.50 kg since Dec 10");
        assert_eq!(summary.metrics[1].label, "Height");
        assert_eq!(summary.metrics[1].change, "First measurement");

        let imperial = growth_summary(&events, false, 0);
        assert_eq!(imperial.metrics[0].value, "14.3 lb");
        assert_eq!(imperial.metrics[0].change, "+1.1 lb since Dec 10");

        let unchanged = vec![
            Event {
                id: 4,
                kind: "growth".to_string(),
                started_at: day(21),
                weight_g: Some(6500),
                ..Default::default()
            },
            events[0].clone(),
        ];
        assert_eq!(
            growth_summary(&unchanged, true, 0).metrics[0].change,
            "No change since Dec 20"
        );
        assert!(growth_summary(&[], true, 0).metrics.is_empty());
    }

    #[test]
    fn growth_charts_scale_points_by_date_and_value() {
        let day = |d: u32| parse_local_datetime(&format!("2026-12-{d:02}T09:00"), 0).unwrap();
        let events = vec![
            Event {
                id: 3,
                kind: "growth".to_string(),
                started_at: day(30),
                weight_g: Some(7000),
                ..Default::default()
            },
            Event {
                id: 1,
                kind: "growth".to_string(),
                started_at: day(10),
                weight_g: Some(6000),
                height_mm: Some(640),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "growth".to_string(),
                started_at: day(20),
                weight_g: Some(6500),
                ..Default::default()
            },
        ];
        let summary = growth_summary(&events, true, 0);
        assert_eq!(summary.charts.len(), 2);
        let weight = &summary.charts[0];
        assert_eq!(weight.kind, "weight");
        assert_eq!(weight.label, "Weight");
        assert_eq!(weight.count, 3);
        assert_eq!(weight.latest, "7.00 kg");
        assert_eq!(weight.first_date, "Dec 10");
        assert_eq!(weight.last_date, "Dec 30");
        // Oldest first, dates left to right, larger weight higher up.
        assert_eq!(weight.points[0].date_label, "Dec 10, 2026");
        assert_eq!(weight.points[0].value, "6.00 kg");
        assert_eq!(weight.points[0].tooltip, "Dec 10, 2026 · 6.00 kg");
        assert!(weight.points[0].cx < weight.points[1].cx);
        assert!(weight.points[1].cx < weight.points[2].cx);
        assert!(weight.points[0].cy > weight.points[1].cy);
        assert!(weight.points[1].cy > weight.points[2].cy);
        assert_eq!(weight.polyline.split(' ').count(), 3);
        // A single measurement has a point but no line.
        let height = &summary.charts[1];
        assert_eq!(height.kind, "height");
        assert_eq!(height.count, 1);
        assert!(height.polyline.is_empty());
        assert_eq!(height.points[0].cx, 160.0);

        let imperial = growth_summary(&events, false, 0);
        assert_eq!(imperial.charts[0].latest, "15.4 lb");
        assert_eq!(
            imperial.charts[0].points[0].tooltip,
            "Dec 10, 2026 · 13.2 lb"
        );
        assert!(growth_summary(&[], true, 0).charts.is_empty());
    }

    #[test]
    fn growth_percentiles_show_for_babies_with_sex_and_follow_units() {
        let day = |days: i64| 1_787_000_000 + days * 86_400;
        let events = vec![
            Event {
                id: 2,
                kind: "growth".to_string(),
                started_at: day(120),
                weight_g: Some(6500),
                height_mm: Some(640),
                ..Default::default()
            },
            Event {
                id: 1,
                kind: "growth".to_string(),
                started_at: day(10),
                weight_g: Some(3600),
                height_mm: Some(520),
                ..Default::default()
            },
        ];
        let with_sex = growth_summary_for_child(&events, true, 0, "2026-12-01", Some("male"));
        assert!(with_sex.percentile_note.as_deref().unwrap().contains("WHO"));
        let weight = &with_sex.charts[0];
        assert_eq!(weight.percentile_lines.len(), 3);
        assert_eq!(weight.percentile_lines[0].label, "5th");
        assert!(weight.percentile_lines[0].polyline.split(' ').count() == 25);
        assert_eq!(weight.first_date, "Birth");
        assert_eq!(weight.last_date, "24 mo");
        // Points are placed by age: the older event sits further right.
        assert!(weight.points[0].cx < weight.points[1].cx);
        assert!(weight.points[0].cy > weight.points[1].cy);

        let imperial = growth_summary_for_child(&events, false, 0, "2026-12-01", Some("male"));
        assert_eq!(imperial.charts[0].percentile_lines.len(), 3);
        assert_eq!(imperial.charts[0].points[0].value, "7.9 lb");

        let no_sex = growth_summary_for_child(&events, true, 0, "2026-12-01", None);
        assert!(no_sex.charts[0].percentile_lines.is_empty());
        assert!(no_sex
            .percentile_note
            .as_deref()
            .unwrap()
            .contains("Set the child's sex"));

        // Measurements older than 24 months fall back to the date chart.
        let older = vec![Event {
            id: 3,
            kind: "growth".to_string(),
            started_at: day(1000),
            weight_g: Some(12000),
            ..Default::default()
        }];
        let fallback = growth_summary_for_child(&older, true, 0, "2026-12-01", Some("female"));
        assert!(fallback.charts[0].percentile_lines.is_empty());
        assert!(fallback
            .percentile_note
            .as_deref()
            .unwrap()
            .contains("24 months"));
    }

    #[test]
    fn child_sex_validation_accepts_blank_male_and_female() {
        assert_eq!(parse_child_sex("").unwrap(), None);
        assert_eq!(parse_child_sex("Female").unwrap(), Some("female"));
        assert_eq!(parse_child_sex(" male ").unwrap(), Some("male"));
        assert!(parse_child_sex("unknown").is_err());
    }

    #[test]
    fn age_label_covers_stages() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        assert_eq!(age_label("2026-12-17", today), "Born today");
        assert_eq!(age_label("2026-12-10", today), "7 days old");
        assert_eq!(age_label("2026-12-03", today), "2 wk old");
        assert_eq!(age_label("2026-08-17", today), "4 mo old");
        assert!(age_label("2024-12-17", today).contains("2 yr"));
    }

    #[test]
    fn today_summary_sleep_hint_counts_sleep_logs() {
        let day_start = 1_700_000_000;
        let day_end = day_start + 86_400;
        let now = day_end;
        let events = vec![
            Event {
                id: 1,
                kind: "sleep".to_string(),
                started_at: day_start + 3600,
                ended_at: Some(day_start + 7200),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "sleep".to_string(),
                started_at: day_start + 10_800,
                ended_at: Some(day_start + 12_600),
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "bottle".to_string(),
                started_at: day_start + 4000,
                amount_ml: Some(120),
                ..Default::default()
            },
        ];
        let summary = today_summary(&events, day_start, day_end, now, true);
        assert_eq!(summary.sleep, "1h 30m");
        assert!(summary.sleep_hint.starts_with("2 sleeps"));
        assert!(summary.sleep_hint.contains("longest 1h"));
        assert!(summary.sleep_hint.contains("last "));

        let one = today_summary(&events[..1], day_start, day_end, now, true);
        assert!(one.sleep_hint.starts_with("1 sleep"));
        assert!(one.sleep_hint.contains("longest 1h"));
        assert!(one.sleep_hint.contains("last "));

        let none = today_summary(&[], day_start, day_end, now, true);
        assert_eq!(none.sleep, "0m");
        assert_eq!(none.sleep_hint, "no sleeps yet");
    }

    #[test]
    fn today_summary_sleep_hint_ignores_active_sleep_for_last_wake() {
        let day_start = 1_700_000_000;
        let day_end = day_start + 86_400;
        let now = day_start + 20_000;
        let events = vec![
            Event {
                id: 1,
                kind: "sleep".to_string(),
                started_at: day_start + 3_600,
                ended_at: Some(day_start + 7_200), // ended 3h 33m before now
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "sleep".to_string(),
                started_at: day_start + 18_000,
                ended_at: None, // active sleep
                ..Default::default()
            },
        ];

        let summary = today_summary(&events, day_start, day_end, now, true);
        assert!(summary.sleep_hint.starts_with("2 sleeps"));
        assert!(summary.sleep_hint.contains("last 3h 33m ago"));
        assert!(!summary.sleep_hint.contains("just now"));

        // Only an active sleep: no completed wake to report.
        let only_active = today_summary(&events[1..], day_start, day_end, now, true);
        assert!(only_active.sleep_hint.starts_with("1 sleep"));
        assert!(!only_active.sleep_hint.contains("last "));
    }

    #[test]
    fn longest_sleep_secs_in_range_picks_longest_overlap() {
        let day_start = 1_700_000_000;
        let day_end = day_start + 86_400;
        let now = day_end;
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
                ended_at: Some(day_start + 16_200), // 1h 30m
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "sleep".to_string(),
                // crosses day end: only 30m counts in range
                started_at: day_end - 1800,
                ended_at: Some(day_end + 1800),
                ..Default::default()
            },
        ];
        assert_eq!(longest_sleep_secs_in_range(&events, day_start, day_end, now), 5400);
        assert_eq!(longest_sleep_secs_in_range(&[], day_start, day_end, now), 0);
    }

    #[test]
    fn today_summary_text_includes_tracked_categories() {
        let summary = TodaySummary {
            sleep: "2h 30m".to_string(),
            sleep_hint: "2 naps".to_string(),
            feeds: "3".to_string(),
            feeds_hint: "120 ml total".to_string(),
            diapers: "2".to_string(),
            diapers_hint: "1 wet, 1 dirty".to_string(),
            pumping: "60 ml".to_string(),
            pumping_hint: "1 session".to_string(),
            solids: "2".to_string(),
            solids_hint: "2 meals".to_string(),
            medicines: "1".to_string(),
            medicines_hint: "1 dose".to_string(),
            vaccinations: "0".to_string(),
            vaccinations_hint: "no vaccinations yet".to_string(),
            temperature: "98.6°F".to_string(),
            temperature_hint: "1 reading · last 1h ago".to_string(),
        };
        let tracking = TrackingFlags::from_kinds(&[
            "sleep".to_string(),
            "bottle".to_string(),
            "diaper".to_string(),
            "solids".to_string(),
        ]);
        let text = today_summary_text(
            "Berry",
            "Friday, December 25",
            &summary,
            &tracking,
            "Day goal 12h · 2h done",
            "4 oz / 20 oz today",
            &["• Formula: 2 (4 oz)".to_string()],
        );
        assert!(text.contains("Berry — Today so far (Friday, December 25)"));
        assert!(text.contains("Sleep: 2h 30m (2 naps)"));
        assert!(text.contains("🌙 Goal: Day goal 12h · 2h done"));
        assert!(text.contains("Feeds: 3 (120 ml total)"));
        assert!(text.contains("🍼 Bottle goal: 4 oz / 20 oz today"));
        assert!(text.contains("• Formula: 2 (4 oz)"));
        assert!(text.contains("Diapers: 2 (1 wet, 1 dirty)"));
        assert!(text.contains("Solids: 2 (2 meals)"));
        assert!(!text.contains("Pumping"));
        assert!(!text.contains("Medicine"));
        assert!(!text.contains("Temperature"));
    }

    #[test]
    fn today_summary_text_does_not_claim_no_trackers_when_only_growth_is_enabled() {
        let summary = TodaySummary::default();
        let tracking = TrackingFlags::from_kinds(&["growth".to_string()]);
        let text = today_summary_text("Berry", "Friday, December 25", &summary, &tracking, "", "", &[]);
        assert!(text.contains("Berry — Today so far (Friday, December 25)"));
        assert!(!text.contains("No trackers enabled."));
        assert!(!text.contains("Bottle goal"));
    }

    #[test]
    fn today_summary_breaks_down_feeds_and_diapers() {
        let day_start = 1_000_000;
        let day_end = day_start + 86_400;
        let now = day_start + 3_600;
        let events = vec![
            Event {
                id: 1,
                kind: "nursing".to_string(),
                started_at: day_start + 600,
                left_minutes: Some(7),
                right_minutes: Some(5),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "bottle".to_string(),
                started_at: day_start + 1_200,
                amount_ml: Some(120),
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "bottle".to_string(),
                started_at: day_start + 1_800,
                amount_ml: Some(60),
                ..Default::default()
            },
            Event {
                id: 4,
                kind: "diaper".to_string(),
                started_at: day_start + 900,
                subtype: Some("wet".to_string()),
                ..Default::default()
            },
            Event {
                id: 5,
                kind: "diaper".to_string(),
                started_at: day_start + 2_400,
                subtype: Some("dirty".to_string()),
                ..Default::default()
            },
        ];

        let summary = today_summary(&events, day_start, day_end, now, true);
        assert_eq!(summary.feeds, "3");
        assert_eq!(
            summary.feeds_hint,
            "1 nursing (12 min) · 2 bottles · 180 ml · last 30m ago"
        );
        assert_eq!(summary.diapers, "2");
        assert_eq!(summary.diapers_hint, "1 wet · 1 dirty · last 20m ago");

        // When nursing minutes are not recorded, omit the duration.
        let no_minutes = vec![Event {
            id: 10,
            kind: "nursing".to_string(),
            started_at: day_start + 600,
            ..Default::default()
        }];
        let summary = today_summary(&no_minutes, day_start, day_end, now, true);
        assert_eq!(summary.feeds_hint, "1 nursing · last 50m ago");
    }

    #[test]
    fn today_summary_counts_solids_and_medicines() {
        let day_start = 1_000_000;
        let day_end = day_start + 86_400;
        let now = day_start + 3_600;
        let events = vec![
            Event {
                id: 1,
                kind: "solids".to_string(),
                started_at: day_start + 600,
                label: Some("Banana".to_string()),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "solids".to_string(),
                started_at: day_start + 1_200,
                label: Some("Oats".to_string()),
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "medicine".to_string(),
                started_at: day_start + 1_800,
                label: Some("Vitamin D".to_string()),
                ..Default::default()
            },
            Event {
                id: 4,
                kind: "solids".to_string(),
                started_at: day_start - 10, // previous day, should not count
                label: Some("Old".to_string()),
                ..Default::default()
            },
        ];

        let summary = today_summary(&events, day_start, day_end, now, true);
        assert_eq!(summary.solids, "2");
        assert_eq!(summary.solids_hint, "2 meals · last 40m ago");
        assert_eq!(summary.medicines, "1");
        assert_eq!(summary.medicines_hint, "1 dose · last 30m ago");
    }

    #[test]
    fn today_summary_includes_temperature_latest() {
        let day_start = 1_000_000;
        let day_end = day_start + 86_400;
        let now = day_start + 7_200;
        let events = vec![
            Event {
                id: 1,
                kind: "temperature".to_string(),
                started_at: day_start + 600,
                temperature_c: Some(37.0),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "temperature".to_string(),
                started_at: day_start + 3_600,
                temperature_c: Some(38.2),
                ..Default::default()
            },
            Event {
                id: 3,
                kind: "temperature".to_string(),
                started_at: day_start - 10, // previous day
                temperature_c: Some(36.8),
                ..Default::default()
            },
        ];

        let summary = today_summary(&events, day_start, day_end, now, false);
        assert_eq!(summary.temperature, "100.8°F");
        assert!(summary.temperature_hint.contains("2 readings"));
        assert!(summary.temperature_hint.contains("last 1h ago"));

        let metric = today_summary(&events, day_start, day_end, now, true);
        assert_eq!(metric.temperature, "38.2°C");

        let none = today_summary(&[], day_start, day_end, now, true);
        assert_eq!(none.temperature, "--");
        assert_eq!(none.temperature_hint, "no readings yet");
    }

    #[test]
    fn today_summary_pumping_shows_volume_duration_or_count() {
        let day_start = 1_000_000;
        let day_end = day_start + 86_400;
        let now = day_start + 7_200;
        let volume = vec![Event {
            id: 1,
            kind: "pumping".to_string(),
            started_at: day_start + 600,
            amount_ml: Some(120),
            ..Default::default()
        }];
        let summary = today_summary(&volume, day_start, day_end, now, true);
        assert_eq!(summary.pumping, "120 ml");
        assert_eq!(summary.pumping_hint, "1 session · last 1h 50m ago");

        let duration_only = vec![Event {
            id: 2,
            kind: "pumping".to_string(),
            started_at: day_start + 600,
            duration_minutes: Some(15),
            ..Default::default()
        }];
        let summary = today_summary(&duration_only, day_start, day_end, now, true);
        assert_eq!(summary.pumping, "15m");

        let no_measure = vec![
            Event {
                id: 3,
                kind: "pumping".to_string(),
                started_at: day_start + 600,
                ..Default::default()
            },
            Event {
                id: 4,
                kind: "pumping".to_string(),
                started_at: day_start + 1_200,
                ..Default::default()
            },
        ];
        let summary = today_summary(&no_measure, day_start, day_end, now, true);
        assert_eq!(summary.pumping, "2");
        assert_eq!(summary.pumping_hint, "2 sessions · last 1h 40m ago");

        let none = today_summary(&[], day_start, day_end, now, true);
        assert_eq!(none.pumping, "0");
        assert_eq!(none.pumping_hint, "no sessions yet");
    }

    #[test]
    fn format_minutes_short_handles_zero_and_hours() {
        assert_eq!(format_minutes_short(0), "0m");
        assert_eq!(format_minutes_short(1), "1m");
        assert_eq!(format_minutes_short(59), "59m");
        assert_eq!(format_minutes_short(60), "1h");
        assert_eq!(format_minutes_short(61), "1h 1m");
        assert_eq!(format_minutes_short(130), "2h 10m");
        assert_eq!(format_minutes_short(-5), "0m");
    }

    #[test]
    fn medicine_interval_parse_label_and_schedule_math() {
        assert_eq!(parse_medicine_interval_hours(""), Ok(None));
        assert_eq!(parse_medicine_interval_hours("off"), Ok(None));
        assert_eq!(parse_medicine_interval_hours("0"), Ok(None));
        assert_eq!(parse_medicine_interval_hours("6"), Ok(Some(360)));
        assert!(parse_medicine_interval_hours("0.5").is_err());
        assert!(parse_medicine_interval_hours("25").is_err());
        assert!(parse_medicine_interval_hours("abc").is_err());

        assert_eq!(medicine_interval_hours_input(360), "6");
        assert_eq!(medicine_interval_hours_input(90), "1.5");

        // Scheduling math: due_at = last_dose_at + interval_minutes * 60.
        let last_dose_at = 1_700_000_000i64;
        let interval_minutes = parse_medicine_interval_hours("8").unwrap().unwrap();
        let due_at = last_dose_at + interval_minutes * 60;
        assert_eq!(due_at, last_dose_at + 8 * 3600);
        assert!(due_at > last_dose_at);
        assert_eq!(medicine_interval_label(Some(interval_minutes)), i18n::trf("domain.next_medicine_reminder_every_every", &[("every", format_minutes_short(interval_minutes))]));
        assert_eq!(medicine_interval_label(None), i18n::tr("domain.next_medicine_reminder_off"));
    }

    #[test]
    fn events_for_day_keeps_midnight_crossing_nursing_on_start_day() {
        let day1_start = 1_700_000_000;
        let day2_start = day1_start + 86_400;
        let day3_start = day2_start + 86_400;
        let now = day3_start;
        let nursing = Event {
            id: 1,
            kind: "nursing".to_string(),
            started_at: day2_start - 600, // 11:50 PM previous day
            ended_at: Some(day2_start + 600), // 12:10 AM next day
            left_minutes: Some(10),
            right_minutes: Some(10),
            ..Default::default()
        };
        let day1 = events_for_day(std::slice::from_ref(&nursing), day1_start, day2_start, now);
        let day2 = events_for_day(std::slice::from_ref(&nursing), day2_start, day3_start, now);

        assert_eq!(day1.len(), 1, "nursing should appear on the day it started");
        assert!(day2.is_empty(), "nursing should not be duplicated onto the next day");
    }

    #[test]
    fn format_signed_duration_short_formats_deltas() {
        assert_eq!(format_signed_duration_short(0), "0m");
        assert_eq!(format_signed_duration_short(45 * 60), "+45m");
        assert_eq!(format_signed_duration_short(-45 * 60), "-45m");
        assert_eq!(format_signed_duration_short(90 * 60), "+1h 30m");
        assert_eq!(format_signed_duration_short(-3600), "-1h");
    }

    #[test]
    fn format_signed_count_formats_deltas() {
        assert_eq!(format_signed_count(0), "0");
        assert_eq!(format_signed_count(3), "+3");
        assert_eq!(format_signed_count(-2), "-2");
    }

    #[test]
    fn sleep_total_secs_for_week_sums_seven_days() {
        let start_date = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let (day1_start, _) = day_bounds_with_start(start_date, 0, 0);
        let (day2_start, _) = day_bounds_with_start(start_date + Duration::days(1), 0, 0);
        let events = vec![
            Event {
                id: 1,
                kind: "sleep".to_string(),
                started_at: day1_start + 3600,
                ended_at: Some(day1_start + 3600 + 2 * 3600),
                ..Default::default()
            },
            Event {
                id: 2,
                kind: "sleep".to_string(),
                started_at: day2_start + 7200,
                ended_at: Some(day2_start + 7200 + 30 * 60),
                ..Default::default()
            },
            // Outside the 7-day window (day 8) should not count.
            Event {
                id: 3,
                kind: "sleep".to_string(),
                started_at: day1_start + 7 * 86400 + 3600,
                ended_at: Some(day1_start + 7 * 86400 + 7200),
                ..Default::default()
            },
        ];
        let total = sleep_total_secs_for_week(&events, start_date, 0, day1_start + 30 * 86400, 0);
        assert_eq!(total, 2 * 3600 + 30 * 60);
    }
}

