use crate::sync::parser::ParsedStrmRecord;
use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use tracing::info;
use tracing::warn;

#[derive(Debug, Default, Clone)]
pub struct SyncDiffStats {
    pub total_lines: i32,
    pub added_episodes: i32,
    pub deleted_episodes: i32,
    pub new_media_items: i32,
    pub updated_folder_ids: Vec<i64>,
    pub deleted_work_ids: Vec<i64>,
}

fn subtitles_digest(subtitles: &[String]) -> i64 {
    if subtitles.is_empty() {
        return 0;
    }
    let mut hasher = Sha256::new();
    for (idx, path) in subtitles.iter().enumerate() {
        if idx > 0 {
            hasher.update(b"\n");
        }
        hasher.update(path.as_bytes());
    }
    let digest = hasher.finalize();
    i64::from_be_bytes(digest[..8].try_into().unwrap_or([0; 8]))
}

fn subtitle_digest_changed(existing_digest: Option<i64>, current: &[String]) -> bool {
    existing_digest.is_some_and(|old| old != subtitles_digest(current))
}

fn select_folders_with_inserted_files(
    touched_folder_ids: &HashSet<i64>,
    inserted_file_folder_ids: &HashSet<i64>,
) -> Vec<i64> {
    let mut ids: Vec<i64> = touched_folder_ids
        .iter()
        .copied()
        .filter(|fid| inserted_file_folder_ids.contains(fid))
        .collect();
    ids.sort_unstable();
    ids
}

fn record_rank(r: &ParsedStrmRecord) -> (bool, bool, i32) {
    (r.tmdb_id.is_some(), !r.has_noise_prefix, r.priority_score)
}

pub(super) fn deduplicate_paths(records: Vec<ParsedStrmRecord>) -> Vec<ParsedStrmRecord> {
    let mut slots = HashMap::<i64, usize>::new();
    let mut unique = Vec::with_capacity(records.len());
    for rec in records {
        match slots.entry(rec.path_hash) {
            std::collections::hash_map::Entry::Occupied(slot) => {
                let prev = &mut unique[*slot.get()];
                if record_rank(&rec) > record_rank(prev) {
                    *prev = rec;
                }
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(unique.len());
                unique.push(rec);
            }
        }
    }
    unique
}

fn same_file_hash(rec: &ParsedStrmRecord) -> u64 {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    hasher.update(rec.root_dir.as_bytes());
    hasher.update(&[0]);
    hasher.update(&rec.season_number.to_le_bytes());
    hasher.update(&rec.episode_number.to_le_bytes());
    hasher.update(&[0]);
    hasher.update(rec.file_name.as_bytes());
    hasher.digest()
}

fn is_same_logical_file(a: &ParsedStrmRecord, b: &ParsedStrmRecord) -> bool {
    a.season_number == b.season_number
        && a.episode_number == b.episode_number
        && a.root_dir == b.root_dir
        && a.file_name == b.file_name
}

enum DedupSlot {
    One(usize),
    Many(Vec<usize>),
}

/// 内存级去重与同源重复目录收敛：
/// 1. 相同物理 path_hash 择优保留（优先带 tmdb_id、非 刮削失败/ 前缀、评分更高）
/// 2. 同逻辑目录同集数下末级文件名一致时保留高权重版本
pub fn deduplicate_records(records: Vec<ParsedStrmRecord>) -> Vec<ParsedStrmRecord> {
    let mut seen_hashes: HashMap<i64, usize> = HashMap::with_capacity(records.len());
    let mut seen_same_file: HashMap<u64, DedupSlot> = HashMap::with_capacity(records.len());
    let mut result: Vec<ParsedStrmRecord> = Vec::with_capacity(records.len());

    for rec in records {
        if let Some(&existing_idx) = seen_hashes.get(&rec.path_hash) {
            if record_rank(&rec) > record_rank(&result[existing_idx]) {
                result[existing_idx] = rec;
            }
            continue;
        }

        let fp = same_file_hash(&rec);
        let existing_same = seen_same_file.get(&fp).and_then(|slot| match slot {
            DedupSlot::One(idx) => is_same_logical_file(&result[*idx], &rec).then_some(*idx),
            DedupSlot::Many(indices) => indices
                .iter()
                .copied()
                .find(|&idx| is_same_logical_file(&result[idx], &rec)),
        });

        if let Some(existing_idx) = existing_same {
            if record_rank(&rec) > record_rank(&result[existing_idx]) {
                let old_hash = result[existing_idx].path_hash;
                seen_hashes.remove(&old_hash);
                seen_hashes.insert(rec.path_hash, existing_idx);
                result[existing_idx] = rec;
            }
            continue;
        }

        let idx = result.len();
        seen_hashes.insert(rec.path_hash, idx);
        match seen_same_file.entry(fp) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(DedupSlot::One(idx));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => match entry.get_mut() {
                DedupSlot::One(prev) => {
                    let prev_idx = *prev;
                    *entry.get_mut() = DedupSlot::Many(vec![prev_idx, idx]);
                }
                DedupSlot::Many(indices) => indices.push(idx),
            },
        }
        result.push(rec);
    }

    result
}

#[derive(Debug, sqlx::FromRow)]
struct LocalLink {
    path_hash: i64,
    work_id: Option<i64>,
    rank: i32,
    target_tmdb_id: Option<i32>,
    target_year: Option<i32>,
    target_media_type: Option<String>,
    lock_folder: bool,
    season_override: Option<i32>,
    episode_offset: Option<i32>,
    manual: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct PreviousFile {
    path_hash: i64,
    work_id: Option<i64>,
    root_dir: String,
    clean_title: String,
    en_title: Option<String>,
    year: Option<i32>,
    parsed_tmdb_id: Option<i32>,
    parsed_imdb_id: Option<String>,
    inferred_media_type: String,
    season_number: i32,
    episode_number: i32,
    version_tag: String,
    priority_score: i32,
    air_date: Option<String>,
    sub_title: Option<String>,
    is_special: bool,
    is_locked: bool,
    manual_override: bool,
}

async fn previous_files(
    conn: &mut sqlx::PgConnection,
    hashes: &[i64],
) -> Result<HashMap<i64, PreviousFile>> {
    let rows: Vec<PreviousFile> = sqlx::query_as(
        r#"SELECT sf.path_hash, f.work_id, f.root_dir, f.clean_title, f.en_title, f.year,
                  f.parsed_tmdb_id, f.parsed_imdb_id, f.inferred_media_type, sf.season_number,
                  sf.episode_number, sf.version_tag, sf.priority_score, sf.air_date, sf.sub_title,
                  sf.is_special, f.is_locked, sf.manual_override
           FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id
           WHERE sf.path_hash = ANY($1)"#,
    )
    .bind(hashes)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|row| (row.path_hash, row)).collect())
}

