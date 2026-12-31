use crate::{model::ParsedStrmRecord, mojibake, physical_root_dir};
use once_cell::sync::Lazy;
use percent_encoding::percent_decode;
use std::collections::HashSet;

static VIDEO_EXTS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "mp4", "mkv", "rmvb", "iso", "ts", "flv", "avi", "rm", "mov", "wmv", "webm", "m4v",
    ]
    .into_iter()
    .collect()
});

pub fn video_stem_container(name: &str) -> Option<(&str, String)> {
    if name.is_empty() {
        return None;
    }
    if let Some((stem, ext)) = name.rsplit_once('.') {
        let ext = ext.to_ascii_lowercase();
        if VIDEO_EXTS.contains(ext.as_str()) {
            return Some((stem, ext));
        }
        if ext.len() <= 5 {
            return None;
        }
    }
    Some((name, "mp4".into()))
}

/// 剥离域名与 ?sign= 参数，返回归一化且容错解码后的逻辑路径。
pub fn extract_clean_alist_path(raw_url: &str) -> Option<String> {
    let without_query = raw_url.split('?').next().unwrap_or(raw_url).trim();
    // 直接剥离 scheme://host，避免 Url::parse 把文件名里的 `#` 当作 URL fragment 截断
    let raw_path = if let Some((_, after_scheme)) = without_query.split_once("://") {
        let idx = after_scheme.find('/')?;
        &after_scheme[idx..]
    } else {
        without_query
    };

    let decoded = percent_decode(raw_path.as_bytes()).decode_utf8_lossy();
    let stripped = decoded
        .strip_prefix("/d/")
        .or_else(|| decoded.strip_prefix("/p/"))
        .unwrap_or(&decoded);

    let mut path = String::with_capacity(stripped.len() + 1);
    for segment in stripped.split('/').filter(|s| !s.is_empty()) {
        let repaired = mojibake::repair_segment(segment);
        if matches!(repaired.as_ref(), "." | "..") || repaired.contains('/') {
            return None;
        }
        path.push('/');
        path.push_str(&repaired);
    }
    (!path.is_empty()).then_some(path)
}

/// 容错 URL 解码：合法 %XX 序列按 UTF-8 解码，非法孤立 % 原样保留。
pub fn lossy_url_decode(input: &str) -> String {
    percent_decode(input.as_bytes())
        .decode_utf8_lossy()
        .into_owned()
}

pub fn infer_category_from_segments(segments: &[&str], is_tv: bool) -> String {
    for seg in segments.iter().take(3) {
        if seg.contains("动漫") || seg.contains("动画") || seg.contains("番剧") {
            return "动漫".to_string();
        }
        if seg.contains("纪录") {
            return "纪录片".to_string();
        }
        if seg.contains("综艺") || seg.contains("真人秀") {
            return "综艺".to_string();
        }
        if seg.contains("电影") {
            return "电影".to_string();
        }
        if seg.contains("剧") {
            return "电视剧".to_string();
        }
    }
    if is_tv {
        "电视剧".to_string()
    } else {
        "电影".to_string()
    }
}

pub fn relative_sub_dir(record: &ParsedStrmRecord) -> &str {
    let (parent, _) = record.alist_path.rsplit_once('/').unwrap_or(("", ""));
    let root = physical_root_dir(&record.root_dir).trim_matches('/');
    let relative = parent.trim_start_matches('/');
    if root != record.root_dir
        && (relative == record.root_dir
            || relative
                .strip_prefix(record.root_dir.as_str())
                .is_some_and(|tail| tail.starts_with('/')))
    {
        parent
    } else if root.is_empty() {
        relative
    } else if parent.is_empty() {
        "/"
    } else if relative == root {
        ""
    } else {
        relative
            .strip_prefix(root)
            .and_then(|tail| tail.strip_prefix('/'))
            .unwrap_or(parent)
    }
}
