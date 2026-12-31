use super::{
    accessible_work, checked_source, indexed_source, item_sources, prewarm, source_folder,
    source_id, user_agent, ItemId, PlaybackQuery,
};
use crate::{
    auth::{authenticate, target_user},
    missing, ApiResult, EmbyApiState, EmbyQuery as Query,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use rx_core::models::{MediaSource, User};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc, time::Duration};
use uuid::Uuid;

pub(crate) async fn get_user_playback_info(
    state: State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path((user_id, item_id)): Path<(String, String)>,
    q: Query<PlaybackQuery>,
    payload: Option<Json<PlaybackQuery>>,
) -> ApiResult<Json<Value>> {
    get_playback_info_inner(
        state,
        headers,
        Some(user_id),
        item_id,
        merge_playback_query(q.0, payload),
    )
    .await
}

pub(crate) async fn get_playback_info(
    state: State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(item_id): Path<String>,
    q: Query<PlaybackQuery>,
    payload: Option<Json<PlaybackQuery>>,
) -> ApiResult<Json<Value>> {
    get_playback_info_inner(
        state,
        headers,
        None,
        item_id,
        merge_playback_query(q.0, payload),
    )
    .await
}

fn merge_playback_query(
    mut query: PlaybackQuery,
    payload: Option<Json<PlaybackQuery>>,
) -> PlaybackQuery {
    if let Some(Json(body)) = payload {
        if body.media_source_id.is_some() {
            query.media_source_id = body.media_source_id;
        }
        if body.is_playback.is_some() {
            query.is_playback = body.is_playback;
        }
        if body.api_key.is_some() {
            query.api_key = body.api_key;
        }
        if body.user_id.is_some() {
            query.user_id = body.user_id;
        }
    }
    query
}

async fn get_playback_info_inner(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    path_user: Option<String>,
    item_id: String,
    query: PlaybackQuery,
) -> ApiResult<Json<Value>> {
    let identity = authenticate(&state, &headers, query.api_key.as_deref()).await?;
    let user = target_user(
        &state,
        identity.user,
        path_user.as_deref().or(query.user_id.as_deref()),
    )
    .await?;
    let (item_id, sources) = info_sources(&state, &user, &item_id).await?;
    let requested = query
        .media_source_id
        .as_deref()
        .map(source_id)
        .transpose()?;
    let selected = match requested {
        Some(id) => Some(
            sources
                .iter()
                .find(|source| source.id == id)
                .ok_or_else(|| missing("指定的媒体源不属于当前条目"))?,
        ),
        None => sources.first(),
    };
    if let Some(source) = selected.filter(|_| query.is_playback.unwrap_or(true)) {
        let task = prewarm(state, source.clone(), user_agent(&headers).to_owned());
        // 超时只结束等待，已启动的换链继续为 GET 填充缓存。
        let _ = tokio::time::timeout(Duration::from_millis(3500), task).await;
    }
    let session_id = Uuid::new_v4().simple().to_string();
    let sources = media_sources_json(&sources, &item_id, &identity.access.token, &session_id);
    Ok(Json(
        json!({"MediaSources": sources, "PlaySessionId": session_id}),
    ))
}

async fn info_sources(
    state: &EmbyApiState,
    user: &User,
    raw: &str,
) -> ApiResult<(String, Vec<MediaSource>)> {
    let item = ItemId::parse(raw)?;
    if let ItemId::Source(id) = item {
        let source = indexed_source(state, id).await?;
        let folder = source_folder(state, &source).await?;
        let Some(work_id) = folder.work_id else {
            return Ok((
                item.emby_id(),
                vec![checked_source(state, user, item, source).await?],
            ));
        };
        let work = accessible_work(state, user, work_id).await?;
        if folder.episodes_unresolved || work.category == "网盘目录" {
            return Ok((
                format!("src_{id}"),
                vec![checked_source(state, user, item, source).await?],
            ));
        }
        let item = if work.media_type == "tv" {
            ItemId::Episode(work_id, source.season_number, source.episode_number)
        } else {
            ItemId::Work(work_id)
        };
        return Ok((item.emby_id(), item_sources(state, user, item).await?));
    }
    Ok((item.emby_id(), item_sources(state, user, item).await?))
}