async fn local_links(
    conn: &mut sqlx::PgConnection,
    records: &[ParsedStrmRecord],
    previous: &HashMap<i64, PreviousFile>,
) -> Result<HashMap<i64, LocalLink>> {
    let input: Vec<_> = records
        .iter()
        .map(|r| {
            serde_json::json!({
                "path_hash": r.path_hash,
                "key": r.path_hash.to_string(),
                "root_dir": r.root_dir,
                "title": r.clean_title,
                "english": r.en_title,
                "year": r.year,
                "media_type": r.inferred_media_type,
                "tmdb_id": r.tmdb_id,
                "old_work_id": previous.get(&r.path_hash).and_then(|old| old.work_id),
                "old_manual": previous.get(&r.path_hash)
                    .is_some_and(|old| old.root_dir == r.root_dir && (old.is_locked || old.manual_override)),
            })
        })
        .collect();
    let rows: Vec<LocalLink> = sqlx::query_as(
        r#"SELECT i.path_hash,
                  COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id, p.work_id, t.id, c.work_id) AS work_id,
                  CASE WHEN locked.work_id IS NOT NULL OR m.work_id IS NOT NULL THEN 1
                       WHEN d.work_id IS NOT NULL THEN 2 WHEN mt.id IS NOT NULL THEN 3
                       WHEN o.id IS NOT NULL THEN 4 WHEN p.work_id IS NOT NULL THEN 5
                       WHEN t.id IS NOT NULL THEN 6 WHEN c.work_id IS NOT NULL THEN 7 ELSE 8 END AS rank,
                  target.tmdb_id AS target_tmdb_id, target.year AS target_year,
                  target.media_type AS target_media_type,
                  m.work_id IS NOT NULL AS lock_folder,
                  CASE WHEN m.lookup_key IS NOT NULL THEN m.season_override ELSE d.season_override END AS season_override,
                  CASE WHEN m.lookup_key IS NOT NULL THEN m.episode_offset ELSE d.episode_offset END AS episode_offset,
                  (m.lookup_key IS NOT NULL OR d.episode_offset IS NOT NULL) AS manual
           FROM jsonb_to_recordset($1::jsonb) AS i(path_hash bigint, key text, root_dir text, title text,
               english text, year int, media_type text, tmdb_id int, old_work_id bigint, old_manual boolean)
           LEFT JOIN sync_folders f ON f.root_dir = i.root_dir
           LEFT JOIN LATERAL (
             SELECT CASE WHEN f.is_locked THEN f.work_id WHEN i.old_manual THEN i.old_work_id END AS work_id
           ) locked ON true
           LEFT JOIN LATERAL (
             SELECT rc.* FROM recognition_cache rc
             WHERE rc.cache_kind = 'manual_override' AND rc.lookup_key = i.key
             ORDER BY (rc.media_type = i.media_type) DESC, rc.updated_at DESC, rc.id DESC LIMIT 1
           ) m ON locked.work_id IS NULL OR NOT i.old_manual
           LEFT JOIN LATERAL (
             SELECT rc.* FROM recognition_cache rc
             WHERE rc.cache_kind = 'manual_override' AND rc.lookup_key = i.root_dir
             ORDER BY (rc.media_type = '') DESC, (rc.media_type = COALESCE(f.inferred_media_type, i.media_type)) DESC, rc.updated_at DESC, rc.id DESC LIMIT 1
           ) d ON true
           LEFT JOIN media_works mt ON mt.tmdb_id = i.tmdb_id AND mt.media_type = i.media_type
               AND (i.year IS NULL OR mt.year IS NULL OR abs(mt.year::bigint - i.year) <= 1)
               AND COALESCE(locked.work_id, m.work_id, d.work_id) IS NULL
           LEFT JOIN LATERAL (
             SELECT w.id FROM media_works w
             WHERE w.id IN (i.old_work_id, f.work_id) AND w.media_type = i.media_type
               AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
               AND (i.year IS NULL OR w.year IS NULL OR abs(w.year::bigint - i.year) <= 1)
             ORDER BY (w.id = f.work_id) DESC NULLS LAST LIMIT 1
           ) o ON COALESCE(locked.work_id, m.work_id, d.work_id, mt.id) IS NULL
           LEFT JOIN LATERAL (
             SELECT rc.work_id FROM recognition_cache rc JOIN media_works w ON w.id = rc.work_id
             WHERE rc.cache_kind = 'path_snapshot' AND rc.lookup_key = i.key
               AND w.media_type = i.media_type
               AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
               AND (i.year IS NULL OR w.year IS NULL OR abs(w.year::bigint - i.year) <= 1)
             ORDER BY (rc.media_type = i.media_type) DESC, rc.updated_at DESC, rc.id DESC LIMIT 1
           ) p ON COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id) IS NULL
           LEFT JOIN LATERAL (
             SELECT min(w.id) AS id FROM media_works w
             WHERE w.media_type = i.media_type AND w.year = i.year
               AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
               AND (lower(w.title) IN (lower(i.title), lower(i.english))
                    OR lower(w.original_title) IN (lower(i.title), lower(i.english)))
             HAVING count(*) = 1
           ) t ON COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id, p.work_id) IS NULL
           LEFT JOIN LATERAL (
             SELECT min(rc.work_id) AS work_id FROM recognition_cache rc
             JOIN media_works w ON w.id = rc.work_id
             WHERE w.media_type = i.media_type
               AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
               AND (i.year IS NULL OR w.year IS NULL OR abs(w.year::bigint - i.year) <= 1)
               AND rc.cache_kind = 'title_match' AND rc.media_type IN (i.media_type, '')
               AND rc.year IS NOT DISTINCT FROM i.year AND rc.work_id IS NOT NULL
               AND rc.lookup_key IN (i.title, i.english, lower(i.title), lower(i.english))
             HAVING count(DISTINCT rc.work_id) = 1
           ) c ON COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id, p.work_id, t.id) IS NULL
           LEFT JOIN media_works target
             ON target.id = COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id, p.work_id, t.id, c.work_id)"#,
    )
    .bind(serde_json::json!(input))
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|row| (row.path_hash, row)).collect())
}

// 同级证据在同一作品组内指向多个作品时，留给后续人工或刮削判定。
fn group_links<'a>(
    records: impl IntoIterator<Item = &'a ParsedStrmRecord>,
    links: &HashMap<i64, LocalLink>,
) -> HashMap<&'a str, (i32, Option<i64>)> {
    #[derive(Default)]
    struct Evidence<'a> {
        media_types: HashSet<&'a str>,
        tmdb_ids: HashSet<i32>,
        years: HashSet<i32>,
    }

    let records: Vec<_> = records.into_iter().collect();
    let mut evidence = HashMap::<&str, Evidence<'_>>::new();
    for rec in &records {
        let folder = evidence.entry(rec.root_dir.as_str()).or_default();
        folder.media_types.insert(&rec.inferred_media_type);
        folder.tmdb_ids.extend(rec.tmdb_id);
        folder.years.extend(rec.year);
    }
    let mut groups = HashMap::new();
    for rec in records {
        if let Some((rank, work)) = links.get(&rec.path_hash).and_then(|link| {
            // 同目录另一文件给出了明确的反证时，不让弱证据恢复旧自动绑定。
            let folder = &evidence[rec.root_dir.as_str()];
            if matches!(link.rank, 4 | 5)
                && (folder
                    .media_types
                    .iter()
                    .any(|kind| Some(*kind) != link.target_media_type.as_deref())
                    || folder
                        .tmdb_ids
                        .iter()
                        .any(|id| Some(*id) != link.target_tmdb_id)
                    || link.target_year.is_some_and(|year| {
                        folder
                            .years
                            .iter()
                            .any(|parsed| (i64::from(*parsed) - i64::from(year)).abs() > 1)
                    }))
            {
                return None;
            }
            link.work_id.map(|id| (link.rank, id))
        }) {
            let group = groups
                .entry(rec.root_dir.as_str())
                .or_insert((rank, Some(work)));
            if rank < group.0 {
                *group = (rank, Some(work));
            } else if rank == group.0 && group.1 != Some(work) {
                group.1 = None;
            }
        }
    }
    groups
}

fn folder_representatives<'a>(
    records: impl IntoIterator<Item = &'a ParsedStrmRecord>,
) -> HashMap<&'a str, &'a ParsedStrmRecord> {
    let mut folders: HashMap<&str, &ParsedStrmRecord> = HashMap::new();
    for rec in records {
        folders
            .entry(rec.root_dir.as_str())
            .and_modify(|previous| {
                if record_rank(rec) > record_rank(previous) {
                    *previous = rec;
                }
            })
            .or_insert(rec);
    }
    folders
}

fn adjusted_numbers(rec: &ParsedStrmRecord, link: Option<&LocalLink>) -> (i32, i32) {
    (
        link.and_then(|l| l.season_override)
            .unwrap_or(rec.season_number),
        rec.episode_number
            .saturating_add(link.and_then(|l| l.episode_offset).unwrap_or(0))
            .max(1),
    )
}

pub(crate) struct RememberedEpisodeRule<'a> {
    pub path: &'a str,
    pub root_dir: &'a str,
    pub path_hash: i64,
    pub season: Option<i32>,
    pub offset: Option<i32>,
    pub file_rule: bool,
}

// 预览和写入使用同一个识别基准；记住的规则可在索引重建时原样重放。
pub(crate) async fn remembered_episode_numbers(
    conn: &mut sqlx::PgConnection,
    config: &crate::config::DynamicConfig,
    work_id: i64,
    rules: &[RememberedEpisodeRule<'_>],
) -> Result<HashMap<i64, (i32, i32)>> {
    let recognizer = super::recognizer::Recognizer::new(&super::recognizer_options(config));
    let mut records = Vec::with_capacity(rules.len());
    for rule in rules {
        let encoded =
            percent_encoding::utf8_percent_encode(rule.path, percent_encoding::NON_ALPHANUMERIC);
        let line = format!("index.strm#/d/{encoded}");
        let Ok(mut record) = recognizer.parse(&line, &mut Vec::new()) else {
            if rule.file_rule {
                continue;
            }
            anyhow::bail!("无法识别「{}」的原始季集号", rule.path);
        };
        record.path_hash = rule.path_hash;
        records.push(record);
    }
    recognizer.refine(&mut records);
    let by_hash: HashMap<_, _> = rules.iter().map(|rule| (rule.path_hash, rule)).collect();
    for record in &mut records {
        record.root_dir = by_hash[&record.path_hash].root_dir.into();
    }
    let links = rules
        .iter()
        .filter(|rule| !rule.file_rule)
        .map(|rule| {
            (
                rule.path_hash,
                LocalLink {
                    path_hash: rule.path_hash,
                    work_id: Some(work_id),
                    rank: 2,
                    target_tmdb_id: None,
                    target_year: None,
                    target_media_type: None,
                    lock_folder: false,
                    season_override: rule.season,
                    episode_offset: rule.offset,
                    manual: false,
                },
            )
        })
        .collect::<HashMap<_, _>>();
    let edited: Vec<_> = links.keys().copied().collect();
    let hashes: Vec<_> = rules.iter().map(|rule| rule.path_hash).collect();
    let mut previous = previous_files(conn, &hashes).await?;
    for hash in &edited {
        if let Some(file) = previous.get_mut(hash) {
            file.is_locked = false;
            file.manual_override = false;
        }
    }
    for rule in rules.iter().filter(|rule| rule.file_rule) {
        if let Some(file) = previous.get_mut(&rule.path_hash) {
            file.manual_override = true;
        }
    }
    let works = rules
        .iter()
        .map(|rule| (rule.root_dir, Some(work_id)))
        .collect();
    let mut numbers =
        dated_episode_numbers(conn, &records, &works, &previous, &links, false, &edited).await?;
    for record in &records {
        if let Some(link) = links.get(&record.path_hash) {
            numbers
                .entry(record.path_hash)
                .or_insert_with(|| adjusted_numbers(record, Some(link)));
        }
    }
    Ok(numbers)
}

type EpisodeNumber = (i32, i32);

#[derive(sqlx::FromRow)]
struct DatedEpisode {
    work_id: i64,
    season_number: i32,
    episode_number: i32,
    air_date: Option<String>,
    title: Option<String>,
}

fn subtitle_similarity(left: &str, right: &str) -> usize {
    let normalize = |text: &str| {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<Vec<_>>()
    };
    let left = normalize(left);
    let right = normalize(right);
    let len = left.len().max(right.len());
    if left.is_empty() || right.is_empty() {
        return 0;
    }
    let mut row: Vec<_> = (0..=right.len()).collect();
    for (i, a) in left.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, b) in right.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(a != b))
                .min(above + 1)
                .min(row[j] + 1);
            diagonal = above;
        }
    }
    100 * (len - row[right.len()]) / len
}

