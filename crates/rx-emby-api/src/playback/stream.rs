use super::{
    checked_source, indexed_source, item_sources, playback_url, prewarm, source_folder, source_id,
    user_agent, ItemId, PlaybackQuery,
};
use crate::{
    auth::{authenticate, target_user},
    forbidden, invalid, missing, repository, ApiResult, EmbyApiState, EmbyQuery as Query,
};
use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::Response,
};
use rx_core::models::{MediaSource, ProviderKind};
use std::sync::Arc;

fn video_mime(extension: &str) -> &'static str {
    match extension.to_ascii_lowercase().as_str() {
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "mp4" | "m4v" => "video/mp4",
        "ts" | "m2ts" | "mts" => "video/MP2T",
        _ => "application/octet-stream",
    }
}

fn head_stream_response(path: &str) -> ApiResult<Response> {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_TYPE,
            video_mime(path.rsplit_once('.').map_or("", |(_, extension)| extension)),
        )
        .body(axum::body::Body::empty())
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))
}

fn head_stream_response_with_size(
    path: &str,
    file_size: Option<i64>,
) -> Result<Response, (StatusCode, String)> {
    let mut response = head_stream_response(path)?;
    if let Some(size) = file_size.filter(|size| *size > 0) {
        response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, axum::http::HeaderValue::from(size));
    }
    Ok(response)
}

pub(crate) async fn stream_video_with_file(
    state: State<Arc<EmbyApiState>>,
    Path((item_id, _file_name)): Path<(String, String)>,
    q: Query<PlaybackQuery>,
    headers: HeaderMap,
    method: Method,
) -> Result<Response, (StatusCode, String)> {
    stream_video(state, Path(item_id), q, headers, method).await
}

fn download_disposition(file_name: &str, container: &str) -> String {
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
    const DOWNLOAD_ENCODE_SET: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'!')
        .remove(b'#')
        .remove(b'$')
        .remove(b'&')
        .remove(b'+')
        .remove(b'-')
        .remove(b'.')
        .remove(b'^')
        .remove(b'_')
        .remove(b'\x60')
        .remove(b'|')
        .remove(b'~');
    let mut name: String = file_name
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c, '"' | '\\' | '/'))
        .collect();
    if name.trim().is_empty() || matches!(name.as_str(), "." | "..") {
        let ext: String = container
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        name = format!("video.{}", if ext.is_empty() { "bin" } else { &ext });
    }
    let ascii: String = name
        .chars()
        .map(|c| if c.is_ascii() { c } else { '_' })
        .collect();
    let encoded = utf8_percent_encode(&name, DOWNLOAD_ENCODE_SET);
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

pub(crate) async fn stream_video(
    State(state): State<Arc<EmbyApiState>>,
    Path(item_id): Path<String>,
    Query(query): Query<PlaybackQuery>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    let source = playback_source(&state, &headers, &query, &item_id, false).await?;
    stream_response(state, &source, &method, user_agent(&headers)).await
}

pub(crate) async fn download_item(
    State(state): State<Arc<EmbyApiState>>,
    Path(item_id): Path<String>,
    Query(query): Query<PlaybackQuery>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    let source = playback_source(&state, &headers, &query, &item_id, true).await?;
    let mut response = stream_response(state, &source, &method, user_agent(&headers)).await?;
    let disposition = download_disposition(&source.file_name, &source.container);
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        disposition
            .parse()
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "下载文件名无效".into()))?,
    );
    let extension = source
        .file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| !extension.is_empty())
        .unwrap_or(&source.container);
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static(video_mime(extension)),
    );
    Ok(response)
}

async fn playback_source(
    state: &EmbyApiState,
    headers: &HeaderMap,
    query: &PlaybackQuery,
    item_id: &str,
    download: bool,
) -> ApiResult<MediaSource> {
    let identity = authenticate(state, headers, query.api_key.as_deref()).await?;
    let user = target_user(state, identity.user, query.user_id.as_deref()).await?;
    if download && !user.can_download {
        return Err(forbidden("账号未开启下载权限"));
    }
    let item = ItemId::parse(item_id)?;
    if let Some(id) = query
        .media_source_id
        .as_deref()
        .map(source_id)
        .transpose()?
    {
        let source = indexed_source(state, id).await?;
        return checked_source(state, &user, item, source).await;
    }
    if download {
        match item {
            ItemId::Season(..) => return Err(invalid("下载季度时必须指定片源")),
            ItemId::Work(id)
                if super::accessible_work(state, &user, id).await?.media_type == "tv" =>
            {
                return Err(invalid("下载电视剧时必须指定分集或片源"))
            }
            _ => {}
        }
    }
    let sources = item_sources(state, &user, item).await?;
    if download {
        return download_source(state, sources).await;
    }
    sources
        .into_iter()
        .next()
        .ok_or_else(|| missing("未找到可用片源"))
}

async fn download_source(
    state: &EmbyApiState,
    sources: Vec<MediaSource>,
) -> ApiResult<MediaSource> {
    let mut unresolved = None;
    for source in sources {
        let folder = source_folder(state, &source).await?;
        if !folder.episodes_unresolved {
            return Ok(source);
        }
        if unresolved.is_none() {
            unresolved = Some(source);
        }
    }
    unresolved.ok_or_else(|| missing("未找到对应的下载片源"))
}

pub(crate) async fn stream_by_d_path(
    State(state): State<Arc<EmbyApiState>>,
    Path(path): Path<String>,
    Query(query): Query<PlaybackQuery>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    let identity = authenticate(&state, &headers, query.api_key.as_deref()).await?;
    let path = canonical_path(&path)?;
    let hash = xxhash_rust::xxh3::xxh3_64(path.as_bytes()) as i64;
    let indexed_provider = state.indexed_path_provider;
    let share_provider = (path.starts_with("/115/") && indexed_provider != ProviderKind::P115Share)
        .then_some(ProviderKind::P115Share);
    for provider in share_provider.into_iter().chain([indexed_provider]) {
        let source = state
            .media
            .find_source_by_path_hash(provider, hash)
            .await
            .map_err(repository)?
            .filter(|source| source.path == path);
        if let Some(source) = source {
            let source =
                checked_source(&state, &identity.user, ItemId::Source(source.id), source).await?;
            return stream_response(state, &source, &method, user_agent(&headers)).await;
        }
    }
    Err(missing("未找到已索引的播放源"))
}

fn canonical_path(path: &str) -> ApiResult<String> {
    // Axum 已解码 Path。再次解码会改变索引中包含百分号的路径。
    let parts: Vec<_> = path
        .trim()
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() || parts.iter().any(|part| matches!(*part, "." | "..")) {
        return Err(invalid("非法播放路径"));
    }
    Ok(format!("/{}", parts.join("/")))
}

async fn stream_response(
    state: Arc<EmbyApiState>,
    source: &MediaSource,
    method: &Method,
    ua: &str,
) -> ApiResult<Response> {
    if method == Method::HEAD {
        prewarm(state, source.clone(), ua.to_owned());
        return head_stream_response_with_size(&source.file_name, source.file_size_bytes);
    }
    let url = playback_url(&state, source, &source.path, ua).await?;
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, url.as_str())
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::empty())
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))
}
