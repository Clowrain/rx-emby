use super::{compute_dir_key, encode_version_flags, physical_root_dir, FLAG_IS_SPECIAL, FLAG_MANUAL_OVERRIDE};
use crate::sync::parser::ParsedStrmRecord;
use super::recognizer::{apply_dir_shape_to_records, dir_shape_cache_key, words, Recognizer};
use anyhow::{anyhow, Context, Result};
#[cfg(test)]
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use xxhash_rust::xxh3::Xxh3;
use tracing::warn;

#[derive(Debug, Default, Clone)]
pub struct SyncDiffStats {
    pub total_lines: i32,
    pub added_episodes: i32,
    pub deleted_episodes: i32,
    pub new_media_items: i32,
    pub updated_folder_ids: Vec<i64>,
    pub deleted_work_ids: Vec<i64>,
    pub browse_changed: bool,
}

#[cfg(test)]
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

#[cfg(test)]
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

fn merge_duplicate_record(
    prev: &mut ParsedStrmRecord,
    incoming: ParsedStrmRecord,
    mut reviews: Option<&mut HashMap<i64, &'static str>>,
) {
    let prev_hash = prev.path_hash;
    let incoming_hash = incoming.path_hash;
    let tmdb_conflict = prev
        .tmdb_id
        .zip(incoming.tmdb_id)
        .is_some_and(|(a, b)| a != b);
    let imdb_conflict = prev
        .imdb_id
        .as_deref()
        .zip(incoming.imdb_id.as_deref())
        .is_some_and(|(a, b)| a != b);
    let external_id_conflict =
        prev.external_id_conflict || incoming.external_id_conflict || tmdb_conflict || imdb_conflict;
    let merged_tmdb = if tmdb_conflict
        || (prev.external_id_conflict && prev.tmdb_id.is_none())
        || (incoming.external_id_conflict && incoming.tmdb_id.is_none())
    {
        None
    } else {
        prev.tmdb_id.or(incoming.tmdb_id)
    };
    let merged_imdb = if imdb_conflict
        || (prev.external_id_conflict && prev.imdb_id.is_none())
        || (incoming.external_id_conflict && incoming.imdb_id.is_none())
    {
        None
    } else {
        prev.imdb_id.clone().or_else(|| incoming.imdb_id.clone())
    };

    let incoming_wins = (record_rank(&incoming), &incoming) > (record_rank(prev), &*prev);
    if incoming_wins {
        *prev = incoming;
    }
    prev.tmdb_id = merged_tmdb;
    prev.imdb_id = merged_imdb;
    prev.external_id_conflict = external_id_conflict;

    if let Some(reviews) = reviews.as_deref_mut() {
        let loser_hash = if incoming_wins { prev_hash } else { incoming_hash };
        let winner_hash = prev.path_hash;
        if loser_hash != winner_hash {
            if let Some(reason) = reviews.get(&loser_hash).copied() {
                reviews.entry(winner_hash).or_insert(reason);
            }
        }
        if tmdb_conflict || imdb_conflict {
            reviews.insert(winner_hash, "同目录存在多个外部 ID");
        } else if external_id_conflict {
            reviews
                .entry(winner_hash)
                .or_insert("同目录存在多个外部 ID");
        }
    }
}

pub(super) fn deduplicate_paths_with_reviews(
    records: Vec<ParsedStrmRecord>,
    mut reviews: Option<&mut HashMap<i64, &'static str>>,
) -> Vec<ParsedStrmRecord> {
    let mut slots = HashMap::<i64, usize>::new();
    let mut unique = Vec::with_capacity(records.len());
    for rec in records {
        match slots.entry(rec.path_hash) {
            std::collections::hash_map::Entry::Occupied(slot) => {
                merge_duplicate_record(&mut unique[*slot.get()], rec, reviews.as_deref_mut());
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(unique.len());
                unique.push(rec);
            }
        }
    }
    unique.sort_unstable_by_key(|rec| rec.path_hash);
    unique
}

#[cfg(test)]
pub(super) fn deduplicate_paths(records: Vec<ParsedStrmRecord>) -> Vec<ParsedStrmRecord> {
    deduplicate_paths_with_reviews(records, None)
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
/// 1. 相同物理 path_hash 聚合冲突外部 ID 并择优保留（优先带 tmdb_id、非 刮削失败/ 前缀、评分更高）
/// 2. 同逻辑目录同集数下末级文件名一致时聚合冲突外部 ID 并保留高权重版本
pub(super) fn deduplicate_records_with_reviews(
    records: Vec<ParsedStrmRecord>,
    mut reviews: Option<&mut HashMap<i64, &'static str>>,
) -> Vec<ParsedStrmRecord> {
    let records = deduplicate_paths_with_reviews(records, reviews.as_deref_mut());
    let mut seen_same_file: HashMap<u64, DedupSlot> = HashMap::with_capacity(records.len());
    let mut result: Vec<ParsedStrmRecord> = Vec::with_capacity(records.len());

    for rec in records {
        let fp = same_file_hash(&rec);
        let existing_same = seen_same_file.get(&fp).and_then(|slot| match slot {
            DedupSlot::One(idx) => is_same_logical_file(&result[*idx], &rec).then_some(*idx),
            DedupSlot::Many(indices) => indices
                .iter()
                .copied()
                .find(|&idx| is_same_logical_file(&result[idx], &rec)),
        });

        if let Some(existing_idx) = existing_same {
            merge_duplicate_record(&mut result[existing_idx], rec, reviews.as_deref_mut());
            continue;
        }

        let idx = result.len();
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

pub fn deduplicate_records(records: Vec<ParsedStrmRecord>) -> Vec<ParsedStrmRecord> {
    deduplicate_records_with_reviews(records, None)
}

#[derive(Debug, sqlx::FromRow)]
struct LocalLink {
    path_hash: i64,
    work_id: Option<i64>,
    rank: i32,
    target_tmdb_id: Option<i32>,
    target_year: Option<i32>,
    target_title: Option<String>,
    target_original: Option<String>,
    target_media_type: Option<String>,
    target_metadata_source: Option<String>,
    target_category: Option<String>,
    lock_folder: bool,
    season_override: Option<i32>,
    episode_offset: Option<i32>,
    manual: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct PreviousFile {
    path_hash: i64,
    folder_id: i64,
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
        r#"SELECT sf.path_hash, sf.folder_id, f.work_id, f.root_dir, f.clean_title, f.en_title, f.year::int,
                  f.parsed_tmdb_id, f.parsed_imdb_id, f.inferred_media_type, sf.season_number::int,
                  sf.episode_number::int, sf.version_tag, sf.priority_score::int, sf.air_date, sf.sub_title,
                  (sf.flags & 1) <> 0 AS is_special, f.is_locked, (sf.flags & 2) <> 0 AS manual_override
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
    empty_start: bool,
) -> Result<HashMap<i64, LocalLink>> {
    let input: Vec<_> = records
        .iter()
        .map(|r| {
            let prev = previous.get(&r.path_hash);
            let old_manual = prev.is_some_and(|old| {
                old.root_dir == r.root_dir && (old.is_locked || old.manual_override)
            });
            // 当新版识别规则修正了未锁定文件的 root_dir 或 clean_title 时，禁止继承旧的错绑 work_id / path_snapshot
            let identity_changed = prev.is_some_and(|old| {
                !old.is_locked
                    && !old.manual_override
                    && (old.root_dir != r.root_dir || old.clean_title != r.clean_title)
            });
            let old_work_id = if identity_changed {
                None
            } else {
                prev.and_then(|old| old.work_id)
            };
            serde_json::json!({
                "path_hash": r.path_hash,
                "key": r.path_hash.to_string(),
                "root_dir": r.root_dir,
                "dir_key": compute_dir_key(&r.root_dir),
                "title": r.clean_title,
                "english": r.en_title,
                "year": r.year,
                "media_type": r.inferred_media_type,
                "tmdb_id": r.tmdb_id,
                "old_work_id": old_work_id,
                "old_manual": old_manual,
                "allow_title_reuse": r.year.is_some() && super::recognizer::compute_parse_confidence(
                    &r.clean_title, r.year, r.en_title.as_deref(),
                ) > 1,
                "identity_changed": identity_changed,
            })
        })
        .collect();
    let query = r#"SELECT i.path_hash,
                  COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id, p.work_id, t.id, c.work_id) AS work_id,
                  CASE WHEN locked.work_id IS NOT NULL OR m.work_id IS NOT NULL THEN 1
                       WHEN d.work_id IS NOT NULL THEN 2 WHEN mt.id IS NOT NULL THEN 3
                       WHEN o.id IS NOT NULL THEN 4 WHEN p.work_id IS NOT NULL THEN 5
                       WHEN t.id IS NOT NULL THEN 6 WHEN c.work_id IS NOT NULL THEN 7 ELSE 8 END AS rank,
                  target.tmdb_id AS target_tmdb_id, target.year AS target_year,
                  target.media_type AS target_media_type, target.title AS target_title,
                  target.original_title AS target_original,
                  target.metadata_source AS target_metadata_source,
                  target.category AS target_category,
                  m.work_id IS NOT NULL AS lock_folder,
                  CASE WHEN m.lookup_key IS NOT NULL THEN m.season_override ELSE d.season_override END AS season_override,
                  CASE WHEN m.lookup_key IS NOT NULL THEN m.episode_offset ELSE d.episode_offset END AS episode_offset,
                  (m.lookup_key IS NOT NULL OR d.episode_offset IS NOT NULL) AS manual
           FROM jsonb_to_recordset($1::jsonb) AS i(path_hash bigint, key text, root_dir text, dir_key bigint, title text,
               english text, year int, media_type text, tmdb_id int, old_work_id bigint, old_manual boolean, identity_changed boolean, allow_title_reuse boolean)
           {folder_join}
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
               AND mt.metadata_source = 'tmdb' AND mt.tmdb_id IS NOT NULL
               AND mt.category <> '网盘目录'
               AND (i.year IS NULL OR mt.year IS NULL OR abs(mt.year::bigint - i.year) <= 1)
               AND COALESCE(locked.work_id, m.work_id, d.work_id) IS NULL
           LEFT JOIN LATERAL (
             SELECT w.id FROM media_works w
             WHERE w.id IN (i.old_work_id, f.work_id) AND w.media_type = i.media_type
               AND w.metadata_source = 'tmdb' AND w.tmdb_id IS NOT NULL
               AND w.category <> '网盘目录'
               AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
               AND (i.year IS NULL OR w.year IS NULL OR abs(w.year::bigint - i.year) <= 1)
             ORDER BY (w.id = f.work_id) DESC NULLS LAST LIMIT 1
           ) o ON NOT i.identity_changed AND COALESCE(locked.work_id, m.work_id, d.work_id, mt.id) IS NULL
           LEFT JOIN LATERAL (
             SELECT rc.work_id FROM recognition_cache rc JOIN media_works w ON w.id = rc.work_id
             WHERE rc.cache_kind = 'path_snapshot' AND rc.lookup_key = i.key
               AND w.media_type = i.media_type
               AND w.metadata_source = 'tmdb' AND w.tmdb_id IS NOT NULL
               AND w.category <> '网盘目录'
               AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
               AND (i.year IS NULL OR w.year IS NULL OR abs(w.year::bigint - i.year) <= 1)
             ORDER BY (rc.media_type = i.media_type) DESC, rc.updated_at DESC, rc.id DESC LIMIT 1
           ) p ON NOT i.identity_changed AND COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id) IS NULL
           LEFT JOIN LATERAL (
             SELECT min(candidate.id) AS id FROM (
               SELECT w.id FROM media_works w
               WHERE w.media_type = i.media_type AND w.year = i.year
                 AND w.metadata_source = 'tmdb' AND w.tmdb_id IS NOT NULL
                 AND w.category <> '网盘目录'
                 AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
                 AND lower(w.title) IN (lower(i.title), lower(i.english))
               UNION
               SELECT w.id FROM media_works w
               WHERE w.media_type = i.media_type AND w.year = i.year
                 AND w.metadata_source = 'tmdb' AND w.tmdb_id IS NOT NULL
                 AND w.category <> '网盘目录'
                 AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
                 AND w.original_title IS NOT NULL
                 AND lower(w.original_title) IN (lower(i.title), lower(i.english))
             ) candidate
             HAVING count(*) = 1
           ) t ON i.allow_title_reuse AND COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id, p.work_id) IS NULL
           LEFT JOIN LATERAL (
             SELECT min(rc.work_id) AS work_id FROM recognition_cache rc
             JOIN media_works w ON w.id = rc.work_id
             WHERE w.media_type = i.media_type
               AND w.metadata_source = 'tmdb' AND w.tmdb_id IS NOT NULL
               AND w.category <> '网盘目录'
               AND (i.tmdb_id IS NULL OR w.tmdb_id = i.tmdb_id)
               AND (i.year IS NULL OR w.year IS NULL OR abs(w.year::bigint - i.year) <= 1)
               AND rc.cache_kind = 'title_match' AND rc.media_type IN (i.media_type, '')
               AND rc.year IS NOT DISTINCT FROM i.year AND rc.work_id IS NOT NULL
               AND rc.lookup_key IN (i.title, i.english, lower(i.title), lower(i.english))
             HAVING count(DISTINCT rc.work_id) = 1
           ) c ON i.allow_title_reuse AND COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id, p.work_id, t.id) IS NULL
           LEFT JOIN media_works target
             ON target.id = COALESCE(locked.work_id, m.work_id, d.work_id, mt.id, o.id, p.work_id, t.id, c.work_id)"#;
    let folder_join = if empty_start {
        "CROSS JOIN (SELECT NULL::bigint AS work_id, FALSE AS is_locked, NULL::text AS inferred_media_type) f"
    } else {
        "LEFT JOIN sync_folders f ON f.dir_key = i.dir_key"
    };
    let query = query.replace("{folder_join}", folder_join);
    let rows: Vec<LocalLink> = sqlx::query_as(&query)
        .bind(serde_json::json!(input))
        .fetch_all(conn)
        .await?;
    Ok(rows.into_iter().map(|row| (row.path_hash, row)).collect())
}