async fn dated_episode_numbers<'a>(
    conn: &mut sqlx::PgConnection,
    records: impl IntoIterator<Item = &'a ParsedStrmRecord>,
    work_by_root: &HashMap<&str, Option<i64>>,
    previous: &HashMap<i64, PreviousFile>,
    links: &HashMap<i64, LocalLink>,
    incremental: bool,
    edited: &[i64],
) -> Result<HashMap<i64, EpisodeNumber>> {
    static EXPLICIT: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?i)(?:(?-u:\b)EP?\d+|第\s*\d+\s*[集期话話回])").unwrap()
    });
    let dated = |r: &ParsedStrmRecord| {
        r.inferred_media_type == "tv"
            && r.air_date.is_some()
            && !EXPLICIT.is_match(&r.file_name)
            && links
                .get(&r.path_hash)
                .is_none_or(|link| link.episode_offset.is_none())
    };

    let mut used: HashMap<(&str, i32), HashSet<i32>> = HashMap::new();
    let mut pending = Vec::new();
    let mut work_ids = HashSet::new();
    for r in records {
        if let Some(old) = previous
            .get(&r.path_hash)
            .filter(|old| old.is_locked || old.manual_override)
        {
            used.entry((old.root_dir.as_str(), old.season_number))
                .or_default()
                .insert(old.episode_number);
        } else if dated(r) {
            pending.push(r);
            if let Some(id) = work_by_root.get(r.root_dir.as_str()).copied().flatten() {
                work_ids.insert(id);
            }
        } else {
            let (season, episode) = adjusted_numbers(r, links.get(&r.path_hash));
            used.entry((r.root_dir.as_str(), season))
                .or_default()
                .insert(episode);
        }
    }
    if pending.is_empty() {
        return Ok(HashMap::new());
    }

    // 也为全量索引中已消失但仍受人工保护的文件预留集号。
    let roots: Vec<_> = pending
        .iter()
        .map(|r| r.root_dir.as_str())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let protected: Vec<(String, i32, i32)> = sqlx::query_as(
        "SELECT f.root_dir, sf.season_number, sf.episode_number
         FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id
         WHERE f.root_dir = ANY($1) AND ($2 OR f.is_locked OR sf.manual_override)
           AND NOT (sf.path_hash = ANY($3))",
    )
    .bind(&roots)
    .bind(incremental)
    .bind(edited)
    .fetch_all(&mut *conn)
    .await?;
    let protected_by_root: HashMap<&str, &str> = roots.iter().map(|root| (*root, *root)).collect();
    for (root, season, episode) in &protected {
        used.entry((protected_by_root[root.as_str()], *season))
            .or_default()
            .insert(*episode);
    }

    let episodes: Vec<DatedEpisode> = sqlx::query_as(
        "SELECT work_id, season_number, episode_number, air_date, title
         FROM work_episodes WHERE work_id = ANY($1)",
    )
    .bind(work_ids.into_iter().collect::<Vec<_>>())
    .fetch_all(conn)
    .await?;
    let mut by_work: HashMap<i64, Vec<&DatedEpisode>> = HashMap::new();
    for episode in &episodes {
        by_work.entry(episode.work_id).or_default().push(episode);
    }
    pending.sort_unstable_by_key(|r| (&r.air_date, &r.file_name, r.path_hash));
    let mut numbers = HashMap::new();
    let mut unmatched = Vec::new();
    let mut reserved_seasons = HashSet::new();
    for r in pending {
        let root = r.root_dir.as_str();
        let link = links.get(&r.path_hash);
        let override_season = link.and_then(|l| l.season_override);
        let season = override_season.unwrap_or(if r.is_special { 0 } else { r.season_number });
        let work_id = work_by_root.get(root).copied().flatten();
        let official = work_id
            .and_then(|id| by_work.get(&id))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut best = None;
        let mut tie = false;
        for ep in official {
            if ep.air_date.as_deref() != r.air_date.as_deref()
                || (ep.season_number == 0) != (season == 0)
                || override_season.is_some_and(|n| n != ep.season_number)
            {
                continue;
            }
            let score = if season == 0 {
                let title = ep.title.as_deref().unwrap_or("");
                let subtitle = r.sub_title.as_deref().unwrap_or("特别篇");
                let title = title
                    .strip_prefix(ep.air_date.as_deref().unwrap_or(""))
                    .and_then(|suffix| suffix.strip_prefix(" · "))
                    .unwrap_or(title);
                let score = subtitle_similarity(subtitle, title);
                if score < 70 {
                    continue;
                }
                score
            } else {
                usize::from(season == ep.season_number)
            };
            match best {
                Some((rank, _, _)) if rank > score => {}
                Some((rank, _, _)) if rank == score => tie = true,
                _ => {
                    best = Some((score, ep.season_number, ep.episode_number));
                    tie = false;
                }
            }
        }
        if let Some((_, matched_season, episode)) = best.filter(|_| !tie) {
            used.entry((root, matched_season))
                .or_default()
                .insert(episode);
            numbers.insert(r.path_hash, (matched_season, episode));
            continue;
        }
        let occupied = used.entry((root, season)).or_default();
        if reserved_seasons.insert((root, season)) {
            occupied.extend(
                official
                    .iter()
                    .filter(|ep| ep.season_number == season)
                    .map(|ep| ep.episode_number),
            );
        }
        if let Some(old) = previous.get(&r.path_hash).filter(|old| {
            old.work_id == work_id
                && old.root_dir == root
                && old.air_date == r.air_date
                && old.season_number == season
                && old.episode_number > 1
        }) {
            if occupied.insert(old.episode_number) {
                numbers.insert(r.path_hash, (season, old.episode_number));
                continue;
            }
        }
        unmatched.push((r, season));
    }
    let mut next_by_season = HashMap::new();
    for (r, season) in unmatched {
        let key = (r.root_dir.as_str(), season);
        let used = used.entry(key).or_default();
        let next = next_by_season.entry(key).or_insert(1_i32);
        while !used.insert(*next) {
            *next = next.checked_add(1).context("日期分集集号超出范围")?;
        }
        numbers.insert(r.path_hash, (season, *next));
    }
    Ok(numbers)
}

#[derive(serde::Serialize)]
pub struct SyncDryRunSample {
    pub path_hash: i64,
    pub alist_path: String,
    pub previous_title: Option<String>,
    pub clean_title: String,
    pub previous_work_id: Option<i64>,
    pub work_id: Option<i64>,
    pub previous_season_number: Option<i32>,
    pub previous_episode_number: Option<i32>,
    pub season_number: i32,
    pub episode_number: i32,
}

#[derive(Default, serde::Serialize)]
pub struct SyncDryRunReport {
    pub total_lines: usize,
    pub excluded: usize,
    pub corrected: usize,
    pub local_relinks: usize,
    pub needs_scrape: usize,
    pub samples: Vec<SyncDryRunSample>,
}

