use crate::state::AppState;
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::{Client, Proxy, StatusCode};
use serde::Serialize;
use sqlx::PgPool;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tracing::{info, warn};

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogHit {
    pub source: String,
    pub tmdb_id: Option<i32>,
    pub imdb_id: Option<String>,
    pub media_type: String,
    pub title: String,
    pub norm_title: String,
    pub year: Option<i32>,
    pub char_len: i16,
    pub popularity: f32,
}

#[derive(sqlx::FromRow)]
struct CatalogRow {
    source: String,
    tmdb_id: Option<i32>,
    imdb_id: Option<String>,
    media_type: String,
    title: String,
    norm_title: String,
    char_len: i16,
    year: Option<i16>,
    popularity: f32,
}

impl From<CatalogRow> for CatalogHit {
    fn from(r: CatalogRow) -> Self {
        Self {
            source: r.source,
            tmdb_id: r.tmdb_id,
            imdb_id: r.imdb_id,
            media_type: r.media_type,
            title: r.title,
            norm_title: r.norm_title,
            year: r.year.map(i32::from),
            char_len: r.char_len,
            popularity: r.popularity,
        }
    }
}

/// 归一化标题：全角字母数字转半角、ASCII 转小写，仅保留汉字/假名/韩文/字母数字。
pub fn normalize_catalog_title(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let ch = match ch {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            _ => ch,
        };
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if is_cjk_or_kana_hangul(ch) {
            out.push(ch);
        }
    }
    out
}

fn is_cjk(ch: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&ch)
}

fn is_cjk_or_kana_hangul(ch: char) -> bool {
    is_cjk(ch)
        || ('\u{3040}'..='\u{30FF}').contains(&ch)
        || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
}

pub fn has_cjk(s: &str) -> bool {
    s.chars().any(is_cjk)
}

fn is_pure_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// 校验词条是否满足最小词长护栏（防短词劫持）。
/// - 纯数字与 <=1 字严禁参与反向匹配；
/// - 2 字中文仅在精确片段相等且满足年份/边界条件时允许；
/// - 非中文词条自由子串匹配需 >= 6 字符，精确整段匹配需 >= 4 字符（且 <6 时要求有年份）。
pub fn passes_length_guardrail(
    norm: &str,
    exact_segment: bool,
    local_year: Option<i32>,
    hit_year: Option<i32>,
) -> bool {
    if norm.is_empty() || is_pure_digits(norm) {
        return false;
    }
    let cjk_count = norm.chars().filter(|&c| is_cjk(c)).count();
    let total_chars = norm.chars().count();
    if cjk_count > 0 {
        if cjk_count >= 3 {
            true
        } else if cjk_count == 2 {
            exact_segment
                && (local_year.zip(hit_year).is_some_and(|(a, b)| a == b)
                    || total_chars >= 3)
        } else {
            false
        }
    } else if exact_segment {
        total_chars >= 6 || (total_chars >= 4 && local_year.zip(hit_year).is_some_and(|(a, b)| a == b))
    } else {
        total_chars >= 6
    }
}

/// 从原始物理目录名与初步清洗片名中提取自然候选块（不写死任何片名或演员词表）。
pub fn extract_candidate_segments(
    raw_folder_name: &str,
    clean_title: &str,
    sample_file: Option<&str>,
) -> Vec<String> {
    static SPLIT_DELIMS: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"[\[\]【】()（）<>《》|｜★☆/]+").expect("固定分隔符正则"));
    static ATTR_ANCHOR: Lazy<Regex> = Lazy::new(|| {
        Regex::new(
            r"(?i)(?:台版|港版|日版|美版|韩版|国语|粤语|双语|中字|字幕|全\d+[集期季]|共\d+[集期季周]|\d{2,4}[集期]|(?:19|20)\d{2}\b|1080p|2160p|720p|4k|remux|bluray|web-?dl|dvdrip|mytvsuper|bd\d{3,6})",
        )
        .expect("固定属性锚点正则")
    });
    static BD_PREFIX: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)^(?:BD\d{3,6}|\d{2,4})[\s._\-\[]+").expect("固定编号前缀正则"));

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        let norm = normalize_catalog_title(raw);
        if norm.chars().count() >= 2 && !is_pure_digits(&norm) && seen.insert(norm.clone()) {
            out.push(norm);
        }
    };

    for src in [clean_title, raw_folder_name]
        .into_iter()
        .chain(sample_file)
    {
        let stripped = BD_PREFIX.replace(src.trim(), "");
        if let Some(m) = ATTR_ANCHOR.find(&stripped) {
            if m.start() > 0 {
                push(&stripped[..m.start()]);
            }
        }
        push(&stripped);
        for seg in SPLIT_DELIMS.split(&stripped) {
            let seg = seg.trim();
            if seg.is_empty() {
                continue;
            }
            if let Some(m) = ATTR_ANCHOR.find(seg) {
                if m.start() > 0 {
                    push(&seg[..m.start()]);
                }
            }
            // 同时处理 `第二任丈夫-韩剧` 这种短横线后缀分类标签
            if let Some((head, _)) = seg.split_once('-') {
                if head.chars().count() >= 2 {
                    push(head);
                }
            }
            push(seg);
        }
    }
    // 限制候选数，保证 PG 单次查询 < 2ms
    out.truncate(10);
    out
}

