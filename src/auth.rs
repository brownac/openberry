use crate::i18n;
use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use axum::http::{header, HeaderMap};
use libsql::{params, Connection};
use serde::Serialize;
use uuid::Uuid;

use crate::db::{self, Db};

pub const SESSION_COOKIE: &str = "session";
pub const SESSION_TTL_SECS: i64 = 30 * 24 * 60 * 60;

pub const ROLE_OWNER: &str = "owner";
pub const ROLE_EDITOR: &str = "editor";
pub const ROLE_VIEWER: &str = "viewer";

/// Parses a stored or submitted role. Unknown values are rejected so a typo
/// can never turn into a role check bypass.
pub fn normalize_role(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        ROLE_OWNER => Some(ROLE_OWNER),
        ROLE_EDITOR => Some(ROLE_EDITOR),
        ROLE_VIEWER => Some(ROLE_VIEWER),
        _ => None,
    }
}

pub fn role_label(role: &str) -> String {
    i18n::tr(match normalize_role(role) {
        Some(ROLE_OWNER) => "role.owner",
        Some(ROLE_EDITOR) => "role.editor",
        _ => "role.viewer",
    })
}

#[derive(Clone, Debug, Serialize)]
pub struct CurrentUser {
    pub id: i64,
    pub family_id: i64,
    pub name: String,
    pub email: String,
    pub role: String,
    pub family_name: String,
    pub invite_code: String,
    pub units: String,
    pub tracked_kinds: Vec<String>,
    pub day_start_hour: u32,
    pub initial: String,
}

impl CurrentUser {
    pub fn is_metric(&self) -> bool {
        self.units == "metric"
    }

    pub fn day_start_hour(&self) -> u32 {
        self.day_start_hour
    }

    pub fn tracks(&self, kind: &str) -> bool {
        self.tracked_kinds.iter().any(|tracked| tracked == kind)
    }

    pub fn is_owner(&self) -> bool {
        self.role == ROLE_OWNER
    }

    /// Owners and editors can create, edit, delete logs and run timers.
    /// View-only caregivers cannot.
    pub fn can_write(&self) -> bool {
        matches!(self.role.as_str(), ROLE_OWNER | ROLE_EDITOR)
    }

    pub fn role_label(&self) -> String {
        role_label(&self.role)
    }
}

pub fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|err| {
            tracing::error!(error = %err, "password hashing failed");
            i18n::tr("auth.could_not_create_the_account_try_again")
        })
}

pub fn verify_password(password_hash: &str, password: &str) -> bool {
    PasswordHash::new(password_hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

pub fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(i18n::tr("auth.enter_your_name"));
    }
    if name.chars().count() > 60 {
        return Err(i18n::tr("auth.name_must_be_60_characters_or_fewer"));
    }
    Ok(name.to_string())
}

pub fn validate_email(email: &str) -> Result<String, String> {
    let email = email.trim().to_lowercase();
    if email.is_empty() || email.len() > 254 || email.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err(i18n::tr("auth.enter_a_valid_email_address"));
    }
    let Some((local, domain)) = email.split_once('@') else {
        return Err(i18n::tr("auth.enter_a_valid_email_address"));
    };
    if local.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || domain.contains("..")
    {
        return Err(i18n::tr("auth.enter_a_valid_email_address"));
    }
    Ok(email)
}

pub fn validate_password(password: &str) -> Result<(), String> {
    if password.len() < 8 {
        return Err(i18n::tr("auth.password_must_be_at_least_8_characters"));
    }
    if password.len() > 128 {
        return Err(i18n::tr("auth.password_must_be_128_characters_or_fewer"));
    }
    Ok(())
}

pub fn social_initial(name: &str) -> String {
    name.chars()
        .find(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

pub fn normalize_invite(input: &str) -> Option<String> {
    let clean: String = input
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase())
        .collect();
    if clean.len() != 8 {
        return None;
    }
    Some(format!("{}-{}", &clean[..4], &clean[4..]))
}

fn generate_invite_code() -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let bytes = *Uuid::new_v4().as_bytes();
    let mut code = String::with_capacity(9);
    for (index, byte) in bytes.iter().take(8).enumerate() {
        if index == 4 {
            code.push('-');
        }
        code.push(ALPHABET[(byte & 31) as usize] as char);
    }
    code
}

pub fn session_token(headers: &HeaderMap) -> Option<String> {
    cookie_value(headers, SESSION_COOKIE)
}

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookie| cookie.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn session_cookie(token: &str, secure: bool) -> String {
    let secure_flag = if secure { "; Secure" } else { "" };
    format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={SESSION_TTL_SECS}{secure_flag}"
    )
}

pub fn clear_session_cookie(secure: bool) -> String {
    let secure_flag = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure_flag}")
}

async fn family_id_by_code(conn: &Connection, code: &str) -> Result<Option<i64>, String> {
    let mut rows = conn
        .query("SELECT id FROM families WHERE invite_code = ?1 LIMIT 1", [code])
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "family lookup failed");
            i18n::tr("common.something_went_wrong_try_again")
        })?;
    match rows.next().await.map_err(|err| {
        tracing::error!(error = %err, "family lookup failed");
        i18n::tr("common.something_went_wrong_try_again")
    })? {
        Some(row) => row.get::<i64>(0).map(Some).map_err(|err| {
            tracing::error!(error = %err, "family lookup row failed");
            i18n::tr("common.something_went_wrong_try_again")
        }),
        None => Ok(None),
    }
}

