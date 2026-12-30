use axum::{
    extract::{Form, Multipart, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Response},
    Extension,
};
use libsql::Connection;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};

use super::error::{render, AppError};
use super::helpers::pick_selected_child;
use super::settings::render_settings_page;
use super::AppState;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Child, Event, NewEvent};
use crate::domain::{self, child_views, local_date, time_ago, tz_offset};
use crate::importer;
use crate::jobs;

const IMPORT_PREVIEW_TTL_SECS: i64 = 60 * 60;
const IMPORT_PREVIEW_SAMPLE: usize = 10;

#[derive(Clone, Debug, Serialize)]
pub(super) struct ImportJobView {
    child_name: String,
    status_label: String,
    message: String,
    created_label: String,
}

pub(super) async fn import_job_views(
    conn: &Connection,
    family_id: i64,
    now: i64,
) -> Result<(Vec<ImportJobView>, bool), AppError> {
    let children = db::list_children(conn, family_id).await?;
    let jobs = db::list_jobs_for_family(conn, family_id, 5).await?;
    let mut active = false;
    let views = jobs
        .into_iter()
        .map(|job| {
            let child_name = children
                .iter()
                .find(|child| child.id == job.child_id)
                .map(|child| child.name.clone())
                .unwrap_or_else(|| "Child".to_string());
            let (status_label, message) = match job.status.as_str() {
                "done" => (
                    "Done".to_string(),
                    job.result
                        .clone()
                        .unwrap_or_else(|| "Import finished.".to_string()),
                ),
                "failed" => (
                    "Failed".to_string(),
                    job.error
                        .clone()
                        .unwrap_or_else(|| "The import failed.".to_string()),
                ),
                "running" => {
                    active = true;
                    ("Running".to_string(), "Importing entries now…".to_string())
                }
                _ => {
                    active = true;
                    ("Queued".to_string(), "Waiting to start…".to_string())
                }
            };
            ImportJobView {
                child_name,
                status_label,
                message,
                created_label: time_ago(job.created_at, now),
            }
        })
        .collect();
    Ok((views, active))
}

