//! OAuth 2.1 authorization server for the MCP endpoint (`/mcp`).
//!
//! Self-hosted and single-issuer: there is no JWT signing key. Access and
//! refresh tokens are opaque, stored as SHA-256 hashes, and revocable in
//! Settings. The issuer URL is derived from each request (forwarded proto /
//! host headers) unless `PUBLIC_BASE_URL` pins it, because OpenBerry is
//! typically self-hosted behind a reverse proxy with no app-level config.
//!
//! Lifetimes: access tokens are short-lived (default 1h) and silently
//! refreshed by MCP clients; refresh tokens rotate on every use and slide
//! forward (default 365 days from last use). A user only re-authenticates
//! after a year of inactivity, a revocation, or a scope increase.

use std::collections::HashSet;

use axum::{
    extract::{Form, OriginalUri, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Extension, Json,
};
use base64::{engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}, Engine as _};
use libsql::{params, Connection};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::auth::{self, CurrentUser};
use crate::i18n;
use crate::db::Db;
use crate::web::helpers::secured;
use crate::web::AppState;

pub const READ_SCOPE: &str = "read";
pub const WRITE_SCOPE: &str = "write";
const CODE_TTL_SECS: i64 = 10 * 60;

fn env_ttl(name: &str, default: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|value| *value >= 60)
        .unwrap_or(default)
}

pub fn access_ttl_secs() -> i64 {
    env_ttl("MCP_ACCESS_TOKEN_TTL_SECS", 3600)
}

pub fn refresh_ttl_secs() -> i64 {
    env_ttl("MCP_REFRESH_TOKEN_TTL_SECS", 365 * 24 * 60 * 60)
}

// ---------------------------------------------------------------------------
// Base URL derivation
// ---------------------------------------------------------------------------

fn valid_host(host: &str) -> bool {
    if host.is_empty()
        || host.len() > 253
        || host
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']')))
    {
        return false;
    }
    if let Some(rest) = host.strip_prefix('[') {
        // IPv6 literal, optionally with :port.
        let Some(end) = rest.find(']') else { return false };
        let tail = &rest[end + 1..];
        return tail.is_empty()
            || tail
                .strip_prefix(':')
                .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    }
    // Hostname, optionally with one :port.
    let mut parts = host.split(':');
    let name = parts.next().unwrap_or("");
    let port = parts.next();
    if parts.next().is_some() {
        return false;
    }
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && port.is_none_or(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}

/// The public origin of this deployment, derived from the request unless
/// `PUBLIC_BASE_URL` is set (an escape hatch for proxies that strip the
/// forwarded headers).
pub fn base_url(headers: &HeaderMap) -> String {
    if let Ok(pinned) = std::env::var("PUBLIC_BASE_URL") {
        let pinned = pinned.trim().trim_end_matches('/');
        if (pinned.starts_with("https://") || pinned.starts_with("http://"))
            && url::Url::parse(pinned).is_ok_and(|url| {
                url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
            })
        {
            return pinned.to_string();
        }
    }

    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .filter(|value| value == "https" || value == "http")
        .unwrap_or_else(|| "http".to_string());

    let host = headers
        .get("x-forwarded-host")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            headers
                .get(header::HOST)
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
        })
        .filter(|value| valid_host(value))
        .unwrap_or("localhost")
        .to_ascii_lowercase();

    let host = if scheme == "https" {
        host.strip_suffix(":443").unwrap_or(&host).to_string()
    } else {
        host.strip_suffix(":80").unwrap_or(&host).to_string()
    };
    format!("{scheme}://{host}")
}

