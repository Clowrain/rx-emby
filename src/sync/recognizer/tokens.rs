use once_cell::sync::Lazy;
use regex::Regex;

macro_rules! pattern {
    ($name:ident, $expr:literal) => {
        static $name: Lazy<Regex> = Lazy::new(|| Regex::new($expr).expect("固定识别表达式"));
    };
}

pattern!(
    TECH,
    r"(?i)(^|[^a-z])(?:(?:uhd|fhd|hd|bd)\d{3,4}[pi]|[xh][ .]?26[45]|hevc|avc|av1|vp9|hdr10plus|hdr10\+?|hdr|sdr|dovi|dv|dolby[ ._-]?vision|(?:ddpa?|ddp?|aac|eac3|ac3|lpcm|dts(?:[ ._-]?hd)?|flac|truehd|atmos)(?:[ ._-]?\d\.\d)?|web[ ._-]?(?:dl|rip)|blu[ ._-]?ray|bdremux|bdrip|dvdrip|remux|linetv|stan|mytvsuper(?:源码)?)($|[^a-z0-9])|(?i)(^|[^a-z0-9])(?:\d{3,4}\s*[xX×]\s*\d{3,4}|\d{3,4}[pi]|[248]k|\d{1,2}[ .]?bit|\d{2,3}fps)($|[^a-z0-9])|(?i:\[[\da-f]{8}\])"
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
    r"(?i)[\[【][^\]】]*(?:原盘|修复|diy|国语|粤语|韩语|日语|双语|字幕组?|中字|简繁|繁简|简日|中日|繁中|简中|内嵌|外挂|超清|高清|音轨|菜单|花絮|官译|国配|dts|truehd|atmos|lpcm|ac3|aac|hevc|avc|uhd|bluray|bdremux|bdrip|dvdrip|webrip|remux|1080p|2160p|720p|480p|60fps|4k|mp4|mkv|gb|jp|chs|cht|big5|\d+(?:\.\d+)?\s*[mgt]b|共\d+[集期话周季]|全\d+[集期话季]|\d+[集期话季]全|chdbits|hdsky|frds|tgnb|ttg|cmct|ourbits|hdhome|audies|ubits|pter|wiki|hdchina|beitai|mteam)[^\]】]*[\]】]"
);
pattern!(
    PAREN_NOISE,
    r"(?i)[(（][^()（）]*(?:原盘|蓝光|字幕|中字|国语|粤语|双语|国配|音轨|完结?|全\d+[集期话季]|\d+完结|\d+(?:\.\d+)?\s*[mgt]b)[^()（）]*[)）]"
);
pattern!(
    LEADING_INDEX_BRACKET,
    r"^【\s*\d{1,3}\s*】\s*(.+)$"
);
pattern!(
    BRACKET_EP_RANGE,
    r"[\[【]\s*\d{1,4}\s*[-~～–]\s*\d{1,4}\s*[\]】]"
);
pattern!(
    EMPTY_BRACKETS,
    r"\[\s*\]|【\s*】|\(\s*\)|（\s*）"
);
pattern!(
    LEADING_SUBGROUP,
    r"^\[([A-Za-z0-9._\-& ]{2,24})\]\s*(.+)$"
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
    r"(?:[\s._\-\(\[（【]+(?:国粤双语|国粤|国语版?|粤语版?|台配|韩语中字|日语中字|英语中字|繁中字幕|简中字幕|繁体字幕|简体字幕|中字|简繁中字|中日双语|中英双语|双语|原声|无字幕|未删减版?|导演剪辑版?|加长版?|修复版?|珍藏版|典藏版|收藏版|电视剧|已?完结|台版|港版|日版|高清版?|蓝光版?)[\)\]）】]*)+$"
);
pattern!(
    DATE,
    r"(?-u:\b)((?:19|20)\d{2})(?:[-./]?(0[1-9]|1[0-2])[-./]?(0[1-9]|[12]\d|3[01])|[-./|](0?[1-9]|1[0-2])[-./|](0?[1-9]|[12]\d|3[01]))(?-u:\b)"
);
pattern!(
    BUNDLE_PLUS_EXTRA,
    r"(?i)(?:(?:\+|＋|&)\s*(?:ova|oad|sp(?:x\d+)?|specials?|特别篇|特别版|番外篇?|剧场版|大电影|漫画|特典|最终章|回忆篇|总集篇|前传|外传))+"
);
pattern!(
    SERIES_HINT,
    r"[\[【]\s*(?:(?:香港|台湾|国产|大陆)?(?:连续剧|系列剧)\s*)?\d{1,4}\s*全集\s*[\]】]|(?:全|共|更新至|至第?)\s*\d{1,4}\s*[集话期]|\d{1,4}\s*(?:[集话期]全|全集)|(?:^|[\s._\-\(\[（【])\d{1,4}\s*[-~～–]\s*\d{1,4}\s*[集季全](?:$|[\s._\-\)\]）】])|(?:^|[\s._\-\(\[（【])[一二两三四五六七八九十]+季全(?:$|[\s._\-\)\]）】])|(?:^|[\s._\-\(\[（【])\d{2,4}\s*[集话期](?:$|[\s._\-\)\]）】])|(?i)(?-u:\b)s\d{1,2}\s*[-~～–]\s*s?\d{1,2}(?-u:\b)"
);
pattern!(
    HAN_TRAILING_EP,
    r"\p{Han}(\d{1,3})(?:$|[\s._\-－—《【（(])"
);
pattern!(
    PAIR,
    r"(?i)(?:(?-u:\b)|(\p{Han}))S(\d{1,2}|(?:19|20)\d{2})E(\d{1,4})(?:[ ._-]*E\d{1,4}|v\d+|[a-e](?:[,&+\-]?[a-e]){0,2})*(?:$|([^\dA-Za-z]))|(?i)(?-u:\b)SE(\d{1,2})[._-](\d{1,3})(?:$|([^\dA-Za-z]))|(?i)(?-u:\b)S(0\d|[12]\d)(0[1-9]|[1-9]\d)(?:$|([^\dA-Za-z]))|(?i)(?:^|([^\dA-Za-z]))(\d{1,2})x(\d{1,3})(?:$|([^\dA-Za-z]))"
);
pattern!(
    EP,
    r"(?i)(?-u:\b)EP?(\d{1,4})(?:[ ._-]*E\d{1,4}|v\d+|[a-e](?:[,&+\-]?[a-e]){0,2})?(?:$|([^\dA-Za-z]))|\[(\d{1,4})(?:v\d+)?\]|(?:^|([\s.]))-\s*(\d{1,3})(?:v\d+)?(?:$|([^\dA-Za-z]))|第\s*(\d{1,4}|[零〇一二两三四五六七八九十百]+)\s*[集话期回]|(?i)(?:^|([^\dA-Za-z]))Ch(\d{1,4})(?:$|([^\dA-Za-z]))"
);
pattern!(EPISODE, r"(?i)\bEpisode[ ._-]*(0*\d{1,4})\b");
pattern!(PADDED_EP, r"(0[0-9]{1,3})[ ._-]*[集话期]");
pattern!(NUMBERED_EP, r"第\s*(\d{1,4})\s*[集话期回]");
pattern!(
    DISC_PART_EP,
    r"(?i)\b(?:part|pt|cd|disc)[ ._-]*(\d{1,3})\b"
);
pattern!(PART, r"(?:(上|中|下)[集部篇]|[（(\[](上|中|下)[）)\]])");
pattern!(
    SEASON,
    r"(?i)(?:(?-u:\b)|(\p{Han}))(?:season[ ._-]*|s)(\d{1,2})(?:$|([^\dA-Za-z]))|第\s*(\d{1,2}|[零〇一二两三四五六七八九十百]+)\s*季|(?i)(?-u:\b)season[ ._-]*((?:19|20)\d{2})(?:$|([^\dA-Za-z]))"
);
pattern!(YEAR, r"((?:19|20)\d{2})");
pattern!(TMDB, r"(?i)\{tmdb-(\d+)\}|\[tmdbid[=:\-](\d+)\]");
pattern!(IMDB, r"(?i)\btt\d{7,9}\b");
pattern!(
    SPECIAL,
    r"直拍|纯享|加更|花絮|幕后|未播|先导|彩蛋|番外|特别篇|(?i:(?:(?-u:\b)|(?:19|20)\d{2})(?:sp|ova|oad)(?:[ ._-]*\d{1,3})?(?:$|[^A-Za-z0-9])|\bspecials?\b)"
);
pattern!(
    SPECIAL_NUM,
    r"(?i)(?:(?-u:\b)|(?:19|20)\d{2})(?:sp|ova|oad)[ ._-]*(\d{1,3})(?:$|[^A-Za-z0-9])"
);
pattern!(
    YEAR_ATTACHED_SPECIAL,
    r"(?i)(?:19|20)\d{2}(?:sp|ova|oad)(?:\d{1,3})?(?:$|[^A-Za-z0-9])"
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
    r"^(\d{1,3})(?:v\d+)?(?:\s+|[._\-．]+)([^\d].*)$"
);
pattern!(BARE, r"^\d{1,3}$");
pattern!(RANGE, r"^\d+\s*[-~～–]\s*\d+$");
pattern!(
    EPISODE_BUNDLE,
    r"(?i)(?:^|[^a-z0-9])(?:parts?|episodes?|eps?|pt|s\d{1,2}e)[ ._-]*\d{1,4}[ ._]*(?:to|[-~～–至])[ ._]*(?:e|ep)?\d{1,4}(?:$|[^a-z0-9])|(?:^|[^0-9])第?\d{1,3}\s*[-~～–至]\s*\d{1,3}\s*(?:合集|全集|[集话期])|[\[【]\s*\d{1,3}\s*[-~～–]\s*\d{1,3}\s*[\]】]"
);
pattern!(
    RELEASE_RESIDUE,
    r"(?i)(?:^|[^a-z0-9])(?:xvid|divx|[xh][ ._-]?26[45]|dvdrip|bdrip|webrip|hr[ ._-]?hdtv|hdtvrip|hevc|chdbits|hdsky|cmct|frds|chs|cht|dubbed|multi[ ._-]?audio)(?:$|[^a-z0-9])|[-_.](?:english|chinese|japanese|mandarin|cantonese)(?:$|[-_.])|(?:国粤双语|国英双语|中英双语|简繁中字|英语中字|双语中字|双语字幕|蓝光原盘|国语配音|字幕组)"
);

