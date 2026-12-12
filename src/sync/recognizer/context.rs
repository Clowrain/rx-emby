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

pub(super) fn refine(records: &mut [ParsedStrmRecord], rules: &[words::Word]) {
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
            (Some(p), Some(r)) if p.is_ascii_uppercase() && ('\u{4e00}'..='\u{9fa5}').contains(&r) => true,
            // 非汉字开头：仅当索引字符与片名首字符一致（如 `O Offer尽调局`、`1 100万个约定`），避免误伤 `A Quiet Place` / `I Robot`
            (Some(p), Some(r)) => p.eq_ignore_ascii_case(&r),
            _ => false,
        }
    };
    // 匹配「共享片名前缀 + 1~4 位集号 + 可选副标题」，覆盖 `烏龍派出所318兩津當電影導演` 等无分隔符长篇命名
    static PREFIXED_EP: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"^([^\d]{2,32}?)0*(\d{1,4})(?:$|[^\d].*)").expect("固定前缀集号表达式")
    });
    // 匹配「前导 1~3 位集号 + 分隔符 + 分集标题」（如 `018 夜袭阳明堡机场`、`06 建国大业`、`03-花梨`）
    static LEADING_EP: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"^0*(\d{1,3})(?:[\s._\-－—]+)([^\d].*)$").expect("固定前导集号表达式")
    });
    let mut numbered: HashMap<String, HashSet<i32>> = HashMap::new();
    let mut prefixed: HashMap<(String, String), HashSet<i32>> = HashMap::new();
    let mut leading = HashMap::<String, HashSet<i32>>::new();
    let mut indexed: HashMap<String, HashSet<String>> = HashMap::new();

    let extract_leading = |stem: &str| -> Option<i32> {
        let trimmed = tokens::trim(stem);
        let caps = LEADING_EP.captures(trimmed)?;
        let ep: i32 = caps.get(1)?.as_str().parse().ok()?;
        ((1..=999).contains(&ep) && !matches!(ep, 264 | 265 | 480 | 720)).then_some(ep)
    };

    let extract_prefixed = |stem: &str| -> Option<(String, i32)> {
        let trimmed = tokens::trim(stem);
        let caps = PREFIXED_EP.captures(trimmed)?;
        let prefix = tokens::title_key(caps.get(1)?.as_str());
        if prefix.chars().count() < 2
            || matches!(
                prefix.as_str(),
                "bd" | "cd" | "dvd" | "disc" | "uhd" | "hd" | "pt" | "part"
            )
        {
            return None;
        }
        let ep: i32 = caps.get(2)?.as_str().parse().ok()?;
        if !(1..=2999).contains(&ep)
            || (1900..=2099).contains(&ep)
            || matches!(ep, 264 | 265 | 480 | 720 | 1080 | 2160)
        {
            return None;
        }
        Some((prefix, ep))
    };

    let consecutive = |eps: &HashSet<i32>, ep: i32| {
        (eps.contains(&(ep - 2)) && eps.contains(&(ep - 1)))
            || (eps.contains(&(ep - 1)) && eps.contains(&(ep + 1)))
            || (eps.contains(&(ep + 1)) && eps.contains(&(ep + 2)))
    };
    for rec in records.iter() {
        let parent = rec.alist_path.rsplit_once('/').map_or("", |(p, _)| p);
        let (stem, _) =
            parser::video_stem_container(&rec.file_name).unwrap_or((&rec.file_name, String::new()));
        let (stem, _) = words::apply(rules, stem, &mut Vec::new());
        if let Some(ep) = tokens::bare_episode(&stem) {
            numbered.entry(parent.to_owned()).or_default().insert(ep);
        } else if rec.inferred_media_type == "movie" && rec.root_dir.contains("::") {
            if let Some(ep) = extract_leading(&stem) {
                leading.entry(parent.to_owned()).or_default().insert(ep);
            }
            if let Some((prefix, ep)) = extract_prefixed(&stem) {
                prefixed
                    .entry((parent.to_owned(), prefix))
                    .or_default()
                    .insert(ep);
            }
        }
        for (p, leaf) in directories(parent) {
            if is_index_leaf(leaf) {
                indexed.entry(p.into()).or_default().insert(leaf.into());
            }
        }
    }
    refine_collection_titles(records, rules);
    for rec in records.iter_mut() {
        let parent = rec.alist_path.rsplit_once('/').map_or("", |(p, _)| p);
        if rec.inferred_media_type == "movie"
            && numbered.get(parent).is_some_and(|eps| eps.len() > 1)
        {
            let stem = rec
                .file_name
                .rsplit_once('.')
                .map_or(rec.file_name.as_str(), |(s, _)| s);
            let (stem, offset) = words::apply(rules, stem, &mut Vec::new());
            if let Some(ep) = tokens::bare_episode(&stem).filter(|ep| {
                let eps = &numbered[parent];
                eps.contains(&(ep - 1)) || eps.contains(&(ep + 1))
            }) {
                rec.inferred_media_type = "tv".into();
                if rec.inferred_category == "电影" {
                    rec.inferred_category = "电视剧".into();
                }
                rec.season_number = 1;
                rec.episode_number = ep.saturating_add(offset).max(1);
                let eff_root = effective_series_root(parent);
                if rec.root_dir.contains("::") || parser::is_generic_non_title(&rec.clean_title) {
                    rec.root_dir = eff_root.trim_start_matches('/').to_owned();
                }
                if parser::is_generic_non_title(&rec.clean_title) {
                    if let Some(leaf) = eff_root.rsplit('/').find(|s| !s.is_empty()) {
                        let (cleaned, _) = words::apply(rules, leaf, &mut Vec::new());
                        let parsed = tokens::scan(&cleaned);
                        if !parsed.title.is_empty() && !parser::is_generic_non_title(&parsed.title) {
                            rec.raw_folder_name = leaf.to_owned();
                            rec.clean_title = parsed.title;
                            rec.en_title = parsed.english;
                            rec.year = parsed.year.or(rec.year);
                        }
                    }
                }
            }
        } else if rec.inferred_media_type == "movie" && rec.root_dir.contains("::") {
            let (stem, _) = parser::video_stem_container(&rec.file_name)
                .unwrap_or((&rec.file_name, String::new()));
            let (stem, offset) = words::apply(rules, stem, &mut Vec::new());
            let eff_root = effective_series_root(parent);
            let parent_leaf = eff_root.rsplit('/').find(|s| !s.is_empty()).unwrap_or("");
            let is_non_collection_leaf = !parent_leaf.is_empty()
                && !parser::is_collection_or_category_folder(parent_leaf)
                && !parser::is_generic_non_title(parent_leaf)
                && !matches!(
                    parent_leaf,
                    "电影" | "电视剧" | "动漫" | "综艺" | "纪录片" | "儿童" | "刮削失败" | "每日更新"
                );
            let series_category = matches!(rec.inferred_category.as_str(), "电视剧" | "综艺" | "动漫" | "纪录片");
            let file_has_id = tokens::scan(&rec.file_name).tmdb.is_some() || rec.imdb_id.is_some();
            let can_merge = is_non_collection_leaf && series_category
                && !rec.file_name.contains("剧场版") && !rec.file_name.contains("大电影")
                && !parent_leaf.contains("电影") && !parent_leaf.contains("剧场版")
                && rec.year.is_none() && !file_has_id;
            let prefixed_ep = extract_prefixed(&stem).filter(|(prefix, _)| {
                prefixed.get(&(parent.to_owned(), prefix.clone())).is_some_and(|eps| eps.len() >= 3)
                    && tokens::title_key(parent_leaf).contains(prefix)
            });
            let leading_ep = extract_leading(&stem).filter(|ep| {
                leading.get(parent).is_some_and(|eps| consecutive(eps, *ep))
                    && !["TED", "演讲", "百家讲坛", "精选"].iter().any(|term| parent_leaf.contains(term))
            });
            if let Some(ep) = prefixed_ep.map(|(_, ep)| ep).or(leading_ep).filter(|_| can_merge) {
                rec.inferred_media_type = "tv".into();
                rec.season_number = 1;
                rec.episode_number = ep.saturating_add(offset).max(1);
                rec.root_dir = eff_root.trim_start_matches('/').to_owned();
                let (cleaned_parent, _) = words::apply(rules, parent_leaf, &mut Vec::new());
                let parsed_parent = tokens::scan(&cleaned_parent);
                if !parsed_parent.title.is_empty() {
                    rec.raw_folder_name = parent_leaf.to_owned();
                    rec.clean_title = parsed_parent.title;
                    rec.en_title = parsed_parent.english;
                    rec.year = parsed_parent.year.or(rec.year);
                }
            }
        }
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
        if rec.inferred_media_type != "movie" || rec.year.is_some()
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
        if rec.inferred_media_type == "tv" && !rec.is_special {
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
        if indices.iter().any(|&i| tokens::scan(&records[i].file_name).explicit_season_ep) {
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
