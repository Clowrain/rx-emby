use super::{
    helpers::{loose, trim},
    number,
    patterns::*,
};

pub struct ExtractedIds {
    pub tmdb: Option<i32>,
    pub imdb: Option<String>,
    pub tmdb_conflict: bool,
    pub imdb_conflict: bool,
    pub cleaned: String,
}

pub struct SeasonEpisodeExtract {
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub part_only_episode: bool,
    pub explicit_season_ep: bool,
    pub explicit_episode: bool,
    pub cleaned: String,
}

pub(super) fn extract_ids(s: &str) -> ExtractedIds {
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

    let cleaned = TMDB.replace_all(s, " ");
    let cleaned = IMDB.replace_all(&cleaned, " ").into_owned();
    ExtractedIds {
        tmdb,
        imdb,
        tmdb_conflict,
        imdb_conflict,
        cleaned,
    }
}

pub(super) fn extract_date_and_strip_noise(s: &str) -> (Option<String>, bool, Option<i32>, String) {
    let date = DATE.captures_iter(s).find_map(|c| {
        let m = c.get(2).or_else(|| c.get(4))?;
        let d = c.get(3).or_else(|| c.get(5))?;
        chrono::NaiveDate::from_ymd_opt(
            c[1].parse().ok()?,
            m.as_str().parse().ok()?,
            d.as_str().parse().ok()?,
        )
        .map(|date| date.to_string())
    });
    let s = DATE.replace_all(s, " ");
    let s = PIPE_INDEX_PREFIX.replace(&s, "").into_owned();
    let s = strip_promo_and_pipe(s);
    let series_hint = SERIES_HINT.is_match(&s);
    let s = strip_brackets_and_bundles(&s);

    let mut numbered_ep = None;
    let s = NUMBERED_EP
        .replace_all(&s, |c: &regex::Captures| {
            let start = c.get(0).map_or(0, |m| m.start());
            if s[..start].ends_with('至') {
                return c[0].to_owned();
            }
            numbered_ep = numbered_ep.or_else(|| number(&c[1]).filter(|n| (1..=5000).contains(n)));
            " ".to_owned()
        })
        .into_owned();
    let s = SERIES_HINT.replace_all(&s, " ");
    let s = TECH.replace_all(&s, "$1$3 $2$4");
    let s = TECH.replace_all(&s, "$1$3 $2$4").into_owned();
    (date, series_hint, numbered_ep, s)
}

fn strip_promo_and_pipe(mut s: String) -> String {
    if let Some(m) = PROMO_TAIL.find(&s) {
        if !trim(&s[..m.start()]).is_empty() {
            s = s[..m.start()].to_owned();
        }
    }
    if let Some(m) = PIPE_TAIL.find(&s) {
        let head = trim(&s[..m.start()]);
        if head.chars().count() >= 2 {
            s = head.to_owned();
        }
    }
    s
}

fn strip_brackets_and_bundles(s: &str) -> String {
    let s = BRACKET_NOISE.replace_all(s, |c: &regex::Captures| {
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
    BUNDLE_PLUS_EXTRA.replace_all(&s, " ").into_owned()
}

pub(super) fn extract_season_episode(
    s: &str,
    numbered_ep: Option<i32>,
    extra_episode: Option<i32>,
) -> SeasonEpisodeExtract {
    let pair_cap = capture_pair(s);
    let mut season = pair_cap.map(|(sn, _)| sn);
    let mut episode = pair_cap.map(|(_, en)| en).or(numbered_ep);
    let explicit_season_ep = season.is_some_and(|sn| sn > 0) && episode.is_some();
    let s = replace_pair(s);

    let had_explicit_ep = episode.is_some();
    episode = episode.or_else(|| capture_ep(&s)).or(extra_episode);
    let explicit_episode = had_explicit_ep || episode.is_some();
    let s = replace_ep(&s);

    let (part_only_episode, s) = extract_disc_and_part(&s, &mut episode);
    season = season.or_else(|| capture_season(&s));
    let s = replace_season(&s);
    let s = strip_empty_and_subgroup(&s);

    SeasonEpisodeExtract {
        season,
        episode,
        part_only_episode,
        explicit_season_ep,
        explicit_episode,
        cleaned: s,
    }
}

fn capture_pair(s: &str) -> Option<(i32, i32)> {
    PAIR.captures(s).and_then(|c| {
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
    })
}

fn replace_pair(s: &str) -> String {
    PAIR.replace_all(s, |c: &regex::Captures| {
        let pre = c.get(1).or_else(|| c.get(11)).map_or("", |m| m.as_str());
        let post = c
            .get(4)
            .or_else(|| c.get(7))
            .or_else(|| c.get(10))
            .or_else(|| c.get(14))
            .map_or("", |m| m.as_str());
        format!("{pre} {post}")
    })
    .into_owned()
}

fn capture_ep(s: &str) -> Option<i32> {
    EP.captures_iter(s).find_map(|c| {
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
}

fn replace_ep(s: &str) -> String {
    EP.replace_all(s, |c: &regex::Captures| {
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
    })
    .into_owned()
}

fn extract_disc_and_part(s: &str, episode: &mut Option<i32>) -> (bool, String) {
    let mut part_only = false;
    if episode.is_none() {
        if let Some(ep) = DISC_PART_EP
            .captures(s)
            .and_then(|c| number(&c[1]))
            .filter(|&n| (1..=99).contains(&n))
        {
            *episode = Some(ep);
            part_only = true;
        }
    }
    let s = DISC_PART_EP.replace_all(s, " ");
    if episode.is_none() {
        if let Some(part_ep) = PART
            .captures(&s)
            .and_then(|c| c.get(1).or_else(|| c.get(2)))
            .map(|m| if m.as_str() == "上" { 1 } else { 2 })
        {
            if let Some(real_ep) = loose(&s) {
                *episode = Some(real_ep);
            } else {
                *episode = Some(part_ep);
                part_only = true;
            }
        }
    }
    (part_only, PART.replace_all(&s, " ").into_owned())
}

fn capture_season(s: &str) -> Option<i32> {
    SEASON.captures(s).and_then(|c| {
        if let Some(m) = c.get(5) {
            return number(m.as_str()).filter(|&n| (1900..=2099).contains(&n));
        }
        c.get(2)
            .or_else(|| c.get(4))
            .and_then(|m| number(m.as_str()))
            .filter(|&n| (0..=50).contains(&n))
    })
}

fn replace_season(s: &str) -> String {
    SEASON
        .replace_all(s, |c: &regex::Captures| {
            let pre = c.get(1).map_or("", |m| m.as_str());
            let post = c.get(3).or_else(|| c.get(6)).map_or("", |m| m.as_str());
            format!("{pre} {post}")
        })
        .into_owned()
}

fn strip_empty_and_subgroup(s: &str) -> String {
    let s = EMPTY_BRACKETS.replace_all(s, " ");
    let s = EMPTY_BRACKETS.replace_all(&s, " ");
    if let Some(c) = LEADING_SUBGROUP.captures(s.trim()) {
        let tag = c[1].trim();
        let rest = trim(&c[2]);
        if !tag.bytes().all(|b| b.is_ascii_digit())
            && !rest.is_empty()
            && rest.chars().any(char::is_alphabetic)
        {
            return c[2].to_owned();
        }
    }
    s.into_owned()
}
