use axum::{
    extract::{FromRequest, Multipart, Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Extension,
};
use serde::{Deserialize, Serialize};

use super::error::{render, AppError};
use super::helpers::{
    current_path, error_redirect, form_error_response, is_htmx, pick_selected_child,
    set_header, tracker_title, tracker_off_message,
};
use super::home::home_content_partial;
use super::insights::render_insights_page;
use super::AppState;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child, Event, NewEvent};
use crate::push;
use crate::i18n;
use crate::domain::{
    day_bounds, format_local_input, input_length_from_mm, input_length_to_mm,
    input_temperature_from_c, input_temperature_to_c, input_volume_from_ml,
    input_volume_to_ml, input_weight_from_g, input_weight_to_g, parse_date,
    parse_local_datetime, tz_offset,
};
use minijinja::{context, value::Serde};

#[derive(Deserialize, Default)]
pub(super) struct EventForm {
    kind: Option<String>,
    at: Option<String>,
    started_at: Option<String>,
    ended_at: Option<String>,
    amount: Option<String>,
    duration_minutes: Option<String>,
    left_minutes: Option<String>,
    right_minutes: Option<String>,
    subtype: Option<String>,
    label: Option<String>,
    dose: Option<String>,
    note: Option<String>,
    weight: Option<String>,
    height: Option<String>,
    head: Option<String>,
    temperature: Option<String>,
    next: Option<String>,
    client_key: Option<String>,
}

struct ParsedEventInput {
    form: EventForm,
    photo: Option<(Vec<u8>, String)>, // bytes, ext
    remove_photo: bool,
}

fn supports_photo(kind: &str) -> bool {
    matches!(kind, "milestone" | "growth" | "solids")
}

async fn parse_event_input(headers: &HeaderMap, state: &AppState, req: Request) -> Result<ParsedEventInput, String> {
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if content_type.starts_with("multipart/form-data") {
        let mut multipart = Multipart::from_request(req, state)
            .await
            .map_err(|_| i18n::tr("events.could_not_read_the_form_upload"))?;
        let mut form = EventForm::default();
        let mut photo: Option<(Vec<u8>, String)> = None;
        let mut remove_photo = false;
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|_| i18n::tr("events.could_not_read_the_form_upload"))?
        {
            let name = field.name().unwrap_or("").to_string();
            if name == "photo" {
                let file_name = field.file_name().unwrap_or("").to_string();
                let ct = field.content_type().unwrap_or("").to_string();
                let data = field
                    .bytes()
                    .await
                    .map_err(|_| i18n::tr("events.could_not_read_the_uploaded_photo"))?;
                if data.is_empty() || file_name.is_empty() {
                    continue;
                }
                if data.len() > crate::storage::MAX_PHOTO_BYTES {
                    return Err(i18n::trf(
                        "events.photo_is_too_large_max_limit_mb",
                        &[("limit", (crate::storage::MAX_PHOTO_BYTES / (1024 * 1024)).to_string())],
                    ));
                }
                let ext = crate::storage::allowed_content_type(&ct)
                    .ok_or_else(|| i18n::tr("events.photo_must_be_a_jpeg_png_or_webp_image"))?;
                photo = Some((data.to_vec(), ext.to_string()));
                continue;
            }
            let value = field
                .text()
                .await
                .map_err(|_| i18n::tr("events.could_not_read_the_form_upload"))?;
            match name.as_str() {
                "kind" => form.kind = Some(value),
                "at" => form.at = Some(value),
                "started_at" => form.started_at = Some(value),
                "ended_at" => form.ended_at = Some(value),
                "amount" => form.amount = Some(value),
                "duration_minutes" => form.duration_minutes = Some(value),
                "left_minutes" => form.left_minutes = Some(value),
                "right_minutes" => form.right_minutes = Some(value),
                "subtype" => form.subtype = Some(value),
                "label" => form.label = Some(value),
                "dose" => form.dose = Some(value),
                "note" => form.note = Some(value),
                "weight" => form.weight = Some(value),
                "height" => form.height = Some(value),
                "head" => form.head = Some(value),
                "temperature" => form.temperature = Some(value),
                "next" => form.next = Some(value),
                "client_key" => form.client_key = Some(value),
                "remove_photo" => {
                    if value == "1" || value == "true" || value == "on" {
                        remove_photo = true;
                    }
                }
                _ => {}
            }
        }
        Ok(ParsedEventInput { form, photo, remove_photo })
    } else {
        let bytes = axum::body::to_bytes(req.into_body(), 2 * 1024 * 1024)
            .await
            .map_err(|_| i18n::tr("events.could_not_read_the_form"))?;
        let form: EventForm = serde_urlencoded::from_bytes(&bytes)
            .map_err(|_| i18n::tr("events.could_not_read_the_form"))?;
        Ok(ParsedEventInput { form, photo: None, remove_photo: false })
    }
}

fn sanitize_client_key(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim();
    if value.len() < 8 || value.len() > 64 {
        return None;
    }
    if value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        Some(value.to_string())
    } else {
        None
    }
}

pub(super) fn clean_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn clean_label(raw: Option<&str>, name: &str, max: usize) -> Result<Option<String>, String> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return Ok(None);
    }
    if compact.chars().count() > max {
        return Err(i18n::trf(
            "events.name_must_be_max_characters_or_fewer",
            &[("name", name.to_string()), ("max", max.to_string())],
        ));
    }
    Ok(Some(compact))
}

pub(super) fn clean_note(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    if text.chars().count() > 500 {
        return Err(i18n::tr("events.note_must_be_500_characters_or_fewer"));
    }
    Ok(Some(text))
}

fn parse_opt_number(raw: Option<&str>, name: &str) -> Result<Option<f64>, String> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    let normalized = text.replace(',', ".");
    let Ok(number) = normalized.parse::<f64>() else {
        return Err(i18n::trf(
            "events.enter_a_valid_name",
            &[("name", i18n::tr(name))],
        ));
    };
    if !number.is_finite() || number < 0.0 {
        return Err(i18n::trf(
            "events.enter_a_valid_name",
            &[("name", i18n::tr(name))],
        ));
    }
    Ok(Some(number))
}

fn parse_opt_minutes(raw: Option<&str>, name: &str) -> Result<Option<i64>, String> {
    let Some(number) = parse_opt_number(raw, name)? else {
        return Ok(None);
    };
    if number.fract().abs() > 0.001 {
        return Err(i18n::trf(
            "events.name_must_be_a_whole_number",
            &[("name", i18n::tr(name))],
        ));
    }
    Ok(Some(number.round() as i64))
}

fn parse_at(raw: Option<&str>, now: i64, offset: i32) -> Result<i64, String> {
    let ts = match clean_opt(raw) {
        Some(text) => {
            parse_local_datetime(&text, offset).ok_or_else(|| i18n::tr("events.enter_a_valid_time"))?
        }
        None => now,
    };
    if ts > now + 300 {
        return Err(i18n::tr("events.time_cannot_be_in_the_future"));
    }
    Ok(ts)
}

pub(crate) fn birth_start_ts(child: &Child, offset: i32) -> Result<i64, String> {
    let date = parse_date(&child.birth_date).ok_or_else(|| i18n::tr("events.child_birth_date_is_invalid"))?;
    Ok(day_bounds(date, offset).0)
}

