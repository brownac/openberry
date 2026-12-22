use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use axum::{
    extract::{DefaultBodyLimit, Form, Multipart, Path, Query, Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Router,
};
use chrono::{Duration, NaiveDate};
use libsql::Connection;
use minijinja::{
    context,
    value::{Serde, Value},
    AutoEscape, Environment, UndefinedBehavior,
};
use serde::{Deserialize, Serialize};
use tower_http::trace::TraceLayer;

use crate::auth::{self, cookie_value, CurrentUser};
use crate::db::{self, Child, Db, Event, NewEvent};
use crate::dev;
use crate::importer;
use crate::jobs;
use crate::domain::{
    self, age_days, build_insight_cards, build_timeline, build_week_bars, child_views,
    day_bounds, event_view, events_for_day, filter_tracked_events, format_date_long,
    format_duration_short, format_local_input, guidance_for_age, input_length_to_mm,
    input_temperature_to_c, input_volume_to_ml, input_weight_to_g, local_date, parse_date,
    parse_local_datetime, sweetspot, tile_summary, time_ago, today_summary, tz_offset, DayBar,
    EventView, Guidance, InsightCard, SweetSpotView, TileView, TimelineLane, TodaySummary,
    TrackingFlags,
};

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    templates: Arc<TemplateCache>,
    secure_cookies: bool,
    dev_reload: bool,
}

impl AppState {
    pub fn new(db: Db) -> Result<Self, String> {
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
            templates: Arc::new(templates),
            secure_cookies,
            dev_reload,
        })
    }
}

const TEMPLATE_NAMES: [&str; 14] = [
    "base.html",
    "login.html",
    "signup.html",
    "app.html",
    "home.html",
    "home_content.html",
    "reports.html",
    "insights.html",
    "settings.html",
    "import_review.html",
    "import_jobs.html",
    "offline.html",
    "error.html",
    "form_error.html",
];

/// Templates are embedded in release builds and reloaded from `templates/` in dev mode.
struct TemplateCache {
    dev_reload: bool,
    slot: RwLock<TemplateSlot>,
}

struct TemplateSlot {
    env: Arc<Environment<'static>>,
    stamp: Option<(SystemTime, u64)>,
}

impl TemplateCache {
    fn from_embedded() -> Result<Self, String> {
        Ok(Self {
            dev_reload: false,
            slot: RwLock::new(TemplateSlot {
                env: Arc::new(load_templates()?),
                stamp: None,
            }),
        })
    }

    fn from_disk() -> Result<Self, String> {
        Ok(Self {
            dev_reload: true,
            slot: RwLock::new(TemplateSlot {
                env: Arc::new(load_disk_templates()?),
                stamp: Some(dev::templates_signature()),
            }),
        })
    }

    fn env(&self) -> Arc<Environment<'static>> {
        if self.dev_reload {
            self.reload_if_changed();
        }
        let slot = self.slot.read().unwrap_or_else(|err| err.into_inner());
        slot.env.clone()
    }

    fn reload_if_changed(&self) {
        let stamp = dev::templates_signature();
        {
            let slot = self.slot.read().unwrap_or_else(|err| err.into_inner());
            if slot.stamp == Some(stamp) {
                return;
            }
        }
        let mut slot = self.slot.write().unwrap_or_else(|err| err.into_inner());
        if slot.stamp == Some(stamp) {
            return;
        }
        slot.stamp = Some(stamp);
        match load_disk_templates() {
            Ok(env) => {
                slot.env = Arc::new(env);
                tracing::info!("dev: templates reloaded");
            }
            Err(err) => {
                tracing::warn!(error = %err, "dev: template reload failed, keeping the previous version");
            }
        }
    }
}

fn base_environment() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_auto_escape_callback(|name| {
        if name.ends_with(".html") {
            AutoEscape::Html
        } else {
            AutoEscape::None
        }
    });
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env
}

fn load_templates() -> Result<Environment<'static>, String> {
    let mut env = base_environment();

    macro_rules! add {
        ($name:literal) => {
            env.add_template($name, include_str!(concat!("../templates/", $name)))
                .map_err(|err| format!("template {}: {err}", $name))?;
        };
    }

    add!("base.html");
    add!("login.html");
    add!("signup.html");
    add!("app.html");
    add!("home.html");
    add!("home_content.html");
    add!("reports.html");
    add!("insights.html");
    add!("settings.html");
    add!("import_review.html");
    add!("import_jobs.html");
    add!("offline.html");
    add!("error.html");
    add!("form_error.html");

    Ok(env)
}

fn load_disk_templates() -> Result<Environment<'static>, String> {
    let dir = dev::manifest_dir().join("templates");
    let mut env = base_environment();
    for name in TEMPLATE_NAMES {
        let source = std::fs::read_to_string(dir.join(name))
            .map_err(|err| format!("template {name}: {err}"))?;
        env.add_template_owned(name, source)
            .map_err(|err| format!("template {name}: {err}"))?;
    }
    Ok(env)
}

pub fn router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/app", get(app_home))
        .route("/children", post(create_child))
        .route("/children/select", post(select_child))
        .route("/events", post(create_event))
        .route("/events/sleep/commit", post(sleep_commit))
        .route("/nursing/save", post(nursing_save))
        .route("/nursing/discard", post(nursing_discard))
        .route("/timers/state", get(timer_state))
        .route("/timers/sleep/start", post(sleep_start))
        .route("/timers/sleep/wake", post(sleep_wake))
        .route("/timers/nursing/start", post(nursing_timer_start))
        .route("/timers/nursing/side", post(nursing_timer_side))
        .route("/timers/nursing/save", post(nursing_timer_save))
        .route("/timers/nursing/discard", post(nursing_timer_discard))
        .route("/events/{id}/delete", post(delete_event))
        .route("/reports", get(reports_page))
        .route("/insights", get(insights_page))
        .route("/settings", get(settings_page))
        .route("/settings/name", post(update_user_name))
        .route("/settings/family", post(update_family_name))
        .route("/settings/units", post(update_units))
        .route("/settings/tracking", post(update_tracking))
        .route("/settings/join", post(join_family))
        .route(
            "/settings/import",
            post(import_csv).layer(DefaultBodyLimit::max(importer::MAX_IMPORT_BYTES + 1024 * 1024)),
        )
        .route("/settings/import/confirm", post(import_confirm))
        .route("/settings/import/cancel", post(import_cancel))
        .route("/settings/import/jobs", get(import_jobs_partial))
        .route("/logout", post(logout))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));

    let mut router = Router::new()
        .route("/", get(root))
        .route("/login", get(login_page).post(login_submit))
        .route("/signup", get(signup_page).post(signup_submit))
        .route("/offline", get(offline_page))
        .route("/healthz", get(health))
        .route("/manifest.webmanifest", get(manifest_asset))
        .route("/sw.js", get(service_worker))
        .route("/favicon.svg", get(favicon))
        .route("/static/{file}", get(static_asset))
        .route("/icons/{file}", get(icon_asset))
        .merge(protected)
        .fallback(not_found)
        .layer(TraceLayer::new_for_http());
    if state.dev_reload {
        router = router.route("/__dev/version", get(dev_version));
    }
    router.with_state(state)
}

// ---------------------------------------------------------------------------
// Errors and small response helpers
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum AppError {
    BadRequest(String),
    NotFound,
    Internal(String),
}

impl From<libsql::Error> for AppError {
    fn from(err: libsql::Error) -> Self {
        AppError::Internal(format!("database: {err}"))
    }
}

impl From<minijinja::Error> for AppError {
    fn from(err: minijinja::Error) -> Self {
        AppError::Internal(format!("template: {err}"))
    }
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            AppError::BadRequest(message) => (StatusCode::BAD_REQUEST, message),
            AppError::NotFound => (StatusCode::NOT_FOUND, "That page does not exist.".to_string()),
            AppError::Internal(detail) => {
                tracing::error!(detail = %detail, "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Something went wrong. Try again.".to_string(),
                )
            }
        };
        let html = format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>{status} · OpenBerry</title><link rel=\"stylesheet\" href=\"/static/style.css\"></head>\
             <body class=\"error-page\"><main class=\"error-card\"><span class=\"brand-mark\">h</span>\
             <h1>{status}</h1><p>{message}</p><a class=\"btn btn-primary\" href=\"/app\">Back to the app</a></main></body></html>",
            status = status.as_u16(),
            message = escape_html(&message)
        );
        (status, Html(html)).into_response()
    }
}

fn render(state: &AppState, name: &str, ctx: Value) -> Result<String, AppError> {
    let env = state.templates.env();
    let template = env.get_template(name)?;
    let html = template.render(ctx).map_err(AppError::from)?;
    if state.dev_reload {
        Ok(dev::inject_reload_script(html))
    } else {
        Ok(html)
    }
}

fn is_htmx(headers: &HeaderMap) -> bool {
    headers.get("hx-request").is_some()
}