pub(super) fn episode_bundle(name: &str) -> bool {
    EPISODE_BUNDLE.is_match(name)
}

pub(super) fn release_residue(title: &str) -> bool {
    RELEASE_RESIDUE.is_match(title)
}

pub(super) fn trim(s: &str) -> &str {
    let mut cur = s.trim_matches(|c: char| c.is_whitespace() || "._-|".contains(c));
    const PAIRS: [(char, char); 5] = [('(', ')'), ('[', ']'), ('{', '}'), ('（', '）'), ('【', '】')];
    loop {
        let prev = cur;
        cur = cur.trim_matches(|c: char| c.is_whitespace() || "._-|".contains(c));
        for (open, close) in PAIRS {
            if cur.starts_with(open) && cur.ends_with(close) {
                let inner = &cur[open.len_utf8()..cur.len() - close.len_utf8()];
                let mut depth = 0i32;
                let mut wraps_whole = true;
                for ch in inner.chars() {
                    if ch == open {
                        depth += 1;
                    } else if ch == close {
                        depth -= 1;
                        if depth < 0 {
                            wraps_whole = false;
                            break;
                        }
                    }
                }
                if wraps_whole && depth == 0 {
                    cur = inner;
                    continue;
                }
            }
            if cur.starts_with(close) {
                cur = &cur[close.len_utf8()..];
                continue;
            }
            if cur.ends_with(open) {
                cur = &cur[..cur.len() - open.len_utf8()];
                continue;
            }
            if cur.starts_with(open) && !cur.contains(close) {
                cur = &cur[open.len_utf8()..];
            } else if cur.ends_with(close) && !cur.contains(open) {
                cur = &cur[..cur.len() - close.len_utf8()];
            }
        }
        if cur == prev {
            break;
        }
    }
    cur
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
    let cleaned = TECH.replace_all(&cleaned, "$1$3 $2$4");
    let cleaned = TECH.replace_all(&cleaned, "$1$3 $2$4");
    let cleaned = BARE_QUALITY_TAG.replace_all(&cleaned, "$1 $2");
    let cleaned = BARE_QUALITY_TAG.replace_all(&cleaned, "$1 $2");
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = LANG_VERSION_TAIL.replace(&cleaned, "");
    bare(&cleaned)
}