/// 校验英文候选词在原串中是否落在完整单词边界，避免 `ring` 误匹配 `spring`。
fn matches_ascii_word_boundary(haystack_lower: &str, needle_norm: &str) -> bool {
    if has_cjk(needle_norm) {
        return true;
    }
    let Some(first) = needle_norm.chars().next() else { return false; };
    let hay_bytes = haystack_lower.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack_lower[start..].find(needle_norm) {
        let abs = start + pos;
        let end = abs + needle_norm.len();
        let left_ok = abs == 0 || !hay_bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = end >= hay_bytes.len() || !hay_bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + first.len_utf8();
    }
    false
}

/// 在满足防误伤 5 道护栏的前提下，从候选集合中选出唯一最高置信命中；若并列歧义返回 None。
pub fn pick_best_catalog_hit(
    mut candidates: Vec<CatalogHit>,
    raw_norm: &str,
    raw_lower: &str,
    exact_segments: &[String],
    local_year: Option<i32>,
) -> Option<CatalogHit> {
    let seg_set: HashSet<&str> = exact_segments.iter().map(String::as_str).collect();
    let max_offset = ((raw_norm.len() as f64) * 0.45).ceil() as usize + 6;

    candidates.retain(|c| {
        let is_exact = seg_set.contains(c.norm_title.as_str());
        if !passes_length_guardrail(&c.norm_title, is_exact, local_year, c.year) {
            return false;
        }
        let undated_tmdb = c.year.is_none() && c.tmdb_id.is_some();
        if (!undated_tmdb && !super::year_matches(local_year, c.year)) || (local_year.is_none() && !is_exact) {
            return false;
        }
        if !is_exact {
            let Some(pos) = raw_norm.find(&c.norm_title) else {
                return false;
            };
            if pos > max_offset {
                return false;
            }
            if !matches_ascii_word_boundary(raw_lower, &c.norm_title) {
                return false;
            }
        }
        true
    });

    if candidates.is_empty() {
        return None;
    }

    candidates.sort_by(|a, b| {
        let a_exact = seg_set.contains(a.norm_title.as_str());
        let b_exact = seg_set.contains(b.norm_title.as_str());
        let a_yr = local_year.is_some() && a.year == local_year;
        let b_yr = local_year.is_some() && b.year == local_year;
        b_exact
            .cmp(&a_exact)
            .then_with(|| b.char_len.cmp(&a.char_len))
            .then_with(|| b_yr.cmp(&a_yr))
            .then_with(|| {
                b.popularity
                    .partial_cmp(&a.popularity)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    let best = candidates[0].clone();
    // 同一 ID 的多个译名只算一部作品。热度不能消除同名歧义。
    for other in &candidates[1..] {
        let same_work = best.tmdb_id.zip(other.tmdb_id).is_some_and(|(a, b)| a == b)
            || best.imdb_id.as_ref().zip(other.imdb_id.as_ref()).is_some_and(|(a, b)| a == b);
        let same_strength = best.char_len == other.char_len
            && (best.year == local_year) == (other.year == local_year)
            && seg_set.contains(best.norm_title.as_str()) == seg_set.contains(other.norm_title.as_str());
        if !same_work && (local_year.is_none() || same_strength) {
            return None;
        }
    }
    Some(best)
}

pub(super) enum CatalogMatch {
    Hit(CatalogHit),
    Ambiguous,
    NoMatch,
}

/// Tier 2 主入口：纯 PostgreSQL 索引反向查询 `catalog_titles`（零应用内存常驻）。
pub(super) async fn match_catalog_in_db(
    db: &PgPool,
    media_type: &str,
    raw_folder_name: &str,
    clean_title: &str,
    year: Option<i32>,
    sample_file: Option<&str>,
) -> Result<CatalogMatch> {
    let segments = if year.is_none() {
        vec![normalize_catalog_title(clean_title)]
    } else {
        extract_candidate_segments(raw_folder_name, clean_title, sample_file)
    };
    if segments.is_empty() {
        return Ok(CatalogMatch::NoMatch);
    }
    let raw_norm = normalize_catalog_title(raw_folder_name);
    let raw_lower = raw_folder_name.to_ascii_lowercase();
    let year_i16 = year.and_then(|y| i16::try_from(y).ok());

    // 1. B-Tree 精确片段匹配（最快，< 0.5ms）
    let exact_rows: Vec<CatalogRow> = sqlx::query_as(
        r#"
        SELECT source, tmdb_id, imdb_id, media_type, title, norm_title, char_len, year, popularity
        FROM catalog_titles
        WHERE media_type = $1
          AND norm_title = ANY($2)
          AND ($3::smallint IS NULL OR (year IS NULL AND tmdb_id IS NOT NULL) OR abs(year - $3) <= 1)
        ORDER BY char_len DESC, popularity DESC
        LIMIT 13
        "#,
    )
    .bind(media_type)
    .bind(&segments)
    .bind(year_i16)
    .fetch_all(db)
    .await?;

    if exact_rows.len() > 12 {
        return Ok(CatalogMatch::Ambiguous);
    }
    let has_exact = !exact_rows.is_empty();
    if let Some(hit) = pick_best_catalog_hit(
        exact_rows.into_iter().map(CatalogHit::from).collect(),
        &raw_norm,
        &raw_lower,
        &segments,
        year,
    ) {
        return Ok(CatalogMatch::Hit(hit));
    }

    if has_exact {
        return Ok(CatalogMatch::Ambiguous);
    }
    // 2. pg_trgm 子串反向匹配（仅对长度 >= 4 的脏目录名触发，< 2ms）
    if year.is_none() || raw_norm.chars().count() < 4 {
        return Ok(CatalogMatch::NoMatch);
    }
    let trgm_rows: Vec<CatalogRow> = sqlx::query_as(
        r#"
        SELECT source, tmdb_id, imdb_id, media_type, title, norm_title, char_len, year, popularity
        FROM catalog_titles
        WHERE media_type = $1
          AND char_len >= 3
          AND norm_title <% $2
          AND position(norm_title in $2) > 0
          AND ($3::smallint IS NULL OR (year IS NULL AND tmdb_id IS NOT NULL) OR abs(year - $3) <= 1)
        ORDER BY char_len DESC, popularity DESC
        LIMIT 13
        "#,
    )
    .bind(media_type)
    .bind(&raw_norm)
    .bind(year_i16)
    .fetch_all(db)
    .await?;

    if trgm_rows.is_empty() { return Ok(CatalogMatch::NoMatch); }
    if trgm_rows.len() > 12 { return Ok(CatalogMatch::Ambiguous); }
    Ok(pick_best_catalog_hit(
        trgm_rows.into_iter().map(CatalogHit::from).collect(),
        &raw_norm,
        &raw_lower,
        &segments,
        year,
    ).map_or(CatalogMatch::Ambiguous, CatalogMatch::Hit))
}

#[derive(serde::Deserialize)]
struct TmdbExportLine {
    id: i32,
    #[serde(default)]
    original_title: Option<String>,
    #[serde(default)]
    original_name: Option<String>,
    #[serde(default)]
    popularity: f32,
    #[serde(default)]
    adult: bool,
}

struct ImportRow {
    source: String,
    tmdb_id: Option<i32>,
    imdb_id: Option<String>,
    media_type: String,
    title: String,
    norm_title: String,
    char_len: i16,
    year: Option<i16>,
    popularity: f32,
}

async fn flush_catalog_batch(db: &PgPool, batch: &mut Vec<ImportRow>) -> Result<usize> {
    if batch.is_empty() {
        return Ok(0);
    }
    let mut sources = Vec::with_capacity(batch.len());
    let mut tmdb_ids = Vec::with_capacity(batch.len());
    let mut imdb_ids = Vec::with_capacity(batch.len());
    let mut media_types = Vec::with_capacity(batch.len());
    let mut titles = Vec::with_capacity(batch.len());
    let mut norm_titles = Vec::with_capacity(batch.len());
    let mut char_lens = Vec::with_capacity(batch.len());
    let mut years = Vec::with_capacity(batch.len());
    let mut pops = Vec::with_capacity(batch.len());

    // 只合并同一外部作品的重复译名。
    let mut dedup: std::collections::HashMap<_, ImportRow> =
        std::collections::HashMap::with_capacity(batch.len());
    for row in batch.drain(..) {
        let key = (
            row.source.clone(),
            row.media_type.clone(),
            row.norm_title.clone(),
            row.year,
            row.tmdb_id,
            row.imdb_id.clone(),
        );
        dedup
            .entry(key)
            .and_modify(|prev| {
                if row.popularity > prev.popularity {
                    *prev = row.clone_row();
                }
            })
            .or_insert(row);
    }

    for row in dedup.into_values() {
        sources.push(row.source);
        tmdb_ids.push(row.tmdb_id);
        imdb_ids.push(row.imdb_id);
        media_types.push(row.media_type);
        titles.push(row.title);
        norm_titles.push(row.norm_title);
        char_lens.push(row.char_len);
        years.push(row.year);
        pops.push(row.popularity);
    }
    let count = sources.len();
    sqlx::query(
        r#"
        INSERT INTO catalog_titles (source, tmdb_id, imdb_id, media_type, title, norm_title, char_len, year, popularity)
        SELECT * FROM UNNEST($1::text[], $2::int4[], $3::text[], $4::text[], $5::text[], $6::text[], $7::int2[], $8::int2[], $9::float4[])
        ON CONFLICT ON CONSTRAINT catalog_titles_identity DO UPDATE SET
            title = CASE WHEN EXCLUDED.popularity >= catalog_titles.popularity THEN EXCLUDED.title ELSE catalog_titles.title END,
            popularity = GREATEST(catalog_titles.popularity, EXCLUDED.popularity)
        "#,
    )
    .bind(&sources)
    .bind(&tmdb_ids)
    .bind(&imdb_ids)
    .bind(&media_types)
    .bind(&titles)
    .bind(&norm_titles)
    .bind(&char_lens)
    .bind(&years)
    .bind(&pops)
    .execute(db)
    .await?;
    Ok(count)
}

impl ImportRow {
    fn clone_row(&self) -> Self {
        Self {
            source: self.source.clone(),
            tmdb_id: self.tmdb_id,
            imdb_id: self.imdb_id.clone(),
            media_type: self.media_type.clone(),
            title: self.title.clone(),
            norm_title: self.norm_title.clone(),
            char_len: self.char_len,
            year: self.year,
            popularity: self.popularity,
        }
    }
}

fn parse_tsv_line(trimmed: &str) -> Option<ImportRow> {
    // TSV 格式: source\tmedia_type\ttitle\tyear\ttmdb_id\timdb_id\tpopularity
    let cols: Vec<&str> = trimmed.split('\t').collect();
    if cols.len() < 3 {
        return None;
    }
    let media_type = match cols[1].trim() {
        "movie" | "tv" => cols[1].trim(),
        _ => return None,
    };
    let title = cols[2].trim();
    let norm = normalize_catalog_title(title);
    let char_len = norm.chars().count();
    if char_len < 2 || char_len > 80 || is_pure_digits(&norm) {
        return None;
    }
    let year = cols.get(3).and_then(|v| v.trim().parse::<i16>().ok());
    let tmdb_id = cols.get(4).and_then(|v| v.trim().parse::<i32>().ok());
    let imdb_id = cols
        .get(5)
        .map(|v| v.trim())
        .filter(|v| v.starts_with("tt"))
        .map(str::to_owned);
    let popularity = cols
        .get(6)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(1.0);
    Some(ImportRow {
        source: cols[0].trim().to_string(),
        tmdb_id,
        imdb_id,
        media_type: media_type.to_string(),
        title: title.chars().take(200).collect(),
        norm_title: norm,
        char_len: char_len as i16,
        year,
        popularity,
    })
}

/// CLI 入口：`rx-emby import-catalog (--tmdb-movie | --tmdb-tv | --tsv) <path_or_dash> [--min-pop 1.5]`
/// 流式导入外部离线权威词典至 PostgreSQL `catalog_titles`（内存占用 < 16MB）。
pub async fn run_import_cli(db: &PgPool, args: &[String]) -> Result<()> {
    let mut mode: Option<&str> = None;
    let mut input_path: Option<String> = None;
    let mut min_pop: f32 = 1.5;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tmdb-movie" | "--tmdb-tv" | "--tsv" => {
                mode = Some(args[i].as_str());
                i += 1;
                input_path = args.get(i).cloned();
            }
            "--min-pop" => {
                i += 1;
                min_pop = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1.5);
            }
            other => return Err(anyhow!("未知参数: {other}")),
        }
        i += 1;
    }

    let (mode, input_path) = match (mode, input_path) {
        (Some(m), Some(p)) => (m, p),
        _ => {
            return Err(anyhow!(
                "用法: rx-emby import-catalog (--tmdb-movie | --tmdb-tv | --tsv) <path | -> [--min-pop 1.5]"
            ))
        }
    };

    let reader: Box<dyn BufRead> = if input_path == "-" {
        Box::new(BufReader::new(io::stdin()))
    } else {
        let f = File::open(&input_path).with_context(|| format!("无法打开词典文件: {input_path}"))?;
        Box::new(BufReader::new(f))
    };

    let mut batch = Vec::with_capacity(5000);
    let mut total_read = 0usize;
    let mut total_written = 0usize;

    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        total_read += 1;

        let parsed: Option<ImportRow> = match mode {
            "--tmdb-movie" | "--tmdb-tv" => {
                let Ok(item) = serde_json::from_str::<TmdbExportLine>(trimmed) else {
                    continue;
                };
                if item.adult {
                    continue;
                }
                let title = if mode == "--tmdb-movie" {
                    item.original_title.unwrap_or_default()
                } else {
                    item.original_name.unwrap_or_default()
                };
                let norm = normalize_catalog_title(&title);
                let char_len = norm.chars().count();
                let keep = has_cjk(&norm) || item.popularity >= min_pop;
                if !keep || char_len < 2 || char_len > 80 || is_pure_digits(&norm) {
                    None
                } else {
                    Some(ImportRow {
                        source: "tmdb_export".to_string(),
                        tmdb_id: Some(item.id),
                        imdb_id: None,
                        media_type: if mode == "--tmdb-movie" { "movie" } else { "tv" }.to_string(),
                        title: title.chars().take(200).collect(),
                        norm_title: norm,
                        char_len: char_len as i16,
                        year: None,
                        popularity: item.popularity,
                    })
                }
            }
            "--tsv" => parse_tsv_line(trimmed),
            _ => None,
        };

        if let Some(row) = parsed {
            batch.push(row);
            if batch.len() >= 5000 {
                total_written += flush_catalog_batch(db, &mut batch).await?;
            }
        }
    }
    total_written += flush_catalog_batch(db, &mut batch).await?;
    sqlx::query("ANALYZE catalog_titles").execute(db).await?;
    println!(
        "✅ 离线词典导入完成 (mode={mode}): 读取 {total_read} 行，写入/更新 {total_written} 条有效词条"
    );
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CatalogSyncSnapshot {
    pub running: bool,
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub imported_rows: usize,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub last_result: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Default)]
pub struct CatalogSyncRuntime {
    running: AtomicBool,
    snapshot: Mutex<CatalogSyncSnapshot>,
}