pub fn resource_url(base: &str) -> String {
    format!("{base}/mcp")
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

pub fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn random_token() -> String {
    format!(
        "{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

pub fn pkce_s256(verifier: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let (a, b) = (left.as_bytes(), right.as_bytes());
    let mut diff = a.len() ^ b.len();
    for index in 0..a.len().max(b.len()) {
        let x = a.get(index).copied().unwrap_or(0);
        let y = b.get(index).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

/// Percent-encode everything except RFC 3986 unreserved characters.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && bytes[index + 1].is_ascii_hexdigit()
            && bytes[index + 2].is_ascii_hexdigit()
        {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn form_decode(input: &str) -> String {
    percent_decode(&input.replace('+', " "))
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Canonicalizes a scope string to the grant scopes we issue (`read` /
/// `write`). Unknown scopes are dropped; `offline_access` is accepted but
/// not stored, because refresh tokens are always issued for MCP grants.
pub fn normalize_scopes(raw: &str) -> Vec<String> {
    let wanted: HashSet<&str> = raw.split_whitespace().collect();
    [READ_SCOPE, WRITE_SCOPE]
        .into_iter()
        .filter(|scope| wanted.contains(scope))
        .map(str::to_string)
        .collect()
}

fn scopes_string(scopes: &[String]) -> String {
    scopes.join(" ")
}

fn scopes_subset(requested: &[String], allowed: &[String]) -> bool {
    requested.iter().all(|scope| allowed.iter().any(|a| a == scope))
}

fn scopes_superset(held: &[String], needed: &[String]) -> bool {
    scopes_subset(needed, held)
}

fn parse_scope_list(stored: &str) -> Vec<String> {
    normalize_scopes(stored)
}

fn valid_redirect_uri(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some_and(|host| !host.is_empty()),
        "http" => matches!(
            url.host_str(),
            Some("localhost") | Some("127.0.0.1") | Some("::1")
        ),
        _ => false,
    }
}

fn append_query(uri: &str, params: &[(&str, &str)]) -> String {
    let separator = if uri.contains('?') { '&' } else { '?' };
    let query = params
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{uri}{separator}{query}")
}

fn json_body(status: StatusCode, body: serde_json::Value) -> Response {
    let mut response = (status, Json(body)).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    headers.insert(
        header::PRAGMA,
        header::HeaderValue::from_static("no-cache"),
    );
    response
}

fn oauth_error(status: StatusCode, error: &str, description: &str) -> Response {
    json_body(
        status,
        serde_json::json!({ "error": error, "error_description": description }),
    )
}

fn db_error(context: &str) -> String {
    format!("database error in {context}")
}

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret_hash: Option<String>,
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub scope: Vec<String>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct Grant {
    pub id: i64,
    pub user_id: i64,
    pub client_id: String,
    pub scope: Vec<String>,
    pub resource: String,
    pub refresh_expires_at: i64,
    pub revoked_at: Option<i64>,
}

impl Grant {
    fn is_active(&self, now: i64) -> bool {
        self.revoked_at.is_none() && self.refresh_expires_at > now
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct GrantSummary {
    pub id: i64,
    pub client_name: String,
    pub scope: String,
    pub resource: String,
    pub created_at: i64,
    pub refresh_expires_at: i64,
    pub last_used_at: Option<i64>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct TokenAuth {
    pub user: CurrentUser,
    pub grant_id: i64,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub resource: String,
}

impl TokenAuth {
    pub fn has_read(&self) -> bool {
        self.scopes.iter().any(|s| s == READ_SCOPE || s == WRITE_SCOPE)
    }

    pub fn has_write(&self) -> bool {
        // A view-only caregiver never gets write access, even from a token
        // that was issued before their role changed.
        self.user.can_write() && self.scopes.iter().any(|s| s == WRITE_SCOPE)
    }
}

fn client_from_row(row: &libsql::Row) -> Result<OAuthClient, String> {
    let redirects_raw: String = row.get(3).map_err(|_| db_error("client row"))?;
    let scope_raw: String = row.get(4).map_err(|_| db_error("client row"))?;
    Ok(OAuthClient {
        client_id: row.get(0).map_err(|_| db_error("client row"))?,
        client_secret_hash: row.get(1).map_err(|_| db_error("client row"))?,
        name: row.get(2).map_err(|_| db_error("client row"))?,
        redirect_uris: serde_json::from_str(&redirects_raw).unwrap_or_default(),
        scope: parse_scope_list(&scope_raw),
    })
}

async fn get_client(conn: &Connection, client_id: &str) -> Result<Option<OAuthClient>, String> {
    let mut rows = conn
        .query(
            "SELECT client_id, client_secret_hash, name, redirect_uris, scope
             FROM oauth_clients WHERE client_id = ?1 LIMIT 1",
            [client_id],
        )
        .await
        .map_err(|_| db_error("client lookup"))?;
    match rows.next().await.map_err(|_| db_error("client lookup"))? {
        Some(row) => Ok(Some(client_from_row(&row)?)),
        None => Ok(None),
    }
}

fn grant_from_row(row: &libsql::Row) -> Result<Grant, String> {
    let scope_raw: String = row.get(3).map_err(|_| db_error("grant row"))?;
    Ok(Grant {
        id: row.get(0).map_err(|_| db_error("grant row"))?,
        user_id: row.get(1).map_err(|_| db_error("grant row"))?,
        client_id: row.get(2).map_err(|_| db_error("grant row"))?,
        scope: parse_scope_list(&scope_raw),
        resource: row.get(4).map_err(|_| db_error("grant row"))?,
        refresh_expires_at: row.get(5).map_err(|_| db_error("grant row"))?,
        revoked_at: row.get(6).map_err(|_| db_error("grant row"))?,
    })
}

const GRANT_SELECT: &str = "SELECT id, user_id, client_id, scope, resource, refresh_expires_at, revoked_at \
     FROM oauth_grants";

async fn get_grant(conn: &Connection, grant_id: i64) -> Result<Option<Grant>, String> {
    let sql = format!("{GRANT_SELECT} WHERE id = ?1 LIMIT 1");
    let mut rows = conn
        .query(&sql, [grant_id])
        .await
        .map_err(|_| db_error("grant lookup"))?;
    match rows.next().await.map_err(|_| db_error("grant lookup"))? {
        Some(row) => Ok(Some(grant_from_row(&row)?)),
        None => Ok(None),
    }
}

async fn find_active_grant(
    conn: &Connection,
    user_id: i64,
    client_id: &str,
    resource: &str,
    now: i64,
) -> Result<Option<Grant>, String> {
    let sql = format!(
        "{GRANT_SELECT} WHERE user_id = ?1 AND client_id = ?2 AND resource = ?3
         AND revoked_at IS NULL AND refresh_expires_at > ?4
         ORDER BY id DESC LIMIT 1"
    );
    let mut rows = conn
        .query(&sql, params![user_id, client_id, resource, now])
        .await
        .map_err(|_| db_error("grant lookup"))?;
    match rows.next().await.map_err(|_| db_error("grant lookup"))? {
        Some(row) => Ok(Some(grant_from_row(&row)?)),
        None => Ok(None),
    }
}

async fn revoke_grant(conn: &Connection, grant_id: i64, now: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE oauth_grants SET revoked_at = COALESCE(revoked_at, ?1) WHERE id = ?2",
        params![now, grant_id],
    )
    .await
    .map_err(|_| db_error("grant revoke"))?;
    Ok(())
}

pub async fn list_grants_for_user(db: &Db, user_id: i64) -> Result<Vec<GrantSummary>, String> {
    let conn = db.conn().map_err(|_| db_error("connection"))?;
    let mut rows = conn
        .query(
            "SELECT g.id, c.name, g.scope, g.resource, g.created_at,
                    g.refresh_expires_at, MAX(t.last_used_at)
             FROM oauth_grants g
             JOIN oauth_clients c ON c.client_id = g.client_id
             LEFT JOIN oauth_access_tokens t ON t.grant_id = g.id
             WHERE g.user_id = ?1 AND g.revoked_at IS NULL
             GROUP BY g.id ORDER BY g.created_at DESC, g.id DESC",
            [user_id],
        )
        .await
        .map_err(|_| db_error("grant list"))?;
    let mut grants = Vec::new();
    while let Some(row) = rows.next().await.map_err(|_| db_error("grant list"))? {
        grants.push(GrantSummary {
            id: row.get(0).map_err(|_| db_error("grant row"))?,
            client_name: row.get(1).map_err(|_| db_error("grant row"))?,
            scope: row.get(2).map_err(|_| db_error("grant row"))?,
            resource: row.get(3).map_err(|_| db_error("grant row"))?,
            created_at: row.get(4).map_err(|_| db_error("grant row"))?,
            refresh_expires_at: row.get(5).map_err(|_| db_error("grant row"))?,
            last_used_at: row.get(6).map_err(|_| db_error("grant row"))?,
        });
    }
    Ok(grants)
}

pub async fn revoke_grant_for_user(db: &Db, user_id: i64, grant_id: i64) -> Result<bool, String> {
    let conn = db.conn().map_err(|_| db_error("connection"))?;
    let now = auth::now_ts();
    let changed = conn
        .execute(
            "UPDATE oauth_grants SET revoked_at = ?1
             WHERE id = ?2 AND user_id = ?3 AND revoked_at IS NULL",
            params![now, grant_id, user_id],
        )
        .await
        .map_err(|_| db_error("grant revoke"))?;
    Ok(changed > 0)
}

struct IssuedTokens {
    access_token: String,
    refresh_token: String,
    access_expires_at: i64,
}

async fn issue_tokens(
    conn: &Connection,
    grant: &Grant,
    scopes: &[String],
    now: i64,
) -> Result<IssuedTokens, String> {
    let access_token = random_token();
    let refresh_token = random_token();
    let access_expires_at = now + access_ttl_secs();
    conn.execute(
        "INSERT INTO oauth_access_tokens (token_hash, grant_id, scope, expires_at, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            hash_token(&access_token).as_str(),
            grant.id,
            scopes_string(scopes).as_str(),
            access_expires_at,
            now
        ],
    )
    .await
    .map_err(|_| db_error("access token insert"))?;
    conn.execute(
        "INSERT INTO oauth_refresh_tokens (token_hash, grant_id, expires_at, created_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            hash_token(&refresh_token).as_str(),
            grant.id,
            grant.refresh_expires_at,
            now
        ],
    )
    .await
    .map_err(|_| db_error("refresh token insert"))?;
    Ok(IssuedTokens {
        access_token,
        refresh_token,
        access_expires_at,
    })
}

pub async fn authenticate_access_token(
    db: &Db,
    token: &str,
    resource: &str,
) -> Result<Option<TokenAuth>, String> {
    let conn = db.conn().map_err(|_| db_error("connection"))?;
    let now = auth::now_ts();
    let mut rows = conn
        .query(
            "SELECT t.grant_id, t.scope, t.expires_at, g.revoked_at, g.resource,
                    g.client_id, g.user_id
             FROM oauth_access_tokens t
             JOIN oauth_grants g ON g.id = t.grant_id
             WHERE t.token_hash = ?1 AND t.revoked_at IS NULL LIMIT 1",
            [hash_token(token).as_str()],
        )
        .await
        .map_err(|_| db_error("token lookup"))?;
    let Some(row) = rows.next().await.map_err(|_| db_error("token lookup"))? else {
        return Ok(None);
    };
    let grant_id: i64 = row.get(0).map_err(|_| db_error("token row"))?;
    let scope_raw: String = row.get(1).map_err(|_| db_error("token row"))?;
    let expires_at: i64 = row.get(2).map_err(|_| db_error("token row"))?;
    let revoked_at: Option<i64> = row.get(3).map_err(|_| db_error("token row"))?;
    let token_resource: String = row.get(4).map_err(|_| db_error("token row"))?;
    let client_id: String = row.get(5).map_err(|_| db_error("token row"))?;
    let user_id: i64 = row.get(6).map_err(|_| db_error("token row"))?;
    if revoked_at.is_some() || expires_at <= now || token_resource != resource {
        return Ok(None);
    }
    let Some(user) = auth::load_user_by_id_conn(&conn, user_id).await? else {
        return Ok(None);
    };
    let _ = conn
        .execute(
            "UPDATE oauth_access_tokens SET last_used_at = ?1 WHERE token_hash = ?2",
            params![now, hash_token(token).as_str()],
        )
        .await;
    Ok(Some(TokenAuth {
        user,
        grant_id,
        client_id,
        scopes: parse_scope_list(&scope_raw),
        resource: token_resource,
    }))
}

// ---------------------------------------------------------------------------
// Discovery (RFC 8414 / RFC 9728)
// ---------------------------------------------------------------------------

pub async fn authorization_metadata(headers: HeaderMap) -> Response {
    let base = base_url(&headers);
    json_body(
        StatusCode::OK,
        serde_json::json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/oauth/authorize"),
            "token_endpoint": format!("{base}/oauth/token"),
            "registration_endpoint": format!("{base}/oauth/register"),
            "revocation_endpoint": format!("{base}/oauth/revoke"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none", "client_secret_basic", "client_secret_post"],
            "revocation_endpoint_auth_methods_supported": ["none", "client_secret_basic", "client_secret_post"],
            "scopes_supported": [READ_SCOPE, WRITE_SCOPE],
            "require_pushed_authorization_requests": false,
        }),
    )
}

pub async fn protected_resource_metadata(headers: HeaderMap) -> Response {
    let base = base_url(&headers);
    json_body(
        StatusCode::OK,
        serde_json::json!({
            "resource": resource_url(&base),
            "authorization_servers": [base],
            "scopes_supported": [READ_SCOPE, WRITE_SCOPE],
            "bearer_methods_supported": ["header"],
        }),
    )
}

// ---------------------------------------------------------------------------
// Dynamic client registration (RFC 7591)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct RegisterRequest {
    client_name: Option<String>,
    redirect_uris: Vec<String>,
    scope: Option<String>,
    #[allow(dead_code)]
    grant_types: Option<Vec<String>>,
    #[allow(dead_code)]
    response_types: Option<Vec<String>>,
    token_endpoint_auth_method: Option<String>,
}

pub async fn register_client(
    State(state): State<AppState>,
    Json(request): Json<RegisterRequest>,
) -> Response {
    if request.redirect_uris.is_empty() || request.redirect_uris.len() > 10 {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            "Provide between 1 and 10 redirect URIs.",
        );
    }
    if !request.redirect_uris.iter().all(|uri| valid_redirect_uri(uri)) {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            "Redirect URIs must be https (or http on localhost) without a fragment.",
        );
    }
    let auth_method = request
        .token_endpoint_auth_method
        .as_deref()
        .unwrap_or("none")
        .trim();
    if !matches!(
        auth_method,
        "none" | "client_secret_basic" | "client_secret_post"
    ) {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "Unsupported token_endpoint_auth_method.",
        );
    }
    let name = request
        .client_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("MCP client")
        .chars()
        .take(100)
        .collect::<String>();
    let mut scopes = request
        .scope
        .as_deref()
        .map(normalize_scopes)
        .unwrap_or_default();
    if scopes.is_empty() {
        scopes = vec![READ_SCOPE.to_string(), WRITE_SCOPE.to_string()];
    }
    let client_id = Uuid::new_v4().to_string();
    let client_secret = if auth_method == "none" {
        None
    } else {
        Some(random_token())
    };
    let secret_hash = client_secret.as_deref().map(hash_token);
    let now = auth::now_ts();
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
    };
    let redirects_json = serde_json::to_string(&request.redirect_uris).unwrap_or_else(|_| "[]".into());
    if let Err(err) = conn
        .execute(
            "INSERT INTO oauth_clients (client_id, client_secret_hash, name, redirect_uris, scope, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                client_id.as_str(),
                secret_hash.as_deref(),
                name.as_str(),
                redirects_json.as_str(),
                scopes_string(&scopes).as_str(),
                now
            ],
        )
        .await
    {
        tracing::error!(error = %err, "oauth client insert failed");
        return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again");
    }
    let mut body = serde_json::json!({
        "client_id": client_id,
        "client_name": name,
        "redirect_uris": request.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "scope": scopes_string(&scopes),
        "token_endpoint_auth_method": auth_method,
        "issued_at": now,
    });
    if let Some(secret) = &client_secret {
        body["client_secret"] = serde_json::Value::String(secret.clone());
    }
    json_body(StatusCode::CREATED, body)
}