async fn create_family(
    conn: &Connection,
    name: &str,
    now: i64,
) -> Result<(i64, String), String> {
    for _ in 0..6 {
        let code = generate_invite_code();
        if family_id_by_code(conn, &code).await?.is_some() {
            continue;
        }
        let result = conn
            .execute(
                "INSERT INTO families (name, invite_code, units, tracked_kinds, created_at)
                 VALUES (?1, ?2, 'imperial', ?3, ?4)",
                params![name, code.as_str(), db::DEFAULT_TRACKED_KINDS, now],
            )
            .await;
        match result {
            Ok(_) => return Ok((conn.last_insert_rowid(), code)),
            Err(err) => {
                tracing::warn!(error = %err, "family insert failed, retrying");
            }
        }
    }
    Err(i18n::tr("auth.could_not_create_a_family_try_again"))
}

pub(crate) async fn load_user_by_id_conn(
    conn: &Connection,
    user_id: i64,
) -> Result<Option<CurrentUser>, String> {
    let mut rows = conn
        .query(
            "SELECT u.id, u.family_id, u.name, u.email, u.role, f.name, f.invite_code, f.units, f.tracked_kinds, f.day_start_hour
             FROM users u JOIN families f ON f.id = u.family_id
             WHERE u.id = ?1 LIMIT 1",
            [user_id],
        )
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "user lookup failed");
            i18n::tr("common.something_went_wrong_try_again")
        })?;
    let Some(row) = rows.next().await.map_err(|err| {
        tracing::error!(error = %err, "user lookup failed");
        i18n::tr("common.something_went_wrong_try_again")
    })? else {
        return Ok(None);
    };
    let name: String = row.get(2).map_err(internal_user_error)?;
    let role_raw: String = row.get(4).map_err(internal_user_error)?;
    let tracked_raw: Option<String> = row.get(8).map_err(internal_user_error)?;
    let day_start_hour_raw: i64 = row.get::<i64>(9).unwrap_or(0);
    Ok(Some(CurrentUser {
        id: row.get(0).map_err(internal_user_error)?,
        family_id: row.get(1).map_err(internal_user_error)?,
        initial: social_initial(&name),
        name,
        email: row.get(3).map_err(internal_user_error)?,
        role: normalize_role(&role_raw).unwrap_or(ROLE_VIEWER).to_string(),
        family_name: row.get(5).map_err(internal_user_error)?,
        invite_code: row.get(6).map_err(internal_user_error)?,
        units: row.get(7).map_err(internal_user_error)?,
        tracked_kinds: tracked_raw
            .as_deref()
            .map(db::parse_tracked_kinds)
            .unwrap_or_else(db::default_tracked_kinds),
        day_start_hour: db::normalize_day_start_hour(day_start_hour_raw),
    }))
}

fn internal_user_error(err: libsql::Error) -> String {
    tracing::error!(error = %err, "user row read failed");
    i18n::tr("common.something_went_wrong_try_again")
}

pub async fn signup(
    db: &Db,
    name: &str,
    email: &str,
    password: &str,
    invite_input: &str,
) -> Result<CurrentUser, String> {
    let name = validate_name(name)?;
    let email = validate_email(email)?;
    validate_password(password)?;

    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;

    let mut existing = conn
        .query("SELECT id FROM users WHERE email = ?1 COLLATE NOCASE LIMIT 1", [email.as_str()])
        .await
        .map_err(internal_user_error)?;
    if existing.next().await.map_err(internal_user_error)?.is_some() {
        return Err(i18n::tr("auth.an_account_with_that_email_already_exists"));
    }

    let now = now_ts();
    let invite_trimmed = invite_input.trim();
    let (family_id, role) = if invite_trimmed.is_empty() {
        let family_name = i18n::trf("auth.name_s_family", &[("name", name.to_string())]);
        (create_family(&conn, &family_name, now).await?.0, ROLE_OWNER)
    } else {
        let code = normalize_invite(invite_trimmed)
            .ok_or_else(|| i18n::tr("auth.enter_a_valid_invite_code_like_abcd_efgh"))?;
        let family_id = family_id_by_code(&conn, &code)
            .await?
            .ok_or_else(|| i18n::tr("auth.that_invite_code_was_not_found"))?;
        (family_id, ROLE_EDITOR)
    };

    let password_hash = hash_password(password)?;
    let inserted = conn
        .execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![family_id, name.as_str(), email.as_str(), password_hash.as_str(), role, now],
        )
        .await;
    if let Err(err) = inserted {
        let text = err.to_string().to_lowercase();
        tracing::warn!(error = %err, "user insert failed");
        if text.contains("unique") {
            return Err(i18n::tr("auth.an_account_with_that_email_already_exists"));
        }
        return Err(i18n::tr("auth.could_not_create_the_account_try_again"));
    }

    let user_id = conn.last_insert_rowid();
    load_user_by_id_conn(&conn, user_id)
        .await?
        .ok_or_else(|| i18n::tr("auth.could_not_load_the_new_account"))
}

pub async fn login(db: &Db, email: &str, password: &str) -> Result<CurrentUser, String> {
    let email = validate_email(email).map_err(|_| i18n::tr("auth.email_or_password_is_incorrect"))?;
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;

    let mut rows = conn
        .query(
            "SELECT id, password_hash FROM users WHERE email = ?1 COLLATE NOCASE LIMIT 1",
            [email.as_str()],
        )
        .await
        .map_err(internal_user_error)?;
    let Some(row) = rows.next().await.map_err(internal_user_error)? else {
        return Err(i18n::tr("auth.email_or_password_is_incorrect"));
    };
    let user_id: i64 = row.get(0).map_err(internal_user_error)?;
    let password_hash: String = row.get(1).map_err(internal_user_error)?;

    if !verify_password(&password_hash, password) {
        return Err(i18n::tr("auth.email_or_password_is_incorrect"));
    }

    load_user_by_id_conn(&conn, user_id)
        .await?
        .ok_or_else(|| i18n::tr("auth.email_or_password_is_incorrect"))
}