impl CatalogSyncRuntime {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> CatalogSyncSnapshot {
        let mut s = self
            .snapshot
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        s.running = self.running.load(Ordering::Acquire);
        s
    }

    fn update<F: FnOnce(&mut CatalogSyncSnapshot)>(&self, f: F) {
        if let Ok(mut guard) = self.snapshot.lock() {
            f(&mut guard);
        }
    }
}

struct RunningGuard<'a>(&'a AtomicBool);
impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn build_catalog_download_client(proxy_url: Option<&str>) -> Result<Client> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent("rx-emby-catalog-sync/1.0");
    if let Some(p_url) = proxy_url.filter(|s| !s.trim().is_empty()) {
        let proxy = Proxy::all(p_url).with_context(|| format!("无效代理地址: {p_url}"))?;
        builder = builder.proxy(proxy);
    }
    builder.build().context("构建词典下载 HTTP Client 失败")
}

/// 流式解析本地已下载词典文件（自动识别 .gz / .zip / 纯文本 .tsv），分批送入有界通道（常驻内存 < 4MB）。
fn read_catalog_file_batches(path: &Path, tx: mpsc::Sender<Vec<ImportRow>>) -> Result<usize> {
    let mut magic = [0u8; 4];
    let n = {
        let mut f = File::open(path).with_context(|| format!("打开临时词典文件失败: {}", path.display()))?;
        f.read(&mut magic)?
    };

    let mut total_read = 0usize;
    let mut batch = Vec::with_capacity(3000);

    let mut feed_reader = |reader: &mut dyn BufRead| -> Result<()> {
        let mut line = String::new();
        loop {
            line.clear();
            let bytes = reader.read_line(&mut line)?;
            if bytes == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            total_read += 1;
            if let Some(row) = parse_tsv_line(trimmed) {
                batch.push(row);
                if batch.len() >= 3000 {
                    let chunk = std::mem::replace(&mut batch, Vec::with_capacity(3000));
                    if tx.blocking_send(chunk).is_err() {
                        break;
                    }
                }
            }
        }
        Ok(())
    };

    if n >= 2 && magic[0] == 0x1f && magic[1] == 0x8b {
        let f = File::open(path)?;
        let mut decoder = BufReader::new(GzDecoder::new(f));
        feed_reader(&mut decoder)?;
    } else if n >= 4 && magic == [0x50, 0x4b, 0x03, 0x04] {
        let f = File::open(path)?;
        let mut archive = zip::ZipArchive::new(f).context("解析词典 ZIP 压缩包失败")?;
        let target_idx = (0..archive.len())
            .find(|&idx| {
                archive
                    .by_index(idx)
                    .ok()
                    .is_some_and(|e| !e.is_dir() && (e.name().ends_with(".tsv") || e.name().ends_with(".txt")))
            })
            .or_else(|| (archive.len() > 0).then_some(0))
            .ok_or_else(|| anyhow!("词典 ZIP 为空"))?;
        let entry = archive.by_index(target_idx)?;
        let mut reader = BufReader::new(entry);
        feed_reader(&mut reader)?;
    } else {
        let f = File::open(path)?;
        let mut reader = BufReader::new(f);
        feed_reader(&mut reader)?;
    }

    if !batch.is_empty() {
        let _ = tx.blocking_send(batch);
    }
    Ok(total_read)
}

