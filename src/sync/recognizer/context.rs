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

/// 向上剥离末尾的语言/附属/季/集数区间子目录（如 `/轻功/粤语` -> `/轻功`），
/// 防止将 `粤语` / `国语` / `Season 1` / `1-161` 误当作作品根目录或片名。
fn effective_series_root(mut path: &str) -> &str {
    loop {
        let Some((above, leaf)) = path.rsplit_once('/') else {
            break;
        };
        if above.is_empty() {
            break;
        }
        let parsed = tokens::scan(leaf);
        let is_skip = leaf.is_empty()
            || parser::is_auxiliary_subdir(leaf)
            || parser::is_special_season_dir(leaf)
            || tokens::range(leaf)
            || (parsed.title.is_empty() && parsed.season.is_some());
        if is_skip {
            path = above;
            continue;
        }
        break;
    }
    path
}

pub(super) fn refine(
    records: &mut [ParsedStrmRecord],
    rules: &[words::Word],
    reviews: &mut HashMap<i64, &'static str>,
) {
    static INDEX: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"^([A-Z0-9])\s+([\u{4e00}-\u{9fa5}A-Za-z0-9].*)").expect("固定索引表达式")
    });
    let is_index_leaf = |leaf: &str| -> bool {
        let Some(caps) = INDEX.captures(leaf) else {
            return false;
        };
        let prefix = caps.get(1).and_then(|m| m.as_str().chars().next());
        let rest_first = caps.get(2).and_then(|m| m.as_str().chars().next());
        match (prefix, rest_first) {
            // 汉字开头：字母索引目录（如 `Z 中国好声音`、`M 毛雪汪`）
            (Some(p), Some(r))
                if p.is_ascii_uppercase() && ('\u{4e00}'..='\u{9fa5}').contains(&r) =>
            {
                true
            }
            // 非汉字开头：仅当索引字符与片名首字符一致（如 `O Offer尽调局`、`1 100万个约定`），避免误伤 `A Quiet Place` / `I Robot`
            (Some(p), Some(r)) => p.eq_ignore_ascii_case(&r),
            _ => false,
        }
    };
    let mut indexed: HashMap<String, HashSet<String>> = HashMap::new();
    let mut children = HashMap::<String, HashSet<String>>::new();
    let mut groups = HashMap::<String, Vec<usize>>::new();
    for (i, rec) in records.iter().enumerate() {
        let parent = physical_dir(rec);
        let group = groups.entry(parent.to_owned()).or_default();
        group.push(i);
        if group.len() > 1 {
            continue;
        }
        for (p, leaf) in directories(parent) {
            if !children.entry(p.into()).or_default().insert(leaf.into()) {
                break;
            }
            if is_index_leaf(leaf) {
                indexed.entry(p.into()).or_default().insert(leaf.into());
            }
        }
    }
    let mut episode_dirs = HashMap::new();
    let mut season_titles = HashMap::new();
    for (parent, leaves) in &children {
        let mut episodes = Vec::new();
        let mut single = 0;
        let mut titles = HashSet::new();
        for leaf in leaves {
            let path = format!("{parent}/{leaf}");
            if !children.contains_key(&path) && groups.get(&path).is_some_and(|g| g.len() == 1) {
                single += 1;
                if let Some(ep) = directory_episode(leaf) {
                    episodes.push((path, ep));
                }
            }
            let part = scan_dir(leaf, rules);
            titles.insert(part.season.map(|_| tokens::title_key(&part.title)));
        }
        if single >= 3 && episodes.len() * 10 >= leaves.len() * 7 {
            episode_dirs.extend(episodes);
        }
        if leaves.len() >= 2 && titles.len() == 1 {
            if let Some(Some(title)) = titles.into_iter().next() {
                season_titles.insert(parent.as_str(), title);
            }
        }
    }
    for (dir, indices) in groups {
        let (above, leaf) = dir.rsplit_once('/').unwrap_or(("", ""));
        let folder = scan_dir(leaf, rules);
        let mut root = effective_series_root(&dir);
        let mut files = indices
            .iter()
            .map(|&i| FileInfo::new(&records[i], rules))
            .collect::<Vec<_>>();
        let mut logical = None;
        let dir_ep = episode_dirs.get(&dir).copied();
        let siblings = children.get(above);
        let year_dir = is_year(leaf);
        if dir_ep.is_some() {
            root = above;
        } else if year_dir && !above.is_empty() && !children.contains_key(&dir) {
            // 同级普通作品中的四位数字可能就是片名。年份导航下的电影也不能借用上级目录名。
            let other_years = siblings
                .into_iter()
                .flatten()
                .filter(|s| is_year(s) && *s != leaf)
                .count();
            let parent_title = tokens::title_key(&scan_dir(above, rules).title);
            let linked = indices.iter().zip(&files).any(|(&i, f)| {
                records[i].inferred_media_type == "tv"
                    || f.number.is_some()
                    || !parent_title.is_empty() && tokens::title_key(&f.token.title) == parent_title
            });
            if linked && siblings.is_some_and(|s| s.len() == 1 || other_years > 0) {
                root = above;
            }
        } else if (tokens::has_leading_season_prefix(leaf)
            || tokens::extract_se_season_subdir(leaf).is_some())
            && !above.is_empty()
        {
            root = above;
        } else if folder.season.is_some() && !folder.title.is_empty() && !above.is_empty() {
            let key = tokens::title_key(&folder.title);
            let up = scan_dir(above, rules);
            if tokens::title_key(&up.title) == key || season_titles.get(above) == Some(&key) {
                root = above;
            } else {
                logical = Some(movie_key(
                    above.trim_start_matches('/'),
                    &folder.title,
                    None,
                ));
            }
        }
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
        let common_year = work.year.or_else(|| series_year(&files));
        for (&idx, file) in indices.iter().zip(&mut files) {
            let rec = &mut records[idx];
            if let Some(ep) = dir_ep {
                file.number = Some(ep);
                file.season = Some(work.season.unwrap_or(1));
            }
            match shape {
                "tv_folder" if !structural && file.independent_movie(common_year) => {
                    set_movie(rec, file, reviews);
                }
                "tv_folder" => {
                    set_tv(rec, file, title, root, &work, reviews);
                    if year_dir && root != dir && rec.air_date.is_some() && work.year.is_none() {
                        rec.year = leaf.parse().ok();
                    }
                }
                "movie_bucket" => set_movie(rec, file, reviews),
                "single_movie" if rec.inferred_media_type == "tv" && !rec.is_special => {
                    set_movie(rec, file, reviews)
                }
                "single_movie" if rec.root_dir.contains("::") && !rec.is_special => {
                    clear_conflict(rec, reviews)
                }
                "single_movie" => {}
                "pending_classify" | "non_film" => {
                    set_directory(rec, &dir, &folder, shape, reviews)
                }
                _ if year_dir && root != dir => {
                    set_directory(rec, root, &work, "year", reviews);
                }
                _ => {}
            }
        }
    }
    refine_collection_titles(records, rules);
    for rec in records.iter_mut() {
        let parent = rec.alist_path.rsplit_once('/').map_or("", |(p, _)| p);
        if let Some((_, leaf)) = directories(parent).find(|(p, leaf)| {
            indexed
                .get(*p)
                .is_some_and(|leaves| leaves.len() > 1 && leaves.contains(*leaf))
        }) {
            if let Some(caps) = INDEX.captures(leaf) {
                let (name, _) = words::apply(rules, &caps[2], &mut Vec::new());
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
    resolve_stacked_episodes(records, rules);
    mark_collisions(records, rules);
}

// 电影按文件片名生成的虚拟目录会拆散同级文件，须按物理路径检查是否混有其他片名。
pub(super) fn review_siblings(
    records: &[ParsedStrmRecord],
    reviews: &mut HashMap<i64, &'static str>,
) {
    let mut titles = HashMap::new();
    for rec in records {
        // 连续分集已按剧名归并，分集副标题或纯数字单集不再缺少上下文 / 构成片名冲突。
        if rec.inferred_media_type == "tv"
            && matches!(
                reviews.get(&rec.path_hash).copied(),
                Some(super::YEARLESS_TITLE_CONFLICT | super::BARE_EPISODE_NEEDS_CONTEXT)
            )
        {
            reviews.remove(&rec.path_hash);
        }
        if tokens::release_residue(&rec.clean_title)
            || rec.en_title.as_deref().is_some_and(tokens::release_residue)
        {
            reviews.entry(rec.path_hash).or_insert("清洗后的片名仍含编码、压制组或语言标签");
        }
        if rec.is_special {
            continue;
        }
        let Some((parent, _)) = rec.alist_path.rsplit_once('/') else { continue };
        let title = titles.entry(parent).or_insert(Some(rec.clean_title.as_str()));
        if title.is_some_and(|first| first != rec.clean_title
            && tokens::title_key(first) != tokens::title_key(&rec.clean_title)) {
            *title = None;
        }
    }
    for rec in records {
        if rec.needs_dir_classify || rec.is_non_film || rec.inferred_media_type != "movie" || rec.year.is_some()
            || rec.tmdb_id.is_some() || rec.imdb_id.is_some() {
            continue;
        }
        let Some((parent, _)) = rec.alist_path.rsplit_once('/') else { continue };
        let leaf = parent.rsplit('/').next().unwrap_or("");
        if matches!(titles.get(parent), Some(None))
            && !parser::is_collection_or_category_folder(leaf)
            && !parser::is_generic_non_title(leaf) {
            reviews.entry(rec.path_hash).or_insert("同一物理目录有多个片名，文件归属不明");
        }
    }
}

/// 同季多文件集号差分补全：
/// - 当同一剧集同一季出现 >= 3 个不同文件全部挤在 E01（无 air_date）时，剥离最长公共前后缀抽出真实集号，缺少数字证据时保留原集号；
/// - 当整季 >= 80% 文件塌缩到同一个非 E01 集号（如续集名 `僵尸道长2` / `壹号皇庭5` 被误判为集号）时，仅在差异段能抽出真实集号时补全，避免误伤同集多版本。
fn resolve_stacked_episodes(records: &mut [ParsedStrmRecord], rules: &[words::Word]) {
    static DIFF_NUM: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"0*(\d{1,4})").expect("固定差分集号表达式"));

    let mut season_totals: HashMap<(String, i32), usize> = HashMap::new();
    let mut groups: HashMap<(String, i32, i32), Vec<usize>> = HashMap::new();
    for (idx, rec) in records.iter().enumerate() {
        if rec.inferred_media_type == "tv" && !rec.is_special && !rec.needs_dir_classify && !rec.is_non_film {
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
        if indices.len() < 3 {
            continue;
        }
        if ep_num != 1 {
            let season_total = season_totals
                .get(&(root_dir, season_number))
                .copied()
                .unwrap_or(0);
            if indices.len() * 5 < season_total * 4 {
                continue;
            }
        }
        let unique_names: HashSet<&str> = indices
            .iter()
            .map(|&i| records[i].file_name.as_str())
            .collect();
        if unique_names.len() < 3 {
            continue;
        }

        let stems: Vec<(usize, Vec<char>, i32)> = indices
            .iter()
            .map(|&i| {
                let (stem, _) = parser::video_stem_container(&records[i].file_name)
                    .unwrap_or((&records[i].file_name, String::new()));
                let (cleaned, offset) = words::apply(rules, stem, &mut Vec::new());
                (i, cleaned.chars().collect::<Vec<char>>(), offset)
            })
            .collect();

        // 显式季集号已经标明同集，多版本文件名中的音轨等数字不能作为新集号。
        if indices.iter().any(|&i| tokens::has_explicit_episode_token(&records[i].file_name)) {
            continue;
        }
        let min_len = stems.iter().map(|(_, chars, _)| chars.len()).min().unwrap_or(0);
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

        // 若公共前缀末尾切在了数字中间，回退到数字起始处避免截断十位/百位
        while lcp > 0 && stems[0].1[lcp - 1].is_ascii_digit() {
            lcp -= 1;
        }
        while lcs > 0 && stems[0].1[stems[0].1.len() - lcs].is_ascii_digit() {
            lcs -= 1;
        }

        let mut extracted: Vec<(usize, Option<i32>, i32)> = Vec::with_capacity(stems.len());
        let mut distinct_eps: HashSet<i32> = HashSet::new();
        for (i, chars, offset) in &stems {
            let end = chars.len().saturating_sub(lcs);
            let diff: String = if lcp < end {
                chars[lcp..end].iter().collect()
            } else {
                String::new()
            };
            let ep = DIFF_NUM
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

fn physical_dir(rec: &ParsedStrmRecord) -> &str {
    rec.alist_path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

pub(super) fn is_extra_dir(name: &str) -> bool {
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

fn is_year(name: &str) -> bool {
    name.len() == 4 && matches!(name.parse::<i32>(), Ok(1900..=2099))
}

fn scan_dir(path: &str, rules: &[words::Word]) -> tokens::Tokens {
    let mut cur = path;
    let mut first: Option<tokens::Tokens> = None;
    let mut inherited_season: Option<i32> = None;
    while let Some(leaf) = cur.rsplit('/').next() {
        if leaf.is_empty() {
            break;
        }
        let mut token = tokens::scan(&words::apply(rules, leaf, &mut Vec::new()).0);
        let aux = token.title.is_empty()
            || parser::is_auxiliary_subdir(leaf)
            || parser::is_auxiliary_subdir(&token.title);
        if !aux {
            if token.season.is_none() {
                token.season = inherited_season;
            }
            // 若当前作品目录缺年份，且直接父目录同名并带年份（如 `死神(2004)/死神366全集`），继承父目录年份。
            if token.year.is_none() {
                if let Some((above, _)) = cur.rsplit_once('/') {
                    let parent_leaf = above.rsplit('/').next().unwrap_or_default();
                    if !parent_leaf.is_empty()
                        && !parser::is_category_bucket_dir(parent_leaf)
                        && !parser::is_collection_or_category_folder(parent_leaf)
                    {
                        let parent_tok =
                            tokens::scan(&words::apply(rules, parent_leaf, &mut Vec::new()).0);
                        if parent_tok.year.is_some()
                            && tokens::title_key(&parent_tok.title) == tokens::title_key(&token.title)
                        {
                            token.year = parent_tok.year;
                        }
                    }
                }
            }
            return token;
        }
        inherited_season = inherited_season.or(token.season);
        first.get_or_insert(token);
        // 纯版本/语种/正片容器子目录向上继承非合集、非分类的父目录；父目录为合集桶（如 `【合集】迪士尼动画/国语版`、`更新合集11/英语`）时停止。
        let Some((above, _)) = cur.rsplit_once('/') else {
            break;
        };
        let parent_leaf = above.rsplit('/').next().unwrap_or_default();
        if parent_leaf.is_empty()
            || parser::is_category_bucket_dir(parent_leaf)
            || parser::is_collection_or_category_folder(parent_leaf)
        {
            break;
        }
        cur = above;
    }
    first.unwrap_or_else(|| tokens::scan(""))
}

fn directory_episode(leaf: &str) -> Option<i32> {
    let normalized = tokens::normalize_digits(leaf);
    let name = tokens::trim(&normalized);
    let part = tokens::scan(name);
    if !part.title.is_empty() || part.season.is_some() || part.part_only_episode {
        return None;
    }
    part.episode
        .or_else(|| tokens::bare(name))
        .filter(|n| *n > 0)
}

struct FileInfo {
    stem: String,
    offset: i32,
    token: tokens::Tokens,
    year: Option<i32>,
    number: Option<i32>,
    season: Option<i32>,
    short_date: Option<String>,
    letter: Option<(i32, i32)>,
    half: Option<i32>,
}

impl FileInfo {
    fn new(rec: &ParsedStrmRecord, rules: &[words::Word]) -> Self {
        static DATE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"(?:^|[^0-9])([0-9]{6})(?:$|[^0-9])").unwrap());
        static LETTER: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"^([A-Za-z])([0-9]{1,4})[集话期]?(?:$|[ ._-])").unwrap());
        static HALF: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"([0-9]{1,3})[ ._-]*[（(]?[上下]").unwrap());
        let raw =
            parser::video_stem_container(&rec.file_name).map_or(rec.file_name.as_str(), |(s, _)| s);
        let (name, offset) = words::apply(rules, raw, &mut Vec::new());
        let stem = tokens::normalize_digits(&name);
        let token = tokens::scan_file(&stem);
        let short_date = DATE.captures_iter(&stem).find_map(|c| {
            chrono::NaiveDate::parse_from_str(&c[1], "%y%m%d")
                .ok()
                .map(|d| d.to_string())
        });
        let letter = LETTER.captures(&stem).and_then(|c| {
            let season = i32::from(c[1].as_bytes()[0].to_ascii_uppercase() - b'A') + 1;
            let ep = c[2].parse().ok()?;
            (1..=5000).contains(&ep).then_some((season, ep))
        });
        let half = HALF.captures(&stem).and_then(|c| c[1].parse().ok());
        let number = tokens::bare_episode(&stem).filter(|n| *n > 0);
        Self {
            stem,
            offset,
            token,
            year: rec.file_year,
            number,
            season: None,
            short_date,
            letter,
            half,
        }
    }

    fn explicit(&self) -> bool {
        self.token.explicit_episode
    }

    fn sequence_stem(&self) -> &str {
        // 数字集号后的短版本尾缀不参与序列比较，如 339_1 与 339 属于同一集。
        match self.stem.rsplit_once('_') {
            Some((stem, version)) if stem.ends_with(|c: char| c.is_ascii_digit())
                && (1..=2).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_digit()) => stem,
            _ => &self.stem,
        }
    }

    fn independent_movie(&self, common_year: Option<i32>) -> bool {
        !self.explicit()
            && self.token.date.is_none()
            && (self.stem.contains("剧场版")
                || self.stem.contains("大电影")
                || self.year.is_some() && self.year != common_year)
    }
}

