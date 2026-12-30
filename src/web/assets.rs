use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
};
use minijinja::context;

use super::error::render;
use super::helpers::{is_htmx, set_header};
use super::AppState;
use crate::dev;

pub(super) async fn offline_page(State(state): State<AppState>) -> Response {
    match render(
        &state,
        "offline.html",
        context! { title => "You are offline" },
    ) {
        Ok(html) => Html(html).into_response(),
        Err(err) => err.into_response(),
    }
}

pub(super) async fn health(State(state): State<AppState>) -> Response {
    let db_ok = match state.db.conn() {
        Ok(conn) => conn.query("SELECT 1", ()).await.is_ok(),
        Err(_) => false,
    };
    let status = if db_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let body = serde_json::json!({
        "status": if db_ok { "ok" } else { "error" },
        "version": env!("CARGO_PKG_VERSION"),
        "db": if db_ok { "ok" } else { "error" },
    })
    .to_string();
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

pub(super) async fn robots_txt() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        "User-agent: *\nDisallow: /\n",
    )
        .into_response()
}

pub(super) async fn dev_version() -> Response {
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

pub(super) async fn manifest_asset(State(state): State<AppState>) -> Response {
    let Some(body) = asset_body(
        &state,
        "manifest.webmanifest",
        include_str!("../../static/manifest.webmanifest"),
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

pub(super) async fn service_worker(State(state): State<AppState>) -> Response {
    let Some(body) = asset_body(&state, "sw.js", include_str!("../../static/sw.js")) else {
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

pub(super) async fn favicon(State(state): State<AppState>) -> Response {
    let Some(body) = asset_body(&state, "favicon.svg", include_str!("../../static/favicon.svg"))
    else {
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

pub(super) async fn static_asset(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    let (embedded, content_type): (&'static str, &'static str) = match file.as_str() {
        "style.css" => (include_str!("../../static/style.css"), "text/css; charset=utf-8"),
        "app.js" => (include_str!("../../static/app.js"), "text/javascript; charset=utf-8"),
        "htmx.min.js" => (
            include_str!("../../static/htmx.min.js"),
            "text/javascript; charset=utf-8",
        ),
        "undo-delete.js" => (
            include_str!("../../static/undo-delete.js"),
            "text/javascript; charset=utf-8",
        ),
        "icons.svg" => (include_str!("../../static/icons.svg"), "image/svg+xml"),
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

pub(super) async fn icon_asset(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    let (embedded, relative, content_type): (&'static [u8], &'static str, &'static str) = match file.as_str() {
        "icon-192.png" => (
            &include_bytes!("../../static/icons/icon-192.png")[..],
            "icons/icon-192.png",
            "image/png",
        ),
        "icon-512.png" => (
            &include_bytes!("../../static/icons/icon-512.png")[..],
            "icons/icon-512.png",
            "image/png",
        ),
        "icon-maskable-512.png" => (
            &include_bytes!("../../static/icons/icon-maskable-512.png")[..],
            "icons/icon-maskable-512.png",
            "image/png",
        ),
        "apple-touch-icon.png" => (
            &include_bytes!("../../static/icons/apple-touch-icon.png")[..],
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

pub(super) async fn not_found(State(state): State<AppState>, headers: HeaderMap) -> Response {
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[tokio::test]
    async fn healthz_returns_json_status_ok() {
        let path = format!(
            "file:/tmp/openberry-health-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = crate::db::Db::connect(&path, "").await.expect("db");
        let state = crate::web::AppState::new(db).expect("state");
        let response = health(State(state)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(content_type.starts_with("application/json"));
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["db"], "ok");
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
    }

    #[tokio::test]
    async fn robots_txt_disallows_indexing() {
        let response = robots_txt().await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("User-agent: *"));
        assert!(text.contains("Disallow: /"));
    }
}
