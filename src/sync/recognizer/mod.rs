pub mod audit;
mod context;
mod filter;
pub(crate) mod mojibake;
#[cfg(test)]
mod tests;
mod tokens;
pub(crate) use tokens::{has_explicit_episode_token, title_key};
mod words;

use super::parser::{self, ParsedStrmRecord};
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct RecognizerOptions {
    pub path_include_prefixes: String,
    pub path_exclude_prefixes: String,
    pub filename_exclude_patterns: String,
    pub ignore_left_path: bool,
    pub custom_recognition_words: String,
    pub special_mode: String,
}

impl Default for RecognizerOptions {
    fn default() -> Self {
        Self {
            path_include_prefixes: String::new(),
            path_exclude_prefixes: String::new(),
            filename_exclude_patterns: "sample,trailer,preview,ncop,nced,menu".into(),
            ignore_left_path: false,
            custom_recognition_words: String::new(),
            special_mode: "season0".into(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct RecognizeDebugResult {
    pub line_number: usize,
    pub record: Option<ParsedStrmRecord>,
    pub parse_reason: Option<&'static str>,
    pub excluded_reason: Option<&'static str>,
    pub matched_rules: Vec<String>,
}

pub fn test_recognize_lines(
    lines: &[String],
    options: &RecognizerOptions,
) -> Vec<RecognizeDebugResult> {
    let recognizer = Recognizer::new(options);
    let mut results = Vec::with_capacity(lines.len());
    let mut records = Vec::new();
    let mut reviews = std::collections::HashMap::new();
    for (i, line) in lines.iter().enumerate() {
        let mut matched_rules = Vec::new();
        let excluded_reason = match recognizer.parse_with_review(line, &mut matched_rules) {
            Ok((record, reason)) => {
                if let Some(reason) = reason {
                    reviews.insert(record.path_hash, reason);
                }
                records.push(record);
                None
            }
            Err(reason) => Some(reason),
        };
        results.push(RecognizeDebugResult {
            line_number: i + 1,
            record: None,
            parse_reason: None,
            excluded_reason,
            matched_rules,
        });
    }
    recognizer.refine_with_reviews(&mut records, &mut reviews);
    let mut records = records.into_iter();
    for result in &mut results {
        if result.excluded_reason.is_none() {
            result.record = records.next();
            result.parse_reason = result.record.as_ref().and_then(|r| reviews.get(&r.path_hash).copied());
        }
    }
    results
}

pub(super) fn scan_title_year(name: &str) -> (String, Option<i32>) {
    let token = tokens::scan(name);
    (token.title, token.year)
}

const YEARLESS_TITLE_CONFLICT: &str = "无年份文件的片名与作品目录不一致";
const BARE_EPISODE_NEEDS_CONTEXT: &str = "纯数字文件名缺少季集目录或同级分集上下文";

pub(super) struct Recognizer {
    filters: filter::Filters,
    words: Vec<words::Word>,
    ignore_left: bool,
    filter_specials: bool,
}

impl Recognizer {
    pub(super) fn new(options: &RecognizerOptions) -> Self {
        Self {
            filters: filter::Filters::new(
                &options.path_include_prefixes,
                &options.path_exclude_prefixes,
                &options.filename_exclude_patterns,
            ),
            words: words::compile(&options.custom_recognition_words),
            ignore_left: options.ignore_left_path,
            filter_specials: options.special_mode == "filter",
        }
    }

    pub(super) fn parse(
        &self,
        line: &str,
        hits: &mut Vec<String>,
    ) -> Result<ParsedStrmRecord, &'static str> {
        self.parse_with_review(line, hits).map(|(record, _)| record)
    }

    pub(super) fn parse_with_review(
        &self,
        line: &str,
        hits: &mut Vec<String>,
    ) -> Result<(ParsedStrmRecord, Option<&'static str>), &'static str> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return Err("empty_or_comment");
        }
        let (left, right) = line
            .split_once('#')
            .map_or(("", line), |(l, r)| (l.trim(), r.trim()));
        let right_no_query = right.split('?').next().unwrap_or(right).trim();
        if right_no_query.ends_with('/') {
            return Err("invalid_path");
        }
        if !line.contains('#')
            && !right_no_query.starts_with('/')
            && !right_no_query.contains("://")
            && !right_no_query
                .rsplit_once('.')
                .is_some_and(|(_, ext)| !ext.is_empty() && ext.len() <= 5)
        {
            return Err("invalid_path");
        }
        let alist_path = parser::extract_clean_alist_path(right).ok_or("invalid_path")?;
        let (parent, file_name) = alist_path.rsplit_once('/').ok_or("invalid_path")?;
        let (stem, container) = parser::video_stem_container(file_name).ok_or("non_video")?;
        if let Some(reason) = self.filters.rejects(&alist_path, file_name) {
            return Err(reason);
        }

        let repaired_stem = mojibake::repair_segment(stem);
        let (name, file_offset) = words::apply(&self.words, &repaired_stem, hits);
        let file = tokens::scan(&name);
        let mut root = parent;
        let mut leaf = std::borrow::Cow::Borrowed("");
        let mut folder = tokens::scan("");
        let mut parent_season = None;
        let mut parent_special = None;
        let mut parent_explicit_special = false;
        let mut parent_tmdb = None;
        let mut parent_imdb = None;
        let mut parent_tmdb_conflict = false;
        let mut parent_imdb_conflict = false;
        let mut folder_offset = 0;
        let mut id_root = None;
        let mut range_folder = false;
        let mut remaining_above = "";
        while let Some((above, segment)) = root.rsplit_once('/') {
            let repaired_seg = mojibake::repair_segment(segment);
            let (name, offset) = words::apply(&self.words, &repaired_seg, hits);
            let mut token = tokens::scan(&name);
            let se_subdir_season = tokens::extract_se_season_subdir(&repaired_seg);
            if token.season.is_none() {
                token.season = se_subdir_season;
            }
            parent_season = parent_season.or(token.season);
            parent_tmdb_conflict |= token.tmdb_conflict
                || parent_tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b);
            parent_imdb_conflict |= token.imdb_conflict
                || parent_imdb
                    .as_deref()
                    .zip(token.imdb.as_deref())
                    .is_some_and(|(a, b)| a != b);
            parent_tmdb = parent_tmdb.or(token.tmdb);
            parent_imdb = parent_imdb.or_else(|| token.imdb.clone());
            parent_special = parent_special.or_else(|| token.special.clone());
            parent_explicit_special |= parser::is_special_season_dir(&repaired_seg)
                || tokens::has_special_episode_code(&name);
            if parser::is_pure_tmdb_segment(&repaired_seg)
                || parser::is_pure_imdb_segment(&repaired_seg)
            {
                id_root.get_or_insert(root);
            }
            let is_pure_year_dir = repaired_seg.len() == 4
                && repaired_seg.bytes().all(|b| b.is_ascii_digit())
                && matches!(repaired_seg.parse::<i32>(), Ok(1900..=2099));
            let is_range_collection_subdir = repaired_seg
                .trim()
                .strip_suffix("合集")
                .or_else(|| repaired_seg.trim().strip_suffix("全集"))
                .or_else(|| repaired_seg.trim().strip_suffix('集'))
                .is_some_and(|head| tokens::range(head.trim()));
            let is_range = is_range_collection_subdir || tokens::range(&repaired_seg);
            let is_season_prefixed_subdir = (token.season.is_some()
                && tokens::has_leading_season_prefix(&repaired_seg)
                || se_subdir_season.is_some())
                && above.rsplit_once('/').is_some_and(|(_, up)| {
                    !up.is_empty()
                        && !parser::is_category_bucket_dir(up)
                        && !parser::is_collection_or_category_folder(up)
                });
            range_folder |= is_range || tokens::episode_bundle(&name);
            if token.title.is_empty()
                || is_pure_year_dir
                || is_range
                || is_season_prefixed_subdir
                || parser::is_auxiliary_subdir(&repaired_seg)
                || parser::is_auxiliary_subdir(&token.title)
                || token.special.is_some()
                || parser::is_special_season_dir(&repaired_seg)
            {
                root = above;
                continue;
            }
            if !parser::is_collection_or_category_folder(&repaired_seg) {
                leaf = repaired_seg;
                folder = token;
                folder_offset = offset;
            } else if parser::is_generic_non_title(&file.title) {
                // 文件名为纯语言/结构词（如 `English.avi`、`国语.mp4`）且落于 `合集/全集` 子目录时，继续上溯寻找真实作品目录
                root = above;
                continue;
            }
            remaining_above = above;
            break;
        }
        // 即使已确定首个有效作品目录，也必须继续向上检查剩余父级目录是否存在互斥外部 ID。
        let mut ancestor_tmdb: Option<i32> = None;
        let mut ancestor_imdb: Option<String> = None;
        let mut scan_above = remaining_above;
        while let Some((above, segment)) = scan_above.rsplit_once('/') {
            let repaired_seg = mojibake::repair_segment(segment);
            let (name, _) = words::apply(&self.words, &repaired_seg, &mut Vec::new());
            let token = tokens::scan(&name);
            parent_tmdb_conflict |= token.tmdb_conflict
                || file.tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b)
                || parent_tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b)
                || ancestor_tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b);
            parent_imdb_conflict |= token.imdb_conflict
                || file
                    .imdb
                    .as_deref()
                    .zip(token.imdb.as_deref())
                    .is_some_and(|(a, b)| a != b)
                || parent_imdb
                    .as_deref()
                    .zip(token.imdb.as_deref())
                    .is_some_and(|(a, b)| a != b)
                || ancestor_imdb
                    .as_deref()
                    .zip(token.imdb.as_deref())
                    .is_some_and(|(a, b)| a != b);
            ancestor_tmdb = ancestor_tmdb.or(token.tmdb);
            if ancestor_imdb.is_none() {
                ancestor_imdb = token.imdb;
            }
            scan_above = above;
        }

        let repaired_parent_segs: Vec<_> = parent
            .split('/')
            .filter(|s| !s.is_empty())
            .map(mojibake::repair_segment)
            .collect();
        let repaired_parent_refs: Vec<&str> =
            repaired_parent_segs.iter().map(|segment| segment.as_ref()).collect();
        let raw_category = parser::infer_category_from_segments(&repaired_parent_refs, false);
        let is_movie_category_path = raw_category == "电影"
            && !repaired_parent_segs.iter().any(|s| {
                s.contains("电视剧") || s.contains("剧集") || s.contains("美剧") || s.contains("日剧") || s.contains("韩剧") || s.contains("国产剧")
            });
        let movie_title_special_only = is_movie_category_path
            && !parent_explicit_special
            && parent_season.is_none()
            && file.season.is_none()
            && file.episode.is_none()
            && !folder.series_hint
            && !file.series_hint
            && (file.special_is_en_word_only
                || (!tokens::has_special_episode_code(&name)
                    && !parser::is_generic_non_title(&file.title)
                    && !file.title.trim().is_empty()));
        let is_special = if file.explicit_season_ep || movie_title_special_only {
            false
        } else {
            file.special.is_some()
                || parent_special.is_some()
                || file.season.or(parent_season) == Some(0)
        };
        if is_special && self.filter_specials {
            return Err("special_mode");
        }
        let effective_file_episode = if is_movie_category_path && file.part_only_episode {
            None
        } else {
            file.episode
        };
        let is_tv = is_special
            || effective_file_episode.is_some()
            || file.season.is_some()
            || parent_season.is_some()
            || file.date.is_some()
            || folder.series_hint
            || file.series_hint;
        let names_match = [
            &folder.title,
            folder.english.as_ref().unwrap_or(&folder.title),
        ]
        .iter()
        .any(|left| {
            [&file.title, file.english.as_ref().unwrap_or(&file.title)]
                .iter()
                .any(|right| {
                    !left.is_empty() && tokens::title_key(left) == tokens::title_key(right)
                })
        });
        let file_title_is_pure_year = file.year.is_none()
            && repaired_stem.trim() != file.title
            && file.title.len() == 4
            && file.title.bytes().all(|b| b.is_ascii_digit())
            && matches!(file.title.parse::<i32>(), Ok(1900..=2028))
            && !folder.title.is_empty()
            && folder.title != file.title;
        let file_title_generic = parser::is_generic_non_title(&file.title) || file_title_is_pure_year
            || (!is_tv && !folder.title.is_empty() && file.year.is_none()
                && file.tmdb.is_none() && file.imdb.is_none()
                && !name.bytes().all(|b| b.is_ascii_digit()) && parser::is_bare_or_tech_filename(&name));
        let folder_is_work = !folder.title.is_empty()
            && (names_match || file_title_generic || id_root.is_some() && !leaf.is_empty());
        let (preferred, alternate) = if is_tv
            || folder_is_work && tokens::has_chinese(&folder.title)
            || file_title_generic
        {
            (&folder, &file)
        } else {
            (&file, &folder)
        };
        let selected = if preferred.title.is_empty() {
            alternate
        } else {
            preferred
        };
        let mut clean_title = selected.title.clone();
        let mut en_title = selected.english.clone().or_else(|| {
            (names_match
                || folder_is_work && selected.year.is_some() && selected.year == alternate.year)
                .then(|| alternate.english.clone())
                .flatten()
        });
        // 第 2 季及以后的独立季目录/文件（如 `中国好声音 第12季（2023）`）所带年份为该季播出年，非剧集首播年
        let folder_year = if is_tv && folder.season.is_some_and(|s| s > 1) {
            None
        } else {
            folder.year
        };
        let file_year = if is_tv && file.season.is_some_and(|s| s > 1) {
            None
        } else if file_title_is_pure_year {
            file.title.parse::<i32>().ok()
        } else {
            file.year
        };
        // 集号后的分集标题不是另一部作品，只有独立片名才参与冲突判断。
        let independent_title = !names_match && !file_title_generic
            && !parser::is_generic_non_title(&folder.title)
            && !is_special && file.date.is_none()
            && !parser::is_bare_or_tech_filename(&name);
        let in_series_category_with_year = !is_tv
            && !is_movie_category_path
            && file_year.is_some()
            && file.tmdb.is_none()
            && file.imdb.is_none()
            && matches!(
                raw_category.as_str(),
                "电视剧" | "动漫" | "纪录片" | "综艺"
            );
        let title_conflict = independent_title
            && (is_tv
                || folder.year.is_some()
                || parent_tmdb.is_some()
                || parent_imdb.is_some()
                || in_series_category_with_year)
            && !tokens::title_key(&file.title).starts_with(&tokens::title_key(&folder.title));
        let ambiguous_movie = !is_tv && file_year.is_none() && file.tmdb.is_none() && file.imdb.is_none();
        let file_parent_tmdb_conflict = file.tmdb_conflict
            || parent_tmdb_conflict
            || file.tmdb.zip(parent_tmdb).is_some_and(|(a, b)| a != b);
        let file_parent_imdb_conflict = file.imdb_conflict
            || parent_imdb_conflict
            || file
                .imdb
                .as_ref()
                .zip(parent_imdb.as_ref())
                .is_some_and(|(a, b)| a != b);
        let mut review = if file_parent_tmdb_conflict || file_parent_imdb_conflict {
            Some("目录与文件的外部 ID 冲突")
        } else if file_year.zip(folder_year).is_some_and(|(a, b)| a.abs_diff(b) > 1) {
            Some("目录与文件的发行年份冲突")
        } else if title_conflict {
            Some("目录与文件的片名冲突")
        } else if file.season.zip(parent_season).is_some_and(|(a, b)| a != b) && !is_special {
            Some("目录与文件的季号冲突")
        } else if tokens::episode_bundle(&name) || tokens::range(&name) {
            Some("文件名包含多集或分段范围")
        } else if range_folder && ambiguous_movie {
            Some("合集目录下缺少明确的单集或电影信息")
        } else if independent_title && ambiguous_movie {
            Some(YEARLESS_TITLE_CONFLICT)
        } else if !is_tv
            && !is_movie_category_path
            && tokens::bare_episode(&name).is_some()
            && matches!(
                raw_category.as_str(),
                "电视剧" | "动漫" | "纪录片" | "综艺"
            )
        {
            Some(BARE_EPISODE_NEEDS_CONTEXT)
        } else {
            None
        };
        let year = file_year.or(folder_year);
        let right_tmdb_id = if file_parent_tmdb_conflict {
            None
        } else {
            file.tmdb.or(parent_tmdb)
        };
        let right_imdb_id = if file_parent_imdb_conflict {
            None
        } else {
            file.imdb.as_deref().or(parent_imdb.as_deref())
        };
        let mut left_tmdb_id = None;
        let mut left_imdb_id: Option<String> = None;
        let left = if self.ignore_left {
            String::new()
        } else {
            parser::lossy_url_decode(left)
        };
        // 片名冲突的剧集按文件独立分组，校验索引 ID 时也只能使用该文件的片名。
        if is_tv && title_conflict {
            clean_title = file.title.clone();
            en_title = file.english.clone();
        }
        let mut left_title = None;
        let mut left_seen_tmdb: Option<i32> = None;
        let mut left_seen_imdb: Option<String> = None;
        let mut left_id_conflict = false;
        let mut index_year_conflict = false;
        for (position, segment) in left
            .rsplit('/')
            .filter(|s| !s.is_empty())
            .enumerate()
        {
            let left_name = if position == 0 {
                segment
                    .strip_suffix(".strm")
                    .or_else(|| parser::video_stem_container(segment).map(|(stem, _)| stem))
                    .unwrap_or(segment)
            } else {
                segment
            };
            let repaired_left = mojibake::repair_segment(left_name);
            let token = tokens::scan(&repaired_left);
            // 先独立收集并检测左侧全部路径段及左右之间的外部 ID 互斥冲突，与片名/年份采纳解耦。
            left_id_conflict |= token.tmdb_conflict
                || token.imdb_conflict
                || right_tmdb_id.zip(token.tmdb).is_some_and(|(a, b)| a != b)
                || right_imdb_id.zip(token.imdb.as_deref()).is_some_and(|(a, b)| a != b)
                || left_seen_tmdb.zip(token.tmdb).is_some_and(|(a, b)| a != b)
                || left_seen_imdb
                    .as_deref()
                    .zip(token.imdb.as_deref())
                    .is_some_and(|(a, b)| a != b);
            left_seen_tmdb = left_seen_tmdb.or(token.tmdb);
            if left_seen_imdb.is_none() {
                left_seen_imdb = token.imdb.clone();
            }
            if !token.title.is_empty()
                && !parser::is_collection_or_category_folder(segment)
                && !parser::is_auxiliary_subdir(segment)
                && !parser::is_special_season_dir(segment)
            {
                let names_agree = std::iter::once(clean_title.as_str()).chain(en_title.as_deref())
                    .filter(|name| !parser::is_generic_non_title(name))
                    .any(|name| std::iter::once(token.title.as_str()).chain(token.english.as_deref())
                        .any(|other| tokens::title_key(name) == tokens::title_key(other)));
                if names_agree && (token.tmdb.is_some() || token.imdb.is_some()) {
                    index_year_conflict |= year.zip(token.year).is_some_and(|(a, b)| a.abs_diff(b) > 1);
                    if year.is_none() || token.year.is_some() {
                        left_tmdb_id = left_tmdb_id.or(token.tmdb);
                        left_imdb_id = left_imdb_id.or(token.imdb);
                    }
                }
                if position < 4 && left_title.is_none() && tokens::has_chinese(&token.title) {
                    left_title = Some(token.title);
                }
            }
        }
        let index_conflict = left_id_conflict || index_year_conflict;
        let external_id_conflict =
            file_parent_tmdb_conflict || file_parent_imdb_conflict || left_id_conflict;
        if index_conflict {
            review = Some("索引路径与物理路径的年份或 ID 冲突");
        }
        let resolved_tmdb_id = right_tmdb_id.or(left_tmdb_id.filter(|_| !index_conflict));
        let resolved_imdb_id = right_imdb_id
            .map(str::to_owned)
            .or_else(|| left_imdb_id.filter(|_| !index_conflict));
        let mut id_placeholder_used = false;
        if clean_title.is_empty() {
            if let Some(title) = left_title {
                review.get_or_insert("仅索引路径提供了片名");
                clean_title = title;
                en_title = None;
            } else if !external_id_conflict
                && (resolved_tmdb_id.is_some() || resolved_imdb_id.is_some())
            {
                review.get_or_insert("路径缺少片名，仅包含外部 ID");
                clean_title = if let Some(tid) = resolved_tmdb_id {
                    format!("{{tmdb-{tid}}}")
                } else {
                    resolved_imdb_id.clone().unwrap_or_default()
                };
                en_title = None;
                id_placeholder_used = true;
            } else {
                return Err("unrecognized_title");
            }
        }

        let root_dir = if is_tv && title_conflict {
            context::movie_key(parent.trim_start_matches('/'), &clean_title, file_year)
        } else if let Some(id_root) = id_root.filter(|_| !is_tv || leaf.is_empty()) {
            id_root.trim_start_matches('/').to_owned()
        } else if is_tv && !leaf.is_empty() && folder.season.is_some() {
            let above = root.rsplit_once('/').map_or("", |(above, _)| above);
            let above_leaf = above.rsplit('/').next().unwrap_or("");
            let season_key_year = if !above_leaf.is_empty()
                && tokens::title_key(&tokens::scan(above_leaf).title) == tokens::title_key(&clean_title)
            {
                None
            } else {
                folder_year
            };
            context::movie_key(above.trim_start_matches('/'), &clean_title, season_key_year)
        } else if is_tv || folder_is_work {
            let root = root.trim_start_matches('/');
            if root.is_empty() || leaf.is_empty() {
                context::movie_key(root, &clean_title, year)
            } else {
                root.to_owned()
            }
        } else {
            context::movie_key(parent.trim_start_matches('/'), &clean_title, year)
        };
        let raw_folder_name = if id_placeholder_used {
            clean_title.as_str()
        } else if leaf.is_empty() || (!is_tv && root_dir.contains("::")) {
            repaired_stem.as_ref()
        } else {
            leaf.as_ref()
        };
        let season_number = if is_special {
            0
        } else if is_tv {
            file.season.or(parent_season).unwrap_or(1)
        } else {
            0
        };
        let episode_number = if is_tv {
            file.episode
                .or_else(|| tokens::loose(&name))
                .unwrap_or(1)
                .saturating_add(if file_offset != 0 {
                    file_offset
                } else {
                    folder_offset
                })
                .max(1)
        } else {
            1
        };
        let sub_title = if is_special {
            file.special
                .map(|s| {
                    let rest = s.strip_prefix(&clean_title).map(tokens::trim).unwrap_or(&s);
                    rest.to_owned()
                })
                .filter(|s| !s.is_empty())
                .or(parent_special)
        } else {
            None
        };
        let (version_tag, priority_score) =
            parser::extract_version_tag_and_score(&alist_path, file_name, &clean_title, &container);
        let record = ParsedStrmRecord {
            subtitles: Vec::new(),
            root_dir,
            raw_folder_name: raw_folder_name.to_owned(),
            clean_title,
            en_title,
            year,
            inferred_media_type: if is_tv { "tv" } else { "movie" }.into(),
            inferred_category: parser::infer_category_from_segments(&repaired_parent_refs, is_tv),
            tmdb_id: resolved_tmdb_id,
            imdb_id: resolved_imdb_id,
            air_date: file.date,
            sub_title,
            is_special,
            season_number,
            episode_number,
            path_hash: xxh3_64(alist_path.as_bytes()) as i64,
            file_name: file_name.to_owned(),
            container,
            alist_path,
            version_tag,
            priority_score,
            has_noise_prefix: left.trim_start_matches('/').starts_with("刮削失败/"),
            external_id_conflict,
        };
        Ok((record, review))
    }

    pub(super) fn refine(&self, records: &mut [ParsedStrmRecord]) {
        context::refine(records, &self.words);
    }

    pub(super) fn refine_with_reviews(
        &self,
        records: &mut [ParsedStrmRecord],
        reviews: &mut std::collections::HashMap<i64, &'static str>,
    ) {
        self.refine(records);
        context::review_siblings(records, reviews);
    }
}