pub async fn create_session(db: &Db, user_id: i64) -> Result<String, String> {
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    let token = format!(
        "{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    );
    let now = now_ts();
    let expires_at = now + SESSION_TTL_SECS;
    conn.execute(
        "INSERT INTO sessions (token, user_id, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![token.as_str(), user_id, now, expires_at],
    )
    .await
    .map_err(|err| {
        tracing::error!(error = %err, "session insert failed");
        i18n::tr("auth.could_not_sign_you_in_try_again")
    })?;
    let _ = conn
        .execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])
        .await;
    Ok(token)
}

pub async fn delete_session(db: &Db, token: &str) -> Result<(), String> {
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    conn.execute("DELETE FROM sessions WHERE token = ?1", [token])
        .await
        .map_err(internal_user_error)?;
    Ok(())
}

pub async fn current_user_from_headers(
    db: &Db,
    headers: &HeaderMap,
) -> Result<Option<CurrentUser>, String> {
    let Some(token) = session_token(headers) else {
        return Ok(None);
    };
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    let mut rows = conn
        .query(
            "SELECT u.id FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token = ?1 AND s.expires_at > ?2 LIMIT 1",
            params![token.as_str(), now_ts()],
        )
        .await
        .map_err(internal_user_error)?;
    let Some(row) = rows.next().await.map_err(internal_user_error)? else {
        return Ok(None);
    };
    let user_id: i64 = row.get(0).map_err(internal_user_error)?;
    load_user_by_id_conn(&conn, user_id).await
}

pub async fn join_family(db: &Db, user: &CurrentUser, invite_input: &str) -> Result<(), String> {
    let code = normalize_invite(invite_input.trim())
        .ok_or_else(|| i18n::tr("auth.enter_a_valid_invite_code_like_abcd_efgh"))?;
    if code == user.invite_code {
        return Err(i18n::tr("auth.you_are_already_in_that_family"));
    }
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    let family_id = family_id_by_code(&conn, &code)
        .await?
        .ok_or_else(|| i18n::tr("auth.that_invite_code_was_not_found"))?;
    let mut rows = conn
        .query(
            "SELECT
                (SELECT COUNT(*) FROM users WHERE family_id = ?1 AND id != ?2),
                (SELECT COUNT(*) FROM users WHERE family_id = ?1 AND id != ?2 AND role = 'owner')",
            params![user.family_id, user.id],
        )
        .await
        .map_err(internal_user_error)?;
    if let Some(row) = rows.next().await.map_err(internal_user_error)? {
        let other_members: i64 = row.get(0).map_err(internal_user_error)?;
        let other_owners: i64 = row.get(1).map_err(internal_user_error)?;
        if other_members == 0 {
            return Err(
                i18n::tr("auth.you_are_the_only_caregiver_in_this_family_delete_your_account_if_you_400a68"),
            );
        }
        if user.is_owner() && other_owners == 0 {
            return Err(i18n::tr("auth.you_are_the_last_owner_of_this_family_make_another_caregiver_an_owner_62d36f"));
        }
    }
    // Joining another family starts as an editor; that family's owners can
    // change the role afterwards.
    conn.execute(
        "UPDATE users SET family_id = ?1, role = ?2 WHERE id = ?3",
        params![family_id, ROLE_EDITOR, user.id],
    )
    .await
    .map_err(internal_user_error)?;
    // Move the user's notification devices to the new family so they follow
    // the caregiver, and cancel deliveries queued for the old family's logs.
    conn.execute(
        "UPDATE push_deliveries SET status = 'cancelled', last_error = 'family changed'
         WHERE status IN ('pending', 'sending')
           AND subscription_id IN (SELECT id FROM push_subscriptions WHERE user_id = ?1)",
        [user.id],
    )
    .await
    .map_err(internal_user_error)?;
    // Child filters reference children from the old family; clear them so
    // the moved subscription doesn't silently drop every notification.
    conn.execute(
        "UPDATE push_subscriptions SET family_id = ?1, child_ids = '' WHERE user_id = ?2",
        [family_id, user.id],
    )
    .await
    .map_err(internal_user_error)?;
    // Per-child access grants reference old-family children; clear them so the
    // user starts unrestricted in the new family (owner can grant as needed).
    db::clear_child_access_for_user(&conn, user.family_id, user.id)
        .await
        .map_err(internal_user_error)?;
    Ok(())
}

pub async fn update_user_name(db: &Db, user: &CurrentUser, name: &str) -> Result<(), String> {
    let name = validate_name(name)?;
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    conn.execute(
        "UPDATE users SET name = ?1 WHERE id = ?2",
        params![name.as_str(), user.id],
    )
    .await
    .map_err(internal_user_error)?;
    Ok(())
}

pub async fn update_family_name(db: &Db, user: &CurrentUser, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(i18n::tr("auth.family_name_must_be_1_60_characters"));
    }
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    conn.execute(
        "UPDATE families SET name = ?1 WHERE id = ?2",
        params![name, user.family_id],
    )
    .await
    .map_err(internal_user_error)?;
    Ok(())
}

pub async fn update_units(db: &Db, user: &CurrentUser, units: &str) -> Result<(), String> {
    let units = match units {
        "metric" | "imperial" => units,
        _ => return Err(i18n::tr("auth.choose_a_valid_unit_system")),
    };
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    conn.execute(
        "UPDATE families SET units = ?1 WHERE id = ?2",
        params![units, user.family_id],
    )
    .await
    .map_err(internal_user_error)?;
    Ok(())
}

pub async fn update_day_start_hour(db: &Db, user: &CurrentUser, hour: i64) -> Result<u32, String> {
    if !(0..=6).contains(&hour) {
        return Err(i18n::tr("auth.choose_a_valid_day_start_time"));
    }
    let normalized = db::normalize_day_start_hour(hour);
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    db::set_family_day_start_hour(&conn, user.family_id, normalized)
        .await
        .map_err(internal_user_error)?;
    Ok(normalized)
}

