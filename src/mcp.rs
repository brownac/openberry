//! MCP server endpoint (`POST /mcp`), Streamable HTTP transport in its
//! stateless, JSON-response form: no `Mcp-Session-Id`, no server-initiated
//! SSE stream (a `GET` gets 405). Every tool is request/response, so a single
//! JSON response per request is sufficient for Claude, ChatGPT and other
//! Streamable HTTP clients.
//!
//! Authentication is OAuth bearer-token based (see `crate::oauth`): a missing
//! or invalid token gets the RFC 9728 protected-resource discovery hint in
//! `WWW-Authenticate`, which is how MCP clients kick off the OAuth flow.

pub mod tools;

use axum::{
    extract::State,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

use crate::oauth::{self, TokenAuth};
use crate::web::AppState;

const SUPPORTED_PROTOCOLS: &[&str] = &[
    "2025-06-18",
    "2025-11-25",
    "2025-03-26",
    "2024-11-05",
];
const LATEST_PROTOCOL: &str = "2025-06-18";

enum Outcome {
    Respond(Value),
    Notification,
    InsufficientScope(&'static str),
}

use Outcome::Notification as Respondless;

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn unauthorized_response(base: &str, insufficient_scope: Option<&str>) -> Response {
    let mut challenge = format!(
        "Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource\""
    );
    let (status, message) = match insufficient_scope {
        Some(scope) => {
            challenge.push_str(&format!(", error=\"insufficient_scope\", scope=\"{scope}\""));
            (StatusCode::FORBIDDEN, "insufficient_scope")
        }
        None => {
            challenge.push_str(", scope=\"read write\"");
            (StatusCode::UNAUTHORIZED, "unauthorized")
        }
    };
    let mut response = (
        status,
        Json(rpc_error(&Value::Null, -32001, message)),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&challenge) {
        response.headers_mut().insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

async fn process_message(state: &AppState, auth: &TokenAuth, message: &Value) -> Outcome {
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return Outcome::Respond(rpc_error(&id, -32600, "Invalid request: missing method."));
    };
    if method.starts_with("notifications/") {
        return Respondless;
    }
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let protocol = if SUPPORTED_PROTOCOLS.contains(&requested) {
                requested.to_string()
            } else {
                LATEST_PROTOCOL.to_string()
            };
            Outcome::Respond(rpc_result(
                &id,
                json!({
                    "protocolVersion": protocol,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": "openberry",
                        "title": "OpenBerry Baby Tracker",
                        "version": crate::version::VERSION,
                    },
                    "instructions": "OpenBerry logs baby sleep, nursing, bottles, diapers, pumping, solids, growth, medicine, vaccination, temperature and milestones for one family. Call list_children first if you do not know the child_id. Times should be RFC 3339 with a UTC offset (for example 2026-12-24T09:30:00-05:00). Amounts are canonical: millilitres, grams, millimetres and degrees Celsius.",
                }),
            ))
        }
        "ping" => Outcome::Respond(rpc_result(&id, json!({}))),
        "tools/list" => {
            Outcome::Respond(rpc_result(&id, json!({ "tools": tools::tool_definitions() })))
        }
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Outcome::Respond(rpc_error(&id, -32602, "Missing tool name."));
            };
            let Some(required_scope) = tools::tool_scope(name) else {
                return Outcome::Respond(rpc_error(
                    &id,
                    -32602,
                    &format!("Unknown tool: {name}"),
                ));
            };
            let allowed = if required_scope == "write" {
                auth.has_write()
            } else {
                auth.has_read()
            };
            if !allowed {
                return Outcome::InsufficientScope(required_scope);
            }
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match tools::call_tool(&state.db, &auth.user, name, arguments).await {
                Ok((text, structured)) => Outcome::Respond(rpc_result(
                    &id,
                    json!({
                        "content": [{ "type": "text", "text": text }],
                        "structuredContent": structured,
                        "isError": false,
                    }),
                )),
                Err(message) => Outcome::Respond(rpc_result(
                    &id,
                    json!({
                        "content": [{ "type": "text", "text": message }],
                        "structuredContent": { "error": message },
                        "isError": true,
                    }),
                )),
            }
        }
        _ => Outcome::Respond(rpc_error(
            &id,
            -32601,
            &format!("Method not found: {method}"),
        )),
    }
}

pub async fn handle_mcp(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let base = oauth::base_url(&headers);
    let resource = oauth::resource_url(&base);
    let auth = match bearer_token(&headers) {
        Some(token) => match oauth::authenticate_access_token(&state.db, &token, &resource).await {
            Ok(Some(auth)) => auth,
            Ok(None) => return unauthorized_response(&base, None),
            Err(err) => {
                tracing::error!(error = %err, "mcp auth lookup failed");
                return unauthorized_response(&base, None);
            }
        },
        None => return unauthorized_response(&base, None),
    };

    // Batch (older protocol revisions) or single message.
    if let Some(items) = body.as_array() {
        let mut results = Vec::new();
        for item in items {
            match process_message(&state, &auth, item).await {
                Outcome::Respond(value) => results.push(value),
                Respondless => {}
                Outcome::InsufficientScope(scope) => {
                    return unauthorized_response(&base, Some(scope))
                }
            }
        }
        if results.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return Json(Value::Array(results)).into_response();
    }

    match process_message(&state, &auth, &body).await {
        Outcome::Respond(value) => Json(value).into_response(),
        Respondless => StatusCode::ACCEPTED.into_response(),
        Outcome::InsufficientScope(scope) => unauthorized_response(&base, Some(scope)),
    }
}

/// Stateless server: no standalone SSE stream and no session to delete.
pub async fn method_not_allowed() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(rpc_error(
            &Value::Null,
            -32601,
            "This MCP server is stateless and does not offer a GET stream.",
        )),
    )
        .into_response()
}
