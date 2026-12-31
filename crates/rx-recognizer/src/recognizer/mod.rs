mod build;
pub mod parse;
pub mod refine;
mod resolve;

pub use refine::reparse_file_for_manual_preview;

use crate::{
    classify, context, filter,
    model::{ParsedStrmRecord, RecognizeDebugResult, RecognizerOptions},
    tokens, words,
};
use once_cell::sync::Lazy;
use regex::Regex;
use rx_core::models::ProviderKind;
use std::collections::HashMap;
use xxhash_rust::xxh3::xxh3_64;

pub(crate) const YEARLESS_TITLE_CONFLICT: &str = "无年份文件的片名与作品目录不一致";
pub(crate) const BARE_EPISODE_NEEDS_CONTEXT: &str = "纯数字文件名缺少季集目录或同级分集上下文";

static LOW_NOISE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:^BD\d{3,6}\b|[\[\]【】★｜|]|1080p|2160p|720p|\b4k\b|remux|bluray|web-dl|合集|全集|国语中字|粤语|韩语中字|字幕组|www\.|\.com|\.cc)",
    )
    .expect("固定置信度检测表达式")
});

pub fn dir_shape_cache_key(physical_dir: &str) -> String {
    let path = physical_dir
        .trim()
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    format!("dir_shape:{:016x}", xxh3_64(path.as_bytes()))
}

pub fn scan_title_year(name: &str) -> (String, Option<i32>) {
    let token = tokens::scan(name);
    (token.title, token.year)
}

pub struct Recognizer {
    pub(crate) filters: filter::Filters,
    pub(crate) words: Vec<words::Word>,
    pub(crate) ignore_left: bool,
    pub(crate) filter_specials: bool,
    pub(crate) default_provider: ProviderKind,
}

impl Recognizer {
    pub fn new(options: &RecognizerOptions) -> Self {
        Self {
            filters: filter::Filters::new(
                &options.path_include_prefixes,
                &options.path_exclude_prefixes,
                &options.filename_exclude_patterns,
            ),
            words: words::compile(&options.custom_recognition_words),
            ignore_left: options.ignore_left_path,
            filter_specials: options.special_mode == "filter",
            default_provider: options.source_provider,
        }
    }

    pub fn words(&self) -> &[words::Word] {
        &self.words
    }

    pub fn parse(
        &self,
        line: &str,
        hits: &mut Vec<String>,
    ) -> Result<ParsedStrmRecord, &'static str> {
        self.parse_with_review(line, hits).map(|(record, _)| record)
    }

    pub fn parse_for_provider(
        &self,
        line: &str,
        provider: ProviderKind,
        hits: &mut Vec<String>,
    ) -> Result<ParsedStrmRecord, &'static str> {
        self.parse_with_review_for_provider(line, provider, hits)
            .map(|(record, _)| record)
    }

    pub fn parse_with_review(
        &self,
        line: &str,
        hits: &mut Vec<String>,
    ) -> Result<(ParsedStrmRecord, Option<&'static str>), &'static str> {
        self.parse_with_review_for_provider(line, self.default_provider, hits)
    }

    pub fn parse_with_review_for_provider(
        &self,
        line: &str,
        provider: ProviderKind,
        hits: &mut Vec<String>,
    ) -> Result<(ParsedStrmRecord, Option<&'static str>), &'static str> {
        parse::parse_line_with_review(self, line, provider, hits)
    }

    pub fn refine(&self, records: &mut [ParsedStrmRecord]) {
        context::refine(records, &self.words, &mut HashMap::new());
    }

    pub fn refine_with_reviews(
        &self,
        records: &mut [ParsedStrmRecord],
        reviews: &mut HashMap<i64, &'static str>,
    ) {
        context::refine(records, &self.words, reviews);
        context::review_siblings(records, reviews);
    }
}

pub fn test_recognize_lines(
    lines: &[String],
    options: &RecognizerOptions,
) -> Vec<RecognizeDebugResult> {
    let recognizer = Recognizer::new(options);
    let mut results = Vec::with_capacity(lines.len());
    let mut records = Vec::new();
    let mut reviews = HashMap::new();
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
            result.parse_reason = result
                .record
                .as_ref()
                .and_then(|r| reviews.get(&r.path_hash).copied());
        }
    }
    results
}

pub fn distinctive_title(title: &str) -> bool {
    let name = tokens::title_key(title);
    if name.is_ascii() {
        return name.len() >= 6 && !name.bytes().all(|b| b.is_ascii_digit());
    }
    name.chars().count() >= 3
}

/// 先判断片名本身能否用于搜索，再由同目录的年份、类型和 ID 证据决定能否直接复用。
pub fn compute_parse_confidence(
    clean_title: &str,
    year: Option<i32>,
    en_title: Option<&str>,
) -> i16 {
    let trimmed = clean_title.trim();
    let chars = trimmed.chars().count();
    if chars == 0 || chars > 36 {
        return 1;
    }
    if classify::is_generic_non_title(trimmed)
        || (year.is_none()
            && !distinctive_title(trimmed)
            && !en_title.is_some_and(distinctive_title))
    {
        return 1;
    }
    if LOW_NOISE_RE.is_match(trimmed) {
        return 1;
    }
    2
}

pub fn preview_episode(
    file_name: &str,
    alist_path: &str,
    count: usize,
) -> (i32, i32, &'static str) {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    let file = tokens::scan_file(stem);
    let season = file.season.or_else(|| {
        alist_path.rsplit('/').skip(1).find_map(|part| {
            tokens::scan(part)
                .season
                .or_else(|| classify::is_special_season_dir(part).then_some(0))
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
