use axum::{
    http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
};
use libsql::Connection;
use minijinja::context;

use super::error::{render, AppError};
use super::AppState;
use crate::i18n;
use crate::auth::{self, cookie_value, CurrentUser};
use crate::db::{self, Child};

pub(super) fn is_htmx(headers: &HeaderMap) -> bool {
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

pub(super) fn maybe_fragment(headers: &HeaderMap, html: String) -> String {
    if wants_app_nav(headers) {
        app_nav_fragment(html)
    } else {
        html
    }
}

pub(super) fn set_header(response: &mut Response, name: &'static str, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(name), value);
    }
}

pub(super) fn append_header(response: &mut Response, name: &'static str, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        response
            .headers_mut()
            .append(HeaderName::from_static(name), value);
    }
}

pub(crate) fn secured(state: &AppState, headers: &HeaderMap) -> bool {
    state.secure_cookies
        || headers
            .get("x-forwarded-proto")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.eq_ignore_ascii_case("https"))
            .unwrap_or(false)
}

pub(super) fn redirect_with_cookie(location: &str, cookie: &str) -> Response {
    let mut response = Redirect::to(location).into_response();
    append_header(&mut response, "set-cookie", cookie);
    response
}

pub(super) fn htmx_redirect(location: &str) -> Response {
    let mut response = StatusCode::OK.into_response();
    set_header(&mut response, "hx-redirect", location);
    response
}

pub(super) fn error_redirect(_state: &AppState, headers: &HeaderMap, location: &str) -> Response {
    if is_htmx(headers) {
        htmx_redirect(location)
    } else {
        Redirect::to(location).into_response()
    }
}

pub(super) fn require_write(user: &CurrentUser) -> Result<(), AppError> {
    if user.can_write() {
        Ok(())
    } else {
        Err(AppError::Forbidden(i18n::tr("common.read_only_access")))
    }
}

pub(super) fn trigger(toast: &str, close_dialogs: bool) -> String {
    let toast = serde_json::to_string(toast).unwrap_or_else(|_| serde_json::to_string(&i18n::tr("events.logged_default")).unwrap_or_else(|_| "\"Saved.\"".to_string()));
    if close_dialogs {
        format!("{{\"hxToast\":{toast},\"hxCloseDialogs\":\"\"}}")
    } else {
        format!("{{\"hxToast\":{toast}}}")
    }
}

pub(super) fn form_error_response(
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
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.contains('\\')
        || path.chars().any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    Some(path.to_string())
}

pub(super) fn current_path(headers: &HeaderMap) -> String {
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

pub(super) fn pick_selected_child(children: &[Child], headers: &HeaderMap) -> Option<Child> {
    let wanted = cookie_value(headers, "child_id").and_then(|value| value.parse::<i64>().ok());
    wanted
        .and_then(|id| children.iter().find(|child| child.id == id).cloned())
        .or_else(|| children.first().cloned())
}

pub(super) async fn current_child_for(
    conn: &Connection,
    user: &CurrentUser,
    headers: &HeaderMap,
) -> Result<Option<Child>, AppError> {
    let children = db::list_accessible_children(conn, user.family_id, user.id, &user.role).await?;
    Ok(pick_selected_child(&children, headers))
}

pub(super) fn child_cookie(child_id: i64) -> String {
    format!("child_id={child_id}; Path=/; SameSite=Lax; Max-Age=31536000")
}

pub(super) fn clear_child_cookie() -> String {
    "child_id=; Path=/; SameSite=Lax; Max-Age=0".to_string()
}

pub(super) async fn optional_user(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<CurrentUser>, AppError> {
    auth::current_user_from_headers(&state.db, headers)
        .await
        .map_err(AppError::Internal)
}

pub(super) fn tracker_title(kind: &str) -> String {
    i18n::tr(match kind {
        "sleep" => "tracker.sleep",
        "nursing" => "tracker.nursing",
        "bottle" => "tracker.bottle",
        "diaper" => "tracker.diaper",
        "pumping" => "tracker.pumping",
        "solids" => "tracker.solids",
        "growth" => "tracker.growth",
        "medicine" => "tracker.medicine",
        "temperature" => "tracker.temperature",
        "vaccination" => "tracker.vaccination",
        "milestone" => "tracker.milestone",
        "activity" => "tracker.activity",
        _ => "tracker.that",
    })
}

pub(super) fn tracker_off_message(kind: &str) -> String {
    i18n::trf(
        "common.tracker_tracking_is_turned_off_turn_it_on_in_settings_to_log_one",
        &[("tracker", tracker_title(kind))],
    )
}

#[cfg(test)]
mod tests {
    use super::path_from_url;

    use crate::auth::{CurrentUser, ROLE_EDITOR, ROLE_OWNER, ROLE_VIEWER};

    fn user_with_role(role: &str) -> CurrentUser {
        CurrentUser {
            id: 1,
            family_id: 1,
            name: "A".into(),
            email: "a@b.c".into(),
            role: role.into(),
            family_name: "F".into(),
            invite_code: "X".into(),
            units: "metric".into(),
            tracked_kinds: vec![],
            day_start_hour: 0,
            initial: "A".into(),
        }
    }

    #[test]
    fn path_from_url_rejects_off_site_paths() {
        assert_eq!(
            path_from_url("https://baby.example/app").as_deref(),
            Some("/app")
        );
        assert_eq!(path_from_url("//evil.com/app"), None);
        assert_eq!(path_from_url("https://baby.example/\\evil.com"), None);
        assert_eq!(path_from_url("/app\nSet-Cookie: x=1"), None);
    }

    #[test]
    fn require_write_rejects_view_only_role() {
        assert!(super::require_write(&user_with_role(ROLE_VIEWER)).is_err());
        assert!(super::require_write(&user_with_role(ROLE_EDITOR)).is_ok());
        assert!(super::require_write(&user_with_role(ROLE_OWNER)).is_ok());
    }
}
