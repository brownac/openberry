use crate::i18n;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use libsql::{params, Connection};
use p256::ecdsa::{signature::Verifier, Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::auth::now_ts;

pub const CHALLENGE_TTL_SECS: i64 = 5 * 60;
pub const KIND_REGISTER: &str = "register";
pub const KIND_LOGIN: &str = "login";

#[derive(Clone, Debug, Serialize)]
pub struct PasskeyView {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub created_at_label: String,
    pub last_used_label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredCredential {
    pub credential_id: Vec<u8>,
    pub public_key_x: Vec<u8>,
    pub public_key_y: Vec<u8>,
    pub sign_count: u32,
}

pub struct StoredPasskey {
    pub id: i64,
    pub user_id: i64,
    pub _name: String,
    pub cred: StoredCredential,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegistrationState {
    pub challenge: Vec<u8>,
    pub rp_id: String,
    pub origin: String,
    pub user_id: i64,
    pub user_name: String,
    pub user_handle: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthenticationState {
    pub challenge: Vec<u8>,
    pub rp_id: String,
    pub origin: String,
}

fn internal(err: impl std::fmt::Display, context: &str) -> String {
    tracing::error!(error = %err, "{context}");
    i18n::tr("common.something_went_wrong_try_again")
}

pub fn rp_origin_from_headers(headers: &axum::http::HeaderMap) -> Result<Url, String> {
    let base = crate::oauth::base_url(headers);
    Url::parse(&base).map_err(|err| {
        tracing::error!(error = %err, base = %base, "invalid rp origin");
        i18n::tr("passkeys.could_not_determine_this_app_s_web_address")
    })
}

pub fn rp_id_from_headers(headers: &axum::http::HeaderMap) -> Result<String, String> {
    let origin = rp_origin_from_headers(headers)?;
    origin
        .host_str()
        .map(|s| s.to_string())
        .ok_or_else(|| i18n::tr("passkeys.could_not_determine_this_app_s_host_name"))
}

pub fn origin_string(headers: &axum::http::HeaderMap) -> Result<String, String> {
    let origin = rp_origin_from_headers(headers)?;
    Ok(origin.origin().ascii_serialization())
}

pub fn make_challenge_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub fn random_bytes(len: usize) -> Vec<u8> {
    // Use UUID randomness as available entropy source (already used elsewhere).
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        out.extend_from_slice(Uuid::new_v4().as_bytes());
        out.extend_from_slice(Uuid::new_v4().as_bytes());
    }
    out.truncate(len);
    out
}

pub fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn b64url_decode(s: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD.decode(s).map_err(|_| i18n::tr("passkeys.invalid_passkey_data"))
}

pub async fn store_challenge(
    conn: &Connection,
    token: &str,
    user_id: Option<i64>,
    kind: &str,
    state_json: &str,
) -> Result<(), String> {
    let now = now_ts();
    let expires_at = now + CHALLENGE_TTL_SECS;
    conn.execute(
        "INSERT INTO passkey_challenges (token, user_id, kind, state_json, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![token, user_id, kind, state_json, now, expires_at],
    )
    .await
    .map_err(|err| internal(err, "could not store passkey challenge"))?;
    let _ = conn
        .execute("DELETE FROM passkey_challenges WHERE expires_at <= ?1", [now])
        .await;
    Ok(())
}

pub async fn take_challenge(
    conn: &Connection,
    token: &str,
    kind: &str,
) -> Result<(Option<i64>, String), String> {
    let now = now_ts();
    let mut rows = conn
        .query(
            "SELECT user_id, state_json, expires_at FROM passkey_challenges WHERE token = ?1 AND kind = ?2 LIMIT 1",
            params![token, kind],
        )
        .await
        .map_err(|err| internal(err, "could not load passkey challenge"))?;
    let Some(row) = rows
        .next()
        .await
        .map_err(|err| internal(err, "could not load passkey challenge"))?
    else {
        return Err(i18n::tr("passkeys.that_passkey_request_expired_try_again"));
    };
    let user_id: Option<i64> = row.get(0).map_err(|err| internal(err, "bad challenge row"))?;
    let state_json: String = row.get(1).map_err(|err| internal(err, "bad challenge row"))?;
    let expires_at: i64 = row.get(2).map_err(|err| internal(err, "bad challenge row"))?;
    let _ = conn
        .execute("DELETE FROM passkey_challenges WHERE token = ?1", [token])
        .await;
    if expires_at <= now {
        return Err(i18n::tr("passkeys.that_passkey_request_expired_try_again"));
    }
    Ok((user_id, state_json))
}

pub async fn list_passkeys_for_user(
    conn: &Connection,
    user_id: i64,
) -> Result<Vec<PasskeyView>, String> {
    let mut rows = conn
        .query(
            "SELECT id, name, created_at, last_used_at FROM passkeys WHERE user_id = ?1 ORDER BY created_at DESC, id DESC",
            [user_id],
        )
        .await
        .map_err(|err| internal(err, "could not list passkeys"))?;
    let mut out = Vec::new();
    let now = now_ts();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|err| internal(err, "could not list passkeys"))?
    {
        let created_at: i64 = row.get(2).map_err(|err| internal(err, "bad passkey row"))?;
        let last_used_at: Option<i64> = row.get(3).map_err(|err| internal(err, "bad passkey row"))?;
        out.push(PasskeyView {
            id: row.get(0).map_err(|err| internal(err, "bad passkey row"))?,
            name: row.get(1).map_err(|err| internal(err, "bad passkey row"))?,
            created_at,
            last_used_at,
            created_at_label: format_relative(created_at, now),
            last_used_label: last_used_at
                .map(|ts| format_relative(ts, now))
                .unwrap_or_else(|| i18n::tr("passkeys.never")),
        });
    }
    Ok(out)
}

fn format_relative(ts: i64, now: i64) -> String {
    let diff = (now - ts).max(0);
    if diff < 60 {
        i18n::tr("passkeys.just_now")
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    }
}

pub async fn load_all_passkeys(conn: &Connection) -> Result<Vec<StoredPasskey>, String> {
    let mut rows = conn
        .query("SELECT id, user_id, name, passkey_json FROM passkeys", ())
        .await
        .map_err(|err| internal(err, "could not load passkeys"))?;
    let mut out = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|err| internal(err, "could not load passkeys"))?
    {
        let json: String = row.get(3).map_err(|err| internal(err, "bad passkey row"))?;
        let cred: StoredCredential = serde_json::from_str(&json)
            .map_err(|err| internal(err, "could not parse stored passkey"))?;
        out.push(StoredPasskey {
            id: row.get(0).map_err(|err| internal(err, "bad passkey row"))?,
            user_id: row.get(1).map_err(|err| internal(err, "bad passkey row"))?,
            _name: row.get(2).map_err(|err| internal(err, "bad passkey row"))?,
            cred,
        });
    }
    Ok(out)
}

pub async fn find_passkey_by_credential_id(
    conn: &Connection,
    credential_id: &[u8],
) -> Result<Option<StoredPasskey>, String> {
    let mut rows = conn
        .query(
            "SELECT id, user_id, name, passkey_json FROM passkeys WHERE credential_id = ?1 LIMIT 1",
            params![credential_id],
        )
        .await
        .map_err(|err| internal(err, "could not load passkey"))?;
    let Some(row) = rows
        .next()
        .await
        .map_err(|err| internal(err, "could not load passkey"))?
    else {
        return Ok(None);
    };
    let json: String = row.get(3).map_err(|err| internal(err, "bad passkey row"))?;
    let cred: StoredCredential = serde_json::from_str(&json)
        .map_err(|err| internal(err, "could not parse stored passkey"))?;
    Ok(Some(StoredPasskey {
        id: row.get(0).map_err(|err| internal(err, "bad passkey row"))?,
        user_id: row.get(1).map_err(|err| internal(err, "bad passkey row"))?,
        _name: row.get(2).map_err(|err| internal(err, "bad passkey row"))?,
        cred,
    }))
}

pub async fn insert_passkey(
    conn: &Connection,
    user_id: i64,
    family_id: i64,
    name: &str,
    cred: &StoredCredential,
) -> Result<(), String> {
    let json = serde_json::to_string(cred)
        .map_err(|err| internal(err, "could not serialize passkey"))?;
    let now = now_ts();
    conn.execute(
        "INSERT INTO passkeys (user_id, family_id, credential_id, name, passkey_json, created_at, last_used_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
        params![user_id, family_id, cred.credential_id.as_slice(), name, json, now],
    )
    .await
    .map_err(|err| {
        let text = err.to_string().to_lowercase();
        if text.contains("unique") {
            i18n::tr("passkeys.that_passkey_is_already_registered")
        } else {
            internal(err, "could not save passkey")
        }
    })?;
    Ok(())
}

pub async fn update_passkey_after_auth(
    conn: &Connection,
    passkey_id: i64,
    cred: &StoredCredential,
) -> Result<(), String> {
    let json = serde_json::to_string(cred)
        .map_err(|err| internal(err, "could not serialize passkey"))?;
    let now = now_ts();
    conn.execute(
        "UPDATE passkeys SET passkey_json = ?1, last_used_at = ?2 WHERE id = ?3",
        params![json, now, passkey_id],
    )
    .await
    .map_err(|err| internal(err, "could not update passkey"))?;
    Ok(())
}

pub async fn delete_passkey(conn: &Connection, user_id: i64, passkey_id: i64) -> Result<bool, String> {
    let changed = conn
        .execute(
            "DELETE FROM passkeys WHERE id = ?1 AND user_id = ?2",
            params![passkey_id, user_id],
        )
        .await
        .map_err(|err| internal(err, "could not delete passkey"))?;
    Ok(changed > 0)
}

pub async fn rename_passkey(
    conn: &Connection,
    user_id: i64,
    passkey_id: i64,
    name: &str,
) -> Result<bool, String> {
    let changed = conn
        .execute(
            "UPDATE passkeys SET name = ?1 WHERE id = ?2 AND user_id = ?3",
            params![name, passkey_id, user_id],
        )
        .await
        .map_err(|err| internal(err, "could not rename passkey"))?;
    Ok(changed > 0)
}

pub fn validate_passkey_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(i18n::tr("passkeys.passkey"));
    }
    let name: String = name.chars().take(60).collect();
    Ok(name)
}

