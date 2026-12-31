use crate::classify::{extract_season_from_dir, TMDB_ID_RE};
use std::collections::HashMap;

/// 多维版本标签提取与权重评分（分辨率 + 介质 + 帧率 + 动态范围 + 音轨 + 语言 + 压制组）。
pub fn extract_version_tag_and_score(
    alist_path: &str,
    file_name: &str,
    clean_title: &str,
    container: &str,
) -> (String, i32) {
    let upper_file = file_name.to_uppercase();
    let parent_dir = alist_path.rsplit('/').nth(1).unwrap_or("").to_uppercase();
    let combined_upper = format!("{parent_dir} {upper_file}");

    let mut tags = Vec::new();
    let mut score = 0;

    score += score_resolution(&combined_upper, &mut tags);
    score += score_source_and_fps(&combined_upper, file_name, &mut tags);
    score += score_hdr_and_audio(&combined_upper, &upper_file, &mut tags);
    score += score_lang_and_group(alist_path, file_name, &mut tags);

    if !tags.is_empty() {
        return (tags.join(" · "), score);
    }
    if let Some(diff) = fallback_parent_diff(alist_path, clean_title) {
        return (diff, 10);
    }
    let origin = extract_origin_label(alist_path);
    (format!("{origin} · {}", container.to_uppercase()), 0)
}

