use super::{
    file_info::{episode_number, physical_dir, FileInfo},
    movie_key,
};
use crate::{
    model::ParsedStrmRecord,
    path,
    recognizer::{BARE_EPISODE_NEEDS_CONTEXT, YEARLESS_TITLE_CONFLICT},
    scoring, tokens, words,
};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};

static DIFF_NUM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"0*(\d{1,4})").expect("固定差分集号表达式"));
static SECONDARY_NUM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(?:[^0-9]+)?([0-9]{1,4})(?:$|[^0-9])").expect("valid sec num re"));

pub struct TvDirTarget<'a> {
    pub key: &'a str,
    pub dir: &'a str,
    pub folder: &'a tokens::Tokens,
}

pub fn clear_conflict(rec: &ParsedStrmRecord, reviews: &mut HashMap<i64, &'static str>) {
    if matches!(
        reviews.get(&rec.path_hash).copied(),
        Some(
            "目录与文件的片名冲突"
                | "目录与文件的发行年份冲突"
                | YEARLESS_TITLE_CONFLICT
                | BARE_EPISODE_NEEDS_CONTEXT
                | "目录形态待定性"
                | "非影视合集目录"
                | "同一物理目录有多个片名，文件归属不明"
                | "合集目录下缺少明确的单集或电影信息"
        )
    ) {
        reviews.remove(&rec.path_hash);
    }
}

pub fn set_directory(
    rec: &mut ParsedStrmRecord,
    dir: &str,
    folder: &tokens::Tokens,
    shape: &str,
    reviews: &mut HashMap<i64, &'static str>,
) {
    rec.root_dir = dir.trim_start_matches('/').to_owned();
    rec.raw_folder_name = dir.rsplit('/').next().unwrap_or_default().to_owned();
    rec.clean_title = if folder.title.is_empty() {
        rec.raw_folder_name.clone()
    } else {
        folder.title.clone()
    };
    rec.en_title.clone_from(&folder.english);
    rec.year = folder.year;
    rec.needs_dir_classify = shape == "pending_classify";
    rec.is_non_film = shape == "non_film";
    rec.episodes_unresolved = false;
    clear_conflict(rec, reviews);
    if rec.needs_dir_classify {
        reviews.insert(rec.path_hash, "目录形态待定性");
    } else if rec.is_non_film {
        reviews.insert(rec.path_hash, "非影视合集目录");
    }
}

pub fn set_movie(
    rec: &mut ParsedStrmRecord,
    file: &FileInfo,
    reviews: &mut HashMap<i64, &'static str>,
) {
    clear_conflict(rec, reviews);
    rec.needs_dir_classify = false;
    rec.is_non_film = false;
    rec.episodes_unresolved = false;
    rec.inferred_media_type = "movie".into();
    rec.is_special = false;
    rec.sub_title = None;
    rec.season_number = 0;
    rec.episode_number = 1;
    rec.air_date = None;
    rec.year = file.year;
    rec.raw_folder_name.clone_from(&file.stem);
    rec.clean_title = if file.token.title.is_empty() {
        file.stem.clone()
    } else {
        file.token.title.clone()
    };
    rec.en_title.clone_from(&file.token.english);
    rec.root_dir = movie_key(
        physical_dir(rec).trim_start_matches('/'),
        &rec.clean_title,
        file.year,
    );
    rec.inferred_category = path::infer_category_from_segments(
        &physical_dir(rec).split('/').skip(1).collect::<Vec<_>>(),
        false,
    );
    (rec.version_tag, rec.priority_score) = scoring::extract_version_tag_and_score(
        &rec.alist_path,
        &rec.file_name,
        &rec.clean_title,
        &rec.container,
    );
}

pub fn set_tv(
    rec: &mut ParsedStrmRecord,
    file: &FileInfo,
    target: &TvDirTarget<'_>,
    reviews: &mut HashMap<i64, &'static str>,
) {
    let old_season = rec.season_number;
    let old_ep = rec.episode_number;
    set_directory(rec, target.dir, target.folder, "tv_folder", reviews);
    rec.root_dir = target.key.to_owned();
    rec.inferred_media_type = "tv".into();
    if rec.inferred_category == "电影" {
        rec.inferred_category = "电视剧".into();
    }
    rec.file_year = file.year;
    rec.air_date.clone_from(&file.token.date);
    rec.season_number = if rec.is_special {
        0
    } else {
        file.season
            .or(file.token.season)
            .or(target.folder.season)
            .unwrap_or(old_season.max(1))
    };
    if target.folder.season.is_some_and(|s| s > 1) {
        rec.year = None;
    }
    if rec.year.is_none() && rec.season_number == 1 {
        rec.year = file.year;
    }
    let secondary = || {
        tokens::episode_label(&file.stem, true)
            .map(|(_, ep)| ep)
            .or_else(|| tokens::loose(&file.stem))
            .or_else(|| {
                SECONDARY_NUM_RE
                    .captures(&file.token.title)
                    .and_then(|c| episode_number(&c[1]))
            })
    };
    rec.episode_number = if file.season.is_some() || !file.explicit() {
        file.number
            .or_else(secondary)
            .map(|n| n.saturating_add(file.offset).max(1))
            .unwrap_or(old_ep)
    } else {
        old_ep
    };
}