// ---------------------------------------------------------------------------
// Authorization endpoint + consent
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct AuthorizeQuery {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    scope: Option<String>,
    state: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    resource: Option<String>,
}

struct AuthorizedRequest {
    client: OAuthClient,
    redirect_uri: String,
    scopes: Vec<String>,
    state: String,
    code_challenge: String,
    resource: String,
}

fn redirect_error(redirect_uri: &str, error: &str, description: &str, state: &str) -> Response {
    let mut params: Vec<(&str, &str)> = vec![("error", error), ("error_description", description)];
    if !state.is_empty() {
        params.push(("state", state));
    }
    Redirect::to(&append_query(redirect_uri, &params)).into_response()
}

fn redirect_success(redirect_uri: &str, code: &str, state: &str) -> Response {
    let mut params: Vec<(&str, &str)> = vec![("code", code)];
    if !state.is_empty() {
        params.push(("state", state));
    }
    Redirect::to(&append_query(redirect_uri, &params)).into_response()
}

async fn validate_authorize(
    conn: &Connection,
    base: &str,
    query: &AuthorizeQuery,
) -> Result<AuthorizedRequest, Response> {
    let state = query.state.clone().unwrap_or_default();
    let Some(client_id) = query.client_id.as_deref().map(str::trim).filter(|v| !v.is_empty()) else {
        return Err(oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing client_id.",
        ));
    };
    let client = match get_client(conn, client_id).await {
        Ok(Some(client)) => client,
        Ok(None) => {
            return Err(oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client",
                "Unknown client_id.",
            ))
        }
        Err(_) => {
            return Err(oauth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "try again",
            ))
        }
    };
    let Some(redirect_uri) = query.redirect_uri.as_deref().filter(|v| !v.is_empty()) else {
        return Err(oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing redirect_uri.",
        ));
    };
    if !client.redirect_uris.iter().any(|uri| uri == redirect_uri) {
        return Err(oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "redirect_uri is not registered for this client.",
        ));
    }
    let err = |error: &'static str, description: &'static str| {
        redirect_error(redirect_uri, error, description, &state)
    };
    if query.response_type.as_deref() != Some("code") {
        return Err(err("unsupported_response_type", "Only response_type=code is supported."));
    }
    if query.code_challenge_method.as_deref() != Some("S256") {
        return Err(err("invalid_request", "PKCE with S256 is required."));
    }
    let challenge = query.code_challenge.clone().unwrap_or_default();
    if !(43..=128).contains(&challenge.len())
        || !challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
    {
        return Err(err("invalid_request", "Invalid code_challenge."));
    }
    let resource = resource_url(base);
    if let Some(requested) = query.resource.as_deref().filter(|v| !v.is_empty()) {
        if requested != resource {
            return Err(err("invalid_target", "Unknown resource."));
        }
    }
    let scopes = match query.scope.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            let scopes = normalize_scopes(raw);
            if scopes.is_empty() {
                client.scope.clone()
            } else {
                scopes
            }
        }
        _ => client.scope.clone(),
    };
    if !scopes_subset(&scopes, &client.scope) {
        return Err(err("invalid_scope", "Requested scope exceeds this client's registration."));
    }
    Ok(AuthorizedRequest {
        client,
        redirect_uri: redirect_uri.to_string(),
        scopes,
        state,
        code_challenge: challenge,
        resource,
    })
}