pub(crate) struct FolderMatch {
    rank: i32,
    pub(crate) episodes_unresolved: bool,
    pub(crate) needs_dir_classify: bool,
    pub(crate) is_non_film: bool,
    pub(crate) work_id: Option<i64>,
    pub(crate) confidence: i16,
    tmdb_id: Option<i32>,
    imdb_id: Option<String>,
    pub(crate) reason: Option<&'static str>,
    pub(crate) external_id_conflict: bool,
}

impl FolderMatch {
    pub(crate) fn is_manual(&self) -> bool {
        self.rank <= 2 && self.work_id.is_some()
    }
}

fn group_links<'a>(
    records: &'a [ParsedStrmRecord],
    links: &HashMap<i64, LocalLink>,
    reviews: &HashMap<i64, &'static str>,
) -> HashMap<&'a str, FolderMatch> {
    #[derive(Default)]
    struct Evidence<'a> {
        media_types: HashSet<&'a str>,
        tmdb_ids: HashSet<i32>,
        imdb_ids: HashSet<&'a str>,
        years: HashSet<i32>,
        air_dates: HashSet<&'a str>,
        episodes_unresolved: bool,
        needs_dir_classify: bool,
        is_non_film: bool,
        titles: HashSet<&'a str>,
        reason: Option<&'static str>,
        external_id_conflict: bool,
        tmdb_conflict_cleared: bool,
        imdb_conflict_cleared: bool,
    }

    let mut evidence = HashMap::<&str, Evidence<'_>>::new();
    for rec in records {
        let folder = evidence.entry(&rec.root_dir).or_default();
        folder.media_types.insert(&rec.inferred_media_type);
        folder.tmdb_ids.extend(rec.tmdb_id);
        folder.imdb_ids.extend(rec.imdb_id.as_deref());
        folder.years.extend(rec.year);
        folder.episodes_unresolved |= rec.episodes_unresolved;
        if rec.inferred_media_type == "tv" && folder.air_dates.len() < 3 {
            folder.air_dates.extend(rec.air_date.as_deref());
        }
        folder.titles.insert(&rec.clean_title);
        folder.needs_dir_classify |= rec.needs_dir_classify;
        folder.is_non_film |= rec.is_non_film;
        if folder.is_non_film {
            folder.reason = Some("非影视合集目录");
        } else if folder.needs_dir_classify {
            folder.reason = Some("目录形态待定性");
        } else {
            folder.reason = folder.reason.or_else(|| reviews.get(&rec.path_hash).copied());
        }
        folder.external_id_conflict |= rec.external_id_conflict;
        folder.tmdb_conflict_cleared |= rec.external_id_conflict && rec.tmdb_id.is_none();
        folder.imdb_conflict_cleared |= rec.external_id_conflict && rec.imdb_id.is_none();
    }
    let mut groups = HashMap::new();
    for rec in records {
        let folder = &evidence[rec.root_dir.as_str()];
        let group = groups.entry(rec.root_dir.as_str()).or_insert_with(|| {
            let has_multi_external_id = folder.tmdb_ids.len() > 1 || folder.imdb_ids.len() > 1;
            let external_id_conflict = folder.external_id_conflict || has_multi_external_id;
            let reason = folder.reason.or_else(|| {
                if external_id_conflict {
                    Some("同目录存在多个外部 ID")
                } else if folder.media_types.len() > 1 || folder.titles.len() > 1 {
                    Some("同目录的片名或类型不一致")
                } else if folder.air_dates.len() < 3 && folder.years.iter().min().zip(folder.years.iter().max())
                    .is_some_and(|(a, b)| a.abs_diff(*b) > 1) {
                    Some("同目录的发行年份冲突")
                } else {
                    None
                }
            });
            FolderMatch {
                rank: 8, work_id: None, confidence: 3, reason, external_id_conflict,
                episodes_unresolved: folder.episodes_unresolved,
                needs_dir_classify: folder.needs_dir_classify && !folder.episodes_unresolved && !folder.is_non_film,
                is_non_film: folder.is_non_film,
                tmdb_id: (!folder.tmdb_conflict_cleared && folder.tmdb_ids.len() == 1)
                    .then(|| folder.tmdb_ids.iter().next().copied())
                    .flatten(),
                imdb_id: (!folder.imdb_conflict_cleared && folder.imdb_ids.len() == 1)
                    .then(|| folder.imdb_ids.iter().next().map(|id| (*id).to_owned()))
                    .flatten(),
            }
        });
        let has_id = rec.tmdb_id.is_some() || rec.imdb_id.is_some();
        let lexical = super::recognizer::compute_parse_confidence(
            &rec.clean_title, rec.year, rec.en_title.as_deref(),
        );
        if lexical == 1 && !has_id {
            group.reason.get_or_insert("片名过短、含噪音或属于结构词");
        } else if !has_id && rec.year.is_none() {
            group.confidence = group.confidence.min(2);
        }
        let Some(link) = links.get(&rec.path_hash) else { continue; };
        let Some(work) = link.work_id else { continue; };
        if link.rank > 2 && (folder.needs_dir_classify || folder.is_non_film
            || folder.episodes_unresolved || folder.air_dates.len() >= 3) {
            continue;
        }
        if link.rank > 2 {
            // 自动复用仅允许命中经 TMDB 严格核验且非网盘目录的作品，且旧路径/标题缓存不能替代本次解析证据。
            if link.target_metadata_source.as_deref() != Some("tmdb")
                || link.target_tmdb_id.is_none()
                || link.target_category.as_deref() == Some("网盘目录")
                || !folder.imdb_ids.is_empty()
                || folder.media_types.iter().any(|kind| Some(*kind) != link.target_media_type.as_deref())
                || folder.tmdb_ids.iter().any(|id| Some(*id) != link.target_tmdb_id)
                || folder.years.iter().any(|year| link.target_year.is_none_or(|y| y.abs_diff(*year) > 1))
                || (link.rank != 3 && (rec.year.is_none() || rec.year != link.target_year))
            {
                continue;
            }
            if !super::parser::is_generic_non_title(&rec.clean_title)
                && !std::iter::once(rec.clean_title.as_str()).chain(rec.en_title.as_deref()).any(|title| {
                    let key = super::recognizer::title_key(title);
                    !key.is_empty() && [link.target_title.as_deref(), link.target_original.as_deref()]
                        .into_iter().flatten().any(|name| super::recognizer::title_key(name) == key)
                })
            {
                continue;
            }
        }
        if link.rank < group.rank {
            group.rank = link.rank;
            group.work_id = Some(work);
        } else if link.rank == group.rank && group.work_id != Some(work) {
            group.work_id = None;
            group.reason = Some("同目录匹配到多个作品");
        }
    }
    for group in groups.values_mut() {
        if group.reason.is_some() || group.external_id_conflict {
            group.confidence = 1;
        }
        if group.rank > 2 && group.confidence < 3 {
            group.work_id = None;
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
                    target_title: None,
                    target_original: None,
                    target_media_type: None,
                    target_metadata_source: None,
                    target_category: None,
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
    let mut numbers = dated_episode_numbers(
        conn, &records, &works, &previous, &links, false, DateReconciliation::Remembered,
    )
    .await?;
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

enum DateReconciliation {
    Sync { empty_start: bool },
    Remembered,
    Preview,
}

pub(crate) fn has_explicit_episode(file_name: &str) -> bool {
    super::recognizer::has_explicit_episode_token(file_name)
}

async fn dated_episode_numbers<'a>(
    conn: &mut sqlx::PgConnection,
    records: impl IntoIterator<Item = &'a ParsedStrmRecord>,
    work_by_root: &HashMap<&str, Option<i64>>,
    previous: &HashMap<i64, PreviousFile>,
    links: &HashMap<i64, LocalLink>,
    incremental: bool,
    reconciliation: DateReconciliation,
) -> Result<HashMap<i64, EpisodeNumber>> {
    let dated = |r: &ParsedStrmRecord| {
        r.inferred_media_type == "tv"
            && r.air_date.is_some()
            && !has_explicit_episode(&r.file_name)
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

    if !matches!(reconciliation, DateReconciliation::Sync { empty_start: true }) {
        // 为已消失但仍受人工保护的文件预留集号。
        let roots: HashSet<_> = pending.iter().map(|r| r.root_dir.as_str()).collect();
        let dir_keys: Vec<_> = roots.iter().map(|root| compute_dir_key(root)).collect();
        let protected: Vec<(String, i32, i32, i64)> = sqlx::query_as(
            "SELECT f.root_dir, sf.season_number::int, sf.episode_number::int, sf.path_hash
             FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id
             WHERE f.dir_key = ANY($1) AND ($2 OR f.is_locked OR ((sf.flags & 2) <> 0))",
        )
        .bind(dir_keys)
        .bind(incremental)
        .fetch_all(&mut *conn)
        .await?;
        for (root, season, episode, path_hash) in protected {
            let edited = match reconciliation {
                DateReconciliation::Sync { .. } => previous.contains_key(&path_hash),
                DateReconciliation::Remembered => links.contains_key(&path_hash),
                DateReconciliation::Preview => false,
            };
            if let Some(&root) = roots.get(root.as_str()).filter(|_| !edited) {
                used.entry((root, season)).or_default().insert(episode);
            }
        }
    }

    let episodes: Vec<DatedEpisode> = sqlx::query_as(
        "SELECT work_id, season_number::int, episode_number::int, air_date, title
         FROM work_episodes WHERE work_id = ANY($1)",
    )
    .bind(work_ids.into_iter().collect::<Vec<_>>())
    .fetch_all(conn)
    .await?;
    let mut by_date: HashMap<(i64, &str), Vec<&DatedEpisode>> = HashMap::new();
    let mut by_season: HashMap<(i64, i32), Vec<i32>> = HashMap::new();
    for episode in &episodes {
        if let Some(date) = episode.air_date.as_deref() {
            by_date.entry((episode.work_id, date)).or_default().push(episode);
        }
        by_season
            .entry((episode.work_id, episode.season_number))
            .or_default()
            .push(episode.episode_number);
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
            .zip(r.air_date.as_deref())
            .and_then(|key| by_date.get(&key))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut best = None;
        let mut tie = false;
        for ep in official {
            if (ep.season_number == 0) != (season == 0)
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
            if let Some(episodes) = work_id.and_then(|id| by_season.get(&(id, season))) {
                occupied.extend(episodes.iter().copied());
            }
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

async fn preview_links(
    conn: &mut sqlx::PgConnection,
    records: &[ParsedStrmRecord],
) -> Result<(HashMap<i64, PreviousFile>, HashMap<i64, LocalLink>)> {
    let mut previous = HashMap::new();
    let mut links = HashMap::new();
    for chunk in records.chunks(1000) {
        let hashes: Vec<_> = chunk.iter().map(|r| r.path_hash).collect();
        let old = previous_files(conn, &hashes).await?;
        links.extend(local_links(conn, chunk, &old, false).await?);
        previous.extend(old);
    }
    Ok((previous, links))
}

pub(crate) async fn sandbox_matches(
    conn: &mut sqlx::PgConnection,
    samples: &mut [super::recognizer::RecognizeDebugResult],
    options: &super::recognizer::RecognizerOptions,
) -> Result<HashMap<String, FolderMatch>> {
    let mut reviews = HashMap::new();
    let raw_records: Vec<_> = samples
        .iter()
        .filter_map(|sample| {
            let record = sample.record.as_ref()?;
            if let Some(reason) = sample.parse_reason {
                reviews.entry(record.path_hash).or_insert(reason);
            }
            Some(record.clone())
        })
        .collect();
    let mut records = deduplicate_paths_with_reviews(raw_records, Some(&mut reviews));
    resolve_dir_shapes(conn, &mut records, &mut reviews, &Recognizer::new(options), false).await?;
    // 定性会重排记录并拆分电影目录，按路径还原输入行及重复样本。
    let by_path: HashMap<_, _> = records.iter().map(|r| (r.path_hash, r)).collect();
    for sample in samples {
        if let Some(record) = sample.record.as_mut() {
            *record = by_path[&record.path_hash].clone();
            sample.parse_reason = reviews.get(&record.path_hash).copied();
        }
    }
    let (_, links) = preview_links(conn, &records).await?;
    Ok(group_links(&records, &links, &reviews).into_iter()
        .map(|(root, group)| (root.to_owned(), group)).collect())
}

pub(super) async fn dry_run_diff(
    db: &PgPool,
    records: &[ParsedStrmRecord],
    reviews: &HashMap<i64, &'static str>,
    mut report: SyncDryRunReport,
) -> Result<SyncDryRunReport> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let (previous, links) = preview_links(&mut tx, records).await?;
    let protected = |r: &ParsedStrmRecord| {
        previous
            .get(&r.path_hash)
            .is_some_and(|old| old.is_locked || old.manual_override)
    };
    let groups = group_links(records, &links, reviews);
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
                    .unwrap_or_else(|| groups.get(root).and_then(|group| group.work_id)),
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
        DateReconciliation::Preview,
    )
    .await?;
    for rec in records {
        let old = previous.get(&rec.path_hash);
        if protected(rec) {
            continue;
        }
        let work_id = match locked_roots.get(&rec.root_dir) {
            Some(work_id) => *work_id,
            None => groups.get(rec.root_dir.as_str()).and_then(|g| g.work_id),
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
                    || old.parsed_tmdb_id != groups[rec.root_dir.as_str()].tmdb_id
                    || old.parsed_imdb_id != groups[rec.root_dir.as_str()].imdb_id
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
    let mut session = SyncStreamSession::begin(db, batch_size, force, reparse, truncated).await?;
    session.process_records(records).await?;
    session.finish(total_lines).await
}

fn relative_sub_dir(record: &ParsedStrmRecord) -> &str {
    let (parent, _) = record.alist_path.rsplit_once('/').unwrap_or(("", ""));
    let root = physical_root_dir(&record.root_dir).trim_matches('/');
    let relative = parent.trim_start_matches('/');
    // 真实目录也可能包含逻辑根分隔符，保存绝对父路径便于还原。
    if root != record.root_dir
        && (relative == record.root_dir
            || relative.strip_prefix(record.root_dir.as_str()).is_some_and(|tail| tail.starts_with('/')))
    {
        parent
    } else if root.is_empty() {
        relative
    } else if parent.is_empty() {
        "/"
    } else if relative == root {
        ""
    } else {
        relative.strip_prefix(root).and_then(|tail| tail.strip_prefix('/')).unwrap_or(parent)
    }
}

fn record_digest(record: &ParsedStrmRecord) -> u64 {
    fn string(hash: &mut Xxh3, value: &str) {
        hash.update(&(value.len() as u64).to_le_bytes());
        hash.update(value.as_bytes());
    }

    let mut hash = Xxh3::new();
    for value in [
        relative_sub_dir(record),
        &record.root_dir,
        &record.raw_folder_name,
        &record.clean_title,
        &record.inferred_media_type,
        &record.inferred_category,
        &record.alist_path,
        &record.file_name,
        &record.container,
        &record.version_tag,
    ] {
        string(&mut hash, value);
    }
    for value in [&record.en_title, &record.imdb_id, &record.air_date, &record.sub_title] {
        hash.update(&[u8::from(value.is_some())]);
        if let Some(value) = value {
            string(&mut hash, value);
        }
    }
    for value in [record.year, record.tmdb_id] {
        hash.update(&[u8::from(value.is_some())]);
        if let Some(value) = value {
            hash.update(&value.to_le_bytes());
        }
    }
    for value in [record.season_number, record.episode_number, record.priority_score] {
        hash.update(&value.to_le_bytes());
    }
    hash.update(&record.path_hash.to_le_bytes());
    hash.update(&[
        u8::from(record.is_special),
        u8::from(record.has_noise_prefix),
        u8::from(record.external_id_conflict),
        u8::from(record.needs_dir_classify),
        u8::from(record.episodes_unresolved),
        u8::from(record.is_non_film),
    ]);
    hash.update(&(record.subtitles.len() as u64).to_le_bytes());
    for subtitle in &record.subtitles {
        string(&mut hash, subtitle);
    }
    hash.digest()
}

fn directory_fingerprint(files: &[ParsedStrmRecord], reviews: &HashMap<i64, &'static str>) -> i64 {
    let mut directory = Xxh3::new();
    directory.update(b"v2");
    for record in files {
        directory.update(&record_digest(record).to_le_bytes());
        if let Some(reason) = reviews.get(&record.path_hash) {
            directory.update(reason.as_bytes());
        }
    }
    // 0 表示目录尚无可用于完整对账的指纹。
    let content_hash = directory.digest() as i64;
    if content_hash == 0 {
        1
    } else {
        content_hash
    }
}

// 截断同步的 content_hash 为 0。目录定性只依赖文件集，不依赖解析结果或数据库排序。
pub(crate) fn dir_shape_fingerprint(files: &[ParsedStrmRecord]) -> i64 {
    let mut paths: Vec<_> = files.iter().map(|r| r.path_hash).collect();
    paths.sort_unstable();
    let mut hash = Xxh3::new();
    for path in paths {
        hash.update(&path.to_le_bytes());
    }
    match hash.digest() as i64 {
        0 => 1,
        value => value,
    }
}

pub(super) async fn resolve_dir_shapes(
    conn: &mut sqlx::PgConnection,
    records: &mut [ParsedStrmRecord],
    reviews: &mut HashMap<i64, &'static str>,
    recognizer: &Recognizer,
    persist: bool,
) -> Result<()> {
    use crate::scraper::catalog_matcher::normalize_catalog_title;

    if !records.iter().any(|r| r.needs_dir_classify) {
        return Ok(());
    }
    records.sort_unstable_by(|a, b| {
        (
            !a.needs_dir_classify,
            &a.root_dir,
            &a.alist_path,
            a.path_hash,
        )
            .cmp(&(
                !b.needs_dir_classify,
                &b.root_dir,
                &b.alist_path,
                b.path_hash,
            ))
    });
    let count = records.partition_point(|r| r.needs_dir_classify);
    let mut pending: Vec<_> = records[..count]
        .chunk_by_mut(|a, b| a.root_dir == b.root_dir)
        .map(|files| {
            (
                dir_shape_cache_key(&files[0].root_dir),
                dir_shape_fingerprint(files),
                files,
            )
        })
        .collect();
    for batch in pending.chunks_mut(1000) {
        let keys: Vec<_> = batch.iter().map(|(key, _, _)| key.as_str()).collect();
        let cached: Vec<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT lookup_key, payload FROM recognition_cache
             WHERE cache_kind = 'dir_shape' AND lookup_key = ANY($1) AND payload IS NOT NULL",
        )
        .bind(keys)
        .fetch_all(&mut *conn)
        .await?;
        let mut shapes = HashMap::new();
        for (key, payload) in cached {
            if let (Some(hash), Some(shape @ ("tv_folder" | "movie_bucket" | "non_film"))) =
                (payload["content_hash"].as_i64(), payload["shape"].as_str())
            {
                shapes.insert((key, hash), shape.to_owned());
            }
        }
        let mut samples = Vec::new();
        for (idx, (key, hash, files)) in batch.iter().enumerate() {
            if shapes.contains_key(&(key.clone(), *hash)) {
                continue;
            }
            let mut sample = |kind: &str, name: &str| {
                let name = words::apply(&recognizer.words, name, &mut Vec::new()).0;
                let (title, year) = super::recognizer::scan_title_year(&name);
                let norm = normalize_catalog_title(&title);
                if !norm.is_empty() {
                    samples.push(
                        serde_json::json!({"idx": idx, "kind": kind, "norm": norm, "year": year}),
                    );
                }
            };
            sample("tv", &files[0].raw_folder_name);
            for i in [0, files.len() / 2, files.len() - 1] {
                if let Some((stem, _)) = super::parser::video_stem_container(&files[i].file_name) {
                    sample("movie", stem);
                }
            }
        }
        if !samples.is_empty() {
            let results: Vec<(i32, String)> = sqlx::query_as(
                r#"WITH hits AS (
                    SELECT s.idx, s.kind, s.norm,
                           COALESCE('t:' || c.tmdb_id, 'i:' || c.imdb_id, 'r:' || c.id) AS identity_key
                    FROM jsonb_to_recordset($1) AS s(idx int, kind text, norm text, year int)
                    JOIN catalog_titles c ON c.media_type = s.kind AND c.norm_title = s.norm
                        AND (s.year IS NULL OR c.year IS NULL OR abs(c.year - s.year) <= 1)
                ), counts AS (
                    SELECT idx, count(DISTINCT identity_key) FILTER (WHERE kind = 'tv') AS tv,
                           count(DISTINCT identity_key) FILTER (WHERE kind = 'movie') AS movies,
                           count(DISTINCT norm) FILTER (WHERE kind = 'movie') AS names
                    FROM hits GROUP BY idx
                )
                SELECT idx, CASE WHEN movies >= 2 AND names >= 2 THEN 'movie_bucket' ELSE 'tv_folder' END
                FROM counts WHERE (movies >= 2 AND names >= 2) OR (tv = 1 AND movies = 0)"#,
            ).bind(serde_json::json!(samples)).fetch_all(&mut *conn).await?;
            let mut writes = Vec::new();
            for (idx, shape) in results {
                let (key, hash, _) = &batch[idx as usize];
                if persist {
                    writes.push(serde_json::json!({"key": key, "payload": {
                        "shape": shape, "content_hash": hash, "source": "catalog"
                    }}));
                }
                shapes.insert((key.clone(), *hash), shape);
            }
            if !writes.is_empty() {
                sqlx::query(
                    "INSERT INTO recognition_cache (cache_kind, lookup_key, media_type, payload)
                     SELECT 'dir_shape', x.key, '', x.payload FROM jsonb_to_recordset($1) AS x(key text, payload jsonb)
                     ON CONFLICT (cache_kind, lookup_key, media_type) DO UPDATE
                     SET payload = EXCLUDED.payload, updated_at = NOW()",
                ).bind(serde_json::json!(writes)).execute(&mut *conn).await?;
            }
        }
        for (key, hash, files) in batch {
            if let Some(shape) = shapes.get(&(key.clone(), *hash)) {
                apply_dir_shape_to_records(files, shape, reviews, &recognizer.words);
            }
        }
    }
    Ok(())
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
    existing_fingerprints: HashMap<i64, i64>,
    unchanged_dirs: HashSet<i64>,
    dirty_folder_ids: HashSet<i64>,
    affected_work_ids: HashSet<i64>,
    root_level_records: Vec<ParsedStrmRecord>,
    pub(super) reviews: HashMap<i64, &'static str>,
    total_valid_records: usize,
    added_episodes: i32,
    new_folders_count: i32,
    touched_folder_ids: HashSet<i64>,
    inserted_file_folder_ids: HashSet<i64>,
    written_files: usize,
    browse_changed: bool,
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
        sqlx::query("SET LOCAL statement_timeout = 0")
            .execute(&mut *tx)
            .await
            .context("解除同步事务语句超时限制失败")?;
        sqlx::query("SELECT pg_advisory_xact_lock(728314)")
            .execute(&mut *tx)
            .await?;
        let fingerprints: Vec<(i64, i64)> =
            sqlx::query_as("SELECT dir_key, content_hash FROM sync_folders")
                .fetch_all(&mut *tx)
                .await?;
        let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_files")
            .fetch_one(&mut *tx)
            .await
            .context("查询现有 sync_files 总数失败")?;
        if existing_count > 0 || reparse {
            sqlx::query(
                "CREATE TEMP TABLE sync_seen_hashes (path_hash BIGINT PRIMARY KEY) ON COMMIT DROP",
            )
            .execute(&mut *tx)
            .await
            .context("创建流式同步临时对账表失败")?;
        }
        if existing_count > 0 && !reparse {
            sqlx::query(
                "CREATE TEMP TABLE sync_inserted_hashes (path_hash BIGINT PRIMARY KEY) ON COMMIT DROP",
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "CREATE TEMP TABLE sync_deleted_episodes (work_id BIGINT NOT NULL, season_number INT NOT NULL, episode_number INT NOT NULL, PRIMARY KEY (work_id, season_number, episode_number)) ON COMMIT DROP",
            )
            .execute(&mut *tx)
            .await?;
        }

        Ok(Self {
            tx,
            batch_size: batch_size.clamp(500, 5000),
            force,
            reparse,
            truncated,
            existing_count: existing_count.max(0) as usize,
            existing_fingerprints: fingerprints.into_iter().collect(),
            unchanged_dirs: HashSet::new(),
            dirty_folder_ids: HashSet::new(),
            affected_work_ids: HashSet::new(),
            root_level_records: Vec::new(),
            reviews: HashMap::new(),
            total_valid_records: 0,
            added_episodes: 0,
            new_folders_count: 0,
            touched_folder_ids: HashSet::new(),
            inserted_file_folder_ids: HashSet::new(),
            written_files: 0,
            browse_changed: false,
        })
    }

    pub(super) async fn process_bucket(&mut self, mut records: Vec<ParsedStrmRecord>, recognizer: &Recognizer) -> Result<()> {
        resolve_dir_shapes(&mut self.tx, &mut records, &mut self.reviews, recognizer, !self.truncated).await?;
        // 顶层季目录也可能生成无父目录的逻辑根，需要合并到同一次写入。
        self.root_level_records.extend(records.extract_if(.., |record| {
            let (parent, _) = record.alist_path.rsplit_once('/').unwrap_or(("", ""));
            let parent = parent.trim_start_matches('/');
            let root_is_physical = parent == record.root_dir
                || parent.strip_prefix(record.root_dir.as_str()).is_some_and(|tail| tail.starts_with('/'));
            parent.is_empty() || (!root_is_physical && physical_root_dir(&record.root_dir).is_empty())
        }));
        self.process_records(records).await
    }

    async fn process_records(&mut self, mut records: Vec<ParsedStrmRecord>) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        self.total_valid_records += records.len();

        records.sort_unstable_by(|a, b| {
            (&a.root_dir, &a.alist_path, a.path_hash)
                .cmp(&(&b.root_dir, &b.alist_path, b.path_hash))
        });
        let mut fingerprints = HashMap::new();
        for files in records.chunk_by(|a, b| a.root_dir == b.root_dir) {
            let dir_key = compute_dir_key(&files[0].root_dir);
            let content_hash = directory_fingerprint(files, &self.reviews);
            if !self.reparse && self.existing_fingerprints.get(&dir_key) == Some(&content_hash) {
                self.unchanged_dirs.insert(dir_key);
            } else {
                fingerprints.insert(dir_key, (if self.truncated { 0 } else { content_hash }, files.len()));
            }
        }
        records.retain(|record| !self.unchanged_dirs.contains(&compute_dir_key(&record.root_dir)));
        let to_insert = records;
        let reparse = self.reparse;
        let empty_start = !reparse && self.existing_count == 0 && self.existing_fingerprints.is_empty();
        if self.existing_count > 0 || reparse {
            for chunk in to_insert.chunks(10_000) {
                let hashes: Vec<_> = chunk.iter().map(|r| r.path_hash).collect();
                sqlx::query(
                    "INSERT INTO sync_seen_hashes (path_hash) SELECT UNNEST($1::bigint[]) ON CONFLICT DO NOTHING",
                )
                .bind(hashes)
                .execute(&mut *self.tx)
                .await
                .context("写入流式对账临时表失败")?;
            }
        }

        if !to_insert.is_empty() {
            let mut previous = HashMap::new();
            let mut links = HashMap::new();
            for chunk in to_insert.chunks(self.batch_size) {
                let old = if self.existing_count == 0 {
                    HashMap::new()
                } else {
                    let hashes: Vec<_> = chunk.iter().map(|r| r.path_hash).collect();
                    previous_files(&mut self.tx, &hashes).await?
                };
                links.extend(local_links(&mut self.tx, chunk, &old, empty_start).await?);
                previous.extend(old);
            }
            let eligible = |r: &ParsedStrmRecord| {
                !previous
                    .get(&r.path_hash)
                    .is_some_and(|old| old.is_locked || old.manual_override)
            };
            self.added_episodes += (to_insert.len() - previous.len()) as i32;
            let groups = group_links(&to_insert, &links, &self.reviews);
            let manual_roots: HashSet<_> = to_insert
                .iter()
                .filter_map(|r| {
                    let link = links.get(&r.path_hash)?;
                    (link.lock_folder
                        && groups.get(r.root_dir.as_str()).and_then(|g| g.work_id) == link.work_id)
                        .then_some(r.root_dir.as_str())
                })
                .collect();
            let unique_folders: Vec<_> =
                folder_representatives(to_insert.iter())
                    .into_values()
                    .collect();
            let mut root_to_folder_id = HashMap::with_capacity(unique_folders.len());
            let mut work_by_root = HashMap::new();
            for chunk in unique_folders.chunks(self.batch_size) {
                let folders: Vec<_> = chunk.iter().map(|r| {
                    let dir_key = compute_dir_key(&r.root_dir);
                    let (content_hash, file_count) = fingerprints[&dir_key];
                    let group = &groups[r.root_dir.as_str()];
                    serde_json::json!({
                    "dir_key": dir_key, "content_hash": content_hash, "file_count": file_count,
                    "root_dir": r.root_dir, "raw_folder_name": r.raw_folder_name, "clean_title": r.clean_title,
                    "year": r.year, "media_type": r.inferred_media_type, "category": r.inferred_category,
                    "tmdb_id": group.tmdb_id, "en_title": r.en_title, "imdb_id": group.imdb_id,
                    "parse_confidence": group.confidence, "parse_reason": group.reason,
                    "external_id_conflict": group.external_id_conflict,
                    "episodes_unresolved": group.episodes_unresolved,
                    "needs_dir_classify": group.needs_dir_classify,
                    "work_id": group.work_id,
                    "manual_lock": manual_roots.contains(r.root_dir.as_str()),
                    })
                }).collect();
                let mut browse_works = HashMap::new();
                if !empty_start {
                    let dir_keys: Vec<_> = chunk.iter().map(|r| compute_dir_key(&r.root_dir)).collect();
                    let previous_work_ids: Vec<(i64, Option<i64>, Option<i64>)> = sqlx::query_as(
                        "SELECT f.id, f.work_id, b.work_id FROM sync_folders f
                         LEFT JOIN browse_nodes b ON b.folder_id = f.id
                         WHERE f.dir_key = ANY($1) ORDER BY f.id FOR NO KEY UPDATE OF f",
                    )
                    .bind(&dir_keys)
                    .fetch_all(&mut *self.tx)
                    .await?;
                    for (id, work, browse_work) in previous_work_ids {
                        self.affected_work_ids.extend(work);
                        if let Some(wid) = browse_work {
                            browse_works.insert(id, wid);
                        }
                    }
                }

                let rows: Vec<(i64, String, bool, Option<i64>)> = sqlx::query_as(
                    r#"INSERT INTO sync_folders (dir_key, content_hash, file_count, root_dir, raw_folder_name, clean_title, year,
                           inferred_media_type, category, parsed_tmdb_id, en_title, parsed_imdb_id,
                           parse_version, parse_confidence, parse_reason, external_id_conflict, episodes_unresolved, work_id, match_tier, scrape_state, is_locked, conflict_kind)
                       SELECT x.dir_key, x.content_hash, x.file_count, x.root_dir, left(x.raw_folder_name, 255), left(x.clean_title, 255), x.year,
                           x.media_type, x.category, x.tmdb_id, left(x.en_title, 255), x.imdb_id, 2, x.parse_confidence, x.parse_reason, x.external_id_conflict, x.episodes_unresolved, x.work_id,
                           CASE WHEN x.work_id IS NULL OR x.manual_lock THEN 0 ELSE 1 END,
                           CASE WHEN x.work_id IS NULL AND x.needs_dir_classify THEN 'pending_classify'
                                WHEN x.work_id IS NULL THEN 'pending'
                                WHEN w.metadata_source = 'local' THEN 'local_verified'
                                ELSE 'verified' END, x.manual_lock, 0::smallint
                       FROM jsonb_to_recordset($1::jsonb) AS x(dir_key bigint, content_hash bigint, file_count int, root_dir text, raw_folder_name text,
                           clean_title text, year smallint, media_type text, category text, tmdb_id int,
                           en_title text, imdb_id text, parse_confidence smallint, parse_reason text, external_id_conflict boolean, episodes_unresolved boolean, needs_dir_classify boolean, work_id bigint, manual_lock boolean)
                       LEFT JOIN media_works w ON w.id = x.work_id
                       ON CONFLICT (dir_key) DO UPDATE SET
                           content_hash = EXCLUDED.content_hash,
                           episodes_unresolved = EXCLUDED.episodes_unresolved,
                           raw_folder_name = CASE WHEN sync_folders.is_locked THEN sync_folders.raw_folder_name ELSE EXCLUDED.raw_folder_name END,
                           clean_title = CASE WHEN sync_folders.is_locked THEN sync_folders.clean_title ELSE EXCLUDED.clean_title END,
                           year = CASE WHEN sync_folders.is_locked THEN sync_folders.year ELSE EXCLUDED.year END,
                           inferred_media_type = CASE WHEN sync_folders.is_locked THEN sync_folders.inferred_media_type ELSE EXCLUDED.inferred_media_type END,
                           category = CASE WHEN sync_folders.is_locked THEN sync_folders.category ELSE EXCLUDED.category END,
                           parsed_tmdb_id = CASE WHEN sync_folders.is_locked THEN sync_folders.parsed_tmdb_id ELSE EXCLUDED.parsed_tmdb_id END,
                           en_title = CASE WHEN sync_folders.is_locked THEN sync_folders.en_title ELSE EXCLUDED.en_title END,
                           parsed_imdb_id = CASE WHEN sync_folders.is_locked THEN sync_folders.parsed_imdb_id ELSE EXCLUDED.parsed_imdb_id END,
                           parse_version = CASE WHEN sync_folders.is_locked THEN sync_folders.parse_version ELSE EXCLUDED.parse_version END,
                           parse_reason = CASE WHEN sync_folders.is_locked THEN sync_folders.parse_reason ELSE EXCLUDED.parse_reason END,
                           external_id_conflict = CASE WHEN sync_folders.is_locked THEN sync_folders.external_id_conflict ELSE EXCLUDED.external_id_conflict END,
                           parse_confidence = CASE WHEN sync_folders.is_locked THEN sync_folders.parse_confidence ELSE EXCLUDED.parse_confidence END,
                           match_tier = CASE WHEN sync_folders.is_locked THEN sync_folders.match_tier
                               WHEN EXCLUDED.work_id IS NULL THEN 0
                               WHEN EXCLUDED.work_id IS DISTINCT FROM sync_folders.work_id THEN EXCLUDED.match_tier
                               ELSE sync_folders.match_tier END,
                           work_id = CASE WHEN sync_folders.is_locked THEN sync_folders.work_id
                               ELSE EXCLUDED.work_id END,
                           is_locked = sync_folders.is_locked OR EXCLUDED.is_locked,
                           (scrape_state, conflict_reason, conflict_kind, retry_count, next_retry_at) = (
                               SELECT CASE WHEN sync_folders.is_locked THEN sync_folders.scrape_state
                                           WHEN EXCLUDED.work_id IS NOT NULL OR EXCLUDED.scrape_state = 'pending_classify' THEN EXCLUDED.scrape_state
                                           WHEN reset OR sync_folders.parse_version < 2 THEN 'pending'
                                           ELSE sync_folders.scrape_state END,
                                      CASE WHEN NOT reset THEN sync_folders.conflict_reason END,
                                      CASE WHEN reset THEN 0::smallint ELSE sync_folders.conflict_kind END,
                                      CASE WHEN reset THEN 0::smallint ELSE sync_folders.retry_count END,
                                      CASE WHEN NOT reset THEN sync_folders.next_retry_at END
                               FROM (SELECT NOT sync_folders.is_locked AND (
                                   $2 OR sync_folders.work_id IS NOT NULL OR EXCLUDED.work_id IS NOT NULL
                                   OR sync_folders.scrape_state = 'pending_classify' OR EXCLUDED.scrape_state = 'pending_classify'
                                   OR EXCLUDED.episodes_unresolved
                                   OR (EXCLUDED.parse_reason = '非影视合集目录') IS TRUE
                                   OR (sync_folders.scrape_state IN ('conflict', 'failed') AND
                                       (sync_folders.parsed_tmdb_id, sync_folders.parsed_imdb_id, sync_folders.parse_confidence,
                                        sync_folders.clean_title, sync_folders.en_title, sync_folders.year,
                                        sync_folders.inferred_media_type, sync_folders.parse_reason, sync_folders.external_id_conflict)
                                       IS DISTINCT FROM
                                       (EXCLUDED.parsed_tmdb_id, EXCLUDED.parsed_imdb_id, EXCLUDED.parse_confidence,
                                        EXCLUDED.clean_title, EXCLUDED.en_title, EXCLUDED.year,
                                        EXCLUDED.inferred_media_type, EXCLUDED.parse_reason, EXCLUDED.external_id_conflict))
                                   OR (sync_folders.scrape_state = 'no_match' AND NOT sync_folders.is_ignored AND
                                       (sync_folders.parsed_tmdb_id, sync_folders.parsed_imdb_id, sync_folders.parse_confidence,
                                        sync_folders.clean_title, sync_folders.en_title, sync_folders.year, sync_folders.inferred_media_type,
                                        sync_folders.parse_reason, sync_folders.external_id_conflict, sync_folders.conflict_reason)
                                       IS DISTINCT FROM
                                       (EXCLUDED.parsed_tmdb_id, EXCLUDED.parsed_imdb_id, EXCLUDED.parse_confidence,
                                        EXCLUDED.clean_title, EXCLUDED.en_title, EXCLUDED.year, EXCLUDED.inferred_media_type,
                                        EXCLUDED.parse_reason, EXCLUDED.external_id_conflict, EXCLUDED.conflict_reason))
                               ) AS reset) flags
                           ),
                           updated_at = NOW()
                       RETURNING id, root_dir, (xmax = 0), work_id"#,
                )
                .bind(serde_json::json!(folders))
                .bind(reparse)
                .fetch_all(&mut *self.tx)
                .await
                .context("批量 UPSERT sync_folders 失败")?;
                for (id, root, inserted, work_id) in rows {
                    if browse_works.get(&id).is_some_and(|&old| Some(old) != work_id) {
                        self.browse_changed |= crate::scraper::browse_tree::remove_browse_leaf(&mut self.tx, id).await?;
                    }
                    self.dirty_folder_ids.insert(id);
                    self.touched_folder_ids.insert(id);
                    if inserted {
                        self.new_folders_count += 1;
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
                DateReconciliation::Sync { empty_start },
            )
            .await?;

            for chunk in to_insert.chunks(self.batch_size) {
                let mut protected = Vec::new();
                let files: Vec<_> = chunk.iter().filter_map(|r| {
                    let folder = root_to_folder_id.get(&r.root_dir)?;
                    if !eligible(r) {
                        protected.push(serde_json::json!({
                            "path_hash": r.path_hash, "subtitles": r.subtitles,
                        }));
                        return None;
                    }
                    let link = links.get(&r.path_hash);
                    let (season, episode) = dated.get(&r.path_hash).copied()
                        .unwrap_or_else(|| adjusted_numbers(r, link));
                    let flags = (if r.is_special { FLAG_IS_SPECIAL } else { 0 })
                        | (if link.is_some_and(|l| l.manual) { FLAG_MANUAL_OVERRIDE } else { 0 });
                    Some(serde_json::json!({
                        "folder_id": folder, "season": season, "episode": episode,
                        "sub_dir": relative_sub_dir(r), "path_hash": r.path_hash,
                        "file_name": r.file_name, "container": r.container,
                        "version_tag": r.version_tag, "version_flags": encode_version_flags(&r.version_tag),
                        "priority_score": r.priority_score, "air_date": r.air_date,
                        "sub_title": r.sub_title, "flags": flags, "subtitles": r.subtitles,
                    }))
                }).collect();
                let written: Vec<(i64, i64)> = sqlx::query_as(
                    r#"INSERT INTO sync_files (folder_id, season_number, episode_number, sub_dir,
                           path_hash, file_name, container, version_tag, priority_score, air_date,
                           sub_title, flags, version_flags, subtitles)
                       SELECT folder_id, season, episode, sub_dir, path_hash, file_name,
                           container, left(version_tag, 128), priority_score, air_date,
                           left(sub_title, 255), flags, version_flags, subtitles
                       FROM jsonb_to_recordset($1::jsonb) AS x(folder_id bigint, season smallint,
                           episode smallint, sub_dir text, path_hash bigint, file_name text,
                           container text, version_tag text, priority_score smallint, air_date text,
                           sub_title text, flags smallint, version_flags int, subtitles text[])
                       WHERE true
                       ON CONFLICT (path_hash) DO UPDATE SET
                           folder_id = EXCLUDED.folder_id, sub_dir = EXCLUDED.sub_dir,
                           file_name = EXCLUDED.file_name, container = EXCLUDED.container,
                           season_number = EXCLUDED.season_number, episode_number = EXCLUDED.episode_number,
                           version_tag = EXCLUDED.version_tag, version_flags = EXCLUDED.version_flags,
                           priority_score = EXCLUDED.priority_score, air_date = EXCLUDED.air_date,
                           sub_title = EXCLUDED.sub_title, flags = EXCLUDED.flags,
                           subtitles = EXCLUDED.subtitles, updated_at = NOW()
                       WHERE (sync_files.flags & 2) = 0
                         AND (sync_files.folder_id, sync_files.sub_dir, sync_files.file_name,
                              sync_files.container, sync_files.season_number, sync_files.episode_number,
                              sync_files.version_tag, sync_files.version_flags, sync_files.priority_score,
                              sync_files.air_date, sync_files.sub_title, sync_files.flags, sync_files.subtitles)
                             IS DISTINCT FROM
                             (EXCLUDED.folder_id, EXCLUDED.sub_dir, EXCLUDED.file_name,
                              EXCLUDED.container, EXCLUDED.season_number, EXCLUDED.episode_number,
                              EXCLUDED.version_tag, EXCLUDED.version_flags, EXCLUDED.priority_score,
                              EXCLUDED.air_date, EXCLUDED.sub_title, EXCLUDED.flags, EXCLUDED.subtitles)
                       RETURNING folder_id, path_hash"#,
                )
                .bind(serde_json::json!(files))
                .fetch_all(&mut *self.tx)
                .await
                .context("批量 UPSERT sync_files 失败")?;
                self.written_files += written.len();
                let mut inserted_hashes = Vec::new();
                for (fid, ph) in written {
                    if let Some(old) = previous.get(&ph) {
                        if old.folder_id != fid {
                            self.dirty_folder_ids.insert(old.folder_id);
                        }
                    } else {
                        self.inserted_file_folder_ids.insert(fid);
                        if self.existing_count > 0 && !reparse {
                            inserted_hashes.push(ph);
                        }
                    }
                }
                if !inserted_hashes.is_empty() {
                    sqlx::query(
                        "INSERT INTO sync_inserted_hashes (path_hash)
                         SELECT UNNEST($1::bigint[]) ON CONFLICT DO NOTHING",
                    )
                    .bind(inserted_hashes)
                    .execute(&mut *self.tx)
                    .await?;
                }
                if !protected.is_empty() {
                    sqlx::query(
                        "UPDATE sync_files sf SET subtitles = x.subtitles
                         FROM jsonb_to_recordset($1::jsonb) AS x(path_hash bigint, subtitles text[])
                         WHERE sf.path_hash = x.path_hash AND sf.subtitles IS DISTINCT FROM x.subtitles",
                    )
                    .bind(serde_json::json!(protected))
                    .execute(&mut *self.tx)
                    .await?;
                }
            }
        }

        drop(to_insert);
        crate::state::trim_process_memory();
        Ok(())
    }

    pub(super) async fn finish(mut self, total_lines: i32) -> Result<SyncDiffStats> {
        let root_level = std::mem::take(&mut self.root_level_records);
        let root_level = if self.reparse {
            deduplicate_paths_with_reviews(root_level, Some(&mut self.reviews))
        } else {
            deduplicate_records_with_reviews(root_level, Some(&mut self.reviews))
        };
        self.process_records(root_level).await?;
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

        if self.existing_count == 0
            || self.written_files >= 50_000
            || (!self.dirty_folder_ids.is_empty()
                && self.dirty_folder_ids.len() >= self.existing_fingerprints.len().div_ceil(4))
        {
            sqlx::query("ANALYZE sync_folders, sync_files")
                .execute(&mut *self.tx)
                .await?;
        }
        if self.reparse || (!self.truncated && self.existing_count > 0) {
            sqlx::query("ANALYZE sync_seen_hashes")
                .execute(&mut *self.tx)
                .await?;
        }

        let to_delete: Vec<i64> = if self.truncated || self.existing_count == 0 {
            Vec::new()
        } else {
            sqlx::query(
                "CREATE TEMP TABLE sync_unchanged_dirs (dir_key BIGINT PRIMARY KEY) ON COMMIT DROP",
            )
            .execute(&mut *self.tx)
            .await?;
            let unchanged: Vec<_> = self.unchanged_dirs.iter().copied().collect();
            for chunk in unchanged.chunks(10_000) {
                sqlx::query("INSERT INTO sync_unchanged_dirs SELECT UNNEST($1::bigint[])")
                    .bind(chunk)
                    .execute(&mut *self.tx)
                    .await?;
            }
            sqlx::query("ANALYZE sync_unchanged_dirs")
                .execute(&mut *self.tx)
                .await?;
            sqlx::query_scalar(
                r#"
                SELECT sf.path_hash
                FROM sync_files sf
                JOIN sync_folders f ON f.id = sf.folder_id
                LEFT JOIN sync_seen_hashes s ON s.path_hash = sf.path_hash
                WHERE s.path_hash IS NULL AND NOT EXISTS (
                    SELECT 1 FROM sync_unchanged_dirs u WHERE u.dir_key = f.dir_key
                )
                  AND (NOT $1 OR (NOT f.is_locked AND (sf.flags & 2) = 0 AND sf.priority_override IS NULL))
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
            if self.existing_count > 0 && !self.reparse {
                // 策略 A：在删除失效旧文件前快照受影响作品原有的 (season, episode)，防止洗版误判为新增分集而置顶。
                for chunk in to_delete.chunks(10_000) {
                    sqlx::query(
                        r#"INSERT INTO sync_deleted_episodes (work_id, season_number, episode_number)
                           SELECT DISTINCT f.work_id, sf.season_number::int, sf.episode_number::int
                           FROM sync_files sf
                           JOIN sync_folders f ON f.id = sf.folder_id
                           WHERE sf.path_hash = ANY($1)
                             AND f.work_id IS NOT NULL
                             AND f.is_ignored = FALSE
                           ON CONFLICT DO NOTHING"#,
                    )
                    .bind(chunk)
                    .execute(&mut *self.tx)
                    .await?;
                }
            }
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
                let removed: Vec<i64> = sqlx::query_scalar(
                    r#"DELETE FROM sync_files sf USING sync_folders f
                       WHERE sf.folder_id = f.id AND sf.path_hash = ANY($1)
                         AND (NOT $2 OR (NOT f.is_locked AND (sf.flags & 2) = 0
                              AND sf.priority_override IS NULL))
                       RETURNING sf.folder_id"#,
                )
                .bind(chunk)
                .bind(self.reparse)
                .fetch_all(&mut *self.tx)
                .await
                .context("批量清理失效 sync_files 失败")?;
                self.dirty_folder_ids.extend(removed);
            }
        }

        if !self.dirty_folder_ids.is_empty() {
            let dirty: Vec<_> = self.dirty_folder_ids.iter().copied().collect();
            let current_work_ids: Vec<Option<i64>> = sqlx::query_scalar(
                "SELECT work_id FROM sync_folders WHERE id = ANY($1)
                 ORDER BY id FOR NO KEY UPDATE",
            )
            .bind(&dirty)
            .fetch_all(&mut *self.tx)
            .await?;
            self.affected_work_ids.extend(current_work_ids.into_iter().flatten());

            let orphan_browse: Vec<i64> = sqlx::query_scalar(
                r#"
                SELECT b.folder_id
                FROM browse_nodes b
                JOIN sync_folders f ON f.id = b.folder_id
                WHERE f.id = ANY($1) AND NOT f.is_locked AND NOT EXISTS (
                    SELECT 1 FROM sync_files sf WHERE sf.folder_id = f.id
                )
                "#,
            )
            .bind(&dirty)
            .fetch_all(&mut *self.tx)
            .await?;
            for fid in orphan_browse {
                self.browse_changed |= crate::scraper::browse_tree::remove_browse_leaf(&mut self.tx, fid).await?;
            }

            sqlx::query(
                r#"
                DELETE FROM sync_folders f
                WHERE f.id = ANY($1) AND NOT f.is_locked AND NOT EXISTS (
                    SELECT 1 FROM sync_files sf WHERE sf.folder_id = f.id
                )
                "#,
            )
            .bind(&dirty)
            .execute(&mut *self.tx)
            .await
            .context("清理孤儿 sync_folders 失败")?;

            let removed_from: Vec<_> = self.dirty_folder_ids
                .difference(&self.touched_folder_ids)
                .copied()
                .collect();
            sqlx::query(
                "UPDATE sync_folders SET content_hash = 0
                 WHERE id = ANY($1) AND content_hash <> 0",
            )
            .bind(&removed_from)
            .execute(&mut *self.tx)
            .await?;
            refresh_sync_dirs(&mut self.tx, &dirty).await?;
            if self.reparse && !self.truncated {
                // 强制重解析会保留消失的人工记录，下次普通同步仍需对账。
                sqlx::query(
                    "UPDATE sync_folders f SET content_hash = 0
                     WHERE f.content_hash <> 0 AND EXISTS (
                         SELECT 1 FROM sync_files sf
                         WHERE sf.folder_id = f.id AND NOT EXISTS (
                             SELECT 1 FROM sync_seen_hashes s WHERE s.path_hash = sf.path_hash
                         )
                     )",
                )
                .execute(&mut *self.tx)
                .await?;
            }
            sqlx::query(
                "WITH dirty AS (
                     SELECT DISTINCT unnest($1::bigint[]) AS id
                 ),
                 counts AS (
                     SELECT sf.folder_id, COUNT(*)::int AS file_count
                     FROM sync_files sf
                     JOIN dirty d ON d.id = sf.folder_id
                     GROUP BY sf.folder_id
                 )
                 UPDATE sync_folders f
                 SET file_count = COALESCE(c.file_count, 0)
                 FROM dirty d
                 LEFT JOIN counts c ON c.folder_id = d.id
                 WHERE f.id = d.id AND f.file_count IS DISTINCT FROM COALESCE(c.file_count, 0)",
            )
            .bind(&dirty)
            .execute(&mut *self.tx)
            .await?;
            let work_ids: Vec<_> = self.affected_work_ids.iter().copied().collect();
            refresh_work_counts(&mut self.tx, &work_ids).await?;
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
            // 首次空库同步保留已有作品的 updated_at 顺序。
            if self.existing_count > 0 {
                sqlx::query("ANALYZE sync_inserted_hashes")
                    .execute(&mut *self.tx)
                    .await?;
                sqlx::query(
                    r#"
                    UPDATE media_works SET updated_at = NOW()
                    WHERE id IN (
                        SELECT DISTINCT f.work_id
                        FROM sync_files sf_new
                        JOIN sync_inserted_hashes n ON n.path_hash = sf_new.path_hash
                        JOIN sync_folders f ON f.id = sf_new.folder_id
                        WHERE f.work_id IS NOT NULL
                          AND f.is_ignored = FALSE
                          AND NOT EXISTS (
                              SELECT 1
                              FROM sync_files sf_old
                              JOIN sync_folders f_old ON f_old.id = sf_old.folder_id
                              WHERE f_old.work_id = f.work_id
                                AND f_old.is_ignored = FALSE
                                AND sf_old.season_number = sf_new.season_number
                                AND sf_old.episode_number = sf_new.episode_number
                                AND NOT EXISTS (
                                    SELECT 1 FROM sync_inserted_hashes i WHERE i.path_hash = sf_old.path_hash
                                )
                          )
                          AND NOT EXISTS (
                              SELECT 1
                              FROM sync_deleted_episodes d_old
                              WHERE d_old.work_id = f.work_id
                                AND d_old.season_number = sf_new.season_number
                                AND d_old.episode_number = sf_new.episode_number
                          )
                    )
                    "#,
                )
                .execute(&mut *self.tx)
                .await
                .context("推进新增分集作品的 updated_at 失败")?;
            }
        }

        if !self.dirty_folder_ids.is_empty() {
            sqlx::query("SELECT refresh_stats_snapshot()")
                .execute(&mut *self.tx)
                .await?;
        }

        self.tx.commit().await.context("提交同步事务失败")?;

        Ok(SyncDiffStats {
            total_lines,
            added_episodes: self.added_episodes,
            deleted_episodes,
            new_media_items: self.new_folders_count,
            updated_folder_ids,
            deleted_work_ids,
            browse_changed: self.browse_changed,
        })
    }
}

