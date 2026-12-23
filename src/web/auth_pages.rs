use axum::{
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Extension,
};
use minijinja::context;
use serde::Deserialize;

use super::error::render;
use super::helpers::{optional_user, redirect_with_cookie, secured};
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
        Ok(None) => render_auth_page(&state, "login.html", "", "", ""),
        Err(err) => err.into_response(),
    }
}

fn render_auth_page(
    state: &AppState,
    template: &str,
    error: &str,
    name: &str,
    email: &str,
) -> Response {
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

pub(super) async fn signup_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match optional_user(&state, &headers).await {
        Ok(Some(_)) => Redirect::to("/app").into_response(),
        Ok(None) => render_auth_page(&state, "signup.html", "", "", ""),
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