/// 同季多文件集号差分补全。
pub fn resolve_stacked_episodes(records: &mut [ParsedStrmRecord], rules: &[words::Word]) {
    let mut season_totals: HashMap<(String, i32), usize> = HashMap::new();
    let mut groups: HashMap<(String, i32, i32), Vec<usize>> = HashMap::new();
    for (idx, rec) in records.iter().enumerate() {
        if rec.inferred_media_type == "tv"
            && !rec.is_special
            && !rec.needs_dir_classify
            && !rec.is_non_film
        {
            *season_totals
                .entry((rec.root_dir.clone(), rec.season_number))
                .or_insert(0) += 1;
            if rec.air_date.is_none() {
                groups
                    .entry((rec.root_dir.clone(), rec.season_number, rec.episode_number))
                    .or_default()
                    .push(idx);
            }
        }
    }

    for ((root_dir, season_number, ep_num), indices) in groups {
        let season_total = season_totals
            .get(&(root_dir, season_number))
            .copied()
            .unwrap_or(0);
        if should_split_stacked(records, &indices, ep_num, season_total) {
            split_stacked_group(records, &indices, rules);
        }
    }
}

fn should_split_stacked(
    records: &[ParsedStrmRecord],
    indices: &[usize],
    ep_num: i32,
    season_total: usize,
) -> bool {
    if indices.len() < 3 {
        return false;
    }
    if ep_num != 1 && indices.len() * 5 < season_total * 4 {
        return false;
    }
    let unique_names: HashSet<&str> = indices
        .iter()
        .map(|&i| records[i].file_name.as_str())
        .collect();
    unique_names.len() >= 3
        && !indices
            .iter()
            .any(|&i| tokens::has_explicit_episode_token(&records[i].file_name))
}

fn split_stacked_group(records: &mut [ParsedStrmRecord], indices: &[usize], rules: &[words::Word]) {
    let stems: Vec<(usize, Vec<char>, i32)> = indices
        .iter()
        .map(|&i| {
            let (stem, _) = path::video_stem_container(&records[i].file_name)
                .unwrap_or((&records[i].file_name, String::new()));
            let (cleaned, offset) = words::apply(rules, stem, &mut Vec::new());
            (i, cleaned.chars().collect::<Vec<char>>(), offset)
        })
        .collect();

    let (lcp, lcs) = compute_lcp_lcs(&stems);
    let mut extracted = Vec::with_capacity(stems.len());
    let mut distinct_eps = HashSet::new();
    for (i, chars, offset) in &stems {
        let end = chars.len().saturating_sub(lcs);
        let diff: String = if lcp < end {
            chars[lcp..end].iter().collect()
        } else {
            String::new()
        };
        let ep = DIFF_NUM_RE
            .captures_iter(&diff)
            .filter_map(|c| c.get(1)?.as_str().parse::<i32>().ok())
            .find(|&n| {
                (1..=2999).contains(&n)
                    && !(1900..=2099).contains(&n)
                    && !matches!(n, 264 | 265 | 480 | 720 | 1080 | 2160)
            });
        if let Some(n) = ep {
            distinct_eps.insert(n);
        }
        extracted.push((*i, ep, *offset));
    }

    if distinct_eps.len() == indices.len() {
        for (i, ep, offset) in extracted {
            if let Some(n) = ep {
                records[i].episode_number = n.saturating_add(offset).max(1);
            }
        }
    }
}

fn compute_lcp_lcs(stems: &[(usize, Vec<char>, i32)]) -> (usize, usize) {
    let min_len = stems
        .iter()
        .map(|(_, chars, _)| chars.len())
        .min()
        .unwrap_or(0);
    let mut lcp = 0;
    while lcp < min_len {
        let ch = stems[0].1[lcp];
        if stems.iter().all(|(_, chars, _)| chars[lcp] == ch) {
            lcp += 1;
        } else {
            break;
        }
    }
    let mut lcs = 0;
    while lcp + lcs < min_len {
        let ch = stems[0].1[stems[0].1.len() - 1 - lcs];
        if stems
            .iter()
            .all(|(_, chars, _)| chars[chars.len() - 1 - lcs] == ch)
        {
            lcs += 1;
        } else {
            break;
        }
    }
    while lcp > 0 && stems[0].1[lcp - 1].is_ascii_digit() {
        lcp -= 1;
    }
    while lcs > 0 && stems[0].1[stems[0].1.len() - lcs].is_ascii_digit() {
        lcs -= 1;
    }
    (lcp, lcs)
}

pub fn mark_collisions(records: &mut [ParsedStrmRecord], rules: &[words::Word]) {
    let mut cores = HashMap::<(&str, i32), HashSet<String>>::new();
    for rec in records.iter().filter(|r| {
        r.inferred_media_type == "tv"
            && !r.needs_dir_classify
            && !r.is_non_film
            && r.air_date.is_none()
            && matches!(r.season_number, 0 | 1)
            && r.episode_number == 1
    }) {
        let f = FileInfo::new(rec, rules);
        if f.explicit() || f.number.is_some() {
            continue;
        }
        let core = tokens::title_key(&f.token.title);
        if !core.is_empty() {
            cores
                .entry((physical_dir(rec), rec.season_number))
                .or_default()
                .insert(core);
        }
    }
    let unresolved: HashSet<String> = cores
        .into_iter()
        .filter(|(_, names)| names.len() >= 3)
        .map(|((dir, _), _)| dir.to_owned())
        .collect();
    for rec in records {
        rec.episodes_unresolved =
            rec.inferred_media_type == "tv" && unresolved.contains(physical_dir(rec));
    }
}
