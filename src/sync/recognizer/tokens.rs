use once_cell::sync::Lazy;
use regex::Regex;

macro_rules! pattern {
    ($name:ident, $expr:literal) => {
        static $name: Lazy<Regex> = Lazy::new(|| Regex::new($expr).expect("固定识别表达式"));
    };
}

pattern!(
    TECH,
    r"(?i)(^|[^a-z])(?:\d{3,4}[xX×]\d{3,4}|\d{3,4}[pi]|[248]k|[xh][ .]?26[45]|hevc|avc|av1|vp9|\d{1,2}[ .]?bit|hdr10plus|hdr10\+?|hdr|sdr|dovi|dv|dolby[ ._-]?vision|(?:ddpa?|ddp?|aac|eac3|ac3|lpcm|dts(?:[ ._-]?hd)?|flac|truehd|atmos)(?:[ ._-]?\d\.\d)?|\d{2,3}fps|web[ ._-]?(?:dl|rip)|blu[ ._-]?ray|bdremux|bdrip|dvdrip|remux|linetv|stan)($|[^a-z0-9])|(?i:\[[\da-f]{8}\])"
);
pattern!(
    PROMO_TAIL,
    r"(?i)@by@.*|(?:線上看|在线看|高清帝国|52hdking).*"
);
pattern!(
    PIPE_INDEX_PREFIX,
    r"^[A-Z]\s*[｜|]\s*"
);
pattern!(
    PIPE_TAIL,
    r"\s*[｜|]\s*.+"
);
pattern!(
    BRACKET_NOISE,
    r"(?i)[\[【][^\]】]*(?:原盘|修复|diy|国语|粤语|双语|字幕|中字|简繁|繁简|音轨|菜单|花絮|官译|国配|dts|truehd|atmos|lpcm|ac3|aac|hevc|avc|uhd|bluray|bdremux|bdrip|remux|1080p|2160p|720p|480p|60fps|4k|mp4|mkv|gb|jp|chs|cht|big5|\d+(?:\.\d+)?\s*[gt]b|chdbits|hdsky|frds|tgnb|ttg|cmct|ourbits|hdhome|audies|ubits|pter|wiki|hdchina|beitai|mteam)[^\]】]*[\]】]"
);
pattern!(
    EMPTY_BRACKETS,
    r"\[\s*\]|【\s*】|\(\s*\)|（\s*）"
);
pattern!(
    LEADING_SUBGROUP,
    r"^\[([A-Za-z0-9._\-& ]{2,24})\]\s+(.+)$"
);
pattern!(
    CJK_BRACKET_EN,
    r"^(.+?\p{Han}.*?)\s*\[([A-Za-z][^\]]+)\]$"
);
pattern!(
    DISC_EXTRA_DESC,
    r"(?:全|部分|精彩|附赠)?花絮(?:中字|字幕|简繁|双语|繁简|国语|粤语|删减片段)?"
);
pattern!(
    RELEASE_GROUP_TAIL,
    r"(?i)(?:\s+(?:nf|atvp|amzn|dsnp|max|hmax|hulu|pmtp|kktv|bglobal))?\s*-[a-z0-9@._\[\]]+$"
);
pattern!(
    LANG_VERSION_TAIL,
    r"(?:[\s._\-\(\[（【]+(?:国粤双语|国粤|国语版?|粤语版?|台配|中字|简繁中字|中日双语|中英双语|双语|原声|无字幕|未删减版?|导演剪辑版?|加长版?|修复版?|珍藏版|典藏版|收藏版|电视剧|已?完结|台版|港版|日版|高清版?|蓝光版?)[\)\]）】]*)+$"
);
pattern!(
    DATE,
    r"(?-u:\b)((?:19|20)\d{2})[-./]?(0[1-9]|1[0-2])[-./]?(0[1-9]|[12]\d|3[01])(?-u:\b)"
);
pattern!(
    SERIES_HINT,
    r"(?:全|共|更新至|至第?)\s*\d{1,4}\s*[集话期]|\d{1,4}\s*[集话期]全|(?:^|[\s._\-\(\[（【])\d{1,4}\s*[-~～–]\s*\d{1,4}\s*[集季全](?:$|[\s._\-\)\]）】])|(?:^|[\s._\-\(\[（【])[一二两三四五六七八九十]+季全(?:$|[\s._\-\)\]）】])|(?:^|[\s._\-\(\[（【])\d{2,4}\s*[集话期](?:$|[\s._\-\)\]）】])"
);
pattern!(
    HAN_TRAILING_EP,
    r"\p{Han}(\d{1,3})(?:$|[\s._\-－—《【（(])"
);
pattern!(
    PAIR,
    r"(?i)(?:(?-u:\b)|(\p{Han}))S(\d{1,2})E(\d{1,4})(?:[ ._-]*E\d{1,4}|v\d+|[a-e](?:[,&+\-]?[a-e]){0,2})*(?:$|([^\dA-Za-z]))|(?i)(?-u:\b)SE(\d{1,2})[._-](\d{1,3})(?:$|([^\dA-Za-z]))|(?i)(?-u:\b)S(0\d|[12]\d)(0[1-9]|[1-9]\d)(?:$|([^\dA-Za-z]))|(?i)(?:^|([^\dA-Za-z]))(\d{1,2})x(\d{1,3})(?:$|([^\dA-Za-z]))"
);
pattern!(
    EP,
    r"(?i)(?-u:\b)EP?(\d{1,4})(?:[ ._-]*E\d{1,4}|v\d+|[a-e](?:[,&+\-]?[a-e]){0,2})?(?:$|([^\dA-Za-z]))|\[(\d{1,4})(?:v\d+)?\]|(?:^|([\s.]))-\s*(\d{1,3})(?:v\d+)?(?:$|([^\dA-Za-z]))|第\s*(\d{1,4}|[零〇一二两三四五六七八九十百]+)\s*[集话期]"
);
pattern!(
    DISC_PART_EP,
    r"(?i)\b(?:part|pt|cd|disc)[ ._-]*(\d{1,3})\b"
);
pattern!(PART, r"(?:(上|中|下)[集部篇]|[（(\[](上|中|下)[）)\]])");
pattern!(
    SEASON,
    r"(?i)(?:(?-u:\b)|(\p{Han}))(?:season[ ._-]*|s)(\d{1,2})(?:$|([^\dA-Za-z]))|第\s*(\d{1,2}|[零〇一二两三四五六七八九十百]+)\s*季"
);
pattern!(YEAR, r"(?:^|[^\d])((?:19|20)\d{2})(?:$|[^\d])");
pattern!(TMDB, r"(?i)\{tmdb-(\d+)\}");
pattern!(IMDB, r"(?i)\btt\d{7,9}\b");
pattern!(
    SPECIAL,
    r"直拍|纯享|加更|花絮|幕后|未播|先导|彩蛋|番外|特别篇|(?i:(?-u:\b)(?:sp|ova|oad)(?:[ ._-]*\d{1,3})?(?-u:\b)|\bspecials?\b)"
);
pattern!(
    OP_ED_SPECIAL,
    r"(?i)(?:^|[\s._\-\[\(【（]|\p{Han})(?:nc)?(?:op|ed)\d{0,2}(?:$|[\s._\-\]\)】）])"
);
pattern!(
    LEADING_MMDD,
    r"^(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])(?:$|[^\d])"
);
pattern!(
    TITLES,
    r"^(.+?\p{Han}.*?)\s+([A-Za-z][A-Za-z0-9 .’'&:：\-]+)$"
);
pattern!(
    REVERSE_TITLES,
    r"^([A-Za-z][A-Za-z0-9 .’'&:\-]+?)\s+(\p{Han}.*)$"
);
pattern!(
    LEADING_NUMBER,
    r"^(\d{1,3})(?:v\d+)?(?:\s+|[._-]+)([^\d].*)$"
);
pattern!(BARE, r"^\d{1,3}$");
pattern!(RANGE, r"^\d+\s*[-~～–]\s*\d+$");

