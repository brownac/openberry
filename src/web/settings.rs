use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Extension,
};
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};

use super::error::{render, AppError};
use super::helpers::{
    append_header, clear_child_cookie, maybe_fragment, pick_selected_child, secured, tracker_title,
};
use super::home::validate_child_profile;
use super::import::import_job_views;
use super::AppState;
use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::db;
use crate::domain::{self, child_views, local_date, tz_offset};
use crate::passkeys;
use crate::push;

#[derive(Clone, Debug, Serialize)]
struct MemberChildAccessView {
    id: i64,
    name: String,
    checked: bool,
}

#[derive(Clone, Debug, Serialize)]
struct MemberView {
    id: i64,
    name: String,
    email: String,
    initial: String,
    is_you: bool,
    role: String,
    role_label: String,
    access_restricted: bool,
    access_summary: String,
    access_children: Vec<MemberChildAccessView>,
    can_manage_access: bool,
}

#[derive(Clone, Debug, Serialize)]
struct TrackingOptionView {
    kind: String,
    title: String,
    description: String,
    enabled: bool,
}

#[derive(Clone, Debug, Serialize)]
struct ConnectionView {
    id: i64,
    name: String,
    scope_label: String,
    detail: String,
}

#[derive(Clone, Debug, Serialize)]
struct DayStartOptionView {
    value: u32,
    label: String,
    selected: bool,
}

#[derive(Clone, Debug, Serialize)]
struct SettingsView {
    members: Vec<MemberView>,
    children: Vec<domain::ChildView>,
    is_metric: bool,
    day_start_hour: u32,
    day_start_label: String,
    day_start_options: Vec<DayStartOptionView>,
    can_manage_family: bool,
    can_write: bool,
    my_role_label: String,
    tracking_options: Vec<TrackingOptionView>,
    connections: Vec<ConnectionView>,
    passkeys: Vec<passkeys::PasskeyView>,
    error: String,
    notice: String,
}

fn connection_views(grants: Vec<crate::oauth::GrantSummary>, now: i64) -> Vec<ConnectionView> {
    grants
        .into_iter()
        .map(|grant| {
            let scope_label = i18n::tr(match grant.scope.as_str() {
                "read write" => "settings.scope_read_write",
                "write" => "settings.scope_write",
                _ => "settings.scope_read",
            });
            let last_used = grant
                .last_used_at
                .map(|ts| {
                    i18n::trf(
                        "settings.last_used_when",
                        &[("when", domain::time_ago(ts, now))],
                    )
                })
                .unwrap_or_else(|| i18n::tr("settings.not_used_yet"));
            let days_left = ((grant.refresh_expires_at - now).max(0) + 86399) / 86400;
            let detail = i18n::trf(
                "settings.last_used_access_renews_silently_disconnects_in_days_d_if_unused",
                &[
                    ("last_used", last_used),
                    ("days", days_left.to_string()),
                ],
            );
            ConnectionView {
                id: grant.id,
                name: grant.client_name,
                scope_label,
                detail,
            }
        })
        .collect()
}

fn tracking_option_views(user: &CurrentUser) -> Vec<TrackingOptionView> {
    db::TRACKABLE_KINDS
        .iter()
        .map(|kind| {
            let description = i18n::tr(match *kind {
                "sleep" => "settings.tracker_sleep_description",
                "nursing" => "settings.tracker_nursing_description",
                "bottle" => "settings.tracker_bottle_description",
                "diaper" => "settings.tracker_diaper_description",
                "pumping" => "settings.tracker_pumping_description",
                "solids" => "settings.tracker_solids_description",
                "growth" => "settings.tracker_growth_description",
                "medicine" => "settings.tracker_medicine_description",
                "temperature" => "settings.tracker_temperature_description",
                "vaccination" => "settings.tracker_vaccination_description",
                "milestone" => "settings.tracker_milestone_description",
                _ => "",
            });
            TrackingOptionView {
                kind: kind.to_string(),
                title: tracker_title(kind).to_string(),
                description: description.to_string(),
                enabled: user.tracks(kind),
            }
        })
        .collect()
}