fn build_event(
    form: &EventForm,
    kind: &str,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    now: i64,
    require_sleep_end: bool,
) -> Result<NewEvent, String> {
    let metric = user.is_metric();
    let earliest = birth_start_ts(child, offset)?;

    let mut out = NewEvent {
        family_id: user.family_id,
        child_id: child.id,
        kind: kind.to_string(),
        created_by: user.id,
        created_at: now,
        ..Default::default()
    };

    match kind {
        "sleep" => {
            let start = clean_opt(form.started_at.as_deref())
                .and_then(|raw| parse_local_datetime(&raw, offset))
                .ok_or_else(|| i18n::tr("events.enter_a_valid_sleep_start_time"))?;
            if start < earliest {
                return Err(i18n::tr("timers.error_sleep_before_birth"));
            }
            if start > now + 300 {
                return Err(i18n::tr("common.sleep_start_time_cannot_be_in_the_future"));
            }
            let end_raw = clean_opt(form.ended_at.as_deref());
            let end = match end_raw {
                Some(raw) => Some(
                    parse_local_datetime(&raw, offset)
                        .ok_or_else(|| i18n::tr("events.enter_a_valid_wake_up_time"))?,
                ),
                None if require_sleep_end => {
                    return Err(i18n::tr("events.enter_a_valid_wake_up_time"))
                }
                None => None,
            };
            if let Some(end) = end {
                if end > now + 300 {
                    return Err(i18n::tr("common.wake_up_time_cannot_be_in_the_future"));
                }
                if end <= start {
                    return Err(i18n::tr("common.wake_up_time_must_be_after_the_sleep_start_time"));
                }
                if end - start > 24 * 3600 {
                    return Err(
                        i18n::tr("common.a_sleep_longer_than_24_hours_looks_wrong_check_the_times"),
                    );
                }
            }
            out.started_at = start;
            out.ended_at = end;
        }
        "nursing" => {
            let start = clean_opt(form.started_at.as_deref())
                .and_then(|raw| parse_local_datetime(&raw, offset))
                .ok_or_else(|| i18n::tr("events.enter_a_valid_start_time"))?;
            if start < earliest {
                return Err(i18n::tr("timers.error_nursing_before_birth"));
            }
            if start > now + 300 {
                return Err(i18n::tr("events.start_time_cannot_be_in_the_future"));
            }
            let left = parse_opt_minutes(form.left_minutes.as_deref(), "events.field_left_minutes")?
                .unwrap_or(0);
            let right = parse_opt_minutes(form.right_minutes.as_deref(), "events.field_right_minutes")?
                .unwrap_or(0);
            if left <= 0 && right <= 0 {
                return Err(i18n::tr("events.add_left_or_right_minutes"));
            }
            if left > 600 || right > 600 {
                return Err(i18n::tr("common.nursing_time_must_be_600_minutes_or_less_per_side"));
            }
            // The start time is already validated. Do not reject a plausible
            // in-progress or estimated session just because the derived end
            // lands slightly after "now" (the duration is a caregiver estimate).
            // Still reject clearly bogus ends far in the future.
            let ended_at = start + (left + right) * 60;
            if ended_at > now + 3600 {
                return Err(i18n::tr("events.nursing_end_time_cannot_be_in_the_future"));
            }
            out.started_at = start;
            out.ended_at = Some(ended_at);
            out.left_minutes = Some(left);
            out.right_minutes = Some(right);
        }
        "bottle" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let amount = parse_opt_number(form.amount.as_deref(), "events.field_amount")?
                .ok_or_else(|| i18n::tr("events.enter_the_bottle_amount"))?;
            if amount <= 0.0 {
                return Err(i18n::tr("events.enter_an_amount_greater_than_zero"));
            }
            let ml = input_volume_to_ml(amount, metric);
            if ml <= 0 {
                return Err(i18n::tr("events.enter_an_amount_greater_than_zero"));
            }
            if ml > 2000 {
                return Err(i18n::tr("events.that_bottle_amount_looks_too_large_check_the_amount"));
            }
            let subtype = match form.subtype.as_deref().unwrap_or("") {
                "breast_milk" => Some("breast_milk".to_string()),
                "formula" => Some("formula".to_string()),
                "mixed" => Some("mixed".to_string()),
                "" => None,
                _ => return Err(i18n::tr("events.choose_a_valid_bottle_type")),
            };
            out.started_at = at;
            out.amount_ml = Some(ml);
            out.subtype = subtype;
        }
        "diaper" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let subtype = match form.subtype.as_deref().unwrap_or("") {
                "wet" => "wet",
                "dirty" => "dirty",
                "both" => "both",
                _ => return Err(i18n::tr("events.choose_wet_dirty_or_both")),
            };
            out.started_at = at;
            out.subtype = Some(subtype.to_string());
        }
        "pumping" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let amount = parse_opt_number(form.amount.as_deref(), "events.field_amount")?;
            let duration = parse_opt_minutes(form.duration_minutes.as_deref(), "events.field_duration")?;
            if amount.is_none() && duration.is_none() {
                return Err(i18n::tr("events.add_an_amount_or_a_duration"));
            }
            if let Some(amount) = amount {
                if amount <= 0.0 {
                    return Err(i18n::tr("events.enter_an_amount_greater_than_zero"));
                }
                let ml = input_volume_to_ml(amount, metric);
                if ml <= 0 {
                    return Err(i18n::tr("events.enter_an_amount_greater_than_zero"));
                }
                if ml > 2000 {
                    return Err(i18n::tr("events.that_pumping_amount_looks_too_large_check_the_amount"));
                }
                out.amount_ml = Some(ml);
            }
            if let Some(duration) = duration {
                if duration == 0 || duration > 240 {
                    return Err(i18n::tr("events.pumping_duration_must_be_between_1_and_240_minutes"));
                }
                out.duration_minutes = Some(duration);
            }
            out.started_at = at;
        }
        "solids" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let foods = clean_label(form.label.as_deref(), &i18n::tr("common.foods"), 120)?
                .ok_or_else(|| i18n::tr("events.enter_what_your_child_ate"))?;
            out.started_at = at;
            out.label = Some(foods);
        }
        "growth" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let weight = parse_opt_number(form.weight.as_deref(), "events.field_weight")?;
            let height = parse_opt_number(form.height.as_deref(), "events.field_height")?;
            let head = parse_opt_number(form.head.as_deref(), "events.field_head_measurement")?;
            if weight.is_none() && height.is_none() && head.is_none() {
                return Err(i18n::tr("events.add_at_least_one_measurement"));
            }
            if let Some(value) = weight {
                if value <= 0.0 {
                    return Err(i18n::tr("events.enter_a_weight_greater_than_zero"));
                }
                let grams = input_weight_to_g(value, metric);
                if !(500..=60_000).contains(&grams) {
                    return Err(i18n::tr("events.weight_must_be_between_1_1_lb_and_132_lb_0_5_60_kg"));
                }
                out.weight_g = Some(grams);
            }
            if let Some(value) = height {
                if value <= 0.0 {
                    return Err(i18n::tr("events.enter_a_height_greater_than_zero"));
                }
                let mm = input_length_to_mm(value, metric);
                if !(200..=1500).contains(&mm) {
                    return Err(i18n::tr("events.height_must_be_between_8_and_59_inches_20_150_cm"));
                }
                out.height_mm = Some(mm);
            }
            if let Some(value) = head {
                if value <= 0.0 {
                    return Err(i18n::tr("events.enter_a_head_measurement_greater_than_zero"));
                }
                let mm = input_length_to_mm(value, metric);
                if !(200..=700).contains(&mm) {
                    return Err(i18n::tr("events.head_measurement_must_be_between_8_and_28_inches_20_70_cm"));
                }
                out.head_mm = Some(mm);
            }
            out.started_at = at;
        }
        "medicine" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let name = clean_label(form.label.as_deref(), &i18n::tr("events.medicine_name"), 80)?
                .ok_or_else(|| i18n::tr("events.enter_the_medicine_name"))?;
            let dose = clean_label(form.dose.as_deref(), &i18n::tr("common.dose"), 80)?;
            out.started_at = at;
            out.label = Some(name);
            out.dose = dose;
        }
        "vaccination" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let name = clean_label(
                form.label.as_deref(),
                &i18n::tr("events.vaccination_name"),
                80,
            )?
            .ok_or_else(|| i18n::tr("events.enter_the_vaccination_name"))?;
            out.started_at = at;
            out.label = Some(name);
        }
        "temperature" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let value = parse_opt_number(form.temperature.as_deref(), "tracker.kind_temperature")?
                .ok_or_else(|| i18n::tr("events.enter_the_temperature"))?;
            let celsius = input_temperature_to_c(value, metric);
            if !(30.0..=45.0).contains(&celsius) {
                return Err(i18n::tr("events.temperature_must_be_between_30_c_and_45_c_86_113_f"));
            }
            out.started_at = at;
            out.temperature_c = Some(celsius);
        }
        "milestone" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            let title = clean_label(form.label.as_deref(), &i18n::tr("tracker.milestone"), 100)?
                .ok_or_else(|| i18n::tr("events.enter_a_milestone_title"))?;
            out.started_at = at;
            out.label = Some(title);
        }
        "activity" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err(i18n::tr("events.time_cannot_be_before_the_birth_date"));
            }
            out.started_at = at;
            out.label = clean_label(form.label.as_deref(), &i18n::tr("tracker.activity"), 120)?;
            // Activity subtype support: tummy_time, bathtime, playtime, etc.
            let activity_subtype = form.subtype.as_deref().unwrap_or("");
            if !activity_subtype.is_empty() {
                // Validate: activity subtype should be a simple word/phrase
                let normalized = activity_subtype
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if normalized.chars().count() <= 60 {
                    out.subtype = Some(normalized.to_string());
                }
            }
        }
        _ => return Err(i18n::tr("events.unknown_log_type")),
    }

    out.note = clean_note(form.note.as_deref())?;
    Ok(out)
}