/// Validates a password change: the new password follows the signup rules
/// and must differ from the current one.
pub fn validate_password_change(current_password: &str, new_password: &str) -> Result<(), String> {
    if current_password.is_empty() {
        return Err(i18n::tr("auth.enter_your_current_password"));
    }
    validate_password(new_password)?;
    if new_password == current_password {
        return Err(i18n::tr("auth.choose_a_new_password_that_is_different_from_the_current_one"));
    }
    Ok(())
}

/// Changes the signed-in user's password after checking the current one.
/// Every other session for the user is signed out; the session named by
/// `keep_session_token` (normally the current request's cookie) stays valid.
pub async fn update_password(
    db: &Db,
    user: &CurrentUser,
    current_password: &str,
    new_password: &str,
    keep_session_token: Option<&str>,
) -> Result<(), String> {
    validate_password_change(current_password, new_password)?;
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    let mut rows = conn
        .query(
            "SELECT password_hash FROM users WHERE id = ?1 LIMIT 1",
            [user.id],
        )
        .await
        .map_err(internal_user_error)?;
    let Some(row) = rows.next().await.map_err(internal_user_error)? else {
        return Err(i18n::tr("common.account_not_found"));
    };
    let current_hash: String = row.get(0).map_err(internal_user_error)?;
    if !verify_password(&current_hash, current_password) {
        return Err(i18n::tr("auth.current_password_is_incorrect"));
    }
    let new_hash = hash_password(new_password)?;
    conn.execute(
        "UPDATE users SET password_hash = ?1 WHERE id = ?2",
        params![new_hash.as_str(), user.id],
    )
    .await
    .map_err(internal_user_error)?;
    match keep_session_token {
        Some(token) => {
            conn.execute(
                "DELETE FROM sessions WHERE user_id = ?1 AND token != ?2",
                params![user.id, token],
            )
            .await
            .map_err(internal_user_error)?;
        }
        None => {
            conn.execute("DELETE FROM sessions WHERE user_id = ?1", [user.id])
                .await
                .map_err(internal_user_error)?;
        }
    }
    Ok(())
}

/// Validates the password confirmation for account deletion.
pub fn validate_account_delete(password: &str) -> Result<(), String> {
    if password.is_empty() {
        return Err(i18n::tr("auth.enter_your_password_to_delete_your_account"));
    }
    Ok(())
}

/// Which rows an account deletion removes: only the user's own account, or
/// the whole family when no other caregiver remains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletionScope {
    AccountOnly,
    Family,
}

pub fn deletion_scope(remaining_members: i64) -> DeletionScope {
    if remaining_members > 0 {
        DeletionScope::AccountOnly
    } else {
        DeletionScope::Family
    }
}

/// Deletes the signed-in user's account after checking their password.
/// When other caregivers remain in the family, their logs stay and only this
/// user's account, sessions, connected apps and push devices are removed.
/// When this is the last caregiver, the whole family and all its data go.
///
/// Returns the actual deletion scope and, for a family deletion, the stored
/// attachment file names that must be removed from disk after the database
/// delete succeeds.
pub async fn delete_account(
    db: &Db,
    user: &CurrentUser,
    password: &str,
) -> Result<(DeletionScope, Vec<String>), String> {
    validate_account_delete(password)?;
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    let mut rows = conn
        .query(
            "SELECT password_hash FROM users WHERE id = ?1 LIMIT 1",
            [user.id],
        )
        .await
        .map_err(internal_user_error)?;
    let Some(row) = rows.next().await.map_err(internal_user_error)? else {
        return Err(i18n::tr("common.account_not_found"));
    };
    let password_hash: String = row.get(0).map_err(internal_user_error)?;
    if !verify_password(&password_hash, password) {
        return Err(i18n::tr("auth.password_is_incorrect"));
    }
    let mut count_rows = conn
        .query(
            "SELECT COUNT(*) FROM users WHERE family_id = ?1 AND id != ?2",
            params![user.family_id, user.id],
        )
        .await
        .map_err(internal_user_error)?;
    let remaining = match count_rows.next().await.map_err(internal_user_error)? {
        Some(row) => row.get::<i64>(0).map_err(internal_user_error)?,
        None => 0,
    };

    let scope = deletion_scope(remaining);
    match scope {
        DeletionScope::AccountOnly => {
            let fallback = replacement_member_id(&conn, user.family_id, user.id).await?;
            delete_user_account_rows(&conn, user.id, fallback).await?;
            Ok((scope, Vec::new()))
        }
        DeletionScope::Family => {
            // Collect file names before deleting rows so the caller can remove
            // them from disk only after a successful family delete.
            let photo_files = crate::db::list_family_attachment_names(&conn, user.family_id)
                .await
                .map_err(internal_user_error)?;
            let family_members = "SELECT id FROM users WHERE family_id = ?1";
            let statements = [
                "DELETE FROM push_deliveries WHERE subscription_id IN (SELECT id FROM push_subscriptions WHERE family_id = ?1)",
                "DELETE FROM push_rules WHERE subscription_id IN (SELECT id FROM push_subscriptions WHERE family_id = ?1)",
                "DELETE FROM push_subscriptions WHERE family_id = ?1",
            ];
            for sql in statements {
                conn.execute(sql, [user.family_id])
                    .await
                    .map_err(internal_user_error)?;
            }
            let member_statements = [
                format!("DELETE FROM push_clears WHERE user_id IN ({family_members})"),
                format!("DELETE FROM oauth_access_tokens WHERE grant_id IN (SELECT id FROM oauth_grants WHERE user_id IN ({family_members}))"),
                format!("DELETE FROM oauth_refresh_tokens WHERE grant_id IN (SELECT id FROM oauth_grants WHERE user_id IN ({family_members}))"),
                format!("DELETE FROM oauth_auth_codes WHERE user_id IN ({family_members}) OR grant_id IN (SELECT id FROM oauth_grants WHERE user_id IN ({family_members}))"),
                format!("DELETE FROM oauth_grants WHERE user_id IN ({family_members})"),
                format!("DELETE FROM sessions WHERE user_id IN ({family_members})"),
            ];
            for sql in member_statements {
                conn.execute(&sql, [user.family_id])
                    .await
                    .map_err(internal_user_error)?;
            }
            let family_statements = [
                "DELETE FROM backup_previews WHERE family_id = ?1",
                "DELETE FROM import_previews WHERE family_id = ?1",
                "DELETE FROM jobs WHERE family_id = ?1",
                "DELETE FROM reminder_settings WHERE family_id = ?1",
                "DELETE FROM nursing_sessions WHERE family_id = ?1",
                "DELETE FROM event_attachments WHERE family_id = ?1",
                "DELETE FROM events WHERE family_id = ?1",
                "DELETE FROM child_access WHERE family_id = ?1",
                "DELETE FROM children WHERE family_id = ?1",
                "DELETE FROM users WHERE family_id = ?1",
                "DELETE FROM families WHERE id = ?1",
            ];
            for sql in family_statements {
                conn.execute(sql, [user.family_id])
                    .await
                    .map_err(internal_user_error)?;
            }
            Ok((scope, photo_files))
        }
    }
}