/// Tab navigation sent by app.js: the browser has already switched tabs
/// optimistically, so only the page content is needed, not the app shell.
fn wants_app_nav(headers: &HeaderMap) -> bool {
    headers
        .get("x-app-nav")
        .and_then(|value| value.to_str().ok())
        == Some("1")
}

fn app_nav_fragment(html: String) -> String {
    const START: &str = "<!--app-nav-start-->";
    const END: &str = "<!--app-nav-end-->";
    if let Some(start) = html.find(START) {
        let content_start = start + START.len();
        if let Some(end) = html[content_start..].find(END) {
            return html[content_start..content_start + end].to_string();
        }
    }
    html
}

fn maybe_fragment(headers: &HeaderMap, html: String) -> String {
    if wants_app_nav(headers) {
        app_nav_fragment(html)
    } else {
        html
    }
}

fn set_header(response: &mut Response, name: &'static str, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(name), value);
    }
}

fn append_header(response: &mut Response, name: &'static str, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        response
            .headers_mut()
            .append(HeaderName::from_static(name), value);
    }
}

fn secured(state: &AppState, headers: &HeaderMap) -> bool {
    state.secure_cookies
        || headers
            .get("x-forwarded-proto")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.eq_ignore_ascii_case("https"))
            .unwrap_or(false)
}

fn redirect_with_cookie(location: &str, cookie: &str) -> Response {
    let mut response = Redirect::to(location).into_response();
    append_header(&mut response, "set-cookie", cookie);
    response
}

fn htmx_redirect(location: &str) -> Response {
    let mut response = StatusCode::OK.into_response();
    set_header(&mut response, "hx-redirect", location);
    response
}

fn error_redirect(_state: &AppState, headers: &HeaderMap, location: &str) -> Response {
    if is_htmx(headers) {
        htmx_redirect(location)
    } else {
        Redirect::to(location).into_response()
    }
}

fn trigger(toast: &str, close_dialogs: bool) -> String {
    let toast = serde_json::to_string(toast).unwrap_or_else(|_| "\"Saved.\"".to_string());
    if close_dialogs {
        format!("{{\"hxToast\":{toast},\"hxCloseDialogs\":\"\"}}")
    } else {
        format!("{{\"hxToast\":{toast}}}")
    }
}

fn form_error_response(
    state: &AppState,
    selector: &str,
    message: &str,
) -> Result<Response, AppError> {
    let html = render(state, "form_error.html", context! { message => message })?;
    let mut response = (StatusCode::OK, Html(html)).into_response();
    set_header(&mut response, "hx-retarget", selector);
    set_header(&mut response, "hx-reswap", "innerHTML");
    Ok(response)
}

fn path_from_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let path = if let Some(index) = raw.find("://") {
        let rest = &raw[index + 3..];
        let slash = rest.find('/')?;
        &rest[slash..]
    } else if raw.starts_with('/') {
        raw
    } else {
        return None;
    };
    if !path.starts_with('/') || path.starts_with("//") {
        return None;
    }
    Some(path.to_string())
}

fn current_path(headers: &HeaderMap) -> String {
    headers
        .get("hx-current-url")
        .and_then(|value| value.to_str().ok())
        .and_then(path_from_url)
        .or_else(|| {
            headers
                .get(header::REFERER)
                .and_then(|value| value.to_str().ok())
                .and_then(path_from_url)
        })
        .unwrap_or_else(|| "/app".to_string())
}

fn pick_selected_child(children: &[Child], headers: &HeaderMap) -> Option<Child> {
    let wanted = cookie_value(headers, "child_id").and_then(|value| value.parse::<i64>().ok());
    wanted
        .and_then(|id| children.iter().find(|child| child.id == id).cloned())
        .or_else(|| children.first().cloned())
}

fn child_cookie(child_id: i64) -> String {
    format!("child_id={child_id}; Path=/; SameSite=Lax; Max-Age=31536000")
}

fn clear_child_cookie() -> String {
    "child_id=; Path=/; SameSite=Lax; Max-Age=0".to_string()
}

// ---------------------------------------------------------------------------
// Authentication middleware
// ---------------------------------------------------------------------------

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

async fn optional_user(state: &AppState, headers: &HeaderMap) -> Result<Option<CurrentUser>, AppError> {
    auth::current_user_from_headers(&state.db, headers)
        .await
        .map_err(AppError::Internal)
}

// ---------------------------------------------------------------------------
// Public pages and PWA assets
// ---------------------------------------------------------------------------

async fn root(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match optional_user(&state, &headers).await {
        Ok(Some(_)) => Redirect::to("/app").into_response(),
        Ok(None) => Redirect::to("/login").into_response(),
        Err(err) => err.into_response(),
    }
}

async fn login_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match optional_user(&state, &headers).await {
        Ok(Some(_)) => Redirect::to("/app").into_response(),
        Ok(None) => render_auth_page(&state, "login.html", "", "", ""),
        Err(err) => err.into_response(),
    }
}

fn render_auth_page(state: &AppState, template: &str, error: &str, name: &str, email: &str) -> Response {
    let title = if template == "signup.html" {
        "Create your account"
    } else {
        "Sign in"
    };
    let ctx = context! {
        title => title,
        error => error,
        name => name,
        email => email,
    };
    match render(state, template, ctx) {
        Ok(html) => Html(html).into_response(),
        Err(err) => err.into_response(),
    }
}

#[derive(Deserialize, Default)]
struct LoginForm {
    email: Option<String>,
    password: Option<String>,
}

async fn login_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    let email = form.email.unwrap_or_default();
    let password = form.password.unwrap_or_default();
    match auth::login(&state.db, &email, &password).await {
        Ok(user) => match auth::create_session(&state.db, user.id).await {
            Ok(token) => {
                let cookie = auth::session_cookie(&token, secured(&state, &headers));
                redirect_with_cookie("/app", &cookie)
            }
            Err(message) => {
                let mut response = render_auth_page(&state, "login.html", &message, "", email.trim());
                *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
                response
            }
        },
        Err(message) => {
            let mut response = render_auth_page(&state, "login.html", &message, "", email.trim());
            *response.status_mut() = StatusCode::UNAUTHORIZED;
            response
        }
    }
}

async fn signup_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match optional_user(&state, &headers).await {
        Ok(Some(_)) => Redirect::to("/app").into_response(),
        Ok(None) => render_auth_page(&state, "signup.html", "", "", ""),
        Err(err) => err.into_response(),
    }
}

#[derive(Deserialize, Default)]
struct SignupForm {
    name: Option<String>,
    email: Option<String>,
    password: Option<String>,
    invite_code: Option<String>,
}

async fn signup_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SignupForm>,
) -> Response {
    let name = form.name.unwrap_or_default();
    let email = form.email.unwrap_or_default();
    let password = form.password.unwrap_or_default();
    let invite = form.invite_code.unwrap_or_default();
    match auth::signup(&state.db, &name, &email, &password, &invite).await {
        Ok(user) => match auth::create_session(&state.db, user.id).await {
            Ok(token) => {
                let cookie = auth::session_cookie(&token, secured(&state, &headers));
                redirect_with_cookie("/app", &cookie)
            }
            Err(message) => {
                let mut response = render_auth_page(
                    &state,
                    "signup.html",
                    &message,
                    name.trim(),
                    email.trim(),
                );
                *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
                response
            }
        },
        Err(message) => {
            let mut response = render_auth_page(
                &state,
                "signup.html",
                &message,
                name.trim(),
                email.trim(),
            );
            *response.status_mut() = StatusCode::BAD_REQUEST;
            response
        }
    }
}

async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(_user): Extension<CurrentUser>,
) -> Response {
    if let Some(token) = auth::session_token(&headers) {
        let _ = auth::delete_session(&state.db, &token).await;
    }
    let cookie = auth::clear_session_cookie(secured(&state, &headers));
    redirect_with_cookie("/login", &cookie)
}

async fn offline_page(State(state): State<AppState>) -> Response {
    match render(
        &state,
        "offline.html",
        context! { title => "You are offline" },
    ) {
        Ok(html) => Html(html).into_response(),
        Err(err) => err.into_response(),
    }
}

async fn health() -> &'static str {
    "ok"
}

async fn dev_version() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        dev::version(),
    )
        .into_response()
}

fn dev_static_bytes(relative: &str) -> Option<Vec<u8>> {
    match dev::read_static(relative) {
        Ok(bytes) => Some(bytes),
        Err(err) => {
            tracing::error!(error = %err, file = %relative, "dev: could not read static file");
            None
        }
    }
}

fn asset_body(state: &AppState, relative: &str, embedded: &'static str) -> Option<Vec<u8>> {
    if state.dev_reload {
        dev_static_bytes(relative)
    } else {
        Some(embedded.as_bytes().to_vec())
    }
}

fn icon_body(state: &AppState, relative: &str, embedded: &'static [u8]) -> Option<Vec<u8>> {
    if state.dev_reload {
        dev_static_bytes(relative)
    } else {
        Some(embedded.to_vec())
    }
}