fn logged_message(kind: &str) -> String {
    i18n::tr(match kind {
        "sleep" => "events.logged_sleep",
        "nursing" => "events.logged_nursing",
        "bottle" => "events.logged_bottle",
        "diaper" => "events.logged_diaper",
        "pumping" => "events.logged_pumping",
        "solids" => "events.logged_solids",
        "growth" => "events.logged_growth",
        "medicine" => "events.logged_medicine",
        "vaccination" => "events.logged_vaccination",
        "temperature" => "events.logged_temperature",
        "milestone" => "events.logged_milestone",
        "activity" => "events.logged_activity",
        _ => "events.logged_default",
    })
}

pub(super) async fn create_event(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    req: Request,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let input = match parse_event_input(&headers, &state, req).await {
        Ok(input) => input,
        Err(message) => {
            if is_htmx(&headers) {
                return match form_error_response(&state, "#home-content", &message) {
                    Ok(response) => response,
                    Err(err) => err.into_response(),
                };
            }
            return AppError::BadRequest(message).into_response();
        }
    };
    let form = input.form;
    let kind = form
        .kind
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let known_kind = creatable_kind(&kind);

    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let children = match db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await {
        Ok(children) => children,
        Err(err) => return AppError::from(err).into_response(),
    };
    let Some(child) = pick_selected_child(&children, &headers) else {
        return error_redirect(&state, &headers, "/app");
    };

    // A tracker the family turned off cannot be logged, even from a stale
    // page or another device that has not refreshed yet. Activity is not a
    // tracked kind but is always allowed.
    let build_result = if !known_kind {
        Err(i18n::tr("events.unknown_log_type"))
    } else if kind != "activity" && !user.tracks(&kind) {
        Err(tracker_off_message(&kind))
    } else if input.photo.is_some() && !supports_photo(&kind) {
        Err(i18n::tr("events.photos_are_only_supported_for_milestone_growth_and_solids_logs"))
    } else {
        build_event(&form, &kind, &user, &child, offset, now, true)
    };
    let mut new_event = match build_result {
        Ok(event) => event,
        Err(message) => {
            if is_htmx(&headers) {
                let selector = if known_kind {
                    format!("#error-{kind}")
                } else {
                    "#home-content".to_string()
                };
                return match form_error_response(&state, &selector, &message) {
                    Ok(response) => response,
                    Err(err) => err.into_response(),
                };
            }
            if kind == "milestone" {
                return match render_insights_page(
                    &state,
                    &user,
                    &headers,
                    &message,
                    StatusCode::BAD_REQUEST,
                )
                .await
                {
                    Ok(response) => response,
                    Err(err) => err.into_response(),
                };
            }
            return AppError::BadRequest(message).into_response();
        }
    };

    new_event.client_key = sanitize_client_key(form.client_key.as_deref());
    // Replays from the offline queue carry the same client_key. Return the
    // original event instead of creating a duplicate. Only reuse an existing
    // row when it belongs to the selected child; a family-scoped client_key
    // collision must not attach side effects to another child's event.
    let mut inserted = false;
    let mut existing_id = None;
    if let Some(key) = new_event.client_key.as_deref() {
        match db::find_event_by_client_key(&conn, user.family_id, key).await {
            Ok(Some(id)) => match db::get_event(&conn, user.family_id, id).await {
                Ok(Some(existing_event)) if existing_event.child_id == child.id => {
                    existing_id = Some(id);
                }
                Ok(Some(_)) => {
                    return AppError::BadRequest(i18n::tr("events.this_log_was_already_saved_for_a_different_child"))
                        .into_response();
                }
                Ok(None) => {}
                Err(err) => return AppError::from(err).into_response(),
            },
            Ok(None) => {}
            Err(err) => return AppError::from(err).into_response(),
        }
    }
    let event_id = if let Some(id) = existing_id {
        id
    } else {
        match db::insert_event(&conn, &new_event).await {
            Ok(id) => {
                inserted = true;
                id
            }
            Err(err) => {
                if let Some(key) = new_event.client_key.as_deref() {
                    match db::find_event_by_client_key(&conn, user.family_id, key).await {
                        Ok(Some(id)) => match db::get_event(&conn, user.family_id, id).await {
                            Ok(Some(existing_event)) if existing_event.child_id == child.id => id,
                            Ok(Some(_)) => {
                                return AppError::BadRequest(
                                    i18n::tr("events.this_log_was_already_saved_for_a_different_child"),
                                )
                                .into_response();
                            }
                            _ => return AppError::from(err).into_response(),
                        },
                        _ => return AppError::from(err).into_response(),
                    }
                } else {
                    return AppError::from(err).into_response();
                }
            }
        }
    };

    // Save photo if provided (only for supported kinds). On an idempotent replay,
    // attach the photo only when the original event has no photo so a partial
    // failure (event inserted, photo save failed) can be retried safely.
    if let Some((bytes, ext)) = input.photo {
        let should_save = if inserted {
            true
        } else {
            match db::get_event_photo(&conn, user.family_id, event_id).await {
                Ok(existing_photo) => existing_photo.is_none(),
                Err(err) => return AppError::from(err).into_response(),
            }
        };
        if should_save {
            match crate::storage::save_photo_bytes(&bytes, &ext) {
                Ok(stored_name) => {
                    let ct = crate::storage::content_type_for_name(&stored_name).to_string();
                    if let Err(err) = db::upsert_event_photo(
                        &conn,
                        user.family_id,
                        event_id,
                        &stored_name,
                        &ct,
                        bytes.len() as i64,
                        now,
                    )
                    .await
                    {
                        crate::storage::delete_photo_file(&stored_name);
                        // Keep create atomic: don't leave an orphan event when the
                        // photo step fails. Replays can still attach a missing photo.
                        if inserted {
                            let _ = db::delete_event(&conn, user.family_id, event_id).await;
                        }
                        return AppError::from(err).into_response();
                    }
                }
                Err(message) => {
                    if inserted {
                        let _ = db::delete_event(&conn, user.family_id, event_id).await;
                    }
                    return AppError::Internal(message).into_response();
                }
            }
        }
    }

    if inserted {
        if let Ok(Some(event)) = db::get_event(&conn, user.family_id, event_id).await {
            push::enqueue_for_event(
                &state.db,
                &event,
                &child.name,
                push::ACTION_CREATED,
                push::SOURCE_WEB,
                super::push::device_id_from_headers(&headers),
                now,
            )
            .await;
        }
    }

    if is_htmx(&headers) {
        let message = logged_message(&kind);
        match home_content_partial(
            &state,
            &user,
            &child,
            &headers,
            Some(message.as_str()),
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        }
    } else if kind == "milestone" {
        Redirect::to("/insights").into_response()
    } else {
        Redirect::to("/app").into_response()
    }
}