async fn replacement_member_id(
    conn: &Connection,
    family_id: i64,
    departing_id: i64,
) -> Result<i64, String> {
    let mut rows = conn
        .query(
            "SELECT id FROM users
             WHERE family_id = ?1 AND id != ?2
             ORDER BY CASE WHEN role = 'owner' THEN 0 ELSE 1 END, created_at ASC, id ASC
             LIMIT 1",
            params![family_id, departing_id],
        )
        .await
        .map_err(internal_user_error)?;
    match rows.next().await.map_err(internal_user_error)? {
        Some(row) => row.get::<i64>(0).map_err(internal_user_error),
        None => Err(i18n::tr("auth.a_family_needs_at_least_one_caregiver")),
    }
}

/// Removes a user's own rows while keeping the family and its logs. Shared
/// by self-service account deletion and by an owner removing a caregiver.
/// `reassign_to` keeps event/nursing authorship valid after the user row is
/// deleted (created_by is NOT NULL and references users).
async fn delete_user_account_rows(
    conn: &Connection,
    user_id: i64,
    reassign_to: i64,
) -> Result<(), String> {
    let reassignment = [
        "UPDATE events SET created_by = ?1 WHERE created_by = ?2",
        "UPDATE nursing_sessions SET created_by = ?1 WHERE created_by = ?2",
    ];
    for sql in reassignment {
        conn.execute(sql, params![reassign_to, user_id])
            .await
            .map_err(internal_user_error)?;
    }

    let statements = [
        "DELETE FROM push_deliveries WHERE subscription_id IN (SELECT id FROM push_subscriptions WHERE user_id = ?1)",
        "DELETE FROM push_rules WHERE subscription_id IN (SELECT id FROM push_subscriptions WHERE user_id = ?1)",
        "DELETE FROM push_subscriptions WHERE user_id = ?1",
        "DELETE FROM push_clears WHERE user_id = ?1",
        "DELETE FROM oauth_access_tokens WHERE grant_id IN (SELECT id FROM oauth_grants WHERE user_id = ?1)",
        "DELETE FROM oauth_refresh_tokens WHERE grant_id IN (SELECT id FROM oauth_grants WHERE user_id = ?1)",
        "DELETE FROM oauth_auth_codes WHERE user_id = ?1 OR grant_id IN (SELECT id FROM oauth_grants WHERE user_id = ?1)",
        "DELETE FROM oauth_grants WHERE user_id = ?1",
        "DELETE FROM sessions WHERE user_id = ?1",
        "DELETE FROM backup_previews WHERE user_id = ?1",
        "DELETE FROM import_previews WHERE user_id = ?1",
        "DELETE FROM jobs WHERE user_id = ?1",
        "DELETE FROM child_access WHERE user_id = ?1",
        "DELETE FROM users WHERE id = ?1",
    ];
    for sql in statements {
        conn.execute(sql, [user_id])
            .await
            .map_err(internal_user_error)?;
    }
    Ok(())
}

async fn member_role(conn: &Connection, family_id: i64, member_id: i64) -> Result<Option<String>, String> {
    let mut rows = conn
        .query(
            "SELECT role FROM users WHERE id = ?1 AND family_id = ?2 LIMIT 1",
            params![member_id, family_id],
        )
        .await
        .map_err(internal_user_error)?;
    match rows.next().await.map_err(internal_user_error)? {
        Some(row) => row.get::<String>(0).map(Some).map_err(internal_user_error),
        None => Ok(None),
    }
}

async fn other_owner_count(conn: &Connection, family_id: i64, member_id: i64) -> Result<i64, String> {
    let mut rows = conn
        .query(
            "SELECT COUNT(*) FROM users WHERE family_id = ?1 AND id != ?2 AND role = 'owner'",
            params![family_id, member_id],
        )
        .await
        .map_err(internal_user_error)?;
    match rows.next().await.map_err(internal_user_error)? {
        Some(row) => row.get::<i64>(0).map_err(internal_user_error),
        None => Ok(0),
    }
}