async fn manifest_asset(State(state): State<AppState>) -> Response {
    let Some(body) = asset_body(
        &state,
        "manifest.webmanifest",
        include_str!("../static/manifest.webmanifest"),
    ) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "application/manifest+json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn service_worker(State(state): State<AppState>) -> Response {
    let Some(body) = asset_body(&state, "sw.js", include_str!("../static/sw.js")) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let mut response = (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response();
    set_header(&mut response, "service-worker-allowed", "/");
    response
}

async fn favicon(State(state): State<AppState>) -> Response {
    let Some(body) = asset_body(&state, "favicon.svg", include_str!("../static/favicon.svg")) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        body,
    )
        .into_response()
}

async fn static_asset(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    let (embedded, content_type): (&'static str, &'static str) = match file.as_str() {
        "style.css" => (include_str!("../static/style.css"), "text/css; charset=utf-8"),
        "app.js" => (include_str!("../static/app.js"), "text/javascript; charset=utf-8"),
        "htmx.min.js" => (
            include_str!("../static/htmx.min.js"),
            "text/javascript; charset=utf-8",
        ),
        "icons.svg" => (include_str!("../static/icons.svg"), "image/svg+xml"),
        _ => return (StatusCode::NOT_FOUND, "Not found").into_response(),
    };
    let Some(body) = asset_body(&state, &file, embedded) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn icon_asset(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    let (embedded, relative, content_type): (&'static [u8], &'static str, &'static str) = match file.as_str() {
        "icon-192.png" => (
            &include_bytes!("../static/icons/icon-192.png")[..],
            "icons/icon-192.png",
            "image/png",
        ),
        "icon-512.png" => (
            &include_bytes!("../static/icons/icon-512.png")[..],
            "icons/icon-512.png",
            "image/png",
        ),
        "icon-maskable-512.png" => (
            &include_bytes!("../static/icons/icon-maskable-512.png")[..],
            "icons/icon-maskable-512.png",
            "image/png",
        ),
        "apple-touch-icon.png" => (
            &include_bytes!("../static/icons/apple-touch-icon.png")[..],
            "icons/apple-touch-icon.png",
            "image/png",
        ),
        _ => return (StatusCode::NOT_FOUND, "Not found").into_response(),
    };
    let Some(body) = icon_body(&state, relative, embedded) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "public, max-age=604800"),
        ],
        body,
    )
        .into_response()
}

async fn not_found(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if is_htmx(&headers) {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    match render(
        &state,
        "error.html",
        context! {
            title => "Page not found",
            code => 404,
            message => "That page does not exist.",
        },
    ) {
        Ok(html) => (StatusCode::NOT_FOUND, Html(html)).into_response(),
        Err(err) => err.into_response(),
    }
}

// ---------------------------------------------------------------------------
// Home and child profiles
// ---------------------------------------------------------------------------

fn tracker_title(kind: &str) -> &'static str {
    match kind {
        "sleep" => "Sleep",
        "nursing" => "Nursing",
        "bottle" => "Bottle",
        "diaper" => "Diaper",
        "pumping" => "Pumping",
        "solids" => "Solids",
        "growth" => "Growth",
        "medicine" => "Medicine",
        "temperature" => "Temperature",
        "milestone" => "Milestone",
        _ => "That",
    }
}

fn tracker_off_message(kind: &str) -> String {
    format!(
        "{} tracking is turned off. Turn it on in Settings to log one.",
        tracker_title(kind)
    )
}

