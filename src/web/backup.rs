use axum::{
    extract::{Form, Multipart, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    Extension,
};
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};

use super::error::{render, AppError};
use super::helpers::{
    append_header, clear_child_cookie, pick_selected_child, set_header,
};
use super::settings::render_settings_page;
use super::AppState;
use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::backup::{self, BackupSnapshot, RestoreSummary};
use crate::db;
use crate::domain::{child_views, tz_offset};

#[derive(Clone, Debug, Serialize)]
struct BackupReviewView {
    token: String,
    family_name: String,
    units_label: String,
    child_count: usize,
    event_count: usize,
    children: Vec<backup::BackupPreviewChild>,
    current_children: usize,
    error: String,
    ttl_note: String,
}

pub(super) async fn export_backup(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    // Full-family backup includes all children. Restricted caregivers must not
    // receive data for children they don't have access to.
    let restricted = match db::child_access_is_restricted(&conn, user.family_id, user.id).await {
        Ok(v) => v,
        Err(err) => return AppError::from(err).into_response(),
    };
    if restricted && !user.is_owner() {
        return AppError::Forbidden(i18n::tr("backup.full_family_backup_not_available_for_restricted_access")).into_response();
    }
    let snapshot = match backup::build_snapshot(&conn, &user).await {
        Ok(snapshot) => snapshot,
        Err(message) => return AppError::Internal(message).into_response(),
    };
    let body = match serde_json::to_string_pretty(&snapshot) {
        Ok(body) => body,
        Err(err) => return AppError::Internal(format!("could not encode backup: {err}")).into_response(),
    };
    let date = chrono::Utc::now().format("%Y%m%d").to_string();
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(
        &mut response,
        "content-disposition",
        &format!("attachment; filename=\"openberry-backup-{date}.json\""),
    );
    set_header(&mut response, "cache-control", "no-store");
    response
}

async fn read_backup_upload(mut multipart: Multipart) -> Result<BackupSnapshot, String> {
    let mut file_bytes: Option<Vec<u8>> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| i18n::tr("backup.could_not_read_the_uploaded_file_try_choosing_the_backup_again"))?
    {
        if matches!(field.name(), Some("backup" | "file")) {
            let bytes = field
                .bytes()
                .await
                .map_err(|_| i18n::tr("backup.could_not_read_the_uploaded_file_try_choosing_the_backup_again"))?;
            if bytes.len() > backup::BACKUP_MAX_BYTES {
                return Err(i18n::trf(
                    "backup.that_backup_is_too_large_size_mb_the_limit_is_limit_mb",
                    &[
                        ("size", (bytes.len() / (1024 * 1024)).to_string()),
                        ("limit", (backup::BACKUP_MAX_BYTES / (1024 * 1024)).to_string()),
                    ],
                ));
            }
            file_bytes = Some(bytes.to_vec());
        }
    }
    let Some(bytes) = file_bytes else {
        return Err(i18n::tr("backup.choose_an_openberry_backup_json_file_to_upload"));
    };
    if bytes.is_empty() {
        return Err(i18n::tr("backup.choose_an_openberry_backup_json_file_to_upload"));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| i18n::tr("backup.that_backup_file_must_be_utf_8_json"))?;
    let snapshot: BackupSnapshot = serde_json::from_str(&text)
        .map_err(|_| i18n::tr("backup.that_file_is_not_a_valid_openberry_backup"))?;
    backup::validate_snapshot(&snapshot)?;
    Ok(snapshot)
}

async fn render_review(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    token: &str,
    snapshot: &BackupSnapshot,
    error: &str,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let children_raw = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let selected = pick_selected_child(&children_raw, headers);
    let views = child_views(
        &children_raw,
        selected.as_ref().map(|child| child.id),
        offset,
        now,
        user.is_metric(),
    );
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let preview_children = backup::preview_children(snapshot);
    let event_count: usize = preview_children.iter().map(|child| child.event_count).sum();
    let units_label = if snapshot.family.units == "metric" {
        i18n::tr("backup.metric_kg_cm_ml_c")
    } else {
        i18n::tr("backup.imperial_lb_in_fl_oz_f")
    };
    let review = BackupReviewView {
        token: token.to_string(),
        family_name: snapshot.family.name.clone(),
        units_label,
        child_count: preview_children.len(),
        event_count,
        children: preview_children,
        current_children: children_raw.len(),
        error: error.to_string(),
        ttl_note: i18n::tr("backup.preview_ttl_note"),
    };
    let ctx = context! {
        title => "backup.restore_backup",
        active_nav => "settings",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        review => Serde(review),
    };
    let html = render(state, "backup_review.html", ctx)?;
    Ok((StatusCode::OK, Html(html)).into_response())
}