pub(super) fn loose(s: &str) -> Option<i32> {
    let cleaned = DATE.replace_all(s, " ");
    let cleaned = SERIES_HINT.replace_all(&cleaned, " ");
    let cleaned = TECH.replace_all(&cleaned, "$1$3 $2$4");
    let cleaned = TECH.replace_all(&cleaned, "$1$3 $2$4");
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

pub(super) fn has_leading_season_prefix(s: &str) -> bool {
    pattern!(
        LEADING_SEASON_PREFIX,
        r"(?i)^(?:第\s*(?:\d{1,2}|[零〇一二两三四五六七八九十百]+)\s*季|season\s*\d{1,2}|se?0*\d{1,2})(?:$|[\s._\-－:：(\[（【])"
    );
    LEADING_SEASON_PREFIX.is_match(s.trim())
}

pub(super) fn extract_se_season_subdir(s: &str) -> Option<i32> {
    pattern!(
        SE_SUBDIR,
        r"(?i)^se0*(\d{1,2})(?:$|[\s._\-－:：(\[（【])"
    );
    SE_SUBDIR
        .captures(s.trim())
        .and_then(|c| number(&c[1]))
        .filter(|&n| (0..=50).contains(&n))
}

pub(super) fn has_special_episode_code(s: &str) -> bool {
    SPECIAL_NUM.is_match(s)
        || YEAR_ATTACHED_SPECIAL.is_match(s)
        || OP_ED_SPECIAL.is_match(s)
        || s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| matches!(w.to_ascii_lowercase().as_str(), "sp" | "ova" | "oad" | "specials"))
}

