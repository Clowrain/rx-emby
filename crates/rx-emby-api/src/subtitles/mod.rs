mod proxy;

use crate::{
    auth::authenticate,
    missing,
    playback::{checked_source, indexed_source, playback_url, source_id, user_agent, ItemId},
    ApiResult, EmbyApiState, EmbyQuery as Query,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode},
    response::Response,
};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize, Default)]
pub(crate) struct SubtitleQuery {
    #[serde(
        rename = "api_key",
        alias = "ApiKey",
        alias = "X-Emby-Token",
        alias = "x-emby-token"
    )]
    api_key: Option<String>,
}

struct SubtitleStreamRequest {
    item_id: String,
    media_source_id: String,
    index: usize,
    stream_file: String,
    query: SubtitleQuery,
}

/// `GET / HEAD /Videos/:item_id/:media_source_id/Subtitles/:index/:stream_file`（兼容 `Stream.srt`/`Stream.vtt` 等）
/// 及 `/Items/:item_id/:media_source_id/Subtitles/:index/:stream_file`
pub(crate) async fn get_subtitle_stream(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    method: Method,
    Path((item_id, media_source_id, index, stream_file)): Path<(String, String, usize, String)>,
    Query(q): Query<SubtitleQuery>,
) -> Result<Response, (StatusCode, String)> {
    get_subtitle_stream_inner(
        state,
        headers,
        method,
        SubtitleStreamRequest {
            item_id,
            media_source_id,
            index,
            stream_file,
            query: q,
        },
    )
    .await
}

pub(crate) async fn get_subtitle_stream_at(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    method: Method,
    Path((item_id, media_source_id, index, _start_ticks, stream_file)): Path<(
        String,
        String,
        usize,
        String,
        String,
    )>,
    Query(q): Query<SubtitleQuery>,
) -> Result<Response, (StatusCode, String)> {
    get_subtitle_stream_inner(
        state,
        headers,
        method,
        SubtitleStreamRequest {
            item_id,
            media_source_id,
            index,
            stream_file,
            query: q,
        },
    )
    .await
}

async fn get_subtitle_stream_inner(
    state: Arc<EmbyApiState>,
    headers: HeaderMap,
    method: Method,
    request: SubtitleStreamRequest,
) -> ApiResult<Response> {
    let identity = authenticate(&state, &headers, request.query.api_key.as_deref()).await?;
    let item = ItemId::parse(&request.item_id)?;
    let source = indexed_source(&state, source_id(&request.media_source_id)?).await?;
    let source = checked_source(&state, &identity.user, item, source).await?;
    let path = subtitle_path(&source.subtitles, request.index)
        .ok_or_else(|| missing("未找到指定索引的外挂字幕"))?;
    let extension = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let format = resolve_subtitle_format(&request.stream_file, &extension)
        .ok_or_else(|| missing("字幕格式与原文件不符"))?;
    let ua = user_agent(&headers);
    let url = playback_url(&state, &source, path, ua).await?;
    proxy::proxy_subtitle(url.as_str(), ua, format, &extension, method == Method::HEAD).await
}

fn resolve_subtitle_format<'a>(stream_file: &str, source_extension: &'a str) -> Option<&'a str> {
    let requested = stream_file.strip_prefix("Stream.")?;
    let requested = requested.to_ascii_lowercase();
    if requested == source_extension || (requested == "vtt" && source_extension == "srt") {
        Some(if requested == "vtt" {
            "vtt"
        } else {
            source_extension
        })
    } else {
        None
    }
}

fn convert_srt_to_vtt(bytes: &[u8]) -> Result<Vec<u8>, (StatusCode, String)> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| (StatusCode::BAD_GATEWAY, "SRT 字幕不是有效 UTF-8".into()))?;
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n");
    let mut output = String::with_capacity(text.len() + 9);
    output.push_str("WEBVTT\n\n");
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.contains(" --> ") {
            output.push_str(&line.replace(',', "."));
        } else {
            output.push_str(line);
        }
        output.push('\n');
    }
    Ok(output.into_bytes())
}

fn subtitle_path(paths: &[String], index: usize) -> Option<&str> {
    index
        .checked_sub(2)
        .and_then(|offset| paths.get(offset))
        .map(String::as_str)
}
