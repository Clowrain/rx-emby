use crate::model::ParsedStrmRecord;
use std::collections::{hash_map::Entry, HashMap};
use xxhash_rust::xxh3::Xxh3;

pub fn record_rank(r: &ParsedStrmRecord) -> (bool, bool, i32) {
    (r.tmdb_id.is_some(), !r.has_noise_prefix, r.priority_score)
}

fn record_tie_key(r: &ParsedStrmRecord) -> (&str, &str, i32, i32, &str, i64) {
    (
        &r.alist_path,
        &r.root_dir,
        r.season_number,
        r.episode_number,
        &r.file_name,
        r.path_hash,
    )
}

fn merge_duplicate_record(
    prev: &mut ParsedStrmRecord,
    incoming: ParsedStrmRecord,
    reviews: Option<&mut HashMap<i64, &'static str>>,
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

    let incoming_wins =
        (record_rank(&incoming), record_tie_key(&incoming)) > (record_rank(prev), record_tie_key(prev));
    if incoming_wins {
        *prev = incoming;
    }
    prev.tmdb_id = merged_tmdb;
    prev.imdb_id = merged_imdb;
    prev.external_id_conflict = external_id_conflict;

    if let Some(reviews) = reviews {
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
            reviews.entry(winner_hash).or_insert("同目录存在多个外部 ID");
        }
    }
}

pub fn deduplicate_paths_with_reviews(
    records: Vec<ParsedStrmRecord>,
    mut reviews: Option<&mut HashMap<i64, &'static str>>,
) -> Vec<ParsedStrmRecord> {
    let mut slots = HashMap::<i64, usize>::new();
    let mut unique = Vec::with_capacity(records.len());
    for rec in records {
        match slots.entry(rec.path_hash) {
            Entry::Occupied(slot) => {
                merge_duplicate_record(&mut unique[*slot.get()], rec, reviews.as_deref_mut());
            }
            Entry::Vacant(slot) => {
                slot.insert(unique.len());
                unique.push(rec);
            }
        }
    }
    unique.sort_unstable_by_key(|rec| rec.path_hash);
    unique
}

fn same_file_hash(rec: &ParsedStrmRecord) -> u64 {
    let mut hasher = Xxh3::new();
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
/// 1. 相同物理 path_hash 聚合冲突外部 ID 并择优保留；
/// 2. 同逻辑目录同集数下末级文件名一致时聚合冲突外部 ID 并保留高权重版本。
pub fn deduplicate_records_with_reviews(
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
            Entry::Vacant(entry) => {
                entry.insert(DedupSlot::One(idx));
            }
            Entry::Occupied(mut entry) => match entry.get_mut() {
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

pub fn folder_representatives<'a>(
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