#[derive(Clone, Debug, Serialize)]
struct SleepTileView {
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
struct NursingTileView {
    summary: String,
    timer: Option<TimerNursingView>,
}

#[derive(Clone, Debug, Serialize)]
struct HomeView {
    child_id: i64,
    units: String,
    is_metric: bool,
    now_local: String,
    sleep_start_default: String,
    sleep_end_default: String,
    age_label: String,
    tracking: TrackingFlags,
    sweetspot: SweetSpotView,
    sleep: SleepTileView,
    nursing: NursingTileView,
    tiles: Vec<TileView>,
    today: TodaySummary,
    recent: Vec<EventView>,
}

fn seconds_to_minutes(seconds: i64) -> i64 {
    if seconds <= 0 {
        0
    } else {
        (seconds + 59) / 60
    }
}

async fn build_home_view(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    now: i64,
) -> Result<HomeView, AppError> {
    let metric = user.is_metric();
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let today = local_date(now, offset);
    let (day_start, day_end) = day_bounds(today, offset);

    let active = db::active_sleep(conn, user.family_id, child.id).await?;
    let recent_sleeps =
        db::recent_sleeps(conn, user.family_id, child.id, now - 14 * 86400).await?;
    let age_days_value = age_days(&child.birth_date, today);
    let sweetspot_view = sweetspot(
        age_days_value,
        &recent_sleeps,
        active.as_ref(),
        now,
        offset,
    );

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
        SleepTileView {
            headline: "Start sleep".to_string(),
            summary: format!(
                "Woke {} · slept {}",
                time_ago(end, now),
                format_duration_short(end - sleep.started_at)
            ),
            timer_started_at: timer_sleep_start,
            timer_started_by: timer_sleep_by,
        }
    } else {
        SleepTileView {
            headline: "Start sleep".to_string(),
            summary: "No sleep logged yet".to_string(),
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
    let nursing_tile = NursingTileView {
        summary: tile_summary("nursing", latest_nursing.as_ref(), now, metric),
        timer: nursing_timer,
    };

    let mut tiles = Vec::new();
    for (kind, title) in [
        ("bottle", "Bottle"),
        ("diaper", "Diaper"),
        ("pumping", "Pumping"),
        ("solids", "Solids"),
        ("growth", "Growth"),
        ("medicine", "Medicine"),
    ] {
        if !tracking.contains(kind) {
            continue;
        }
        let latest = db::latest_by_kind(conn, user.family_id, child.id, kind).await?;
        tiles.push(TileView {
            kind: kind.to_string(),
            title: title.to_string(),
            summary: tile_summary(kind, latest.as_ref(), now, metric),
        });
    }

    let raw_today_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        day_start - 2 * 86400,
        day_end + 60,
    )
    .await?;
    let today_events = filter_tracked_events(
        &events_for_day(&raw_today_events, day_start, day_end, now),
        &tracking,
    );
    let summary = today_summary(&today_events, day_start, day_end, now, metric);

    // Fetch extra rows so filtering out untracked kinds still fills the list.
    let recent_events = db::recent_events(conn, user.family_id, child.id, 25).await?;
    let recent = filter_tracked_events(&recent_events, &tracking)
        .iter()
        .take(5)
        .map(|event| event_view(event, offset, now, metric))
        .collect();

    Ok(HomeView {
        child_id: child.id,
        units: user.units.clone(),
        is_metric: metric,
        now_local: format_local_input(now, offset),
        sleep_start_default: format_local_input(now - 3600, offset),
        sleep_end_default: format_local_input(now, offset),
        age_label: domain::age_label(&child.birth_date, today),
        tracking,
        sweetspot: sweetspot_view,
        sleep: sleep_tile,
        nursing: nursing_tile,
        tiles,
        today: summary,
        recent,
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
    let children = db::list_children(&conn, user.family_id).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now);
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let home = match selected.as_ref() {
        Some(child) => Some(build_home_view(&conn, user, child, offset, now).await?),
        None => None,
    };
    let today_date = local_date(now, offset).format("%Y-%m-%d").to_string();
    let ctx = context! {
        title => "Today",
        active_nav => "home",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        home => Serde(home),
        child_error => child_error,
        home_error => home_error,
        today_date => today_date,
    };
    let html = maybe_fragment(headers, render(state, "home.html", ctx)?);
    Ok((status, Html(html)).into_response())
}

async fn app_home(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(user): Extension<CurrentUser>,
) -> Response {
    match render_home_page(&state, &user, &headers, "", "", StatusCode::OK).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn home_content_partial(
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
    let html = render(state, "home_content.html", context! { home => Serde(home) })?;
    let mut response = Html(html).into_response();
    if let Some(message) = toast {
        set_header(&mut response, "hx-trigger", &trigger(message, true));
    }
    Ok(response)
}

#[derive(Deserialize, Default)]
struct ChildForm {
    name: Option<String>,
    birth_date: Option<String>,
    next: Option<String>,
}

async fn create_child(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<ChildForm>,
) -> Response {
    let wants_settings = form.next.as_deref() == Some("/settings");
    let name = form.name.unwrap_or_default();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let birth_raw = form.birth_date.unwrap_or_default();
    let offset = tz_offset(&headers);
    let today = local_date(auth::now_ts(), offset);

    let error = if name.is_empty() {
        Some("Enter your child's name.".to_string())
    } else if name.chars().count() > 40 {
        Some("Name must be 40 characters or fewer.".to_string())
    } else {
        match parse_date(&birth_raw) {
            None => Some("Enter a valid birth date.".to_string()),
            Some(date) if date > today => Some("Birth date cannot be in the future.".to_string()),
            Some(date) if date < NaiveDate::from_ymd_opt(1990, 1, 1).unwrap() => {
                Some("Enter a valid birth date.".to_string())
            }
            Some(_) => None,
        }
    };

    if let Some(message) = error {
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

    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    match db::create_child(&conn, user.family_id, &name, &birth_raw, auth::now_ts()).await {
        Ok(child_id) => {
            let location = if wants_settings { "/settings" } else { "/app" };
            redirect_with_cookie(location, &child_cookie(child_id))
        }
        Err(err) => AppError::from(err).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct SelectChildForm {
    child_id: Option<String>,
}

async fn select_child(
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
    match db::get_child(&conn, user.family_id, child_id).await {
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

// ---------------------------------------------------------------------------
// Event logging
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct EventForm {
    kind: Option<String>,
    at: Option<String>,
    started_at: Option<String>,
    ended_at: Option<String>,
    amount: Option<String>,
    duration_minutes: Option<String>,
    subtype: Option<String>,
    label: Option<String>,
    dose: Option<String>,
    note: Option<String>,
    weight: Option<String>,
    height: Option<String>,
    head: Option<String>,
    temperature: Option<String>,
}

fn clean_opt(raw: Option<&str>) -> Option<String> {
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
        return Err(format!("{name} must be {max} characters or fewer."));
    }
    Ok(Some(compact))
}

fn clean_note(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    if text.chars().count() > 500 {
        return Err("Note must be 500 characters or fewer.".to_string());
    }
    Ok(Some(text))
}

fn parse_opt_number(raw: Option<&str>, name: &str) -> Result<Option<f64>, String> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    let normalized = text.replace(',', ".");
    let Ok(number) = normalized.parse::<f64>() else {
        return Err(format!("Enter a valid {name}."));
    };
    if !number.is_finite() || number < 0.0 {
        return Err(format!("Enter a valid {name}."));
    }
    Ok(Some(number))
}

fn parse_opt_minutes(raw: Option<&str>, name: &str) -> Result<Option<i64>, String> {
    let Some(number) = parse_opt_number(raw, name)? else {
        return Ok(None);
    };
    if number.fract().abs() > 0.001 {
        return Err(format!("{name} must be a whole number."));
    }
    Ok(Some(number.round() as i64))
}

fn parse_at(raw: Option<&str>, now: i64, offset: i32) -> Result<i64, String> {
    let ts = match clean_opt(raw) {
        Some(text) => {
            parse_local_datetime(&text, offset).ok_or_else(|| "Enter a valid time.".to_string())?
        }
        None => now,
    };
    if ts > now + 300 {
        return Err("Time cannot be in the future.".to_string());
    }
    Ok(ts)
}

pub(crate) fn birth_start_ts(child: &Child, offset: i32) -> Result<i64, String> {
    let date = parse_date(&child.birth_date).ok_or_else(|| "Child birth date is invalid.".to_string())?;
    Ok(day_bounds(date, offset).0)
}

fn build_new_event(
    form: &EventForm,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    now: i64,
) -> Result<NewEvent, String> {
    let kind = form
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Choose a log type.".to_string())?
        .to_string();
    let metric = user.is_metric();
    let earliest = birth_start_ts(child, offset)?;

    let mut out = NewEvent {
        family_id: user.family_id,
        child_id: child.id,
        kind: kind.clone(),
        created_by: user.id,
        created_at: now,
        ..Default::default()
    };

    match kind.as_str() {
        "sleep" => {
            let start = clean_opt(form.started_at.as_deref())
                .and_then(|raw| parse_local_datetime(&raw, offset))
                .ok_or_else(|| "Enter a valid sleep start time.".to_string())?;
            let end = clean_opt(form.ended_at.as_deref())
                .and_then(|raw| parse_local_datetime(&raw, offset))
                .ok_or_else(|| "Enter a valid wake-up time.".to_string())?;
            if start < earliest {
                return Err("Sleep time cannot be before the birth date.".to_string());
            }
            if end > now + 300 {
                return Err("Wake-up time cannot be in the future.".to_string());
            }
            if end <= start {
                return Err("Wake-up time must be after the sleep start time.".to_string());
            }
            if end - start > 24 * 3600 {
                return Err("A sleep longer than 24 hours looks wrong. Check the times.".to_string());
            }
            out.started_at = start;
            out.ended_at = Some(end);
        }
        "bottle" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err("Time cannot be before the birth date.".to_string());
            }
            let amount = parse_opt_number(form.amount.as_deref(), "amount")?
                .ok_or_else(|| "Enter the bottle amount.".to_string())?;
            if amount <= 0.0 {
                return Err("Enter an amount greater than zero.".to_string());
            }
            let ml = input_volume_to_ml(amount, metric);
            if ml > 2000 {
                return Err("That bottle amount looks too large. Check the amount.".to_string());
            }
            let subtype = match form.subtype.as_deref().unwrap_or("") {
                "breast_milk" => Some("breast_milk".to_string()),
                "formula" => Some("formula".to_string()),
                "mixed" => Some("mixed".to_string()),
                "" => None,
                _ => return Err("Choose a valid bottle type.".to_string()),
            };
            out.started_at = at;
            out.amount_ml = Some(ml);
            out.subtype = subtype;
        }
        "diaper" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err("Time cannot be before the birth date.".to_string());
            }
            let subtype = match form.subtype.as_deref().unwrap_or("") {
                "wet" => "wet",
                "dirty" => "dirty",
                "both" => "both",
                _ => return Err("Choose wet, dirty, or both.".to_string()),
            };
            out.started_at = at;
            out.subtype = Some(subtype.to_string());
        }
        "pumping" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err("Time cannot be before the birth date.".to_string());
            }
            let amount = parse_opt_number(form.amount.as_deref(), "amount")?;
            let duration = parse_opt_minutes(form.duration_minutes.as_deref(), "duration")?;
            if amount.is_none() && duration.is_none() {
                return Err("Add an amount or a duration.".to_string());
            }
            if let Some(amount) = amount {
                if amount <= 0.0 {
                    return Err("Enter an amount greater than zero.".to_string());
                }
                let ml = input_volume_to_ml(amount, metric);
                if ml > 2000 {
                    return Err("That pumping amount looks too large. Check the amount.".to_string());
                }
                out.amount_ml = Some(ml);
            }
            if let Some(duration) = duration {
                if duration == 0 || duration > 240 {
                    return Err("Pumping duration must be between 1 and 240 minutes.".to_string());
                }
                out.duration_minutes = Some(duration);
            }
            out.started_at = at;
        }
        "solids" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err("Time cannot be before the birth date.".to_string());
            }
            let foods = clean_label(form.label.as_deref(), "Foods", 120)?
                .ok_or_else(|| "Enter what your child ate.".to_string())?;
            out.started_at = at;
            out.label = Some(foods);
        }
        "growth" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err("Time cannot be before the birth date.".to_string());
            }
            let weight = parse_opt_number(form.weight.as_deref(), "weight")?;
            let height = parse_opt_number(form.height.as_deref(), "height")?;
            let head = parse_opt_number(form.head.as_deref(), "head measurement")?;
            if weight.is_none() && height.is_none() && head.is_none() {
                return Err("Add at least one measurement.".to_string());
            }
            if let Some(value) = weight {
                if value <= 0.0 {
                    return Err("Enter a weight greater than zero.".to_string());
                }
                let grams = input_weight_to_g(value, metric);
                if !(500..=60_000).contains(&grams) {
                    return Err("Weight must be between 1.1 lb and 132 lb (0.5–60 kg).".to_string());
                }
                out.weight_g = Some(grams);
            }
            if let Some(value) = height {
                if value <= 0.0 {
                    return Err("Enter a height greater than zero.".to_string());
                }
                let mm = input_length_to_mm(value, metric);
                if !(200..=1500).contains(&mm) {
                    return Err("Height must be between 8 and 59 inches (20–150 cm).".to_string());
                }
                out.height_mm = Some(mm);
            }
            if let Some(value) = head {
                if value <= 0.0 {
                    return Err("Enter a head measurement greater than zero.".to_string());
                }
                let mm = input_length_to_mm(value, metric);
                if !(200..=700).contains(&mm) {
                    return Err("Head measurement must be between 8 and 28 inches (20–70 cm).".to_string());
                }
                out.head_mm = Some(mm);
            }
            out.started_at = at;
        }
        "medicine" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err("Time cannot be before the birth date.".to_string());
            }
            let name = clean_label(form.label.as_deref(), "Medicine name", 80)?
                .ok_or_else(|| "Enter the medicine name.".to_string())?;
            let dose = clean_label(form.dose.as_deref(), "Dose", 80)?;
            out.started_at = at;
            out.label = Some(name);
            out.dose = dose;
        }
        "temperature" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err("Time cannot be before the birth date.".to_string());
            }
            let value = parse_opt_number(form.temperature.as_deref(), "temperature")?
                .ok_or_else(|| "Enter the temperature.".to_string())?;
            let celsius = input_temperature_to_c(value, metric);
            if !(30.0..=45.0).contains(&celsius) {
                return Err("Temperature must be between 30°C and 45°C (86–113°F).".to_string());
            }
            out.started_at = at;
            out.temperature_c = Some(celsius);
        }
        "milestone" => {
            let at = parse_at(form.at.as_deref(), now, offset)?;
            if at < earliest {
                return Err("Time cannot be before the birth date.".to_string());
            }
            let title = clean_label(form.label.as_deref(), "Milestone", 100)?
                .ok_or_else(|| "Enter a milestone title.".to_string())?;
            out.started_at = at;
            out.label = Some(title);
        }
        _ => return Err("Unknown log type.".to_string()),
    }

    out.note = clean_note(form.note.as_deref())?;
    Ok(out)
}

