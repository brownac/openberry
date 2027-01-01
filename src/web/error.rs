use axum::{
    http::StatusCode,
    response::{Html, IntoResponse, Response},
};
use minijinja::value::Value;

use super::AppState;
use crate::dev;
use crate::i18n;

#[derive(Debug)]
pub(crate) enum AppError {
    BadRequest(String),
    Forbidden(String),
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
            AppError::Forbidden(message) => (StatusCode::FORBIDDEN, message),
            AppError::NotFound => (StatusCode::NOT_FOUND, i18n::tr("common.that_page_does_not_exist")),
            AppError::Internal(detail) => {
                tracing::error!(detail = %detail, "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    i18n::tr("common.something_went_wrong_try_again"),
                )
            }
        };
        let html = format!(
            "<!doctype html><html lang=\"{lang}\" dir=\"{dir}\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>{status} · OpenBerry</title><link rel=\"stylesheet\" href=\"/static/style.css\"></head>\
             <body class=\"error-page\"><main class=\"error-card\"><span class=\"brand-mark\" aria-hidden=\"true\"><svg viewBox=\"0 0 32 32\"><use href=\"/static/icons.svg#i-logo\"></use></svg></span>\
             <h1>{status}</h1><p>{message}</p><a class=\"btn btn-primary\" href=\"/app\">{back}</a></main></body></html>",
            lang = escape_html(&i18n::locale()),
            dir = i18n::text_direction(),
            status = status.as_u16(),
            message = escape_html(&message),
            back = escape_html(&i18n::tr("common.back_to_the_app")),
        );
        (status, Html(html)).into_response()
    }
}

pub(super) fn render(state: &AppState, name: &str, ctx: Value) -> Result<String, AppError> {
    let env = state.templates.env();
    let template = env.get_template(name)?;
    let html = template.render(ctx).map_err(AppError::from)?;
    if state.dev_reload {
        Ok(dev::inject_reload_script(html))
    } else {
        Ok(html)
    }
}

#[cfg(test)]
mod tests {
    use super::AppError;
    use axum::body::to_bytes;
    use axum::response::IntoResponse;

    #[tokio::test]
    async fn error_fallback_page_uses_svg_brand_mark() {
        let response = AppError::NotFound.into_response();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(html.contains("icons.svg#i-logo"));
        assert!(!html.contains("<span class=\"brand-mark\">h</span>"));
    }
}
