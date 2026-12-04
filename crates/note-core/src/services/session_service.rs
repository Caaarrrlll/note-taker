//! Login sessions for the web server (cookie-based).
//!
//! The browser gets a random token; the database only stores its SHA-256
//! hash. Expired sessions are treated as missing and cleaned up.

use argon2::password_hash::rand_core::{OsRng, RngCore};
use chrono::{Duration, Utc};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::entities::{device_tokens, sessions};
use crate::error::{AppError, AppResult};

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_token(token: &str) -> String {
    to_hex(&Sha256::digest(token.as_bytes()))
}

/// 32 random bytes as hex.
fn new_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    to_hex(&bytes)
}

/// Start a session for `user_id`; returns the token to put in the cookie.
pub async fn create_session<C: ConnectionTrait>(db: &C, user_id: Uuid, ttl: Duration) -> AppResult<String> {
    let token = new_token();
    let now = Utc::now();

    sessions::ActiveModel {
        token_hash: Set(hash_token(&token)),
        user_id: Set(user_id),
        created_at: Set(now),
        expires_at: Set(now + ttl),
    }
    .insert(db)
    .await?;

    // Housekeeping: drop sessions that have already expired.
    sessions::Entity::delete_many()
        .filter(sessions::Column::ExpiresAt.lt(now))
        .exec(db)
        .await?;
    Ok(token)
}

/// The user a token belongs to, if the session exists and hasn't expired.
pub async fn user_for_token<C: ConnectionTrait>(db: &C, token: &str) -> AppResult<Option<Uuid>> {
    let Some(session) = sessions::Entity::find_by_id(hash_token(token)).one(db).await? else {
        return Ok(None);
    };
    if session.expires_at <= Utc::now() {
        sessions::Entity::delete_by_id(session.token_hash).exec(db).await?;
        return Ok(None);
    }
    Ok(Some(session.user_id))
}

/// Log out: forget this session.
pub async fn delete_session<C: ConnectionTrait>(db: &C, token: &str) -> AppResult<()> {
    sessions::Entity::delete_by_id(hash_token(token)).exec(db).await?;
    Ok(())
}

/// Sign a user out everywhere: every browser session and every device token.
/// Used after a password change.
pub async fn sign_out_everywhere<C: ConnectionTrait>(db: &C, user_id: Uuid) -> AppResult<()> {
    sessions::Entity::delete_many()
        .filter(sessions::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    device_tokens::Entity::delete_many()
        .filter(device_tokens::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    Ok(())
}

// ------------------------------------------------------------ device tokens
//
// Long-lived sign-ins for desktop apps in remote mode, sent as
// `Authorization: Bearer <token>`. Listed and revoked one by one.

/// Sign a device in; returns the token for the device to keep (OS keychain).
pub async fn create_device_token<C: ConnectionTrait>(db: &C, user_id: Uuid, name: &str) -> AppResult<String> {
    let name = name.trim();
    let name = if name.is_empty() { "Desktop app" } else { name };
    let name: String = name.chars().take(255).collect();
    let token = new_token();
    let now = Utc::now();
    device_tokens::ActiveModel {
        id: Set(Uuid::new_v4()),
        token_hash: Set(hash_token(&token)),
        user_id: Set(user_id),
        name: Set(name),
        created_at: Set(now),
        last_used_at: Set(now),
    }
    .insert(db)
    .await?;
    Ok(token)
}

/// The user a device token belongs to, recording when it was last used.
pub async fn user_for_device_token<C: ConnectionTrait>(db: &C, token: &str) -> AppResult<Option<Uuid>> {
    let Some(device) = device_tokens::Entity::find()
        .filter(device_tokens::Column::TokenHash.eq(hash_token(token)))
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    let user_id = device.user_id;
    let mut active: device_tokens::ActiveModel = device.into();
    active.last_used_at = Set(Utc::now());
    active.update(db).await?;
    Ok(Some(user_id))
}

/// The user's signed-in devices, most recently used first.
pub async fn list_devices<C: ConnectionTrait>(db: &C, user_id: Uuid) -> AppResult<Vec<device_tokens::Model>> {
    Ok(device_tokens::Entity::find()
        .filter(device_tokens::Column::UserId.eq(user_id))
        .order_by_desc(device_tokens::Column::LastUsedAt)
        .all(db)
        .await?)
}

/// Sign a device out (revoke its token). Only the owner can revoke it.
pub async fn revoke_device<C: ConnectionTrait>(db: &C, user_id: Uuid, id: Uuid) -> AppResult<()> {
    let result = device_tokens::Entity::delete_many()
        .filter(device_tokens::Column::Id.eq(id))
        .filter(device_tokens::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    if result.rows_affected == 0 {
        return Err(AppError::NotFound("Device"));
    }
    Ok(())
}

/// A device signing itself out.
pub async fn delete_device_token<C: ConnectionTrait>(db: &C, token: &str) -> AppResult<()> {
    device_tokens::Entity::delete_many()
        .filter(device_tokens::Column::TokenHash.eq(hash_token(token)))
        .exec(db)
        .await?;
    Ok(())
}
