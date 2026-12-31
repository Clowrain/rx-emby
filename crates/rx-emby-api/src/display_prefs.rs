use super::auth::{authenticate, target_user};
use super::query::EmbyQuery as Query;
use crate::repository;
use crate::EmbyApiState;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Deserialize, Default)]
pub(crate) struct DisplayPrefsQuery {
    #[serde(rename = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(rename = "Client", alias = "client")]
    client: Option<String>,
    #[serde(
        rename = "api_key",
        alias = "ApiKey",
        alias = "X-Emby-Token",
        alias = "x-emby-token"
    )]
    api_key: Option<String>,
}

fn valid_post_payload(prefs_id: &str, payload: &Value) -> bool {
    !prefs_id.is_empty() && prefs_id.chars().count() <= 128 && payload.is_object()
}

fn valid_client(client: Option<&str>) -> bool {
    client.is_none_or(|value| value.chars().count() <= 64)
}

fn valid_get_input(prefs_id: &str, client: Option<&str>) -> bool {
    !prefs_id.is_empty() && prefs_id.chars().count() <= 128 && valid_client(client)
}

fn default_display_prefs(prefs_id: &str, client: &str) -> Value {
    json!({
        "Id": prefs_id, "ViewType": null, "SortBy": "SortName", "IndexBy": null,
        "RememberIndexing": false, "PrimaryImageHeight": 250, "PrimaryImageWidth": 250,
        "CustomPrefs": {}, "ScrollDirection": "Horizontal", "ShowBackdrop": true,
        "RememberSorting": false, "SortOrder": "Ascending", "Client": client
    })
}

/// `GET /DisplayPreferences/:display_preferences_id`
pub(crate) async fn get_display_preferences(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(prefs_id): Path<String>,
    Query(q): Query<DisplayPrefsQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let identity = authenticate(&state, &headers, q.api_key.as_deref()).await?;
    let user = target_user(&state, identity.user, q.user_id.as_deref()).await?;
    let client = q
        .client
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("emby");
    if !valid_get_input(&prefs_id, Some(client)) {
        return Err((StatusCode::BAD_REQUEST, "显示偏好参数无效".into()));
    }

    let saved = state
        .accounts
        .display_preferences(&user.id, client, &prefs_id)
        .await
        .map_err(repository)?;

    if let Some(mut prefs) = saved {
        if !prefs.is_object() {
            prefs = json!({});
        }
        let defaults = default_display_prefs(&prefs_id, client);
        if let (Some(object), Some(default_object)) = (prefs.as_object_mut(), defaults.as_object())
        {
            for (key, value) in default_object {
                object.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        return Ok(Json(prefs));
    }

    Ok(Json(default_display_prefs(&prefs_id, client)))
}

/// `POST /DisplayPreferences/:display_preferences_id`
pub(crate) async fn post_display_preferences(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(prefs_id): Path<String>,
    Query(q): Query<DisplayPrefsQuery>,
    Json(payload): Json<Value>,
) -> Result<StatusCode, (StatusCode, String)> {
    if !valid_post_payload(&prefs_id, &payload) {
        return Err((StatusCode::BAD_REQUEST, "无效的显示偏好设置".into()));
    }
    let identity = authenticate(&state, &headers, q.api_key.as_deref()).await?;
    let user = target_user(&state, identity.user, q.user_id.as_deref()).await?;
    let client = q
        .client
        .as_deref()
        .or_else(|| payload.get("Client").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("emby");
    if !valid_client(Some(client)) {
        return Err((StatusCode::BAD_REQUEST, "Client 长度无效".into()));
    }

    state
        .accounts
        .save_display_preferences(&user.id, client, &prefs_id, &payload)
        .await
        .map_err(repository)?;
    Ok(StatusCode::NO_CONTENT)
}