pub(crate) async fn refresh_work_counts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    work_ids: &[i64],
) -> Result<(), sqlx::Error> {
    if work_ids.is_empty() {
        return Ok(());
    }
    sqlx::query("SELECT id FROM media_works WHERE id = ANY($1) ORDER BY id FOR NO KEY UPDATE")
        .bind(work_ids)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        r#"
        WITH target_works AS (
            SELECT DISTINCT unnest($1::bigint[]) AS id
        ),
        folder_agg AS (
            SELECT f.work_id,
                   COUNT(*)::int AS active_folder_count,
                   COALESCE(SUM(f.file_count), 0)::int AS active_file_count
            FROM sync_folders f
            JOIN target_works tw ON tw.id = f.work_id
            WHERE NOT f.is_ignored
            GROUP BY f.work_id
        ),
        flag_agg AS (
            SELECT f.work_id,
                   COALESCE(bit_or(sf.version_flags), 0) AS version_flags
            FROM sync_folders f
            JOIN target_works tw ON tw.id = f.work_id
            JOIN sync_files sf ON sf.folder_id = f.id
            WHERE NOT f.is_ignored
            GROUP BY f.work_id
        )
        UPDATE media_works w
        SET active_folder_count = COALESCE(fa.active_folder_count, 0),
            active_file_count = COALESCE(fa.active_file_count, 0),
            version_flags = COALESCE(fl.version_flags, 0)
        FROM target_works tw
        LEFT JOIN folder_agg fa ON fa.work_id = tw.id
        LEFT JOIN flag_agg fl ON fl.work_id = tw.id
        WHERE w.id = tw.id
          AND (
              w.active_folder_count IS DISTINCT FROM COALESCE(fa.active_folder_count, 0)
              OR w.active_file_count IS DISTINCT FROM COALESCE(fa.active_file_count, 0)
              OR w.version_flags IS DISTINCT FROM COALESCE(fl.version_flags, 0)
          )
        "#,
    )
    .bind(work_ids)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn refresh_sync_dirs(conn: &mut sqlx::PgConnection, folders: &[i64]) -> Result<()> {
    if folders.is_empty() {
        return Ok(());
    }
    sqlx::query(
        r#"WITH RECURSIVE leaf AS (
               SELECT folder_id, sub_dir, COUNT(*)::int AS cnt
               FROM sync_files
               WHERE folder_id = ANY($1)
               GROUP BY folder_id, sub_dir
           ), paths(folder_id, sub_dir, cnt) AS (
               SELECT folder_id, sub_dir, cnt FROM leaf
               UNION ALL
               SELECT folder_id, regexp_replace(sub_dir, '/?[^/]+$', ''), cnt
               FROM paths WHERE sub_dir <> '' AND sub_dir <> '/'
           ), counts AS (
               SELECT folder_id, sub_dir, SUM(cnt)::int AS file_count,
                      CASE WHEN trim(both '/' FROM sub_dir) = '' THEN 0
                           ELSE cardinality(string_to_array(trim(both '/' FROM sub_dir), '/'))
                      END::smallint AS depth
               FROM paths GROUP BY folder_id, sub_dir
           ), stale AS (
               DELETE FROM sync_dirs d WHERE d.folder_id = ANY($1) AND NOT EXISTS (
                   SELECT 1 FROM counts c WHERE c.folder_id = d.folder_id AND c.sub_dir = d.sub_dir
               )
           )
           INSERT INTO sync_dirs (folder_id, sub_dir, depth, file_count)
           SELECT folder_id, sub_dir, depth, file_count FROM counts
           ON CONFLICT (folder_id, sub_dir) DO UPDATE
           SET depth = EXCLUDED.depth, file_count = EXCLUDED.file_count
           WHERE (sync_dirs.depth, sync_dirs.file_count)
                 IS DISTINCT FROM (EXCLUDED.depth, EXCLUDED.file_count)"#,
    )
    .bind(folders)
    .execute(conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        deduplicate_records, select_folders_with_inserted_files, subtitle_digest_changed,
        subtitles_digest,
    };