async fn create_code(
    conn: &Connection,
    request: &AuthorizedRequest,
    user_id: i64,
    grant_id: i64,
    scopes: &[String],
    now: i64,
) -> Result<String, String> {
    let _ = conn
        .execute("DELETE FROM oauth_auth_codes WHERE expires_at <= ?1", [now])
        .await;
    let code = random_token();
    conn.execute(
        "INSERT INTO oauth_auth_codes
            (code_hash, client_id, user_id, grant_id, redirect_uri, code_challenge, scope, resource, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            hash_token(&code).as_str(),
            request.client.client_id.as_str(),
            user_id,
            grant_id,
            request.redirect_uri.as_str(),
            request.code_challenge.as_str(),
            scopes_string(scopes).as_str(),
            request.resource.as_str(),
            now + CODE_TTL_SECS
        ],
    )
    .await
    .map_err(|_| db_error("auth code insert"))?;
    Ok(code)
}

fn consent_page(
    user: &CurrentUser,
    request: &AuthorizedRequest,
) -> String {
    let read_checked = if request.scopes.iter().any(|s| s == READ_SCOPE) {
        " checked"
    } else {
        ""
    };
    let write_checked = if request.scopes.iter().any(|s| s == WRITE_SCOPE) {
        " checked"
    } else {
        ""
    };
    let write_disabled = if user.can_write() { "" } else { " disabled" };
    let role_hint = if user.can_write() {
        String::new()
    } else {
        format!(
            "<p class=\"field-hint\">{}</p>",
            html_escape(&i18n::tr(
                "oauth.view_only_caregivers_can_only_grant_read_access",
            ))
        )
    };
    let hidden = |name: &str, value: &str| {
        format!(
            "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
            html_escape(value)
        )
    };
    let client_name = html_escape(&request.client.name);
    let title = i18n::trf("oauth.connect_name", &[("name", client_name.clone())]);
    let heading = i18n::trf(
        "oauth.connect_name_to_openberry",
        &[("name", client_name.clone())],
    );
    let intro = i18n::trf(
        "oauth.name_is_asking_for_access_to_your_openberry_account_email_family_family_c1892e",
        &[
            ("name", client_name),
            ("email", html_escape(&user.email)),
            ("family", html_escape(&user.family_name)),
        ],
    );
    let access_note = i18n::tr(
        "oauth.access_lasts_about_a_year_of_activity_and_can_be_revoked_any_time_in_777f65",
    );
    let allow = i18n::tr("oauth.allow");
    let deny = i18n::tr("oauth.deny");
    format!(
        "<!doctype html><html lang=\"{lang}\" dir=\"{dir}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title} · OpenBerry</title><link rel=\"stylesheet\" href=\"/static/style.css\"></head>\
         <body class=\"auth-body\"><main class=\"auth-shell\">\
         <section class=\"auth-card card\">\
         <h1>{heading}</h1>\
         <p>{intro}</p>\
         <form method=\"post\" action=\"/oauth/authorize\" class=\"auth-form\">\
         {h_client}{h_redirect}{h_state}{h_challenge}{h_method}{h_resource}\
         <label class=\"tracking-option\"><input type=\"checkbox\" name=\"scope\" value=\"read\"{read_checked}> \
         <span class=\"tracking-option-copy\"><strong>{read_label}</strong><small>{read_desc}</small></span></label>\
         <label class=\"tracking-option\"><input type=\"checkbox\" name=\"scope\" value=\"write\"{write_checked}{write_disabled}> \
         <span class=\"tracking-option-copy\"><strong>{write_label}</strong><small>{write_desc}</small></span></label>\
         {role_hint}\
         <p class=\"field-hint\">{access_note}</p>\
         <button type=\"submit\" name=\"decision\" value=\"allow\" class=\"btn btn-primary btn-block\">{allow}</button>\
         <button type=\"submit\" name=\"decision\" value=\"deny\" class=\"btn btn-ghost btn-block\">{deny}</button>\
         </form></section></main></body></html>",
        lang = html_escape(&i18n::locale()),
        dir = i18n::text_direction(),
        title = title,
        heading = heading,
        intro = intro,
        h_client = hidden("client_id", &request.client.client_id),
        h_redirect = hidden("redirect_uri", &request.redirect_uri),
        h_state = hidden("state", &request.state),
        h_challenge = hidden("code_challenge", &request.code_challenge),
        h_method = hidden("code_challenge_method", "S256"),
        h_resource = hidden("resource", &request.resource),
        read_checked = read_checked,
        read_label = html_escape(&i18n::tr("settings.scope_read")),
        read_desc = html_escape(&i18n::tr(
            "oauth.children_logs_sleep_feeds_diapers_and_more_reports_insights_and_timers",
        )),
        write_checked = write_checked,
        write_disabled = write_disabled,
        write_label = html_escape(&i18n::tr("settings.scope_write")),
        write_desc = html_escape(&i18n::tr(
            "oauth.create_and_delete_logs_run_timers_and_change_family_settings",
        )),
        role_hint = role_hint,
        access_note = html_escape(&access_note),
        allow = html_escape(&allow),
        deny = html_escape(&deny),
    )
}

