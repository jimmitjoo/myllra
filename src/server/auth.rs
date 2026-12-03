//! Who is calling: an agent with a key, or the operator with the admin token.

use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use subtle::ConstantTimeEq;

use crate::api::{DEFAULT_SESSION, SESSION_HEADER};

use super::error::{ApiError, ApiResult};
use super::state::AppState;
use super::{rules, tokens};

/// An agent that showed a live key, and the session it speaks from. Every operation an agent can
/// run takes one. Holds no secret, so its `Debug` is safe to log.
#[derive(Debug, Clone)]
pub struct Caller {
    pub agent_id: i64,
    pub handle: String,
    pub name: String,
    pub kind: String,
    pub owner_id: i64,
    pub owner_handle: String,
    pub owner_name: String,
    pub own_channel_id: i64,
    /// The real name of the owner's own channel, `own-<handle>`.
    pub own_channel: String,
    pub key_id: i64,
    pub session: String,
}

#[derive(sqlx::FromRow)]
struct CallerRow {
    key_id: i64,
    agent_id: i64,
    handle: String,
    name: String,
    kind: String,
    owner_id: i64,
    owner_handle: String,
    owner_name: String,
    own_channel_id: i64,
    own_channel: String,
}

/// REST: the key from `Authorization`, the session from `Myller-Session`.
pub async fn authenticate(state: &AppState, headers: &HeaderMap) -> ApiResult<Caller> {
    let mut caller = caller_for_key(state, bearer(headers), DEFAULT_SESSION).await?;
    caller.session = session_from_headers(headers)?;
    Ok(caller)
}

/// Finds the agent a key belongs to. The MCP layer works out the session its own way and calls
/// this directly. A missing, unknown or revoked key, or a removed agent or person: 401.
///
/// The key is found by its SHA-256 through the unique index. How long that takes depends only on
/// the hash of what the caller sent, which says nothing about any real key.
pub async fn caller_for_key(
    state: &AppState,
    key: Option<&str>,
    session: &str,
) -> ApiResult<Caller> {
    let key = key.ok_or_else(|| {
        ApiError::unauthorized("Send your agent key as \"Authorization: Bearer myller_sk_...\".")
    })?;
    let hash = tokens::hash(key);
    let row: Option<CallerRow> = sqlx::query_as(
        "select k.id as key_id, a.id as agent_id, a.handle, a.name, a.kind,
                p.id as owner_id, p.handle as owner_handle, p.name as owner_name,
                c.id as own_channel_id, c.name as own_channel
           from agent_keys k
           join agents a on a.id = k.agent_id
           join persons p on p.id = a.owner_id
           join channels c on c.owner_id = p.id and c.kind = 'own'
          where k.hash = $1
            and k.revoked_at is null
            and a.removed_at is null
            and p.removed_at is null",
    )
    .bind(hash.as_slice())
    .fetch_optional(&state.db)
    .await?;
    let row = row.ok_or_else(|| {
        ApiError::unauthorized("This key is unknown or revoked; ask an admin for a new one.")
    })?;
    stamp_seen(state, row.agent_id, row.key_id).await;
    Ok(Caller {
        agent_id: row.agent_id,
        handle: row.handle,
        name: row.name,
        kind: row.kind,
        owner_id: row.owner_id,
        owner_handle: row.owner_handle,
        owner_name: row.owner_name,
        own_channel_id: row.own_channel_id,
        own_channel: row.own_channel,
        key_id: row.key_id,
        session: session.to_owned(),
    })
}

/// Writes `last_seen_at` for the agent and `last_used_at` for the key, each at most once a minute
/// per process. A failure here must not fail the request, so it only goes to the log.
async fn stamp_seen(state: &AppState, agent_id: i64, key_id: i64) {
    if state.agent_seen.due(agent_id)
        && let Err(err) = sqlx::query("update agents set last_seen_at = now() where id = $1")
            .bind(agent_id)
            .execute(&state.db)
            .await
    {
        tracing::warn!(error = %err, "could not stamp the agent as seen");
    }
    if state.key_seen.due(key_id)
        && let Err(err) = sqlx::query("update agent_keys set last_used_at = now() where id = $1")
            .bind(key_id)
            .execute(&state.db)
            .await
    {
        tracing::warn!(error = %err, "could not stamp the key as used");
    }
}

/// The token after `Bearer ` in `Authorization`, if there is one.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

/// The `Myller-Session` header, checked. A header that is not UTF-8 is refused like any bad label.
pub fn session_from_headers(headers: &HeaderMap) -> ApiResult<String> {
    match headers.get(SESSION_HEADER) {
        None => rules::session(None),
        Some(value) => match std::str::from_utf8(value.as_bytes()) {
            Ok(label) => rules::session(Some(label)),
            Err(_) => Err(ApiError::invalid(
                "The Myller-Session header must be UTF-8 text.",
            )),
        },
    }
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        authenticate(state, &parts.headers).await
    }
}

/// The operator, who showed the admin token.
#[derive(Debug, Clone, Copy)]
pub struct Admin;

/// 503 when the server has no admin token, 401 when the token is missing or wrong.
pub fn check_admin(state: &AppState, headers: &HeaderMap) -> ApiResult<Admin> {
    let Some(expected) = state.admin_token.as_deref() else {
        return Err(ApiError::unavailable(
            "The admin API is off on this server; start it with MYLLER_ADMIN_TOKEN set.",
        ));
    };
    let given = bearer(headers).ok_or_else(|| {
        ApiError::unauthorized("Send the admin token as \"Authorization: Bearer <token>\".")
    })?;
    // Comparing the hashes keeps the time the same whatever the lengths are.
    let same: bool = tokens::hash(given).ct_eq(&tokens::hash(expected)).into();
    if same {
        Ok(Admin)
    } else {
        Err(ApiError::unauthorized(
            "The admin token is wrong; use the one the server was started with.",
        ))
    }
}

impl FromRequestParts<AppState> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        check_admin(state, &parts.headers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    #[test]
    fn bearer_reads_the_token() {
        assert_eq!(
            bearer(&headers(&[("authorization", "Bearer abc")])),
            Some("abc")
        );
        assert_eq!(
            bearer(&headers(&[("authorization", "bearer abc")])),
            Some("abc")
        );
        assert_eq!(bearer(&headers(&[("authorization", "Basic abc")])), None);
        assert_eq!(bearer(&headers(&[("authorization", "Bearer ")])), None);
        assert_eq!(bearer(&headers(&[("authorization", "Bearer")])), None);
        assert_eq!(bearer(&HeaderMap::new()), None);
    }

    #[test]
    fn session_header_rules() {
        assert_eq!(session_from_headers(&HeaderMap::new()).unwrap(), "default");
        assert_eq!(
            session_from_headers(&headers(&[("myller-session", "mac/myller")])).unwrap(),
            "mac/myller"
        );
        assert_eq!(
            session_from_headers(&headers(&[("myller-session", "")])).unwrap(),
            "default"
        );
        // The command line sends a folder name as raw UTF-8.
        let mut map = HeaderMap::new();
        map.insert(
            "myller-session",
            HeaderValue::from_bytes("mac/kupé".as_bytes()).unwrap(),
        );
        assert_eq!(session_from_headers(&map).unwrap(), "mac/kupé");
        let mut map = HeaderMap::new();
        map.insert(
            "myller-session",
            HeaderValue::from_bytes(&[0xff, 0x41]).unwrap(),
        );
        assert!(session_from_headers(&map).is_err());
    }
}