pub(super) struct Tokens {
    pub title: String,
    pub english: Option<String>,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub part_only_episode: bool,
    pub explicit_season_ep: bool,
    pub explicit_episode: bool,
    pub date: Option<String>,
    pub special: Option<String>,
    pub special_is_en_word_only: bool,
    pub tmdb: Option<i32>,
    pub imdb: Option<String>,
    pub tmdb_conflict: bool,
    pub imdb_conflict: bool,
    pub series_hint: bool,
}

/// 判断视频文件名（含扩展名）是否包含显式季集或分集编号，保护带日期文件不被播出日期改写集号。
pub(crate) fn has_explicit_episode_token(file_name: &str) -> bool {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(head, _)| head);
    scan_file(stem).explicit_episode
}

pub(super) fn normalize_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '０'..='９' => (b'0' + (c as u32 - '０' as u32) as u8) as char,
            _ => c,
        })
        .collect()
}

pub(super) fn episode_label(s: &str, allow_single: bool) -> Option<(std::ops::Range<usize>, i32)> {
    EPISODE.captures_iter(s).find_map(|c| {
        let n = number(&c[1])?;
        ((1..=5000).contains(&n) && (allow_single || n >= 10 || c[1].starts_with('0')))
            .then(|| (c.get(0).unwrap().range(), n))
    })
}

fn padded_episode(s: &str) -> Option<(std::ops::Range<usize>, i32)> {
    PADDED_EP.captures_iter(s).find_map(|c| {
        let m = c.get(0)?;
        let before = &s[..m.start()];
        let prefix = before.trim_end_matches([' ', '.', '_', '-']);
        let after = s[m.end()..].trim_start_matches([' ', '.', '_', '-']);
        if before.ends_with(|ch: char| ch.is_ascii_digit())
            || prefix.ends_with(['全', '共', '第'])
            || prefix.ends_with("更新至")
            || after.starts_with(['全', '完'])
        {
            return None;
        }
        let n = number(&c[1])?;
        (n > 0).then(|| (m.range(), n))
    })
}

pub(super) fn scan(s: &str) -> Tokens {
    scan_segment(s, false)
}

pub(super) fn scan_file(s: &str) -> Tokens {
    scan_segment(s, true)
}