fn login_redirect(state: &AppState, headers: &HeaderMap, next_path: &str) -> Response {
    let mut response = Redirect::to("/login").into_response();
    let secure_flag = if secured(state, headers) { "; Secure" } else { "" };
    let cookie = format!(
        "oauth_next={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=600{secure_flag}",
        percent_encode(next_path)
    );
    if let Ok(value) = axum::http::HeaderValue::from_str(&cookie) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

pub async fn authorize_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<AuthorizeQuery>,
) -> Response {
    let base = base_url(&headers);
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
    };
    let mut request = match validate_authorize(&conn, &base, &query).await {
        Ok(request) => request,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let user = match auth::current_user_from_headers(&state.db, &headers).await {
        Ok(Some(user)) => user,
        Ok(None) => {
            let next = uri
                .path_and_query()
                .map(|pq| pq.as_str().to_string())
                .unwrap_or_else(|| "/oauth/authorize".to_string());
            return login_redirect(&state, &headers, &next);
        }
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
    };
    if !user.can_write() {
        request.scopes.retain(|scope| scope != WRITE_SCOPE);
        if request.scopes.is_empty() {
            return redirect_error(
                &request.redirect_uri,
                "invalid_scope",
                "View-only caregivers can only grant read access.",
                &request.state,
            );
        }
    }
    // Skip the consent screen when an active grant already covers the ask.
    if let Ok(Some(grant)) = find_active_grant(&conn, user.id, &request.client.client_id, &request.resource, now).await {
        if scopes_superset(&grant.scope, &request.scopes) {
            return match create_code(&conn, &request, user.id, grant.id, &request.scopes, now).await {
                Ok(code) => redirect_success(&request.redirect_uri, &code, &request.state),
                Err(_) => oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            };
        }
    }
    Html(consent_page(&user, &request)).into_response()
}

