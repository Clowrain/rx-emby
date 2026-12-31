use crate::{
    compute_dir_key, encode_version_flags,
    model::ParsedStrmRecord,
    path::relative_sub_dir,
    recognizer::compute_parse_confidence,
};
use rx_core::models::{MediaSource, ProviderKind, SyncFolder};
use serde_json::json;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct FolderMatch {
    pub episodes_unresolved: bool,
    pub needs_dir_classify: bool,
    pub is_non_film: bool,
    pub confidence: i16,
    pub tmdb_id: Option<i32>,
    pub imdb_id: Option<String>,
    pub reason: Option<&'static str>,
    pub external_id_conflict: bool,
}

#[derive(Default)]
struct FolderEvidence<'a> {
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

/// 按逻辑目录聚合解析证据，生成目录级置信度、冲突标记和外部 ID。
pub fn build_folder_matches<'a>(
    records: &'a [ParsedStrmRecord],
    reviews: &HashMap<i64, &'static str>,
) -> HashMap<&'a str, FolderMatch> {
    let mut evidence = HashMap::<&str, FolderEvidence<'_>>::new();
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
        let group = groups
            .entry(rec.root_dir.as_str())
            .or_insert_with(|| init_folder_match(folder));
        let has_id = rec.tmdb_id.is_some() || rec.imdb_id.is_some();
        let lexical = compute_parse_confidence(&rec.clean_title, rec.year, rec.en_title.as_deref());
        if lexical == 1 && !has_id {
            group.reason.get_or_insert("片名过短、含噪音或属于结构词");
        } else if !has_id && rec.year.is_none() {
            group.confidence = group.confidence.min(2);
        }
    }
    for group in groups.values_mut() {
        if group.reason.is_some() || group.external_id_conflict {
            group.confidence = 1;
        }
    }
    groups
}

fn init_folder_match(folder: &FolderEvidence<'_>) -> FolderMatch {
    let has_multi_external_id = folder.tmdb_ids.len() > 1 || folder.imdb_ids.len() > 1;
    let external_id_conflict = folder.external_id_conflict || has_multi_external_id;
    let reason = folder.reason.or_else(|| {
        if external_id_conflict {
            Some("同目录存在多个外部 ID")
        } else if folder.media_types.len() > 1 || folder.titles.len() > 1 {
            Some("同目录的片名或类型不一致")
        } else if folder.air_dates.len() < 3
            && folder
                .years
                .iter()
                .min()
                .zip(folder.years.iter().max())
                .is_some_and(|(a, b)| a.abs_diff(*b) > 1)
        {
            Some("同目录的发行年份冲突")
        } else {
            None
        }
    });
    FolderMatch {
        confidence: 3,
        reason,
        external_id_conflict,
        episodes_unresolved: folder.episodes_unresolved,
        needs_dir_classify: folder.needs_dir_classify
            && !folder.episodes_unresolved
            && !folder.is_non_film,
        is_non_film: folder.is_non_film,
        tmdb_id: (!folder.tmdb_conflict_cleared && folder.tmdb_ids.len() == 1)
            .then(|| folder.tmdb_ids.iter().next().copied())
            .flatten(),
        imdb_id: (!folder.imdb_conflict_cleared && folder.imdb_ids.len() == 1)
            .then(|| folder.imdb_ids.iter().next().map(|id| (*id).to_owned()))
            .flatten(),
    }
}

/// 将代表记录与目录匹配结果组装为 `rx_core::models::SyncFolder`（保留人工锁定目录的绑定字段）。
pub fn build_sync_folder(
    rep: &ParsedStrmRecord,
    group: &FolderMatch,
    content_hash: i64,
    provider: ProviderKind,
    existing: Option<&SyncFolder>,
) -> SyncFolder {
    let dir_key = compute_dir_key(&rep.root_dir);
    // 新建目录置 0，交由 rx-db 按 (source_provider, dir_key) upsert 分配/复用真实主键。
    let folder_id = existing.map_or(0, |f| f.id);
    if let Some(prev) = existing.filter(|f| f.is_locked) {
        let mut locked = prev.clone();
        locked.content_hash = content_hash;
        locked.episodes_unresolved = group.episodes_unresolved;
        return locked;
    }

    let scrape_state = if group.needs_dir_classify {
        "pending_classify"
    } else if let Some(prev) = existing {
        if prev.work_id.is_some() {
            prev.scrape_state.as_str()
        } else {
            "pending"
        }
    } else {
        "pending"
    };

    let meta = json!({
        "en_title": rep.en_title,
        "parse_reason": group.reason,
        "external_id_conflict": group.external_id_conflict,
        "is_non_film": group.is_non_film,
        "provider_meta": rep.provider_meta_json,
    });

    SyncFolder {
        id: folder_id,
        work_id: existing.and_then(|f| f.work_id),
        dir_key,
        content_hash,
        root_dir: rep.root_dir.clone(),
        raw_folder_name: truncate_chars(&rep.raw_folder_name, 255),
        clean_title: truncate_chars(&rep.clean_title, 255),
        inferred_media_type: rep.inferred_media_type.clone(),
        category: rep.inferred_category.clone(),
        year: rep.year,
        parsed_tmdb_id: group.tmdb_id,
        parsed_imdb_id: group.imdb_id.clone(),
        scrape_state: scrape_state.to_owned(),
        parse_confidence: group.confidence,
        match_tier: existing.map_or(0, |f| if f.work_id.is_some() { f.match_tier } else { 0 }),
        episodes_unresolved: group.episodes_unresolved,
        is_locked: false,
        is_ignored: existing.is_some_and(|f| f.is_ignored),
        source_provider: provider,
        provider_meta_json: meta,
    }
}

/// 将解析记录转为 `rx_core::models::MediaSource`，保留 `xxh3_64` 路径哈希与来源标识。
pub fn build_media_source(
    rec: &ParsedStrmRecord,
    folder_id: i64,
    provider: ProviderKind,
    existing: Option<&MediaSource>,
) -> MediaSource {
    // 新建片源置 0，交由 rx-db 按 (source_provider, path_hash) upsert 分配/复用真实主键。
    let source_id = existing.map_or(0, |s| s.id);
    let priority_score = i16::try_from(rec.priority_score).unwrap_or(i16::MAX);
    MediaSource {
        id: source_id,
        folder_id,
        path: rec.alist_path.clone(),
        path_hash: rec.path_hash,
        sub_dir: relative_sub_dir(rec).to_owned(),
        file_name: rec.file_name.clone(),
        container: rec.container.clone(),
        file_size_bytes: existing.and_then(|s| s.file_size_bytes),
        season_number: rec.season_number,
        episode_number: rec.episode_number,
        priority_score,
        priority_override: existing.and_then(|s| s.priority_override),
        version_tag: truncate_chars(&rec.version_tag, 128),
        version_flags: encode_version_flags(&rec.version_tag),
        subtitles: rec.subtitles.clone(),
        source_provider: provider,
        provider_meta_json: rec.provider_meta_json.clone(),
    }
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}
