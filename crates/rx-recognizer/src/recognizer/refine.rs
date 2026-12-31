use crate::{
    classify,
    model::{ManualReparseSuggestion, ParsedStrmRecord},
    path,
    recognizer::preview_episode,
    scoring, tokens, words,
};
use std::collections::{HashMap, HashSet};

pub fn refine_collection_titles(records: &mut [ParsedStrmRecord], rules: &[words::Word]) {
    let mut grouped: HashMap<String, HashSet<i32>> = HashMap::new();
    for rec in records.iter() {
        if let Some((parent, id)) = pure_tmdb_collection_parent(rec) {
            grouped.entry(parent.to_owned()).or_default().insert(id);
        }
    }
    for rec in records {
        if pure_tmdb_collection_parent(rec)
            .is_none_or(|(p, _)| grouped.get(p).is_none_or(|ids| ids.len() <= 1))
        {
            continue;
        }
        let Some((stem, _)) = path::video_stem_container(&rec.file_name) else {
            continue;
        };
        let (stem, _) = words::apply(rules, stem, &mut Vec::new());
        let parsed = tokens::scan(&stem);
        if parsed.title.is_empty() {
            continue;
        }
        rec.raw_folder_name = stem;
        rec.clean_title = parsed.title;
        rec.en_title = parsed.english;
        rec.year = parsed.year.or(rec.year);
        (rec.version_tag, rec.priority_score) = scoring::extract_version_tag_and_score(
            &rec.alist_path,
            &rec.file_name,
            &rec.clean_title,
            &rec.container,
        );
    }
}

fn pure_tmdb_collection_parent(rec: &ParsedStrmRecord) -> Option<(&str, i32)> {
    if rec.inferred_media_type != "movie" {
        return None;
    }
    let (parent, leaf) = rec.root_dir.rsplit_once('/')?;
    if !classify::is_pure_tmdb_segment(leaf) || parent.is_empty() {
        return None;
    }
    let parent_leaf = parent.rsplit('/').next()?;
    let parsed = tokens::scan(parent_leaf);
    if parsed.season.is_some() || parsed.year.is_some() {
        return None;
    }
    Some((parent, rec.tmdb_id?))
}

/// 供后台“手动维护 -> 重新解析 STRM 预览”使用的增强解析器。
pub fn reparse_file_for_manual_preview(
    alist_path: &str,
    file_name: &str,
    container: &str,
    clean_title: &str,
    folder_file_count: usize,
) -> ManualReparseSuggestion {
    let (version_tag, priority_score) =
        scoring::extract_version_tag_and_score(alist_path, file_name, clean_title, container);
    let (season_number, episode_number, detected_rule) =
        preview_episode(file_name, alist_path, folder_file_count);
    ManualReparseSuggestion {
        season_number,
        episode_number,
        version_tag,
        priority_score,
        detected_rule: detected_rule.to_owned(),
    }
}