fn has_4k_token(combined_upper: &str) -> bool {
    let bytes = combined_upper.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'4' && bytes[i + 1] == b'K' {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_ok = i + 2 >= bytes.len() || !bytes[i + 2].is_ascii_alphabetic();
            if prev_ok && next_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn score_resolution(combined_upper: &str, tags: &mut Vec<String>) -> i32 {
    let has_uhd = combined_upper.contains("UHD") || combined_upper.contains("ULTRAHD");
    if combined_upper.contains("2160P") || has_4k_token(combined_upper) || has_uhd {
        tags.push("4K".to_string());
        400
    } else if combined_upper.contains("1080P") {
        tags.push("1080p".to_string());
        200
    } else if combined_upper.contains("720P") {
        tags.push("720p".to_string());
        100
    } else {
        0
    }
}

fn score_source_and_fps(combined_upper: &str, file_name: &str, tags: &mut Vec<String>) -> i32 {
    let mut score = 0;
    if combined_upper.contains("REMUX") {
        tags.push("REMUX".to_string());
        score += 80;
    } else if combined_upper.contains("BLURAY")
        || combined_upper.contains("BLU-RAY")
        || file_name.contains("原盘")
    {
        tags.push("BluRay".to_string());
        score += 50;
    } else if combined_upper.contains("WEB-DL") || combined_upper.contains("WEBDL") {
        tags.push("WEB-DL".to_string());
        score += 30;
    }

    if combined_upper.contains("120FPS") || combined_upper.contains("120帧") {
        tags.push("120FPS".to_string());
        score += 35;
    } else if combined_upper.contains("60FPS") || combined_upper.contains("60帧") {
        tags.push("60FPS".to_string());
        score += 25;
    }
    score
}

fn score_hdr_and_audio(combined_upper: &str, upper_file: &str, tags: &mut Vec<String>) -> i32 {
    let mut score = 0;
    if upper_file.contains(".DV.")
        || upper_file.contains("DOVI")
        || combined_upper.contains("杜比视界")
        || upper_file.contains("DOLBY.VISION")
    {
        tags.push("杜比视界".to_string());
        score += 40;
    } else if combined_upper.contains("HDR10+") {
        tags.push("HDR10+".to_string());
        score += 25;
    } else if combined_upper.contains("HDR") {
        tags.push("HDR".to_string());
        score += 20;
    } else if combined_upper.contains("SDR") {
        tags.push("SDR".to_string());
        score += 5;
    }

    if combined_upper.contains("IMAX") {
        tags.push("IMAX".to_string());
        score += 25;
    }

    if combined_upper.contains("ATMOS") || combined_upper.contains("全景声") {
        tags.push("Atmos".to_string());
        score += 20;
    } else if combined_upper.contains("TRUEHD") {
        tags.push("TrueHD".to_string());
        score += 18;
    } else if combined_upper.contains("DTS-HD") || combined_upper.contains("DTSHD") {
        tags.push("DTS-HD".to_string());
        score += 16;
    } else if combined_upper.contains("FLAC") {
        tags.push("FLAC".to_string());
        score += 15;
    } else if upper_file.contains("DDP5.1") || upper_file.contains("DDP.5.1") {
        tags.push("DDP5.1".to_string());
        score += 10;
    } else if upper_file.contains("DDP") || upper_file.contains("EAC3") {
        tags.push("DDP".to_string());
        score += 8;
    }
    score
}

fn score_lang_and_group(alist_path: &str, file_name: &str, tags: &mut Vec<String>) -> i32 {
    let mut score = 0;
    if file_name.contains("国粤") || alist_path.contains("国粤") {
        tags.push("国粤双语".to_string());
        score += 15;
    } else if file_name.contains("国语") || file_name.contains("台配") {
        tags.push("国语".to_string());
        score += 10;
    } else if file_name.contains("粤语") {
        tags.push("粤语".to_string());
        score += 10;
    }

    if file_name.contains("泰语中字") {
        tags.push("泰语中字".to_string());
    } else if file_name.contains("特效字幕") {
        tags.push("特效字幕".to_string());
    } else if file_name.contains("中字") {
        tags.push("中字".to_string());
    }

    if let Some((stem, _)) = file_name.rsplit_once('.') {
        if let Some((_, group)) = stem.rsplit_once('-') {
            let g = group.trim();
            if (3..=14).contains(&g.len())
                && g.chars().all(|c| c.is_ascii_alphanumeric())
                && !g.eq_ignore_ascii_case("HIFI")
                && !g.eq_ignore_ascii_case("DL")
                && !g.eq_ignore_ascii_case("HD")
            {
                tags.push(g.to_string());
            }
        }
    }
    score
}

fn fallback_parent_diff(alist_path: &str, clean_title: &str) -> Option<String> {
    let dirs: Vec<&str> = alist_path.split('/').filter(|s| !s.is_empty()).collect();
    if dirs.len() < 2 || clean_title.is_empty() {
        return None;
    }
    for parent in dirs.iter().rev().skip(1).take(2) {
        if extract_season_from_dir(parent).is_some() {
            continue;
        }
        let parent_no_id = TMDB_ID_RE.replace_all(parent, "");
        let diff = parent_no_id.replace(clean_title, "").trim().to_string();
        if diff.is_empty() || diff == parent_no_id.as_ref() || diff.chars().count() > 24 {
            continue;
        }
        let cleaned = diff
            .trim_matches(|c: char| {
                matches!(
                    c,
                    '(' | ')'
                        | '['
                        | ']'
                        | '【'
                        | '】'
                        | '（'
                        | '）'
                        | '《'
                        | '》'
                        | '-'
                        | '_'
                        | '.'
                        | '·'
                        | '|'
                ) || c.is_whitespace()
            })
            .to_string();
        let is_single_ascii = cleaned.len() == 1 && cleaned.is_ascii();
        let has_unbalanced =
            cleaned.contains(['(', ')', '{', '}', '[', ']', '【', '】', '（', '）']);
        if !cleaned.is_empty()
            && !is_single_ascii
            && !has_unbalanced
            && cleaned.chars().any(char::is_alphanumeric)
            && cleaned.parse::<i32>().is_err()
            && extract_season_from_dir(&cleaned).is_none()
        {
            return Some(cleaned);
        }
    }
    None
}

/// 从逻辑路径提取简短来源特征标签。
pub fn extract_origin_label(alist_path: &str) -> String {
    let dirs: Vec<&str> = alist_path.split('/').filter(|s| !s.is_empty()).collect();
    let first = dirs.first().copied().unwrap_or("默认源");
    let second = dirs.get(1).copied().unwrap_or("");
    if first.contains("每日更新") {
        if second.contains("115") || alist_path.contains("115") {
            "每日更新·115".to_string()
        } else if second.contains("夸克") || alist_path.contains("夸克") {
            "每日更新·夸克".to_string()
        } else {
            "每日更新".to_string()
        }
    } else if first.contains("115") {
        "115分享".to_string()
    } else if first.contains("阿里") {
        "阿里云盘".to_string()
    } else if first.contains("夸克") {
        "夸克网盘".to_string()
    } else {
        first
            .trim_start_matches(|c: char| {
                !c.is_alphanumeric() && !('\u{4e00}'..='\u{9fa5}').contains(&c)
            })
            .to_string()
    }
}

/// 同集多版本重名自动消歧。
pub fn disambiguate_version_tags(items: &mut [(String, i32, String, String)]) {
    for (tag, score, alist_path, container) in items.iter_mut() {
        let file_name = alist_path.rsplit('/').next().unwrap_or("");
        let (new_tag, new_score) =
            extract_version_tag_and_score(alist_path, file_name, "", container);
        if !new_tag.is_empty() {
            *tag = new_tag;
            *score = new_score;
        }
    }

    let mut counts: HashMap<String, usize> = HashMap::new();
    for (tag, _, _, _) in items.iter() {
        *counts.entry(tag.clone()).or_insert(0) += 1;
    }

    let mut final_counts: HashMap<String, usize> = HashMap::new();
    for (tag, _, alist_path, _) in items.iter_mut() {
        if counts.get(tag).copied().unwrap_or(0) > 1 {
            let origin = extract_origin_label(alist_path);
            *tag = format!("{tag} [{origin}]");
        }
        *final_counts.entry(tag.clone()).or_insert(0) += 1;
    }

    let mut seq_tracker: HashMap<String, usize> = HashMap::new();
    for (tag, _, _, _) in items.iter_mut() {
        if final_counts.get(tag).copied().unwrap_or(0) > 1 {
            let idx = seq_tracker.entry(tag.clone()).or_insert(0);
            *idx += 1;
            *tag = format!("{tag} #{idx}");
        }
    }
}