#[derive(Deserialize, Default)]
pub(super) struct EditQuery {
    next: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct EditEventView {
    id: i64,
    kind: String,
    title: String,
    eyebrow: String,
    next: String,
    at: String,
    ended_at: String,
    sleep_open: bool,
    amount: String,
    duration_minutes: String,
    left_minutes: String,
    right_minutes: String,
    subtype: String,
    label: String,
    dose: String,
    note: String,
    weight: String,
    height: String,
    head: String,
    temperature: String,
    is_metric: bool,
    photo_id: Option<i64>,
    supports_photo: bool,
}

fn creatable_kind(kind: &str) -> bool {
    matches!(
        kind,
        "sleep"
            | "nursing"
            | "bottle"
            | "diaper"
            | "pumping"
            | "solids"
            | "growth"
            | "medicine"
            | "temperature"
            | "vaccination"
            | "milestone"
            | "activity"
    )
}

fn ensure_kind_loggable(user: &crate::auth::CurrentUser, kind: &str) -> Result<(), String> {
    if kind != "activity" && !user.tracks(kind) {
        return Err(tracker_off_message(kind))
    }
    Ok(())
}

fn editable_kind(kind: &str) -> bool {
    creatable_kind(kind)
}

fn positive_number(value: Option<i64>) -> String {
    value
        .filter(|number| *number > 0)
        .map(|number| number.to_string())
        .unwrap_or_default()
}

fn edit_event_view(event: &Event, offset: i32, metric: bool, next: &str, photo_id: Option<i64>) -> EditEventView {
    let title = match event.kind.as_str() {
        "solids" => i18n::tr("events.meal"),
        other => tracker_title(other).to_lowercase(),
    };
    EditEventView {
        id: event.id,
        kind: event.kind.clone(),
        title,
        eyebrow: tracker_title(&event.kind).to_string(),
        next: next.to_string(),
        at: format_local_input(event.started_at, offset),
        ended_at: event
            .ended_at
            .map(|ts| format_local_input(ts, offset))
            .unwrap_or_default(),
        sleep_open: event.kind == "sleep" && event.ended_at.is_none(),
        amount: event
            .amount_ml
            .map(|ml| input_volume_from_ml(ml, metric))
            .unwrap_or_default(),
        duration_minutes: positive_number(event.duration_minutes),
        left_minutes: positive_number(event.left_minutes),
        right_minutes: positive_number(event.right_minutes),
        subtype: event.subtype.clone().unwrap_or_default(),
        label: event.label.clone().unwrap_or_default(),
        dose: event.dose.clone().unwrap_or_default(),
        note: event.note.clone().unwrap_or_default(),
        weight: event
            .weight_g
            .map(|grams| input_weight_from_g(grams, metric))
            .unwrap_or_default(),
        height: event
            .height_mm
            .map(|mm| input_length_from_mm(mm, metric))
            .unwrap_or_default(),
        head: event
            .head_mm
            .map(|mm| input_length_from_mm(mm, metric))
            .unwrap_or_default(),
        temperature: event
            .temperature_c
            .map(|celsius| input_temperature_from_c(celsius, metric))
            .unwrap_or_default(),
        is_metric: metric,
        photo_id,
        supports_photo: supports_photo(&event.kind),
    }
}

/// Accept only a local path-and-query target. Reject protocol-relative
/// (`//host`), backslash (`/\\host`, which browsers treat like `//host`),
/// and control or whitespace characters.
fn safe_local_path(raw: &str) -> Option<String> {
    let path = raw.trim();
    if path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains('\\')
        && !path.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        && !path.contains("..")
    {
        Some(path.to_string())
    } else {
        None
    }
}

fn return_path(raw: Option<&str>, headers: &HeaderMap) -> String {
    if let Some(path) = raw.and_then(safe_local_path) {
        return path;
    }
    safe_local_path(&current_path(headers)).unwrap_or_else(|| "/app".to_string())
}

pub(super) async fn edit_event_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(query): Query<EditQuery>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let event = match db::get_event(&conn, user.family_id, id).await {
        Ok(Some(event)) if editable_kind(&event.kind) => event,
        Ok(_) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    };
    match db::user_can_access_child(&conn, user.family_id, user.id, &user.role, event.child_id).await {
        Ok(true) => {}
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    }
    if let Err(message) = ensure_kind_loggable(&user, &event.kind) {
        return AppError::BadRequest(message).into_response();
    }
    let offset = tz_offset(&headers);
    let next = return_path(query.next.as_deref(), &headers);
    let photo_id = db::get_event_photo(&conn, user.family_id, id)
        .await
        .ok()
        .flatten()
        .map(|a| a.id);
    let edit = edit_event_view(&event, offset, user.is_metric(), &next, photo_id);
    let ctx = context! { edit => Serde(edit) };
    match render(&state, "edit_event.html", ctx) {
        Ok(html) => Html(html).into_response(),
        Err(err) => err.into_response(),
    }
}

