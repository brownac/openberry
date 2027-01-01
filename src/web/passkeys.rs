use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::json;

use super::error::AppError;
use super::helpers::secured;
use super::AppState;
use crate::i18n;
use crate::auth::{self, CurrentUser};
use crate::passkeys::{self, AuthenticationState, RegistrationState};

#[derive(Deserialize)]
pub struct FinishRegisterRequest {
    token: String,
    name: Option<String>,
    credential: RegisterCredential,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterCredential {
    raw_id: String,
    #[serde(default)]
    response: RegisterResponse,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RegisterResponse {
    attestation_object: String,
    client_data_json: String,
}

#[derive(Deserialize)]
pub struct FinishLoginRequest {
    token: String,
    credential: LoginCredential,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginCredential {
    raw_id: String,
    #[serde(default)]
    response: LoginResponse,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    authenticator_data: String,
    client_data_json: String,
    signature: String,
    #[serde(default)]
    _user_handle: Option<String>,
}

fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "ok": false, "message": message.into() }))).into_response()
}

pub(super) async fn register_start(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
) -> Response {
    let rp_id = match passkeys::rp_id_from_headers(&headers) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let origin = match passkeys::origin_string(&headers) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let conn = match state.db.conn() {
        Ok(c) => c,
        Err(err) => return AppError::from(err).into_response(),
    };
    let existing = match passkeys::load_all_passkeys(&conn).await {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, msg),
    };
    // Exclude credentials already registered for this user (prevent duplicates).
    let exclude: Vec<serde_json::Value> = existing
        .iter()
        .filter(|p| p.user_id == user.id)
        .map(|p| json!({ "type": "public-key", "id": passkeys::b64url(&p.cred.credential_id) }))
        .collect();

    let challenge = passkeys::random_bytes(32);
    let user_handle = passkeys::random_bytes(16);
    let state = RegistrationState {
        challenge: challenge.clone(),
        rp_id: rp_id.clone(),
        origin: origin.clone(),
        user_id: user.id,
        user_name: user.email.clone(),
        user_handle: user_handle.clone(),
    };
    let token = passkeys::make_challenge_token();
    let state_json = match serde_json::to_string(&state) {
        Ok(v) => v,
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, i18n::tr("passkeys.could_not_start_passkey_registration")),
    };
    if let Err(msg) = passkeys::store_challenge(&conn, &token, Some(user.id), passkeys::KIND_REGISTER, &state_json).await {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, msg);
    }

    let options = json!({
        "publicKey": {
            "challenge": passkeys::b64url(&challenge),
            "rp": { "name": "OpenBerry", "id": rp_id },
            "user": {
                "id": passkeys::b64url(&user_handle),
                "name": user.email,
                "displayName": user.name,
            },
            "pubKeyCredParams": [
                { "type": "public-key", "alg": -7 },
                { "type": "public-key", "alg": -257 }
            ],
            "timeout": 300000,
            "attestation": "none",
            "authenticatorSelection": {
                "residentKey": "preferred",
                "userVerification": "preferred"
            },
            "excludeCredentials": exclude
        }
    });

    (StatusCode::OK, Json(json!({ "token": token, "options": options }))).into_response()
}