fn day_start_option_views(current: u32) -> Vec<DayStartOptionView> {
    db::DAY_START_HOUR_CHOICES
        .iter()
        .map(|&hour| DayStartOptionView {
            value: hour,
            label: db::day_start_hour_label(hour).to_string(),
            selected: hour == current,
        })
        .collect()
}

pub(super) async fn render_settings_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    error: &str,
    notice: &str,
    status: StatusCode,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let all_children = db::list_children(&conn, user.family_id).await?;
    let members_raw = db::list_members(&conn, user.family_id).await?;
    let mut members: Vec<MemberView> = Vec::new();
    for member in members_raw {
        let restricted = db::child_access_is_restricted(&conn, user.family_id, member.id).await?;
        let grants = if restricted {
            db::list_child_access_grants(&conn, user.family_id, member.id).await?
        } else {
            Vec::new()
        };
        let access_children = all_children
            .iter()
            .map(|child| MemberChildAccessView {
                id: child.id,
                name: child.name.clone(),
                checked: !restricted || grants.iter().any(|id| *id == child.id),
            })
            .collect::<Vec<_>>();
        let access_summary = if member.role == crate::auth::ROLE_OWNER {
            i18n::tr("settings.child_access_all_children_owner")
        } else if !restricted {
            i18n::tr("settings.child_access_all_children")
        } else {
            let names: Vec<String> = all_children
                .iter()
                .filter(|child| grants.iter().any(|id| *id == child.id))
                .map(|child| child.name.clone())
                .collect();
            if names.is_empty() {
                i18n::tr("settings.child_access_no_children")
            } else {
                names.join(", ")
            }
        };
        let is_you = member.id == user.id;
        members.push(MemberView {
            id: member.id,
            initial: auth::social_initial(&member.name),
            is_you,
            role_label: auth::role_label(&member.role).to_string(),
            access_restricted: restricted,
            access_summary,
            can_manage_access: user.is_owner() && !is_you && member.role != crate::auth::ROLE_OWNER,
            access_children,
            role: member.role,
            name: member.name,
            email: member.email,
        });
    }
    let children_raw = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let selected = pick_selected_child(&children_raw, headers);
    let children = child_views(
        &children_raw,
        selected.as_ref().map(|child| child.id),
        offset,
        now,
        user.is_metric(),
    );
    let selected_view = selected
        .as_ref()
        .and_then(|child| children.iter().find(|view| view.id == child.id).cloned());
    let today_date = local_date(now, offset).format("%Y-%m-%d").to_string();
    let (import_jobs, import_jobs_active) = import_job_views(&conn, &user, now).await?;
    let grants = crate::oauth::list_grants_for_user(&state.db, user.id)
        .await
        .map_err(AppError::Internal)?;
    let connections = connection_views(grants, now);
    let passkeys = passkeys::list_passkeys_for_user(&conn, user.id)
        .await
        .map_err(AppError::Internal)?;
    let mcp_url = format!("{}/mcp", crate::oauth::base_url(headers));
    let ctx = context! {
        title => "common.settings",
        active_nav => "settings",
        user => Serde(user),
        children => Serde(children.clone()),
        selected_child => Serde(selected_view),
        settings => Serde(SettingsView {
            members,
            children,
            is_metric: user.is_metric(),
            day_start_hour: user.day_start_hour(),
            day_start_label: db::day_start_hour_label(user.day_start_hour()).to_string(),
            day_start_options: day_start_option_views(user.day_start_hour()),
            can_manage_family: user.is_owner(),
            can_write: user.can_write(),
            my_role_label: user.role_label().to_string(),
            tracking_options: tracking_option_views(user),
            connections,
            passkeys,
            error: error.to_string(),
            notice: notice.to_string(),
        }),
        mcp_url => mcp_url,
        import_jobs => Serde(import_jobs),
        import_jobs_active => import_jobs_active,
        today_date => today_date,
        app_version => crate::version::VERSION,
    };
    let html = maybe_fragment(headers, render(state, "settings.html", ctx)?);
    Ok((status, Html(html)).into_response())
}

pub(super) async fn settings_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    match render_settings_page(&state, &user, &headers, "", "", StatusCode::OK).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

#[derive(Deserialize, Default)]
pub(super) struct UserNameForm {
    name: Option<String>,
}

