use crate::{classify, model::ParsedStrmRecord, path, tokens, words};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::HashMap;

static SHORT_DATE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?:^|[^0-9])([0-9]{6})(?:$|[^0-9])").expect("valid short date re"));
static LETTER_EP_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([A-Za-z])([0-9]{1,4})[集话期]?(?:$|[ ._-])").expect("valid letter ep re")
});
static HALF_EP_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"([0-9]{1,3})[ ._-]*[（(]?[上下]").expect("valid half ep re"));

pub struct FileInfo {
    pub stem: String,
    pub offset: i32,
    pub token: tokens::Tokens,
    pub year: Option<i32>,
    pub number: Option<i32>,
    pub season: Option<i32>,
    pub short_date: Option<String>,
    pub letter: Option<(i32, i32)>,
    pub half: Option<i32>,
}

impl FileInfo {
    pub fn new(rec: &ParsedStrmRecord, rules: &[words::Word]) -> Self {
        let raw =
            path::video_stem_container(&rec.file_name).map_or(rec.file_name.as_str(), |(s, _)| s);
        let (name, offset) = words::apply(rules, raw, &mut Vec::new());
        let stem = tokens::normalize_digits(&name);
        let token = tokens::scan_file(&stem);
        let short_date = SHORT_DATE_RE.captures_iter(&stem).find_map(|c| {
            chrono::NaiveDate::parse_from_str(&c[1], "%y%m%d")
                .ok()
                .map(|d| d.to_string())
        });
        let letter = LETTER_EP_RE.captures(&stem).and_then(|c| {
            let season = i32::from(c[1].as_bytes()[0].to_ascii_uppercase() - b'A') + 1;
            let ep = c[2].parse().ok()?;
            (1..=5000).contains(&ep).then_some((season, ep))
        });
        let half = HALF_EP_RE.captures(&stem).and_then(|c| c[1].parse().ok());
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

    pub fn explicit(&self) -> bool {
        self.token.explicit_episode
    }

    pub fn sequence_stem(&self) -> &str {
        // 数字集号后的短版本尾缀不参与序列比较，如 339_1 与 339 属于同一集。
        match self.stem.rsplit_once('_') {
            Some((stem, version))
                if stem.ends_with(|c: char| c.is_ascii_digit())
                    && (1..=2).contains(&version.len())
                    && version.bytes().all(|b| b.is_ascii_digit()) =>
            {
                stem
            }
            _ => &self.stem,
        }
    }

    pub fn independent_movie(&self, common_year: Option<i32>) -> bool {
        !self.explicit()
            && self.token.date.is_none()
            && (self.stem.contains("剧场版")
                || self.stem.contains("大电影")
                || self.year.is_some() && self.year != common_year)
    }
}

pub fn directories(mut path: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let (parent, leaf) = path.rsplit_once('/')?;
        path = parent;
        Some((parent, leaf))
    })
}

pub fn physical_dir(rec: &ParsedStrmRecord) -> &str {
    rec.alist_path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

pub fn is_year(name: &str) -> bool {
    name.len() == 4 && matches!(name.parse::<i32>(), Ok(1900..=2099))
}

pub fn scan_dir(path: &str, rules: &[words::Word]) -> tokens::Tokens {
    let mut cur = path;
    let mut first: Option<tokens::Tokens> = None;
    let mut inherited_season: Option<i32> = None;
    while let Some(leaf) = cur.rsplit('/').next() {
        if leaf.is_empty() {
            break;
        }
        let mut token = tokens::scan(&words::apply(rules, leaf, &mut Vec::new()).0);
        let aux = token.title.is_empty()
            || classify::is_auxiliary_subdir(leaf)
            || classify::is_auxiliary_subdir(&token.title);
        if !aux {
            if token.season.is_none() {
                token.season = inherited_season;
            }
            inherit_parent_year(cur, rules, &mut token);
            return token;
        }
        inherited_season = inherited_season.or(token.season);
        first.get_or_insert(token);
        let Some((above, _)) = cur.rsplit_once('/') else {
            break;
        };
        let parent_leaf = above.rsplit('/').next().unwrap_or_default();
        if parent_leaf.is_empty()
            || classify::is_category_bucket_dir(parent_leaf)
            || classify::is_collection_or_category_folder(parent_leaf)
        {
            break;
        }
        cur = above;
    }
    first.unwrap_or_else(|| tokens::scan(""))
}

fn inherit_parent_year(cur: &str, rules: &[words::Word], token: &mut tokens::Tokens) {
    if token.year.is_some() {
        return;
    }
    let Some((above, _)) = cur.rsplit_once('/') else {
        return;
    };
    let parent_leaf = above.rsplit('/').next().unwrap_or_default();
    if parent_leaf.is_empty()
        || classify::is_category_bucket_dir(parent_leaf)
        || classify::is_collection_or_category_folder(parent_leaf)
    {
        return;
    }
    let parent_tok = tokens::scan(&words::apply(rules, parent_leaf, &mut Vec::new()).0);
    if parent_tok.year.is_some()
        && tokens::title_key(&parent_tok.title) == tokens::title_key(&token.title)
    {
        token.year = parent_tok.year;
    }
}

pub fn directory_episode(leaf: &str) -> Option<i32> {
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

pub fn series_year(files: &[FileInfo]) -> Option<i32> {
    let mut years = HashMap::new();
    for year in files.iter().filter_map(|f| f.year) {
        *years.entry(year).or_insert(0usize) += 1;
    }
    years
        .into_iter()
        .find_map(|(year, n)| (n * 2 > files.len()).then_some(year))
}

pub fn episode_number(s: &str) -> Option<i32> {
    let n = s.parse::<i32>().ok()?;
    ((1..=5000).contains(&n)
        && !(1900..=2099).contains(&n)
        && !matches!(n, 480 | 720 | 1080 | 1440 | 2160 | 4320))
    .then_some(n)
}