fn series_year(files: &[FileInfo]) -> Option<i32> {
    let mut years = HashMap::new();
    for year in files.iter().filter_map(|f| f.year) {
        *years.entry(year).or_insert(0usize) += 1;
    }
    years
        .into_iter()
        .find_map(|(year, n)| (n * 2 > files.len()).then_some(year))
}

fn episode_number(s: &str) -> Option<i32> {
    let n = s.parse::<i32>().ok()?;
    ((1..=5000).contains(&n)
        && !(1900..=2099).contains(&n)
        && !matches!(n, 480 | 720 | 1080 | 1440 | 2160 | 4320))
    .then_some(n)
}

// 每次只替换一个数字槽，其他数字（片名、画质等）必须相同，避免把多处差异当作连续集号。
fn infer_sequence(files: &mut [FileInfo]) -> bool {
    static DIGITS: Lazy<Regex> = Lazy::new(|| Regex::new("[0-9]+").unwrap());
    let mut slots = HashMap::<(&str, &str), Vec<(usize, i32, bool)>>::new();
    for (i, f) in files.iter().enumerate() {
        if f.token.part_only_episode {
            continue;
        }
        let stem = f.sequence_stem();
        for m in DIGITS.find_iter(stem) {
            if let Some(n) = episode_number(m.as_str()) {
                slots
                    .entry((&stem[..m.start()], &stem[m.end()..]))
                    .or_default()
                    .push((i, n, m.as_str().starts_with('0')));
            }
        }
    }
    // 分集副标题不同时，公共片名前缀后的差异段只能包含一个有效数字。
    let prefix = files[0]
        .sequence_stem()
        .split_once(|c: char| c.is_ascii_digit())
        .map_or("", |(head, _)| head);
    if !prefix.is_empty() && files.iter().all(|f| f.sequence_stem().starts_with(prefix)) {
        let mut group = Vec::new();
        let mut subtitles = HashSet::new();
        for (i, f) in files.iter().enumerate() {
            let tail = &f.sequence_stem()[prefix.len()..];
            let mut nums = DIGITS
                .find_iter(tail)
                .filter_map(|m| Some((m, episode_number(m.as_str())?)));
            let Some((m, n)) = nums.next() else {
                break;
            };
            let subtitle = &tail[m.end()..];
            // 副标题末尾的上下篇不覆盖前面的连续集号，纯分段标记仍不参与推断。
            let split_subtitle = ["(上)", "(下)", "（上）", "（下）"].iter().any(|suffix| {
                subtitle.strip_suffix(*suffix).is_some_and(|s| s.chars().any(char::is_alphabetic))
            });
            if m.start() != 0 || nums.next().is_some() || f.token.part_only_episode && !split_subtitle {
                break;
            }
            subtitles.insert(subtitle);
            group.push((i, n, m.as_str().starts_with('0')));
        }
        if group.len() == files.len() && subtitles.len() > 1 {
            slots.retain(|(head, _), _| *head != prefix);
            slots.insert((prefix, ""), group);
        }
    }
    let mut sequences = slots.into_values().filter(|group| {
        if group.len() < 2 || group.len() * 2 < files.len() {
            return false;
        }
        let numbers: HashSet<_> = group.iter().map(|&(_, n, _)| n).collect();
        numbers.len() >= 2
            && (numbers.len() >= 10 || group.iter().filter(|x| x.2).count() * 10 >= group.len() * 3)
            && numbers.iter().max().unwrap() - numbers.iter().min().unwrap() + 1
                == numbers.len() as i32
    });
    let Some(group) = sequences.next() else {
        return false;
    };
    if sequences.next().is_some() {
        return false;
    }
    drop(sequences);
    for (i, n, _) in group {
        files[i].number = Some(n);
    }
    true
}