pub(super) fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || "._-[]()【】（）{}|".contains(c))
}

fn number(value: &str) -> Option<i32> {
    if let Ok(n) = value.parse() {
        return Some(n);
    }
    let mut total = 0;
    let mut digit = 0;
    for c in value.chars() {
        match c {
            '十' => {
                total += digit.max(1) * 10;
                digit = 0;
            }
            '百' => {
                total += digit.max(1) * 100;
                digit = 0;
            }
            '两' => digit = 2,
            '〇' => digit = 0,
            _ => digit = "零一二三四五六七八九".chars().position(|n| n == c)? as i32,
        }
    }
    Some(total + digit)
}

pub(super) fn bare(s: &str) -> Option<i32> {
    let s = trim(s);
    BARE.is_match(s).then(|| s.parse().ok()).flatten()
}

/// 识别「纯数字集号」或「数字集号 + 纯画质/语言后缀」（如 `01_4K`、`02.1080p.H265`、`03.国语`）。
/// 若剥离技术词/语言尾缀后仍残留真实片名文字（如 `01.千与千寻.1080p`），返回 `None`，避免误伤电影合集。
pub(super) fn bare_episode(s: &str) -> Option<i32> {
    if let Some(ep) = bare(s) {
        return Some(ep);
    }
    pattern!(
        BARE_QUALITY_TAG,
        r"(?i)(^|[\s._-])(?:uhd|fhd|hd|hq|bd|dvd|web|2160|1080|720|高码率?|高帧率?|\d{2,3}帧|杜比视界?|臻彩|菁彩)($|[\s._-])"
    );
    let normalized = s.replace('_', " ");
    let cleaned = BRACKET_NOISE.replace_all(&normalized, " ");
    let cleaned = TECH.replace_all(&cleaned, "$1 $2");
    let cleaned = TECH.replace_all(&cleaned, "$1 $2");
    let cleaned = BARE_QUALITY_TAG.replace_all(&cleaned, "$1 $2");
    let cleaned = BARE_QUALITY_TAG.replace_all(&cleaned, "$1 $2");
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = LANG_VERSION_TAIL.replace(&cleaned, "");
    bare(&cleaned)
}