pub(crate) fn media_sources_json(
    sources: &[MediaSource],
    item_id: &str,
    token: &str,
    session_id: &str,
) -> Vec<Value> {
    let mut counts = HashMap::new();
    for source in sources {
        *counts.entry(source.version_tag.as_str()).or_insert(0) += 1;
    }
    sources
        .iter()
        .map(|source| {
            let tag = if counts[source.version_tag.as_str()] > 1 {
                format!("{} #{}", source.version_tag, source.id)
            } else {
                source.version_tag.clone()
            };
            media_source_json(source, &tag, item_id, token, session_id)
        })
        .collect()
}

fn media_source_json(
    source: &MediaSource,
    tag: &str,
    item_id: &str,
    token: &str,
    session_id: &str,
) -> Value {
    let source_id = format!("src_{}", source.id);
    let size = source.file_size_bytes.unwrap_or_default();
    let version = if size > 0 {
        format!("{} ({:.2} GB)", tag, size as f64 / 1_073_741_824.0)
    } else {
        tag.to_owned()
    };
    let encoded_token = encode_api_key(token);
    json!({
        "Id": source_id, "Name": version, "Type": "Default", "Protocol": "File",
        "Container": source.container, "Size": size,
        "SupportsDirectPlay": true, "SupportsDirectStream": true, "SupportsTranscoding": false,
        "IsRemote": false, "RequiresOpening": false, "RequiresClosing": false,
        "MediaStreams": media_streams(item_id, source.id, token, &source.subtitles),
        "DirectStreamUrl": format!("/Videos/{item_id}/stream?MediaSourceId={source_id}&Static=true&PlaySessionId={session_id}&api_key={encoded_token}"),
        "Path": format!("/d{}", source.path)
    })
}

fn encode_api_key(token: &str) -> String {
    url::form_urlencoded::byte_serialize(token.as_bytes()).collect()
}

fn media_streams(item_id: &str, source_id: i64, token: &str, subtitles: &[String]) -> Vec<Value> {
    let mut streams = vec![
        json!({"Type": "Video", "Index": 0, "Codec": "h264", "IsDefault": true, "IsExternal": false}),
        json!({"Type": "Audio", "Index": 1, "Codec": "aac", "IsDefault": true, "IsExternal": false}),
    ];
    let encoded_token = encode_api_key(token);
    for (offset, path) in subtitles.iter().enumerate() {
        let extension = path
            .rsplit('.')
            .next()
            .unwrap_or("srt")
            .to_ascii_lowercase();
        let index = offset + 2;
        streams.push(json!({
            "Type": "Subtitle", "Index": index, "Codec": extension,
            "IsExternal": true, "IsTextSubtitleStream": true,
            "IsDefault": offset == 0, "IsForced": false, "SupportsExternalStream": true,
            "Language": subtitle_language(path),
            "DeliveryMethod": "External",
            "DisplayTitle": path.rsplit('/').next().unwrap_or(path),
            "DeliveryUrl": format!("/Videos/{item_id}/src_{source_id}/Subtitles/{index}/Stream.{extension}?api_key={encoded_token}"),
        }));
    }
    streams
}

fn subtitle_language(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    for part in name.split(['.', '-', '_']) {
        match part {
            "zh" | "zho" | "chi" | "chs" | "cht" | "sc" | "tc" => return "chi",
            "en" | "eng" => return "eng",
            "ja" | "jpn" => return "jpn",
            "ko" | "kor" => return "kor",
            "fr" | "fra" | "fre" => return "fre",
            "de" | "deu" | "ger" => return "ger",
            "es" | "spa" => return "spa",
            _ => {}
        }
    }
    "und"
}
