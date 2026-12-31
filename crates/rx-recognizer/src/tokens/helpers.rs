use super::{number, patterns::*};
use std::ops::Range;

pub fn trim(s: &str) -> &str {
    let mut cur = s.trim_matches(|c: char| c.is_whitespace() || "._-|".contains(c));
    const PAIRS: [(char, char); 5] = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('（', '）'),
        ('【', '】'),
    ];
    loop {
        let prev = cur;
        cur = cur.trim_matches(|c: char| c.is_whitespace() || "._-|".contains(c));
        for (open, close) in PAIRS {
            cur = trim_bracket_pair(cur, open, close);
        }
        if cur == prev {
            break;
        }
    }
    cur
}

fn trim_bracket_pair(cur: &str, open: char, close: char) -> &str {
    if cur.starts_with(open) && cur.ends_with(close) {
        let inner = &cur[open.len_utf8()..cur.len() - close.len_utf8()];
        if wraps_entire_str(inner, open, close) {
            return inner;
        }
    }
    if cur.starts_with(close) {
        return &cur[close.len_utf8()..];
    }
    if cur.ends_with(open) {
        return &cur[..cur.len() - open.len_utf8()];
    }
    if cur.starts_with(open) && !cur.contains(close) {
        return &cur[open.len_utf8()..];
    }
    if cur.ends_with(close) && !cur.contains(open) {
        return &cur[..cur.len() - close.len_utf8()];
    }
    cur
}

fn wraps_entire_str(inner: &str, open: char, close: char) -> bool {
    let mut depth = 0i32;
    for ch in inner.chars() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth < 0 {
                return false;
            }
        }
    }
    depth == 0
}

pub fn bare(s: &str) -> Option<i32> {
    let s = trim(s);
    BARE.is_match(s).then(|| s.parse().ok()).flatten()
}

pub fn bare_episode(s: &str) -> Option<i32> {
    if let Some(ep) = bare(s) {
        return Some(ep);
    }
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

pub fn loose(s: &str) -> Option<i32> {
    let cleaned = DATE.replace_all(s, " ");
    let cleaned = SERIES_HINT.replace_all(&cleaned, " ");
    let cleaned = TECH.replace_all(&cleaned, "$1$3 $2$4");
    let cleaned = TECH.replace_all(&cleaned, "$1$3 $2$4");
    let cleaned = YEAR.replace_all(&cleaned, " ");
    let trimmed = trim(&cleaned);
    let trimmed = if let Some(m) = LEADING_MMDD.find(trimmed) {
        let rest = trim(&trimmed[m.end()..]);
        if !rest.is_empty() {
            rest
        } else {
            trimmed
        }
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

pub fn episode_label(s: &str, allow_single: bool) -> Option<(Range<usize>, i32)> {
    EPISODE.captures_iter(s).find_map(|c| {
        let m = c.get(0)?;
        let n = number(&c[1])?;
        ((1..=5000).contains(&n) && (allow_single || n >= 10 || c[1].starts_with('0')))
            .then(|| (m.range(), n))
    })
}

pub(super) fn padded_episode(s: &str) -> Option<(Range<usize>, i32)> {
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
