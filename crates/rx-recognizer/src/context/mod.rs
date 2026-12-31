mod classify_dir;
mod file_info;
mod mutate;
mod tree;

use crate::{
    classify,
    model::ParsedStrmRecord,
    recognizer::{
        refine::refine_collection_titles, BARE_EPISODE_NEEDS_CONTEXT, YEARLESS_TITLE_CONFLICT,
    },
    tokens, words,
};
use classify_dir::{classify, infer_see};
use file_info::{directories, is_year, physical_dir, scan_dir, series_year, FileInfo};
use mutate::{
    clear_conflict, mark_collisions, resolve_stacked_episodes, set_directory, set_movie, set_tv,
    TvDirTarget,
};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use tree::{build_dir_tree, resolve_group_root, DirTree, GroupRootInput};

pub(super) static INDEX_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([A-Z0-9])\s+([\u{4e00}-\u{9fa5}A-Za-z0-9].*)").expect("固定索引表达式")
});

pub fn movie_key(parent: &str, title: &str, year: Option<i32>) -> String {
    let title = tokens::title_key(title);
    match year {
        Some(year) => format!("{parent}::{title}({year})"),
        None => format!("{parent}::{title}"),
    }
}

pub fn is_extra_dir(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "extras"
            | "featurettes"
            | "bonus"
            | "behind the scenes"
            | "deleted scenes"
            | "花絮"
            | "特典"
            | "幕后"
    )
}

pub fn refine(
    records: &mut [ParsedStrmRecord],
    rules: &[words::Word],
    reviews: &mut HashMap<i64, &'static str>,
) {
    let mut tree = build_dir_tree(records, rules);
    let groups = std::mem::take(&mut tree.groups);
    for (dir, indices) in groups {
        refine_group(records, &tree, &dir, &indices, rules, reviews);
    }
    refine_collection_titles(records, rules);
    strip_index_prefixes(records, &tree.indexed, rules);
    resolve_stacked_episodes(records, rules);
    mark_collisions(records, rules);
}

struct GroupShapeApply<'a> {
    shape: &'a str,
    structural: bool,
    dir: &'a str,
    leaf: &'a str,
    year_dir: bool,
    root: &'a str,
    dir_ep: Option<i32>,
    common_year: Option<i32>,
    folder: &'a tokens::Tokens,
    work: &'a tokens::Tokens,
    tv_target: TvDirTarget<'a>,
}

fn refine_group(
    records: &mut [ParsedStrmRecord],
    tree: &DirTree,
    dir: &str,
    indices: &[usize],
    rules: &[words::Word],
    reviews: &mut HashMap<i64, &'static str>,
) {
    let (above, leaf) = dir.rsplit_once('/').unwrap_or(("", ""));
    let folder = scan_dir(leaf, rules);
    let mut files: Vec<_> = indices
        .iter()
        .map(|&i| FileInfo::new(&records[i], rules))
        .collect();
    let dir_ep = tree.episode_dirs.get(dir).copied();
    let root_input = GroupRootInput {
        records,
        tree,
        dir,
        above,
        leaf,
        folder: &folder,
        indices,
        files: &files,
        dir_ep,
        rules,
    };
    let (root, logical) = resolve_group_root(&root_input);

    let structural = dir_ep.is_some()
        || folder.season.is_some()
        || tokens::extract_se_season_subdir(leaf).is_some();
    let shape = if records[indices[0]].is_non_film {
        "non_film"
    } else {
        classify(&mut files, structural)
    };
    if shape == "tv_folder" {
        infer_see(&mut files);
    }
    let work = scan_dir(root, rules);
    let title = logical
        .as_deref()
        .unwrap_or_else(|| root.trim_start_matches('/'));
    let ctx = GroupShapeApply {
        shape,
        structural,
        dir,
        leaf,
        year_dir: is_year(leaf),
        root,
        dir_ep,
        common_year: work.year.or_else(|| series_year(&files)),
        folder: &folder,
        work: &work,
        tv_target: TvDirTarget {
            key: title,
            dir: root,
            folder: &work,
        },
    };
    for (&idx, file) in indices.iter().zip(&mut files) {
        apply_record_shape(&mut records[idx], file, &ctx, reviews);
    }
}

fn apply_record_shape(
    rec: &mut ParsedStrmRecord,
    file: &mut FileInfo,
    ctx: &GroupShapeApply<'_>,
    reviews: &mut HashMap<i64, &'static str>,
) {
    if let Some(ep) = ctx.dir_ep {
        file.number = Some(ep);
        file.season = Some(ctx.work.season.unwrap_or(1));
    }
    match ctx.shape {
        "tv_folder" if !ctx.structural && file.independent_movie(ctx.common_year) => {
            set_movie(rec, file, reviews);
        }
        "tv_folder" => {
            set_tv(rec, file, &ctx.tv_target, reviews);
            if ctx.year_dir && ctx.root != ctx.dir && rec.air_date.is_some() && ctx.work.year.is_none()
            {
                rec.year = ctx.leaf.parse().ok();
            }
        }
        "movie_bucket" => set_movie(rec, file, reviews),
        "single_movie" if rec.inferred_media_type == "tv" && !rec.is_special => {
            set_movie(rec, file, reviews);
        }
        "single_movie" if rec.root_dir.contains("::") && !rec.is_special => {
            clear_conflict(rec, reviews);
        }
        "single_movie" => {}
        "pending_classify" | "non_film" => {
            set_directory(rec, ctx.dir, ctx.folder, ctx.shape, reviews);
        }
        _ if ctx.year_dir && ctx.root != ctx.dir => {
            set_directory(rec, ctx.root, ctx.work, "year", reviews);
        }
        _ => {}
    }
}