pub(super) async fn update_event(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    req: Request,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let input = match parse_event_input(&headers, &state, req).await {
        Ok(input) => input,
        Err(message) => {
            if is_htmx(&headers) {
                return match form_error_response(&state, "#edit-error", &message) {
                    Ok(response) => response,
                    Err(err) => err.into_response(),
                };
            }
            return AppError::BadRequest(message).into_response();
        }
    };
    let form = input.form;
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let existing = match db::get_event(&conn, user.family_id, id).await {
        Ok(Some(event)) if editable_kind(&event.kind) => event,
        Ok(_) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    };
    if let Err(message) = ensure_kind_loggable(&user, &existing.kind) {
        if is_htmx(&headers) {
            return match form_error_response(&state, "#edit-error", &message) {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        }
        return AppError::BadRequest(message).into_response();
    }
    let child = match db::get_accessible_child(&conn, user.family_id, user.id, &user.role, existing.child_id).await {
        Ok(Some(child)) => child,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    };
    let require_sleep_end = existing.ended_at.is_some();
    if input.photo.is_some() && !supports_photo(&existing.kind) {
        let message = i18n::tr("events.photos_are_only_supported_for_milestone_growth_and_solids_logs");
        if is_htmx(&headers) {
            return match form_error_response(&state, "#edit-error", &message) {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        }
        return AppError::BadRequest(message).into_response();
    }
    let event = match build_event(
        &form,
        &existing.kind,
        &user,
        &child,
        offset,
        now,
        require_sleep_end,
    ) {
        Ok(event) => event,
        Err(message) => {
            if is_htmx(&headers) {
                return match form_error_response(&state, "#edit-error", &message) {
                    Ok(response) => response,
                    Err(err) => err.into_response(),
                };
            }
            return AppError::BadRequest(message).into_response();
        }
    };
    match db::update_event(&conn, user.family_id, id, &event).await {
        Ok(true) => {}
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    }

    // Photo remove/replace.
    if input.remove_photo && input.photo.is_none() {
        if let Ok(Some(name)) = db::delete_event_photo(&conn, user.family_id, id).await {
            crate::storage::delete_photo_file(&name);
        }
    }
    if let Some((bytes, ext)) = input.photo {
        match crate::storage::save_photo_bytes(&bytes, &ext) {
            Ok(stored_name) => {
                let ct = crate::storage::content_type_for_name(&stored_name).to_string();
                match db::upsert_event_photo(
                    &conn,
                    user.family_id,
                    id,
                    &stored_name,
                    &ct,
                    bytes.len() as i64,
                    now,
                )
                .await
                {
                    Ok(old_name) => {
                        if let Some(old) = old_name {
                            crate::storage::delete_photo_file(&old);
                        }
                    }
                    Err(err) => {
                        crate::storage::delete_photo_file(&stored_name);
                        return AppError::from(err).into_response();
                    }
                }
            }
            Err(message) => return AppError::Internal(message).into_response(),
        }
    }

    push::cancel_for_event(&state.db, user.family_id, id, "superseded by edit").await;
    if let Ok(Some(updated)) = db::get_event(&conn, user.family_id, id).await {
        push::enqueue_for_event(
            &state.db,
            &updated,
            &child.name,
            push::ACTION_UPDATED,
            push::SOURCE_WEB,
            super::push::device_id_from_headers(&headers),
            now,
        )
        .await;
    }
    let target = return_path(form.next.as_deref(), &headers);
    if is_htmx(&headers) {
        let mut response = StatusCode::OK.into_response();
        set_header(&mut response, "hx-redirect", &target);
        response
    } else {
        Redirect::to(&target).into_response()
    }
}

pub(super) async fn serve_attachment_photo(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let attachment = match db::get_attachment_by_id(&conn, user.family_id, id).await {
        Ok(Some(attachment)) => attachment,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    };
    let event = match db::get_event(&conn, user.family_id, attachment.event_id).await {
        Ok(Some(event)) => event,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    };
    match db::user_can_access_child(&conn, user.family_id, user.id, &user.role, event.child_id).await {
        Ok(true) => {}
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    }
    let path = crate::storage::photo_path(&attachment.stored_name);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "attachment file missing");
            return AppError::NotFound.into_response();
        }
    };
    let mut response = (StatusCode::OK, bytes).into_response();
    set_header(&mut response, "content-type", &attachment.content_type);
    set_header(&mut response, "cache-control", "private, max-age=3600");
    set_header(&mut response, "x-content-type-options", "nosniff");
    set_header(&mut response, "content-disposition", "inline");
    response
}

pub(super) fn parse_epoch(raw: Option<&str>, name: &str) -> Result<i64, String> {
    let Some(text) = clean_opt(raw) else {
        return Err(i18n::trf(
            "events.missing_name",
            &[("name", i18n::tr(name))],
        ));
    };
    text.parse::<i64>().map_err(|_| {
        i18n::trf("common.invalid_name", &[("name", i18n::tr(name))])
    })
}

pub(super) fn parse_timer_seconds(raw: Option<&str>, name: &str) -> Result<i64, String> {
    let value = parse_epoch(raw, name)?;
    if value < 0 {
        return Err(i18n::trf("common.invalid_name", &[("name", i18n::tr(name))]));
    }
    Ok(value)
}

#[derive(Deserialize, Default)]
pub(super) struct DeleteQuery {
    mode: Option<String>,
    date: Option<String>,
    q: Option<String>,
    next: Option<String>,
}

fn reports_redirect_target(date_raw: Option<&str>, q_raw: Option<&str>) -> String {
    let mut path = match date_raw.and_then(parse_date) {
        Some(date) => format!("/reports?date={}", date.format("%Y-%m-%d")),
        None => "/reports".to_string(),
    };
    if let Some(q) = q_raw.map(str::trim).filter(|q| !q.is_empty()) {
        let sep = if path.contains('?') { '&' } else { '?' };
        path.push(sep);
        path.push_str("q=");
        path.push_str(&url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>());
    }
    path
}

fn safe_next(raw: Option<&str>) -> String {
    raw.and_then(safe_local_path)
        .unwrap_or_else(|| "/app".to_string())
}

fn duplicated_event(existing: &Event, user: &CurrentUser, now: i64) -> Result<NewEvent, String> {
    if !creatable_kind(&existing.kind) {
        return Err(i18n::tr("events.this_log_can_t_be_duplicated"));
    }
    let mut out = NewEvent {
        family_id: user.family_id,
        child_id: existing.child_id,
        kind: existing.kind.clone(),
        created_by: user.id,
        created_at: now,
        amount_ml: existing.amount_ml,
        duration_minutes: existing.duration_minutes,
        left_minutes: existing.left_minutes,
        right_minutes: existing.right_minutes,
        label: existing.label.clone(),
        dose: existing.dose.clone(),
        subtype: existing.subtype.clone(),
        note: existing.note.clone(),
        weight_g: existing.weight_g,
        height_mm: existing.height_mm,
        head_mm: existing.head_mm,
        temperature_c: existing.temperature_c,
        ..Default::default()
    };

    match existing.kind.as_str() {
        "sleep" => {
            let end = existing.ended_at.ok_or_else(|| {
                i18n::tr("events.an_open_sleep_can_t_be_logged_again_until_it_s_finished")
            })?;
            let duration = (end - existing.started_at).max(60);
            out.started_at = now - duration;
            out.ended_at = Some(now);
        }
        "nursing" => {
            let left = existing.left_minutes.unwrap_or(0).max(0);
            let right = existing.right_minutes.unwrap_or(0).max(0);
            let total = left + right;
            if total <= 0 {
                return Err(i18n::tr("events.add_left_or_right_minutes"));
            }
            let duration = total * 60;
            out.started_at = now - duration;
            out.ended_at = Some(now);
            out.left_minutes = Some(left);
            out.right_minutes = Some(right);
        }
        _ => {
            out.started_at = now;
            out.ended_at = None;
        }
    }
    Ok(out)
}

