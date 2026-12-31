use crate::{auth::XiaoyaError, sign::resolve_redirect_location};
use bytes::Bytes;
use reqwest::{
    header::{CONTENT_LENGTH, CONTENT_RANGE, LOCATION, RANGE, USER_AGENT},
    Client, Response, StatusCode,
};
use rx_core::Result;
use std::time::Duration;
use url::Url;

const MAX_SUBTITLE_BYTES: usize = 16 * 1024 * 1024;
const MAX_SUBTITLE_REDIRECTS: usize = 2;

#[derive(Debug, Clone)]
pub struct SubtitleFetchResult {
    pub bytes: Bytes,
    pub content_length: Option<u64>,
}

#[derive(Clone, Copy)]
enum SubtitleRequestMode {
    Get,
    Head,
    RangeProbe,
}

pub fn build_subtitle_http_client() -> Result<Client> {
    Client::builder()
        .timeout(Duration::from_secs(30))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|source| {
            XiaoyaError::Http {
                context: "构建字幕 HTTP Client 失败",
                source,
            }
            .into()
        })
}

pub async fn fetch_subtitle(
    client: &Client,
    url: &str,
    client_ua: &str,
    head_only: bool,
) -> Result<SubtitleFetchResult> {
    let mode = if head_only {
        SubtitleRequestMode::Head
    } else {
        SubtitleRequestMode::Get
    };
    let mut upstream = send_subtitle_request(client, url, client_ua, mode).await?;
    if head_only && upstream.status() == StatusCode::METHOD_NOT_ALLOWED {
        upstream =
            send_subtitle_request(client, url, client_ua, SubtitleRequestMode::RangeProbe).await?;
    }
    if !upstream.status().is_success() {
        return Err(XiaoyaError::Message(format!(
            "读取字幕失败: upstream returned {}",
            upstream.status()
        ))
        .into());
    }

    let content_length = parse_subtitle_length(&upstream, head_only);
    if content_length.is_some_and(|len| len > MAX_SUBTITLE_BYTES as u64) {
        return Err(XiaoyaError::Message("字幕文件超过 16 MiB 限制".to_string()).into());
    }
    if head_only {
        return Ok(SubtitleFetchResult {
            bytes: Bytes::new(),
            content_length,
        });
    }

    let bytes = read_subtitle_body(upstream, content_length).await?;
    let final_len = Some(bytes.len() as u64);
    Ok(SubtitleFetchResult {
        bytes,
        content_length: final_len,
    })
}

async fn send_subtitle_request(
    client: &Client,
    url: &str,
    client_ua: &str,
    mode: SubtitleRequestMode,
) -> Result<Response> {
    let mut target = Url::parse(url).map_err(|source| XiaoyaError::Url {
        context: "字幕源地址无效",
        source,
    })?;
    for redirects in 0..=MAX_SUBTITLE_REDIRECTS {
        if !matches!(target.scheme(), "http" | "https") || target.host_str().is_none() {
            return Err(XiaoyaError::Message("字幕源地址无效".to_string()).into());
        }
        let mut req = match mode {
            SubtitleRequestMode::Head => client.head(target.clone()),
            SubtitleRequestMode::Get | SubtitleRequestMode::RangeProbe => {
                client.get(target.clone())
            }
        }
        .header(USER_AGENT, client_ua);
        if matches!(mode, SubtitleRequestMode::RangeProbe) {
            req = req.header(RANGE, "bytes=0-0");
        }
        let resp = req.send().await.map_err(|source| XiaoyaError::Http {
            context: "读取字幕失败",
            source,
        })?;
        if resp.status().is_redirection() {
            if redirects == MAX_SUBTITLE_REDIRECTS {
                return Err(XiaoyaError::Message("字幕重定向次数超限".to_string()).into());
            }
            let location = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| XiaoyaError::Message("字幕重定向缺少 Location".to_string()))?;
            let next = resolve_redirect_location(target.as_str(), location)?;
            target = Url::parse(&next).map_err(|source| XiaoyaError::Url {
                context: "字幕重定向地址无效",
                source,
            })?;
            continue;
        }
        return Ok(resp);
    }
    Err(XiaoyaError::Message("字幕重定向次数超限".to_string()).into())
}

fn parse_subtitle_length(resp: &Response, head_only: bool) -> Option<u64> {
    let header_len = || {
        resp.headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .or_else(|| resp.content_length())
    };
    if head_only && resp.status() == StatusCode::PARTIAL_CONTENT {
        resp.headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes "))
            .and_then(|v| v.split_once('/')?.1.parse::<u64>().ok())
            .or_else(header_len)
    } else {
        header_len()
    }
}

async fn read_subtitle_body(mut upstream: Response, expected_len: Option<u64>) -> Result<Bytes> {
    let cap = expected_len.unwrap_or(0).min(MAX_SUBTITLE_BYTES as u64) as usize;
    let mut body = Vec::with_capacity(cap);
    while let Some(chunk) = upstream.chunk().await.map_err(|source| XiaoyaError::Http {
        context: "读取字幕响应体失败",
        source,
    })? {
        if body.len().saturating_add(chunk.len()) > MAX_SUBTITLE_BYTES {
            return Err(XiaoyaError::Message("字幕文件超过 16 MiB 限制".to_string()).into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Bytes::from(body))
}