pub(super) async fn register_finish(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Json(payload): Json<FinishRegisterRequest>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(c) => c,
        Err(err) => return AppError::from(err).into_response(),
    };
    let (challenge_user, state_json) = match passkeys::take_challenge(&conn, &payload.token, passkeys::KIND_REGISTER).await {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    if challenge_user != Some(user.id) {
        return json_error(StatusCode::BAD_REQUEST, i18n::tr("passkeys.that_passkey_request_does_not_match_your_account"));
    }
    let reg_state: RegistrationState = match serde_json::from_str(&state_json) {
        Ok(v) => v,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, i18n::tr("passkeys.that_passkey_request_expired_try_again")),
    };
    // Ensure the request is for the same origin/rp we issued.
    let current_origin = passkeys::origin_string(&headers).unwrap_or_default();
    let current_rp = passkeys::rp_id_from_headers(&headers).unwrap_or_default();
    if reg_state.origin != current_origin || reg_state.rp_id != current_rp {
        return json_error(StatusCode::BAD_REQUEST, i18n::tr("passkeys.passkey_origin_did_not_match_this_app"));
    }

    let client_data_json = match passkeys::b64url_decode(&payload.credential.response.client_data_json) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let attestation_object = match passkeys::b64url_decode(&payload.credential.response.attestation_object) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let credential_id = match passkeys::b64url_decode(&payload.credential.raw_id) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };

    let result = match passkeys::verify_registration(
        &client_data_json,
        &attestation_object,
        &reg_state.challenge,
        &reg_state.origin,
        &reg_state.rp_id,
    ) {
        Ok(v) => v,
        Err(msg) => {
            tracing::warn!(error = %msg, "passkey registration verify failed");
            return json_error(StatusCode::BAD_REQUEST, msg);
        }
    };

    // Sanity: credential id from response should match attested credential id.
    if credential_id != result.credential.credential_id {
        return json_error(StatusCode::BAD_REQUEST, i18n::tr("passkeys.passkey_credential_did_not_match"));
    }

    let name = passkeys::validate_passkey_name(payload.name.as_deref().unwrap_or("Passkey"))
        .unwrap_or_else(|_| i18n::tr("passkeys.passkey"));
    if let Err(msg) = passkeys::insert_passkey(&conn, user.id, user.family_id, &name, &result.credential).await {
        return json_error(StatusCode::BAD_REQUEST, msg);
    }
    (StatusCode::OK, Json(json!({ "ok": true, "message": i18n::tr("passkeys.passkey_saved") }))).into_response()
}

#[derive(Deserialize)]
pub struct RenameForm {
    pub name: Option<String>,
}

pub(super) async fn rename(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(passkey_id): Path<i64>,
    axum::Form(form): axum::Form<RenameForm>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(c) => c,
        Err(err) => return AppError::from(err).into_response(),
    };
    let name = match passkeys::validate_passkey_name(form.name.as_deref().unwrap_or("")) {
        Ok(v) => v,
        Err(msg) => return (StatusCode::BAD_REQUEST, msg).into_response(),
    };
    match passkeys::rename_passkey(&conn, user.id, passkey_id, &name).await {
        Ok(true) => axum::response::Redirect::to("/settings#account").into_response(),
        Ok(false) => AppError::NotFound.into_response(),
        Err(_) => AppError::Internal("could not rename passkey".to_string()).into_response(),
    }
}

pub(super) async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(passkey_id): Path<i64>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(c) => c,
        Err(err) => return AppError::from(err).into_response(),
    };
    match passkeys::delete_passkey(&conn, user.id, passkey_id).await {
        Ok(true) => axum::response::Redirect::to("/settings#account").into_response(),
        Ok(false) => AppError::NotFound.into_response(),
        Err(_) => AppError::Internal("could not delete passkey".to_string()).into_response(),
    }
}

// ---- Login (public) ----

pub(super) async fn login_start(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let rp_id = match passkeys::rp_id_from_headers(&headers) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let origin = match passkeys::origin_string(&headers) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let conn = match state.db.conn() {
        Ok(c) => c,
        Err(err) => return AppError::from(err).into_response(),
    };
    let all = match passkeys::load_all_passkeys(&conn).await {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, msg),
    };
    if all.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, i18n::tr("passkeys.no_passkeys_are_registered_yet_sign_in_with_your_password"));
    }
    let allow: Vec<serde_json::Value> = all
        .iter()
        .map(|p| json!({ "type": "public-key", "id": passkeys::b64url(&p.cred.credential_id) }))
        .collect();
    let challenge = passkeys::random_bytes(32);
    let state = AuthenticationState {
        challenge: challenge.clone(),
        rp_id: rp_id.clone(),
        origin: origin.clone(),
    };
    let token = passkeys::make_challenge_token();
    let state_json = match serde_json::to_string(&state) {
        Ok(v) => v,
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, i18n::tr("passkeys.could_not_start_passkey_sign_in")),
    };
    if let Err(msg) = passkeys::store_challenge(&conn, &token, None, passkeys::KIND_LOGIN, &state_json).await {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, msg);
    }
    let options = json!({
        "publicKey": {
            "challenge": passkeys::b64url(&challenge),
            "timeout": 300000,
            "rpId": rp_id,
            "userVerification": "preferred",
            "allowCredentials": allow
        }
    });
    (StatusCode::OK, Json(json!({ "token": token, "options": options }))).into_response()
}