fn validate_duplicate_event_time(
    new_event: &NewEvent,
    child: &Child,
    offset: i32,
    now: i64,
) -> Result<(), String> {
    let earliest = birth_start_ts(child, offset)?;
    if new_event.started_at < earliest {
        return Err(i18n::tr("events.that_log_can_t_be_duplicated_before_the_birth_date"));
    }
    if new_event.started_at > now + 300 {
        return Err(i18n::tr("events.that_log_can_t_be_duplicated_in_the_future"));
    }
    if let Some(end) = new_event.ended_at {
        if end > now + 300 {
            return Err(i18n::tr("events.that_log_can_t_be_duplicated_in_the_future"));
        }
        if end < new_event.started_at {
            return Err(i18n::tr("events.that_log_can_t_be_duplicated_with_an_invalid_time_range"));
        }
    }
    Ok(())
}

pub(super) async fn duplicate_event(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(query): Query<DeleteQuery>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let now = auth::now_ts();
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let existing = match db::get_event(&conn, user.family_id, id).await {
        Ok(Some(event)) => event,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    };
    if let Err(message) = ensure_kind_loggable(&user, &existing.kind) {
        return AppError::BadRequest(message).into_response();
    }
    let child = match db::get_accessible_child(&conn, user.family_id, user.id, &user.role, existing.child_id).await {
        Ok(Some(child)) => child,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    };
    let new_event = match duplicated_event(&existing, &user, now) {
        Ok(event) => event,
        Err(message) => return AppError::BadRequest(message).into_response(),
    };
    let offset = tz_offset(&headers);
    if let Err(message) = validate_duplicate_event_time(&new_event, &child, offset, now) {
        return AppError::BadRequest(message).into_response();
    }
    let new_id = match db::insert_event(&conn, &new_event).await {
        Ok(id) => id,
        Err(err) => return AppError::from(err).into_response(),
    };
    // Copy photo attachment (if any) so the duplicated log keeps its image.
    if let Ok(Some(photo)) = db::get_event_photo(&conn, user.family_id, id).await {
        let src = crate::storage::photo_path(&photo.stored_name);
        if let Ok(bytes) = std::fs::read(&src) {
            let ext = std::path::Path::new(&photo.stored_name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("jpg");
            if let Ok(new_name) = crate::storage::save_photo_bytes(&bytes, ext) {
                let ct = crate::storage::content_type_for_name(&new_name).to_string();
                if db::upsert_event_photo(
                    &conn,
                    user.family_id,
                    new_id,
                    &new_name,
                    &ct,
                    bytes.len() as i64,
                    now,
                )
                .await
                .is_err()
                {
                    crate::storage::delete_photo_file(&new_name);
                }
            }
        }
    }
    if let Ok(Some(event)) = db::get_event(&conn, user.family_id, new_id).await {
        push::enqueue_for_event(
            &state.db,
            &event,
            &child.name,
            push::ACTION_CREATED,
            push::SOURCE_WEB,
            super::push::device_id_from_headers(&headers),
            now,
        )
        .await;
    }

    let mode = query.mode.as_deref().unwrap_or("home");
    if mode == "reports" {
        let target = reports_redirect_target(query.date.as_deref(), query.q.as_deref());
        if is_htmx(&headers) {
            let mut response = StatusCode::OK.into_response();
            set_header(&mut response, "hx-redirect", &target);
            return response;
        }
        return Redirect::to(&target).into_response();
    }

    if is_htmx(&headers) {
        let next = safe_next(query.next.as_deref());
        if next.starts_with("/reports") {
            let mut response = StatusCode::OK.into_response();
            set_header(&mut response, "hx-redirect", &next);
            return response;
        }
        match home_content_partial(&state, &user, &child, &headers, Some(i18n::tr("events.logged_again").as_str())).await {
            Ok(response) => return response,
            Err(err) => return err.into_response(),
        }
    }

    Redirect::to(&safe_next(query.next.as_deref())).into_response()
}

pub(super) async fn delete_event(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(query): Query<DeleteQuery>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let existing = match db::get_event(&conn, user.family_id, id).await {
        Ok(event) => event,
        Err(err) => return AppError::from(err).into_response(),
    };
    if let Some(event) = &existing {
        match db::user_can_access_child(&conn, user.family_id, user.id, &user.role, event.child_id).await {
            Ok(true) => {}
            Ok(false) => return AppError::NotFound.into_response(),
            Err(err) => return AppError::from(err).into_response(),
        }
    }
    let existing_child_name = match &existing {
        Some(event) => db::get_accessible_child(&conn, user.family_id, user.id, &user.role, event.child_id)
            .await
            .ok()
            .flatten()
            .map(|child| child.name)
            .unwrap_or_default(),
        None => String::new(),
    };
    let photo_name = db::get_event_photo(&conn, user.family_id, id)
        .await
        .ok()
        .flatten()
        .map(|a| a.stored_name);
    match db::delete_event(&conn, user.family_id, id).await {
        Ok(true) => {}
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    }
    // Remove the attachment row after the event row is gone so a failed event
    // delete cannot orphan the photo record. If the row was already removed
    // (for example by a foreign-key cascade), fall back to the name we read
    // before deletion, but only when no attachment row remains.
    let removed_photo_row = if photo_name.is_some() {
        db::delete_event_photo(&conn, user.family_id, id)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let photo_row_still_exists = if photo_name.is_some() && removed_photo_row.is_none() {
        db::get_event_photo(&conn, user.family_id, id)
            .await
            .ok()
            .flatten()
            .is_some()
    } else {
        false
    };
    if let Some(name) = photo_file_to_remove(photo_name, removed_photo_row, photo_row_still_exists) {
        crate::storage::delete_photo_file(&name);
    }
    push::cancel_for_event(&state.db, user.family_id, id, "superseded by delete").await;
    if let Some(deleted) = &existing {
        push::enqueue_for_event(
            &state.db,
            deleted,
            &existing_child_name,
            push::ACTION_DELETED,
            push::SOURCE_WEB,
            super::push::device_id_from_headers(&headers),
            auth::now_ts(),
        )
        .await;
    }

    let mode = query.mode.as_deref().unwrap_or("home");
    if mode == "reports" {
        if is_htmx(&headers) {
            let mut response = StatusCode::OK.into_response();
            set_header(&mut response, "hx-refresh", "true");
            return response;
        }
        let path = reports_redirect_target(query.date.as_deref(), query.q.as_deref());
        return Redirect::to(&path).into_response();
    }

    if mode == "redirect" {
        let target = safe_next(query.next.as_deref());
        return error_redirect(&state, &headers, &target);
    }

    if is_htmx(&headers) {
        let children = match db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await {
            Ok(children) => children,
            Err(err) => return AppError::from(err).into_response(),
        };
        let Some(child) = pick_selected_child(&children, &headers) else {
            return error_redirect(&state, &headers, "/app");
        };
        match home_content_partial(&state, &user, &child, &headers, Some(i18n::tr("events.log_deleted").as_str())).await {
            Ok(response) => response,
            Err(err) => err.into_response(),
        }
    } else {
        Redirect::to("/app").into_response()
    }
}

fn photo_file_to_remove(
    photo_name_before_delete: Option<String>,
    removed_row_name: Option<String>,
    row_still_exists: bool,
) -> Option<String> {
    match photo_name_before_delete {
        None => None,
        Some(name) => {
            if let Some(removed) = removed_row_name {
                Some(removed)
            } else if row_still_exists {
                None
            } else {
                Some(name)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::CurrentUser;
    use crate::db::Child;

    fn test_user() -> CurrentUser {
        CurrentUser {
            id: 1,
            family_id: 2,
            name: "Test".to_string(),
            email: "t@example.com".to_string(),
            role: crate::auth::ROLE_OWNER.to_string(),
            family_name: "Family".to_string(),
            invite_code: "abc".to_string(),
            units: "imperial".to_string(),
            tracked_kinds: crate::db::default_tracked_kinds(),
            day_start_hour: 0,
            initial: "T".to_string(),
        }
    }

    fn test_child() -> Child {
        Child {
            id: 3,
            family_id: 2,
            name: "Baby".to_string(),
            birth_date: "2025-01-01".to_string(),
            sleep_goal_day_minutes: None,
            sleep_goal_night_minutes: None,
            wake_window_override_minutes: None,
            sex: None,
            avatar_data_url: None,
            feed_interval_minutes: None,
            feed_goal_ml: None,
            medicine_interval_minutes: None,
        }
    }

    #[test]
    fn client_key_accepts_safe_ids_only() {
        assert_eq!(
            super::sanitize_client_key(Some("  abc12345-xyz  ")),
            Some("abc12345-xyz".to_string())
        );
        assert_eq!(super::sanitize_client_key(Some("short")), None);
        assert_eq!(super::sanitize_client_key(Some("bad key with spaces")), None);
        assert_eq!(super::sanitize_client_key(None), None);
    }

    fn test_event(kind: &str) -> Event {
        Event {
            id: 10,
            family_id: 2,
            child_id: 3,
            kind: kind.to_string(),
            started_at: 1_700_000_000,
            ended_at: None,
            amount_ml: None,
            duration_minutes: None,
            left_minutes: None,
            right_minutes: None,
            label: None,
            dose: None,
            subtype: None,
            note: None,
            weight_g: None,
            height_mm: None,
            head_mm: None,
            temperature_c: None,
            created_by: 1,
            created_at: 1_700_000_000,
            created_by_name: "Test".to_string(),
        }
    }

    #[test]
    fn ensure_kind_loggable_rejects_disabled_tracker() {
        let mut user = test_user();
        user.tracked_kinds = vec!["sleep".to_string(), "diaper".to_string()];
        let err = ensure_kind_loggable(&user, "bottle").unwrap_err();
        assert!(err.contains("turned off"));
        assert!(ensure_kind_loggable(&user, "sleep").is_ok());
        // Activity is always allowed (not a family toggle).
        assert!(ensure_kind_loggable(&user, "activity").is_ok());
    }

    #[test]
    fn duplicate_preserves_fields_and_resets_time() {
        let mut existing = test_event("bottle");
        existing.amount_ml = Some(120);
        existing.subtype = Some("formula".to_string());
        existing.note = Some("before bed".to_string());
        let user = test_user();
        let now = 1_800_000_000;
        let dup = duplicated_event(&existing, &user, now).expect("duplicate");
        assert_eq!(dup.family_id, user.family_id);
        assert_eq!(dup.child_id, existing.child_id);
        assert_eq!(dup.kind, "bottle");
        assert_eq!(dup.started_at, now);
        assert_eq!(dup.ended_at, None);
        assert_eq!(dup.amount_ml, Some(120));
        assert_eq!(dup.subtype.as_deref(), Some("formula"));
        assert_eq!(dup.note.as_deref(), Some("before bed"));
        assert_eq!(dup.created_by, user.id);
    }

    #[test]
    fn duplicate_sleep_preserves_duration_ending_now() {
        let mut existing = test_event("sleep");
        existing.started_at = 1_700_000_000;
        existing.ended_at = Some(1_700_003_600); // 1 hour
        let user = test_user();
        let now = 1_800_000_000;
        let dup = duplicated_event(&existing, &user, now).expect("duplicate");
        assert_eq!(dup.ended_at, Some(now));
        assert_eq!(dup.started_at, now - 3600);
    }

    #[test]
    fn duplicate_nursing_preserves_duration_ending_now() {
        let mut existing = test_event("nursing");
        existing.started_at = 1_700_000_000;
        existing.ended_at = Some(1_700_000_900); // original ended 15 min later
        existing.left_minutes = Some(10);
        existing.right_minutes = Some(5);
        let user = test_user();
        let now = 1_800_000_000;
        let dup = duplicated_event(&existing, &user, now).expect("duplicate");
        assert_eq!(dup.ended_at, Some(now));
        assert_eq!(dup.started_at, now - 15 * 60);
        assert_eq!(dup.left_minutes, Some(10));
        assert_eq!(dup.right_minutes, Some(5));
    }

    #[test]
    fn duplicate_open_sleep_is_rejected() {
        let existing = test_event("sleep");
        let user = test_user();
        let err = duplicated_event(&existing, &user, 1_800_000_000).unwrap_err();
        assert!(err.contains("open sleep"));
    }

    #[test]
    fn duplicate_nursing_with_zero_minutes_is_rejected() {
        let mut existing = test_event("nursing");
        existing.left_minutes = Some(0);
        existing.right_minutes = Some(0);
        let user = test_user();
        let err = duplicated_event(&existing, &user, 1_800_000_000).unwrap_err();
        assert!(err.contains("Add left or right minutes"));
    }

    #[test]
    fn duplicate_rejects_times_before_birth_date() {
        let mut existing = test_event("sleep");
        existing.started_at = 1_700_000_000;
        existing.ended_at = Some(1_700_086_400); // 24h duration
        let user = test_user();
        // Child was born 2025-01-01 (UTC offset 0 => earliest 1735689600).
        // Duplicating "now" at 1735690000 means start would be 1735603600, before birth.
        let child = test_child();
        let now = 1_735_690_000;
        let dup = duplicated_event(&existing, &user, now).expect("duplicate");
        let err = validate_duplicate_event_time(&dup, &child, 0, now).unwrap_err();
        assert!(err.contains("before the birth date"));
    }

    #[test]
    fn return_path_rejects_off_site_targets() {
        let headers = HeaderMap::new();
        assert_eq!(
            return_path(Some("/reports?date=2026-12-24"), &headers),
            "/reports?date=2026-12-24"
        );
        assert_eq!(return_path(Some("//evil.com"), &headers), "/app");
        assert_eq!(return_path(Some("/\\\\evil.com"), &headers), "/app");
        assert_eq!(return_path(Some("https://evil.com"), &headers), "/app");
        assert_eq!(return_path(Some("/app\\r\\nSet-Cookie: x=1"), &headers), "/app");
        assert_eq!(return_path(None, &headers), "/app");
    }

    #[test]
    fn nursing_manual_allows_recent_start_with_duration_extending_past_now() {
        // A caregiver can log a session that started recently and lasted longer
        // than the elapsed time so far (e.g. still in progress / just finished).
        // The start time is already validated; the duration should not be
        // rejected just because start+duration lands after "now".
        let now = 1_800_000_000_i64;
        let offset = 0_i32;
        let start_ts = now - 300; // started 5 minutes ago
        let start_str = crate::domain::format_local_input(start_ts, offset);
        let form = EventForm {
            kind: Some("nursing".to_string()),
            started_at: Some(start_str),
            left_minutes: Some("10".to_string()),
            right_minutes: Some("0".to_string()),
            ..Default::default()
        };
        let event = build_event(&form, "nursing", &test_user(), &test_child(), offset, now, true)
            .unwrap();
        assert_eq!(event.started_at, start_ts);
        assert_eq!(event.left_minutes, Some(10));
        assert_eq!(event.right_minutes, Some(0));
        assert_eq!(event.ended_at, Some(start_ts + 10 * 60));
    }

    #[test]
    fn nursing_manual_allows_estimated_duration_that_ends_well_after_now() {
        // Realistic in-progress case: started 2 minutes ago, caregiver logs an
        // estimated 20 minute session. The derived end is 18 minutes in the
        // future, which must be accepted (start is valid; duration is an estimate).
        let now = 1_800_000_000_i64;
        let offset = 0_i32;
        let start_ts = now - 120; // started 2 minutes ago
        let start_str = crate::domain::format_local_input(start_ts, offset);
        let form = EventForm {
            kind: Some("nursing".to_string()),
            started_at: Some(start_str),
            left_minutes: Some("15".to_string()),
            right_minutes: Some("5".to_string()),
            ..Default::default()
        };
        let event = build_event(&form, "nursing", &test_user(), &test_child(), offset, now, true)
            .unwrap();
        assert_eq!(event.started_at, start_ts);
        assert_eq!(event.left_minutes, Some(15));
        assert_eq!(event.right_minutes, Some(5));
        assert_eq!(event.ended_at, Some(start_ts + 20 * 60));
    }

    #[test]
    fn nursing_manual_accepts_valid_times() {
        let now = 1_800_000_000_i64;
        let offset = 0_i32;
        let start_ts = now - 3600;
        let start_str = crate::domain::format_local_input(start_ts, offset);
        let form = EventForm {
            kind: Some("nursing".to_string()),
            started_at: Some(start_str),
            left_minutes: Some("10".to_string()),
            right_minutes: Some("5".to_string()),
            ..Default::default()
        };
        let event = build_event(&form, "nursing", &test_user(), &test_child(), offset, now, true)
            .unwrap();
        assert_eq!(event.kind, "nursing");
        assert_eq!(event.left_minutes, Some(10));
        assert_eq!(event.right_minutes, Some(5));
        assert_eq!(event.ended_at, Some(start_ts + 15 * 60));
    }

    #[test]
    fn bottle_rejects_amount_that_rounds_to_zero_ml() {
        let now = 1_800_000_000_i64;
        let offset = 0_i32;
        let at = crate::domain::format_local_input(now - 60, offset);
        let form = EventForm {
            kind: Some("bottle".to_string()),
            at: Some(at),
            amount: Some("0.01".to_string()), // imperial oz -> 0 ml after rounding
            subtype: Some("formula".to_string()),
            ..Default::default()
        };
        let err = build_event(&form, "bottle", &test_user(), &test_child(), offset, now, true)
            .unwrap_err();
        assert!(err.contains("greater than zero"), "unexpected error: {err}");
    }

    #[test]
    fn pumping_rejects_amount_that_rounds_to_zero_ml() {
        let now = 1_800_000_000_i64;
        let offset = 0_i32;
        let at = crate::domain::format_local_input(now - 60, offset);
        let form = EventForm {
            kind: Some("pumping".to_string()),
            at: Some(at),
            amount: Some("0.01".to_string()), // imperial oz -> 0 ml after rounding
            ..Default::default()
        };
        let err = build_event(&form, "pumping", &test_user(), &test_child(), offset, now, true)
            .unwrap_err();
        assert!(err.contains("greater than zero"), "unexpected error: {err}");
    }

    #[test]
    fn creatable_kind_accepts_activity_and_nursing() {
        assert!(super::creatable_kind("nursing"));
        assert!(super::creatable_kind("activity"));
        assert!(!super::creatable_kind("bogus"));
    }

    #[test]
    fn activity_event_is_accepted_without_tracked_kind() {
        let now = 1_800_000_000_i64;
        let offset = 0_i32;
        let at = crate::domain::format_local_input(now - 60, offset);
        let form = EventForm {
            kind: Some("activity".to_string()),
            at: Some(at),
            label: Some("Tummy time".to_string()),
            ..Default::default()
        };
        let event = build_event(&form, "activity", &test_user(), &test_child(), offset, now, true)
            .unwrap();
        assert_eq!(event.kind, "activity");
        assert_eq!(event.label.as_deref(), Some("Tummy time"));
    }

    #[test]
    fn photo_file_to_remove_uses_fallback_when_row_already_gone() {
        assert_eq!(
            super::photo_file_to_remove(Some("a.jpg".to_string()), None, false),
            Some("a.jpg".to_string())
        );
        assert_eq!(
            super::photo_file_to_remove(Some("a.jpg".to_string()), Some("a.jpg".to_string()), false),
            Some("a.jpg".to_string())
        );
        assert_eq!(
            super::photo_file_to_remove(Some("a.jpg".to_string()), None, true),
            None
        );
        assert_eq!(super::photo_file_to_remove(None, None, false), None);
    }

    #[test]
    fn nursing_rejects_end_time_in_future() {
        let now = 1_800_000_000_i64;
        let offset = 0_i32;
        let start = crate::domain::format_local_input(now - 60, offset);
        let form = EventForm {
            kind: Some("nursing".to_string()),
            started_at: Some(start),
            left_minutes: Some("120".to_string()),
            right_minutes: Some("0".to_string()),
            ..Default::default()
        };
        let err = build_event(&form, "nursing", &test_user(), &test_child(), offset, now, true)
            .unwrap_err();
        assert!(
            err.contains("cannot be in the future"),
            "unexpected error: {err}"
        );

        // A nursing that ends in the past is accepted.
        let past_start = crate::domain::format_local_input(now - 3600, offset);
        let ok_form = EventForm {
            kind: Some("nursing".to_string()),
            started_at: Some(past_start),
            left_minutes: Some("10".to_string()),
            right_minutes: Some("5".to_string()),
            ..Default::default()
        };
        let event = build_event(&form, "nursing", &test_user(), &test_child(), offset, now, true);
        assert!(event.is_err()); // sanity: the bad one is still bad
        let event = build_event(&ok_form, "nursing", &test_user(), &test_child(), offset, now, true)
            .unwrap();
        assert_eq!(event.started_at, now - 3600);
        assert_eq!(event.ended_at, Some(now - 3600 + 15 * 60));
        assert_eq!(event.left_minutes, Some(10));
        assert_eq!(event.right_minutes, Some(5));
    }

    #[test]
    fn reports_redirect_target_validates_date_and_encodes_query() {
        assert_eq!(
            super::reports_redirect_target(Some("2026-12-30"), Some("  bottle note  ")),
            "/reports?date=2026-12-30&q=bottle+note"
        );
        assert_eq!(
            super::reports_redirect_target(Some("not-a-date"), Some("milk")),
            "/reports?q=milk"
        );
        assert_eq!(
            super::reports_redirect_target(None, None),
            "/reports"
        );
        assert_eq!(
            super::reports_redirect_target(Some("2026-12-30"), Some("   ")),
            "/reports?date=2026-12-30"
        );
        assert_eq!(
            super::reports_redirect_target(Some(""), Some("q")),
            "/reports?q=q"
        );
    }
}