fn scan_segment(s: &str, file: bool) -> Tokens {
    let mut normalized = normalize_digits(s).replace('_', " ");
    let extra_episode = episode_label(&normalized, false)
        .or_else(|| if file && !PAIR.is_match(&normalized) && !EP.is_match(&normalized) {
            padded_episode(&normalized)
        } else {
            None
        })
        .map(|(range, n)| {
            normalized.replace_range(range, " ");
            n
        });
    let s = normalized.as_str();
    let mut tmdb: Option<i32> = None;
    let mut tmdb_conflict = false;
    for cap in TMDB.captures_iter(s) {
        if let Some(id) = cap
            .get(1)
            .or_else(|| cap.get(2))
            .and_then(|m| m.as_str().parse::<i32>().ok())
        {
            match tmdb {
                None => tmdb = Some(id),
                Some(prev) if prev != id => tmdb_conflict = true,
                _ => {}
            }
        }
    }
    if tmdb_conflict {
        tmdb = None;
    }
    let mut imdb: Option<String> = None;
    let mut imdb_conflict = false;
    for m in IMDB.find_iter(s) {
        let id = m.as_str().to_ascii_lowercase();
        match &imdb {
            None => imdb = Some(id),
            Some(prev) if prev != &id => imdb_conflict = true,
            _ => {}
        }
    }
    if imdb_conflict {
        imdb = None;
    }
    let s = TMDB.replace_all(s, " ");
    let s = IMDB.replace_all(&s, " ");
    let date = DATE.captures_iter(&s).find_map(|c| {
        let m = c.get(2).or_else(|| c.get(4))?;
        let d = c.get(3).or_else(|| c.get(5))?;
        chrono::NaiveDate::from_ymd_opt(c[1].parse().ok()?, m.as_str().parse().ok()?, d.as_str().parse().ok()?)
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
    let series_hint = SERIES_HINT.is_match(&s);
    let s = BRACKET_NOISE.replace_all(&s, |c: &regex::Captures| {
        if PAIR.is_match(&c[0]) {
            c[0].to_owned()
        } else {
            " ".to_owned()
        }
    });
    let s = PAREN_NOISE.replace_all(&s, " ");
    let s = BRACKET_EP_RANGE.replace_all(&s, " ");
    let s = if let Some(c) = LEADING_INDEX_BRACKET.captures(s.trim()) {
        let rest = trim(&c[1]);
        if !rest.is_empty() && rest.chars().any(char::is_alphabetic) {
            c[1].to_owned()
        } else {
            s.into_owned()
        }
    } else {
        s.into_owned()
    };
    let s = BUNDLE_PLUS_EXTRA.replace_all(&s, " ");
    // “第 59 集”中的“59 集”也匹配总集数提示，先保留单集证据，排除“更新至第”。
    let mut numbered_ep = None;
    let s = NUMBERED_EP.replace_all(&s, |c: &regex::Captures| {
        if s[..c.get(0).unwrap().start()].ends_with('至') {
            return c[0].to_owned();
        }
        numbered_ep = numbered_ep.or_else(|| number(&c[1]).filter(|n| (1..=5000).contains(n)));
        " ".to_owned()
    });
    let s = SERIES_HINT.replace_all(&s, " ");
    // 保留前后边界字符，避免吃掉紧邻的年份末位数字（如 `倚天屠龙记1994H265` 中的 `4`），同时避免切裂 `10bit`
    let s = TECH.replace_all(&s, "$1$3 $2$4");
    let s = TECH.replace_all(&s, "$1$3 $2$4");
    let pair_cap = PAIR.captures(&s).and_then(|c| {
        let (sv, ev, max_season) = if let (Some(a), Some(b)) = (c.get(2), c.get(3)) {
            (a.as_str(), b.as_str(), 80)
        } else if let (Some(a), Some(b)) = (c.get(5), c.get(6)) {
            (a.as_str(), b.as_str(), 50)
        } else if let (Some(a), Some(b)) = (c.get(8), c.get(9)) {
            (a.as_str(), b.as_str(), 50)
        } else if let (Some(a), Some(b)) = (c.get(12), c.get(13)) {
            (a.as_str(), b.as_str(), 50)
        } else {
            return None;
        };
        let sn = number(sv)?;
        let en = number(ev)?;
        let valid_season = (0..=max_season).contains(&sn)
            || (max_season == 80 && sv.len() == 4 && (1900..=2099).contains(&sn));
        (valid_season && (1..=5000).contains(&en)).then_some((sn, en))
    });
    let mut season = pair_cap.map(|(sn, _)| sn);
    let mut episode = pair_cap.map(|(_, en)| en).or(numbered_ep);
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
                return ((1..=5000).contains(&n) && !(1900..=2099).contains(&n)).then_some(n);
            }
            [1, 5, 7, 9]
                .into_iter()
                .filter_map(|idx| c.get(idx))
                .find_map(|m| number(m.as_str()))
                .filter(|&n| (1..=5000).contains(&n))
        })
    });
    episode = episode.or(extra_episode);
    let has_explicit_ep = had_explicit_ep || episode.is_some();
    let s = EP.replace_all(&s, |c: &regex::Captures| {
        if let Some(m) = c.get(3) {
            if number(m.as_str()).is_some_and(|n| (1900..=2099).contains(&n)) {
                return c[0].to_owned();
            }
        }
        let pre = c.get(4).or_else(|| c.get(8)).map_or("", |m| m.as_str());
        let post = c
            .get(2)
            .or_else(|| c.get(6))
            .or_else(|| c.get(10))
            .map_or("", |m| m.as_str());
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
            .and_then(|c| {
                if let Some(m) = c.get(5) {
                    return number(m.as_str()).filter(|&n| (1900..=2099).contains(&n));
                }
                c.get(2)
                    .or_else(|| c.get(4))
                    .and_then(|m| number(m.as_str()))
                    .filter(|&n| (0..=50).contains(&n))
            })
    });
    let s = SEASON.replace_all(&s, |c: &regex::Captures| {
        let pre = c.get(1).map_or("", |m| m.as_str());
        let post = c.get(3).or_else(|| c.get(6)).map_or("", |m| m.as_str());
        format!("{pre} {post}")
    });
    let s = EMPTY_BRACKETS.replace_all(&s, " ");
    let s = EMPTY_BRACKETS.replace_all(&s, " ");
    let s = if let Some(c) = LEADING_SUBGROUP.captures(s.trim()) {
        let tag = c[1].trim();
        let rest = trim(&c[2]);
        if !tag.bytes().all(|b| b.is_ascii_digit())
            && !rest.is_empty()
            && rest.chars().any(char::is_alphabetic)
        {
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
    let has_cn_or_code_special = s_for_special.contains("加更")
        || s_for_special.contains("纯享")
        || s_for_special.contains("直拍")
        || s_for_special.contains("未播")
        || s_for_special.contains("先导")
        || s_for_special.contains("彩蛋")
        || s_for_special.contains("番外")
        || s_for_special.contains("特别篇")
        || s_for_special.contains("花絮")
        || s_for_special.contains("幕后")
        || SPECIAL_NUM.is_match(&s_for_special)
        || YEAR_ATTACHED_SPECIAL.is_match(&s_for_special)
        || OP_ED_SPECIAL.is_match(&s_for_special)
        || s_for_special
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| matches!(w.to_ascii_lowercase().as_str(), "sp" | "ova" | "oad" | "specials"));
    let special_is_en_word_only = special_hit && !has_cn_or_code_special;
    // 已明确标注正片季集号（如 S01E01 / S08E01）或含连续集号但仅触发英文 Special/特别，绝不强行打入 S00
    let special = if special_hit && !explicit_season_ep {
        let only_title_special = has_explicit_ep && !has_cn_or_code_special;
        (!only_title_special).then(|| trim(&s).replace(['.', '_'], " "))
    } else {
        None
    };
    if special.is_some() && episode.is_none() {
        episode = SPECIAL_NUM
            .captures(&s_for_special)
            .and_then(|c| number(&c[1]))
            .filter(|&n| (1..=999).contains(&n));
    }
    let mut title = s.trim();
    let mut year = None;
    let valid_years: Vec<_> = YEAR
        .captures_iter(title)
        .filter_map(|c| {
            let m = c.get(1)?;
            if title[..m.start()]
                .bytes()
                .next_back()
                .is_some_and(|b| b.is_ascii_digit())
                || title[m.end()..]
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_digit())
            {
                return None;
            }
            let y = number(m.as_str())?;
            if !(1895..=2028).contains(&y) {
                return None;
            }
            // 保护中文片名内嵌「YYYY年+汉字」（如 `致1999年的自己`），并排除年份区间的结束年（如 `1800-1959`、`2013-2021`）
            let rest = &title[m.end()..];
            let before_str = title[..m.start()].trim_end();
            let is_range_end_year = before_str
                .strip_suffix(['-', '~', '～', '–'])
                .map(str::trim_end)
                .is_some_and(|head| {
                    let tail: String = head.chars().rev().take(4).collect();
                    let start_year: String = tail.chars().rev().collect();
                    start_year.len() == 4
                        && start_year.bytes().all(|b| b.is_ascii_digit())
                        && matches!(start_year.parse::<i32>(), Ok(1800..=2028))
                });
            let is_embedded_cn_year = rest.strip_prefix('年').is_some_and(|after_nian| {
                after_nian
                    .chars()
                    .next()
                    .is_some_and(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
            });
            (!is_embedded_cn_year && !is_range_end_year).then_some((m, y))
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
        let group_name = tail.trim().trim_start_matches('-');
        let single_letter_prefix = !has_space_before_dash
            && head
                .rsplit_once(' ')
                .map_or(head, |(_, last)| last)
                .chars()
                .count()
                == 1;
        let single_letter_suffix = !has_space_before_dash && group_name.chars().count() <= 1;
        if !single_letter_prefix
            && !single_letter_suffix
            && ((has_space_before_dash && head.chars().count() >= 2)
                || (head.contains(' ') && head.chars().count() >= 4))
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
    } else if let Some(c) = TITLES.captures(&normalized).filter(|c| !c[1].ends_with(|ch: char| ch.is_ascii_alphabetic())) {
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
        explicit_episode: has_explicit_ep,
        date,
        special,
        special_is_en_word_only,
        tmdb,
        imdb,
        tmdb_conflict,
        imdb_conflict,
        series_hint,
    }
}

pub(super) fn has_chinese(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

pub(crate) fn title_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| match c {
            '愛' => '爱',
            '烏' => '乌',
            '龍' => '龙',
            '國' => '国',
            '戲' => '戏',
            '劇' => '剧',
            '電' => '电',
            '戰' => '战',
            '歸' => '归',
            '夢' => '梦',
            '萬' => '万',
            '與' => '与',
            '為' => '为',
            '點' => '点',
            '時' => '时',
            '間' => '间',
            '門' => '门',
            '開' => '开',
            '關' => '关',
            '來' => '来',
            '還' => '还',
            '對' => '对',
            '會' => '会',
            '說' => '说',
            '話' => '话',
            '語' => '语',
            '書' => '书',
            '畫' => '画',
            '樂' => '乐',
            '車' => '车',
            '馬' => '马',
            '魚' => '鱼',
            '鳥' => '鸟',
            '風' => '风',
            '雲' => '云',
            '飛' => '飞',
            '鳳' => '凤',
            '無' => '无',
            '見' => '见',
            '長' => '长',
            '東' => '东',
            '廣' => '广',
            '漢' => '汉',
            '華' => '华',
            '臺' => '台',
            '灣' => '湾',
            '麗' => '丽',
            '寶' => '宝',
            '實' => '实',
            '師' => '师',
            '當' => '当',
            '錄' => '录',
            '鐵' => '铁',
            '銀' => '银',
            '鏡' => '镜',
            '離' => '离',
            '雙' => '双',
            '雜' => '杂',
            '難' => '难',
            '響' => '响',
            '頭' => '头',
            '題' => '题',
            '類' => '类',
            '體' => '体',
            '齊' => '齐',
            '殺' => '杀',
            '紅' => '红',
            '藍' => '蓝',
            '黃' => '黄',
            '綠' => '绿',
            '這' => '这',
            '個' => '个',
            '們' => '们',
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}