fn classify(files: &mut [FileInfo], structural: bool) -> &'static str {
    let n = files.len();
    if n == 1 {
        let f = &files[0];
        return if structural || f.token.date.is_some() {
            "tv_folder"
        } else if f.year.is_some() && !f.explicit() && f.token.season.is_none() {
            "single_movie"
        } else {
            "single"
        };
    }
    let years: HashSet<_> = files.iter().filter_map(|f| f.year).collect();
    let dates: HashSet<_> = files.iter().filter_map(|f| f.short_date.as_ref()).collect();
    if dates.len() >= 3 && files.iter().filter(|f| f.short_date.is_some()).count() * 10 >= n * 7 {
        for f in files {
            if let Some(date) = f.short_date.take() {
                f.token.date.get_or_insert(date);
                f.year = None;
            }
        }
        return "tv_folder";
    }
    if n >= 4 {
        let letters: HashSet<_> = files.iter().filter_map(|f| f.letter.map(|p| p.0)).collect();
        if years.len() <= 1
            && files.iter().filter(|f| f.letter.is_some()).count() * 10 >= n * 7
            && letters.len() >= 2
            && letters.iter().max().unwrap() - letters.iter().min().unwrap() + 1
                == letters.len() as i32
        {
            for f in files {
                if let Some((season, ep)) = f.letter {
                    f.season = Some(season);
                    f.number = Some(ep);
                }
            }
            return "tv_folder";
        }
        if files.iter().all(|f| f.half.is_some())
            && files.iter().any(|f| f.stem.contains('上'))
            && files.iter().any(|f| f.stem.contains('下'))
        {
            for f in files {
                f.number = f.half;
            }
            return "tv_folder";
        }
    }
    let explicit = files
        .iter()
        .filter(|f| {
            f.explicit()
                || f.token.season.is_some()
                || tokens::episode_label(&f.stem, true).is_some()
        })
        .count();
    if structural
        || explicit >= 2 && explicit * 2 >= n
        || files.iter().any(|f| f.token.date.is_some())
        || files.iter().filter(|f| f.number.is_some()).count() * 2 >= n
            && files
                .iter()
                .filter_map(|f| f.number)
                .collect::<HashSet<_>>()
                .len()
                >= 2
        || years.len() <= 1 && infer_sequence(files)
    {
        return "tv_folder";
    }
    let cores: HashSet<_> = files
        .iter()
        .map(|f| tokens::title_key(&f.token.title))
        .filter(|k| !k.is_empty())
        .collect();
    let distinct = cores.len();
    let mut prefixes = cores.iter().map(|s| s.chars().take(6).collect::<String>());
    let shared = prefixes
        .next()
        .is_some_and(|p| p.chars().count() == 6 && prefixes.all(|q| p == q));
    let dated = files.iter().filter(|f| f.year.is_some()).count();
    if (years.len() >= 3 && distinct * 100 >= n * 65 && !shared)
        || (n <= 3 && years.len() >= 2 && distinct >= 2)
        || (n <= 4 && distinct == 1 && files.iter().all(|f| !f.token.title.is_empty()))
        || (n >= 4 && dated * 10 >= n * 7 && distinct * 4 >= n * 3 && !shared)
    {
        "movie_bucket"
    } else {
        "pending_classify"
    }
}