async fn load_system_meta(db: &PgPool, key: &str) -> Option<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT config_value FROM system_configs WHERE config_key = $1",
    )
    .bind(key)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .map(|v| v.trim().to_string())
    .filter(|v| !v.is_empty())
}

async fn save_system_meta(db: &PgPool, key: &str, value: &str, desc: &str) {
    let _ = sqlx::query(
        "INSERT INTO system_configs (config_key, config_value, value_type, description, updated_at)
         VALUES ($1, $2, 'string', $3, NOW())
         ON CONFLICT (config_key) DO UPDATE SET config_value = EXCLUDED.config_value, updated_at = NOW()",
    )
    .bind(key)
    .bind(value)
    .bind(desc)
    .execute(db)
    .await;
}

/// 从远程 URL（默认 GitHub Releases 预构建精简词典包）流式下载并导入 PostgreSQL `catalog_titles`。
/// 支持 ETag `304 Not Modified` 跳过重复下载、支持 `tmdb.proxy_url` 代理、支持 `.tsv.gz` / `.zip` / `.tsv`。
pub async fn sync_catalog_from_url(state: &Arc<AppState>, force: bool) -> Result<CatalogSyncSnapshot> {
    let runtime = &state.scraper.runtime.catalog_sync;
    if runtime
        .running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(runtime.snapshot());
    }
    let _guard = RunningGuard(&runtime.running);

    let result = sync_catalog_from_url_inner(state, force).await;
    match result {
        Ok(msg) => {
            runtime.update(|s| {
                s.running = false;
                s.stage = "idle".to_string();
                s.last_synced_at = Some(Utc::now());
                s.last_result = Some(msg);
                s.last_error = None;
            });
            Ok(runtime.snapshot())
        }
        Err(err) => {
            let err_msg = format!("{err:#}");
            runtime.update(|s| {
                s.running = false;
                s.stage = "error".to_string();
                s.last_error = Some(err_msg.clone());
            });
            Err(err)
        }
    }
}

