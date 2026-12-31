pub mod classify;
pub mod context;
pub mod filter;
pub mod model;
pub mod mojibake;
pub mod path;
pub mod recognizer;
pub mod scanner;
pub mod scoring;
pub mod sync;
pub mod tokens;
pub mod words;

pub use classify::{
    extract_title_and_year_from_filename, is_generic_non_title, is_pure_imdb_segment,
    is_pure_tmdb_root_dir, is_pure_tmdb_segment, resolve_pure_tmdb_folder_title_year,
};
pub use model::{
    ManualReparseSuggestion, ParsedStrmRecord, RecognizeDebugResult, RecognizerOptions,
};
pub use mojibake::repair_if_mojibake;
pub use path::{extract_clean_alist_path, lossy_url_decode};
pub use recognizer::{
    compute_parse_confidence, dir_shape_cache_key, reparse_file_for_manual_preview,
    test_recognize_lines, Recognizer,
};
pub use scanner::SubtitleIndex;
pub use scoring::{
    disambiguate_version_tags, extract_origin_label, extract_version_tag_and_score,
};
pub use sync::{
    deduplicate_records, dir_shape_fingerprint, ProviderSourceRef, ProviderSyncStore,
    SyncDiffStats, SyncOptions, SyncPipeline,
};
pub use tokens::{has_explicit_episode_token, title_key};

use xxhash_rust::xxh3::xxh3_64;

pub const FLAG_IS_SPECIAL: i16 = 1;
pub const FLAG_MANUAL_OVERRIDE: i16 = 2;

pub fn encode_version_flags(version_tag: &str) -> i32 {
    const TAGS: [&str; 25] = [
        "4K",
        "1080p",
        "720p",
        "REMUX",
        "BluRay",
        "WEB-DL",
        "120FPS",
        "60FPS",
        "杜比视界",
        "HDR10+",
        "HDR",
        "SDR",
        "IMAX",
        "Atmos",
        "TrueHD",
        "DTS-HD",
        "FLAC",
        "DDP5.1",
        "DDP",
        "国粤双语",
        "国语",
        "粤语",
        "泰语中字",
        "特效字幕",
        "中字",
    ];
    version_tag.split('·').fold(0, |flags, tag| {
        match TAGS.iter().position(|&known| known == tag.trim()) {
            Some(bit) => flags | (1 << bit),
            None => flags,
        }
    })
}

pub fn compute_dir_key(root_dir: &str) -> i64 {
    xxh3_64(root_dir.as_bytes()) as i64
}

pub fn compute_path_hash(alist_path: &str) -> i64 {
    xxh3_64(alist_path.as_bytes()) as i64
}

pub fn physical_root_dir(root_dir: &str) -> &str {
    root_dir.rsplit_once("::").map_or(root_dir, |(path, _)| path)
}

pub fn compose_alist_path(root_dir: &str, sub_dir: &str, file_name: &str) -> String {
    let root = physical_root_dir(root_dir);
    let mut path = String::with_capacity(root.len() + sub_dir.len() + file_name.len() + 3);
    // 带前导斜杠的 sub_dir 保存无法由逻辑根目录推导的物理父目录。
    let base = if sub_dir.starts_with('/') { "" } else { root };
    for segment in [base, sub_dir, file_name]
        .into_iter()
        .flat_map(|part| part.split('/'))
        .filter(|part| !part.is_empty())
    {
        path.push('/');
        path.push_str(segment);
    }
    path
}
