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
use crate::auth::{self, CurrentUser};
use crate::backup::{self, BackupSnapshot, RestoreSummary};
use crate::db;
use crate::domain::{child_views, tz_offset};

const BACKUP_PREVIEW_TTL_NOTE: &str = "Nothing has been saved yet. Review the file below, then confirm with your current password. This preview expires after 1 hour.";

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
        .map_err(|_| "Could not read the uploaded file. Try choosing the backup again.".to_string())?
    {
        if matches!(field.name(), Some("backup" | "file")) {
            let bytes = field
                .bytes()
                .await
                .map_err(|_| "Could not read the uploaded file. Try choosing the backup again.".to_string())?;
            if bytes.len() > backup::BACKUP_MAX_BYTES {
                return Err(format!(
                    "That backup is too large ({} MB). The limit is {} MB.",
                    bytes.len() / (1024 * 1024),
                    backup::BACKUP_MAX_BYTES / (1024 * 1024)
                ));
            }
            file_bytes = Some(bytes.to_vec());
        }
    }
    let Some(bytes) = file_bytes else {
        return Err("Choose an OpenBerry backup JSON file to upload.".to_string());
    };
    if bytes.is_empty() {
        return Err("Choose an OpenBerry backup JSON file to upload.".to_string());
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| "That backup file must be UTF-8 JSON.".to_string())?;
    let snapshot: BackupSnapshot = serde_json::from_str(&text)
        .map_err(|_| "That file is not a valid OpenBerry backup.".to_string())?;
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
    let children_raw = db::list_children(&conn, user.family_id).await?;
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
        "Metric (kg, cm, ml, °C)".to_string()
    } else {
        "Imperial (lb, in, fl oz, °F)".to_string()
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
        ttl_note: BACKUP_PREVIEW_TTL_NOTE.to_string(),
    };
    let ctx = context! {
        title => "Restore backup",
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
        AppError::NotFound => "Backup preview not found.".to_string(),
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
    let token = form.token.unwrap_or_default();
    let snapshot_json = match backup::load_preview(&conn, &token, user.family_id, user.id, now).await {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) | Err(_) => {
            return match render_settings_page(
                &state,
                &user,
                &headers,
                "That backup preview expired. Upload the backup file again.",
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
                "That backup preview is no longer valid. Upload the backup file again.",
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
            "Tick the box to confirm that restore will replace your current data.",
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
                "Your password is incorrect. Nothing was changed.",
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
                "Could not check your password. Nothing was changed.",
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
            let notice = format!(
                "Backup restored: {children} {} and {events} {}.",
                if children == 1 { "child" } else { "children" },
                if events == 1 { "log entry" } else { "log entries" }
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
            let error = format!("Restore failed: {message}. Nothing was changed.");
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
