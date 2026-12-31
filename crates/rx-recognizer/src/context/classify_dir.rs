use super::file_info::{episode_number, FileInfo};
use crate::tokens;
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};

static DIGITS_RE: Lazy<Regex> = Lazy::new(|| Regex::new("[0-9]+").expect("valid digits re"));
static SEE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([1-9])([0-9]{2})(?:$|[^0-9])").expect("valid see re"));

pub fn classify(files: &mut [FileInfo], structural: bool) -> &'static str {
    let n = files.len();
    if n == 1 {
        return classify_single(&files[0], structural);
    }
    let years: HashSet<_> = files.iter().filter_map(|f| f.year).collect();
    if apply_short_dates(files) {
        return "tv_folder";
    }
    if n >= 4 && apply_letter_or_half_pattern(files, years.len()) {
        return "tv_folder";
    }
    if is_tv_folder(files, structural, years.len()) {
        return "tv_folder";
    }
    if is_movie_bucket(files, years.len()) {
        "movie_bucket"
    } else {
        "pending_classify"
    }
}

fn classify_single(f: &FileInfo, structural: bool) -> &'static str {
    if structural || f.token.date.is_some() {
        "tv_folder"
    } else if f.year.is_some() && !f.explicit() && f.token.season.is_none() {
        "single_movie"
    } else {
        "single"
    }
}

fn apply_short_dates(files: &mut [FileInfo]) -> bool {
    let n = files.len();
    let dates: HashSet<_> = files.iter().filter_map(|f| f.short_date.as_ref()).collect();
    if dates.len() < 3 || files.iter().filter(|f| f.short_date.is_some()).count() * 10 < n * 7 {
        return false;
    }
    for f in files {
        if let Some(date) = f.short_date.take() {
            f.token.date.get_or_insert(date);
            f.year = None;
        }
    }
    true
}

fn apply_letter_or_half_pattern(files: &mut [FileInfo], year_count: usize) -> bool {
    let n = files.len();
    let letters: HashSet<_> = files.iter().filter_map(|f| f.letter.map(|p| p.0)).collect();
    let contiguous_letters = letters
        .iter()
        .max()
        .zip(letters.iter().min())
        .is_some_and(|(&hi, &lo)| hi - lo + 1 == letters.len() as i32);
    if year_count <= 1
        && files.iter().filter(|f| f.letter.is_some()).count() * 10 >= n * 7
        && letters.len() >= 2
        && contiguous_letters
    {
        for f in files {
            if let Some((season, ep)) = f.letter {
                f.season = Some(season);
                f.number = Some(ep);
            }
        }
        return true;
    }
    if files.iter().all(|f| f.half.is_some())
        && files.iter().any(|f| f.stem.contains('上'))
        && files.iter().any(|f| f.stem.contains('下'))
    {
        for f in files {
            f.number = f.half;
        }
        return true;
    }
    false
}

fn is_tv_folder(files: &mut [FileInfo], structural: bool, year_count: usize) -> bool {
    let n = files.len();
    let explicit = files
        .iter()
        .filter(|f| {
            f.explicit()
                || f.token.season.is_some()
                || tokens::episode_label(&f.stem, true).is_some()
        })
        .count();
    let bare_count = files.iter().filter(|f| f.number.is_some()).count();
    let bare_distinct = files
        .iter()
        .filter_map(|f| f.number)
        .collect::<HashSet<_>>()
        .len();
    structural
        || (explicit >= 2 && explicit * 2 >= n)
        || files.iter().any(|f| f.token.date.is_some())
        || (bare_count * 2 >= n && bare_distinct >= 2)
        || (year_count <= 1 && infer_sequence(files))
}

fn is_movie_bucket(files: &[FileInfo], year_count: usize) -> bool {
    let n = files.len();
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

    (year_count >= 3 && distinct * 100 >= n * 65 && !shared)
        || (n <= 3 && year_count >= 2 && distinct >= 2)
        || (n <= 4 && distinct == 1 && files.iter().all(|f| !f.token.title.is_empty()))
        || (n >= 4 && dated * 10 >= n * 7 && distinct * 4 >= n * 3 && !shared)
}

/// 每次只替换一个数字槽，其他数字必须相同，避免把多处差异当作连续集号。
pub fn infer_sequence(files: &mut [FileInfo]) -> bool {
    let mut slots = HashMap::<(&str, &str), Vec<(usize, i32, bool)>>::new();
    for (i, f) in files.iter().enumerate() {
        if f.token.part_only_episode {
            continue;
        }
        let stem = f.sequence_stem();
        for m in DIGITS_RE.find_iter(stem) {
            if let Some(n) = episode_number(m.as_str()) {
                slots
                    .entry((&stem[..m.start()], &stem[m.end()..]))
                    .or_default()
                    .push((i, n, m.as_str().starts_with('0')));
            }
        }
    }
    collect_prefixed_subtitle_sequence(files, &mut slots);

    let mut sequences = slots
        .into_values()
        .filter(|group| is_valid_sequence(group, files.len()));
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

type SequenceSlots<'a> = HashMap<(&'a str, &'a str), Vec<(usize, i32, bool)>>;

fn collect_prefixed_subtitle_sequence<'a>(files: &'a [FileInfo], slots: &mut SequenceSlots<'a>) {
    let prefix = files[0]
        .sequence_stem()
        .split_once(|c: char| c.is_ascii_digit())
        .map_or("", |(head, _)| head);
    if prefix.is_empty() || !files.iter().all(|f| f.sequence_stem().starts_with(prefix)) {
        return;
    }
    let mut group = Vec::new();
    let mut subtitles = HashSet::new();
    for (i, f) in files.iter().enumerate() {
        let tail = &f.sequence_stem()[prefix.len()..];
        let mut nums = DIGITS_RE
            .find_iter(tail)
            .filter_map(|m| Some((m, episode_number(m.as_str())?)));
        let Some((m, n)) = nums.next() else {
            break;
        };
        let subtitle = &tail[m.end()..];
        let split_subtitle = ["(上)", "(下)", "（上）", "（下）"].iter().any(|suffix| {
            subtitle
                .strip_suffix(*suffix)
                .is_some_and(|s| s.chars().any(char::is_alphabetic))
        });
        if m.start() != 0 || nums.next().is_some() || (f.token.part_only_episode && !split_subtitle)
        {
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

fn is_valid_sequence(group: &[(usize, i32, bool)], total_files: usize) -> bool {
    if group.len() < 2 || group.len() * 2 < total_files {
        return false;
    }
    let numbers: HashSet<_> = group.iter().map(|&(_, n, _)| n).collect();
    let padded_enough =
        numbers.len() >= 10 || group.iter().filter(|x| x.2).count() * 10 >= group.len() * 3;
    let contiguous = numbers
        .iter()
        .max()
        .zip(numbers.iter().min())
        .is_some_and(|(&hi, &lo)| hi - lo + 1 == numbers.len() as i32);
    numbers.len() >= 2 && padded_enough && contiguous
}

pub fn infer_see(files: &mut [FileInfo]) {
    let mut seasons = HashSet::new();
    let mut numbers = Vec::new();
    for (i, file) in files.iter().enumerate() {
        if file.explicit() {
            continue;
        }
        if let Some(c) = SEE_RE.captures(&file.stem) {
            let sn = i32::from(c[1].as_bytes()[0] - b'0');
            let Ok(ep) = c[2].parse::<i32>() else {
                return;
            };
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