fn clear_conflict(rec: &ParsedStrmRecord, reviews: &mut HashMap<i64, &'static str>) {
    if matches!(
        reviews.get(&rec.path_hash).copied(),
        Some(
            "目录与文件的片名冲突"
                | "目录与文件的发行年份冲突"
                | super::YEARLESS_TITLE_CONFLICT
                | super::BARE_EPISODE_NEEDS_CONTEXT
                | "目录形态待定性"
                | "非影视合集目录"
                | "同一物理目录有多个片名，文件归属不明"
                | "合集目录下缺少明确的单集或电影信息"
        )
    ) {
        reviews.remove(&rec.path_hash);
    }
}

fn set_directory(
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

fn set_movie(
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
    rec.inferred_category = parser::infer_category_from_segments(
        &physical_dir(rec).split('/').skip(1).collect::<Vec<_>>(),
        false,
    );
    (rec.version_tag, rec.priority_score) = parser::extract_version_tag_and_score(
        &rec.alist_path,
        &rec.file_name,
        &rec.clean_title,
        &rec.container,
    );
}

fn set_tv(
    rec: &mut ParsedStrmRecord,
    file: &FileInfo,
    key: &str,
    dir: &str,
    folder: &tokens::Tokens,
    reviews: &mut HashMap<i64, &'static str>,
) {
    let old_season = rec.season_number;
    let old_ep = rec.episode_number;
    set_directory(rec, dir, folder, "tv_folder", reviews);
    rec.root_dir = key.to_owned();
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
            .or(folder.season)
            .unwrap_or(old_season.max(1))
    };
    if folder.season.is_some_and(|s| s > 1) {
        rec.year = None;
    }
    if rec.year.is_none() && rec.season_number == 1 {
        rec.year = file.year;
    }
    let secondary = || {
        static NUMBER: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"^(?:[^0-9]+)?([0-9]{1,4})(?:$|[^0-9])").unwrap());
        tokens::episode_label(&file.stem, true)
            .map(|(_, ep)| ep)
            .or_else(|| tokens::loose(&file.stem))
            .or_else(|| {
                NUMBER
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

fn mark_collisions(records: &mut [ParsedStrmRecord], rules: &[words::Word]) {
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

pub(crate) fn apply_dir_shape_to_records(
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
    for (rec, file) in records.iter_mut().zip(&files) {
        match shape {
            "tv_folder" => set_tv(
                rec,
                file,
                dir.trim_start_matches('/'),
                &dir,
                &folder,
                reviews,
            ),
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

fn infer_see(files: &mut [FileInfo]) {
    static SEE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^([1-9])([0-9]{2})(?:$|[^0-9])").unwrap());
    let mut seasons = HashSet::new();
    let mut numbers = Vec::new();
    for (i, file) in files.iter().enumerate() {
        if file.explicit() {
            continue;
        }
        if let Some(c) = SEE.captures(&file.stem) {
            let sn = i32::from(c[1].as_bytes()[0] - b'0');
            let ep = c[2].parse::<i32>().unwrap();
            if !(1..=35).contains(&ep) {
                return;
            }
            seasons.insert(sn);
            numbers.push((i, sn, ep));
        }
    }
    if seasons.len() >= 2 {
        for (i, sn, ep) in numbers {
            files[i].season = Some(sn);
            files[i].number = Some(ep);
        }
    }
}
