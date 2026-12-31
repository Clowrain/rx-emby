use crate::{
    auth::{authenticate, extract_emby_token, AuthQuery},
    repository, ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use rx_core::models::PlaybackSession;
use serde_json::{json, Value};
use std::sync::Arc;

pub(crate) async fn post_capabilities(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
    payload: Option<Json<Value>>,
) -> ApiResult<StatusCode> {
    let identity = authenticate(&state, &headers, query.api_key.as_deref()).await?;
    let access = identity.access;
    state.client_capabilities.insert(access.token, json!({
        "UserId": identity.user.id, "DeviceId": access.device_id, "DeviceName": access.device_name,
        "Client": access.client_name, "Capabilities": payload.map(|Json(value)| value).unwrap_or_else(|| json!({}))
    })).await;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn post_logout(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<StatusCode> {
    let Some(token) = extract_emby_token(&headers, query.api_key.as_deref()) else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let access = state
        .users
        .get_access_token(&token)
        .await
        .map_err(repository)?;
    state
        .users
        .revoke_access_token(&token)
        .await
        .map_err(repository)?;
    state.disconnect_tokens(&[token]).await;
    if let Some(access) = access {
        let key = (access.user_id.clone(), access.device_id.clone());
        state
            .sessions
            .writes
            .run(key, async {
                state
                    .sessions
                    .active
                    .retain(|key, _| key.user != access.user_id || key.device != access.device_id);
            })
            .await;
        broadcast_sessions(&state, &access.user_id);
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn get_sessions(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<Json<Value>> {
    let identity = authenticate(&state, &headers, query.api_key.as_deref()).await?;
    let user = &identity.user;
    Ok(Json(active_sessions(
        &state,
        (!user.is_admin).then_some(user.id.as_str()),
    )))
}

pub(crate) fn active_sessions(state: &EmbyApiState, user_id: Option<&str>) -> Value {
    Value::Array(
        state
            .sessions
            .active
            .iter()
            .filter(|entry| {
                entry.playback.is_active() && user_id.is_none_or(|id| entry.key().user == id)
            })
            .map(|entry| session_json(state, &entry.playback))
            .collect(),
    )
}

fn session_json(state: &EmbyApiState, session: &PlaybackSession) -> Value {
    let capabilities = state
        .client_capabilities
        .iter()
        .find(|(_, cap)| cap["UserId"] == session.user_id && cap["DeviceId"] == session.device_id)
        .map(|(_, cap)| cap["Capabilities"].clone())
        .unwrap_or_default();
    json!({
        "Id": session.session_id, "UserId": session.user_id, "Client": session.client_name,
        "DeviceId": session.device_id, "DeviceName": session.device_name,
        "SupportsRemoteControl": capabilities["SupportsRemoteControl"].as_bool().unwrap_or(false),
        "SupportedCommands": capabilities["SupportedCommands"].as_array().cloned().unwrap_or_default(),
        "PlayableMediaTypes": capabilities["PlayableMediaTypes"].as_array().cloned().unwrap_or_default(),
        "PlayState": {"PositionTicks": session.position_ticks, "CanSeek": true, "IsPaused": false, "IsMuted": false}
    })
}

pub(super) fn broadcast_sessions(state: &EmbyApiState, user_id: &str) {
    state.session_hub.broadcast(
        Some(user_id),
        "Sessions",
        active_sessions(state, Some(user_id)),
    );
    state
        .session_hub
        .broadcast_admins("Sessions", active_sessions(state, None));
}