pub(super) fn loose(s: &str) -> Option<i32> {
    let cleaned = DATE.replace_all(s, " ");
    let cleaned = SERIES_HINT.replace_all(&cleaned, " ");
    let cleaned = TECH.replace_all(&cleaned, "$1 $2");
    let cleaned = TECH.replace_all(&cleaned, "$1 $2");
    let cleaned = YEAR.replace_all(&cleaned, " ");
    let trimmed = trim(&cleaned);
    let trimmed = if let Some(m) = LEADING_MMDD.find(trimmed) {
        let rest = trim(&trimmed[m.end()..]);
        if !rest.is_empty() { rest } else { trimmed }
    } else {
        trimmed
    };
    bare(trimmed)
        .or_else(|| LEADING_NUMBER.captures(trimmed).and_then(|c| number(&c[1])))
        .or_else(|| {
            HAN_TRAILING_EP
                .captures(trimmed)
                .and_then(|c| number(&c[1]))
                .filter(|&n| (1..=999).contains(&n))
        })
}

pub(super) fn range(s: &str) -> bool {
    RANGE.is_match(s.trim())
}

pub(super) struct Tokens {
    pub title: String,
    pub english: Option<String>,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub part_only_episode: bool,
    pub explicit_season_ep: bool,
    pub date: Option<String>,
    pub special: Option<String>,
    pub tmdb: Option<i32>,
    pub imdb: Option<String>,
    pub series_hint: bool,
}