// ---- WebAuthn verification (minimal, ES256) ----

#[derive(Debug, Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    typ: String,
    challenge: String,
    origin: String,
    #[serde(rename = "crossOrigin")]
    cross_origin: Option<bool>,
}

fn verify_client_data(
    client_data_json: &[u8],
    expected_type: &str,
    expected_challenge: &[u8],
    expected_origin: &str,
) -> Result<(), String> {
    let cd: ClientData = serde_json::from_slice(client_data_json)
        .map_err(|_| i18n::tr("passkeys.invalid_passkey_response"))?;
    if cd.typ != expected_type {
        return Err(i18n::tr("passkeys.invalid_passkey_response"));
    }
    let challenge = b64url_decode(&cd.challenge)?;
    if challenge != expected_challenge {
        return Err(i18n::tr("passkeys.passkey_challenge_did_not_match"));
    }
    if cd.origin != expected_origin {
        return Err(i18n::tr("passkeys.passkey_origin_did_not_match_this_app"));
    }
    if cd.cross_origin.unwrap_or(false) {
        return Err(i18n::tr("passkeys.cross_origin_passkey_responses_are_not_allowed"));
    }
    Ok(())
}

fn parse_auth_data(auth_data: &[u8]) -> Result<(Vec<u8>, u8, u32, &[u8]), String> {
    // rpIdHash(32) + flags(1) + signCount(4) + rest
    if auth_data.len() < 37 {
        return Err(i18n::tr("passkeys.invalid_passkey_data"));
    }
    let rp_id_hash = auth_data[0..32].to_vec();
    let flags = auth_data[32];
    let sign_count = u32::from_be_bytes(auth_data[33..37].try_into().unwrap());
    let rest = &auth_data[37..];
    Ok((rp_id_hash, flags, sign_count, rest))
}