pub(super) async fn import_jobs_partial(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
) -> Response {
    match render_import_jobs_partial(&state, &user).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_import_jobs_partial(
    state: &AppState,
    user: &CurrentUser,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let conn = state.db.conn()?;
    let (import_jobs, import_jobs_active) = import_job_views(&conn, user.family_id, now).await?;
    let ctx = context! {
        import_jobs => Serde(import_jobs),
        import_jobs_active => import_jobs_active,
    };
    let html = render(state, "import_jobs.html", ctx)?;
    Ok(Html(html).into_response())
}

#[derive(Clone, Debug, Serialize)]
struct ImportKindCount {
    label: String,
    count: usize,
}

#[derive(Clone, Debug, Serialize)]
struct ImportSkipReason {
    reason: String,
    count: usize,
}

#[derive(Clone, Debug, Serialize)]
struct ImportPreviewRow {
    icon: String,
    title: String,
    summary: String,
    when_label: String,
    note: String,
}

#[derive(Clone, Debug, Serialize)]
struct ImportReviewView {
    child_name: String,
    format_label: String,
    token: String,
    total_rows: usize,
    imported: usize,
    duplicates: usize,
    skipped: usize,
    date_range: String,
    kinds: Vec<ImportKindCount>,
    skip_reasons: Vec<ImportSkipReason>,
    first_rows: Vec<ImportPreviewRow>,
    last_rows: Vec<ImportPreviewRow>,
    omitted_count: usize,
}

pub(super) async fn import_csv(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Response {
    match preview_huckleberry_import(&state, &user, &headers, multipart).await {
        Ok(response) => response,
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            axum::http::StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

async fn preview_huckleberry_import(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    multipart: Multipart,
) -> Result<Response, String> {
    let (text, child_raw, format_raw) = read_import_upload(multipart).await?;
    let requested_format = importer::ImportFormat::parse(&format_raw)?;
    let format = match requested_format {
        importer::ImportFormat::Auto => {
            let records = importer::parse_csv(&text);
            let header = records.first().ok_or_else(|| "That file is empty. Choose a CSV export from a supported tracker.".to_string())?;
            importer::detect_format(header)?
        }
        other => other,
    };
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state
        .db
        .conn()
        .map_err(|err| format!("database: {err}"))?;
    let child = resolve_import_child(&conn, user, headers, &child_raw).await?;
    let prepared = jobs::prepare_import_for_child(
        &conn,
        user.family_id,
        user.id,
        &child,
        &text,
        offset,
        format.as_str(),
        now,
    )
    .await?;
    let token = db::create_import_preview(
        &conn,
        user.family_id,
        user.id,
        child.id,
        &text,
        offset,
        format.as_str(),
        now,
        now + IMPORT_PREVIEW_TTL_SECS,
    )
    .await
    .map_err(|err| format!("database: {err}"))?;
    let view = import_review_view(&prepared, user, &child, offset, now, token, format.label());
    render_import_review_page(state, user, &child, offset, view)
        .await
        .map_err(|err| match err {
            AppError::BadRequest(message) | AppError::Forbidden(message) => message,
            AppError::Internal(detail) => detail,
            AppError::NotFound => "Import review not found.".to_string(),
        })
}

#[derive(Deserialize, Default)]
pub(super) struct ImportTokenForm {
    token: Option<String>,
}

pub(super) async fn import_confirm(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<ImportTokenForm>,
) -> Response {
    match confirm_huckleberry_import(&state, &user, &form).await {
        Ok(notice) => match render_settings_page(
            &state,
            &user,
            &headers,
            "",
            &notice,
            axum::http::StatusCode::OK,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
        Err(message) => match render_settings_page(
            &state,
            &user,
            &headers,
            &message,
            "",
            axum::http::StatusCode::BAD_REQUEST,
        )
        .await
        {
            Ok(response) => response,
            Err(err) => err.into_response(),
        },
    }
}

async fn confirm_huckleberry_import(
    state: &AppState,
    user: &CurrentUser,
    form: &ImportTokenForm,
) -> Result<String, String> {
    let token = form.token.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let Some(token) = token else {
        return Err(
            "This import review has expired or was already used. Upload the CSV again to review it."
                .to_string(),
        );
    };
    let now = auth::now_ts();
    let conn = state
        .db
        .conn()
        .map_err(|err| format!("database: {err}"))?;
    // The preview token is the job's dedupe key, so a second click returns
    // the same job instead of queueing the import twice.
    if let Some(job) = db::get_job_by_dedupe_key(&conn, token)
        .await
        .map_err(|err| format!("database: {err}"))?
    {
        if job_belongs_to_user(&job, user) {
            return Ok(import_job_notice(&job));
        }
    }
    let preview = db::get_import_preview(&conn, token, user.family_id, user.id, now)
        .await
        .map_err(|err| format!("database: {err}"))?
        .ok_or_else(|| {
            "This import review has expired or was already used. Upload the CSV again to review it."
                .to_string()
        })?;
    let _ = db::get_child(&conn, preview.family_id, preview.child_id)
        .await
        .map_err(|err| format!("database: {err}"))?
        .ok_or_else(|| "That child profile no longer exists. Upload the CSV again.".to_string())?;
    let payload = jobs::import_payload(&preview.csv_text, preview.tz_offset, &preview.format)?;
    db::enqueue_job(
        &conn,
        jobs::IMPORT_JOB_KIND,
        token,
        preview.family_id,
        preview.user_id,
        preview.child_id,
        &payload,
        now,
    )
    .await
    .map_err(|err| format!("database: {err}"))?
    .ok_or_else(|| "The import job could not be queued. Try again.".to_string())?;
    // One-time use: the job now holds the CSV text, so the preview can go.
    let _ = db::delete_import_preview(&conn, token, user.family_id, user.id).await;
    Ok("Import queued. It runs in the background; its status is shown below.".to_string())
}

fn job_belongs_to_user(job: &db::Job, user: &CurrentUser) -> bool {
    job.family_id == user.family_id && job.user_id == user.id
}

fn import_job_notice(job: &db::Job) -> String {
    match job.status.as_str() {
        "done" => job
            .result
            .clone()
            .unwrap_or_else(|| "This import is already finished.".to_string()),
        "failed" => job.error.clone().unwrap_or_else(|| {
            "This import already failed. Upload the CSV again to retry.".to_string()
        }),
        "running" => "This import is already running. Its status is shown on this page.".to_string(),
        _ => "This import is already queued. Its status is shown on this page.".to_string(),
    }
}

pub(super) async fn import_cancel(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<ImportTokenForm>,
) -> Response {
    let notice = "Import cancelled. Nothing was saved.".to_string();
    if let Some(token) = form.token.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        if let Ok(conn) = state.db.conn() {
            let _ = db::delete_import_preview(&conn, token, user.family_id, user.id).await;
        }
    }
    match render_settings_page(
        &state,
        &user,
        &headers,
        "",
        &notice,
        axum::http::StatusCode::OK,
    )
    .await
    {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

fn import_review_view(
    prepared: &importer::PreparedImport,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    now: i64,
    token: String,
    format_label: &str,
) -> ImportReviewView {
    let events = &prepared.events;
    let (first_slice, last_slice, omitted_count) = if events.len() <= IMPORT_PREVIEW_SAMPLE * 2 {
        (events.as_slice(), &[][..], 0usize)
    } else {
        (
            &events[..IMPORT_PREVIEW_SAMPLE],
            &events[events.len() - IMPORT_PREVIEW_SAMPLE..],
            events.len() - IMPORT_PREVIEW_SAMPLE * 2,
        )
    };
    let report = &prepared.report;
    ImportReviewView {
        child_name: child.name.clone(),
        format_label: format_label.to_string(),
        token,
        total_rows: report.total_rows,
        imported: report.imported,
        duplicates: report.duplicates,
        skipped: report.skipped,
        date_range: report.date_range_label(offset),
        kinds: report
            .kind_counts()
            .into_iter()
            .map(|(label, count)| ImportKindCount { label, count })
            .collect(),
        skip_reasons: report
            .skip_reasons
            .iter()
            .map(|(reason, count)| ImportSkipReason {
                reason: reason.clone(),
                count: *count,
            })
            .collect(),
        first_rows: first_slice
            .iter()
            .map(|event| import_preview_row(event, user, offset, now))
            .collect(),
        last_rows: last_slice
            .iter()
            .map(|event| import_preview_row(event, user, offset, now))
            .collect(),
        omitted_count,
    }
}

fn import_preview_row(
    event: &NewEvent,
    user: &CurrentUser,
    offset: i32,
    now: i64,
) -> ImportPreviewRow {
    let as_event = Event {
        id: 0,
        family_id: event.family_id,
        child_id: event.child_id,
        kind: event.kind.clone(),
        started_at: event.started_at,
        ended_at: event.ended_at,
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
        created_by: event.created_by,
        created_at: event.created_at,
        created_by_name: user.name.clone(),
    };
    let text = domain::describe_event(&as_event, user.is_metric(), offset);
    let icon = match event.kind.as_str() {
        "sleep" => "moon".to_string(),
        "activity" => "sun".to_string(),
        other => other.to_string(),
    };
    ImportPreviewRow {
        icon,
        title: text.title,
        summary: text.summary,
        when_label: domain::when_label(&as_event, offset, now),
        note: event.note.clone().unwrap_or_default(),
    }
}

async fn render_import_review_page(
    state: &AppState,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    review: ImportReviewView,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let conn = state.db.conn()?;
    let children_raw = db::list_children(&conn, user.family_id).await?;
    let views = child_views(&children_raw, Some(child.id), offset, now, user.is_metric());
    let selected_view = views.iter().find(|view| view.id == child.id).cloned();
    let ctx = context! {
        title => "Review import",
        active_nav => "settings",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        review => Serde(review),
        today_date => local_date(now, offset).format("%Y-%m-%d").to_string(),
    };
    let html = render(state, "import_review.html", ctx)?;
    Ok(Html(html).into_response())
}

async fn read_import_upload(
    mut multipart: Multipart,
) -> Result<(String, Option<String>, String), String> {
    let mut file_bytes = None;
    let mut child_raw: Option<String> = None;
    let mut format_raw: Option<String> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| "Could not read the uploaded file. Try choosing the CSV again.".to_string())?
    {
        match field.name() {
            Some("file" | "csv") => {
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|_| "Could not read the uploaded file. Try choosing the CSV again.".to_string())?;
                if bytes.len() > importer::MAX_IMPORT_BYTES {
                    return Err(format!(
                        "That CSV is too large ({} MB). The limit is {} MB.",
                        bytes.len() / (1024 * 1024),
                        importer::MAX_IMPORT_BYTES / (1024 * 1024)
                    ));
                }
                file_bytes = Some(bytes);
            }
            Some("child_id") => {
                child_raw = Some(
                    field
                        .text()
                        .await
                        .map_err(|_| "Could not read the import form.".to_string())?,
                );
            }
            Some("format") => {
                format_raw = Some(
                    field
                        .text()
                        .await
                        .map_err(|_| "Could not read the import form.".to_string())?,
                );
            }
            _ => {}
        }
    }

    let Some(bytes) = file_bytes else {
        return Err("Choose a CSV file to upload.".to_string());
    };
    if bytes.is_empty() {
        return Err("Choose a CSV file to upload.".to_string());
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let format = format_raw.unwrap_or_else(|| "auto".to_string());
    Ok((text, child_raw, format))
}

#[cfg(test)]
mod tests {
    use super::job_belongs_to_user;
    use crate::auth::CurrentUser;
    use crate::db::Job;

    fn user(id: i64, family_id: i64) -> CurrentUser {
        CurrentUser {
            id,
            family_id,
            name: "A".to_string(),
            email: "a@example.com".to_string(),
            role: crate::auth::ROLE_OWNER.to_string(),
            family_name: "F".to_string(),
            invite_code: "ABCD-EFGH".to_string(),
            units: "metric".to_string(),
            tracked_kinds: Vec::new(),
            day_start_hour: 0,
            initial: "A".to_string(),
        }
    }

    fn job(user_id: i64, family_id: i64) -> Job {
        Job {
            id: 1,
            kind: "import_huckleberry".to_string(),
            dedupe_key: "token".to_string(),
            family_id,
            user_id,
            child_id: 1,
            payload: "{}".to_string(),
            status: "done".to_string(),
            attempts: 1,
            result: Some("Imported 1 entry for Berry.".to_string()),
            error: None,
            created_at: 0,
            started_at: None,
            finished_at: None,
        }
    }

    #[test]
    fn import_job_notice_only_reads_the_users_own_family_job() {
        let me = user(1, 10);
        assert!(job_belongs_to_user(&job(1, 10), &me));
        assert!(!job_belongs_to_user(&job(2, 10), &me));
        assert!(!job_belongs_to_user(&job(1, 20), &me));
    }
}

async fn resolve_import_child(
    conn: &Connection,
    user: &CurrentUser,
    headers: &HeaderMap,
    child_raw: &Option<String>,
) -> Result<Child, String> {
    let children = db::list_children(conn, user.family_id)
        .await
        .map_err(|err| format!("database: {err}"))?;
    match child_raw.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(raw) => {
            let Ok(child_id) = raw.parse::<i64>() else {
                return Err("Choose which child this CSV belongs to.".to_string());
            };
            children
                .iter()
                .find(|child| child.id == child_id)
                .cloned()
                .ok_or_else(|| "Choose one of your children for this CSV.".to_string())
        }
        None => pick_selected_child(&children, headers).ok_or_else(|| {
            "Add a child first: Huckleberry CSV files do not say which child they belong to."
                .to_string()
        }),
    }
}