fn strip_index_prefixes(
    records: &mut [ParsedStrmRecord],
    indexed: &HashMap<String, HashSet<String>>,
    rules: &[words::Word],
) {
    for rec in records.iter_mut() {
        let parent = rec.alist_path.rsplit_once('/').map_or("", |(p, _)| p);
        let matched = directories(parent).find(|(p, leaf)| {
            indexed
                .get(*p)
                .is_some_and(|leaves| leaves.len() > 1 && leaves.contains(*leaf))
        });
        let Some((_, leaf)) = matched else {
            continue;
        };
        let Some(caps) = INDEX_RE.captures(leaf) else {
            continue;
        };
        let (name, _) = words::apply(rules, &caps[2], &mut Vec::new());
        let parsed = tokens::scan(&name);
        let (raw, _) = words::apply(rules, leaf, &mut Vec::new());
        let raw = tokens::scan(&raw);
        if !parsed.title.is_empty()
            && (rec.raw_folder_name == leaf || rec.clean_title == raw.title)
        {
            if rec.inferred_media_type == "movie" && rec.root_dir.contains("::") {
                rec.root_dir = movie_key(parent.trim_start_matches('/'), &parsed.title, rec.year);
            }
            rec.clean_title = parsed.title;
            rec.en_title = parsed.english.or_else(|| rec.en_title.take());
        }
    }
}

pub fn review_siblings(records: &[ParsedStrmRecord], reviews: &mut HashMap<i64, &'static str>) {
    let mut titles = HashMap::new();
    for rec in records {
        if rec.inferred_media_type == "tv"
            && matches!(
                reviews.get(&rec.path_hash).copied(),
                Some(YEARLESS_TITLE_CONFLICT | BARE_EPISODE_NEEDS_CONTEXT)
            )
        {
            reviews.remove(&rec.path_hash);
        }
        if tokens::release_residue(&rec.clean_title)
            || rec.en_title.as_deref().is_some_and(tokens::release_residue)
        {
            reviews
                .entry(rec.path_hash)
                .or_insert("清洗后的片名仍含编码、压制组或语言标签");
        }
        if rec.is_special {
            continue;
        }
        let Some((parent, _)) = rec.alist_path.rsplit_once('/') else {
            continue;
        };
        let title = titles.entry(parent).or_insert(Some(rec.clean_title.as_str()));
        if title.is_some_and(|first| {
            first != rec.clean_title
                && tokens::title_key(first) != tokens::title_key(&rec.clean_title)
        }) {
            *title = None;
        }
    }
    for rec in records {
        if rec.needs_dir_classify
            || rec.is_non_film
            || rec.inferred_media_type != "movie"
            || rec.year.is_some()
            || rec.tmdb_id.is_some()
            || rec.imdb_id.is_some()
        {
            continue;
        }
        let Some((parent, _)) = rec.alist_path.rsplit_once('/') else {
            continue;
        };
        let leaf = parent.rsplit('/').next().unwrap_or("");
        if matches!(titles.get(parent), Some(None))
            && !classify::is_collection_or_category_folder(leaf)
            && !classify::is_generic_non_title(leaf)
        {
            reviews
                .entry(rec.path_hash)
                .or_insert("同一物理目录有多个片名，文件归属不明");
        }
    }
}

pub fn apply_dir_shape_to_records(
    records: &mut [ParsedStrmRecord],
    shape: &str,
    reviews: &mut HashMap<i64, &'static str>,
    rules: &[words::Word],
) {
    let Some(first) = records.first() else {
        return;
    };
    let dir = physical_dir(first).to_owned();
    let folder = scan_dir(&dir, rules);
    let mut files: Vec<_> = records.iter().map(|r| FileInfo::new(r, rules)).collect();
    if shape == "tv_folder" {
        infer_see(&mut files);
    }
    let tv_target = TvDirTarget {
        key: dir.trim_start_matches('/'),
        dir: &dir,
        folder: &folder,
    };
    for (rec, file) in records.iter_mut().zip(&files) {
        match shape {
            "tv_folder" => set_tv(rec, file, &tv_target, reviews),
            "movie_bucket" => set_movie(rec, file, reviews),
            "non_film" => set_directory(rec, &dir, &folder, shape, reviews),
            _ => return,
        }
    }
    if shape == "tv_folder" {
        resolve_stacked_episodes(records, rules);
        mark_collisions(records, rules);
    }
}