fn rp_id_hash(rp_id: &str) -> Vec<u8> {
    Sha256::digest(rp_id.as_bytes()).to_vec()
}

fn check_rp_and_flags<'a>(
    auth_data: &'a [u8],
    expected_rp_id: &str,
    require_uv: bool,
) -> Result<(u8, u32, &'a [u8]), String> {
    let (hash, flags, sign_count, rest) = parse_auth_data(auth_data)?;
    if hash != rp_id_hash(expected_rp_id) {
        return Err(i18n::tr("passkeys.passkey_was_not_created_for_this_app"));
    }
    let up = (flags & 0x01) != 0;
    let uv = (flags & 0x04) != 0;
    if !up {
        return Err(i18n::tr("passkeys.passkey_did_not_confirm_user_presence"));
    }
    if require_uv && !uv {
        return Err(i18n::tr("passkeys.passkey_did_not_confirm_user_verification"));
    }
    Ok((flags, sign_count, rest))
}

fn read_cbor_bytes(bytes: &[u8]) -> Result<ciborium::value::Value, String> {
    ciborium::from_reader(bytes).map_err(|_| i18n::tr("passkeys.invalid_passkey_attestation_data"))
}

fn cbor_map_get<'a>(map: &'a [(ciborium::value::Value, ciborium::value::Value)], key: &str) -> Option<&'a ciborium::value::Value> {
    map.iter().find_map(|(k, v)| match k {
        ciborium::value::Value::Text(s) if s == key => Some(v),
        _ => None,
    })
}