/// Changes a caregiver's role. Only owners can do this, and the family must
/// always keep at least one owner.
pub async fn update_member_role(
    db: &Db,
    actor: &CurrentUser,
    member_id: i64,
    role_raw: &str,
) -> Result<(), String> {
    if !actor.is_owner() {
        return Err(i18n::tr("auth.only_a_family_owner_can_change_roles"));
    }
    let role = normalize_role(role_raw).ok_or_else(|| i18n::tr("auth.choose_a_valid_role"))?;
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    let Some(current) = member_role(&conn, actor.family_id, member_id).await? else {
        return Err(i18n::tr("auth.that_caregiver_was_not_found_in_this_family"));
    };
    let current = normalize_role(&current).unwrap_or(ROLE_VIEWER);
    if current == role {
        return Ok(());
    }
    if current == ROLE_OWNER && role != ROLE_OWNER {
        if other_owner_count(&conn, actor.family_id, member_id).await? == 0 {
            return Err(i18n::tr("auth.a_family_needs_at_least_one_owner_make_another_caregiver_an_owner_first"));
        }
    }
    conn.execute(
        "UPDATE users SET role = ?1 WHERE id = ?2 AND family_id = ?3",
        params![role, member_id, actor.family_id],
    )
    .await
    .map_err(internal_user_error)?;
    // Owners always see every child; clear leftover per-child restrictions so
    // they do not reappear if the caregiver is later changed back to an editor.
    if role == ROLE_OWNER {
        db::clear_child_access_for_user(&conn, actor.family_id, member_id)
            .await
            .map_err(internal_user_error)?;
    }
    Ok(())
}

/// Removes another caregiver from the family. Their account, sessions,
/// connected apps and push devices are deleted; the family and its logs stay.
pub async fn remove_member(db: &Db, actor: &CurrentUser, member_id: i64) -> Result<(), String> {
    if !actor.is_owner() {
        return Err(i18n::tr("auth.only_a_family_owner_can_remove_caregivers"));
    }
    if member_id == actor.id {
        return Err(i18n::tr("auth.use_delete_account_to_remove_your_own_account"));
    }
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    let Some(current) = member_role(&conn, actor.family_id, member_id).await? else {
        return Err(i18n::tr("auth.that_caregiver_was_not_found_in_this_family"));
    };
    if normalize_role(&current) == Some(ROLE_OWNER) {
        if other_owner_count(&conn, actor.family_id, member_id).await? == 0 {
            return Err(i18n::tr("auth.a_family_needs_at_least_one_owner_make_another_caregiver_an_owner_first"));
        }
    }
    delete_user_account_rows(&conn, member_id, actor.id).await?;
    Ok(())
}