pub(super) fn scan(s: &str) -> Tokens {
    let normalized = s.replace('_', " ");
    let s = normalized.as_str();
    let tmdb = TMDB.captures(s).and_then(|c| c[1].parse().ok());
    let imdb = IMDB.find(s).map(|m| m.as_str().to_ascii_lowercase());
    let s = TMDB.replace_all(s, " ");
    let s = IMDB.replace_all(&s, " ");
    let date = DATE.captures_iter(&s).find_map(|c| {
        chrono::NaiveDate::from_ymd_opt(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?)
            .map(|date| date.to_string())
    });
    let s = DATE.replace_all(&s, " ");
    let s = PIPE_INDEX_PREFIX.replace(&s, "").into_owned();
    let s = if let Some(m) = PROMO_TAIL.find(&s) {
        if !trim(&s[..m.start()]).is_empty() {
            s[..m.start()].to_owned()
        } else {
            s
        }
    } else {
        s
    };
    let s = if let Some(m) = PIPE_TAIL.find(&s) {
        let head = trim(&s[..m.start()]);
        if head.chars().count() >= 2 {
            head.to_owned()
        } else {
            s
        }
    } else {
        s
    };
    let s = BRACKET_NOISE.replace_all(&s, " ");
    let series_hint = SERIES_HINT.is_match(&s);
    let s = SERIES_HINT.replace_all(&s, " ");
    // 保留前后边界字符（$1 / $2），避免吃掉紧邻的年份末位数字（如 `倚天屠龙记1994H265` 中的 `4`）
    let s = TECH.replace_all(&s, "$1 $2");
    let s = TECH.replace_all(&s, "$1 $2");
    let pair_cap = PAIR.captures(&s).and_then(|c| {
        let (sv, ev) = if let (Some(a), Some(b)) = (c.get(2), c.get(3)) {
            (a.as_str(), b.as_str())
        } else if let (Some(a), Some(b)) = (c.get(5), c.get(6)) {
            (a.as_str(), b.as_str())
        } else if let (Some(a), Some(b)) = (c.get(8), c.get(9)) {
            (a.as_str(), b.as_str())
        } else if let (Some(a), Some(b)) = (c.get(12), c.get(13)) {
            (a.as_str(), b.as_str())
        } else {
            return None;
        };
        let sn = number(sv)?;
        let en = number(ev)?;
        ((0..=50).contains(&sn) && (1..=2000).contains(&en)).then_some((sn, en))
    });
    let mut season = pair_cap.map(|(sn, _)| sn);
    let mut episode = pair_cap.map(|(_, en)| en);
    let explicit_season_ep = season.is_some_and(|sn| sn > 0) && episode.is_some();
    let s = PAIR.replace_all(&s, |c: &regex::Captures| {
        let pre = c.get(1).or_else(|| c.get(11)).map_or("", |m| m.as_str());
        let post = c
            .get(4)
            .or_else(|| c.get(7))
            .or_else(|| c.get(10))
            .or_else(|| c.get(14))
            .map_or("", |m| m.as_str());
        format!("{pre} {post}")
    });
    let had_explicit_ep = episode.is_some();
    episode = episode.or_else(|| {
        EP.captures_iter(&s).find_map(|c| {
            if let Some(m) = c.get(3) {
                let n = number(m.as_str())?;
                return ((1..=2000).contains(&n) && !(1900..=2099).contains(&n)).then_some(n);
            }
            [1, 5, 7]
                .into_iter()
                .filter_map(|idx| c.get(idx))
                .find_map(|m| number(m.as_str()))
                .filter(|&n| (1..=2000).contains(&n))
        })
    });
    let has_explicit_ep = had_explicit_ep || episode.is_some();
    let s = EP.replace_all(&s, |c: &regex::Captures| {
        if let Some(m) = c.get(3) {
            if number(m.as_str()).is_some_and(|n| (1900..=2099).contains(&n)) {
                return c[0].to_owned();
            }
        }
        let pre = c.get(4).map_or("", |m| m.as_str());
        let post = c.get(2).or_else(|| c.get(6)).map_or("", |m| m.as_str());
        format!("{pre} {post}")
    });
    let mut part_only_episode = false;
    if episode.is_none() {
        if let Some(ep) = DISC_PART_EP
            .captures(&s)
            .and_then(|c| number(&c[1]))
            .filter(|&n| (1..=99).contains(&n))
        {
            episode = Some(ep);
            part_only_episode = true;
        }
    }
    let s = DISC_PART_EP.replace_all(&s, " ");
    if episode.is_none() {
        if let Some(part_ep) = PART
            .captures(&s)
            .and_then(|c| c.get(1).or_else(|| c.get(2)))
            .map(|m| if m.as_str() == "上" { 1 } else { 2 })
        {
            if let Some(real_ep) = loose(&s) {
                episode = Some(real_ep);
            } else {
                episode = Some(part_ep);
                part_only_episode = true;
            }
        }
    }
    let s = PART.replace_all(&s, " ");
    season = season.or_else(|| {
        SEASON
            .captures(&s)
            .and_then(|c| c.get(2).or_else(|| c.get(4)))
            .and_then(|m| number(m.as_str()))
            .filter(|&n| (0..=50).contains(&n))
    });
    let s = SEASON.replace_all(&s, |c: &regex::Captures| {
        let pre = c.get(1).map_or("", |m| m.as_str());
        let post = c.get(3).map_or("", |m| m.as_str());
        format!("{pre} {post}")
    });
    let s = EMPTY_BRACKETS.replace_all(&s, " ");
    let s = EMPTY_BRACKETS.replace_all(&s, " ");
    let s = if let Some(c) = LEADING_SUBGROUP.captures(s.trim()) {
        let rest = trim(&c[2]);
        if !rest.is_empty() && rest.chars().any(char::is_alphabetic) {
            c[2].to_owned()
        } else {
            s.into_owned()
        }
    } else {
        s.into_owned()
    };
    let s_for_special = DISC_EXTRA_DESC.replace_all(&s, " ");
    let special_hit = SPECIAL.is_match(&s_for_special)
        || (!has_explicit_ep && OP_ED_SPECIAL.is_match(&s_for_special));
    // 已明确标注正片季集号（如 S01E01 / S08E01）或含连续集号但仅触发英文 Special/特别，绝不强行打入 S00
    let special = if special_hit && !explicit_season_ep {
        let only_title_special = has_explicit_ep
            && !s_for_special.contains("加更")
            && !s_for_special.contains("纯享")
            && !s_for_special.contains("直拍")
            && !s_for_special.contains("未播")
            && !s_for_special.contains("先导")
            && !s_for_special.contains("彩蛋")
            && !s_for_special.contains("番外")
            && !s_for_special.contains("特别篇")
            && !s_for_special.contains("花絮")
            && !s_for_special.contains("幕后")
            && !OP_ED_SPECIAL.is_match(&s_for_special);
        (!only_title_special).then(|| trim(&s).replace(['.', '_'], " "))
    } else {
        None
    };
    let mut title = s.trim();
    let mut year = None;
    let valid_years: Vec<_> = YEAR
        .captures_iter(title)
        .filter_map(|c| {
            let m = c.get(1)?;
            let y = number(m.as_str())?;
            (1895..=2028).contains(&y).then_some((m, y))
        })
        .collect();
    if let Some(&(m, y)) = valid_years.last() {
        let before_raw = title[..m.start()].trim_end_matches(|c: char| c.is_whitespace() || "[({（【".contains(c));
        let before = trim(before_raw);
        let after = trim(&title[m.end()..]);
        let is_title_1900 = y == 1900
            && (before.to_ascii_lowercase().ends_with("of")
                || before.ends_with("唐探")
                || before.ends_with("警局")
                || before.to_ascii_lowercase().ends_with("chinatown"));
        if !is_title_1900 {
            if !before.is_empty() {
                year = Some(y);
                title = before_raw.trim();
            } else if after.chars().any(char::is_alphabetic) {
                year = Some(y);
                title = after;
            }
        }
    }
    let bracket_split = CJK_BRACKET_EN
        .captures(title)
        .map(|c| (trim(&c[1]).to_owned(), trim(&c[2]).to_owned()));
    let normalized = trim(title).replace(['.', '_'], " ");
    let normalized = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized = if let Some(m) = RELEASE_GROUP_TAIL.find(&normalized) {
        let head = normalized[..m.start()].trim();
        let tail = &normalized[m.start()..];
        let has_space_before_dash = tail.starts_with(char::is_whitespace);
        if (has_space_before_dash && head.chars().count() >= 2)
            || (head.contains(' ') && head.chars().count() >= 4)
        {
            head.to_owned()
        } else {
            normalized
        }
    } else {
        normalized
    };
    let normalized = LANG_VERSION_TAIL.replace(&normalized, "").trim().to_owned();
    let (title, english) = if let Some((cn, en)) = bracket_split {
        (cn, Some(en))
    } else if let Some(c) = TITLES.captures(&normalized) {
        (trim(&c[1]).to_owned(), Some(trim(&c[2]).to_owned()))
    } else if let Some(c) = REVERSE_TITLES.captures(&normalized) {
        (trim(&c[2]).to_owned(), Some(trim(&c[1]).to_owned()))
    } else {
        (
            normalized.clone(),
            normalized
                .chars()
                .any(|c| c.is_ascii_alphabetic())
                .then_some(normalized)
                .filter(|s| s.is_ascii()),
        )
    };
    let title = if bare(&title).is_some() || !title.chars().any(char::is_alphanumeric) {
        String::new()
    } else {
        title
    };
    Tokens {
        title,
        english,
        year,
        season,
        episode,
        part_only_episode,
        explicit_season_ep,
        date,
        special,
        tmdb,
        imdb,
        series_hint,
    }
}

pub(super) fn has_chinese(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

pub(super) fn title_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
