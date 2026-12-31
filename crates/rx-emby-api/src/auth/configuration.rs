use super::{scoped_user, AuthQuery};
use crate::{invalid, repository, ApiResult, EmbyApiState, EmbyQuery};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Map, Value};
use std::sync::Arc;

const VIEW_LISTS: [&str; 4] = [
    "OrderedViews",
    "MyMediaExcludes",
    "LatestItemsExcludes",
    "GroupedFolders",
];

fn normalize_view_list(value: &Value) -> Option<Vec<String>> {
    if value.is_null() {
        return Some(Vec::new());
    }
    let mut ids = Vec::new();
    for entry in value.as_array()? {
        let id = entry.as_str()?.trim();
        if id.is_empty() || id.chars().count() > 128 {
            return None;
        }
        if ids.len() < 200 && !ids.iter().any(|existing| existing == id) {
            ids.push(id.to_owned());
        }
    }
    Some(ids)
}

pub(super) fn user_configuration(raw: &Value) -> Value {
    let mut config = json!({
        "PlayDefaultAudioTrack": true,
        "DisplayMissingEpisodes": false,
        "SubtitleMode": "Default",
        "DisplayCollectionsView": false,
        "EnableLocalPassword": false,
        "HidePlayedInLatest": true,
        "RememberAudioSelections": true,
        "RememberSubtitleSelections": true,
        "EnableNextEpisodeAutoPlay": true
    });
    if let (Some(config), Some(fields)) = (config.as_object_mut(), raw.as_object()) {
        config.extend(fields.clone());
    }
    for key in VIEW_LISTS {
        config[key] = json!(normalize_view_list(&config[key]).unwrap_or_default());
    }
    config
}

pub(super) fn user_policy(is_admin: bool, can_download: bool) -> Value {
    json!({
        "IsAdministrator": is_admin,
        "IsHidden": false,
        "IsDisabled": false,
        "EnableAllFolders": true,
        "EnableMediaPlayback": true,
        "EnableContentDownloading": can_download,
        "EnableAudioPlaybackTranscoding": false,
        "EnableVideoPlaybackTranscoding": false,
        "EnablePlaybackRemuxing": false,
        "EnableRemoteAccess": true
    })
}

const MAX_CONFIG_BYTES: usize = 64 * 1024;

fn configuration_patch(payload: Value) -> ApiResult<Map<String, Value>> {
    if payload.to_string().len() > MAX_CONFIG_BYTES {
        return Err(invalid("配置不能超过 64 KB"));
    }
    let Value::Object(mut fields) = payload else {
        return Err(invalid("配置必须是 JSON 对象"));
    };
    for key in [
        "PlayDefaultAudioTrack",
        "DisplayMissingEpisodes",
        "DisplayCollectionsView",
        "EnableLocalPassword",
        "HidePlayedInLatest",
        "RememberAudioSelections",
        "RememberSubtitleSelections",
        "EnableNextEpisodeAutoPlay",
    ] {
        if fields.get(key).is_some_and(|value| !value.is_boolean()) {
            return Err(invalid(format!("{key} 必须是布尔值")));
        }
    }
    for key in [
        "SubtitleMode",
        "AudioLanguagePreference",
        "SubtitleLanguagePreference",
    ] {
        match fields.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::String(text)) if text.chars().count() <= 128 => {}
            _ => {
                return Err(invalid(format!(
                    "{key} 必须为 null 或最多 128 个字符的字符串"
                )))
            }
        }
    }
    for key in VIEW_LISTS {
        if let Some(field) = fields.get_mut(key) {
            let ids = normalize_view_list(field)
                .ok_or_else(|| invalid(format!("{key} 必须是非空视图 ID 的数组")))?;
            *field = json!(ids);
        }
    }
    Ok(fields)
}

pub(crate) async fn post_user_configuration(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
    Json(payload): Json<Value>,
) -> ApiResult<StatusCode> {
    let user = scoped_user(&state, &headers, &query, Some(&user_id)).await?;
    let patch = configuration_patch(payload)?;
    state
        .accounts
        .merge_configuration(&user.id, patch)
        .await
        .map_err(repository)?;
    Ok(StatusCode::NO_CONTENT)
}