pub(super) async fn update_user_name(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<UserNameForm>,
) -> Response {
    let name = form.name.unwrap_or_default();
    match auth::update_user_name(&state.db, &user, &name).await {
        Ok(()) => Redirect::to("/settings").into_response(),
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

#[derive(Deserialize, Default)]
pub(super) struct FamilyNameForm {
    name: Option<String>,
}

pub(super) async fn update_family_name(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<FamilyNameForm>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let name = form.name.unwrap_or_default();
    match auth::update_family_name(&state.db, &user, &name).await {
        Ok(()) => Redirect::to("/settings").into_response(),
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

#[derive(Deserialize, Default)]
pub(super) struct PasswordForm {
    current_password: Option<String>,
    new_password: Option<String>,
    confirm_password: Option<String>,
}

pub(super) async fn change_password(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> Response {
    let current = form.current_password.unwrap_or_default();
    let new = form.new_password.unwrap_or_default();
    let confirm = form.confirm_password.unwrap_or_default();
    let token = auth::session_token(&headers);
    let result = if new != confirm {
        Err(i18n::tr("settings.new_passwords_do_not_match"))
    } else {
        auth::update_password(&state.db, &user, &current, &new, token.as_deref()).await
    };
    match result {
        Ok(()) => Redirect::to("/settings#account").into_response(),
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        }
    }
}

#[derive(Deserialize, Default)]
pub(super) struct ChildEditForm {
    name: Option<String>,
    birth_date: Option<String>,
    sleep_goal_day_hours: Option<String>,
    sleep_goal_night_hours: Option<String>,
    wake_window_override_minutes: Option<String>,
    feed_interval_hours: Option<String>,
    medicine_interval_hours: Option<String>,
    feed_goal: Option<String>,
    sex: Option<String>,
    avatar_data_url: Option<String>,
    remove_avatar: Option<String>,
}

pub(super) async fn update_child(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(child_id): Path<i64>,
    Form(form): Form<ChildEditForm>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let today = local_date(auth::now_ts(), tz_offset(&headers));
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let existing = match db::get_accessible_child(&conn, user.family_id, user.id, &user.role, child_id).await {
        Ok(Some(child)) => child,
        Ok(None) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    };
    let (name, birth_date) = match validate_child_profile(
        form.name.as_deref().unwrap_or_default(),
        form.birth_date.as_deref().unwrap_or_default(),
        today,
    ) {
        Ok(values) => values,
        Err(message) => {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                &message,
                "",
                StatusCode::BAD_REQUEST,
            )
            .await
            {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        }
    };
    if birth_date != existing.birth_date {
        let Some(new_birth_date) = domain::parse_date(&birth_date) else {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                &i18n::tr("home.enter_a_valid_birth_date"),
                "",
                StatusCode::BAD_REQUEST,
            )
            .await
            {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        };
        let (birth_start, _) = domain::day_bounds(new_birth_date, tz_offset(&headers));
        match db::earliest_event_started_at(&conn, user.family_id, child_id).await {
            Ok(Some(earliest_started_at)) if earliest_started_at < birth_start => {
                return match render_settings_page(
                    &state,
                    &user,
                    &headers,
                    &i18n::tr("settings.birth_date_cannot_be_after_existing_logs"),
                    "",
                    StatusCode::BAD_REQUEST,
                )
                .await
                {
                    Ok(response) => response,
                    Err(err) => err.into_response(),
                };
            }
            Ok(_) => {}
            Err(err) => return AppError::from(err).into_response(),
        }
    }
    // A missing field keeps the saved value; an empty field clears it.
    let day_hours = form.sleep_goal_day_hours.unwrap_or_else(|| {
        existing
            .sleep_goal_day_minutes
            .map(domain::minutes_to_hours_input)
            .unwrap_or_default()
    });
    let night_hours = form.sleep_goal_night_hours.unwrap_or_else(|| {
        existing
            .sleep_goal_night_minutes
            .map(domain::minutes_to_hours_input)
            .unwrap_or_default()
    });
    let wake_minutes = form.wake_window_override_minutes.unwrap_or_else(|| {
        existing
            .wake_window_override_minutes
            .map(|minutes| minutes.to_string())
            .unwrap_or_default()
    });
    let sleep_plan = match domain::parse_sleep_plan(&day_hours, &night_hours, &wake_minutes) {
        Ok(plan) => plan,
        Err(message) => {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                &message,
                "",
                StatusCode::BAD_REQUEST,
            )
            .await
            {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        }
    };
    // A missing field keeps the saved value; an empty field clears it.
    let feed_interval_hours = form.feed_interval_hours.unwrap_or_else(|| {
        existing
            .feed_interval_minutes
            .filter(|m| *m > 0)
            .map(domain::feed_interval_hours_input)
            .unwrap_or_default()
    });
    let feed_interval_minutes = match domain::parse_feed_interval_hours(&feed_interval_hours) {
        Ok(value) => value,
        Err(message) => {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                &message,
                "",
                StatusCode::BAD_REQUEST,
            )
            .await
            {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        }
    };
    // A missing field keeps the saved value; an empty field clears it.
    let medicine_interval_hours = form.medicine_interval_hours.unwrap_or_else(|| {
        existing
            .medicine_interval_minutes
            .filter(|m| *m > 0)
            .map(domain::medicine_interval_hours_input)
            .unwrap_or_default()
    });
    let medicine_interval_minutes = match domain::parse_medicine_interval_hours(&medicine_interval_hours) {
        Ok(value) => value,
        Err(message) => {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                &message,
                "",
                StatusCode::BAD_REQUEST,
            )
            .await
            {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        }
    };
    // A missing field keeps the saved value; an empty field clears it.
    let feed_goal_raw = form
        .feed_goal
        .unwrap_or_else(|| domain::feed_goal_input(existing.feed_goal_ml, user.is_metric()));
    let feed_goal_ml = match domain::parse_feed_goal_input(&feed_goal_raw, user.is_metric()) {
        Ok(value) => value,
        Err(message) => {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                &message,
                "",
                StatusCode::BAD_REQUEST,
            )
            .await
            {
                Ok(response) => response,
                Err(err) => err.into_response(),
            };
        }
    };
    let sex_change = match form.sex.as_deref() {
        Some(raw) => match domain::parse_child_sex(raw) {
            Ok(sex) => Some(sex.map(str::to_string)),
            Err(message) => {
                return match render_settings_page(
                    &state,
                    &user,
                    &headers,
                    &message,
                    "",
                    StatusCode::BAD_REQUEST,
                )
                .await
                {
                    Ok(response) => response,
                    Err(err) => err.into_response(),
                };
            }
        },
        None => None,
    };
    let avatar_change = match form
        .avatar_data_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => match domain::validate_avatar_data_url(raw) {
            Ok(url) => Some(url),
            Err(message) => {
                return match render_settings_page(
                    &state,
                    &user,
                    &headers,
                    &message,
                    "",
                    StatusCode::BAD_REQUEST,
                )
                .await
                {
                    Ok(response) => response,
                    Err(err) => err.into_response(),
                };
            }
        },
        None if form.remove_avatar.is_some() => Some(None),
        None => None,
    };
    match db::update_child(&conn, user.family_id, child_id, &name, &birth_date).await {
        Ok(true) => {}
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    }
    match db::update_child_sleep_plan(
        &conn,
        user.family_id,
        child_id,
        sleep_plan.day_goal_minutes,
        sleep_plan.night_goal_minutes,
        sleep_plan.wake_window_override_minutes,
    )
    .await
    {
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
        Ok(true) => {}
    }
    match db::update_child_feed_interval(&conn, user.family_id, child_id, feed_interval_minutes).await {
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
        Ok(true) => {}
    }
    match db::update_child_medicine_interval(&conn, user.family_id, child_id, medicine_interval_minutes).await {
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
        Ok(true) => {}
    }
    match db::update_child_feed_goal(&conn, user.family_id, child_id, feed_goal_ml).await {
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
        Ok(true) => {}
    }
    if let Some(sex) = sex_change {
        match db::update_child_sex(&conn, user.family_id, child_id, sex.as_deref()).await {
            Ok(true) => {}
            Ok(false) => return AppError::NotFound.into_response(),
            Err(err) => return AppError::from(err).into_response(),
        }
    }
    if let Some(avatar) = avatar_change {
        match db::update_child_avatar(&conn, user.family_id, child_id, avatar.as_deref()).await {
            Ok(true) => {}
            Ok(false) => return AppError::NotFound.into_response(),
            Err(err) => return AppError::from(err).into_response(),
        }
    }
    Redirect::to("/settings#family").into_response()
}

pub(super) async fn delete_child(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(child_id): Path<i64>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    match db::user_can_access_child(&conn, user.family_id, user.id, &user.role, child_id).await {
        Ok(true) => {}
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    }
    let children = match db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await {
        Ok(children) => children,
        Err(err) => return AppError::from(err).into_response(),
    };
    let selected = pick_selected_child(&children, &headers);
    let attachment_names = db::list_child_attachment_names(&conn, user.family_id, child_id)
        .await
        .unwrap_or_default();
    let deleted = match db::delete_child(&conn, user.family_id, child_id).await {
        Ok(deleted) => deleted,
        Err(err) => return AppError::from(err).into_response(),
    };
    if !deleted {
        return AppError::NotFound.into_response();
    }
    for name in attachment_names {
        crate::storage::delete_photo_file(&name);
    }

    let mut response = Redirect::to("/settings#family").into_response();
    if selected.as_ref().is_some_and(|child| child.id == child_id) {
        append_header(&mut response, "set-cookie", &clear_child_cookie());
    }
    response
}

#[derive(Deserialize, Default)]
pub(super) struct DayStartForm {
    day_start_hour: Option<i64>,
}

pub(super) async fn update_day_start_hour(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<DayStartForm>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let hour = form.day_start_hour.unwrap_or(0);
    match auth::update_day_start_hour(&state.db, &user, hour).await {
        Ok(_) => Redirect::to("/settings").into_response(),
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

#[derive(Deserialize, Default)]
pub(super) struct UnitsForm {
    units: Option<String>,
}

pub(super) async fn update_units(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<UnitsForm>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let units = form.units.unwrap_or_default();
    match auth::update_units(&state.db, &user, &units).await {
        Ok(()) => Redirect::to("/settings").into_response(),
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

fn url_decode_form_component(s: &str) -> String {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let h = (bytes[i + 1] as char).to_digit(16);
                let l = (bytes[i + 2] as char).to_digit(16);
                if let (Some(h), Some(l)) = (h, l) {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Extracts all `tracked=` values from a urlencoded form body. We parse this
/// manually because HTML checkboxes submit the same key multiple times (one per
/// checked box), which serde_urlencoded rejects as a duplicate field.
fn parse_tracked_form(body: &str) -> Vec<String> {
    let mut tracked = Vec::new();
    for pair in body.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if url_decode_form_component(key) == "tracked" {
            let value = url_decode_form_component(value);
            if !value.is_empty() {
                tracked.push(value);
            }
        }
    }
    tracked
}

pub(super) async fn update_tracking(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let tracked = parse_tracked_form(&body);
    match auth::update_tracked_kinds(&state.db, &user, &tracked).await {
        Ok(stored) => {
            // Turning a tracker off cancels timers for sleep/nursing and drops
            // pending push deliveries for the disabled kind so caregivers do
            // not get notifications for logs they chose to hide.
            let now_on: Vec<String> = db::parse_tracked_kinds(&stored);
            let disabled: Vec<String> = user
                .tracked_kinds
                .iter()
                .filter(|kind| !now_on.iter().any(|on| on == *kind))
                .cloned()
                .collect();
            let sleep_off = disabled.iter().any(|kind| kind == "sleep");
            let nursing_off = disabled.iter().any(|kind| kind == "nursing");
            if !disabled.is_empty() {
                if let Ok(conn) = state.db.conn() {
                    for kind in &disabled {
                        let reason = format!("{kind} tracker disabled");
                        let _ = crate::push::cancel_pending_for_kind(
                            &conn,
                            user.family_id,
                            kind,
                            &reason,
                        )
                        .await;
                    }
                    if sleep_off || nursing_off {
                        if let Ok(children) = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await {
                            for child in &children {
                                if sleep_off {
                                    if let Ok(Some(active)) =
                                        db::active_sleep(&conn, user.family_id, child.id).await
                                    {
                                        push::cancel_for_event(
                                            &state.db,
                                            user.family_id,
                                            active.id,
                                            "sleep tracker disabled",
                                        )
                                        .await;
                                    }
                                    let _ =
                                        db::delete_open_sleeps(&conn, user.family_id, child.id)
                                            .await;
                                }
                                if nursing_off {
                                    if let Ok(Some(session)) =
                                        db::active_nursing(&conn, user.family_id, child.id).await
                                    {
                                        let needle = format!(
                                            ":nursing:{}:{}:{}",
                                            child.id,
                                            session.started_at,
                                            push::ACTION_STARTED
                                        );
                                        let _ = push::cancel_pending_for_dedupe_contains(
                                            &state.db,
                                            &needle,
                                            "nursing tracker disabled",
                                        )
                                        .await;
                                    }
                                    let _ = db::delete_nursing_for_child(
                                        &conn,
                                        user.family_id,
                                        child.id,
                                    )
                                    .await;
                                }
                            }
                        }
                    }
                }
            }
            Redirect::to("/settings").into_response()
        }
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

#[derive(Deserialize, Default)]
pub(super) struct DeleteAccountForm {
    password: Option<String>,
}

pub(super) async fn delete_account(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<DeleteAccountForm>,
) -> Response {
    let password = form.password.unwrap_or_default();
    match auth::delete_account(&state.db, &user, &password).await {
        Ok((_scope, family_photo_files)) => {
            // Files are returned only for a whole-family delete and were
            // captured before the DB rows were removed.
            for name in family_photo_files {
                crate::storage::delete_photo_file(&name);
            }
            let mut response = Redirect::to("/login").into_response();
            append_header(
                &mut response,
                "set-cookie",
                &auth::clear_session_cookie(secured(&state, &headers)),
            );
            append_header(&mut response, "set-cookie", &clear_child_cookie());
            response
        }
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

#[derive(Deserialize, Default)]
pub(super) struct RoleForm {
    role: Option<String>,
}

pub(super) async fn update_member_role(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(member_id): Path<i64>,
    Form(form): Form<RoleForm>,
) -> Response {
    let role = form.role.unwrap_or_default();
    match auth::update_member_role(&state.db, &user, member_id, &role).await {
        Ok(()) => Redirect::to("/settings#family").into_response(),
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

pub(super) async fn remove_member(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(member_id): Path<i64>,
) -> Response {
    match auth::remove_member(&state.db, &user, member_id).await {
        Ok(()) => Redirect::to("/settings#family").into_response(),
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

#[derive(Deserialize, Default)]
pub(super) struct JoinForm {
    invite_code: Option<String>,
}

pub(super) async fn join_family(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<JoinForm>,
) -> Response {
    let code = form.invite_code.unwrap_or_default();
    match auth::join_family(&state.db, &user, &code).await {
        Ok(()) => {
            let mut response = Redirect::to("/app").into_response();
            append_header(&mut response, "set-cookie", &clear_child_cookie());
            response
        }
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

pub(super) async fn update_member_access(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(member_id): Path<i64>,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    if !user.is_owner() {
        return AppError::Forbidden(i18n::tr("settings.only_a_family_owner_can_manage_child_access")).into_response();
    }
    if member_id == user.id {
        return AppError::BadRequest(i18n::tr("settings.you_cannot_change_your_own_child_access")).into_response();
    }

    let mut access_mode = "all".to_string();
    let mut child_ids: Vec<i64> = Vec::new();
    for (k, v) in pairs {
        if k == "access_mode" {
            access_mode = v;
        } else if k == "child_id" {
            if let Ok(id) = v.parse::<i64>() {
                if !child_ids.contains(&id) {
                    child_ids.push(id);
                }
            }
        }
    }

    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let Some(target_role) = (match db::member_role_for_family(&conn, user.family_id, member_id).await {
        Ok(v) => v,
        Err(err) => return AppError::from(err).into_response(),
    }) else {
        return AppError::NotFound.into_response();
    };
    if target_role == crate::auth::ROLE_OWNER {
        return AppError::BadRequest(i18n::tr("settings.owners_always_have_access_to_all_children")).into_response();
    }

    let all_children = match db::list_children(&conn, user.family_id).await {
        Ok(v) => v,
        Err(err) => return AppError::from(err).into_response(),
    };
    let valid_ids: std::collections::BTreeSet<i64> = all_children.iter().map(|c| c.id).collect();
    if child_ids.iter().any(|id| !valid_ids.contains(id)) {
        return AppError::BadRequest(i18n::tr("settings.unknown_child_selected")).into_response();
    }

    let restricted_ids: Vec<i64> = if access_mode == "selected" {
        all_children
            .iter()
            .filter(|c| child_ids.iter().any(|id| *id == c.id))
            .map(|c| c.id)
            .collect()
    } else {
        Vec::new()
    };
    if access_mode == "selected" && restricted_ids.is_empty() {
        return AppError::BadRequest(i18n::tr(
            "settings.select_at_least_one_child_or_all_children",
        ))
        .into_response();
    }

    if let Err(err) = db::set_child_access(&conn, user.family_id, member_id, &restricted_ids, auth::now_ts()).await {
        return AppError::from(err).into_response();
    }

    // Keep push subscriptions consistent: an empty child filter means all
    // children in the family, so restricted caregivers get an explicit list of
    // the children they can access instead.
    if access_mode == "selected" {
        let allowed: std::collections::BTreeSet<i64> = restricted_ids.iter().copied().collect();
        let allowed_csv = restricted_ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        if let Ok(mut rows) = conn
            .query(
                "SELECT id, child_ids FROM push_subscriptions WHERE family_id = ?1 AND user_id = ?2",
                libsql::params![user.family_id, member_id],
            )
            .await
        {
            while let Ok(Some(row)) = rows.next().await {
                let sub_id: i64 = row.get(0).unwrap_or_default();
                let raw: String = row.get::<String>(1).unwrap_or_default();
                let filtered: Vec<String> = raw
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .filter(|v| v.parse::<i64>().ok().map(|id| allowed.contains(&id)).unwrap_or(false))
                    .map(|v| v.to_string())
                    .collect();
                let new_raw = if raw.trim().is_empty() || filtered.is_empty() {
                    allowed_csv.clone()
                } else {
                    filtered.join(",")
                };
                if new_raw != raw {
                    let _ = conn
                        .execute(
                            "UPDATE push_subscriptions SET child_ids = ?1 WHERE id = ?2",
                            libsql::params![new_raw, sub_id],
                        )
                        .await;
                }
            }
        }
        // Cancel pending deliveries for disallowed children for this user.
        if restricted_ids.is_empty() {
            let _ = conn
                .execute(
                    "UPDATE push_deliveries SET status = 'cancelled', last_error = 'child access removed'
                     WHERE family_id = ?1 AND user_id = ?2 AND status IN ('pending','sending')",
                    libsql::params![user.family_id, member_id],
                )
                .await;
        } else {
            // Cancel for children not in allowed set.
            let mut rows_res = conn
                .query(
                    "SELECT id, child_id FROM push_deliveries WHERE family_id = ?1 AND user_id = ?2 AND status IN ('pending','sending')",
                    libsql::params![user.family_id, member_id],
                )
                .await;
            if let Ok(ref mut rows) = rows_res {
                while let Ok(Some(row)) = rows.next().await {
                    let delivery_id: i64 = row.get(0).unwrap_or_default();
                    let child_id: i64 = row.get(1).unwrap_or_default();
                    if !allowed.contains(&child_id) {
                        let _ = conn
                            .execute(
                                "UPDATE push_deliveries SET status = 'cancelled', last_error = 'child access removed' WHERE id = ?1",
                                [delivery_id],
                            )
                            .await;
                    }
                }
            }
        }
    }

    let notice = i18n::tr("settings.child_access_updated");
    match render_settings_page(&state, &user, &headers, "", &notice, StatusCode::OK).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_tracked_form;

    #[test]
    fn tracking_form_accepts_one_many_or_none() {
        assert_eq!(
            parse_tracked_form("tracked=sleep"),
            vec!["sleep".to_string()]
        );
        assert_eq!(
            parse_tracked_form("tracked=sleep&tracked=diaper&tracked=bottle"),
            vec![
                "sleep".to_string(),
                "diaper".to_string(),
                "bottle".to_string()
            ]
        );
        assert!(parse_tracked_form("").is_empty());
        assert!(parse_tracked_form("other=1").is_empty());
    }
}
