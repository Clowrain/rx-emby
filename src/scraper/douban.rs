use super::resolver::{ExternalDetail, ExternalSearchCandidate};
use crate::state::AppState;
use anyhow::{anyhow, ensure, Result};
use regex::Regex;
use serde_json::Value;
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

#[derive(Default)]
struct Gate {
    last_request: Option<Instant>,
    blocked_until: Option<Instant>,
}
static GATE: OnceLock<Mutex<Gate>> = OnceLock::new();
const BASE: &str = "https://movie.douban.com";

async fn get(state: &AppState, path: &str, query: &[(&str, &str)]) -> Result<String> {
    let mut gate = GATE
        .get_or_init(Mutex::default)
        .try_lock()
        .map_err(|_| anyhow!("豆瓣请求正在进行"))?;
    let cfg = state.config.load();
    ensure!(
        !gate.blocked_until.is_some_and(|t| t > Instant::now()),
        "豆瓣风控熔断中"
    );
    if let Some(last) = gate.last_request {
        tokio::time::sleep(
            Duration::from_millis(cfg.scraper_douban_min_interval_ms)
                .saturating_sub(last.elapsed()),
        )
        .await;
    }
    gate.last_request = Some(Instant::now());
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()?;
    let mut req = client
        .get(format!("{BASE}{path}"))
        .query(query)
        .header(reqwest::header::REFERER, BASE)
        .header(
            reqwest::header::USER_AGENT,
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36",
        );
    if !cfg.scraper_douban_cookie.is_empty() {
        req = req.header(reqwest::header::COOKIE, &cfg.scraper_douban_cookie);
    }
    let mut response = req.send().await?;
    let status = response.status();
    if matches!(status.as_u16(), 403 | 418 | 429) || status.is_redirection() {
        gate.blocked_until = Some(Instant::now() + Duration::from_secs(600));
        anyhow::bail!("豆瓣返回 {status}，暂时熔断");
    }
    response = response.error_for_status()?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(body.len() + chunk.len() <= 2 * 1024 * 1024, "豆瓣响应过大");
        body.extend_from_slice(&chunk);
    }
    let body = String::from_utf8(body)?;
    if body.contains("<title>豆瓣安全访问</title>") || body.contains("sec.douban.com/captcha")
    {
        gate.blocked_until = Some(Instant::now() + Duration::from_secs(600));
        anyhow::bail!("豆瓣要求访问验证，暂时熔断");
    }
    Ok(body)
}

pub async fn search_douban_candidates(
    state: &AppState,
    query: &str,
    media_type: Option<&str>,
) -> Result<Vec<ExternalSearchCandidate>> {
    let body = get(state, "/j/subject_suggest", &[("q", query)]).await?;
    let rows: Vec<Value> = serde_json::from_str(&body)?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            // /j/subject_suggest 会混入影人条目（type="celebrity"，URL 为 /celebrity/<id>/），
            // 仅保留影视条目（/subject/<id>/），避免把影人 ID 当作 subject 请求触发 404。
            if row["type"].as_str() == Some("celebrity")
                || row["url"]
                    .as_str()
                    .is_some_and(|u| !u.contains("/subject/"))
            {
                return None;
            }
            let id = row["id"].as_str()?.parse::<i64>().ok()?;
            let kind = row["sub_title"].as_str();
            let mtype = if kind.is_some_and(|s| s.contains("电视剧")) {
                "tv"
            } else if kind.is_some_and(|s| s.contains("电影")) {
                "movie"
            } else {
                media_type.unwrap_or("movie")
            };
            Some(ExternalSearchCandidate {
                source: "douban".into(),
                external_id: format!("douban:{id}"),
                tmdb_id: None,
                title: row["title"].as_str()?.into(),
                original_title: row["sub_title"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                year: row["year"].as_str().and_then(|v| v.parse().ok()),
                media_type: mtype.into(),
                overview: None,
                rating: None,
                poster_path: row["img"].as_str().map(str::to_owned),
            })
        })
        .collect())
}

pub async fn fetch_douban_detail(
    state: &AppState,
    id: i64,
    media_type: Option<&str>,
) -> Result<ExternalDetail> {
    let html = get(state, &format!("/subject/{id}/"), &[]).await?;
    let ld = Regex::new(r#"(?s)<script[^>]*type="application/ld\+json"[^>]*>(.*?)</script>"#)?;
    let blob = ld
        .captures(&html)
        .ok_or_else(|| anyhow!("豆瓣条目缺少结构化详情"))?;
    let cleaned_ld: String = blob[1]
        .trim()
        .chars()
        .map(|c| if c.is_ascii_control() { ' ' } else { c })
        .collect();
    let ld: Value = serde_json::from_str(&cleaned_ld)?;
    let field = |key: &str| ld[key].as_str().map(str::to_owned);
    let name = field("name").ok_or_else(|| anyhow!("豆瓣条目缺少标题"))?;
    let (title, original) = name
        .split_once(' ')
        .filter(|(first, _)| {
            first
                .chars()
                .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
        })
        .map_or((name.as_str(), None), |(title, orig)| {
            (title, Some(orig.to_owned()))
        });
    let imdb_id = Regex::new(r"(?:IMDb:</span>\s*|imdb\.com/title/)(tt[0-9]+)")?
        .captures(&html)
        .map(|m| m[1].to_owned());
    let countries = Regex::new(r"制片国家/地区:</span>\s*([^<]+)")?
        .captures(&html)
        .map(|m| m[1].split('/').map(str::trim).map(str::to_owned).collect())
        .unwrap_or_default();
    let genres = ld["genre"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mtype = match ld["@type"].as_str() {
        Some("TVSeries") => "tv",
        Some("Movie") => "movie",
        _ => media_type.unwrap_or("movie"),
    };
    Ok(ExternalDetail {
        candidate: ExternalSearchCandidate {
            source: "douban".into(),
            external_id: format!("douban:{id}"),
            tmdb_id: None,
            title: title.into(),
            original_title: original,
            media_type: mtype.into(),
            year: ld["datePublished"]
                .as_str()
                .and_then(|d| d.get(..4)?.parse().ok()),
            overview: field("description"),
            poster_path: field("image"),
            rating: ld["aggregateRating"]["ratingValue"]
                .as_f64()
                .or_else(|| ld["aggregateRating"]["ratingValue"].as_str()?.parse().ok())
                .map(|v| v as f32),
        },
        imdb_id,
        aliases: Vec::new(),
        genres,
        countries,
    })
}
