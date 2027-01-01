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
use crate::i18n;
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
    user: &CurrentUser,
    now: i64,
) -> Result<(Vec<ImportJobView>, bool), AppError> {
    let children = db::list_accessible_children(conn, user.family_id, user.id, &user.role).await?;
    let accessible_ids: std::collections::BTreeSet<i64> =
        children.iter().map(|child| child.id).collect();
    let jobs = db::list_jobs_for_family(conn, user.family_id, 5).await?;
    let mut active = false;
    let views = jobs
        .into_iter()
        .filter(|job| accessible_ids.contains(&job.child_id))
        .map(|job| {
            let child_name = children
                .iter()
                .find(|child| child.id == job.child_id)
                .map(|child| child.name.clone())
                .unwrap_or_else(|| i18n::tr("import.child"));
            let (status_label, message) = match job.status.as_str() {
                "done" => (
                    i18n::tr("import.done"),
                    job.result
                        .clone()
                        .unwrap_or_else(|| i18n::tr("import.import_finished")),
                ),
                "failed" => (
                    i18n::tr("import.failed"),
                    job.error
                        .clone()
                        .unwrap_or_else(|| i18n::tr("import.the_import_failed")),
                ),
                "running" => {
                    active = true;
                    (i18n::tr("import.running"), i18n::tr("import.importing_entries_now"))
                }
                _ => {
                    active = true;
                    (i18n::tr("import.queued"), i18n::tr("import.waiting_to_start"))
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
    let (import_jobs, import_jobs_active) = import_job_views(&conn, &user, now).await?;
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
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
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
            let header = records.first().ok_or_else(|| i18n::tr("import.that_file_is_empty_choose_a_csv_export_from_a_supported_tracker"))?;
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
    let view = import_review_view(&prepared, user, &child, offset, now, token, &format.label());
    render_import_review_page(state, user, &child, offset, view)
        .await
        .map_err(|err| match err {
            AppError::BadRequest(message) | AppError::Forbidden(message) => message,
            AppError::Internal(detail) => detail,
            AppError::NotFound => i18n::tr("import.import_review_not_found"),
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
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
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
            i18n::tr("import.this_import_review_has_expired_or_was_already_used_upload_the_csv_817077"),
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
        .ok_or_else(|| i18n::tr("import.this_import_review_has_expired_or_was_already_used_upload_the_csv_817077"))?;
    let _ = db::get_accessible_child(&conn, user.family_id, user.id, &user.role, preview.child_id)
        .await
        .map_err(|err| format!("database: {err}"))?
        .ok_or_else(|| i18n::tr("import.that_child_profile_no_longer_exists_upload_the_csv_again"))?;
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
    .ok_or_else(|| i18n::tr("import.the_import_job_could_not_be_queued_try_again"))?;
    // One-time use: the job now holds the CSV text, so the preview can go.
    let _ = db::delete_import_preview(&conn, token, user.family_id, user.id).await;
    Ok(i18n::tr("import.import_queued_it_runs_in_the_background_its_status_is_shown_below"))
}

fn job_belongs_to_user(job: &db::Job, user: &CurrentUser) -> bool {
    job.family_id == user.family_id && job.user_id == user.id
}

fn import_job_notice(job: &db::Job) -> String {
    match job.status.as_str() {
        "done" => job
            .result
            .clone()
            .unwrap_or_else(|| i18n::tr("import.this_import_is_already_finished")),
        "failed" => job.error.clone().unwrap_or_else(|| {
            i18n::tr("import.this_import_already_failed_upload_the_csv_again_to_retry")
        }),
        "running" => i18n::tr("import.this_import_is_already_running_its_status_is_shown_on_this_page"),
        _ => i18n::tr("import.this_import_is_already_queued_its_status_is_shown_on_this_page"),
    }
}

pub(super) async fn import_cancel(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<ImportTokenForm>,
) -> Response {
    if let Err(err) = super::helpers::require_write(&user) {
        return err.into_response();
    }
    let notice = i18n::tr("import.import_cancelled_nothing_was_saved");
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
                reason: crate::importer::skip_reason_label(reason),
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
    let children_raw = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await?;
    let views = child_views(&children_raw, Some(child.id), offset, now, user.is_metric());
    let selected_view = views.iter().find(|view| view.id == child.id).cloned();
    let ctx = context! {
        title => "settings.review_import",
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
        .map_err(|_| i18n::tr("import.could_not_read_the_uploaded_file_try_choosing_the_csv_again"))?
    {
        match field.name() {
            Some("file" | "csv") => {
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|_| i18n::tr("import.could_not_read_the_uploaded_file_try_choosing_the_csv_again"))?;
                if bytes.len() > importer::MAX_IMPORT_BYTES {
                    return Err(i18n::trf(
                        "import.that_csv_is_too_large_size_mb_the_limit_is_limit_mb",
                        &[
                            ("size", (bytes.len() / (1024 * 1024)).to_string()),
                            ("limit", (importer::MAX_IMPORT_BYTES / (1024 * 1024)).to_string()),
                        ],
                    ));
                }
                file_bytes = Some(bytes);
            }
            Some("child_id") => {
                child_raw = Some(
                    field
                        .text()
                        .await
                        .map_err(|_| i18n::tr("import.could_not_read_the_import_form"))?,
                );
            }
            Some("format") => {
                format_raw = Some(
                    field
                        .text()
                        .await
                        .map_err(|_| i18n::tr("import.could_not_read_the_import_form"))?,
                );
            }
            _ => {}
        }
    }

    let Some(bytes) = file_bytes else {
        return Err(i18n::tr("import.choose_a_csv_file_to_upload"));
    };
    if bytes.is_empty() {
        return Err(i18n::tr("import.choose_a_csv_file_to_upload"));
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
    let children = db::list_accessible_children(conn, user.family_id, user.id, &user.role)
        .await
        .map_err(|err| format!("database: {err}"))?;
    match child_raw.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(raw) => {
            let Ok(child_id) = raw.parse::<i64>() else {
                return Err(i18n::tr("import.choose_which_child_this_csv_belongs_to"));
            };
            children
                .iter()
                .find(|child| child.id == child_id)
                .cloned()
                .ok_or_else(|| i18n::tr("import.choose_one_of_your_children_for_this_csv"))
        }
        None => pick_selected_child(&children, headers).ok_or_else(|| {
            i18n::tr("import.add_a_child_first_huckleberry_csv_files_do_not_say_which_child_they_192568")
        }),
    }
}
