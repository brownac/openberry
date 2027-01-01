use axum::{
    extract::{Form, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Extension,
};
use minijinja::context;
use serde::Deserialize;

use super::error::render;
use super::helpers::{append_header, optional_user, redirect_with_cookie, secured};
use super::AppState;
use crate::auth::{self, CurrentUser};

pub(super) async fn root(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match optional_user(&state, &headers).await {
        Ok(Some(_)) => Redirect::to("/app").into_response(),
        Ok(None) => Redirect::to("/login").into_response(),
        Err(err) => err.into_response(),
    }
}

pub(super) async fn login_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match optional_user(&state, &headers).await {
        Ok(Some(_)) => Redirect::to("/app").into_response(),
        Ok(None) => render_auth_page(&state, "login.html", "", "", "", ""),
        Err(err) => err.into_response(),
    }
}

fn render_auth_page(
    state: &AppState,
    template: &str,
    error: &str,
    name: &str,
    email: &str,
    invite_code: &str,
) -> Response {
    let title = if template == "signup.html" {
        "auth.create_your_account"
    } else {
        "auth.sign_in"
    };
    let ctx = context! {
        title => title,
        error => error,
        name => name,
        email => email,
        invite_code => invite_code,
    };
    match render(state, template, ctx) {
        Ok(html) => Html(html).into_response(),
        Err(err) => err.into_response(),
    }
}

/// Where a just-authenticated browser should resume an OAuth authorize flow
/// parked before login (see `oauth::login_redirect`). Only our own authorize
/// path is honored, and only in plain path+query form.
fn oauth_next_target(headers: &HeaderMap) -> Option<String> {
    let raw = auth::cookie_value(headers, "oauth_next")?;
    let decoded = crate::oauth::percent_decode(&raw);
    let rest = decoded.strip_prefix("/oauth/authorize")?;
    if !rest.is_empty() && !rest.starts_with('?') {
        return None;
    }
    if decoded.contains('\\')
        || decoded
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some(decoded)
}

fn post_auth_response(headers: &HeaderMap, session_cookie: String, secure: bool) -> Response {
    let target = oauth_next_target(headers).unwrap_or_else(|| "/app".to_string());
    let mut response = Redirect::to(&target).into_response();
    append_header(&mut response, "set-cookie", &session_cookie);
    if auth::cookie_value(headers, "oauth_next").is_some() {
        let secure_flag = if secure { "; Secure" } else { "" };
        append_header(
            &mut response,
            "set-cookie",
            &format!("oauth_next=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure_flag}"),
        );
    }
    response
}

#[derive(Deserialize, Default)]
pub(super) struct LoginForm {
    email: Option<String>,
    password: Option<String>,
}

pub(super) async fn login_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    let email = form.email.unwrap_or_default();
    let password = form.password.unwrap_or_default();
    match auth::login(&state.db, &email, &password).await {
        Ok(user) => match auth::create_session(&state.db, user.id).await {
            Ok(token) => {
                let secure = secured(&state, &headers);
                let cookie = auth::session_cookie(&token, secure);
                post_auth_response(&headers, cookie, secure)
            }
            Err(message) => {
                let mut response = render_auth_page(&state, "login.html", &message, "", email.trim(), "");
                *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
                response
            }
        },
        Err(message) => {
            let mut response = render_auth_page(&state, "login.html", &message, "", email.trim(), "");
            *response.status_mut() = StatusCode::UNAUTHORIZED;
            response
        }
    }
}

#[derive(Deserialize, Default)]
pub(super) struct SignupPageQuery {
    invite_code: Option<String>,
    invite: Option<String>,
}

pub(super) async fn signup_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SignupPageQuery>,
) -> Response {
    let invite_code = query.invite_code.or(query.invite).unwrap_or_default();
    let invite_code = invite_code.trim();
    match optional_user(&state, &headers).await {
        Ok(Some(_)) => Redirect::to("/app").into_response(),
        Ok(None) => render_auth_page(&state, "signup.html", "", "", "", invite_code),
        Err(err) => err.into_response(),
    }
}

#[derive(Deserialize, Default)]
pub(super) struct SignupForm {
    name: Option<String>,
    email: Option<String>,
    password: Option<String>,
    invite_code: Option<String>,
}

pub(super) async fn signup_submit(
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
                let secure = secured(&state, &headers);
                let cookie = auth::session_cookie(&token, secure);
                post_auth_response(&headers, cookie, secure)
            }
            Err(message) => {
                let mut response = render_auth_page(
                    &state,
                    "signup.html",
                    &message,
                    name.trim(),
                    email.trim(),
                    invite.trim(),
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
                invite.trim(),
            );
            *response.status_mut() = StatusCode::BAD_REQUEST;
            response
        }
    }
}

pub(super) async fn logout(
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
