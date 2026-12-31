use super::convert_srt_to_vtt;
use crate::ApiResult;
use axum::{
    http::{header, StatusCode},
    response::Response,
};
use std::sync::OnceLock;

const MAX_SUBTITLE_BYTES: usize = 16 * 1024 * 1024;
static SUBTITLE_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn subtitle_http_client() -> Result<&'static reqwest::Client, (StatusCode, String)> {
    if let Some(client) = SUBTITLE_HTTP_CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let _ = SUBTITLE_HTTP_CLIENT.set(client);
    SUBTITLE_HTTP_CLIENT
        .get()
        .ok_or_else(|| (StatusCode::BAD_GATEWAY, "字幕 HTTP 客户端初始化失败".into()))
}

fn validated_subtitle_redirect(
    base: &reqwest::Url,
    location: &str,
) -> Result<reqwest::Url, (StatusCode, String)> {
    let target = base
        .join(location)
        .map_err(|_| (StatusCode::BAD_GATEWAY, "字幕重定向地址无效".to_string()))?;
    if !matches!(target.scheme(), "http" | "https") || target.host_str().is_none() {
        return Err((StatusCode::BAD_GATEWAY, "字幕重定向地址无效".to_string()));
    }
    Ok(target)
}

async fn send_subtitle_request(
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
    head: bool,
    range_probe: bool,
) -> Result<reqwest::Response, (StatusCode, String)> {
    let mut target = reqwest::Url::parse(url)
        .map_err(|_| (StatusCode::BAD_GATEWAY, "字幕源地址无效".to_string()))?;
    for redirects in 0..=2 {
        if !matches!(target.scheme(), "http" | "https") || target.host_str().is_none() {
            return Err((StatusCode::BAD_GATEWAY, "字幕源地址无效".to_string()));
        }
        let mut request = if head {
            client.head(target.clone())
        } else {
            client.get(target.clone())
        }
        .header(header::USER_AGENT, user_agent);
        if range_probe {
            request = request.header(header::RANGE, "bytes=0-0");
        }
        let response = request
            .send()
            .await
            .map_err(|error| (StatusCode::BAD_GATEWAY, format!("读取字幕失败: {error}")))?;
        if matches!(
            response.status(),
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        ) {
            if redirects == 2 {
                return Err((StatusCode::BAD_GATEWAY, "字幕重定向次数超限".into()));
            }
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or((StatusCode::BAD_GATEWAY, "字幕重定向缺少 Location".into()))?;
            target = validated_subtitle_redirect(&target, location)?;
            continue;
        }
        return Ok(response);
    }
    Err((StatusCode::BAD_GATEWAY, "字幕重定向次数超限".into()))
}

pub(super) async fn proxy_subtitle(
    url: &str,
    user_agent: &str,
    extension: &str,
    source_extension: &str,
    head: bool,
) -> Result<Response, (StatusCode, String)> {
    let client = subtitle_http_client()?;
    let mut upstream = send_subtitle_request(client, url, user_agent, head, false).await?;
    if head && upstream.status() == StatusCode::METHOD_NOT_ALLOWED {
        upstream = send_subtitle_request(client, url, user_agent, false, true).await?;
    }
    if !upstream.status().is_success() {
        return Err((
            StatusCode::BAD_GATEWAY,
            format!("读取字幕失败: upstream returned {}", upstream.status()),
        ));
    }
    let upstream_len = upstream_length(&upstream, head);
    if upstream_len.is_some_and(|len| len > MAX_SUBTITLE_BYTES as u64) {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "字幕文件超过 16 MiB 限制".into(),
        ));
    }
    let mut bytes = if head {
        Vec::new()
    } else {
        read_subtitle(&mut upstream, upstream_len).await?
    };
    if !head && extension == "vtt" && source_extension == "srt" {
        bytes = convert_srt_to_vtt(&bytes)?;
    }
    let content_type = match extension {
        "vtt" => "text/vtt; charset=utf-8",
        "ass" => "text/x-ass; charset=utf-8",
        "ssa" => "text/x-ssa; charset=utf-8",
        _ => "application/x-subrip; charset=utf-8",
    };
    let response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type);
    let response = if head {
        if extension == source_extension {
            if let Some(len) = upstream_len.filter(|&len| len > 0) {
                response.header(header::CONTENT_LENGTH, len)
            } else {
                response
            }
        } else {
            response
        }
    } else {
        response.header(header::CONTENT_LENGTH, bytes.len())
    };
    response
        .body(if head {
            axum::body::Body::empty()
        } else {
            axum::body::Body::from(bytes)
        })
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn upstream_length(response: &reqwest::Response, head: bool) -> Option<u64> {
    let explicit_length = || {
        response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|length| length.to_str().ok())
            .and_then(|length| length.parse().ok())
            .or_else(|| response.content_length())
    };
    if head && response.status() == StatusCode::PARTIAL_CONTENT {
        return response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|range| {
                range
                    .to_str()
                    .ok()?
                    .strip_prefix("bytes ")?
                    .split_once('/')?
                    .1
                    .parse()
                    .ok()
            })
            .or_else(explicit_length);
    }
    explicit_length()
}

async fn read_subtitle(
    response: &mut reqwest::Response,
    length: Option<u64>,
) -> ApiResult<Vec<u8>> {
    let mut bytes = Vec::with_capacity(length.unwrap_or_default() as usize);
    while let Some(chunk) = response.chunk().await.map_err(crate::upstream)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_SUBTITLE_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                "字幕文件超过 16 MiB 限制".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
