use super::{parser, tokens, words, ParsedStrmRecord};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};

pub(super) fn movie_key(parent: &str, title: &str, year: Option<i32>) -> String {
    let title = tokens::title_key(title);
    match year {
        Some(year) => format!("{parent}::{title}({year})"),
        None => format!("{parent}::{title}"),
    }
}

pub(super) fn refine(records: &mut [ParsedStrmRecord], rules: &[words::Word]) {
    static INDEX: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"^[A-Z]\s+([\u{4e00}-\u{9fa5}].*)").expect("固定索引表达式"));
    let mut numbered: HashMap<String, HashSet<i32>> = HashMap::new();
    let mut indexed: HashMap<String, HashSet<String>> = HashMap::new();
    for rec in records.iter() {
        let parent = rec.alist_path.rsplit_once('/').map_or("", |(p, _)| p);
        let (stem, _) =
            parser::video_stem_container(&rec.file_name).unwrap_or((&rec.file_name, String::new()));
        let (stem, _) = words::apply(rules, stem, &mut Vec::new());
        if let Some(ep) = tokens::bare(&stem) {
            numbered.entry(parent.to_owned()).or_default().insert(ep);
        }
        for (p, leaf) in directories(parent) {
            if INDEX.is_match(leaf) {
                indexed.entry(p.into()).or_default().insert(leaf.into());
            }
        }
    }
    refine_collection_titles(records, rules);
    for rec in records {
        let parent = rec.alist_path.rsplit_once('/').map_or("", |(p, _)| p);
        if rec.inferred_media_type == "movie"
            && numbered.get(parent).is_some_and(|eps| eps.len() > 1)
        {
            let stem = rec
                .file_name
                .rsplit_once('.')
                .map_or(rec.file_name.as_str(), |(s, _)| s);
            let (stem, offset) = words::apply(rules, stem, &mut Vec::new());
            if let Some(ep) = tokens::bare(&stem) {
                rec.inferred_media_type = "tv".into();
                if rec.inferred_category == "电影" {
                    rec.inferred_category = "电视剧".into();
                }
                rec.season_number = 1;
                rec.episode_number = ep.saturating_add(offset).max(1);
                if rec.root_dir.contains("::") {
                    rec.root_dir = parent.trim_start_matches('/').to_owned();
                }
            }
        }
        if let Some((_, leaf)) = directories(parent).find(|(p, leaf)| {
            indexed
                .get(*p)
                .is_some_and(|leaves| leaves.len() > 1 && leaves.contains(*leaf))
        }) {
            if let Some(caps) = INDEX.captures(leaf) {
                let (name, _) = words::apply(rules, &caps[1], &mut Vec::new());
                let parsed = tokens::scan(&name);
                let (raw, _) = words::apply(rules, leaf, &mut Vec::new());
                let raw = tokens::scan(&raw);
                if !parsed.title.is_empty()
                    && (rec.raw_folder_name == leaf || rec.clean_title == raw.title)
                {
                    if rec.inferred_media_type == "movie" && rec.root_dir.contains("::") {
                        rec.root_dir =
                            movie_key(parent.trim_start_matches('/'), &parsed.title, rec.year);
                    }
                    rec.clean_title = parsed.title;
                    rec.en_title = parsed.english.or_else(|| rec.en_title.take());
                }
            }
        }
    }
}

pub(super) fn refine_collection_titles(records: &mut [ParsedStrmRecord], rules: &[words::Word]) {
    fn collection(rec: &ParsedStrmRecord) -> Option<(&str, i32)> {
        if rec.inferred_media_type != "movie" {
            return None;
        }
        let (parent, leaf) = rec.root_dir.rsplit_once('/')?;
        if !parser::is_pure_tmdb_segment(leaf) || parent.is_empty() {
            return None;
        }
        let parent_leaf = parent.rsplit('/').next()?;
        let parsed = tokens::scan(parent_leaf);
        if parsed.season.is_some() || parsed.year.is_some() {
            return None;
        }
        Some((parent, rec.tmdb_id?))
    }

    let mut grouped: HashMap<String, HashSet<i32>> = HashMap::new();
    for rec in records.iter() {
        if let Some((p, id)) = collection(rec) {
            grouped.entry(p.to_owned()).or_default().insert(id);
        }
    }
    for rec in records {
        if !collection(rec).is_some_and(|(p, _)| grouped.get(p).is_some_and(|ids| ids.len() > 1)) {
            continue;
        }
        let Some((stem, _)) = parser::video_stem_container(&rec.file_name) else {
            continue;
        };
        let (stem, _) = words::apply(rules, stem, &mut Vec::new());
        let tokens = tokens::scan(&stem);
        if tokens.title.is_empty() {
            continue;
        }
        rec.raw_folder_name = stem;
        rec.clean_title = tokens.title;
        rec.en_title = tokens.english;
        rec.year = tokens.year.or(rec.year);
        (rec.version_tag, rec.priority_score) = parser::extract_version_tag_and_score(
            &rec.alist_path,
            &rec.file_name,
            &rec.clean_title,
            &rec.container,
        );
    }
}

fn directories(mut path: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let (parent, leaf) = path.rsplit_once('/')?;
        path = parent;
        Some((parent, leaf))
    })
}