fn cbor_map_get_int<'a>(map: &'a [(ciborium::value::Value, ciborium::value::Value)], key: i64) -> Option<&'a ciborium::value::Value> {
    map.iter().find_map(|(k, v)| match k {
        ciborium::value::Value::Integer(i) if (*i) == ciborium::value::Integer::from(key) => Some(v),
        _ => None,
    })
}

fn bytes_from_cbor(v: &ciborium::value::Value) -> Result<Vec<u8>, String> {
    match v {
        ciborium::value::Value::Bytes(b) => Ok(b.clone()),
        _ => Err(i18n::tr("passkeys.invalid_passkey_data")),
    }
}

fn int_from_cbor(v: &ciborium::value::Value) -> Result<i64, String> {
    match v {
        ciborium::value::Value::Integer(i) => Ok(i128::from(*i) as i64),
        _ => Err(i18n::tr("passkeys.invalid_passkey_data")),
    }
}

pub struct RegistrationResult {
    pub credential: StoredCredential,
}

pub fn verify_registration(
    client_data_json: &[u8],
    attestation_object: &[u8],
    expected_challenge: &[u8],
    expected_origin: &str,
    expected_rp_id: &str,
) -> Result<RegistrationResult, String> {
    verify_client_data(client_data_json, "webauthn.create", expected_challenge, expected_origin)?;

    let att = read_cbor_bytes(attestation_object)?;
    let map = match &att {
        ciborium::value::Value::Map(m) => m,
        _ => return Err(i18n::tr("passkeys.invalid_passkey_attestation_data")),
    };
    let auth_data_bytes = bytes_from_cbor(
        cbor_map_get(map, "authData").ok_or_else(|| i18n::tr("passkeys.invalid_passkey_attestation_data"))?
    )?;

    let (flags, sign_count, rest) = check_rp_and_flags(&auth_data_bytes, expected_rp_id, false)?;
    let at = (flags & 0x40) != 0; // attested credential data present
    if !at {
        return Err(i18n::tr("passkeys.passkey_registration_data_is_missing"));
    }
    // attested credential data: aaguid(16) + credIdLen(2) + credId + credentialPublicKey(CBOR)
    if rest.len() < 18 {
        return Err(i18n::tr("passkeys.invalid_passkey_registration_data"));
    }
    let cred_id_len = u16::from_be_bytes(rest[16..18].try_into().unwrap()) as usize;
    if rest.len() < 18 + cred_id_len {
        return Err(i18n::tr("passkeys.invalid_passkey_registration_data"));
    }
    let credential_id = rest[18..18 + cred_id_len].to_vec();
    let pk_bytes = &rest[18 + cred_id_len..];
    let pk_val = read_cbor_bytes(pk_bytes)?;
    let pk_map = match &pk_val {
        ciborium::value::Value::Map(m) => m,
        _ => return Err(i18n::tr("passkeys.unsupported_passkey_public_key")),
    };
    // COSE key: kty(1)=2 (EC2), alg(3)=-7 (ES256), crv(-1)=1 (P-256), x(-2), y(-3)
    let kty = int_from_cbor(cbor_map_get_int(pk_map, 1).ok_or_else(|| i18n::tr("passkeys.unsupported_passkey_public_key"))?)?;
    let alg = int_from_cbor(cbor_map_get_int(pk_map, 3).ok_or_else(|| i18n::tr("passkeys.unsupported_passkey_public_key"))?)?;
    let crv = int_from_cbor(cbor_map_get_int(pk_map, -1).ok_or_else(|| i18n::tr("passkeys.unsupported_passkey_public_key"))?)?;
    if kty != 2 || alg != -7 || crv != 1 {
        return Err(i18n::tr("passkeys.this_passkey_type_is_not_supported_please_use_an_es256_p_256_passkey"));
    }
    let x = bytes_from_cbor(cbor_map_get_int(pk_map, -2).ok_or_else(|| i18n::tr("passkeys.unsupported_passkey_public_key"))?)?;
    let y = bytes_from_cbor(cbor_map_get_int(pk_map, -3).ok_or_else(|| i18n::tr("passkeys.unsupported_passkey_public_key"))?)?;
    if x.len() != 32 || y.len() != 32 {
        return Err(i18n::tr("passkeys.unsupported_passkey_public_key"));
    }
    // Validate it parses as a P-256 key.
    let mut sec1 = Vec::with_capacity(65);
    sec1.push(0x04);
    sec1.extend_from_slice(&x);
    sec1.extend_from_slice(&y);
    VerifyingKey::from_sec1_bytes(&sec1).map_err(|_| i18n::tr("passkeys.unsupported_passkey_public_key"))?;

    Ok(RegistrationResult {
        credential: StoredCredential {
            credential_id,
            public_key_x: x,
            public_key_y: y,
            sign_count,
        },
    })
}