fn form_multi(body: &str) -> Vec<(String, String)> {
    url::form_urlencoded::parse(body.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn form_first<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

pub async fn authorize_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let base = base_url(&headers);
    // Reject cross-origin consent submissions when the browser sends Origin.
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if origin.trim_end_matches('/') != base {
            return oauth_error(StatusCode::FORBIDDEN, "invalid_request", "Bad origin.");
        }
    }
    let pairs = form_multi(&body);
    let first = |key: &str| form_first(&pairs, key).unwrap_or("").to_string();
    let query = AuthorizeQuery {
        // The consent form only carries the bindings an authorize request
        // needs; response_type is implicitly `code` (enforced by validation).
        response_type: Some("code".to_string()),
        client_id: Some(first("client_id")),
        redirect_uri: Some(first("redirect_uri")),
        scope: None,
        state: Some(first("state")),
        code_challenge: Some(first("code_challenge")),
        code_challenge_method: Some(first("code_challenge_method")),
        resource: Some(first("resource")),
    };
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
    };
    let request = match validate_authorize(&conn, &base, &query).await {
        Ok(request) => request,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let user = match auth::current_user_from_headers(&state.db, &headers).await {
        Ok(Some(user)) => user,
        Ok(None) => {
            let mut next = format!("/oauth/authorize?client_id={}", percent_encode(&request.client.client_id));
            for (key, value) in [
                ("redirect_uri", request.redirect_uri.as_str()),
                ("state", request.state.as_str()),
                ("code_challenge", request.code_challenge.as_str()),
                ("response_type", "code"),
                ("code_challenge_method", "S256"),
                ("resource", request.resource.as_str()),
                ("scope", &scopes_string(&request.scopes)),
            ] {
                next.push_str(&format!("&{key}={}", percent_encode(value)));
            }
            return login_redirect(&state, &headers, &next);
        }
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
    };
    if first("decision") != "allow" {
        return redirect_error(
            &request.redirect_uri,
            "access_denied",
            "The user denied the request.",
            &request.state,
        );
    }
    let submitted_raw: Vec<String> = pairs
        .iter()
        .filter(|(k, _)| k == "scope")
        .map(|(_, v)| v.clone())
        .collect();
    let mut scopes = normalize_scopes(&submitted_raw.join(" "));
    if !user.can_write() {
        scopes.retain(|scope| scope != WRITE_SCOPE);
    }
    if scopes.is_empty() || !scopes_subset(&scopes, &request.scopes) {
        return redirect_error(
            &request.redirect_uri,
            "invalid_scope",
            "Choose at least one permission that was requested.",
            &request.state,
        );
    }
    // Reuse an existing grant that covers these scopes; otherwise create one
    // (scope escalation gets a fresh grant, leaving old tokens untouched).
    let grant_id = match find_active_grant(&conn, user.id, &request.client.client_id, &request.resource, now).await {
        Ok(Some(existing)) if scopes_superset(&existing.scope, &scopes) => existing.id,
        Ok(_) => {
            let refresh_expires_at = now + refresh_ttl_secs();
            match conn
                .execute(
                    "INSERT INTO oauth_grants (user_id, client_id, scope, resource, created_at, refresh_expires_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        user.id,
                        request.client.client_id.as_str(),
                        scopes_string(&scopes).as_str(),
                        request.resource.as_str(),
                        now,
                        refresh_expires_at
                    ],
                )
                .await
            {
                Ok(_) => conn.last_insert_rowid(),
                Err(_) => {
                    return oauth_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "server_error",
                        "try again",
                    )
                }
            }
        }
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
    };
    match create_code(&conn, &request, user.id, grant_id, &scopes, now).await {
        Ok(code) => redirect_success(&request.redirect_uri, &code, &request.state),
        Err(_) => oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
    }
}

// ---------------------------------------------------------------------------
// Token endpoint
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct TokenForm {
    grant_type: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    scope: Option<String>,
    #[allow(dead_code)]
    resource: Option<String>,
}

async fn authenticate_client(
    conn: &Connection,
    headers: &HeaderMap,
    form: &TokenForm,
) -> Result<OAuthClient, Response> {
    let mut presented_id: Option<String> = None;
    let mut presented_secret: Option<String> = None;
    let mut used_basic = false;
    if let Some(raw) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Basic "))
    {
        used_basic = true;
        if let Ok(decoded) = STANDARD.decode(raw.trim()) {
            if let Ok(text) = String::from_utf8(decoded) {
                if let Some((id, secret)) = text.split_once(':') {
                    presented_id = Some(form_decode(id));
                    presented_secret = Some(form_decode(secret));
                }
            }
        }
    }
    if presented_id.is_none() {
        presented_id = form.client_id.clone();
        presented_secret = form.client_secret.clone();
    }
    let invalid_client = |status: StatusCode| {
        oauth_error(status, "invalid_client", "Client authentication failed.")
    };
    let Some(client_id) = presented_id.filter(|value| !value.trim().is_empty()) else {
        return Err(invalid_client(StatusCode::BAD_REQUEST));
    };
    let client = match get_client(conn, &client_id).await {
        Ok(Some(client)) => client,
        Ok(None) => {
            return Err(invalid_client(if used_basic || presented_secret.is_some() {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::BAD_REQUEST
            }))
        }
        Err(_) => {
            return Err(oauth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "try again",
            ))
        }
    };
    match &client.client_secret_hash {
        Some(expected_hash) => {
            let secret = presented_secret.unwrap_or_default();
            if secret.is_empty() || !constant_time_eq(&hash_token(&secret), expected_hash) {
                return Err(invalid_client(StatusCode::UNAUTHORIZED));
            }
        }
        None => {
            if presented_secret.is_some_and(|secret| !secret.is_empty()) {
                return Err(invalid_client(StatusCode::UNAUTHORIZED));
            }
        }
    }
    Ok(client)
}

fn token_response(issued: &IssuedTokens, scopes: &[String], now: i64) -> Response {
    json_body(
        StatusCode::OK,
        serde_json::json!({
            "access_token": issued.access_token,
            "token_type": "Bearer",
            "expires_in": issued.access_expires_at - now,
            "scope": scopes_string(scopes),
            "refresh_token": issued.refresh_token,
        }),
    )
}