pub(super) async fn preview_backup(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Response {
    match preview_backup_inner(&state, &user, &headers, multipart).await {
        Ok(response) => response,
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

async fn preview_backup_inner(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    multipart: Multipart,
) -> Result<Response, String> {
    let snapshot = read_backup_upload(multipart).await?;
    let now = auth::now_ts();
    let conn = state.db.conn().map_err(|err| format!("database: {err}"))?;
    let snapshot_json = serde_json::to_string(&snapshot)
        .map_err(|err| format!("could not read backup: {err}"))?;
    let token = backup::create_preview(&conn, user.family_id, user.id, &snapshot_json, now).await?;
    let response = render_review(state, user, headers, &token, &snapshot, "").await;
    response.map_err(|err| match err {
        AppError::Internal(detail) => detail,
        AppError::BadRequest(message) | AppError::Forbidden(message) => message,
        AppError::NotFound => i18n::tr("backup.backup_preview_not_found"),
    })
}

#[derive(Deserialize, Default)]
pub(super) struct RestoreForm {
    token: Option<String>,
    password: Option<String>,
    confirm: Option<String>,
}

pub(super) async fn restore_backup(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<RestoreForm>,
) -> Response {
    let now = auth::now_ts();
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    // Restoring replaces all family data, so restricted caregivers cannot do it.
    let restricted = match db::child_access_is_restricted(&conn, user.family_id, user.id).await {
        Ok(v) => v,
        Err(err) => return AppError::from(err).into_response(),
    };
    if restricted && !user.is_owner() {
        return AppError::Forbidden(i18n::tr("backup.full_family_backup_not_available_for_restricted_access")).into_response();
    }
    let token = form.token.unwrap_or_default();
    let snapshot_json = match backup::load_preview(&conn, &token, user.family_id, user.id, now).await {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) | Err(_) => {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                &i18n::tr("backup.that_backup_preview_expired_upload_the_backup_file_again"),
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
    let snapshot: BackupSnapshot = match serde_json::from_str(&snapshot_json) {
        Ok(snapshot) => snapshot,
        Err(_) => {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                &i18n::tr("backup.that_backup_preview_is_no_longer_valid_upload_the_backup_file_again"),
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
    if form.confirm.is_none() {
        return rerender_review(
            &state,
            &user,
            &headers,
            &token,
            &snapshot,
            &i18n::tr("backup.tick_the_box_to_confirm_that_restore_will_replace_your_current_data"),
        )
        .await;
    }
    let password = form.password.unwrap_or_default();
    match backup::verify_user_password(&conn, user.id, &password).await {
        Ok(true) => {}
        Ok(false) => {
            return rerender_review(
                &state,
                &user,
                &headers,
                &token,
                &snapshot,
                &i18n::tr("backup.your_password_is_incorrect_nothing_was_changed"),
            )
            .await
        }
        Err(_) => {
            return rerender_review(
                &state,
                &user,
                &headers,
                &token,
                &snapshot,
                &i18n::tr("backup.could_not_check_your_password_nothing_was_changed"),
            )
            .await
        }
    }
    let existing_photo_files = db::list_family_attachment_names(&conn, user.family_id)
        .await
        .unwrap_or_default();
    match backup::restore_snapshot(&conn, user.family_id, user.id, &snapshot, now).await {
        Ok(RestoreSummary { children, events }) => {
            for name in existing_photo_files {
                crate::storage::delete_photo_file(&name);
            }
            let _ = backup::delete_preview(&conn, &token).await;
            let notice = i18n::trf(
                "backup.backup_restored_children_children_label_and_events_events_label",
                &[
                    ("children", children.to_string()),
                    (
                        "children_label",
                        i18n::trn("backup.child", children as i64),
                    ),
                    ("events", events.to_string()),
                    (
                        "events_label",
                        i18n::trn("backup.log_entry", events as i64),
                    ),
                ],
            );
            match render_settings_page(&state, &user, &headers, "", &notice, StatusCode::OK).await {
                Ok(mut response) => {
                    append_header(&mut response, "set-cookie", &clear_child_cookie());
                    response
                }
                Err(err) => err.into_response(),
            }
        }
        Err(message) => {
            let error = i18n::trf("backup.restore_failed_message_nothing_was_changed", &[("message", message)]);
            rerender_review(&state, &user, &headers, &token, &snapshot, &error).await
        }
    }
}

async fn rerender_review(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    token: &str,
    snapshot: &BackupSnapshot,
    message: &str,
) -> Response {
    match render_review(state, user, headers, token, snapshot, message).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}