pub(super) async fn dry_run_diff(
    db: &PgPool,
    records: &[ParsedStrmRecord],
    mut report: SyncDryRunReport,
) -> Result<SyncDryRunReport> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let mut previous = HashMap::new();
    let mut links = HashMap::new();
    for chunk in records.chunks(1000) {
        let hashes: Vec<_> = chunk.iter().map(|r| r.path_hash).collect();
        let old = previous_files(&mut tx, &hashes).await?;
        links.extend(local_links(&mut tx, chunk, &old).await?);
        previous.extend(old);
    }
    let protected = |r: &ParsedStrmRecord| {
        previous
            .get(&r.path_hash)
            .is_some_and(|old| old.is_locked || old.manual_override)
    };
    let groups = group_links(records.iter(), &links);
    let representatives = folder_representatives(records.iter().filter(|r| !protected(r)));
    let roots: Vec<_> = records
        .iter()
        .map(|r| r.root_dir.as_str())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let locked_roots: HashMap<String, Option<i64>> = sqlx::query_as::<_, (String, Option<i64>)>(
        "SELECT root_dir, work_id FROM sync_folders WHERE is_locked AND root_dir = ANY($1)",
    )
    .bind(&roots)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    let work_by_root: HashMap<_, _> = roots
        .iter()
        .map(|root| {
            (
                *root,
                locked_roots
                    .get(*root)
                    .copied()
                    .unwrap_or_else(|| groups.get(root).and_then(|group| group.1)),
            )
        })
        .collect();
    let dated = dated_episode_numbers(
        &mut tx,
        records,
        &work_by_root,
        &previous,
        &links,
        false,
        &[],
    )
    .await?;
    for rec in records {
        let old = previous.get(&rec.path_hash);
        if protected(rec) {
            continue;
        }
        let work_id = match locked_roots.get(&rec.root_dir) {
            Some(work_id) => *work_id,
            None => groups.get(rec.root_dir.as_str()).and_then(|g| g.1),
        };
        let (season_number, episode_number) = dated
            .get(&rec.path_hash)
            .copied()
            .unwrap_or_else(|| adjusted_numbers(rec, links.get(&rec.path_hash)));
        let folder = representatives[rec.root_dir.as_str()];
        let corrected = old.is_some_and(|old| {
            ((!locked_roots.contains_key(&rec.root_dir))
                && (old.clean_title != folder.clean_title
                    || old.en_title != folder.en_title
                    || old.year != folder.year
                    || old.parsed_tmdb_id != folder.tmdb_id
                    || old.parsed_imdb_id != folder.imdb_id
                    || old.inferred_media_type != folder.inferred_media_type))
                || old.root_dir != rec.root_dir
                || old.work_id != work_id
                || old.season_number != season_number
                || old.episode_number != episode_number
                || old.version_tag != rec.version_tag
                || old.priority_score != rec.priority_score
                || old.air_date != rec.air_date
                || old.sub_title != rec.sub_title
                || old.is_special != rec.is_special
        });
        report.corrected += usize::from(corrected);
        report.local_relinks += usize::from(work_id.is_some() && (corrected || old.is_none()));
        report.needs_scrape += usize::from(work_id.is_none());
        if report.samples.len() < 30 && (corrected || old.is_none()) {
            report.samples.push(SyncDryRunSample {
                path_hash: rec.path_hash,
                alist_path: rec.alist_path.clone(),
                previous_title: old.map(|o| o.clean_title.clone()),
                clean_title: folder.clean_title.clone(),
                previous_work_id: old.and_then(|o| o.work_id),
                work_id,
                previous_season_number: old.map(|o| o.season_number),
                previous_episode_number: old.map(|o| o.episode_number),
                season_number,
                episode_number,
            });
        }
    }
    tx.commit().await?;
    Ok(report)
}

/// 执行增量差量比对并批量写入同步目录和文件。
#[cfg(test)]
pub async fn apply_sync_diff(
    db: &PgPool,
    records: Vec<ParsedStrmRecord>,
    total_lines: i32,
    batch_size: usize,
    force: bool,
) -> Result<SyncDiffStats> {
    apply_sync_diff_mode(db, records, total_lines, batch_size, force, false, false).await
}