pub async fn token_endpoint(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<TokenForm>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
    };
    let client = match authenticate_client(&conn, &headers, &form).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    let now = auth::now_ts();
    let invalid_grant = |description: &'static str| {
        oauth_error(StatusCode::BAD_REQUEST, "invalid_grant", description)
    };
    match form.grant_type.as_deref().unwrap_or("") {
        "authorization_code" => {
            let code = form.code.clone().unwrap_or_default();
            let verifier = form.code_verifier.clone().unwrap_or_default();
            let redirect_uri = form.redirect_uri.clone().unwrap_or_default();
            if code.is_empty() || verifier.is_empty() || redirect_uri.is_empty() {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "code, redirect_uri and code_verifier are required.",
                );
            }
            if !(43..=128).contains(&verifier.len()) {
                return invalid_grant("Invalid code_verifier.");
            }
            let mut rows = match conn
                .query(
                    "SELECT client_id, user_id, grant_id, redirect_uri, code_challenge, scope, resource, expires_at, used_at
                     FROM oauth_auth_codes WHERE code_hash = ?1 LIMIT 1",
                    [hash_token(&code).as_str()],
                )
                .await
            {
                Ok(rows) => rows,
                Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            };
            let Some(row) = (match rows.next().await {
                Ok(row) => row,
                Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            }) else {
                return invalid_grant("Unknown authorization code.");
            };
            let get_str = |index: i32| row.get::<String>(index).unwrap_or_default();
            let code_client = get_str(0);
            let code_grant_id: i64 = row.get(2).unwrap_or(0);
            let code_redirect = get_str(3);
            let code_challenge = get_str(4);
            let code_scope = get_str(5);
            let code_expires: i64 = row.get(7).unwrap_or(0);
            let code_used: Option<i64> = row.get(8).unwrap_or(None);
            if code_used.is_some() {
                // Replay of a used code: poison any tokens from this grant.
                let _ = revoke_grant(&conn, code_grant_id, now).await;
                return invalid_grant("Authorization code was already used.");
            }
            if code_expires <= now {
                return invalid_grant("Authorization code expired.");
            }
            if code_client != client.client_id || code_redirect != redirect_uri {
                return invalid_grant("Authorization code was issued to a different client or redirect URI.");
            }
            if !constant_time_eq(&pkce_s256(&verifier), &code_challenge) {
                return invalid_grant("PKCE verification failed.");
            }
            let grant = match get_grant(&conn, code_grant_id).await {
                Ok(Some(grant)) => grant,
                Ok(None) => return invalid_grant("Grant no longer exists."),
                Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            };
            if grant.revoked_at.is_some() {
                return invalid_grant("Grant was revoked.");
            }
            if !grant.is_active(now) {
                return invalid_grant("Grant expired.");
            }
            let changed = match conn
                .execute(
                    "UPDATE oauth_auth_codes SET used_at = ?1 WHERE code_hash = ?2 AND used_at IS NULL",
                    params![now, hash_token(&code).as_str()],
                )
                .await
            {
                Ok(changed) => changed,
                Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            };
            if changed == 0 {
                return invalid_grant("Authorization code was already used.");
            }
            let scopes = parse_scope_list(&code_scope);
            match issue_tokens(&conn, &grant, &scopes, now).await {
                Ok(issued) => token_response(&issued, &scopes, now),
                Err(_) => oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            }
        }
        "refresh_token" => {
            let presented = form.refresh_token.clone().unwrap_or_default();
            if presented.is_empty() {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "refresh_token is required.",
                );
            }
            let mut rows = match conn
                .query(
                    "SELECT grant_id, expires_at, used_at, revoked_at
                     FROM oauth_refresh_tokens WHERE token_hash = ?1 LIMIT 1",
                    [hash_token(&presented).as_str()],
                )
                .await
            {
                Ok(rows) => rows,
                Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            };
            let Some(row) = (match rows.next().await {
                Ok(row) => row,
                Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            }) else {
                return invalid_grant("Unknown refresh token.");
            };
            let grant_id: i64 = row.get(0).unwrap_or(0);
            let token_expires: i64 = row.get(1).unwrap_or(0);
            let used_at: Option<i64> = row.get(2).unwrap_or(None);
            let revoked_at: Option<i64> = row.get(3).unwrap_or(None);
            let grant = match get_grant(&conn, grant_id).await {
                Ok(Some(grant)) => grant,
                Ok(None) => return invalid_grant("Grant no longer exists."),
                Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            };
            if grant.client_id != client.client_id {
                return invalid_grant("Refresh token was issued to a different client.");
            }
            if used_at.is_some() || revoked_at.is_some() {
                // Refresh-token reuse: treat as theft, kill the whole grant.
                let _ = revoke_grant(&conn, grant.id, now).await;
                return invalid_grant("Refresh token was already used.");
            }
            if grant.revoked_at.is_some() {
                return invalid_grant("Grant was revoked.");
            }
            if token_expires <= now || !grant.is_active(now) {
                return invalid_grant("Refresh token expired. Please connect again.");
            }
            let scopes = match form.scope.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => {
                    let requested = parse_scope_list(raw);
                    if !scopes_subset(&requested, &grant.scope) {
                        return oauth_error(
                            StatusCode::BAD_REQUEST,
                            "invalid_scope",
                            "Requested scope exceeds the grant.",
                        );
                    }
                    requested
                }
                None => grant.scope.clone(),
            };
            let new_expiry = now + refresh_ttl_secs();
            if conn
                .execute(
                    "UPDATE oauth_refresh_tokens SET used_at = ?1
                     WHERE token_hash = ?2 AND used_at IS NULL AND revoked_at IS NULL",
                    params![now, hash_token(&presented).as_str()],
                )
                .await
                .unwrap_or(0)
                == 0
            {
                let _ = revoke_grant(&conn, grant.id, now).await;
                return invalid_grant("Refresh token was already used.");
            }
            let _ = conn
                .execute(
                    "UPDATE oauth_grants SET refresh_expires_at = ?1 WHERE id = ?2",
                    params![new_expiry, grant.id],
                )
                .await;
            let rotated = Grant {
                refresh_expires_at: new_expiry,
                ..grant
            };
            match issue_tokens(&conn, &rotated, &scopes, now).await {
                Ok(issued) => token_response(&issued, &scopes, now),
                Err(_) => oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "try again"),
            }
        }
        _ => oauth_error(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "Unsupported grant_type.",
        ),
    }
}

// ---------------------------------------------------------------------------
// Revocation (RFC 7009) + Settings management
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct RevokeForm {
    token: Option<String>,
    #[allow(dead_code)]
    token_type_hint: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
}

