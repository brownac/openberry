mod assets;
mod auth_pages;
mod backup;
pub(crate) mod error;
pub(crate) mod events;
pub(crate) mod helpers;
pub(crate) mod home;
mod import;
pub(crate) mod insights;
pub(crate) mod passkeys;
pub(crate) mod push;
pub(crate) mod reports;
pub(crate) mod settings;
mod templates;
mod timers;

use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, Request, State},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Router,
};
use tower_http::trace::TraceLayer;

use crate::i18n;
use crate::auth;
use crate::db::Db;
use crate::dev;
use crate::importer;
use crate::mcp;
use crate::oauth;

use assets::{
    dev_version, favicon, health, icon_asset, manifest_asset, not_found, offline_page, robots_txt,
    service_worker, static_asset,
};
use auth_pages::{login_page, login_submit, logout, root, signup_page, signup_submit};
use backup::{export_backup, preview_backup, restore_backup};
use error::AppError;
use events::{create_event, delete_event, edit_event_page, serve_attachment_photo, update_event , duplicate_event};
use helpers::{htmx_redirect, is_htmx};
use home::{app_home, create_child, select_child};
use import::{import_cancel, import_confirm, import_csv, import_jobs_partial};
use insights::{export_insights_csv, export_insights_json, export_insights_summary_txt, insights_page};
use reports::{
    export_csv, export_dispatch, export_json, export_summary_txt, export_visit_csv,
    export_visit_json, export_visit_summary_txt, reports_export_page, reports_page,
    reports_visit_page,
};
use settings::{
    change_password, delete_account, delete_child, join_family, remove_member, settings_page,
    update_child, update_day_start_hour, update_family_name, update_member_access,
    update_member_role, update_tracking, update_units, update_user_name,
};
use push::{
    apply_to_my_devices, current_subscription, delete_by_id, delete_current, heartbeat,
    notifications_page, subscribe as push_subscribe, test_notification, update_reminders,
    update_preferences as push_update_preferences,
};
use templates::TemplateCache;
use timers::{
    nursing_discard, nursing_save, nursing_timer_discard, nursing_timer_save, nursing_timer_side,
    nursing_timer_start, sleep_commit, sleep_start, sleep_wake, timer_state,
};

pub(crate) use events::birth_start_ts;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub push: Option<Arc<crate::push::PushConfig>>,
    templates: Arc<TemplateCache>,
    secure_cookies: bool,
    dev_reload: bool,
}

impl AppState {
    pub fn new(db: Db) -> Result<Self, String> {
        crate::i18n::init_from_env()?;
        let secure_cookies = std::env::var("COOKIE_SECURE")
            .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes"))
            .unwrap_or(false);
        let dev_reload = dev::enabled();
        let templates = if dev_reload {
            TemplateCache::from_disk()?
        } else {
            TemplateCache::from_embedded()?
        };
        Ok(Self {
            db,
            push: crate::push::PushConfig::from_env(),
            templates: Arc::new(templates),
            secure_cookies,
            dev_reload,
        })
    }
}