pub fn verify_authentication(
    client_data_json: &[u8],
    authenticator_data: &[u8],
    signature: &[u8],
    expected_challenge: &[u8],
    expected_origin: &str,
    expected_rp_id: &str,
    stored: &StoredCredential,
) -> Result<u32, String> {
    verify_client_data(client_data_json, "webauthn.get", expected_challenge, expected_origin)?;
    let (_flags, sign_count, _rest) = check_rp_and_flags(authenticator_data, expected_rp_id, false)?;

    // Verify signature over authData || sha256(clientDataJSON)
    let client_hash = Sha256::digest(client_data_json);
    let mut signed = Vec::with_capacity(authenticator_data.len() + client_hash.len());
    signed.extend_from_slice(authenticator_data);
    signed.extend_from_slice(&client_hash);

    let mut sec1 = Vec::with_capacity(65);
    sec1.push(0x04);
    sec1.extend_from_slice(&stored.public_key_x);
    sec1.extend_from_slice(&stored.public_key_y);
    let vk = VerifyingKey::from_sec1_bytes(&sec1)
        .map_err(|_| i18n::tr("passkeys.stored_passkey_is_invalid"))?;
    let sig = Signature::from_der(signature)
        .or_else(|_| Signature::from_slice(signature))
        .map_err(|_| i18n::tr("passkeys.invalid_passkey_signature"))?;
    vk.verify(&signed, &sig)
        .map_err(|_| i18n::tr("passkeys.passkey_signature_verification_failed"))?;

    // Sign count clone detection: if either is non-zero, new must be greater.
    if stored.sign_count != 0 || sign_count != 0 {
        if sign_count != 0 && sign_count <= stored.sign_count {
            return Err(i18n::tr("passkeys.this_passkey_may_have_been_cloned_sign_in_with_your_password_and_re_b63d21"));
        }
    }
    Ok(sign_count)
}
