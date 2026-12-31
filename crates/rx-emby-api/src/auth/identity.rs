use crate::{forbidden, missing, repository, ApiResult, EmbyApiState};
use axum::http::{header, HeaderMap, StatusCode};
use rx_core::models::{AccessToken, User};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize, Default)]
pub(crate) struct AuthQuery {
    pub api_key: Option<String>,
    pub user_id: Option<String>,
}

pub(crate) struct Identity {
    pub user: User,
    pub access: AccessToken,
}

pub(crate) async fn authenticate(
    state: &EmbyApiState,
    headers: &HeaderMap,
    api_key: Option<&str>,
) -> ApiResult<Identity> {
    let token = extract_emby_token(headers, api_key).ok_or_else(unauthorized)?;
    let access = state
        .users
        .get_access_token(&token)
        .await
        .map_err(repository)?
        .ok_or_else(unauthorized)?;
    let user = state
        .users
        .get_user(&access.user_id)
        .await
        .map_err(repository)?
        .ok_or_else(unauthorized)?;
    if (chrono::Utc::now() - access.last_used_at).num_seconds() >= 300 {
        state
            .accounts
            .touch_token(&token)
            .await
            .map_err(repository)?;
    }
    Ok(Identity { user, access })
}

fn unauthorized() -> (StatusCode, String) {
    (StatusCode::UNAUTHORIZED, "访问令牌无效或已注销".into())
}

pub(crate) async fn target_user(
    state: &EmbyApiState,
    caller: User,
    requested: Option<&str>,
) -> ApiResult<User> {
    let Some(requested) = requested
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != caller.id)
    else {
        return Ok(caller);
    };
    if !caller.is_admin {
        return Err(forbidden("无权访问其他用户数据"));
    }
    state
        .users
        .get_user(requested)
        .await
        .map_err(repository)?
        .ok_or_else(|| missing("用户不存在"))
}

pub(crate) async fn scoped_user(
    state: &EmbyApiState,
    headers: &HeaderMap,
    query: &AuthQuery,
    requested: Option<&str>,
) -> ApiResult<User> {
    let caller = authenticate(state, headers, query.api_key.as_deref()).await?;
    target_user(state, caller.user, requested.or(query.user_id.as_deref())).await
}
fn extract_emby_auth_field(auth_header: &str, key: &str) -> Option<String> {
    authorization_fields(auth_header)
        .into_iter()
        .find_map(|field| {
            let (name, raw) = field.trim().split_once('=')?;
            if !name.split_whitespace().last()?.eq_ignore_ascii_case(key) {
                return None;
            }
            let value = authorization_value(raw.trim());
            (!value.is_empty()).then_some(value)
        })
}

fn authorization_fields(auth_header: &str) -> Vec<&str> {
    let bytes = auth_header.as_bytes();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut fields = Vec::new();
    for (i, &byte) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && byte == b'\\' {
            escaped = true;
            continue;
        }
        if byte == b'"' {
            quoted = !quoted;
            continue;
        }
        if byte == b',' && !quoted {
            fields.push(&auth_header[start..i]);
            start = i + 1;
        }
    }
    if !quoted {
        fields.push(&auth_header[start..]);
    }
    fields
}

fn authorization_value(raw: &str) -> String {
    let Some(quoted) = raw.strip_prefix('"') else {
        return raw.to_owned();
    };
    let mut value = String::new();
    let mut chars = quoted.chars();
    while let Some(character) = chars.next() {
        match character {
            '"' => break,
            '\\' => value.extend(chars.next()),
            _ => value.push(character),
        }
    }
    value
}

pub(crate) fn parse_emby_client_identity(headers: &HeaderMap) -> (String, String, String) {
    let field = |key| {
        ["authorization", "x-emby-authorization"]
            .into_iter()
            .filter_map(|name| headers.get(name).and_then(|v| v.to_str().ok()))
            .find_map(|auth| extract_emby_auth_field(auth, key))
    };

    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("EmbyClient")
        .trim();

    let client = field("Client");
    let version = field("Version");
    let device = field("Device");
    let device_id = field("DeviceId");

    let client_name: String = match (client, version) {
        (Some(c), Some(v)) => format!("{}/{}", c, v),
        (Some(c), None) => c,
        _ => ua.to_string(),
    }
    .chars()
    .take(60)
    .collect();

    let device_name: String = device
        .unwrap_or_else(|| client_name.clone())
        .chars()
        .take(60)
        .collect();

    let stable_device_id: String = device_id
        .unwrap_or_else(|| format!("anonymous:{}", Uuid::new_v4().simple()))
        .chars()
        .take(128)
        .collect();

    (stable_device_id, device_name, client_name)
}
pub(crate) fn extract_emby_token(headers: &HeaderMap, api_key: Option<&str>) -> Option<String> {
    for key in ["x-emby-token", "x-mediabrowser-token"] {
        if let Some(t) = headers
            .get(key)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(t.to_string());
        }
    }
    for auth in ["authorization", "x-emby-authorization"]
        .into_iter()
        .filter_map(|key| headers.get(key).and_then(|v| v.to_str().ok()))
    {
        if let Some(tok) = extract_emby_auth_field(auth, "Token") {
            return Some(tok);
        }
        let trimmed = auth.trim();
        if let Some(tok) = trimmed
            .split_once(' ')
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
            .map(|(_, token)| token.trim())
            .filter(|s| !s.is_empty())
        {
            return Some(tok.to_string());
        }
    }
    api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