async fn sync_catalog_from_url_inner(state: &Arc<AppState>, force: bool) -> Result<String> {
    let runtime = &state.scraper.runtime.catalog_sync;
    let cfg = state.config.load();
    let url = cfg.scraper_catalog_download_url.trim().to_string();
    if url.is_empty() {
        return Err(anyhow!("未配置预构建词典包下载地址 (scraper.catalog_download_url)"));
    }

    runtime.update(|s| {
        s.running = true;
        s.stage = "downloading".to_string();
        s.downloaded_bytes = 0;
        s.total_bytes = None;
        s.imported_rows = 0;
        s.last_error = None;
    });

    let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM catalog_titles")
        .fetch_one(&state.db)
        .await
        .unwrap_or(0);
    let saved_etag = if !force && existing_count > 0 {
        load_system_meta(&state.db, "scraper.catalog_etag").await
    } else {
        None
    };

    let client = build_catalog_download_client(cfg.tmdb_proxy_url.as_deref())?;
    let mut req = client.get(&url);
    if let Some(ref etag) = saved_etag {
        req = req.header(reqwest::header::IF_NONE_MATCH, etag);
    }

    info!("📚 [Tier2-Catalog] 开始检查/下载预构建精简词典包: {url}");
    let mut resp = req
        .send()
        .await
        .with_context(|| format!("下载词典包失败（可检查网络或配置 tmdb.proxy_url / 镜像地址）: {url}"))?;

    if resp.status() == StatusCode::NOT_MODIFIED {
        let now_str = Utc::now().to_rfc3339();
        save_system_meta(
            &state.db,
            "scraper.catalog_last_sync_at",
            &now_str,
            "离线词典最近一次同步时间",
        )
        .await;
        info!("📚 [Tier2-Catalog] 词典包未变更 (304 Not Modified)，当前库内已有 {existing_count} 条");
        return Ok(format!("已是最新版本（库内 {existing_count} 条，ETag 未变更）"));
    }

    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let hint = if code == 404 {
            "（若尚未在 GitHub Actions 运行过 Build Prebuilt Tier-2 Offline Catalog，请先手动触发一次或更换镜像地址）"
        } else {
            ""
        };
        return Err(anyhow!("下载词典包返回 HTTP {code}{hint}"));
    }

    let new_etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let total_bytes = resp.content_length();
    runtime.update(|s| s.total_bytes = total_bytes);

    let tmp_path = std::env::temp_dir().join(format!(
        "rx_emby_catalog_{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let _tmp_guard = TempFileGuard(tmp_path.clone());

    {
        let mut out_file = tokio::fs::File::create(&tmp_path)
            .await
            .with_context(|| format!("创建临时词典文件失败: {}", tmp_path.display()))?;
        let mut downloaded = 0u64;
        while let Some(chunk) = resp.chunk().await.context("读取词典下载流失败")? {
            out_file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;
            runtime.update(|s| s.downloaded_bytes = downloaded);
        }
        out_file.flush().await?;
    }

    runtime.update(|s| s.stage = "importing".to_string());
    let (tx, mut rx) = mpsc::channel::<Vec<ImportRow>>(2);
    let read_path = tmp_path.clone();
    let reader_handle =
        tokio::task::spawn_blocking(move || read_catalog_file_batches(&read_path, tx));

    let mut total_written = 0usize;
    while let Some(mut batch) = rx.recv().await {
        total_written += flush_catalog_batch(&state.db, &mut batch).await?;
        runtime.update(|s| s.imported_rows = total_written);
    }

    let total_read = reader_handle
        .await
        .context("词典解压线程异常退出")??;
    sqlx::query("ANALYZE catalog_titles").execute(&state.db).await?;

    if let Some(ref etag) = new_etag {
        save_system_meta(
            &state.db,
            "scraper.catalog_etag",
            etag,
            "预构建离线词典包最近一次下载 ETag",
        )
        .await;
    }
    let now_str = Utc::now().to_rfc3339();
    save_system_meta(
        &state.db,
        "scraper.catalog_last_sync_at",
        &now_str,
        "离线词典最近一次同步时间",
    )
    .await;

    info!(
        "✅ [Tier2-Catalog] 自动同步完成: 读取 {total_read} 行，写入/更新 {total_written} 条词条"
    );
    Ok(format!("已同步 {total_written} 条权威词条（共读取 {total_read} 行）"))
}

/// 后台自动同步协程：启动 15 秒后检查一次，之后每日巡检；当库内为空或距上次同步满 30 天时自动静默拉取。
pub fn spawn_catalog_sync_worker(state: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::select! {
            _ = state.shutdown_token.cancelled() => return,
            _ = tokio::time::sleep(Duration::from_secs(15)) => {}
        }

        loop {
            let cfg = state.config.load();
            if cfg.scraper_enable_catalog_reverse_match
                && cfg.scraper_catalog_auto_sync
                && !cfg.scraper_catalog_download_url.trim().is_empty()
            {
                let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM catalog_titles")
                    .fetch_one(&state.db)
                    .await
                    .unwrap_or(0);
                let due_by_age = match load_system_meta(&state.db, "scraper.catalog_last_sync_at").await {
                    Some(ts) => DateTime::parse_from_rfc3339(&ts)
                        .map(|dt| (Utc::now() - dt.with_timezone(&Utc)).num_days() >= 30)
                        .unwrap_or(true),
                    None => true,
                };
                if count == 0 || due_by_age {
                    if let Err(err) = sync_catalog_from_url(&state, false).await {
                        warn!("📚 [Tier2-Catalog] 自动拉取预构建词典失败（可在后台手动重试或配置代理/镜像）: {err:#}");
                    }
                }
            }

            tokio::select! {
                _ = state.shutdown_token.cancelled() => {
                    info!("收到停机信号，离线词典自动同步协程退出");
                    break;
                }
                _ = tokio::time::sleep(Duration::from_secs(24 * 3600)) => {}
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(title: &str, year: Option<i32>, tmdb_id: Option<i32>, pop: f32) -> CatalogHit {
        let norm = normalize_catalog_title(title);
        CatalogHit {
            source: "imdb_akas".into(),
            tmdb_id,
            imdb_id: None,
            media_type: "tv".into(),
            title: title.into(),
            char_len: norm.chars().count() as i16,
            norm_title: norm,
            year,
            popularity: pop,
        }
    }

    #[test]
    fn multibyte_word_boundary_retries_and_undated_tmdb_stays_unique() {
        for name in ["あいうえおか", "가나다라마바사"] {
            let pick = |raw: &str, hits| pick_best_catalog_hit(hits, &normalize_catalog_title(raw), raw, &[], Some(2020));
            let candidate = hit(name, None, Some(12), 0.0);
            let raw = format!("x{name} / {name}");
            assert!(pick(&raw, vec![candidate.clone()]).is_some());
            assert!(pick(&format!("x{name}"), vec![candidate.clone()]).is_none());
            assert!(pick(&raw, vec![candidate, hit(name, None, Some(13), 99.0)]).is_none());
            assert!(pick(&raw, vec![hit(name, None, None, 1.0)]).is_none());
            assert!(pick(&raw, vec![hit(name, Some(2010), Some(12), 1.0)]).is_none());
        }
    }

    #[test]
    fn extracts_clean_segments_from_dirty_nas_folder_names() {
        let segs = extract_candidate_segments(
            "人鱼小姐[韩语中字][张瑞希.金成珉][246集全][MP4][38.14GB][DVDRip]",
            "人鱼小姐 [张瑞希 金成珉]",
            None,
        );
        assert!(segs.contains(&"人鱼小姐".to_string()));

        let segs2 = extract_candidate_segments(
            "BD18502.[星河战队3 掠夺者].Starship.Troopers.3.2008.iso",
            "BD18502 [星河战队3 掠夺者]",
            None,
        );
        assert!(segs2.contains(&"星河战队3掠夺者".to_string()));

        let segs3 = extract_candidate_segments(
            "神机妙算刘伯温台版683集310G★简沛恩|陈国权★武侠",
            "第7单元：皇城龙虎斗",
            None,
        );
        assert!(segs3.contains(&"神机妙算刘伯温".to_string()));
    }

    #[test]
    fn length_and_ambiguity_and_year_guardrails_block_short_and_wrong_matches() {
        // 1 字词与纯数字禁止匹配
        assert!(!passes_length_guardrail("心", true, Some(2003), Some(2003)));
        assert!(!passes_length_guardrail("1917", true, Some(2019), Some(2019)));
        // 2 字中文无精确年份不允许自由子串匹配，但精确同年片段允许
        assert!(!passes_length_guardrail("人鱼", false, None, Some(2002)));
        assert!(passes_length_guardrail("人鱼", true, Some(2002), Some(2002)));
        // 英文短词 <6 字符不允许自由子串匹配
        assert!(!passes_length_guardrail("ring", false, None, Some(2002)));
        assert!(passes_length_guardrail("friends", false, None, Some(1994)));

        // 最长匹配优先：同时命中《名侦探柯南》与《名侦探柯南：黑铁的鱼影》，必须选最长者
        let raw = "名侦探柯南剧场版26：黑铁的鱼影（台版蓝光原盘）";
        let raw_norm = normalize_catalog_title(raw);
        let segs = extract_candidate_segments(raw, raw, None);
        let picked = pick_best_catalog_hit(
            vec![
                hit("名侦探柯南", Some(1996), Some(30983), 90.0),
                hit("黑铁的鱼影", Some(2023), Some(1045944), 50.0),
            ],
            &raw_norm,
            &raw.to_ascii_lowercase(),
            &segs,
            Some(2023),
        )
        .expect("should pick 2023 movie");
        assert_eq!(picked.tmdb_id, Some(1045944));

        // 歧义保护：两个不同作品同长度、同无年份、热度相近 -> 宁可放弃返回 None
        let raw2 = "测试剧集[未知版]";
        let raw2_norm = normalize_catalog_title(raw2);
        let segs2 = extract_candidate_segments(raw2, raw2, None);
        let ambiguous = pick_best_catalog_hit(
            vec![
                hit("测试剧集", Some(2010), Some(100), 10.0),
                hit("测试剧集", Some(2020), Some(200), 9.5),
            ],
            &raw2_norm,
            &raw2.to_ascii_lowercase(),
            &segs2,
            None,
        );
        assert!(ambiguous.is_none());
    }

    #[test]
    fn reads_gzip_zip_and_plain_tsv_catalog_files_via_magic_bytes() {
        use flate2::{write::GzEncoder, Compression};
        use std::io::Write;

        let sample = "imdb_akas\ttv\t人鱼小姐\t2002\t\ttt0421384\t8.50\n\
                      tmdb_movie\tmovie\tInterstellar\t2014\t157336\t\t42.00\n\
                      bad_row\tunknown\txxx\n";

        let base = std::env::temp_dir();

        // 1. Gzip 格式
        let gz_path = base.join(format!("rx_test_cat_{}.tsv.gz", uuid::Uuid::new_v4().simple()));
        {
            let f = File::create(&gz_path).unwrap();
            let mut enc = GzEncoder::new(f, Compression::default());
            enc.write_all(sample.as_bytes()).unwrap();
            enc.finish().unwrap();
        }
        let (tx, mut rx) = mpsc::channel(4);
        let read_gz = read_catalog_file_batches(&gz_path, tx).unwrap();
        let _ = std::fs::remove_file(&gz_path);
        assert_eq!(read_gz, 3);
        let rows = rx.blocking_recv().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "人鱼小姐");
        assert_eq!(rows[0].imdb_id.as_deref(), Some("tt0421384"));
        assert_eq!(rows[1].tmdb_id, Some(157336));

        // 2. Zip 格式
        let zip_path = base.join(format!("rx_test_cat_{}.zip", uuid::Uuid::new_v4().simple()));
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("catalog_titles.tsv", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(sample.as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        let (tx2, mut rx2) = mpsc::channel(4);
        let read_zip = read_catalog_file_batches(&zip_path, tx2).unwrap();
        let _ = std::fs::remove_file(&zip_path);
        assert_eq!(read_zip, 3);
        let rows2 = rx2.blocking_recv().unwrap();
        assert_eq!(rows2.len(), 2);
    }
}