pub async fn update_tracked_kinds(
    db: &Db,
    user: &CurrentUser,
    kinds: &[String],
) -> Result<String, String> {
    let stored = db::format_tracked_kinds(kinds)?;
    let conn = db.conn().map_err(|err| {
        tracing::error!(error = %err, "database connection failed");
        i18n::tr("common.something_went_wrong_try_again")
    })?;
    conn.execute(
        "UPDATE families SET tracked_kinds = ?1 WHERE id = ?2",
        params![stored.as_str(), user.family_id],
    )
    .await
    .map_err(internal_user_error)?;
    Ok(stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_normalize_and_map_to_permissions() {
        assert_eq!(normalize_role("owner"), Some(ROLE_OWNER));
        assert_eq!(normalize_role(" EDITOR "), Some(ROLE_EDITOR));
        assert_eq!(normalize_role("viewer"), Some(ROLE_VIEWER));
        assert_eq!(normalize_role("admin"), None);
        assert_eq!(role_label("viewer"), "View only");
        let mut user = CurrentUser {
            id: 1,
            family_id: 2,
            name: "A".to_string(),
            email: "a@example.com".to_string(),
            role: ROLE_VIEWER.to_string(),
            family_name: "F".to_string(),
            invite_code: i18n::tr("auth.abcd_efgh"),
            units: "metric".to_string(),
            tracked_kinds: Vec::new(),
            day_start_hour: 0,
            initial: "A".to_string(),
        };
        assert!(!user.can_write());
        assert!(!user.is_owner());
        user.role = ROLE_EDITOR.to_string();
        assert!(user.can_write());
        assert!(!user.is_owner());
        user.role = ROLE_OWNER.to_string();
        assert!(user.can_write());
        assert!(user.is_owner());
    }

    #[test]
    fn invite_codes_are_normalized() {
        assert_eq!(normalize_invite("abcd-efgh"), Some(i18n::tr("auth.abcd_efgh")));
        assert_eq!(normalize_invite(" ABCD EFGH "), Some(i18n::tr("auth.abcd_efgh")));
        assert_eq!(normalize_invite("short"), None);
    }

    #[test]
    fn passwords_verify() {
        let hash = hash_password("correct horse").unwrap();
        assert!(verify_password(&hash, "correct horse"));
        assert!(!verify_password(&hash, "wrong horse"));
    }

    #[test]
    fn email_validation_rejects_invalid_addresses() {
        assert_eq!(validate_email("person@example.com").unwrap(), "person@example.com");
        assert_eq!(validate_email("  Person@Example.COM  ").unwrap(), "person@example.com");
        assert!(validate_email("a@b@c.com").is_err());
        assert!(validate_email("a@@b.com").is_err());
        assert!(validate_email("a b@c.com").is_err());
        assert!(validate_email("ab@c").is_err());
        assert!(validate_email("ab@.com").is_err());
        assert!(validate_email("ab@com.").is_err());
        assert!(validate_email("@example.com").is_err());
        assert!(validate_email("example.com").is_err());
        assert!(validate_email("").is_err());
    }

    #[test]
    fn account_deletion_scope_and_password_check() {
        assert_eq!(deletion_scope(0), DeletionScope::Family);
        assert_eq!(deletion_scope(1), DeletionScope::AccountOnly);
        assert!(validate_account_delete("").is_err());
        assert!(validate_account_delete("secret").is_ok());
    }

    #[test]
    fn password_change_requires_current_and_a_new_valid_password() {
        assert!(validate_password_change("", "newpassword").is_err());
        assert!(validate_password_change("oldpassword", "short").is_err());
        assert!(validate_password_change("samepassword", "samepassword").is_err());
        assert!(validate_password_change("oldpassword", "newpassword").is_ok());
    }

    #[tokio::test]
    async fn join_family_clears_moved_subscription_child_filter() {
        let dir = std::env::temp_dir().join(format!("openberry-join-family-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");
        let db = crate::db::Db::connect(&format!("file:{}", db_path.display()), "")
            .await
            .unwrap();
        let conn = db.conn().unwrap();
        let now = now_ts();

        conn.execute(
            "INSERT INTO families (name, invite_code, units, tracked_kinds, created_at) VALUES (?1, ?2, 'imperial', ?3, ?4)",
            libsql::params!["A", "AAAA-AAAA", crate::db::DEFAULT_TRACKED_KINDS, now],
        ).await.unwrap();
        let family_a = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO families (name, invite_code, units, tracked_kinds, created_at) VALUES (?1, ?2, 'imperial', ?3, ?4)",
            libsql::params!["B", "BBBB-BBBB", crate::db::DEFAULT_TRACKED_KINDS, now],
        ).await.unwrap();
        let family_b = conn.last_insert_rowid();

        let hash = hash_password("password123").unwrap();
        conn.execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
            libsql::params![family_a, "Alice", "alice@example.com", hash, now],
        ).await.unwrap();
        let user_id = conn.last_insert_rowid();
        // Another caregiver stays behind so joining does not orphan family A.
        conn.execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
            libsql::params![family_a, "Bob", "bob@example.com", hash_password("password123").unwrap(), now],
        ).await.unwrap();
        conn.execute(
            "INSERT INTO children (family_id, name, birth_date, created_at) VALUES (?1, ?2, ?3, ?4)",
            libsql::params![family_a, "Baby", "2026-01-01", now],
        ).await.unwrap();
        let child_a = conn.last_insert_rowid();

        conn.execute(
            "INSERT INTO push_subscriptions (
                user_id, family_id, device_id, endpoint, p256dh, auth_secret, label,
                enabled, notify_others, notify_self_other_devices, notify_origin_device,
                notify_external_self, notify_import_summary, child_ids, detail_level,
                show_child_name, show_actor_name, show_details, show_free_text,
                time_style, badge_mode, badge_count, quiet_start_minutes, quiet_end_minutes,
                quiet_mode, tz_offset_minutes, created_at, last_seen_at
            ) VALUES (
                ?1, ?2, 'dev1', 'https://push.example/sub', 'p', 'a', 'Phone',
                1, 1, 0, 0, 1, 0, ?3, 'standard',
                1, 1, 1, 0,
                'clock', 'count', 0, NULL, NULL,
                'defer', 0, ?4, ?4
            )",
            libsql::params![user_id, family_a, child_a.to_string(), now],
        ).await.unwrap();

        let user = load_user_by_id_conn(&conn, user_id).await.unwrap().unwrap();
        join_family(&db, &user, "BBBB-BBBB").await.unwrap();

        let mut rows = conn.query("SELECT family_id, child_ids FROM push_subscriptions WHERE user_id = ?1", [user_id]).await.unwrap();
        let row = rows.next().await.unwrap().unwrap();
        let moved_family: i64 = row.get(0).unwrap();
        let child_ids: String = row.get(1).unwrap();
        assert_eq!(moved_family, family_b);
        assert_eq!(child_ids, "");

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[tokio::test]
    async fn delete_account_removes_backup_previews_and_reminder_settings() {
        use crate::db::Db;
        let dir = std::env::temp_dir().join(format!("openberry-auth-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");
        let db = Db::connect(&format!("file:{}", db_path.display()), "")
            .await
            .unwrap();
        let conn = db.conn().unwrap();
        let now = now_ts();
        conn.execute(
            "INSERT INTO families (name, invite_code, units, tracked_kinds, created_at) VALUES (?1, ?2, 'imperial', ?3, ?4)",
            libsql::params!["Fam", "AAAA-AAAA", crate::db::DEFAULT_TRACKED_KINDS, now],
        ).await.unwrap();
        let family_id = conn.last_insert_rowid();
        let hash = hash_password("password123").unwrap();
        conn.execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
            libsql::params![family_id, "Alice", "alice@example.com", hash, now],
        ).await.unwrap();
        let user_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO reminder_settings (family_id, feeding_enabled, feeding_interval_minutes, sleep_enabled, delay_minutes, updated_at) VALUES (?1, 1, 180, 0, 0, ?2)",
            libsql::params![family_id, now],
        ).await.unwrap();
        conn.execute(
            "INSERT INTO backup_previews (token, family_id, user_id, snapshot, created_at, expires_at) VALUES (?1, ?2, ?3, '{}', ?4, ?5)",
            libsql::params!["tok", family_id, user_id, now, now + 3600],
        ).await.unwrap();

        let user = load_user_by_id_conn(&conn, user_id).await.unwrap().unwrap();
        let (scope, photo_files) = delete_account(&db, &user, "password123").await.unwrap();
        assert_eq!(scope, DeletionScope::Family);
        assert!(photo_files.is_empty());

        let mut rows = conn.query("SELECT COUNT(*) FROM backup_previews WHERE family_id = ?1", [family_id]).await.unwrap();
        let backup_count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        let mut rows = conn.query("SELECT COUNT(*) FROM reminder_settings WHERE family_id = ?1", [family_id]).await.unwrap();
        let reminder_count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(backup_count, 0);
        assert_eq!(reminder_count, 0);

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[tokio::test]
    async fn join_family_rejects_sole_member_to_prevent_orphaned_family() {
        use crate::db::Db;
        let dir = std::env::temp_dir().join(format!("openberry-auth-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");
        let db = Db::connect(&format!("file:{}", db_path.display()), "")
            .await
            .unwrap();
        let conn = db.conn().unwrap();
        let now = now_ts();

        conn.execute(
            "INSERT INTO families (name, invite_code, units, tracked_kinds, created_at) VALUES (?1, ?2, 'imperial', ?3, ?4)",
            libsql::params!["A", "AAAA-AAAA", crate::db::DEFAULT_TRACKED_KINDS, now],
        ).await.unwrap();
        let family_a = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO families (name, invite_code, units, tracked_kinds, created_at) VALUES (?1, ?2, 'imperial', ?3, ?4)",
            libsql::params!["B", "BBBB-BBBB", crate::db::DEFAULT_TRACKED_KINDS, now],
        ).await.unwrap();
        let family_b = conn.last_insert_rowid();

        let hash = hash_password("password123").unwrap();
        conn.execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
            libsql::params![family_a, "Alice", "alice@example.com", hash, now],
        ).await.unwrap();
        let user_id = conn.last_insert_rowid();

        let user = load_user_by_id_conn(&conn, user_id).await.unwrap().unwrap();
        let err = join_family(&db, &user, "BBBB-BBBB").await.unwrap_err();
        assert!(err.contains("only caregiver"));

        // User and original family remain unchanged.
        let mut rows = conn.query("SELECT family_id FROM users WHERE id = ?1", [user_id]).await.unwrap();
        let current_family: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(current_family, family_a);
        let mut rows = conn.query("SELECT COUNT(*) FROM families WHERE id = ?1", [family_a]).await.unwrap();
        let family_count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(family_count, 1);
        let _ = family_b;

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[tokio::test]
    async fn delete_account_reassigns_authored_logs_when_other_caregivers_remain() {
        use crate::db::Db;
        let dir = std::env::temp_dir().join(format!("openberry-auth-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");
        let db = Db::connect(&format!("file:{}", db_path.display()), "")
            .await
            .unwrap();
        let conn = db.conn().unwrap();
        let now = now_ts();

        conn.execute(
            "INSERT INTO families (name, invite_code, units, tracked_kinds, created_at) VALUES (?1, ?2, 'imperial', ?3, ?4)",
            libsql::params!["Fam", "AAAA-AAAA", crate::db::DEFAULT_TRACKED_KINDS, now],
        ).await.unwrap();
        let family_id = conn.last_insert_rowid();
        let hash = hash_password("password123").unwrap();
        conn.execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
            libsql::params![family_id, "Owner", "owner@example.com", hash.clone(), now],
        ).await.unwrap();
        let owner_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, 'editor', ?5)",
            libsql::params![family_id, "Editor", "editor@example.com", hash, now],
        ).await.unwrap();
        let editor_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO children (family_id, name, birth_date, created_at) VALUES (?1, ?2, ?3, ?4)",
            libsql::params![family_id, "Baby", "2026-01-01", now],
        ).await.unwrap();
        let child_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, created_by, created_at) VALUES (?1, ?2, 'diaper', ?3, ?4, ?3)",
            libsql::params![family_id, child_id, now, editor_id],
        ).await.unwrap();

        let editor = load_user_by_id_conn(&conn, editor_id).await.unwrap().unwrap();
        let (scope, photo_files) = delete_account(&db, &editor, "password123").await.unwrap();
        assert_eq!(scope, DeletionScope::AccountOnly);
        assert!(photo_files.is_empty());

        let mut rows = conn.query("SELECT COUNT(*) FROM users WHERE id = ?1", [editor_id]).await.unwrap();
        let user_count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(user_count, 0);
        let mut rows = conn.query("SELECT created_by FROM events WHERE family_id = ?1", [family_id]).await.unwrap();
        let created_by: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(created_by, owner_id);

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[tokio::test]
    async fn remove_member_reassigns_authored_logs_to_remaining_caregiver() {
        use crate::db::Db;
        let dir = std::env::temp_dir().join(format!("openberry-auth-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");
        let db = Db::connect(&format!("file:{}", db_path.display()), "")
            .await
            .unwrap();
        let conn = db.conn().unwrap();
        let now = now_ts();

        conn.execute(
            "INSERT INTO families (name, invite_code, units, tracked_kinds, created_at) VALUES (?1, ?2, 'imperial', ?3, ?4)",
            libsql::params!["Fam", "AAAA-AAAA", crate::db::DEFAULT_TRACKED_KINDS, now],
        ).await.unwrap();
        let family_id = conn.last_insert_rowid();
        let hash = hash_password("password123").unwrap();
        conn.execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
            libsql::params![family_id, "Owner", "owner@example.com", hash.clone(), now],
        ).await.unwrap();
        let owner_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO users (family_id, name, email, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, 'editor', ?5)",
            libsql::params![family_id, "Editor", "editor@example.com", hash, now],
        ).await.unwrap();
        let editor_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO children (family_id, name, birth_date, created_at) VALUES (?1, ?2, ?3, ?4)",
            libsql::params![family_id, "Baby", "2026-01-01", now],
        ).await.unwrap();
        let child_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO events (family_id, child_id, kind, started_at, created_by, created_at) VALUES (?1, ?2, 'diaper', ?3, ?4, ?3)",
            libsql::params![family_id, child_id, now, editor_id],
        ).await.unwrap();
        conn.execute(
            "INSERT INTO nursing_sessions (family_id, child_id, started_at, left_seconds, right_seconds, created_by, created_at) VALUES (?1, ?2, ?3, 120, 0, ?4, ?3)",
            libsql::params![family_id, child_id, now, editor_id],
        ).await.unwrap();

        let owner = load_user_by_id_conn(&conn, owner_id).await.unwrap().unwrap();
        remove_member(&db, &owner, editor_id).await.unwrap();

        let mut rows = conn.query("SELECT COUNT(*) FROM users WHERE id = ?1", [editor_id]).await.unwrap();
        let user_count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(user_count, 0);

        let mut rows = conn.query("SELECT created_by FROM events WHERE family_id = ?1", [family_id]).await.unwrap();
        let created_by: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(created_by, owner_id, "event authorship should be reassigned");

        let mut rows = conn.query("SELECT created_by FROM nursing_sessions WHERE family_id = ?1", [family_id]).await.unwrap();
        let nursing_by: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(nursing_by, owner_id, "nursing session authorship should be reassigned");

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir(&dir);
    }
}