#[cfg(test)]
pub(super) async fn apply_sync_diff_mode(
    db: &PgPool,
    records: Vec<ParsedStrmRecord>,
    total_lines: i32,
    batch_size: usize,
    force: bool,
    reparse: bool,
    truncated: bool,
) -> Result<SyncDiffStats> {
    if truncated {
        warn!(total_lines, "索引因 SYNC_MAX_LINES_LIMIT 行数上限截断，已跳过失效片源删除对账");
    }
    let mut tx = db.begin().await.context("开启同步事务失败")?;
    let existing_rows: Vec<(i64, i64, bool)> = sqlx::query_as(
        r#"
        SELECT path_hash,
               CASE
                   WHEN cardinality(subtitles) IS NULL OR cardinality(subtitles) = 0 THEN 0::bigint
                   ELSE ('x' || encode(substr(sha256(convert_to(array_to_string(subtitles, E'\n'), 'UTF8')), 1, 8), 'hex'))::bit(64)::bigint
               END AS sub_digest,
               f.is_locked OR sf.manual_override OR sf.priority_override IS NOT NULL
        FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id
        "#,
    )
    .fetch_all(&mut *tx)
    .await
    .context("查询现有 sync_files path_hash/subtitles 摘要失败")?;
    let existing_count = existing_rows.len();
    let mut existing_sub_digests: HashMap<i64, i64> = HashMap::with_capacity(existing_count);
    let mut protected = HashSet::new();
    for (path_hash, sub_digest, keep) in existing_rows {
        existing_sub_digests.insert(path_hash, sub_digest);
        if keep {
            protected.insert(path_hash);
        }
    }

    if existing_count > 0 && records.is_empty() {
        return Err(anyhow!(
            "安全熔断：本次解析出 0 条有效视频，拒绝清空现有 {} 条记录",
            existing_count
        ));
    }

    let mut current_set: HashSet<i64> = HashSet::with_capacity(records.len());
    let mut subtitle_updates: Vec<serde_json::Value> = Vec::new();
    for r in &records {
        current_set.insert(r.path_hash);
        let existing_digest = existing_sub_digests.get(&r.path_hash).copied();
        if subtitle_digest_changed(existing_digest, &r.subtitles)
            || (existing_digest.is_none() && !r.subtitles.is_empty())
        {
            subtitle_updates.push(serde_json::json!({
                "path_hash": r.path_hash,
                "subtitles": r.subtitles,
            }));
        }
    }

    let to_delete: Vec<i64> = if truncated {
        Vec::new()
    } else {
        existing_sub_digests
            .keys()
            .filter(|hash| !current_set.contains(hash) && (!reparse || !protected.contains(hash)))
            .copied()
            .collect()
    };
    drop(current_set);

    let added_episodes = records
        .iter()
        .filter(|r| !existing_sub_digests.contains_key(&r.path_hash))
        .count() as i32;
    let to_insert: Vec<ParsedStrmRecord> = records
        .into_iter()
        .filter(|r| reparse || !existing_sub_digests.contains_key(&r.path_hash))
        .collect();
    drop(existing_sub_digests);

    if !force && !reparse && existing_count > 0 && to_delete.len() > 100 {
        let ratio = to_delete.len() as f64 / existing_count as f64;
        if ratio > 0.15 {
            return Err(anyhow!(
                "安全熔断：自动同步检测到待移除 {} 条记录（占比 {:.1}% > 15%），已中止以防上游残缺误删；若确认上游有意精简，请在后台点击「手动触发同步」强制对账",
                to_delete.len(),
                ratio * 100.0
            ));
        }
    }

    let deleted_episodes = to_delete.len() as i32;

    if to_insert.is_empty() && subtitle_updates.is_empty() && to_delete.is_empty() {
        info!("增量 Diff 完成：无新增、字幕变更或失效资源");
        return Ok(SyncDiffStats {
            total_lines,
            ..Default::default()
        });
    }

    let deleted_work_ids: Vec<i64> = if to_delete.is_empty() {
        Vec::new()
    } else {
        sqlx::query_scalar(
            "SELECT DISTINCT f.work_id FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id WHERE sf.path_hash = ANY($1) AND f.work_id IS NOT NULL",
        )
        .bind(&to_delete)
        .fetch_all(&mut *tx)
        .await
        .context("查询被删除媒体对应作品失败")?
    };
    let mut new_folders_count = 0_i32;
    let mut touched_folder_ids: HashSet<i64> = HashSet::new();
    let mut inserted_file_folder_ids: HashSet<i64> = HashSet::new();
    let mut inserted_file_path_hashes: Vec<i64> = Vec::new();

    if !to_insert.is_empty() {
        let mut previous = HashMap::new();
        let mut links = HashMap::new();
        for chunk in to_insert.chunks(batch_size.clamp(500, 5000)) {
            let hashes: Vec<_> = chunk.iter().map(|r| r.path_hash).collect();
            let old = previous_files(&mut tx, &hashes).await?;
            links.extend(local_links(&mut tx, chunk, &old).await?);
            previous.extend(old);
        }
        let eligible = |r: &ParsedStrmRecord| {
            !previous
                .get(&r.path_hash)
                .is_some_and(|old| old.is_locked || old.manual_override)
        };
        let groups = group_links(to_insert.iter(), &links);
        let manual_roots: HashSet<_> = to_insert
            .iter()
            .filter_map(|r| {
                let link = links.get(&r.path_hash)?;
                (link.lock_folder
                    && groups.get(r.root_dir.as_str()).and_then(|g| g.1) == link.work_id)
                    .then_some(r.root_dir.as_str())
            })
            .collect();
        let unique_folders: Vec<_> =
            folder_representatives(to_insert.iter().filter(|r| eligible(r)))
                .into_values()
                .collect();
        let mut root_to_folder_id = HashMap::with_capacity(unique_folders.len());
        let mut work_by_root = HashMap::new();
        for chunk in unique_folders.chunks(batch_size.clamp(500, 5000)) {
            let folders: Vec<_> = chunk.iter().map(|r| serde_json::json!({
                "root_dir": r.root_dir, "raw_folder_name": r.raw_folder_name, "clean_title": r.clean_title,
                "year": r.year, "media_type": r.inferred_media_type, "category": r.inferred_category,
                "tmdb_id": r.tmdb_id, "en_title": r.en_title, "imdb_id": r.imdb_id,
                "work_id": groups.get(r.root_dir.as_str()).and_then(|g| g.1),
                "manual_lock": manual_roots.contains(r.root_dir.as_str()),
            })).collect();
            let rows: Vec<(i64, String, bool, Option<i64>)> = sqlx::query_as(
                r#"INSERT INTO sync_folders (root_dir, raw_folder_name, clean_title, year,
                       inferred_media_type, category, parsed_tmdb_id, en_title, parsed_imdb_id,
                       parse_version, work_id, scrape_state, is_locked)
                   SELECT x.root_dir, left(x.raw_folder_name, 255), left(x.clean_title, 255), x.year,
                       x.media_type, x.category, x.tmdb_id, left(x.en_title, 255), x.imdb_id, 1, x.work_id,
                       CASE WHEN x.work_id IS NULL THEN 'pending'
                            WHEN w.metadata_source = 'local' THEN 'local_verified'
                            ELSE 'verified' END, x.manual_lock
                   FROM jsonb_to_recordset($1::jsonb) AS x(root_dir text, raw_folder_name text,
                       clean_title text, year int, media_type text, category text, tmdb_id int,
                       en_title text, imdb_id text, work_id bigint, manual_lock boolean)
                   LEFT JOIN media_works w ON w.id = x.work_id
                   ON CONFLICT (root_dir) DO UPDATE SET
                       raw_folder_name = CASE WHEN sync_folders.is_locked THEN sync_folders.raw_folder_name ELSE EXCLUDED.raw_folder_name END,
                       clean_title = CASE WHEN sync_folders.is_locked THEN sync_folders.clean_title ELSE EXCLUDED.clean_title END,
                       year = CASE WHEN sync_folders.is_locked THEN sync_folders.year ELSE EXCLUDED.year END,
                       inferred_media_type = CASE WHEN sync_folders.is_locked THEN sync_folders.inferred_media_type ELSE EXCLUDED.inferred_media_type END,
                       category = CASE WHEN sync_folders.is_locked THEN sync_folders.category ELSE EXCLUDED.category END,
                       parsed_tmdb_id = CASE WHEN sync_folders.is_locked THEN sync_folders.parsed_tmdb_id
                           WHEN $2 OR EXCLUDED.work_id IS DISTINCT FROM sync_folders.work_id THEN EXCLUDED.parsed_tmdb_id
                           ELSE COALESCE(EXCLUDED.parsed_tmdb_id, sync_folders.parsed_tmdb_id) END,
                       en_title = CASE WHEN sync_folders.is_locked THEN sync_folders.en_title ELSE EXCLUDED.en_title END,
                       parsed_imdb_id = CASE WHEN sync_folders.is_locked THEN sync_folders.parsed_imdb_id ELSE EXCLUDED.parsed_imdb_id END,
                       parse_version = CASE WHEN sync_folders.is_locked THEN sync_folders.parse_version ELSE 1 END,
                       work_id = CASE WHEN sync_folders.is_locked THEN sync_folders.work_id
                           ELSE EXCLUDED.work_id END,
                       is_locked = sync_folders.is_locked OR EXCLUDED.is_locked,
                       scrape_state = CASE
                           WHEN sync_folders.is_locked THEN sync_folders.scrape_state
                           WHEN EXCLUDED.work_id IS NOT NULL THEN EXCLUDED.scrape_state
                           WHEN $2 OR sync_folders.work_id IS NOT NULL THEN 'pending'
                           WHEN sync_folders.scrape_state IN ('conflict', 'failed')
                             AND (sync_folders.clean_title, sync_folders.year) IS DISTINCT FROM (EXCLUDED.clean_title, EXCLUDED.year) THEN 'pending'
                           ELSE sync_folders.scrape_state END,
                       conflict_reason = CASE WHEN NOT sync_folders.is_locked AND ($2 OR sync_folders.work_id IS NOT NULL OR EXCLUDED.work_id IS NOT NULL
                           OR (sync_folders.scrape_state IN ('conflict', 'failed') AND (sync_folders.clean_title, sync_folders.year)
                           IS DISTINCT FROM (EXCLUDED.clean_title, EXCLUDED.year))) THEN NULL ELSE sync_folders.conflict_reason END,
                       retry_count = CASE WHEN NOT sync_folders.is_locked AND ($2 OR sync_folders.work_id IS NOT NULL OR EXCLUDED.work_id IS NOT NULL
                           OR (sync_folders.scrape_state IN ('conflict', 'failed') AND (sync_folders.clean_title, sync_folders.year)
                           IS DISTINCT FROM (EXCLUDED.clean_title, EXCLUDED.year))) THEN 0 ELSE sync_folders.retry_count END,
                       next_retry_at = CASE WHEN NOT sync_folders.is_locked AND ($2 OR sync_folders.work_id IS NOT NULL OR EXCLUDED.work_id IS NOT NULL
                           OR (sync_folders.scrape_state IN ('conflict', 'failed') AND (sync_folders.clean_title, sync_folders.year)
                           IS DISTINCT FROM (EXCLUDED.clean_title, EXCLUDED.year))) THEN NULL ELSE sync_folders.next_retry_at END,
                       updated_at = NOW()
                   RETURNING id, root_dir, (xmax = 0), work_id"#,
            ).bind(serde_json::json!(folders)).bind(reparse)
                .fetch_all(&mut *tx).await.context("批量 UPSERT sync_folders 失败")?;
            for (id, root, inserted, work_id) in rows {
                if inserted {
                    new_folders_count += 1;
                    // 新目录经本地识别缓存直接归并到已有作品时，同样需要推进作品 updated_at 并补齐新分集元数据
                    if work_id.is_some() {
                        touched_folder_ids.insert(id);
                    }
                } else {
                    touched_folder_ids.insert(id);
                }
                work_by_root.insert(root.clone(), work_id);
                root_to_folder_id.insert(root, id);
            }
        }

        let work_by_root = work_by_root
            .iter()
            .map(|(root, work)| (root.as_str(), *work))
            .collect();
        let dated = dated_episode_numbers(
            &mut tx,
            &to_insert,
            &work_by_root,
            &previous,
            &links,
            !reparse,
            &[],
        )
        .await?;

        for chunk in to_insert.chunks(batch_size.clamp(500, 5000)) {
            let files: Vec<_> = chunk.iter().filter(|r| eligible(r)).filter_map(|r| {
                let folder = root_to_folder_id.get(&r.root_dir)?;
                let link = links.get(&r.path_hash);
                let (season, episode) = dated.get(&r.path_hash).copied()
                    .unwrap_or_else(|| adjusted_numbers(r, link));
                Some(serde_json::json!({
                    "folder_id": folder, "season": season, "episode": episode, "alist_path": r.alist_path,
                    "path_hash": r.path_hash, "file_name": r.file_name, "container": r.container,
                    "version_tag": r.version_tag, "priority_score": r.priority_score, "air_date": r.air_date,
                    "sub_title": r.sub_title, "is_special": r.is_special,
                    "manual_override": link.is_some_and(|l| l.manual),
                }))
            }).collect();
            let inserted: Vec<(i64, i64)> = sqlx::query_as(
                r#"INSERT INTO sync_files (folder_id, season_number, episode_number, alist_path,
                       path_hash, file_name, container, version_tag, priority_score, air_date, sub_title,
                       is_special, manual_override)
                   SELECT folder_id, season, episode, alist_path, path_hash, left(file_name, 512),
                       container, left(version_tag, 128), priority_score, air_date, left(sub_title, 255),
                       is_special, manual_override
                   FROM jsonb_to_recordset($1::jsonb) AS x(folder_id bigint, season int, episode int,
                       alist_path text, path_hash bigint, file_name text, container text, version_tag text,
                       priority_score int, air_date text, sub_title text, is_special bool, manual_override bool)
                   ON CONFLICT (path_hash) DO UPDATE SET
                       folder_id = EXCLUDED.folder_id, season_number = EXCLUDED.season_number,
                       episode_number = EXCLUDED.episode_number, version_tag = EXCLUDED.version_tag,
                       priority_score = EXCLUDED.priority_score, air_date = EXCLUDED.air_date,
                       sub_title = EXCLUDED.sub_title, is_special = EXCLUDED.is_special,
                       manual_override = EXCLUDED.manual_override, updated_at = NOW()
                   WHERE $2 AND NOT sync_files.manual_override
                   RETURNING folder_id, path_hash"#,
            ).bind(serde_json::json!(files)).bind(reparse)
                .fetch_all(&mut *tx).await.context("批量 UPSERT sync_files 失败")?;
            for (fid, ph) in inserted {
                inserted_file_folder_ids.insert(fid);
                if !reparse {
                    inserted_file_path_hashes.push(ph);
                }
            }
        }
    }

    // 同步已有视频的字幕变化，包括字幕新增、替换及移除。
    for chunk in subtitle_updates.chunks(batch_size.max(500)) {
        sqlx::query(
            r#"
            UPDATE sync_files sf SET subtitles = updates.paths
            FROM (
                SELECT data.path_hash,
                       ARRAY(SELECT jsonb_array_elements_text(data.subtitles)) AS paths
                FROM jsonb_to_recordset($1::jsonb) AS data(path_hash bigint, subtitles jsonb)
            ) updates
            WHERE sf.path_hash = updates.path_hash AND sf.subtitles IS DISTINCT FROM updates.paths
        "#,
        )
        .bind(serde_json::json!(chunk))
        .execute(&mut *tx)
        .await
        .context("批量更新外挂字幕失败")?;
    }

    if !to_delete.is_empty() {
        sqlx::query(
            r#"INSERT INTO recognition_cache (cache_kind, lookup_key, media_type, work_id)
                       SELECT 'path_snapshot', sf.path_hash::text, w.media_type, w.id
                       FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id
                       JOIN media_works w ON w.id = f.work_id WHERE sf.path_hash = ANY($1)
                       ON CONFLICT (cache_kind, lookup_key, media_type)
                       DO UPDATE SET work_id = EXCLUDED.work_id, updated_at = NOW()"#,
        )
        .bind(&to_delete)
        .execute(&mut *tx)
        .await?;
        for chunk in to_delete.chunks(10_000) {
            sqlx::query(
                r#"DELETE FROM sync_files sf USING sync_folders f
                           WHERE sf.folder_id = f.id AND sf.path_hash = ANY($1)
                             AND (NOT $2 OR (NOT f.is_locked AND NOT sf.manual_override
                                  AND sf.priority_override IS NULL))"#,
            )
            .bind(chunk)
            .bind(reparse)
            .execute(&mut *tx)
            .await
            .context("批量清理失效 sync_files 失败")?;
        }
    }

    if reparse || !to_delete.is_empty() {
        // 清理已没有任何物理文件的空 sync_folders（media_works 及其元数据缓存保留不删）
        sqlx::query(
            r#"
            DELETE FROM sync_folders f
            WHERE NOT f.is_locked AND NOT EXISTS (
                SELECT 1 FROM sync_files sf WHERE sf.folder_id = f.id
            )
            "#,
        )
        .execute(&mut *tx)
        .await
        .context("清理孤儿 sync_folders 失败")?;
    }

    // 查出已绑定 work_id 且本次确实新增了视频文件的老目录：
    // 1) 推进对应正式作品的 updated_at，使海报墙“更新时间”与 Emby DateLastContentAdded 真实反映追更/新增版本源
    // 2) 通知刮削器增量补齐新集元数据
    let mut updated_folder_ids = Vec::new();
    let active_touched_folder_ids =
        select_folders_with_inserted_files(&touched_folder_ids, &inserted_file_folder_ids);
    if !reparse && !active_touched_folder_ids.is_empty() {
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            r#"
            SELECT f.id, f.work_id
            FROM sync_folders f
            WHERE f.id = ANY($1)
              AND f.work_id IS NOT NULL
              AND f.is_ignored = FALSE
            "#,
        )
        .bind(&active_touched_folder_ids)
        .fetch_all(&mut *tx)
        .await
        .context("查询待补齐分集的已绑定目录失败")?;

        for (fid, _wid) in rows {
            updated_folder_ids.push(fid);
        }

        // 策略 A：仅当本次新增文件带来了该作品下此前不存在的 (season_number, episode_number) 新集时，
        // 才推进 media_works.updated_at，避免老剧/老电影洗版或补多版本将旧作品顶上首页。
        if !inserted_file_path_hashes.is_empty() {
            sqlx::query(
                r#"
                UPDATE media_works SET updated_at = NOW()
                WHERE id IN (
                    SELECT DISTINCT f.work_id
                    FROM sync_files sf_new
                    JOIN sync_folders f ON f.id = sf_new.folder_id
                    WHERE sf_new.path_hash = ANY($1)
                      AND f.work_id IS NOT NULL
                      AND f.is_ignored = FALSE
                      AND NOT EXISTS (
                          SELECT 1
                          FROM sync_files sf_old
                          JOIN sync_folders f_old ON f_old.id = sf_old.folder_id
                          WHERE f_old.work_id = f.work_id
                            AND f_old.is_ignored = FALSE
                            AND sf_old.season_number = sf_new.season_number
                            AND sf_old.episode_number = sf_new.episode_number
                            AND NOT (sf_old.path_hash = ANY($1))
                      )
                )
                "#,
            )
            .bind(&inserted_file_path_hashes)
            .execute(&mut *tx)
            .await
            .context("推进新增分集作品的 updated_at 失败")?;
        }
    }

    tx.commit().await.context("提交同步事务失败")?;

    Ok(SyncDiffStats {
        total_lines,
        added_episodes,
        deleted_episodes,
        new_media_items: new_folders_count,
        updated_folder_ids,
        deleted_work_ids,
    })
}

