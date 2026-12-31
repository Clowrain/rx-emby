use crate::{model::ParsedStrmRecord, path::relative_sub_dir};
use std::collections::HashMap;
use xxhash_rust::xxh3::Xxh3;

pub fn record_digest(record: &ParsedStrmRecord) -> u64 {
    fn update_str(hash: &mut Xxh3, value: &str) {
        hash.update(&(value.len() as u64).to_le_bytes());
        hash.update(value.as_bytes());
    }

    let mut hash = Xxh3::new();
    for value in [
        relative_sub_dir(record),
        &record.root_dir,
        &record.raw_folder_name,
        &record.clean_title,
        &record.inferred_media_type,
        &record.inferred_category,
        &record.alist_path,
        &record.file_name,
        &record.container,
        &record.version_tag,
    ] {
        update_str(&mut hash, value);
    }
    for value in [
        &record.en_title,
        &record.imdb_id,
        &record.air_date,
        &record.sub_title,
    ] {
        hash.update(&[u8::from(value.is_some())]);
        if let Some(value) = value {
            update_str(&mut hash, value);
        }
    }
    for value in [record.year, record.tmdb_id] {
        hash.update(&[u8::from(value.is_some())]);
        if let Some(value) = value {
            hash.update(&value.to_le_bytes());
        }
    }
    for value in [
        record.season_number,
        record.episode_number,
        record.priority_score,
    ] {
        hash.update(&value.to_le_bytes());
    }
    hash.update(&record.path_hash.to_le_bytes());
    hash.update(&[
        u8::from(record.is_special),
        u8::from(record.has_noise_prefix),
        u8::from(record.external_id_conflict),
        u8::from(record.needs_dir_classify),
        u8::from(record.episodes_unresolved),
        u8::from(record.is_non_film),
    ]);
    hash.update(&(record.subtitles.len() as u64).to_le_bytes());
    for subtitle in &record.subtitles {
        update_str(&mut hash, subtitle);
    }
    hash.digest()
}

pub fn directory_fingerprint(
    files: &[ParsedStrmRecord],
    reviews: &HashMap<i64, &'static str>,
) -> i64 {
    let mut directory = Xxh3::new();
    directory.update(b"v2");
    for record in files {
        directory.update(&record_digest(record).to_le_bytes());
        if let Some(reason) = reviews.get(&record.path_hash) {
            directory.update(reason.as_bytes());
        }
    }
    // 0 表示目录尚无可用于完整对账的指纹。
    match directory.digest() as i64 {
        0 => 1,
        value => value,
    }
}

/// 目录定性指纹：仅依赖物理目录内的文件集合，不依赖解析结果或数据库排序。
pub fn dir_shape_fingerprint(files: &[ParsedStrmRecord]) -> i64 {
    let mut paths: Vec<_> = files.iter().map(|r| r.path_hash).collect();
    paths.sort_unstable();
    let mut hash = Xxh3::new();
    for path in paths {
        hash.update(&path.to_le_bytes());
    }
    match hash.digest() as i64 {
        0 => 1,
        value => value,
    }
}

/// 归一化标题：全角字母数字转半角、ASCII 转小写，仅保留汉字/假名/韩文/字母数字。
pub fn normalize_catalog_title(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let ch = match ch {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            _ => ch,
        };
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if ('\u{4E00}'..='\u{9FFF}').contains(&ch)
            || ('\u{3040}'..='\u{30FF}').contains(&ch)
            || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
        {
            out.push(ch);
        }
    }
    out
}
