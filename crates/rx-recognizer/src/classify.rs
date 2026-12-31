use crate::recognizer::scan_title_year;
use once_cell::sync::Lazy;
use regex::Regex;

pub(crate) static TMDB_ID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\{tmdb-(\d+)\}|\[tmdbid[=:\-](\d+)\]").expect("valid tmdb re"));

static SEASON_DIR_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:(?:^|[\s._\-\[\(])Season\s*(\d{1,4})(?:$|[\s._\-\]\)])|(?:^|[\s._\-\[\(])S0*(\d{1,3})(?:$|[\s._\-\]\)])|第\s*(\d{1,3})\s*季)",
    )
    .expect("valid season dir re")
});

static COLLECTION_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:^(?:合集|全集|系列|演唱会|collection)$|[【\[（(](?:合集|全集|系列|演唱会|collection)[】\]）)]|(?:合集\s*[-_]?\s*\d*|全集|系列电影|电影宇宙|漫威宇宙|扩展宇宙|x战警宇宙|招魂宇宙|怪兽宇宙)$|(?:^|[ ._-])collection$)",
    )
    .expect("valid collection re")
});

static BARE_EP_PREFIX_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(?:S\d{1,3}E\d{1,4}|E\d{1,4}|EP\d{1,4}|第\s*\d+\s*[集话期])(?:$|[\s._\-\[\(])")
        .expect("valid bare ep prefix re")
});

static DISC_PART_PREFIX_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(?:CD\s*\d+|DISC\s*\d+|PART\s*\d+)(?:$|[\s._\-\[\(]+)")
        .expect("valid disc part prefix re")
});

static BARE_TECH_ONLY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^(?:4K|2160P|1080P|720P|480P|REMUX|BDMV|ISO|HEVC|AVC|X264|X265|H264|H265|WEB-DL|BLURAY|HDR|DV|ATMOS|DTS|AAC)$",
    )
    .expect("valid bare tech re")
});

fn parse_cn_season_dir(dir_name: &str) -> Option<i32> {
    let inner = dir_name.trim().strip_prefix('第')?.strip_suffix('季')?.trim();
    let val = match inner {
        "一" => 1,
        "二" | "两" => 2,
        "三" => 3,
        "四" => 4,
        "五" => 5,
        "六" => 6,
        "七" => 7,
        "八" => 8,
        "九" => 9,
        "十" => 10,
        "十一" => 11,
        "十二" => 12,
        "十三" => 13,
        "十四" => 14,
        "十五" => 15,
        "十六" => 16,
        "十七" => 17,
        "十八" => 18,
        "十九" => 19,
        "二十" => 20,
        _ => return None,
    };
    Some(val)
}

pub fn is_special_season_dir(dir_name: &str) -> bool {
    matches!(
        dir_name.trim().to_ascii_lowercase().as_str(),
        "specials"
            | "special"
            | "sp"
            | "sps"
            | "ova"
            | "oad"
            | "extras"
            | "bonus"
            | "oped"
            | "特别篇"
            | "番外"
            | "番外篇"
            | "特典"
    )
}

pub fn is_auxiliary_subdir(dir_name: &str) -> bool {
    let lower = dir_name.trim().to_ascii_lowercase();
    let compact = lower
        .split_whitespace()
        .filter(|tok| !matches!(*tok, "2160" | "1080" | "720" | "480"))
        .collect::<Vec<_>>()
        .join(" ");
    matches!(
        compact.as_str(),
        "国语"
            | "国语版"
            | "国配"
            | "粤语"
            | "粤语版"
            | "国粤双语"
            | "双语"
            | "中英双语"
            | "中文"
            | "英语"
            | "英文"
            | "英文原片"
            | "英配"
            | "日语"
            | "日文"
            | "日配"
            | "韩语"
            | "韩文"
            | "韩配"
            | "法语"
            | "德语"
            | "俄语"
            | "english"
            | "chinese"
            | "mandarin"
            | "cantonese"
            | "japanese"
            | "korean"
            | "french"
            | "spanish"
            | "german"
            | "russian"
            | "dubbed"
            | "subbed"
            | "bilingual"
            | "dual audio"
            | "original"
            | "raw"
            | "full"
            | "complete"
            | "main"
            | "movie"
            | "video"
            | "audio"
            | "原声"
            | "无字幕"
            | "中字"
            | "纯享"
            | "纯享版"
            | "合集"
            | "全集"
            | "剧场版"
            | "电影版"
            | "繁体字幕"
            | "简体字幕"
            | "中文字幕"
            | "双语字幕"
            | "tv动画版"
            | "tv版"
            | "动画版"
            | "正片"
            | "高码版"
            | "修复版"
            | "重制版"
            | "总集"
            | "总集篇"
            | "双语版"
            | "收藏版"
    )
}

/// 判断名称是否为非独立片名的通用结构词/季目录/语言版本目录。
pub fn is_generic_non_title(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.is_empty()
        || is_pure_tmdb_segment(trimmed)
        || is_pure_imdb_segment(trimmed)
        || extract_season_from_dir(trimmed).is_some()
        || is_auxiliary_subdir(trimmed)
}

pub fn is_pure_imdb_segment(seg: &str) -> bool {
    let trimmed = seg.trim();
    let Some(digits) = trimmed
        .strip_prefix("tt")
        .or_else(|| trimmed.strip_prefix("TT"))
    else {
        return false;
    };
    (7..=9).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
}