/// 流式分桶同步会话：将全量对账拆分为“按目录桶逐批 UPSERT + PG 临时表反连接删旧”，
/// 避免在 Rust 内存中常驻全库 `existing_rows`/`current_set` 及全量 `ParsedStrmRecord`。
pub(super) struct SyncStreamSession<'a> {
    tx: sqlx::Transaction<'a, sqlx::Postgres>,
    batch_size: usize,
    force: bool,
    reparse: bool,
    truncated: bool,
    existing_count: usize,
    total_valid_records: usize,
    added_episodes: i32,
    new_folders_count: i32,
    touched_folder_ids: HashSet<i64>,
    inserted_file_folder_ids: HashSet<i64>,
    inserted_file_path_hashes: Vec<i64>,
}

impl<'a> SyncStreamSession<'a> {
    pub(super) async fn begin(
        db: &'a PgPool,
        batch_size: usize,
        force: bool,
        reparse: bool,
        truncated: bool,
    ) -> Result<Self> {
        let mut tx = db.begin().await.context("开启同步事务失败")?;
        let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_files")
            .fetch_one(&mut *tx)
            .await
            .context("查询现有 sync_files 总数失败")?;
        sqlx::query(
            "CREATE TEMP TABLE sync_seen_hashes (path_hash BIGINT PRIMARY KEY) ON COMMIT DROP",
        )
        .execute(&mut *tx)
        .await
        .context("创建流式同步临时对账表失败")?;

        Ok(Self {
            tx,
            batch_size: batch_size.clamp(500, 5000),
            force,
            reparse,
            truncated,
            existing_count: existing_count.max(0) as usize,
            total_valid_records: 0,
            added_episodes: 0,
            new_folders_count: 0,
            touched_folder_ids: HashSet::new(),
            inserted_file_folder_ids: HashSet::new(),
            inserted_file_path_hashes: Vec::new(),
        })
    }

    pub(super) async fn process_bucket(&mut self, records: Vec<ParsedStrmRecord>) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        self.total_valid_records += records.len();

        let bucket_hashes: Vec<i64> = records.iter().map(|r| r.path_hash).collect();
        for chunk in bucket_hashes.chunks(10_000) {
            sqlx::query(
                "INSERT INTO sync_seen_hashes (path_hash) SELECT UNNEST($1::bigint[]) ON CONFLICT DO NOTHING",
            )
            .bind(chunk)
            .execute(&mut *self.tx)
            .await
            .context("写入流式对账临时表失败")?;
        }

        let mut existing_sub_digests: HashMap<i64, i64> = HashMap::new();
        for chunk in bucket_hashes.chunks(10_000) {
            let rows: Vec<(i64, i64)> = sqlx::query_as(
                r#"
                SELECT path_hash,
                       CASE
                           WHEN cardinality(subtitles) IS NULL OR cardinality(subtitles) = 0 THEN 0::bigint
                           ELSE ('x' || encode(substr(sha256(convert_to(array_to_string(subtitles, E'\n'), 'UTF8')), 1, 8), 'hex'))::bit(64)::bigint
                       END AS sub_digest
                FROM sync_files
                WHERE path_hash = ANY($1)
                "#,
            )
            .bind(chunk)
            .fetch_all(&mut *self.tx)
            .await
            .context("查询桶内现有 sync_files 摘要失败")?;
            existing_sub_digests.extend(rows);
        }
        drop(bucket_hashes);

        let mut subtitle_updates: Vec<serde_json::Value> = Vec::new();
        for r in &records {
            let existing_digest = existing_sub_digests.get(&r.path_hash).copied();
            if subtitle_digest_changed(existing_digest, &r.subtitles)
                || (existing_digest.is_none() && !r.subtitles.is_empty())
            {
                subtitle_updates.push(serde_json::json!({
                    "path_hash": r.path_hash,
                    "subtitles": r.subtitles,
                }));
            }
        }

        self.added_episodes += records
            .iter()
            .filter(|r| !existing_sub_digests.contains_key(&r.path_hash))
            .count() as i32;
        let reparse = self.reparse;
        let to_insert: Vec<ParsedStrmRecord> = records
            .into_iter()
            .filter(|r| reparse || !existing_sub_digests.contains_key(&r.path_hash))
            .collect();
        drop(existing_sub_digests);