#[cfg(test)]
pub(super) fn refine_collection_titles(records: &mut [ParsedStrmRecord]) {
    context::refine_collection_titles(records, &[]);
}

#[cfg(test)]
pub(super) fn parse_default(line: &str) -> Option<ParsedStrmRecord> {
    static DEFAULT: once_cell::sync::Lazy<Recognizer> =
        once_cell::sync::Lazy::new(|| Recognizer::new(&RecognizerOptions::default()));
    DEFAULT.parse(line, &mut Vec::new()).ok()
}

pub(crate) fn distinctive_title(title: &str) -> bool {
    let name = tokens::title_key(title);
    if name.is_ascii() {
        return name.len() >= 6 && !name.bytes().all(|b| b.is_ascii_digit());
    }
    name.chars().count() >= 3
}

/// 先判断片名本身能否用于搜索，再由同目录的年份、类型和 ID 证据决定能否直接复用。
pub fn compute_parse_confidence(clean_title: &str, year: Option<i32>, en_title: Option<&str>) -> i16 {
    static LOW_NOISE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(
            r"(?i)(?:^BD\d{3,6}\b|[\[\]【】★｜|]|1080p|2160p|720p|\b4k\b|remux|bluray|web-dl|合集|全集|国语中字|粤语|韩语中字|字幕组|www\.|\.com|\.cc)",
        )
        .expect("固定置信度检测表达式")
    });
    let trimmed = clean_title.trim();
    let chars = trimmed.chars().count();
    if chars == 0 || chars > 36 {
        return 1;
    }
    if parser::is_generic_non_title(trimmed)
        || (year.is_none() && !distinctive_title(trimmed) && !en_title.is_some_and(distinctive_title))
    {
        return 1;
    }
    if LOW_NOISE.is_match(trimmed) {
        return 1;
    }
    2
}

pub(super) fn preview_episode(
    file_name: &str,
    alist_path: &str,
    count: usize,
) -> (i32, i32, &'static str) {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    let file = tokens::scan(stem);
    let season = file.season.or_else(|| {
        alist_path.rsplit('/').skip(1).find_map(|part| {
            tokens::scan(part)
                .season
                .or_else(|| parser::is_special_season_dir(part).then_some(0))
        })
    });
    if let Some(ep) = file.episode {
        (season.unwrap_or(1), ep, "季集标记")
    } else if let Some(ep) = tokens::loose(stem).filter(|_| count > 1 || season.is_some()) {
        (season.unwrap_or(1), ep, "纯数字集号")
    } else {
        (season.unwrap_or(0), 1, "单片/未识别集号")
    }
}