pub fn extract_season_from_dir(dir_name: &str) -> Option<i32> {
    if is_special_season_dir(dir_name) {
        return Some(0);
    }
    if let Some(cn_season) = parse_cn_season_dir(dir_name) {
        return Some(cn_season);
    }
    let caps = SEASON_DIR_RE.captures(dir_name)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .or_else(|| caps.get(3))
        .and_then(|m| m.as_str().parse::<i32>().ok())
}

pub fn is_pure_tmdb_segment(seg: &str) -> bool {
    TMDB_ID_RE.replace_all(seg, "").trim().is_empty()
}

pub fn is_pure_tmdb_root_dir(root_dir: &str) -> bool {
    root_dir
        .rsplit('/')
        .find(|s| !s.is_empty())
        .is_some_and(is_pure_tmdb_segment)
}

pub fn is_category_bucket_dir(seg: &str) -> bool {
    matches!(
        seg.trim(),
        "电影"
            | "电视剧"
            | "动漫"
            | "动画"
            | "综艺"
            | "音乐"
            | "纪录片"
            | "儿童"
            | "少儿"
            | "刮削失败"
            | "每日更新"
            | "日本"
            | "国漫"
            | "日漫"
            | "欧美"
            | "美剧"
            | "日剧"
            | "韩剧"
            | "泰剧"
            | "英剧"
            | "港剧"
            | "台剧"
            | "国产剧"
            | "外语"
            | "华语"
            | "港台"
            | "大陆"
            | "内地"
            | "中国"
            | "台湾"
            | "香港"
            | "韩国"
            | "美国"
            | "英国"
            | "法国"
            | "德国"
            | "宇宙"
            | "宇宙太空"
            | "动画片"
            | "国语配音"
            | "movies"
            | "Movies"
    )
}

pub fn is_collection_or_category_folder(seg: &str) -> bool {
    let trimmed = seg.trim();
    if trimmed.len() == 1 && trimmed.as_bytes()[0].is_ascii_alphabetic() {
        return true;
    }
    if is_category_bucket_dir(trimmed) {
        return true;
    }
    COLLECTION_RE.is_match(trimmed)
}

pub fn is_bare_or_tech_filename(stem_clean: &str) -> bool {
    let trimmed = stem_clean.trim();
    if trimmed.is_empty()
        || trimmed.chars().all(|c| c.is_ascii_digit())
        || BARE_EP_PREFIX_RE.is_match(trimmed)
    {
        return true;
    }
    let remainder = DISC_PART_PREFIX_RE.replace(trimmed, "").trim().to_string();
    if remainder.is_empty() || remainder.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let (title, _) = scan_title_year(&remainder);
    let t = title.trim();
    t.is_empty()
        || is_generic_non_title(t)
        || t.split(|c: char| c.is_whitespace() || c == '.' || c == '_' || c == '-')
            .filter(|w| !w.is_empty())
            .all(|w| BARE_TECH_ONLY_RE.is_match(w))
}

pub fn extract_title_and_year_from_filename(file_name: &str) -> Option<(String, Option<i32>)> {
    let stem = file_name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(file_name)
        .trim();
    let stem_clean = TMDB_ID_RE.replace_all(stem, "").trim().to_string();
    if is_bare_or_tech_filename(&stem_clean) {
        return None;
    }
    let parsed = scan_title_year(&stem_clean);
    (!is_generic_non_title(&parsed.0)).then_some(parsed)
}

pub fn resolve_pure_tmdb_folder_title_year(
    root_dir: &str,
    is_tv: bool,
    file_names: &[String],
) -> Option<(String, Option<i32>)> {
    let mut rev_segs = root_dir.rsplit('/').filter(|s| !s.is_empty());
    let last_seg = rev_segs.next()?;
    let parent_seg = rev_segs.next()?;
    if !is_pure_tmdb_segment(last_seg) {
        return None;
    }

    if is_tv {
        if extract_season_from_dir(parent_seg).is_some() {
            if let Some(show_seg) = rev_segs.next() {
                return Some(scan_title_year(show_seg));
            }
        }
        return None;
    }

    let grandparent_seg = rev_segs.next();
    if should_extract_from_filename_for_pure_tmdb(parent_seg, grandparent_seg) {
        for fname in file_names {
            if let Some(parsed) = extract_title_and_year_from_filename(fname) {
                return Some(parsed);
            }
        }
    }
    None
}

fn should_extract_from_filename_for_pure_tmdb(
    parent_seg: &str,
    grandparent_seg: Option<&str>,
) -> bool {
    let trimmed = parent_seg.trim();
    if trimmed.is_empty() {
        return true;
    }
    let (parent_clean, parent_year) = scan_title_year(trimmed);
    if parent_year.is_some() {
        return false;
    }
    if is_collection_or_category_folder(trimmed)
        || is_auxiliary_subdir(trimmed)
        || parent_clean.trim().ends_with("电影")
    {
        return true;
    }
    grandparent_seg.is_some_and(|gp| {
        let gp_trimmed = gp.trim();
        !gp_trimmed.is_empty()
            && !is_category_bucket_dir(gp_trimmed)
            && is_collection_or_category_folder(gp_trimmed)
    })
}
