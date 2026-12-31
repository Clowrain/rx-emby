use super::{
    file_info::{directories, directory_episode, is_year, physical_dir, scan_dir, FileInfo},
    movie_key, INDEX_RE,
};
use crate::{classify, model::ParsedStrmRecord, tokens, words};
use std::collections::{HashMap, HashSet};

pub(super) struct DirTree {
    pub indexed: HashMap<String, HashSet<String>>,
    pub children: HashMap<String, HashSet<String>>,
    pub groups: HashMap<String, Vec<usize>>,
    pub episode_dirs: HashMap<String, i32>,
    pub season_titles: HashMap<String, String>,
}

pub(super) struct GroupRootInput<'dir, 'a> {
    pub records: &'a [ParsedStrmRecord],
    pub tree: &'a DirTree,
    pub dir: &'dir str,
    pub above: &'dir str,
    pub leaf: &'dir str,
    pub folder: &'a tokens::Tokens,
    pub indices: &'a [usize],
    pub files: &'a [FileInfo],
    pub dir_ep: Option<i32>,
    pub rules: &'a [words::Word],
}

pub(super) fn effective_series_root(mut path: &str) -> &str {
    loop {
        let Some((above, leaf)) = path.rsplit_once('/') else {
            break;
        };
        if above.is_empty() {
            break;
        }
        let parsed = tokens::scan(leaf);
        let is_skip = leaf.is_empty()
            || classify::is_auxiliary_subdir(leaf)
            || classify::is_special_season_dir(leaf)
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

fn is_index_leaf(leaf: &str) -> bool {
    let Some(caps) = INDEX_RE.captures(leaf) else {
        return false;
    };
    let prefix = caps.get(1).and_then(|m| m.as_str().chars().next());
    let rest_first = caps.get(2).and_then(|m| m.as_str().chars().next());
    match (prefix, rest_first) {
        (Some(p), Some(r))
            if p.is_ascii_uppercase() && ('\u{4e00}'..='\u{9fa5}').contains(&r) =>
        {
            true
        }
        (Some(p), Some(r)) => p.eq_ignore_ascii_case(&r),
        _ => false,
    }
}

pub(super) fn build_dir_tree(records: &[ParsedStrmRecord], rules: &[words::Word]) -> DirTree {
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

    let (episode_dirs, season_titles) = detect_episode_and_season_dirs(&children, &groups, rules);
    DirTree {
        indexed,
        children,
        groups,
        episode_dirs,
        season_titles,
    }
}

fn detect_episode_and_season_dirs(
    children: &HashMap<String, HashSet<String>>,
    groups: &HashMap<String, Vec<usize>>,
    rules: &[words::Word],
) -> (HashMap<String, i32>, HashMap<String, String>) {
    let mut episode_dirs = HashMap::new();
    let mut season_titles = HashMap::new();
    for (parent, leaves) in children {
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
                season_titles.insert(parent.clone(), title);
            }
        }
    }
    (episode_dirs, season_titles)
}

pub(super) fn resolve_group_root<'dir>(
    input: &GroupRootInput<'dir, '_>,
) -> (&'dir str, Option<String>) {
    let mut root = effective_series_root(input.dir);
    let mut logical = None;
    let siblings = input.tree.children.get(input.above);
    if input.dir_ep.is_some() {
        root = input.above;
    } else if is_year(input.leaf)
        && !input.above.is_empty()
        && !input.tree.children.contains_key(input.dir)
    {
        let other_years = siblings
            .into_iter()
            .flatten()
            .filter(|s| is_year(s) && s.as_str() != input.leaf)
            .count();
        let parent_title = tokens::title_key(&scan_dir(input.above, input.rules).title);
        let linked = input.indices.iter().zip(input.files).any(|(&i, f)| {
            input.records[i].inferred_media_type == "tv"
                || f.number.is_some()
                || (!parent_title.is_empty() && tokens::title_key(&f.token.title) == parent_title)
        });
        if linked && siblings.is_some_and(|s| s.len() == 1 || other_years > 0) {
            root = input.above;
        }
    } else if (tokens::has_leading_season_prefix(input.leaf)
        || tokens::extract_se_season_subdir(input.leaf).is_some())
        && !input.above.is_empty()
    {
        root = input.above;
    } else if input.folder.season.is_some()
        && !input.folder.title.is_empty()
        && !input.above.is_empty()
    {
        let key = tokens::title_key(&input.folder.title);
        let up = scan_dir(input.above, input.rules);
        if tokens::title_key(&up.title) == key
            || input.tree.season_titles.get(input.above) == Some(&key)
        {
            root = input.above;
        } else {
            logical = Some(movie_key(
                input.above.trim_start_matches('/'),
                &input.folder.title,
                None,
            ));
        }
    }
    (root, logical)
}