        if !to_insert.is_empty() {
            let mut previous = HashMap::new();
            let mut links = HashMap::new();
            for chunk in to_insert.chunks(self.batch_size) {
                let hashes: Vec<_> = chunk.iter().map(|r| r.path_hash).collect();
                let old = previous_files(&mut self.tx, &hashes).await?;
                links.extend(local_links(&mut self.tx, chunk, &old).await?);
                previous.extend(old);
            }
            let eligible = |r: &ParsedStrmRecord| {
                !previous
                    .get(&r.path_hash)
                    .is_some_and(|old| old.is_locked || old.manual_override)
            };
            let groups = group_links(to_insert.iter(), &links);
            let manual_roots: HashSet<_> = to_insert
                .iter()
                .filter_map(|r| {
                    let link = links.get(&r.path_hash)?;
                    (link.lock_folder
                        && groups.get(r.root_dir.as_str()).and_then(|g| g.1) == link.work_id)
                        .then_some(r.root_dir.as_str())
                })
                .collect();
            let unique_folders: Vec<_> =
                folder_representatives(to_insert.iter().filter(|r| eligible(r)))
                    .into_values()
                    .collect();
            let mut root_to_folder_id = HashMap::with_capacity(unique_folders.len());
            let mut work_by_root = HashMap::new();
            for chunk in unique_folders.chunks(self.batch_size) {
                let folders: Vec<_> = chunk.iter().map(|r| serde_json::json!({
                    "root_dir": r.root_dir, "raw_folder_name": r.raw_folder_name, "clean_title": r.clean_title,
                    "year": r.year, "media_type": r.inferred_media_type, "category": r.inferred_category,
                    "tmdb_id": r.tmdb_id, "en_title": r.en_title, "imdb_id": r.imdb_id,
                    "work_id": groups.get(r.root_dir.as_str()).and_then(|g| g.1),
                    "manual_lock": manual_roots.contains(r.root_dir.as_str()),
                })).collect();
                let rows: Vec<(i64, String, bool, Option<i64>)> = sqlx::query_as(
                    r#"INSERT INTO sync_folders (root_dir, raw_folder_name, clean_title, year,
                           inferred_media_type, category, parsed_tmdb_id, en_title, parsed_imdb_id,
                           parse_version, work_id, scrape_state, is_locked)
                       SELECT x.root_dir, left(x.raw_folder_name, 255), left(x.clean_title, 255), x.year,
                           x.media_type, x.category, x.tmdb_id, left(x.en_title, 255), x.imdb_id, 1, x.work_id,
                           CASE WHEN x.work_id IS NULL THEN 'pending'
                                WHEN w.metadata_source = 'local' THEN 'local_verified'
                                ELSE 'verified' END, x.manual_lock
                       FROM jsonb_to_recordset($1::jsonb) AS x(root_dir text, raw_folder_name text,
                           clean_title text, year int, media_type text, category text, tmdb_id int,
                           en_title text, imdb_id text, work_id bigint, manual_lock boolean)
                       LEFT JOIN media_works w ON w.id = x.work_id
                       ON CONFLICT (root_dir) DO UPDATE SET
                           raw_folder_name = CASE WHEN sync_folders.is_locked THEN sync_folders.raw_folder_name ELSE EXCLUDED.raw_folder_name END,
                           clean_title = CASE WHEN sync_folders.is_locked THEN sync_folders.clean_title ELSE EXCLUDED.clean_title END,
                           year = CASE WHEN sync_folders.is_locked THEN sync_folders.year ELSE EXCLUDED.year END,
                           inferred_media_type = CASE WHEN sync_folders.is_locked THEN sync_folders.inferred_media_type ELSE EXCLUDED.inferred_media_type END,
                           category = CASE WHEN sync_folders.is_locked THEN sync_folders.category ELSE EXCLUDED.category END,
                           parsed_tmdb_id = CASE WHEN sync_folders.is_locked THEN sync_folders.parsed_tmdb_id
                               WHEN $2 OR EXCLUDED.work_id IS DISTINCT FROM sync_folders.work_id THEN EXCLUDED.parsed_tmdb_id
                               ELSE COALESCE(EXCLUDED.parsed_tmdb_id, sync_folders.parsed_tmdb_id) END,
                           en_title = CASE WHEN sync_folders.is_locked THEN sync_folders.en_title ELSE EXCLUDED.en_title END,
                           parsed_imdb_id = CASE WHEN sync_folders.is_locked THEN sync_folders.parsed_imdb_id ELSE EXCLUDED.parsed_imdb_id END,
                           parse_version = CASE WHEN sync_folders.is_locked THEN sync_folders.parse_version ELSE 1 END,
                           work_id = CASE WHEN sync_folders.is_locked THEN sync_folders.work_id
                               ELSE EXCLUDED.work_id END,
                           is_locked = sync_folders.is_locked OR EXCLUDED.is_locked,
                           scrape_state = CASE
                               WHEN sync_folders.is_locked THEN sync_folders.scrape_state
                               WHEN EXCLUDED.work_id IS NOT NULL THEN EXCLUDED.scrape_state
                               WHEN $2 OR sync_folders.work_id IS NOT NULL THEN 'pending'
                               WHEN sync_folders.scrape_state IN ('conflict', 'failed')
                                 AND (sync_folders.clean_title, sync_folders.year) IS DISTINCT FROM (EXCLUDED.clean_title, EXCLUDED.year) THEN 'pending'
                               ELSE sync_folders.scrape_state END,
                           conflict_reason = CASE WHEN NOT sync_folders.is_locked AND ($2 OR sync_folders.work_id IS NOT NULL OR EXCLUDED.work_id IS NOT NULL
                               OR (sync_folders.scrape_state IN ('conflict', 'failed') AND (sync_folders.clean_title, sync_folders.year)
                               IS DISTINCT FROM (EXCLUDED.clean_title, EXCLUDED.year))) THEN NULL ELSE sync_folders.conflict_reason END,
                           retry_count = CASE WHEN NOT sync_folders.is_locked AND ($2 OR sync_folders.work_id IS NOT NULL OR EXCLUDED.work_id IS NOT NULL
                               OR (sync_folders.scrape_state IN ('conflict', 'failed') AND (sync_folders.clean_title, sync_folders.year)
                               IS DISTINCT FROM (EXCLUDED.clean_title, EXCLUDED.year))) THEN 0 ELSE sync_folders.retry_count END,
                           next_retry_at = CASE WHEN NOT sync_folders.is_locked AND ($2 OR sync_folders.work_id IS NOT NULL OR EXCLUDED.work_id IS NOT NULL
                               OR (sync_folders.scrape_state IN ('conflict', 'failed') AND (sync_folders.clean_title, sync_folders.year)
                               IS DISTINCT FROM (EXCLUDED.clean_title, EXCLUDED.year))) THEN NULL ELSE sync_folders.next_retry_at END,
                           updated_at = NOW()
                       RETURNING id, root_dir, (xmax = 0), work_id"#,
                )
                .bind(serde_json::json!(folders))
                .bind(reparse)
                .fetch_all(&mut *self.tx)
                .await
                .context("批量 UPSERT sync_folders 失败")?;
                for (id, root, inserted, work_id) in rows {
                    if inserted {
                        self.new_folders_count += 1;
                        if work_id.is_some() {
                            self.touched_folder_ids.insert(id);
                        }
                    } else {
                        self.touched_folder_ids.insert(id);
                    }
                    work_by_root.insert(root.clone(), work_id);
                    root_to_folder_id.insert(root, id);
                }
            }

            let work_by_root = work_by_root
                .iter()
                .map(|(root, work)| (root.as_str(), *work))
                .collect();
            let dated = dated_episode_numbers(
                &mut self.tx,
                &to_insert,
                &work_by_root,
                &previous,
                &links,
                !reparse,
                &[],
            )
            .await?;