pub async fn revocation_endpoint(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<RevokeForm>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(conn) => conn,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    // If the caller authenticates as a client, tokens must belong to it.
    let mut caller_client: Option<String> = None;
    let token_form = TokenForm {
        client_id: form.client_id.clone(),
        client_secret: form.client_secret.clone(),
        ..Default::default()
    };
    let has_credentials = headers.contains_key(header::AUTHORIZATION)
        || form.client_id.is_some()
        || form.client_secret.is_some();
    if has_credentials {
        match authenticate_client(&conn, &headers, &token_form).await {
            Ok(client) => caller_client = Some(client.client_id),
            Err(_) => {
                return oauth_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid_client",
                    "Client authentication failed.",
                )
            }
        }
    }
    let token = form.token.clone().unwrap_or_default();
    if token.is_empty() {
        return StatusCode::OK.into_response();
    }
    let now = auth::now_ts();
    let hash = hash_token(&token);
    // Try access token first, then refresh token (which revokes its grant).
    if let Ok(mut rows) = conn
        .query(
            "SELECT t.grant_id, g.client_id FROM oauth_access_tokens t
             JOIN oauth_grants g ON g.id = t.grant_id WHERE t.token_hash = ?1 LIMIT 1",
            [hash.as_str()],
        )
        .await
    {
        if let Ok(Some(row)) = rows.next().await {
            let _grant_id: i64 = row.get(0).unwrap_or(0);
            let owner: String = row.get(1).unwrap_or_default();
            if caller_client.as_deref().is_none_or(|c| c == owner) {
                let _ = conn
                    .execute(
                        "UPDATE oauth_access_tokens SET revoked_at = ?1 WHERE token_hash = ?2",
                        params![now, hash.as_str()],
                    )
                    .await;
            }
            return StatusCode::OK.into_response();
        }
    }
    if let Ok(mut rows) = conn
        .query(
            "SELECT t.grant_id, g.client_id FROM oauth_refresh_tokens t
             JOIN oauth_grants g ON g.id = t.grant_id WHERE t.token_hash = ?1 LIMIT 1",
            [hash.as_str()],
        )
        .await
    {
        if let Ok(Some(row)) = rows.next().await {
            let grant_id: i64 = row.get(0).unwrap_or(0);
            let owner: String = row.get(1).unwrap_or_default();
            if caller_client.as_deref().is_none_or(|c| c == owner) {
                let _ = revoke_grant(&conn, grant_id, now).await;
            }
        }
    }
    StatusCode::OK.into_response()
}

/// Settings → Connected AI apps: revoke one grant.
pub async fn revoke_connection(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(grant_id): Path<i64>,
) -> Response {
    let _ = revoke_grant_for_user(&state.db, user.id, grant_id).await;
    Redirect::to("/settings").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (key, value) in pairs {
            map.insert(
                axum::http::HeaderName::from_static(key),
                axum::http::HeaderValue::from_str(value).unwrap(),
            );
        }
        map
    }

    #[test]
    fn pkce_matches_rfc7636_vector() {
        assert_eq!(
            pkce_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn base_url_derives_from_forwarded_headers() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("PUBLIC_BASE_URL");
        assert_eq!(
            base_url(&headers(&[
                ("x-forwarded-proto", "https"),
                ("x-forwarded-host", "baby.example.com"),
                ("host", "internal:3000"),
            ])),
            "https://baby.example.com"
        );
        assert_eq!(
            base_url(&headers(&[("host", "localhost:3000")])),
            "http://localhost:3000"
        );
        assert_eq!(
            base_url(&headers(&[("host", "baby.example.com:443"), ("x-forwarded-proto", "https")])),
            "https://baby.example.com"
        );
        assert_eq!(base_url(&headers(&[])), "http://localhost");
    }

    #[test]
    fn base_url_honors_pinned_override() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::set_var("PUBLIC_BASE_URL", "https://pinned.example.com/");
        assert_eq!(
            base_url(&headers(&[("host", "other.example.com")])),
            "https://pinned.example.com"
        );
        std::env::remove_var("PUBLIC_BASE_URL");
    }

    #[test]
    fn redirect_uris_require_https_or_loopback() {
        assert!(valid_redirect_uri("https://claude.ai/api/mcp/auth_callback"));
        assert!(valid_redirect_uri("http://localhost:8080/callback"));
        assert!(valid_redirect_uri("http://127.0.0.1:3000/cb"));
        assert!(!valid_redirect_uri("http://evil.example.com/cb"));
        assert!(!valid_redirect_uri("https://example.com/cb#frag"));
        assert!(!valid_redirect_uri("/relative"));
    }

    #[test]
    fn scopes_normalize_to_read_write() {
        assert_eq!(normalize_scopes("write read offline_access"), vec!["read", "write"]);
        assert_eq!(normalize_scopes("openid"), Vec::<String>::new());
        assert!(scopes_superset(&["read".into(), "write".into()], &["read".into()]));
        assert!(!scopes_superset(&["read".into()], &["write".into()]));
    }

    #[test]
    fn revoked_or_expired_grants_are_not_active() {
        let now = 1_000;
        let grant = Grant {
            id: 1,
            user_id: 2,
            client_id: "client".into(),
            scope: vec![READ_SCOPE.into()],
            resource: "https://example.com/mcp".into(),
            refresh_expires_at: now + 60,
            revoked_at: None,
        };
        assert!(grant.is_active(now));
        let mut revoked = grant.clone();
        revoked.revoked_at = Some(now - 1);
        assert!(!revoked.is_active(now));
        let mut expired = grant.clone();
        expired.refresh_expires_at = now;
        assert!(!expired.is_active(now));
    }

    fn token_auth(role: &str, scopes: Vec<String>) -> TokenAuth {
        TokenAuth {
            user: CurrentUser {
                id: 1,
                family_id: 2,
                name: "A".to_string(),
                email: "a@example.com".to_string(),
                role: role.to_string(),
                family_name: "F".to_string(),
                invite_code: "ABCD-EFGH".to_string(),
                units: "metric".to_string(),
                tracked_kinds: Vec::new(),
                day_start_hour: 0,
                initial: "A".to_string(),
            },
            grant_id: 3,
            client_id: "client".to_string(),
            scopes,
            resource: "https://example.com/mcp".to_string(),
        }
    }

    #[test]
    fn viewer_tokens_are_read_only_even_with_write_scope() {
        let scopes = vec![READ_SCOPE.to_string(), WRITE_SCOPE.to_string()];
        let viewer = token_auth(auth::ROLE_VIEWER, scopes.clone());
        assert!(viewer.has_read());
        assert!(!viewer.has_write());
        let editor = token_auth(auth::ROLE_EDITOR, scopes);
        assert!(editor.has_write());
    }

    #[test]
    fn percent_encoding_round_trips() {
        let original = "/oauth/authorize?client_id=a+b&scope=read write";
        assert_eq!(percent_decode(&percent_encode(original)), original);
    }
}