use crate::sync::parser::ParsedStrmRecord;
    use std::collections::HashSet;

    #[test]
    fn dated_episode_alignment_preserves_explicit_numbers_only() {
        for code in [
            "S01E07", "S1E7", "S0107", "SE01-07", "01x07", "EP07", "E7",
            "第07集", "第七集", "第7期", "Ch07", "[07]", "S2020E07",
        ] {
            assert!(super::has_explicit_episode(&format!("节目_{code}.2024-05-18.mkv")), "{code}");
        }
        for name in [
            "2024-05-18.mkv",
            "2024.05.18.1920x1080.mkv",
            "20240518.HEVC.mkv",
            "节目.[2024].2024-05-18.mkv",
        ] {
            assert!(!super::has_explicit_episode(name), "{name}");
        }
    }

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
            en_title: None,
            year: Some(2024),
            file_year: None,
            needs_dir_classify: false,
            episodes_unresolved: false,
            is_non_film: false,
            tmdb_id,
            imdb_id: None,
            air_date: None,
            sub_title: None,
            is_special: false,
            inferred_media_type: "tv".to_string(),
            inferred_category: "电视剧".to_string(),
            season_number: 1,
            episode_number: 1,
            file_name: file_name.to_string(),
            container: "mkv".to_string(),
            version_tag: "1080P".to_string(),
            priority_score,
            has_noise_prefix: false,
            external_id_conflict: false,
            subtitles: vec![],
        }
    }

    #[test]
    fn sync_keeps_sibling_imdb_evidence_for_tmdb_cross_check() {
        let first = sample_record(1, "作品", "E01.mkv", 50, Some(11));
        let mut second = sample_record(2, "作品", "E02.mkv", 10, None);
        let link = super::LocalLink {
            path_hash: 1, work_id: Some(7), rank: 3, target_tmdb_id: Some(11),
            target_year: Some(2024), target_title: Some("Test".into()), target_original: None,
            target_media_type: Some("tv".into()), target_metadata_source: Some("tmdb".into()),
            target_category: Some("电视剧".into()), lock_folder: false,
            season_override: None, episode_offset: None, manual: false,
        };
        let links = std::collections::HashMap::from([(1, link)]);
        let single = super::group_links(std::slice::from_ref(&first), &links, &Default::default());
        assert_eq!(single["作品"].work_id, Some(7));
        second.imdb_id = Some("tt1234567".into());
        let records = [first.clone(), second];
        let group = super::group_links(&records, &links, &Default::default());
        assert_eq!(group["作品"].work_id, None);
        assert_eq!(group["作品"].tmdb_id, Some(11));
        assert_eq!(group["作品"].imdb_id.as_deref(), Some("tt1234567"));

        // P1-03: 同目录出现多个不同外部 ID 时，必须清除冲突 ID 并降级复核。
        let third = sample_record(3, "作品", "E03.mkv", 20, Some(22));
        let conflict_records = [first, third];
        let conflict_group = super::group_links(&conflict_records, &links, &Default::default());
        assert_eq!(conflict_group["作品"].work_id, None);
        assert_eq!(conflict_group["作品"].tmdb_id, None);
        assert_eq!(conflict_group["作品"].confidence, 1);
        assert_eq!(conflict_group["作品"].reason, Some("同目录存在多个外部 ID"));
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
        assert!(!deduped[0].external_id_conflict);
        assert_eq!(deduped[0].priority_score, 50);
        assert_eq!(deduped[1].path_hash, 3);
    }

    #[test]
    fn deduplicate_paths_and_records_preserve_conflicting_external_ids() {
        let mut reviews = std::collections::HashMap::new();
        let a = sample_record(42, "电影/作品A", "movie.mkv", 10, Some(111));
        let b = sample_record(42, "电影/作品A", "movie.mkv", 50, Some(222));
        let c = sample_record(42, "电影/作品A", "movie.mkv", 80, Some(333));

        // P1-01：同一 path_hash 出现互斥 TMDB ID 时，必须清空冲突 ID 并标记 external_id_conflict，且 3 条冲突行也不能覆盖回非冲突。
        let deduped = super::deduplicate_paths_with_reviews(vec![a, b, c], Some(&mut reviews));
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].tmdb_id, None);
        assert!(deduped[0].external_id_conflict);
        assert_eq!(reviews.get(&42).copied(), Some("同目录存在多个外部 ID"));

        let groups = super::group_links(&deduped, &Default::default(), &reviews);
        assert_eq!(groups["电影/作品A"].confidence, 1);
        assert!(groups["电影/作品A"].external_id_conflict);
        assert_eq!(groups["电影/作品A"].tmdb_id, None);

        // P1-01：同逻辑文件（不同 path_hash）互斥 IMDb ID 同样不得丢失冲突。
        let mut l1 = sample_record(101, "剧集/作品B", "E01.mkv", 10, None);
        l1.imdb_id = Some("tt1111111".into());
        let mut l2 = sample_record(102, "剧集/作品B", "E01.mkv", 30, None);
        l2.imdb_id = Some("tt2222222".into());
        let mut logical_reviews = std::collections::HashMap::new();
        let deduped_logical =
            super::deduplicate_records_with_reviews(vec![l1, l2], Some(&mut logical_reviews));
        assert_eq!(deduped_logical.len(), 1);
        assert_eq!(deduped_logical[0].imdb_id, None);
        assert!(deduped_logical[0].external_id_conflict);
        assert_eq!(
            logical_reviews.get(&deduped_logical[0].path_hash).copied(),
            Some("同目录存在多个外部 ID")
        );

        // 反例：同一 path_hash 仅一条带有效 ID、另一条无 ID 时，正常保留有效 ID 且不误报冲突。
        let ok_a = sample_record(77, "电影/作品C", "movie.mkv", 50, None);
        let ok_b = sample_record(77, "电影/作品C", "movie.mkv", 10, Some(555));
        let ok_deduped = super::deduplicate_paths(vec![ok_a, ok_b]);
        assert_eq!(ok_deduped.len(), 1);
        assert_eq!(ok_deduped[0].tmdb_id, Some(555));
        assert!(!ok_deduped[0].external_id_conflict);
    }

    #[test]
    fn group_links_blocks_non_tmdb_auto_reuse_but_preserves_manual_and_conflict_flag() {
        let mut rec = sample_record(1, "作品", "E01.mkv", 50, Some(11));
        // P0-01 正例：非 TMDB / 无 tmdb_id / 网盘目录 严禁通过自动复用分支（rank > 2）命中。
        for (source, tmdb_id, category) in [
            ("local", None, "电影"),
            ("douban", None, "电视剧"),
            ("bangumi", None, "动漫"),
            ("tmdb", None, "电视剧"),
            ("tmdb", Some(11), "网盘目录"),
        ] {
            let link = super::LocalLink {
                path_hash: 1,
                work_id: Some(9),
                rank: 4,
                target_tmdb_id: tmdb_id,
                target_year: Some(2024),
                target_title: Some("Test".into()),
                target_original: None,
                target_media_type: Some("tv".into()),
                target_metadata_source: Some(source.into()),
                target_category: Some(category.into()),
                lock_folder: false,
                season_override: None,
                episode_offset: None,
                manual: false,
            };
            let links = std::collections::HashMap::from([(1, link)]);
            let groups = super::group_links(std::slice::from_ref(&rec), &links, &Default::default());
            assert_eq!(groups["作品"].work_id, None, "{source}/{tmdb_id:?}/{category}");
        }

        // P0-01 反例：人工锁定 / manual_override（rank <= 2）允许绑定豆瓣/本地等非 TMDB 作品。
        let manual_link = super::LocalLink {
            path_hash: 1,
            work_id: Some(99),
            rank: 1,
            target_tmdb_id: None,
            target_year: Some(2024),
            target_title: Some("Test".into()),
            target_original: None,
            target_media_type: Some("tv".into()),
            target_metadata_source: Some("douban".into()),
            target_category: Some("电视剧".into()),
            lock_folder: true,
            season_override: None,
            episode_offset: None,
            manual: true,
        };
        let manual_groups = super::group_links(
            std::slice::from_ref(&rec),
            &std::collections::HashMap::from([(1, manual_link)]),
            &Default::default(),
        );
        assert_eq!(manual_groups["作品"].work_id, Some(99));

        // P0-02：存在其他 review 文案时，external_id_conflict 仍必须独立保留。
        rec.external_id_conflict = true;
        let reviews = std::collections::HashMap::from([(1, "索引路径与物理路径的年份或 ID 冲突")]);
        let conflict_groups =
            super::group_links(std::slice::from_ref(&rec), &Default::default(), &reviews);
        assert!(conflict_groups["作品"].external_id_conflict);
        assert_eq!(conflict_groups["作品"].confidence, 1);
        assert_eq!(
            conflict_groups["作品"].reason,
            Some("索引路径与物理路径的年份或 ID 冲突")
        );

        // P2-01：若同目录下另一文件因外部 ID 冲突已清零，不得继续保留其余兄弟文件的单个 tmdb_id。
        let ok_sibling = sample_record(1, "作品", "E01.mkv", 50, Some(111));
        let mut cleared_sibling = sample_record(2, "作品", "E02.mkv", 10, None);
        cleared_sibling.external_id_conflict = true;
        let mixed_records = [ok_sibling, cleared_sibling];
        let mixed_groups =
            super::group_links(&mixed_records, &Default::default(), &Default::default());
        assert!(mixed_groups["作品"].external_id_conflict);
        assert_eq!(mixed_groups["作品"].tmdb_id, None);
        assert_eq!(mixed_groups["作品"].confidence, 1);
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