pub fn router(state: AppState) -> Router {
    // Owner-only: family-wide settings, children and caregiver management.
    let owner_only = Router::new()
        .route("/children", post(create_child))
        .route("/children/{id}", post(update_child))
        .route("/children/{id}/delete", post(delete_child))
        .route("/settings/family", post(update_family_name))
        .route("/settings/units", post(update_units))
        .route("/settings/day-start", post(update_day_start_hour))
        .route("/settings/tracking", post(update_tracking))
        .route("/settings/caregivers/{id}/role", post(update_member_role))
        .route("/settings/caregivers/{id}/access", post(update_member_access))
        .route("/settings/caregivers/{id}/remove", post(remove_member))
        .route(
            "/settings/backup/preview",
            post(preview_backup).layer(DefaultBodyLimit::max(crate::backup::BACKUP_MAX_BYTES + 1024 * 1024)),
        )
        .route("/settings/backup/restore", post(restore_backup))
        .route_layer(middleware::from_fn(require_owner));

    // Owner and editor: logs, timers and imports.
    let writer_only = Router::new()
        .route("/events", post(create_event).layer(DefaultBodyLimit::max(12 * 1024 * 1024)))
        .route("/events/sleep/commit", post(sleep_commit))
        .route("/nursing/save", post(nursing_save))
        .route("/nursing/discard", post(nursing_discard))
        .route("/timers/sleep/start", post(sleep_start))
        .route("/timers/sleep/wake", post(sleep_wake))
        .route("/timers/nursing/start", post(nursing_timer_start))
        .route("/timers/nursing/side", post(nursing_timer_side))
        .route("/timers/nursing/save", post(nursing_timer_save))
        .route("/timers/nursing/discard", post(nursing_timer_discard))
        .route("/events/{id}/edit", get(edit_event_page))
        .route("/events/{id}", post(update_event).layer(DefaultBodyLimit::max(12 * 1024 * 1024)))
        .route("/events/{id}/duplicate", post(duplicate_event))
        .route("/events/{id}/delete", post(delete_event))
        .route(
            "/settings/import",
            post(import_csv).layer(DefaultBodyLimit::max(importer::MAX_IMPORT_BYTES + 1024 * 1024)),
        )
        .route("/settings/import/confirm", post(import_confirm))
        .route("/settings/import/cancel", post(import_cancel))
        .route("/notifications/reminders", post(update_reminders))
        .route_layer(middleware::from_fn(require_write));

    let protected = Router::new()
        .route("/app", get(app_home))
        .route("/children/select", post(select_child))
        .route("/timers/state", get(timer_state))
        .route("/reports", get(reports_page))
        .route("/reports/export", get(reports_export_page))
        .route("/reports/visit", get(reports_visit_page))
        .route("/reports/visit/summary.txt", get(export_visit_summary_txt))
        .route("/reports/visit/export.csv", get(export_visit_csv))
        .route("/reports/visit/export.json", get(export_visit_json))
        .route("/reports/summary.txt", get(export_summary_txt))
        .route("/export", get(export_dispatch))
        .route("/export.csv", get(export_csv))
        .route("/export.json", get(export_json))
        .route("/backup.json", get(export_backup))
        .route("/insights", get(insights_page))
        .route("/insights/summary.txt", get(export_insights_summary_txt))
        .route("/insights/export.json", get(export_insights_json))
        .route("/insights/export.csv", get(export_insights_csv))
        .route("/attachments/{id}/photo", get(serve_attachment_photo))
        .route("/notifications", get(notifications_page))
        .route("/settings", get(settings_page))
        .route("/settings/name", post(update_user_name))
        .route("/settings/password", post(change_password))
        .route("/settings/passkeys/register/start", post(passkeys::register_start))
        .route("/settings/passkeys/register/finish", post(passkeys::register_finish))
        .route("/settings/passkeys/{id}/rename", post(passkeys::rename))
        .route("/settings/passkeys/{id}/delete", post(passkeys::delete))
        .route("/settings/account/delete", post(delete_account))
        .route("/settings/join", post(join_family))
        .route("/settings/import/jobs", get(import_jobs_partial))
        .route("/settings/connections/{id}/revoke", post(oauth::revoke_connection))
        .route("/push/subscriptions", post(push_subscribe))
        .route(
            "/push/subscriptions/current",
            get(current_subscription).delete(delete_current),
        )
        .route("/push/subscriptions/current/preferences", post(push_update_preferences))
        .route("/push/subscriptions/heartbeat", post(heartbeat))
        .route("/push/subscriptions/apply-to-my-devices", post(apply_to_my_devices))
        .route("/push/subscriptions/by-id/{id}/delete", post(delete_by_id))
        .route("/push/test", post(test_notification))
        .route("/logout", post(logout))
        .merge(owner_only)
        .merge(writer_only)
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));

    let mut router = Router::new()
        .route("/", get(root))
        .route("/login", get(login_page).post(login_submit))
        .route("/login/passkey/start", post(passkeys::login_start))
        .route("/login/passkey/finish", post(passkeys::login_finish))
        .route("/signup", get(signup_page).post(signup_submit))
        .route("/offline", get(offline_page))
        .route("/healthz", get(health))
        .route("/robots.txt", get(robots_txt))
        .route("/manifest.webmanifest", get(manifest_asset))
        .route("/sw.js", get(service_worker))
        .route("/favicon.svg", get(favicon))
        .route("/static/{file}", get(static_asset))
        .route("/icons/{file}", get(icon_asset))
        .route("/.well-known/oauth-authorization-server", get(oauth::authorization_metadata))
        .route("/.well-known/openid-configuration", get(oauth::authorization_metadata))
        .route("/.well-known/oauth-protected-resource", get(oauth::protected_resource_metadata))
        .route("/.well-known/oauth-protected-resource/mcp", get(oauth::protected_resource_metadata))
        .route("/oauth/register", post(oauth::register_client))
        .route("/oauth/authorize", get(oauth::authorize_get).post(oauth::authorize_post))
        .route("/oauth/token", post(oauth::token_endpoint))
        .route("/oauth/revoke", post(oauth::revocation_endpoint))
        .route("/mcp", post(mcp::handle_mcp).get(mcp::method_not_allowed).delete(mcp::method_not_allowed).layer(DefaultBodyLimit::max(1024 * 1024)))
        .merge(protected)
        .fallback(not_found)
        .layer(middleware::from_fn(noindex_headers))
        .layer(TraceLayer::new_for_http());
    if state.dev_reload {
        router = router.route("/__dev/version", get(dev_version));
    }
    router.with_state(state)
}

async fn noindex_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        axum::http::header::HeaderName::from_static("x-robots-tag"),
        axum::http::HeaderValue::from_static("noindex, nofollow, noarchive"),
    );
    response
}

// ---------------------------------------------------------------------------
// Authentication and role middleware
// ---------------------------------------------------------------------------

async fn require_owner(
    Extension(user): Extension<auth::CurrentUser>,
    request: Request,
    next: Next,
) -> Response {
    if user.is_owner() {
        next.run(request).await
    } else {
        AppError::Forbidden(i18n::tr("common.only_a_family_owner_can_change_this")).into_response()
    }
}

async fn require_write(
    Extension(user): Extension<auth::CurrentUser>,
    request: Request,
    next: Next,
) -> Response {
    if user.can_write() {
        next.run(request).await
    } else {
        AppError::Forbidden(i18n::tr("common.view_only_caregivers_cannot_make_changes"))
            .into_response()
    }
}

async fn require_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let headers = request.headers().clone();
    match auth::current_user_from_headers(&state.db, &headers).await {
        Ok(Some(user)) => {
            request.extensions_mut().insert(user);
            next.run(request).await
        }
        Ok(None) => {
            if is_htmx(&headers) {
                htmx_redirect("/login")
            } else {
                Redirect::to("/login").into_response()
            }
        }
        Err(_) => AppError::Internal("auth lookup failed".to_string()).into_response(),
    }
}
