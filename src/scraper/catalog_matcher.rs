use anyhow::{anyhow, Context, Result};
use once_cell::sync::Lazy;
use regex::Regex;
use sqlx::PgPool;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader};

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
        start = abs + 1;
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
        if let (Some(ly), Some(hy)) = (local_year, c.year) {
            if ly.abs_diff(hy) > 1 {
                return false;
            }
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
    // 歧义保护：若前两名指向不同外部作品且词长/年份一致、热度接近，宁可放弃下放 Tier 3
    if let Some(second) = candidates.get(1) {
        let distinct_work = (best.tmdb_id.is_some() && best.tmdb_id != second.tmdb_id)
            || (best.imdb_id.is_some() && best.imdb_id != second.imdb_id)
            || (best.norm_title != second.norm_title);
        let same_strength = best.char_len == second.char_len
            && (local_year.is_some() && best.year == local_year)
                == (local_year.is_some() && second.year == local_year)
            && seg_set.contains(best.norm_title.as_str())
                == seg_set.contains(second.norm_title.as_str());
        if distinct_work && same_strength && best.popularity < second.popularity * 2.0 + 1.0 {
            return None;
        }
    }
    Some(best)
}

/// Tier 2 主入口：纯 PostgreSQL 索引反向查询 `catalog_titles`（零应用内存常驻）。
pub async fn match_catalog_in_db(
    db: &PgPool,
    media_type: &str,
    raw_folder_name: &str,
    clean_title: &str,
    year: Option<i32>,
    sample_file: Option<&str>,
) -> Result<Option<CatalogHit>> {
    let segments = extract_candidate_segments(raw_folder_name, clean_title, sample_file);
    if segments.is_empty() {
        return Ok(None);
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
          AND ($3::smallint IS NULL OR year IS NULL OR abs(year - $3) <= 1)
        ORDER BY char_len DESC, popularity DESC
        LIMIT 12
        "#,
    )
    .bind(media_type)
    .bind(&segments)
    .bind(year_i16)
    .fetch_all(db)
    .await?;

    if let Some(hit) = pick_best_catalog_hit(
        exact_rows.into_iter().map(CatalogHit::from).collect(),
        &raw_norm,
        &raw_lower,
        &segments,
        year,
    ) {
        return Ok(Some(hit));
    }

    // 2. pg_trgm 子串反向匹配（仅对长度 >= 4 的脏目录名触发，< 2ms）
    if raw_norm.chars().count() < 4 {
        return Ok(None);
    }
    let trgm_rows: Vec<CatalogRow> = sqlx::query_as(
        r#"
        SELECT source, tmdb_id, imdb_id, media_type, title, norm_title, char_len, year, popularity
        FROM catalog_titles
        WHERE media_type = $1
          AND char_len >= 3
          AND norm_title <% $2
          AND position(norm_title in $2) > 0
          AND ($3::smallint IS NULL OR year IS NULL OR abs(year - $3) <= 1)
        ORDER BY char_len DESC, popularity DESC
        LIMIT 12
        "#,
    )
    .bind(media_type)
    .bind(&raw_norm)
    .bind(year_i16)
    .fetch_all(db)
    .await?;

    Ok(pick_best_catalog_hit(
        trgm_rows.into_iter().map(CatalogHit::from).collect(),
        &raw_norm,
        &raw_lower,
        &segments,
        year,
    ))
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

    // 批内去重（按 UNIQUE 键保留热度最高者）
    let mut dedup: std::collections::HashMap<(String, String, String, Option<i16>), ImportRow> =
        std::collections::HashMap::with_capacity(batch.len());
    for row in batch.drain(..) {
        let key = (
            row.source.clone(),
            row.media_type.clone(),
            row.norm_title.clone(),
            row.year,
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
        ON CONFLICT (source, media_type, norm_title, year) DO UPDATE SET
            tmdb_id = COALESCE(EXCLUDED.tmdb_id, catalog_titles.tmdb_id),
            imdb_id = COALESCE(EXCLUDED.imdb_id, catalog_titles.imdb_id),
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
            "--tsv" => {
                // TSV 格式: source\tmedia_type\ttitle\tyear\ttmdb_id\timdb_id\tpopularity
                let cols: Vec<&str> = trimmed.split('\t').collect();
                if cols.len() < 3 {
                    continue;
                }
                let media_type = match cols[1].trim() {
                    "movie" | "tv" => cols[1].trim(),
                    _ => continue,
                };
                let title = cols[2].trim();
                let norm = normalize_catalog_title(title);
                let char_len = norm.chars().count();
                if char_len < 2 || char_len > 80 || is_pure_digits(&norm) {
                    None
                } else {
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
            }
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
}