fn logged_message(kind: &str) -> &'static str {
    match kind {
        "sleep" => "Sleep logged.",
        "bottle" => "Bottle logged.",
        "diaper" => "Diaper logged.",
        "pumping" => "Pumping logged.",
        "solids" => "Meal logged.",
        "growth" => "Growth logged.",
        "medicine" => "Medicine logged.",
        "temperature" => "Temperature logged.",
        "milestone" => "Milestone saved.",
        _ => "Saved.",
    }
}

async fn create_event(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<EventForm>,
) -> Response {
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let kind = form
        .kind
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let known_kind = matches!(
        kind.as_str(),
        "sleep"
            | "bottle"
            | "diaper"
            | "pumping"
            | "solids"
            | "growth"
            | "medicine"
            | "temperature"
            | "milestone"
    );

    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let children = match db::list_children(&conn, user.family_id).await {
        Ok(children) => children,
        Err(err) => return AppError::from(err).into_response(),
    };
    let Some(child) = pick_selected_child(&children, &headers) else {
        return error_redirect(&state, &headers, "/app");
    };

    // A tracker the family turned off cannot be logged, even from a stale
    // page or another device that has not refreshed yet.
    let build_result = if known_kind && !user.tracks(&kind) {
        Err(tracker_off_message(&kind))
    } else {
        build_new_event(&form, &user, &child, offset, now)
    };
    let new_event = match build_result {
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

    if let Err(err) = db::insert_event(&conn, &new_event).await {
        return AppError::from(err).into_response();
    }

    if is_htmx(&headers) {
        match home_content_partial(
            &state,
            &user,
            &child,
            &headers,
            Some(logged_message(&kind)),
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

fn parse_epoch(raw: Option<&str>, name: &str) -> Result<i64, String> {
    let Some(text) = clean_opt(raw) else {
        return Err(format!("Missing {name}."));
    };
    text.parse::<i64>()
        .map_err(|_| format!("Invalid {name}."))
}

fn parse_timer_seconds(raw: Option<&str>, name: &str) -> Result<i64, String> {
    let value = parse_epoch(raw, name)?;
    if value < 0 {
        return Err(format!("Invalid {name}."));
    }
    Ok(value)
}

fn timer_bad_request(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, message.to_string()).into_response()
}

#[derive(Deserialize, Default)]
struct SleepCommitForm {
    started_ts: Option<String>,
    ended_ts: Option<String>,
}

async fn sleep_commit(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<SleepCommitForm>,
) -> Response {
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let child = match current_child_for(&conn, &user, &headers).await {
        Ok(Some(child)) => child,
        Ok(None) => return error_redirect(&state, &headers, "/app"),
        Err(err) => return err.into_response(),
    };

    if !user.tracks("sleep") {
        return timer_bad_request(&tracker_off_message("sleep"));
    }
    let started_at = match parse_epoch(form.started_ts.as_deref(), "sleep start time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let ended_at = match parse_epoch(form.ended_ts.as_deref(), "wake-up time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    if started_at < earliest {
        return timer_bad_request("Sleep time cannot be before the birth date.");
    }
    if ended_at > now + 300 {
        return timer_bad_request("Wake-up time cannot be in the future.");
    }
    if ended_at <= started_at {
        return timer_bad_request("Wake-up time must be after the sleep start time.");
    }
    if ended_at - started_at > 24 * 3600 {
        return timer_bad_request("A sleep longer than 24 hours looks wrong. Check the times.");
    }

    // Clear any timer row left by an older server-side timer before saving.
    if let Err(err) = db::delete_open_sleeps(&conn, user.family_id, child.id).await {
        return AppError::from(err).into_response();
    }
    let event = NewEvent {
        family_id: user.family_id,
        child_id: child.id,
        kind: "sleep".to_string(),
        started_at,
        ended_at: Some(ended_at),
        created_by: user.id,
        created_at: now,
        ..Default::default()
    };
    if let Err(err) = db::insert_event(&conn, &event).await {
        return AppError::from(err).into_response();
    }
    home_after_nursing(&state, &user, &headers, &child, Some("Wake-up logged.")).await
}

#[derive(Deserialize, Default)]
struct NursingSaveForm {
    started_ts: Option<String>,
    ended_ts: Option<String>,
    left_seconds: Option<String>,
    right_seconds: Option<String>,
    note: Option<String>,
}

async fn home_after_nursing(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    child: &Child,
    message: Option<&str>,
) -> Response {
    if is_htmx(headers) {
        match home_content_partial(state, user, child, headers, message).await {
            Ok(response) => response,
            Err(err) => err.into_response(),
        }
    } else {
        Redirect::to("/app").into_response()
    }
}

async fn current_child_for(
    conn: &Connection,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<Option<Child>, AppError> {
    let children = db::list_children(conn, user.family_id).await?;
    Ok(pick_selected_child(&children, headers))
}

async fn nursing_save(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<NursingSaveForm>,
) -> Response {
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let child = match current_child_for(&conn, &user, &headers).await {
        Ok(Some(child)) => child,
        Ok(None) => return error_redirect(&state, &headers, "/app"),
        Err(err) => return err.into_response(),
    };

    if !user.tracks("nursing") {
        return timer_bad_request(&tracker_off_message("nursing"));
    }
    let started_at = match parse_epoch(form.started_ts.as_deref(), "nursing start time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let ended_at = match parse_epoch(form.ended_ts.as_deref(), "nursing end time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let left_seconds = match parse_timer_seconds(form.left_seconds.as_deref(), "left time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let right_seconds = match parse_timer_seconds(form.right_seconds.as_deref(), "right time") {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_bad_request(&message),
    };
    if started_at < earliest {
        return timer_bad_request("Nursing time cannot be before the birth date.");
    }
    if ended_at > now + 300 {
        return timer_bad_request("Nursing time cannot be in the future.");
    }
    if ended_at < started_at {
        return timer_bad_request("End time must be after the start time.");
    }
    let note = match clean_note(form.note.as_deref()) {
        Ok(note) => note,
        Err(message) => return timer_bad_request(&message),
    };

    if left_seconds + right_seconds <= 0 {
        if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
            return AppError::from(err).into_response();
        }
        return home_after_nursing(
            &state,
            &user,
            &headers,
            &child,
            Some("That nursing session was empty, so it was not saved."),
        )
        .await;
    }

    let left_minutes = seconds_to_minutes(left_seconds);
    let right_minutes = seconds_to_minutes(right_seconds);
    if left_minutes > 600 || right_minutes > 600 {
        return timer_bad_request("Nursing time must be 600 minutes or less per side.");
    }

    let event = NewEvent {
        family_id: user.family_id,
        child_id: child.id,
        kind: "nursing".to_string(),
        started_at,
        ended_at: Some(ended_at),
        left_minutes: Some(left_minutes),
        right_minutes: Some(right_minutes),
        note,
        created_by: user.id,
        created_at: now,
        ..Default::default()
    };
    if let Err(err) = db::insert_event(&conn, &event).await {
        return AppError::from(err).into_response();
    }
    if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        return AppError::from(err).into_response();
    }
    home_after_nursing(&state, &user, &headers, &child, Some("Nursing logged.")).await
}

async fn nursing_discard(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    let child = match current_child_for(&conn, &user, &headers).await {
        Ok(Some(child)) => child,
        Ok(None) => return error_redirect(&state, &headers, "/app"),
        Err(err) => return err.into_response(),
    };
    if let Err(err) = db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        return AppError::from(err).into_response();
    }
    home_after_nursing(&state, &user, &headers, &child, None).await
}

// ---------------------------------------------------------------------------
// Shared timers: start, pause and finish from any device in the family.
// The server owns the timer state (open sleep event / nursing session);
// clients poll GET /timers/state and render whatever the server reports.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
struct SleepTimerJson {
    event_id: i64,
    started_at: i64,
    started_by: String,
}

#[derive(Clone, Debug, Serialize)]
struct NursingTimerJson {
    started_at: i64,
    left_seconds: i64,
    right_seconds: i64,
    active_side: Option<String>,
    side_since: Option<i64>,
    started_by: String,
}

#[derive(Clone, Debug, Serialize)]
struct TimerStateJson {
    child_id: i64,
    server_now: i64,
    sleep: Option<SleepTimerJson>,
    nursing: Option<NursingTimerJson>,
    toast: Option<String>,
}

fn timer_json(state: &TimerStateJson) -> Response {
    let body = serde_json::to_string(state).unwrap_or_else(|_| "{}".to_string());
    let mut response = (StatusCode::OK, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(&mut response, "cache-control", "no-store");
    response
}

fn timer_json_error(message: &str) -> Response {
    let body = serde_json::json!({ "error": message }).to_string();
    let mut response = (StatusCode::BAD_REQUEST, body).into_response();
    set_header(&mut response, "content-type", "application/json; charset=utf-8");
    set_header(&mut response, "cache-control", "no-store");
    response
}

async fn timer_context(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<(Connection, Child), Response> {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return Err(AppError::from(err).into_response()),
    };
    match current_child_for(&conn, user, headers).await {
        Ok(Some(child)) => Ok((conn, child)),
        Ok(None) => Err(timer_json_error("No child is selected.")),
        Err(err) => Err(err.into_response()),
    }
}

async fn build_timer_state(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    now: i64,
    toast: Option<String>,
) -> Result<TimerStateJson, AppError> {
    // Timers for trackers the family turned off are cleared when the setting
    // changes; never surface one here either, so a stray timer cannot show
    // up on a page that no longer has its tile.
    let sleep = if user.tracks("sleep") {
        db::active_sleep(conn, user.family_id, child.id)
            .await?
            .map(|event| SleepTimerJson {
                event_id: event.id,
                started_at: event.started_at,
                started_by: event.created_by_name,
            })
    } else {
        None
    };
    let nursing = if user.tracks("nursing") {
        db::active_nursing(conn, user.family_id, child.id)
            .await?
            .map(|session| NursingTimerJson {
            started_at: session.started_at,
            left_seconds: session.left_seconds.max(0),
            right_seconds: session.right_seconds.max(0),
            active_side: session.active_side,
            side_since: session.side_since,
            started_by: session.created_by_name,
            })
    } else {
        None
    };
    Ok(TimerStateJson {
        child_id: child.id,
        server_now: now,
        sleep,
        nursing,
        toast,
    })
}

async fn timer_state_response(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    toast: Option<String>,
) -> Response {
    match build_timer_state(conn, user, child, auth::now_ts(), toast).await {
        Ok(state) => timer_json(&state),
        Err(err) => err.into_response(),
    }
}

/// Optional client-supplied timestamp (used only when a device adopts a
/// timer it started offline). Future values clamp to the server time.
fn timer_hint_ts(
    raw: Option<&str>,
    name: &str,
    now: i64,
    earliest: i64,
    pre_birth_message: &str,
) -> Result<Option<i64>, Response> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    let Ok(value) = text.parse::<i64>() else {
        return Err(timer_json_error(&format!("Invalid {name}.")));
    };
    if value < earliest {
        return Err(timer_json_error(pre_birth_message));
    }
    Ok(Some(value.min(now)))
}

fn timer_hint_seconds(raw: Option<&str>, name: &str) -> Result<Option<i64>, Response> {
    let Some(text) = clean_opt(raw) else {
        return Ok(None);
    };
    match text.parse::<i64>() {
        Ok(value) if (0..=600 * 60).contains(&value) => Ok(Some(value)),
        _ => Err(timer_json_error(&format!("Invalid {name}."))),
    }
}

fn timer_side(raw: Option<&str>, required: bool) -> Result<Option<String>, Response> {
    match raw.map(str::trim).unwrap_or("") {
        "left" => Ok(Some("left".to_string())),
        "right" => Ok(Some("right".to_string())),
        "" if !required => Ok(None),
        _ => Err(timer_json_error("Choose a valid side.")),
    }
}

async fn timer_state(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    timer_state_response(&conn, &user, &child, None).await
}

#[derive(Deserialize, Default)]
struct SleepStartForm {
    started_ts: Option<String>,
}

async fn sleep_start(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<SleepStartForm>,
) -> Response {
    if !user.tracks("sleep") {
        return timer_json_error(&tracker_off_message("sleep"));
    }
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_json_error(&message),
    };
    let started_at = match timer_hint_ts(
        form.started_ts.as_deref(),
        "sleep start time",
        now,
        earliest,
        "Sleep time cannot be before the birth date.",
    ) {
        Ok(value) => value.unwrap_or(now),
        Err(response) => return response,
    };
    match db::start_sleep(&conn, user.family_id, child.id, user.id, started_at, now).await {
        Ok(_) => timer_state_response(&conn, &user, &child, None).await,
        Err(err) => AppError::from(err).into_response(),
    }
}

async fn sleep_wake(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let toast = match db::wake_sleep(&conn, user.family_id, child.id, now).await {
        Ok(db::SleepWakeOutcome::Woke) => "Wake-up logged.".to_string(),
        Ok(db::SleepWakeOutcome::Discarded) => {
            "That was a double-tap, so the sleep was not saved.".to_string()
        }
        Ok(db::SleepWakeOutcome::TooLong) => {
            return timer_json_error("A sleep longer than 24 hours looks wrong. Check the times.")
        }
        Ok(db::SleepWakeOutcome::None) => "Wake-up already logged.".to_string(),
        Err(err) => return AppError::from(err).into_response(),
    };
    timer_state_response(&conn, &user, &child, Some(toast)).await
}

#[derive(Deserialize, Default)]
struct NursingTimerStartForm {
    side: Option<String>,
    started_ts: Option<String>,
    left_seconds: Option<String>,
    right_seconds: Option<String>,
    side_since: Option<String>,
}

async fn nursing_timer_start(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<NursingTimerStartForm>,
) -> Response {
    if !user.tracks("nursing") {
        return timer_json_error(&tracker_off_message("nursing"));
    }
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let offset = tz_offset(&headers);
    let earliest = match birth_start_ts(&child, offset) {
        Ok(value) => value,
        Err(message) => return timer_json_error(&message),
    };
    let side = match timer_side(form.side.as_deref(), false) {
        Ok(side) => side,
        Err(response) => return response,
    };
    let started_at = match timer_hint_ts(
        form.started_ts.as_deref(),
        "nursing start time",
        now,
        earliest,
        "Nursing time cannot be before the birth date.",
    ) {
        Ok(value) => value.unwrap_or(now),
        Err(response) => return response,
    };
    let left_seconds = match timer_hint_seconds(form.left_seconds.as_deref(), "left time") {
        Ok(value) => value.unwrap_or(0),
        Err(response) => return response,
    };
    let right_seconds = match timer_hint_seconds(form.right_seconds.as_deref(), "right time") {
        Ok(value) => value.unwrap_or(0),
        Err(response) => return response,
    };
    let side_since_hint = match timer_hint_ts(
        form.side_since.as_deref(),
        "nursing side time",
        now,
        earliest,
        "Nursing time cannot be before the birth date.",
    ) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let side_since = side.as_ref().map(|_| {
        side_since_hint
            .unwrap_or(now)
            .clamp(started_at, now)
    });
    match db::start_nursing(
        &conn,
        user.family_id,
        child.id,
        user.id,
        side.as_deref(),
        started_at,
        left_seconds,
        right_seconds,
        side_since,
        now,
    )
    .await
    {
        Ok(_) => timer_state_response(&conn, &user, &child, None).await,
        Err(err) => AppError::from(err).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct NursingTimerSideForm {
    side: Option<String>,
}

async fn nursing_timer_side(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<NursingTimerSideForm>,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let side = match timer_side(form.side.as_deref(), true) {
        Ok(Some(side)) => side,
        Ok(None) => return timer_json_error("Choose a valid side."),
        Err(response) => return response,
    };
    match db::toggle_nursing_side(&conn, user.family_id, child.id, &side, auth::now_ts()).await {
        Ok(_) => timer_state_response(&conn, &user, &child, None).await,
        Err(err) => AppError::from(err).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct NursingTimerSaveForm {
    note: Option<String>,
}

async fn nursing_timer_save(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<NursingTimerSaveForm>,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let note = match clean_note(form.note.as_deref()) {
        Ok(note) => note,
        Err(message) => return timer_json_error(&message),
    };
    let toast = match db::finish_nursing(&conn, user.family_id, child.id, user.id, auth::now_ts(), note).await {
        Ok(db::NursingFinishOutcome::Saved) => "Nursing logged.".to_string(),
        Ok(db::NursingFinishOutcome::Empty) => {
            "That nursing session was empty, so it was not saved.".to_string()
        }
        Ok(db::NursingFinishOutcome::TooLong) => {
            return timer_json_error("Nursing time must be 600 minutes or less per side.")
        }
        Ok(db::NursingFinishOutcome::None) => "Nursing session already saved.".to_string(),
        Err(err) => return AppError::from(err).into_response(),
    };
    timer_state_response(&conn, &user, &child, Some(toast)).await
}

async fn nursing_timer_discard(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let (conn, child) = match timer_context(&state, &user, &headers).await {
        Ok(pair) => pair,
        Err(response) => return response,
    };
    let toast = match db::delete_nursing_for_child(&conn, user.family_id, child.id).await {
        Ok(true) => Some("Nursing discarded.".to_string()),
        Ok(false) => None,
        Err(err) => return AppError::from(err).into_response(),
    };
    timer_state_response(&conn, &user, &child, toast).await
}

#[derive(Deserialize, Default)]
struct DeleteQuery {
    mode: Option<String>,
    date: Option<String>,
    next: Option<String>,
}

fn safe_next(raw: Option<&str>) -> String {
    match raw.unwrap_or("") {
        "/insights" => "/insights".to_string(),
        "/settings" => "/settings".to_string(),
        "/reports" => "/reports".to_string(),
        _ => "/app".to_string(),
    }
}

async fn delete_event(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(query): Query<DeleteQuery>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(err) => return AppError::from(err).into_response(),
    };
    match db::delete_event(&conn, user.family_id, id).await {
        Ok(true) => {}
        Ok(false) => return AppError::NotFound.into_response(),
        Err(err) => return AppError::from(err).into_response(),
    }

    let mode = query.mode.as_deref().unwrap_or("home");
    if mode == "reports" {
        if is_htmx(&headers) {
            let mut response = StatusCode::OK.into_response();
            set_header(&mut response, "hx-refresh", "true");
            return response;
        }
        let date = query.date.as_deref().and_then(parse_date);
        let location = match date {
            Some(date) => format!("/reports?date={}", date.format("%Y-%m-%d")),
            None => "/reports".to_string(),
        };
        return Redirect::to(&location).into_response();
    }

    if mode == "redirect" {
        let target = safe_next(query.next.as_deref());
        return error_redirect(&state, &headers, &target);
    }

    if is_htmx(&headers) {
        let children = match db::list_children(&conn, user.family_id).await {
            Ok(children) => children,
            Err(err) => return AppError::from(err).into_response(),
        };
        let Some(child) = pick_selected_child(&children, &headers) else {
            return error_redirect(&state, &headers, "/app");
        };
        match home_content_partial(&state, &user, &child, &headers, Some("Log deleted.")).await {
            Ok(response) => response,
            Err(err) => err.into_response(),
        }
    } else {
        Redirect::to("/app").into_response()
    }
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct ReportQuery {
    date: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct ReportsView {
    date_value: String,
    date_label: String,
    prev_date: String,
    next_date: String,
    next_disabled: bool,
    is_today: bool,
    age_label: String,
    tracking: TrackingFlags,
    summary: TodaySummary,
    lanes: Vec<TimelineLane>,
    logs: Vec<EventView>,
    week: Vec<DayBar>,
    now_pct: Option<String>,
    has_events: bool,
}

async fn build_reports_view(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    selected_date: NaiveDate,
    offset: i32,
    now: i64,
) -> Result<ReportsView, AppError> {
    let metric = user.is_metric();
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let today = local_date(now, offset);
    let (day_start, day_end) = day_bounds(selected_date, offset);

    let raw_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        day_start - 2 * 86400,
        day_end + 60,
    )
    .await?;
    let day_events_asc = filter_tracked_events(
        &events_for_day(&raw_events, day_start, day_end, now),
        &tracking,
    );
    let summary = today_summary(&day_events_asc, day_start, day_end, now, metric);
    let lanes = build_timeline(
        &day_events_asc,
        day_start,
        day_end,
        now,
        metric,
        offset,
        &tracking,
    );

    let mut day_events_desc = day_events_asc.clone();
    day_events_desc.sort_by(|left, right| {
        right
            .started_at
            .cmp(&left.started_at)
            .then(right.id.cmp(&left.id))
    });
    let logs = day_events_desc
        .iter()
        .map(|event| event_view(event, offset, now, metric))
        .collect();

    let week_start_date = selected_date - Duration::days(6);
    let (week_start, _) = day_bounds(week_start_date, offset);
    let sleep_raw = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        week_start - 2 * 86400,
        day_end + 60,
    )
    .await?;
    let sleep_events: Vec<Event> = sleep_raw
        .into_iter()
        .filter(|event| event.kind == "sleep")
        .collect();
    let week = if tracking.sleep {
        build_week_bars(
            &sleep_events,
            selected_date,
            7,
            offset,
            now,
            Some(selected_date),
        )
    } else {
        Vec::new()
    };

    let now_pct = if selected_date == today {
        let span = (day_end - day_start).max(1) as f64;
        Some(format!(
            "{:.2}",
            (((now - day_start) as f64 / span) * 100.0).clamp(0.0, 100.0)
        ))
    } else {
        None
    };

    let today_for_age = local_date(now, offset);
    Ok(ReportsView {
        date_value: selected_date.format("%Y-%m-%d").to_string(),
        date_label: format_date_long(selected_date),
        prev_date: (selected_date - Duration::days(1))
            .format("%Y-%m-%d")
            .to_string(),
        next_date: (selected_date + Duration::days(1))
            .format("%Y-%m-%d")
            .to_string(),
        next_disabled: selected_date >= today_for_age,
        is_today: selected_date == today_for_age,
        age_label: domain::age_label(&child.birth_date, today_for_age),
        tracking,
        has_events: !day_events_asc.is_empty(),
        summary,
        lanes,
        logs,
        week,
        now_pct,
    })
}

async fn reports_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> Response {
    match render_reports_page(&state, &user, &headers, query.date.as_deref()).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_reports_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    date_raw: Option<&str>,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let today = local_date(now, offset);
    let selected_date = date_raw.and_then(parse_date).unwrap_or(today);
    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now);
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let reports = match selected.as_ref() {
        Some(child) => Some(build_reports_view(&conn, user, child, selected_date, offset, now).await?),
        None => None,
    };
    let ctx = context! {
        title => "Reports",
        active_nav => "reports",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        reports => Serde(reports),
        today_date => today.format("%Y-%m-%d").to_string(),
    };
    let html = maybe_fragment(headers, render(state, "reports.html", ctx)?);
    Ok(Html(html).into_response())
}

// ---------------------------------------------------------------------------
// Insights
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
struct InsightsView {
    age_label: String,
    tracking: TrackingFlags,
    cards: Vec<InsightCard>,
    week: Vec<DayBar>,
    guidance: Guidance,
    milestones: Vec<EventView>,
    now_local: String,
}

async fn build_insights_view(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
    offset: i32,
    now: i64,
) -> Result<InsightsView, AppError> {
    let metric = user.is_metric();
    let tracking = TrackingFlags::from_kinds(&user.tracked_kinds);
    let today = local_date(now, offset);
    let start_date = today - Duration::days(6);
    let (week_start, _) = day_bounds(start_date, offset);
    let (_, week_end) = day_bounds(today, offset);
    let raw_events = db::events_in_range(
        conn,
        user.family_id,
        child.id,
        week_start - 2 * 86400,
        now + 300,
    )
    .await?;
    let events_for_cards: Vec<Event> = filter_tracked_events(
        &raw_events
            .iter()
            .filter(|event| {
                event.started_at >= week_start && event.started_at < week_end.max(now + 300)
            })
            .cloned()
            .collect::<Vec<_>>(),
        &tracking,
    );
    let cards =
        build_insight_cards(&events_for_cards, today, offset, now, metric, &tracking);
    let sleep_events: Vec<Event> = raw_events
        .into_iter()
        .filter(|event| {
            event.kind == "sleep" && event.started_at < week_end && event.started_at >= week_start - Duration::days(2).num_seconds()
        })
        .collect();
    let week = if tracking.sleep {
        build_week_bars(&sleep_events, today, 7, offset, now, None)
    } else {
        Vec::new()
    };
    let age_days_value = age_days(&child.birth_date, today);
    let guidance = guidance_for_age(age_days_value);
    let milestone_events = if tracking.milestone {
        db::recent_by_kind(conn, user.family_id, child.id, "milestone", 5).await?
    } else {
        Vec::new()
    };
    let milestones = milestone_events
        .iter()
        .map(|event| event_view(event, offset, now, metric))
        .collect();

    Ok(InsightsView {
        age_label: domain::age_label(&child.birth_date, today),
        tracking,
        cards,
        week,
        guidance,
        milestones,
        now_local: format_local_input(now, offset),
    })
}

async fn insights_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    match render_insights_page(&state, &user, &headers, "", StatusCode::OK).await {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

async fn render_insights_page(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    error: &str,
    status: StatusCode,
) -> Result<Response, AppError> {
    let now = auth::now_ts();
    let offset = tz_offset(headers);
    let conn = state.db.conn()?;
    let children = db::list_children(&conn, user.family_id).await?;
    let selected = pick_selected_child(&children, headers);
    let views = child_views(&children, selected.as_ref().map(|child| child.id), offset, now);
    let selected_view = selected
        .as_ref()
        .and_then(|child| views.iter().find(|view| view.id == child.id).cloned());
    let insights = match selected.as_ref() {
        Some(child) => Some(build_insights_view(&conn, user, child, offset, now).await?),
        None => None,
    };
    let ctx = context! {
        title => "Insights",
        active_nav => "insights",
        user => Serde(user),
        children => Serde(views),
        selected_child => Serde(selected_view),
        insights => Serde(insights),
        error => error,
        today_date => local_date(now, offset).format("%Y-%m-%d").to_string(),
    };
    let html = maybe_fragment(headers, render(state, "insights.html", ctx)?);
    Ok((status, Html(html)).into_response())
}

// ---------------------------------------------------------------------------
// Settings and family sharing
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
struct MemberView {
    name: String,
    email: String,
    initial: String,
    is_you: bool,
}

#[derive(Clone, Debug, Serialize)]
struct TrackingOptionView {
    kind: String,
    title: String,
    description: String,
    enabled: bool,
}

#[derive(Clone, Debug, Serialize)]
struct SettingsView {
    members: Vec<MemberView>,
    children: Vec<domain::ChildView>,
    is_metric: bool,
    tracking_options: Vec<TrackingOptionView>,
    error: String,
    notice: String,
}

fn tracking_option_views(user: &CurrentUser) -> Vec<TrackingOptionView> {
    db::TRACKABLE_KINDS
        .iter()
        .map(|kind| {
            let description = match *kind {
                "sleep" => "Naps, nights and SweetSpot prediction",
                "nursing" => "Left/right nursing timer",
                "bottle" => "Bottle feeds",
                "diaper" => "Wet and dirty changes",
                "pumping" => "Pumping sessions",
                "solids" => "Meals and foods",
                "growth" => "Weight, height and head measurements",
                "medicine" => "Medicine doses",
                "temperature" => "Temperature checks",
                "milestone" => "Milestones",
                _ => "",
            };
            TrackingOptionView {
                kind: kind.to_string(),
                title: tracker_title(kind).to_string(),
                description: description.to_string(),
                enabled: user.tracks(kind),
            }
        })
        .collect()
}

#[derive(Clone, Debug, Serialize)]
struct ImportJobView {
    child_name: String,
    status_label: String,
    message: String,
    created_label: String,
}

async fn import_job_views(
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

async fn import_jobs_partial(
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

async fn render_settings_page(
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
    let members = db::list_members(&conn, user.family_id)
        .await?
        .into_iter()
        .map(|member| MemberView {
            initial: auth::social_initial(&member.name),
            is_you: member.id == user.id,
            name: member.name,
            email: member.email,
        })
        .collect();
    let children_raw = db::list_children(&conn, user.family_id).await?;
    let selected = pick_selected_child(&children_raw, headers);
    let children = child_views(
        &children_raw,
        selected.as_ref().map(|child| child.id),
        offset,
        now,
    );
    let selected_view = selected
        .as_ref()
        .and_then(|child| children.iter().find(|view| view.id == child.id).cloned());
    let today_date = local_date(now, offset).format("%Y-%m-%d").to_string();
    let (import_jobs, import_jobs_active) = import_job_views(&conn, user.family_id, now).await?;
    let ctx = context! {
        title => "Settings",
        active_nav => "settings",
        user => Serde(user),
        children => Serde(children.clone()),
        selected_child => Serde(selected_view),
        settings => Serde(SettingsView {
            members,
            children,
            is_metric: user.is_metric(),
            tracking_options: tracking_option_views(user),
            error: error.to_string(),
            notice: notice.to_string(),
        }),
        import_jobs => Serde(import_jobs),
        import_jobs_active => import_jobs_active,
        today_date => today_date,
    };
    let html = maybe_fragment(headers, render(state, "settings.html", ctx)?);
    Ok((status, Html(html)).into_response())
}

async fn settings_page(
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
struct UserNameForm {
    name: Option<String>,
}

async fn update_user_name(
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
struct FamilyNameForm {
    name: Option<String>,
}

async fn update_family_name(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<FamilyNameForm>,
) -> Response {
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
struct UnitsForm {
    units: Option<String>,
}

async fn update_units(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<UnitsForm>,
) -> Response {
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

/// Deserializes a form field that may appear once (`"sleep"`) or many times
/// (`["sleep","diaper"]`). HTML checkboxes submit a single value as a plain
/// string, not a sequence, which serde_urlencoded rejects for `Vec<String>`.
fn de_one_or_many<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct OneOrMany;
    impl<'de> serde::de::Visitor<'de> for OneOrMany {
        type Value = Vec<String>;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a string or a list of strings")
        }

        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
            Ok(vec![v.to_owned()])
        }

        fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
            Ok(vec![v])
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(item) = seq.next_element::<String>()? {
                out.push(item);
            }
            Ok(out)
        }

        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
    }

    deserializer.deserialize_any(OneOrMany)
}

#[derive(Deserialize, Default)]
struct TrackingForm {
    /// One value per ticked checkbox; absent entirely when none are ticked,
    /// which turns every tracker off.
    #[serde(default, deserialize_with = "de_one_or_many")]
    tracked: Vec<String>,
}

async fn update_tracking(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Form(form): Form<TrackingForm>,
) -> Response {
    match auth::update_tracked_kinds(&state.db, &user, &form.tracked).await {
        Ok(stored) => {
            // Turning sleep or nursing off cancels any timer still running
            // for it, so caregivers are not left with an invisible timer.
            let now_off: Vec<String> = db::parse_tracked_kinds(&stored);
            let sleep_off = !now_off.iter().any(|kind| kind == "sleep");
            let nursing_off = !now_off.iter().any(|kind| kind == "nursing");
            if sleep_off || nursing_off {
                if let Ok(conn) = state.db.conn() {
                    if let Ok(children) = db::list_children(&conn, user.family_id).await {
                        for child in &children {
                            if sleep_off {
                                let _ = db::delete_open_sleeps(&conn, user.family_id, child.id)
                                    .await;
                            }
                            if nursing_off {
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

const IMPORT_PREVIEW_TTL_SECS: i64 = 60 * 60;
const IMPORT_PREVIEW_SAMPLE: usize = 10;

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

async fn import_csv(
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
            StatusCode::BAD_REQUEST,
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
    let (text, child_raw) = read_import_upload(multipart).await?;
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
        now,
        now + IMPORT_PREVIEW_TTL_SECS,
    )
    .await
    .map_err(|err| format!("database: {err}"))?;
    let view = import_review_view(&prepared, user, &child, offset, now, token);
    render_import_review_page(state, user, &child, offset, view)
        .await
        .map_err(|err| match err {
            AppError::BadRequest(message) => message,
            AppError::Internal(detail) => detail,
            AppError::NotFound => "Import review not found.".to_string(),
        })
}

#[derive(Deserialize, Default)]
struct ImportTokenForm {
    token: Option<String>,
}

async fn import_confirm(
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
            StatusCode::OK,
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
            StatusCode::BAD_REQUEST,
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
        return Ok(import_job_notice(&job));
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
    let payload = jobs::import_payload(&preview.csv_text, preview.tz_offset)?;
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

async fn import_cancel(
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
    match render_settings_page(&state, &user, &headers, "", &notice, StatusCode::OK).await {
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
    let views = child_views(&children_raw, Some(child.id), offset, now);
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
) -> Result<(String, Option<String>), String> {
    let mut file_bytes = None;
    let mut child_raw: Option<String> = None;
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
            _ => {}
        }
    }

    let Some(bytes) = file_bytes else {
        return Err("Choose a Huckleberry CSV file to upload.".to_string());
    };
    if bytes.is_empty() {
        return Err("Choose a Huckleberry CSV file to upload.".to_string());
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok((text, child_raw))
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

#[derive(Deserialize, Default)]
struct JoinForm {
    invite_code: Option<String>,
}

async fn join_family(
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

#[cfg(test)]
mod tests {
    use super::TrackingForm;

    #[test]
    fn tracking_form_accepts_one_many_or_none() {
        let one: TrackingForm = serde_json::from_str(r#"{"tracked":"sleep"}"#).unwrap();
        assert_eq!(one.tracked, vec!["sleep".to_string()]);

        let many: TrackingForm =
            serde_json::from_str(r#"{"tracked":["sleep","diaper"]}"#).unwrap();
        assert_eq!(
            many.tracked,
            vec!["sleep".to_string(), "diaper".to_string()]
        );

        let none: TrackingForm = serde_json::from_str(r#"{}"#).unwrap();
        assert!(none.tracked.is_empty());
    }
}