            for chunk in to_insert.chunks(self.batch_size) {
                let files: Vec<_> = chunk.iter().filter(|r| eligible(r)).filter_map(|r| {
                    let folder = root_to_folder_id.get(&r.root_dir)?;
                    let link = links.get(&r.path_hash);
                    let (season, episode) = dated.get(&r.path_hash).copied()
                        .unwrap_or_else(|| adjusted_numbers(r, link));
                    Some(serde_json::json!({
                        "folder_id": folder, "season": season, "episode": episode, "alist_path": r.alist_path,
                        "path_hash": r.path_hash, "file_name": r.file_name, "container": r.container,
                        "version_tag": r.version_tag, "priority_score": r.priority_score, "air_date": r.air_date,
                        "sub_title": r.sub_title, "is_special": r.is_special,
                        "manual_override": link.is_some_and(|l| l.manual),
                    }))
                }).collect();
                let inserted: Vec<(i64, i64)> = sqlx::query_as(
                    r#"INSERT INTO sync_files (folder_id, season_number, episode_number, alist_path,
                           path_hash, file_name, container, version_tag, priority_score, air_date, sub_title,
                           is_special, manual_override)
                       SELECT folder_id, season, episode, alist_path, path_hash, left(file_name, 512),
                           container, left(version_tag, 128), priority_score, air_date, left(sub_title, 255),
                           is_special, manual_override
                       FROM jsonb_to_recordset($1::jsonb) AS x(folder_id bigint, season int, episode int,
                           alist_path text, path_hash bigint, file_name text, container text, version_tag text,
                           priority_score int, air_date text, sub_title text, is_special bool, manual_override bool)
                       ON CONFLICT (path_hash) DO UPDATE SET
                           folder_id = EXCLUDED.folder_id, season_number = EXCLUDED.season_number,
                           episode_number = EXCLUDED.episode_number, version_tag = EXCLUDED.version_tag,
                           priority_score = EXCLUDED.priority_score, air_date = EXCLUDED.air_date,
                           sub_title = EXCLUDED.sub_title, is_special = EXCLUDED.is_special,
                           manual_override = EXCLUDED.manual_override, updated_at = NOW()
                       WHERE $2 AND NOT sync_files.manual_override
                       RETURNING folder_id, path_hash"#,
                )
                .bind(serde_json::json!(files))
                .bind(reparse)
                .fetch_all(&mut *self.tx)
                .await
                .context("批量 UPSERT sync_files 失败")?;
                for (fid, ph) in inserted {
                    self.inserted_file_folder_ids.insert(fid);
                    if !reparse {
                        self.inserted_file_path_hashes.push(ph);
                    }
                }
            }
        }

        for chunk in subtitle_updates.chunks(self.batch_size) {
            sqlx::query(
                r#"
                UPDATE sync_files sf SET subtitles = updates.paths
                FROM (
                    SELECT data.path_hash,
                           ARRAY(SELECT jsonb_array_elements_text(data.subtitles)) AS paths
                    FROM jsonb_to_recordset($1::jsonb) AS data(path_hash bigint, subtitles jsonb)
                ) updates
                WHERE sf.path_hash = updates.path_hash AND sf.subtitles IS DISTINCT FROM updates.paths
                "#,
            )
            .bind(serde_json::json!(chunk))
            .execute(&mut *self.tx)
            .await
            .context("批量更新外挂字幕失败")?;
        }

        drop(to_insert);
        drop(subtitle_updates);
        crate::state::trim_process_memory();
        Ok(())
    }

    pub(super) async fn finish(mut self, total_lines: i32) -> Result<SyncDiffStats> {
        if self.truncated {
            warn!(
                total_lines,
                "索引因 SYNC_MAX_LINES_LIMIT 行数上限截断，已跳过失效片源删除对账"
            );
        }

        if self.existing_count > 0 && self.total_valid_records == 0 {
            return Err(anyhow!(
                "安全熔断：本次解析出 0 条有效视频，拒绝清空现有 {} 条记录",
                self.existing_count
            ));
        }

        let to_delete: Vec<i64> = if self.truncated {
            Vec::new()
        } else {
            sqlx::query_scalar(
                r#"
                SELECT sf.path_hash
                FROM sync_files sf
                JOIN sync_folders f ON f.id = sf.folder_id
                LEFT JOIN sync_seen_hashes s ON s.path_hash = sf.path_hash
                WHERE s.path_hash IS NULL
                  AND (NOT $1 OR (NOT f.is_locked AND NOT sf.manual_override AND sf.priority_override IS NULL))
                "#,
            )
            .bind(self.reparse)
            .fetch_all(&mut *self.tx)
            .await
            .context("查询待清理失效 sync_files 失败")?
        };

        if !self.force && !self.reparse && self.existing_count > 0 && to_delete.len() > 100 {
            let ratio = to_delete.len() as f64 / self.existing_count as f64;
            if ratio > 0.15 {
                return Err(anyhow!(
                    "安全熔断：自动同步检测到待移除 {} 条记录（占比 {:.1}% > 15%），已中止以防上游残缺误删；若确认上游有意精简，请在后台点击「手动触发同步」强制对账",
                    to_delete.len(),
                    ratio * 100.0
                ));
            }
        }

        let deleted_episodes = to_delete.len() as i32;

        let mut deleted_work_set: HashSet<i64> = HashSet::new();
        for chunk in to_delete.chunks(10_000) {
            let ids: Vec<i64> = sqlx::query_scalar(
                "SELECT DISTINCT f.work_id FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id WHERE sf.path_hash = ANY($1) AND f.work_id IS NOT NULL",
            )
            .bind(chunk)
            .fetch_all(&mut *self.tx)
            .await
            .context("查询被删除媒体对应作品失败")?;
            deleted_work_set.extend(ids);
        }
        let deleted_work_ids: Vec<i64> = deleted_work_set.into_iter().collect();

        if !to_delete.is_empty() {
            for chunk in to_delete.chunks(10_000) {
                sqlx::query(
                    r#"INSERT INTO recognition_cache (cache_kind, lookup_key, media_type, work_id)
                       SELECT 'path_snapshot', sf.path_hash::text, w.media_type, w.id
                       FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id
                       JOIN media_works w ON w.id = f.work_id WHERE sf.path_hash = ANY($1)
                       ON CONFLICT (cache_kind, lookup_key, media_type)
                       DO UPDATE SET work_id = EXCLUDED.work_id, updated_at = NOW()"#,
                )
                .bind(chunk)
                .execute(&mut *self.tx)
                .await?;
            }
            for chunk in to_delete.chunks(10_000) {
                sqlx::query(
                    r#"DELETE FROM sync_files sf USING sync_folders f
                       WHERE sf.folder_id = f.id AND sf.path_hash = ANY($1)
                         AND (NOT $2 OR (NOT f.is_locked AND NOT sf.manual_override
                              AND sf.priority_override IS NULL))"#,
                )
                .bind(chunk)
                .bind(self.reparse)
                .execute(&mut *self.tx)
                .await
                .context("批量清理失效 sync_files 失败")?;
            }
        }

        if self.reparse || !to_delete.is_empty() {
            sqlx::query(
                r#"
                DELETE FROM sync_folders f
                WHERE NOT f.is_locked AND NOT EXISTS (
                    SELECT 1 FROM sync_files sf WHERE sf.folder_id = f.id
                )
                "#,
            )
            .execute(&mut *self.tx)
            .await
            .context("清理孤儿 sync_folders 失败")?;
        }

        let mut updated_folder_ids = Vec::new();
        let active_touched_folder_ids = select_folders_with_inserted_files(
            &self.touched_folder_ids,
            &self.inserted_file_folder_ids,
        );
        if !self.reparse && !active_touched_folder_ids.is_empty() {
            let rows: Vec<(i64, i64)> = sqlx::query_as(
                r#"
                SELECT f.id, f.work_id
                FROM sync_folders f
                WHERE f.id = ANY($1)
                  AND f.work_id IS NOT NULL
                  AND f.is_ignored = FALSE
                "#,
            )
            .bind(&active_touched_folder_ids)
            .fetch_all(&mut *self.tx)
            .await
            .context("查询待补齐分集的已绑定目录失败")?;

            for (fid, _wid) in rows {
                updated_folder_ids.push(fid);
            }

            // 策略 A：仅当本次新增文件带来了该作品下此前不存在的 (season_number, episode_number) 新集时，
            // 才推进 media_works.updated_at，避免老剧/老电影洗版或补多版本将旧作品顶上首页。
            if !self.inserted_file_path_hashes.is_empty() {
                sqlx::query(
                    r#"
                    UPDATE media_works SET updated_at = NOW()
                    WHERE id IN (
                        SELECT DISTINCT f.work_id
                        FROM sync_files sf_new
                        JOIN sync_folders f ON f.id = sf_new.folder_id
                        WHERE sf_new.path_hash = ANY($1)
                          AND f.work_id IS NOT NULL
                          AND f.is_ignored = FALSE
                          AND NOT EXISTS (
                              SELECT 1
                              FROM sync_files sf_old
                              JOIN sync_folders f_old ON f_old.id = sf_old.folder_id
                              WHERE f_old.work_id = f.work_id
                                AND f_old.is_ignored = FALSE
                                AND sf_old.season_number = sf_new.season_number
                                AND sf_old.episode_number = sf_new.episode_number
                                AND NOT (sf_old.path_hash = ANY($1))
                          )
                    )
                    "#,
                )
                .bind(&self.inserted_file_path_hashes)
                .execute(&mut *self.tx)
                .await
                .context("推进新增分集作品的 updated_at 失败")?;
            }
        }

        self.tx.commit().await.context("提交同步事务失败")?;

        Ok(SyncDiffStats {
            total_lines,
            added_episodes: self.added_episodes,
            deleted_episodes,
            new_media_items: self.new_folders_count,
            updated_folder_ids,
            deleted_work_ids,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        deduplicate_records, select_folders_with_inserted_files, subtitle_digest_changed,
        subtitles_digest,
    };
    use crate::sync::parser::ParsedStrmRecord;
    use std::collections::HashSet;

    fn sample_record(
        path_hash: i64,
        root_dir: &str,
        file_name: &str,
        priority_score: i32,
        tmdb_id: Option<i32>,
    ) -> ParsedStrmRecord {
        ParsedStrmRecord {
            alist_path: format!("/{root_dir}/{file_name}"),
            path_hash,
            root_dir: root_dir.to_string(),
            raw_folder_name: root_dir.to_string(),
            clean_title: "Test".to_string(),
            year: Some(2024),
            tmdb_id,
            inferred_media_type: "tv".to_string(),
            inferred_category: "电视剧".to_string(),
            season_number: 1,
            episode_number: 1,
            file_name: file_name.to_string(),
            container: "mkv".to_string(),
            version_tag: "1080P".to_string(),
            priority_score,
            has_noise_prefix: false,
            subtitles: vec![],
        }
    }

    #[test]
    fn deduplicate_records_keeps_highest_ranked_by_hash_and_logical_file() {
        let low = sample_record(1, "剧集/A", "E01.mkv", 10, None);
        let high_same_file = sample_record(2, "剧集/A", "E01.mkv", 50, Some(999));
        let low_same_hash = sample_record(2, "剧集/A", "E01.mkv", 5, None);
        let distinct = sample_record(3, "剧集/B", "E01.mkv", 20, None);

        let deduped = deduplicate_records(vec![low, high_same_file, low_same_hash, distinct]);
        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].path_hash, 2);
        assert_eq!(deduped[0].tmdb_id, Some(999));
        assert_eq!(deduped[0].priority_score, 50);
        assert_eq!(deduped[1].path_hash, 3);
    }

    #[test]
    fn subtitle_updates_include_only_actual_deltas() {
        let unchanged = vec!["/sub/en.srt".to_string()];
        let added = vec!["/sub/en.srt".to_string(), "/sub/zh.srt".to_string()];
        let digest = subtitles_digest(&unchanged);
        assert_eq!(subtitles_digest(&[]), 0);
        assert_ne!(digest, subtitles_digest(&added));
        assert!(!subtitle_digest_changed(Some(digest), &unchanged));
        assert!(subtitle_digest_changed(Some(digest), &added));
        assert!(subtitle_digest_changed(Some(digest), &[]));
        assert!(!subtitle_digest_changed(None, &added));
    }

    #[test]
    fn select_folders_with_inserted_files_filters_out_uninserted_folders() {
        let touched = HashSet::from([30, 10, 20]);
        let inserted = HashSet::from([20, 40, 10]);
        assert_eq!(
            select_folders_with_inserted_files(&touched, &inserted),
            vec![10, 20]
        );
        assert!(select_folders_with_inserted_files(&touched, &HashSet::new()).is_empty());
    }
}