pub(super) async fn login_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<FinishLoginRequest>,
) -> Response {
    let conn = match state.db.conn() {
        Ok(c) => c,
        Err(err) => return AppError::from(err).into_response(),
    };
    let (_challenge_user, state_json) = match passkeys::take_challenge(&conn, &payload.token, passkeys::KIND_LOGIN).await {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let auth_state: AuthenticationState = match serde_json::from_str(&state_json) {
        Ok(v) => v,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, i18n::tr("passkeys.that_passkey_request_expired_try_again")),
    };
    let current_origin = passkeys::origin_string(&headers).unwrap_or_default();
    let current_rp = passkeys::rp_id_from_headers(&headers).unwrap_or_default();
    if auth_state.origin != current_origin || auth_state.rp_id != current_rp {
        return json_error(StatusCode::BAD_REQUEST, i18n::tr("passkeys.passkey_origin_did_not_match_this_app"));
    }

    let credential_id = match passkeys::b64url_decode(&payload.credential.raw_id) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let client_data_json = match passkeys::b64url_decode(&payload.credential.response.client_data_json) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let authenticator_data = match passkeys::b64url_decode(&payload.credential.response.authenticator_data) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let signature = match passkeys::b64url_decode(&payload.credential.response.signature) {
        Ok(v) => v,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };

    let stored = match passkeys::find_passkey_by_credential_id(&conn, &credential_id).await {
        Ok(Some(v)) => v,
        Ok(None) => return json_error(StatusCode::UNAUTHORIZED, i18n::tr("passkeys.that_passkey_is_not_recognized")),
        Err(msg) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, msg),
    };

    let new_sign_count = match passkeys::verify_authentication(
        &client_data_json,
        &authenticator_data,
        &signature,
        &auth_state.challenge,
        &auth_state.origin,
        &auth_state.rp_id,
        &stored.cred,
    ) {
        Ok(v) => v,
        Err(msg) => {
            tracing::warn!(error = %msg, user_id = stored.user_id, "passkey auth verify failed");
            return json_error(StatusCode::UNAUTHORIZED, i18n::tr("passkeys.passkey_sign_in_failed_try_again_or_use_your_password"));
        }
    };

    let mut updated = stored.cred.clone();
    updated.sign_count = new_sign_count;
    let _ = passkeys::update_passkey_after_auth(&conn, stored.id, &updated).await;

    let _user = match auth::load_user_by_id_conn(&conn, stored.user_id).await {
        Ok(Some(u)) => u,
        _ => return json_error(StatusCode::UNAUTHORIZED, i18n::tr("common.account_not_found")),
    };

    let session_token = match auth::create_session(&state.db, stored.user_id).await {
        Ok(t) => t,
        Err(msg) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, msg),
    };
    let secure = secured(&state, &headers);
    let cookie = auth::session_cookie(&session_token, secure);
    let target = oauth_next_target(&headers).unwrap_or_else(|| "/app".to_string());

    let mut response = (StatusCode::OK, Json(json!({ "ok": true, "redirect": target }))).into_response();
    super::helpers::append_header(&mut response, "set-cookie", &cookie);
    if auth::cookie_value(&headers, "oauth_next").is_some() {
        let secure_flag = if secure { "; Secure" } else { "" };
        super::helpers::append_header(
            &mut response,
            "set-cookie",
            &format!("oauth_next=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure_flag}"),
        );
    }
    response
}

fn oauth_next_target(headers: &HeaderMap) -> Option<String> {
    let raw = auth::cookie_value(headers, "oauth_next")?;
    let decoded = crate::oauth::percent_decode(&raw);
    let rest = decoded.strip_prefix("/oauth/authorize")?;
    if !rest.is_empty() && !rest.starts_with('?') {
        return None;
    }
    if decoded.contains('\\') || decoded.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    Some(decoded)
}
