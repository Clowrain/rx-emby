use super::{
    helpers::{bare, trim},
    number,
    patterns::*,
};

pub(super) struct SpecialExtract {
    pub special: Option<String>,
    pub special_is_en_word_only: bool,
    pub special_episode: Option<i32>,
}

pub(super) fn extract_special(
    s: &str,
    explicit_season_ep: bool,
    has_explicit_ep: bool,
    has_episode: bool,
) -> SpecialExtract {
    let s_for_special = DISC_EXTRA_DESC.replace_all(s, " ");
    let special_hit = SPECIAL.is_match(&s_for_special)
        || (!has_explicit_ep && OP_ED_SPECIAL.is_match(&s_for_special));
    let has_cn_or_code = has_cn_or_code_special(&s_for_special);
    let special_is_en_word_only = special_hit && !has_cn_or_code;

    let special = if special_hit && !explicit_season_ep {
        let only_title_special = has_explicit_ep && !has_cn_or_code;
        (!only_title_special).then(|| trim(s).replace(['.', '_'], " "))
    } else {
        None
    };

    let special_episode = if special.is_some() && !has_episode {
        SPECIAL_NUM
            .captures(&s_for_special)
            .and_then(|c| number(&c[1]))
            .filter(|&n| (1..=999).contains(&n))
    } else {
        None
    };

    SpecialExtract {
        special,
        special_is_en_word_only,
        special_episode,
    }
}

fn has_cn_or_code_special(s: &str) -> bool {
    const CN_SPECIALS: [&str; 10] = [
        "加更",
        "纯享",
        "直拍",
        "未播",
        "先导",
        "彩蛋",
        "番外",
        "特别篇",
        "花絮",
        "幕后",
    ];
    CN_SPECIALS.iter().any(|kw| s.contains(kw))
        || SPECIAL_NUM.is_match(s)
        || YEAR_ATTACHED_SPECIAL.is_match(s)
        || OP_ED_SPECIAL.is_match(s)
        || s.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| {
            matches!(
                w.to_ascii_lowercase().as_str(),
                "sp" | "ova" | "oad" | "specials"
            )
        })
}

pub(super) fn extract_year_and_title(s: &str) -> (String, Option<String>, Option<i32>) {
    let mut title = s.trim();
    let mut year = None;

    let valid_years: Vec<_> = YEAR
        .captures_iter(title)
        .filter_map(|c| valid_year_match(title, c.get(1)?))
        .collect();

    if let Some(&(m, y)) = valid_years.last() {
        let before_raw = title[..m.start()]
            .trim_end_matches(|c: char| c.is_whitespace() || "[({（【".contains(c));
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

    let (clean, english) = split_bilingual_title(title);
    (clean, english, year)
}

fn valid_year_match<'a>(title: &str, m: regex::Match<'a>) -> Option<(regex::Match<'a>, i32)> {
    let prev_digit = title[..m.start()]
        .bytes()
        .next_back()
        .is_some_and(|b| b.is_ascii_digit());
    let next_digit = title[m.end()..]
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_digit());
    if prev_digit || next_digit {
        return None;
    }
    let y = number(m.as_str())?;
    if !(1895..=2028).contains(&y) {
        return None;
    }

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
}

fn split_bilingual_title(title: &str) -> (String, Option<String>) {
    let bracket_split = CJK_BRACKET_EN
        .captures(title)
        .map(|c| (trim(&c[1]).to_owned(), trim(&c[2]).to_owned()));
    let normalized = trim(title).replace(['.', '_'], " ");
    let normalized = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized = strip_release_group(normalized);
    let normalized = LANG_VERSION_TAIL.replace(&normalized, "").trim().to_owned();

    let (clean, english) = if let Some((cn, en)) = bracket_split {
        (cn, Some(en))
    } else if let Some(c) = TITLES
        .captures(&normalized)
        .filter(|c| !c[1].ends_with(|ch: char| ch.is_ascii_alphabetic()))
    {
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

    let clean = if bare(&clean).is_some() || !clean.chars().any(char::is_alphanumeric) {
        String::new()
    } else {
        clean
    };
    (clean, english)
}

fn strip_release_group(normalized: String) -> String {
    let Some(m) = RELEASE_GROUP_TAIL.find(&normalized) else {
        return normalized;
    };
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
}
