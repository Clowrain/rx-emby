use once_cell::sync::Lazy;
use percent_encoding::percent_decode;
use regex::Regex;
use std::collections::HashSet;

static TMDB_ID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\{tmdb-(\d+)\}|\[tmdbid[=:\-](\d+)\]").unwrap());
static SEASON_DIR_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:(?:^|[\s._\-\[\(])Season\s*(\d{1,4})(?:$|[\s._\-\]\)])|(?:^|[\s._\-\[\(])S0*(\d{1,3})(?:$|[\s._\-\]\)])|第\s*(\d{1,3})\s*季)").unwrap()
});
static VIDEO_EXTS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "mp4", "mkv", "rmvb", "iso", "ts", "flv", "avi", "rm", "mov", "wmv", "webm", "m4v",
    ]
    .into_iter()
    .collect()
});

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct ParsedStrmRecord {
    pub subtitles: Vec<String>,
    /// 影视根目录唯一键（用于聚合同一部电影或电视剧）
    pub root_dir: String,
    /// 原始文件夹名称
    pub raw_folder_name: String,
    /// 清洗后的标准片名
    pub clean_title: String,
    /// 识别出的年份
    pub year: Option<i32>,
    /// 目录年份不能作为同级文件各自具有发行年的证据。
    #[serde(skip)]
    pub file_year: Option<i32>,
    #[serde(skip)]
    pub needs_dir_classify: bool,
    #[serde(skip)]
    pub episodes_unresolved: bool,
    #[serde(skip)]
    pub is_non_film: bool,
    pub en_title: Option<String>,
    pub imdb_id: Option<String>,
    pub air_date: Option<String>,
    pub sub_title: Option<String>,
    pub is_special: bool,
    /// 初步推断类型 ('movie' 或 'tv'，后续由 TMDB 元数据二次覆写)
    pub inferred_media_type: String,
    /// 初步分类 ('电影' / '电视剧' / '动漫' / '纪录片' / '综艺')
    pub inferred_category: String,
    /// 双端提取出的 TMDB ID
    pub tmdb_id: Option<i32>,

    /// 季号 (电影为 0)
    pub season_number: i32,
    /// 集号 (电影为 1)
    pub episode_number: i32,

    /// 剥离域名与 sign 后的纯净 AList 逻辑路径
    pub alist_path: String,
    /// alist_path 的 64 位 xxh3 哈希（数据库 BIGINT 映射为 i64）
    pub path_hash: i64,
    /// 真实视频文件名
    pub file_name: String,
    /// 封装格式 (mkv / mp4 等)
    pub container: String,
    /// 清洗或兜底生成的版本标签
    pub version_tag: String,
    /// 多版本排序权重 (4K/DV > 1080p > 未知)
    pub priority_score: i32,
    /// 左侧逻辑路径是否带有 刮削失败/ 等噪声前缀（用于同 path_hash 去重择优）
    pub has_noise_prefix: bool,
    /// 同段、父子、左右或去重聚合时检测到不可自动消解的互斥外部 ID 冲突
    pub external_id_conflict: bool,
}

/// 解析单行 strm.txt 文本，返回 None 表示非视频杂项/样片/非法行需拦截过滤
#[cfg(test)]
pub fn parse_strm_line(raw_line: &str) -> Option<ParsedStrmRecord> {
    super::recognizer::parse_default(raw_line)
}

pub(super) fn video_stem_container(name: &str) -> Option<(&str, String)> {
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

/// 剥离域名与 ?sign= 参数，返回归一化且容错解码后的 AList 逻辑路径
pub(crate) fn extract_clean_alist_path(raw_url: &str) -> Option<String> {
    let without_query = raw_url.split('?').next().unwrap_or(raw_url).trim();
    // 直接剥离 scheme://host，避免 Url::parse 把文件名里的 `#` 当作 URL fragment 截断
    let raw_path = if let Some((_, after_scheme)) = without_query.split_once("://") {
        let idx = after_scheme.find('/')?;
        &after_scheme[idx..]
    } else {
        without_query
    };

    let decoded = percent_decode(raw_path.as_bytes()).decode_utf8_lossy();
    // 剥离 AList 常见的 /d/ 或 /p/ 下载路由前缀。
    let stripped = decoded
        .strip_prefix("/d/")
        .or_else(|| decoded.strip_prefix("/p/"))
        .unwrap_or(&decoded);

    let mut path = String::with_capacity(stripped.len() + 1);
    for segment in stripped.split('/').filter(|s| !s.is_empty()) {
        let repaired = crate::sync::recognizer::mojibake::repair_segment(segment);
        if matches!(repaired.as_ref(), "." | "..") || repaired.contains('/') {
            return None;
        }
        path.push('/');
        path.push_str(&repaired);
    }
    (!path.is_empty()).then_some(path)
}

/// 容错 URL 解码：合法 %XX 序列按 UTF-8 解码，非法孤立 %（如 100%.mkv）原样保留
pub fn lossy_url_decode(input: &str) -> String {
    percent_decode(input.as_bytes())
        .decode_utf8_lossy()
        .into_owned()
}

pub(super) fn infer_category_from_segments(segments: &[&str], is_tv: bool) -> String {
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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ManualReparseSuggestion {
    pub season_number: i32,
    pub episode_number: i32,
    pub version_tag: String,
    pub priority_score: i32,
    pub detected_rule: String,
}

/// 供后台“手动维护 -> 重新解析 STRM 预览”使用的增强解析器：
/// 在标准 SxxExx / 第x集 之外，额外识别中文上下集、Part/CD 分部以及多文件目录中的纯数字集号。
pub fn reparse_file_for_manual_preview(
    alist_path: &str,
    file_name: &str,
    container: &str,
    clean_title: &str,
    folder_file_count: usize,
) -> ManualReparseSuggestion {
    let (version_tag, priority_score) =
        extract_version_tag_and_score(alist_path, file_name, clean_title, container);

    let (season_number, episode_number, detected_rule) =
        super::recognizer::preview_episode(file_name, alist_path, folder_file_count);
    ManualReparseSuggestion {
        season_number,
        episode_number,
        version_tag,
        priority_score,
        detected_rule: detected_rule.to_owned(),
    }
}

fn parse_cn_season_dir(dir_name: &str) -> Option<i32> {
    let trimmed = dir_name.trim();
    let inner = trimmed.strip_prefix('第')?.strip_suffix('季')?.trim();
    let val = match inner {
        "一" => 1,
        "二" | "两" => 2,
        "三" => 3,
        "四" => 4,
        "五" => 5,
        "六" => 6,
        "七" => 7,
        "八" => 8,
        "九" => 9,
        "十" => 10,
        "十一" => 11,
        "十二" => 12,
        "十三" => 13,
        "十四" => 14,
        "十五" => 15,
        "十六" => 16,
        "十七" => 17,
        "十八" => 18,
        "十九" => 19,
        "二十" => 20,
        _ => return None,
    };
    Some(val)
}

pub(super) fn is_special_season_dir(dir_name: &str) -> bool {
    matches!(
        dir_name.trim().to_ascii_lowercase().as_str(),
        "specials"
            | "special"
            | "sp"
            | "sps"
            | "ova"
            | "oad"
            | "extras"
            | "bonus"
            | "oped"
            | "特别篇"
            | "番外"
            | "番外篇"
            | "特典"
    )
}

pub(super) fn is_auxiliary_subdir(dir_name: &str) -> bool {
    let lower = dir_name.trim().to_ascii_lowercase();
    let compact = lower
        .split_whitespace()
        .filter(|tok| !matches!(*tok, "2160" | "1080" | "720" | "480"))
        .collect::<Vec<_>>()
        .join(" ");
    matches!(
        compact.as_str(),
        "国语"
            | "国语版"
            | "国配"
            | "粤语"
            | "粤语版"
            | "国粤双语"
            | "双语"
            | "中英双语"
            | "中文"
            | "英语"
            | "英文"
            | "英文原片"
            | "英配"
            | "日语"
            | "日文"
            | "日配"
            | "韩语"
            | "韩文"
            | "韩配"
            | "法语"
            | "德语"
            | "俄语"
            | "english"
            | "chinese"
            | "mandarin"
            | "cantonese"
            | "japanese"
            | "korean"
            | "french"
            | "spanish"
            | "german"
            | "russian"
            | "dubbed"
            | "subbed"
            | "bilingual"
            | "dual audio"
            | "original"
            | "raw"
            | "full"
            | "complete"
            | "main"
            | "movie"
            | "video"
            | "audio"
            | "原声"
            | "无字幕"
            | "中字"
            | "纯享"
            | "纯享版"
            | "合集"
            | "全集"
            | "剧场版"
            | "电影版"
            | "繁体字幕"
            | "简体字幕"
            | "中文字幕"
            | "双语字幕"
            | "tv动画版"
            | "tv版"
            | "动画版"
            | "正片"
            | "高码版"
            | "修复版"
            | "重制版"
            | "总集"
            | "总集篇"
            | "双语版"
            | "收藏版"
    )
}

/// 判断名称是否为非独立片名的通用结构词/季目录/语言版本目录，禁止直接送往 TMDB 关键词搜索
pub fn is_generic_non_title(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.is_empty()
        || is_pure_tmdb_segment(trimmed)
        || is_pure_imdb_segment(trimmed)
        || extract_season_from_dir(trimmed).is_some()
        || is_auxiliary_subdir(trimmed)
}

pub fn is_pure_imdb_segment(seg: &str) -> bool {
    let trimmed = seg.trim();
    let Some(digits) = trimmed
        .strip_prefix("tt")
        .or_else(|| trimmed.strip_prefix("TT"))
    else {
        return false;
    };
    (7..=9).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
}

fn extract_season_from_dir(dir_name: &str) -> Option<i32> {
    if is_special_season_dir(dir_name) {
        return Some(0);
    }
    if let Some(cn_season) = parse_cn_season_dir(dir_name) {
        return Some(cn_season);
    }
    let caps = SEASON_DIR_RE.captures(dir_name)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .or_else(|| caps.get(3))
        .and_then(|m| m.as_str().parse::<i32>().ok())
}

pub fn is_pure_tmdb_segment(seg: &str) -> bool {
    TMDB_ID_RE.replace_all(seg, "").trim().is_empty()
}

pub fn is_pure_tmdb_root_dir(root_dir: &str) -> bool {
    root_dir
        .rsplit('/')
        .find(|s| !s.is_empty())
        .is_some_and(is_pure_tmdb_segment)
}

fn should_extract_from_filename_for_pure_tmdb(
    parent_seg: &str,
    grandparent_seg: Option<&str>,
    is_tv: bool,
) -> bool {
    if is_tv {
        return false;
    }
    let trimmed = parent_seg.trim();
    if trimmed.is_empty() {
        return true;
    }
    let (parent_clean, parent_year) = super::recognizer::scan_title_year(trimmed);
    if parent_year.is_some() {
        return false;
    }
    if is_collection_or_category_folder(trimmed)
        || is_auxiliary_subdir(trimmed)
        || parent_clean.trim().ends_with("电影")
    {
        return true;
    }
    grandparent_seg.is_some_and(|gp| {
        let gp_trimmed = gp.trim();
        !gp_trimmed.is_empty()
            && !is_category_bucket_dir(gp_trimmed)
            && is_collection_or_category_folder(gp_trimmed)
    })
}

/// 批量结构 Pass：识别同一父目录下直接挂载了 >= 2 个不同纯 `{tmdb-xxx}` 的非剧集合集容器
/// （如 `动漫/【合集】迪士尼动画/国语版`、`电影/4K系列/憨豆先生电影5部+短片`、`音乐/演唱会/雅尼音乐会` 等），
/// 自动从视频文件名回填真实片名与年份；严格排除季目录、带年份的单作品目录及剧集，确保 0 误伤。
#[cfg(test)]
pub fn refine_multi_tmdb_collection_titles(records: &mut [ParsedStrmRecord]) {
    super::recognizer::refine_collection_titles(records);
}

/// 精确匹配顶级或地区分类桶目录，防止向上回溯时停在「日本」「国漫」「外语」等泛名目录形成跨作品黑洞。
/// 仅做完整目录名精确匹配，严禁子串匹配，避免误伤《日本沉没》《大日本帝国》等真实片名。
pub(super) fn is_category_bucket_dir(seg: &str) -> bool {
    matches!(
        seg.trim(),
        "电影"
            | "电视剧"
            | "动漫"
            | "动画"
            | "综艺"
            | "音乐"
            | "纪录片"
            | "儿童"
            | "少儿"
            | "刮削失败"
            | "每日更新"
            | "日本"
            | "国漫"
            | "日漫"
            | "欧美"
            | "美剧"
            | "日剧"
            | "韩剧"
            | "泰剧"
            | "英剧"
            | "港剧"
            | "台剧"
            | "国产剧"
            | "外语"
            | "华语"
            | "港台"
            | "大陆"
            | "内地"
            | "中国"
            | "台湾"
            | "香港"
            | "韩国"
            | "美国"
            | "英国"
            | "法国"
            | "德国"
            | "宇宙"
            | "宇宙太空"
            | "动画片"
            | "国语配音"
            | "movies"
            | "Movies"
    )
}

pub(super) fn is_collection_or_category_folder(seg: &str) -> bool {
    static COLLECTION: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)(?:^(?:合集|全集|系列|演唱会|collection)$|[【\[（(](?:合集|全集|系列|演唱会|collection)[】\]）)]|(?:合集\s*[-_]?\s*\d*|全集|系列电影|电影宇宙|漫威宇宙|扩展宇宙|x战警宇宙|招魂宇宙|怪兽宇宙)$|(?:^|[ ._-])collection$)").unwrap()
    });
    let trimmed = seg.trim();
    if trimmed.len() == 1 && trimmed.as_bytes()[0].is_ascii_alphabetic() {
        return true;
    }
    if is_category_bucket_dir(trimmed) {
        return true;
    }
    COLLECTION.is_match(trimmed)
}

fn clean_video_stem(file_name: &str) -> Option<String> {
    let stem = file_name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(file_name)
        .trim();
    let stem_clean = TMDB_ID_RE.replace_all(stem, "").trim().to_string();
    if is_bare_or_tech_filename(&stem_clean) {
        None
    } else {
        Some(stem_clean)
    }
}

pub(super) fn is_bare_or_tech_filename(stem_clean: &str) -> bool {
    // 剧集集号前缀（如 S01E01 / EP01 / 第08集）允许后接分集副标题，视作非独立作品名。
    static BARE_EP_PREFIX_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)^(?:S\d{1,3}E\d{1,4}|E\d{1,4}|EP\d{1,4}|第\s*\d+\s*[集话期])(?:$|[\s._\-\[\(])").unwrap()
    });
    // 电影分段/光盘前缀（CD1 / DISC 1 / PART 1）剥离后若仍有独立有效片名，不得判为裸技术文件名。
    static DISC_PART_PREFIX_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)^(?:CD\s*\d+|DISC\s*\d+|PART\s*\d+)(?:$|[\s._\-\[\(]+)").unwrap()
    });
    static BARE_TECH_ONLY_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)^(?:4K|2160P|1080P|720P|480P|REMUX|BDMV|ISO|HEVC|AVC|X264|X265|H264|H265|WEB-DL|BLURAY|HDR|DV|ATMOS|DTS|AAC)$").unwrap()
    });
    let trimmed = stem_clean.trim();
    if trimmed.is_empty()
        || trimmed.chars().all(|c| c.is_ascii_digit())
        || BARE_EP_PREFIX_RE.is_match(trimmed)
    {
        return true;
    }
    let remainder = DISC_PART_PREFIX_RE.replace(trimmed, "").trim().to_string();
    if remainder.is_empty() || remainder.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let (title, _) = super::recognizer::scan_title_year(&remainder);
    let t = title.trim();
    t.is_empty()
        || is_generic_non_title(t)
        || t.split(|c: char| c.is_whitespace() || c == '.' || c == '_' || c == '-')
            .filter(|w| !w.is_empty())
            .all(|w| BARE_TECH_ONLY_RE.is_match(w))
}

pub fn extract_title_and_year_from_filename(file_name: &str) -> Option<(String, Option<i32>)> {
    let stem_clean = clean_video_stem(file_name)?;
    let parsed = super::recognizer::scan_title_year(&stem_clean);
    (!is_generic_non_title(&parsed.0)).then_some(parsed)
}

/// 为历史存量纯 {tmdb-xxx} 目录在刮削阶段提供自愈修正：
/// 1) 若是剧集且路径为 `.../剧名/Season X/{tmdb-xxx}`，纠正为上级剧名；
/// 2) 若是电影且上级为无年份合集/系列目录（如 `人人影视电影合集/{tmdb-54093}`），从关联文件名提取真实片名与年份。
pub fn resolve_pure_tmdb_folder_title_year(
    root_dir: &str,
    is_tv: bool,
    file_names: &[String],
) -> Option<(String, Option<i32>)> {
    let mut rev_segs = root_dir.rsplit('/').filter(|s| !s.is_empty());
    let last_seg = rev_segs.next()?;
    let parent_seg = rev_segs.next()?;
    if !is_pure_tmdb_segment(last_seg) {
        return None;
    }

    if is_tv {
        if extract_season_from_dir(parent_seg).is_some() {
            if let Some(show_seg) = rev_segs.next() {
                return Some(super::recognizer::scan_title_year(show_seg));
            }
        }
        return None;
    }

    let grandparent_seg = rev_segs.next();
    if should_extract_from_filename_for_pure_tmdb(parent_seg, grandparent_seg, false) {
        for fname in file_names {
            if let Some(parsed) = extract_title_and_year_from_filename(fname) {
                return Some(parsed);
            }
        }
    }
    None
}

/// 多维版本标签提取与权重评分（分辨率 + 介质 + 动态范围 + 帧率 + 音轨规格 + 压制组/语言）
pub fn extract_version_tag_and_score(
    alist_path: &str,
    file_name: &str,
    clean_title: &str,
    container: &str,
) -> (String, i32) {
    let upper_file = file_name.to_uppercase();
    // 同时参考父目录名称（许多小雅资源将 [60帧] [高码] [杜比] 写在父文件夹名上）
    let parent_dir = alist_path.rsplit('/').nth(1).unwrap_or("").to_uppercase();
    let combined_upper = format!("{} {}", parent_dir, upper_file);

    let mut tags: Vec<String> = Vec::new();
    let mut score = 0;

    // 1. 分辨率识别（4K 需校验后非英文字母，避免命中 `4kyu.cc` 等域名；同时覆盖 UHD / ULTRAHD 原盘）
    let has_4k_token = {
        let bytes = combined_upper.as_bytes();
        let mut found = false;
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == b'4' && bytes[i + 1] == b'K' {
                let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
                let next_ok = i + 2 >= bytes.len() || !bytes[i + 2].is_ascii_alphabetic();
                if prev_ok && next_ok {
                    found = true;
                    break;
                }
            }
            i += 1;
        }
        found
    };
    let has_uhd = combined_upper.contains("UHD") || combined_upper.contains("ULTRAHD");
    if combined_upper.contains("2160P") || has_4k_token || has_uhd {
        tags.push("4K".to_string());
        score += 400;
    } else if combined_upper.contains("1080P") {
        tags.push("1080p".to_string());
        score += 200;
    } else if combined_upper.contains("720P") {
        tags.push("720p".to_string());
        score += 100;
    }

    // 2. 介质来源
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

    // 3. 高帧率特征 (60FPS / 120FPS)
    if combined_upper.contains("120FPS") || combined_upper.contains("120帧") {
        tags.push("120FPS".to_string());
        score += 35;
    } else if combined_upper.contains("60FPS") || combined_upper.contains("60帧") {
        tags.push("60FPS".to_string());
        score += 25;
    }

    // 4. 动态范围特效 (DV / HDR / SDR / IMAX)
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

    // 5. 音轨规格特征 (Atmos / TrueHD / DTS-HD / FLAC / DDP)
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

    // 6. 语言与字幕特征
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

    // 7. 提取文件名末尾压制组标识（如 "-HiveWeb", "-FRDS"）辅助区分同规格不同片源
    if let Some((stem, _)) = file_name.rsplit_once('.') {
        if let Some((_, group)) = stem.rsplit_once('-') {
            let g = group.trim();
            if g.len() >= 3
                && g.len() <= 14
                && g.chars().all(|c| c.is_ascii_alphanumeric())
                && !g.eq_ignore_ascii_case("HIFI")
                && !g.eq_ignore_ascii_case("DL")
                && !g.eq_ignore_ascii_case("HD")
            {
                tags.push(g.to_string());
            }
        }
    }

    // 若在文件名/父目录中命中了有效版本标签，直接组合返回
    if !tags.is_empty() {
        return (tags.join(" · "), score);
    }

    // 8. 兜底阶梯一：向上回溯 1~2 级父目录剥离剧名后的差集文本
    let dirs: Vec<&str> = alist_path.split('/').filter(|s| !s.is_empty()).collect();
    if dirs.len() >= 2 && !clean_title.is_empty() {
        for parent in dirs.iter().rev().skip(1).take(2) {
            if extract_season_from_dir(parent).is_some() {
                continue;
            }
            let parent_no_id = TMDB_ID_RE.replace_all(parent, "");
            let diff = parent_no_id.replace(clean_title, "").trim().to_string();
            if !diff.is_empty() && diff != parent_no_id.as_ref() && diff.chars().count() <= 24 {
                let cleaned_diff = diff
                    .trim_matches(|c: char| {
                        matches!(
                            c,
                            '(' | ')' | '[' | ']' | '【' | '】' | '（' | '）' | '《' | '》' | '-' | '_' | '.' | '·' | '|'
                        ) || c.is_whitespace()
                    })
                    .to_string();
                let is_single_ascii = cleaned_diff.len() == 1 && cleaned_diff.is_ascii();
                let has_unbalanced_punct =
                    cleaned_diff.contains(['(', ')', '{', '}', '[', ']', '【', '】', '（', '）']);
                if !cleaned_diff.is_empty()
                    && !is_single_ascii
                    && !has_unbalanced_punct
                    && cleaned_diff.chars().any(char::is_alphanumeric)
                    && cleaned_diff.parse::<i32>().is_err()
                    && extract_season_from_dir(&cleaned_diff).is_none()
                {
                    return (cleaned_diff, 10);
                }
            }
        }
    }

    // 9. 兜底阶梯二：提取顶级网盘来源特征 + 容器格式（如 "115 · MP4"）
    let origin = extract_origin_label(alist_path);
    (format!("{} · {}", origin, container.to_uppercase()), 0)
}

/// 从 AList 路径提取简短来源特征标签（用于兜底或同规格重名消歧）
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

/// 同集多版本重名自动消歧：
/// 1. 实时用最新规则重算一次标签与权重（使历史已入库记录无需重新同步也立即生效）；
/// 2. 若同一集下仍有 >=2 个版本标签完全相同，自动追加 `[来源目录]` 或 `#序号` 确保 100% 不重名。
pub fn disambiguate_version_tags(items: &mut [(String, i32, String, String)]) {
    // items 元素元组: (version_tag, priority_score, alist_path, container)
    for (tag, score, alist_path, container) in items.iter_mut() {
        let file_name = alist_path.rsplit('/').next().unwrap_or("");
        let (new_tag, new_score) =
            extract_version_tag_and_score(alist_path, file_name, "", container);
        if !new_tag.is_empty() {
            *tag = new_tag;
            *score = new_score;
        }
    }

    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (tag, _, _, _) in items.iter() {
        *counts.entry(tag.clone()).or_insert(0) += 1;
    }

    // 对出现重名的版本追加来源目录特征
    let mut final_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for (tag, _, alist_path, _) in items.iter_mut() {
        if counts.get(tag).copied().unwrap_or(0) > 1 {
            let origin = extract_origin_label(alist_path);
            *tag = format!("{} [{}]", tag, origin);
        }
        *final_counts.entry(tag.clone()).or_insert(0) += 1;
    }

    // 若同一来源目录下仍有重名，追加 #1, #2 兜底区分
    let mut seq_tracker: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for (tag, _, _, _) in items.iter_mut() {
        if final_counts.get(tag).copied().unwrap_or(0) > 1 {
            let idx = seq_tracker.entry(tag.clone()).or_insert(0);
            *idx += 1;
            *tag = format!("{} #{}", tag, idx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_dirty_xiaoya_line_with_emoji_and_prefix() {
        let line = "刮削失败/115/电视剧/东南亚/泰国爱侣 (2017)/Season 1/泰国爱侣.2017.S01E01.strm#http://xiaoya.host:5678/d/🏷️我的115分享/电视剧/泰剧/泰国爱侣num中字/【百度num吧】泰剧《泰国爱侣》第01集【泰语中字】.mp4?sign=SIGN_STR";
        let rec = parse_strm_line(line).expect("应当成功解析");

        // 左侧标注为刮削失败，不能用索引年份把带噪音的物理标题升级为高置信度。
        let result = super::super::recognizer::test_recognize_lines(&[line.to_owned()], &Default::default());
        assert_eq!(result[0].parse_reason, Some("目录与文件的片名冲突"));
        assert!(rec.clean_title.contains("泰国爱侣"));
        assert_eq!(rec.year, None);
        assert_eq!(rec.inferred_media_type, "tv");
        assert_eq!(rec.season_number, 1);
        assert_eq!(rec.episode_number, 1);
        assert_eq!(rec.container, "mp4");
        assert_eq!(
            rec.alist_path,
            "/🏷️我的115分享/电视剧/泰剧/泰国爱侣num中字/【百度num吧】泰剧《泰国爱侣》第01集【泰语中字】.mp4"
        );
        assert_eq!(rec.version_tag, "泰语中字");
    }

    #[test]
    fn test_parse_untagged_episode_fallback() {
        // 文件名完全无版本标签，但父目录有 [4K高码率版]
        let line1 = "电视剧/绝命毒师 (2008)/Season 1/01.strm#http://127.0.0.1:5678/d/我的115分享/绝命毒师 [4K高码率版]/S01/01.mkv";
        let rec1 = parse_strm_line(line1).unwrap();
        assert_eq!(rec1.version_tag, "4K高码率版");

        // 父目录也完全无差异，触发来源 + 容器兜底
        let line2 = "电视剧/绝命毒师 (2008)/Season 1/01.strm#http://127.0.0.1:5678/d/我的115分享/绝命毒师/S01/01.mp4";
        let rec2 = parse_strm_line(line2).unwrap();
        assert_eq!(rec2.version_tag, "115分享 · MP4");
    }

    #[test]
    fn test_multi_version_disambiguation() {
        let mut versions = vec![
            (
                String::new(),
                0,
                "/🏷️我的115分享/电视剧/更新合集13/D 小城大事 (2026)[4K MAX+ 60帧 SDR][4K 杜比视界][FLAC-HIFI声] [全40集]/小城大事 (2026) [4K 杜比视界][FLAC-HIFI声]/小城大事.S01E04.2026.2160p.WEB-DL.H265.DV.10bit.25fps.FLAC-HIFI 2.0.mkv".to_string(),
                "mkv".to_string(),
            ),
            (
                String::new(),
                0,
                "/每日更新/电视剧/国产剧（115）/小城大事/The.Dream.Maker.2026.S01E04.2160p.WEB-DL.DV.H.265.DDP5.1-HiveWeb.mkv".to_string(),
                "mkv".to_string(),
            ),
            (
                String::new(),
                0,
                "/🏷️我的115分享/电视剧/更新合集13/D 小城大事 (2026)[4K MAX+ 60帧 SDR][4K 杜比视界][FLAC-HIFI声] [全40集]/小城大事 (2026) [4K MAX+ 60帧 SDR][FLAC-HIFI声]/小城大事.S01E04.2026.2160p.WEB-DL.H265.SDR.10bit.60fps.FLAC-HIFI 2.0.mkv".to_string(),
                "mkv".to_string(),
            ),
        ];

        disambiguate_version_tags(&mut versions);
        assert_eq!(versions[0].0, "4K · WEB-DL · 杜比视界 · FLAC");
        assert_eq!(versions[1].0, "4K · WEB-DL · 杜比视界 · DDP5.1 · HiveWeb");
        assert_eq!(versions[2].0, "4K · WEB-DL · 60FPS · SDR · FLAC");
    }

    #[test]
    fn rejects_decoded_parent_segments_before_hashing_paths() {
        assert!(
            parse_strm_line("电影/作品/影片.strm#http://host/d/电影/%2e%2e/secret.mkv").is_none()
        );
    }

    #[test]
    fn test_lossy_percent_and_hash_in_filename() {
        // 文件名包含非法百分号 % 和第二个 # 号
        let line = "电影/测试电影 (2024)/测试.strm#http://xiaoya.host:5678/d/电影/100%_完整版 #1.mkv?sign=abc";
        let rec = parse_strm_line(line).unwrap();
        assert_eq!(rec.alist_path, "/电影/100%_完整版 #1.mkv");
        assert_eq!(rec.container, "mkv");
    }

    #[test]
    fn test_filter_sample_and_audio() {
        let sample = "电影/沙丘2 (2024)/Dune.2024.sample.mkv#http://127.0.0.1:5678/d/电影/Dune.2024.sample.mkv";
        let audio = "电影/沙丘2 (2024)/theme.mp3#http://127.0.0.1:5678/d/电影/theme.mp3";
        assert!(parse_strm_line(sample).is_none());
        assert!(parse_strm_line(audio).is_none());
    }

    #[test]
    fn test_numeric_movie_title_not_mistaken_for_year() {
        let line1 =
            "纪录片/科学技术/2040/2040.mp4#http://127.0.0.1:5678/d/纪录片/科学技术/2040/2040.mp4";
        let rec1 = parse_strm_line(line1).unwrap();
        assert_eq!(rec1.clean_title, "2040");
        assert_eq!(rec1.year, None);

        let line2 = "纪录片/科学技术/2040 (2019)/2040.2019.mp4#http://127.0.0.1:5678/d/纪录片/科学技术/2040 (2019)/2040.2019.mp4";
        let rec2 = parse_strm_line(line2).unwrap();
        assert_eq!(rec2.clean_title, "2040");
        assert_eq!(rec2.year, Some(2019));

        let line3 =
            "电影/1917 (2019)/1917.2019.mkv#http://127.0.0.1:5678/d/电影/1917 (2019)/1917.2019.mkv";
        let rec3 = parse_strm_line(line3).unwrap();
        assert_eq!(rec3.clean_title, "1917");
        assert_eq!(rec3.year, Some(2019));
    }

    #[test]
    fn test_specials_season_zero_and_boundary_safety() {
        // S00 特别篇必须保留为 season_number = 0
        let sp = "电视剧/某剧 (2024)/Season 0/某剧.S00E01.mkv#http://127.0.0.1:5678/d/电视剧/某剧 (2024)/Season 0/某剧.S00E01.mkv";
        let rec_sp = parse_strm_line(sp).unwrap();
        assert_eq!(rec_sp.inferred_media_type, "tv");
        assert_eq!(rec_sp.season_number, 0);
        assert_eq!(rec_sp.episode_number, 1);

        // Case39 / PS5 不能误识别为集号或季目录，无“电影”路径的电影默认归类“电影”
        let case39 = "115/欧美/Case39 (2009)/Case39.2009.mkv#http://127.0.0.1:5678/d/115/欧美/Case39 (2009)/Case39.2009.mkv";
        let rec_case = parse_strm_line(case39).unwrap();
        assert_eq!(rec_case.inferred_media_type, "movie");
        assert_eq!(rec_case.inferred_category, "电影");

        let ps5 = "电视剧/PS5宣传片/01.mp4#http://127.0.0.1:5678/d/电视剧/PS5宣传片/01.mp4";
        let rec_ps5 = parse_strm_line(ps5).unwrap();
        assert_eq!(rec_ps5.root_dir, "电视剧/PS5宣传片");
    }

    #[test]
    fn test_pure_tmdb_folder_under_collection_uses_filename() {
        let line = "电影/人人影视电影合集/{tmdb-54093}/Killing.Bono.2011.1080p.BluRay.x264.strm#http://xiaoya.host:5678/d/电影/人人影视电影合集/{tmdb-54093}/Killing.Bono.2011.1080p.BluRay.x264.mkv";
        let rec = parse_strm_line(line).unwrap();
        assert_eq!(rec.root_dir, "电影/人人影视电影合集/{tmdb-54093}");
        assert_eq!(rec.tmdb_id, Some(54093));
        assert_eq!(rec.clean_title, "Killing Bono");
        assert_eq!(rec.year, Some(2011));
    }

    #[test]
    fn pure_tmdb_repair_uses_token_cleaning_and_skips_version_only_files() {
        let root = "电影/电影合集/{tmdb-123}";
        let files = ["CD1.mkv".to_owned(), "[Group]星空之下.1080p.BluRay.x264.mkv".to_owned()];
        assert_eq!(resolve_pure_tmdb_folder_title_year(root, false, &files), Some(("星空之下".into(), None)));
        assert_eq!(resolve_pure_tmdb_folder_title_year(root, false, &files[..1]), None);
        assert_eq!(resolve_pure_tmdb_folder_title_year("电影/星空之下 (2020)/{tmdb-123}", false, &files), None);
    }

    #[test]
    fn test_strm_real_world_pure_tmdb_specimens() {
        // 1. 电影合集/系列/分类目录（无年份）-> 必须从视频文件名提取真实片名
        let collection_cases = [
            (
                "电影/4K系列/007系列电影/{tmdb-709}/007之十六.杀人执照..Licence.to.Kill.1989.mkv#http://127.0.0.1:5678/d/电影/4K系列/007系列电影/007之十六.杀人执照..Licence.to.Kill.1989.mkv",
                "007之十六 杀人执照", "Licence to Kill",
                Some(1989),
            ),
            (
                "电影/韩国/韩国电影（国语配音）/{tmdb-52120}/奶奶强盗团.Twilight.Gangsters.2010.HDTV.1080p.x265.3Audios.mkv#http://127.0.0.1:5678/d/电影/韩国/韩国电影（国语配音）/奶奶强盗团.Twilight.Gangsters.2010.HDTV.1080p.x265.3Audios.mkv",
                "奶奶强盗团", "Twilight Gangsters",
                Some(2010),
            ),
            (
                "音乐/演唱会/{tmdb-360580}/邓紫棋2013世界巡回演唱会.GEM.XXX.Live.2013.BluRay.1080p.mkv#http://127.0.0.1:5678/d/音乐/演唱会/邓紫棋2013世界巡回演唱会.GEM.XXX.Live.2013.BluRay.1080p.mkv",
                "邓紫棋2013世界巡回演唱会", "GEM XXX Live",
                Some(2013),
            ),
        ];
        for (line, expected_title, english, expected_year) in collection_cases {
            let rec = parse_strm_line(line).unwrap();
            assert_eq!(rec.en_title.as_deref(), Some(english));
            assert_eq!(rec.clean_title, expected_title, "line={}", line);
            assert_eq!(rec.year, expected_year, "line={}", line);
        }

        // 2. 独立电影目录：文件名带 4K 前缀且剥离技术标签后仍有文字（如 4K.帧琦映画）时，不硬猜剥离片名（防止吞掉 4K.星际穿越 等真片名），交给 LLM；同名或纯技术文件名保留目录片名
        let movie_keep_parent = [
            (
                "电影/香港/扎职2/{tmdb-993100}/4K.帧琦映画（粤语）.mp4#http://127.0.0.1:5678/d/电影/香港/扎职2/4K.帧琦映画（粤语）.mp4",
                "帧琦映画",
                None,
            ),
            (
                "电影/中国/斗爱/{tmdb-109080}/斗爱.ts#http://127.0.0.1:5678/d/电影/中国/斗爱/斗爱.ts",
                "斗爱",
                None,
            ),
            (
                "电影/中国/女军医 (1978)/{tmdb-151024}/女军医.mp4#http://127.0.0.1:5678/d/电影/中国/女军医 (1978)/女军医.mp4",
                "女军医",
                Some(1978),
            ),
        ];
        for (line, expected_title, expected_year) in movie_keep_parent {
            let rec = parse_strm_line(line).unwrap();
            assert_eq!(rec.clean_title, expected_title, "line={}", line);
            assert_eq!(rec.year, expected_year, "line={}", line);
        }

        // 3. 剧集/动漫/纪录片（常见纯集号文件名如 S01E01.mp4 / E01.mkv / 01.avi / 01 4K.mp4）-> 必须保留上级剧名
        let tv_keep_parent = [
            (
                "电视剧/中国/2020s/传闻中的陈芊芊 (2020)/{tmdb-103635}/S01E01 - 2160p.WEB-DL.AAC.H.264.mp4#http://127.0.0.1:5678/d/电视剧/中国/2020s/传闻中的陈芊芊 (2020)/S01E01 - 2160p.WEB-DL.AAC.H.264.mp4",
                "传闻中的陈芊芊",
                Some(2020),
            ),
            (
                "电视剧/港台/TVB/冲上云霄 (2003)/{tmdb-6154}/E01.mkv#http://127.0.0.1:5678/d/电视剧/港台/TVB/冲上云霄 (2003)/E01.mkv",
                "冲上云霄",
                Some(2003),
            ),
            (
                "电视剧/国产剧/装腔启示录 (2023)/{tmdb-232828}/01 4K.mp4#http://127.0.0.1:5678/d/电视剧/国产剧/装腔启示录 (2023)/01 4K.mp4",
                "装腔启示录",
                Some(2023),
            ),
            (
                "电视剧/日本/官僚们的夏天 (2009)/{tmdb-81867}/01.avi#http://127.0.0.1:5678/d/电视剧/日本/官僚们的夏天 (2009)/01.avi",
                "官僚们的夏天",
                Some(2009),
            ),
            (
                "纪录片/人物传记/中国近代人物/史良/{tmdb-248382}/01.mp4#http://127.0.0.1:5678/d/纪录片/人物传记/中国近代人物/史良/01.mp4",
                "史良",
                None,
            ),
        ];
        for (line, expected_title, expected_year) in tv_keep_parent {
            let rec = parse_strm_line(line).unwrap();
            assert_eq!(rec.clean_title, expected_title, "line={}", line);
            assert_eq!(rec.year, expected_year, "line={}", line);
        }

        // 4. 左侧纯 ID 目录不参与跨语言片名归并。
        let season_tmdb_line = "电视剧/英剧/安妮卡 (2021)/Season 2/{tmdb-130273}/Annika.2021.S02E01.1080p.WEB.h264-EDITH.chs.eng.mp4#http://127.0.0.1:5678/d/电视剧/英剧/安妮卡 (2021)/Season 2/Annika.2021.S02E01.1080p.WEB.h264-EDITH.chs.eng.mp4";
        let rec_season = parse_strm_line(season_tmdb_line).unwrap();
        // 双语对应关系未经核验，独立文件名按冲突分组，不能从左侧纯 ID 段借用剧集 ID。
        assert_eq!(rec_season.root_dir, "电视剧/英剧/安妮卡 (2021)/Season 2::annika");
        assert_eq!(rec_season.clean_title, "Annika");
        assert_eq!(rec_season.tmdb_id, None);
        assert_eq!(rec_season.year, Some(2021));
        assert_eq!(rec_season.season_number, 2);
        assert_eq!(rec_season.episode_number, 1);

        // 5. 刮削自愈辅助函数 resolve_pure_tmdb_folder_title_year 校验
        assert_eq!(
            resolve_pure_tmdb_folder_title_year(
                "电视剧/中国/2020s/传闻中的陈芊芊 (2020)/{tmdb-103635}",
                true,
                &["S01E01 - 2160p.WEB-DL.AAC.H.264.mp4".to_string()]
            ),
            None
        );
        assert_eq!(
            resolve_pure_tmdb_folder_title_year(
                "电影/香港/扎职2/{tmdb-993100}",
                false,
                &["4K.帧琦映画（粤语）.mp4".to_string()]
            ),
            None
        );
        assert_eq!(
            resolve_pure_tmdb_folder_title_year(
                "电影/中国/电影人生/{tmdb-12345}",
                false,
                &["4K.mp4".to_string()]
            ),
            None
        );
        assert_eq!(
            resolve_pure_tmdb_folder_title_year(
                "电视剧/英剧/安妮卡 (2021)/Season 2/{tmdb-130273}",
                true,
                &["Annika.2021.S02E01.mp4".to_string()]
            ),
            Some(("安妮卡".to_string(), Some(2021)))
        );
        assert_eq!(
            resolve_pure_tmdb_folder_title_year(
                "电影/人人影视电影合集/{tmdb-54093}",
                false,
                &[
                    "CD1.mkv".to_string(),
                    "Killing.Bono.2011.杀死波诺.mkv".to_string()
                ]
            ),
            Some(("Killing Bono".to_string(), Some(2011)))
        );
    }

    #[test]
    fn test_manual_reparse_preview_detection() {
        let up = reparse_file_for_manual_preview(
            "/纪录片/故宫/故宫.上集.1080p.mp4",
            "故宫.上集.1080p.mp4",
            "mp4",
            "故宫",
            2,
        );
        let down = reparse_file_for_manual_preview(
            "/纪录片/故宫/故宫.下集.1080p.mp4",
            "故宫.下集.1080p.mp4",
            "mp4",
            "故宫",
            2,
        );
        assert_eq!((up.season_number, up.episode_number), (1, 1));
        assert_eq!((down.season_number, down.episode_number), (1, 2));

        let bracket_down = reparse_file_for_manual_preview(
            "/电影/赤壁/赤壁（下）.mkv",
            "赤壁（下）.mkv",
            "mkv",
            "赤壁",
            2,
        );
        assert_eq!((bracket_down.season_number, bracket_down.episode_number), (1, 2));

        let part2 = reparse_file_for_manual_preview(
            "/电影/Dune/Dune.Part2.2160p.mkv",
            "Dune.Part2.2160p.mkv",
            "mkv",
            "Dune",
            2,
        );
        assert_eq!((part2.season_number, part2.episode_number), (1, 2));

        let bare = reparse_file_for_manual_preview(
            "/纪录片/地球/03.1080p.mp4",
            "03.1080p.mp4",
            "mp4",
            "地球",
            5,
        );
        assert_eq!((bare.season_number, bare.episode_number), (1, 3));
    }

    #[test]
    fn test_physical_path_takes_precedence_over_index_subdirs() {
        // 索引中的独立 ID 和 Specials 不能覆盖文件中的 S08E23。
        let house = parse_strm_line(
            "电视剧/欧美/美剧（已刮削）/豪斯医生 (2004)/{tmdb-1408}/Specials/House.S08E23.1080p.strm#http://127.0.0.1:5678/d/电视剧/欧美/美剧（已刮削）/豪斯医生 (2004)/House.S08/House.S08E23.1080p.mkv",
        )
        .unwrap();
        assert_eq!(house.root_dir, "电视剧/欧美/美剧（已刮削）/豪斯医生 (2004)::house");
        assert_eq!(house.clean_title, "House");
        assert_eq!((house.season_number, house.episode_number), (8, 23));
        assert_eq!(house.tmdb_id, None);

        let zichuan = parse_strm_line(
            "动漫/国漫/2021/紫川 (2021)/{tmdb-153869}/Specials/紫川·隐藏互动剧 第01话.strm#http://127.0.0.1:5678/d/每日更新/动漫/国漫/2021/2021.紫川/紫川·隐藏互动剧 第01话.mp4",
        )
        .unwrap();
        assert_eq!(zichuan.root_dir, "每日更新/动漫/国漫/2021/2021.紫川");
        assert_eq!(zichuan.clean_title, "紫川");
        assert_eq!(zichuan.season_number, 1);
        assert_eq!(zichuan.episode_number, 1);

        // 3. 多层嵌套：Season 1/extras、Season 03/Subbed、{tmdb}/国语、第一季、Season 2020
        let extras = parse_strm_line(
            "电视剧/欧美/美剧（已刮削）/黑死病 (2018)/{tmdb-76303}/Season 1/extras/bonus.strm#http://127.0.0.1:5678/d/电视剧/黑死病/bonus.mkv",
        )
        .unwrap();
        assert_eq!(extras.root_dir, "电视剧/黑死病");
        assert_eq!(extras.tmdb_id, None);
        assert_eq!(extras.clean_title, "黑死病");
        assert_eq!(extras.season_number, 0);

        let subbed = parse_strm_line(
            "刮削失败/动漫/爷青回/飞哥与小佛 (2007)/Season 03/Subbed/S03E01.strm#http://127.0.0.1:5678/d/飞哥与小佛/S03E01.mkv",
        )
        .unwrap();
        assert_eq!(subbed.root_dir, "飞哥与小佛");
        assert_eq!(subbed.clean_title, "飞哥与小佛");
        assert_eq!(subbed.season_number, 3);

        let lang_sub = parse_strm_line(
            "电视剧/港台/TVB/青春训练班 (2022)/{tmdb-155769}/国语/S01E01.strm#http://127.0.0.1:5678/d/青春训练班/01.mkv",
        )
        .unwrap();
        assert_eq!(lang_sub.root_dir, "青春训练班");
        assert_eq!(lang_sub.clean_title, "青春训练班");

        let cn_season = parse_strm_line(
            "115/电视剧/欧洲其它/追迹 (2018)/{tmdb-81987}/第二季/S02E01.strm#http://127.0.0.1:5678/d/追迹/S02E01.mkv",
        )
        .unwrap();
        assert_eq!(cn_season.root_dir, "追迹");
        assert_eq!(cn_season.clean_title, "追迹");
        assert_eq!(cn_season.season_number, 2);

        let year_season = parse_strm_line(
            "115/电视剧/中国/2020s/二十不惑 (2020)/{tmdb-137680}/Season 2020/S2020E01.strm#http://127.0.0.1:5678/d/二十不惑/01.mkv",
        )
        .unwrap();
        assert_eq!(year_season.root_dir, "二十不惑");
        assert_eq!(year_season.clean_title, "二十不惑");

        // 衍生剧名只有在物理目录中出现时才能决定归属。
        let spinoff = parse_strm_line(
            "电视剧/港台/TVB/爱·回家 (2012)/{tmdb-84791}/爱·回家之八时入席/S01E01.strm#http://127.0.0.1:5678/d/爱回家/S01E01.mkv",
        )
        .unwrap();
        assert_eq!(spinoff.clean_title, "爱回家");
        assert_eq!(spinoff.tmdb_id, None);
        let physical = parse_strm_line("/电视剧/爱·回家 (2012)/爱·回家之八时入席/Season 1/S01E01.mkv").unwrap();
        assert_eq!(physical.clean_title, "爱·回家之八时入席");
        let special = parse_strm_line("/动漫/紫川 (2021) {tmdb-153869}/Specials/第01话.mp4").unwrap();
        assert_eq!((special.season_number, special.episode_number), (0, 1));
        assert_eq!(special.tmdb_id, Some(153869));
    }

    #[test]
    fn test_upstream_s20_year_misparse_and_ep_regex_safety() {
        // 1. 左侧 S20E19 与右侧文件名年份 2019 撞号 -> 拦截误标，不落成 S20E19
        let s20 = parse_strm_line(
            "115/电视剧/中国/2010s/致我们暖暖的小时光 (2019)/{tmdb-88548}/致我们暖暖的小时光.2019.S20E19.1080p.strm#http://127.0.0.1:5678/d/小时光/致我们暖暖的小时光.Put.Your.Head.on.My.Shoulder.2019.Bonus.1080p.mp4",
        )
        .unwrap();
        assert_eq!(s20.season_number, 0);
        assert_eq!(s20.episode_number, 1);

        // 2. 即使上游顺手建了 Season 20 子目录，撞号年份 2017 也不得回填为 S20
        let s20_dir = parse_strm_line(
            "115/电视剧/日本/2010s/哥哥太爱我了怎么办 (2017)/{tmdb-78544}/Season 20/哥哥太爱我了怎么办.2017.S20E17.strm#http://127.0.0.1:5678/d/哥哥/2017 哥哥太爱我了怎么办-电影版.mp4",
        )
        .unwrap();
        assert_eq!(s20_dir.season_number, 0);
        assert_eq!(s20_dir.clean_title, "哥哥太爱我了怎么办-电影版");
        assert_eq!(s20_dir.tmdb_id, None);

        // 3. EP001 正确识别为 E01
        let ep_rec = parse_strm_line(
            "动漫/儿童/米老鼠和唐老鸭 (1986)/米老鼠和唐老鸭EP001.strm#http://127.0.0.1:5678/d/米老鼠/米老鼠和唐老鸭EP001.mp4",
        )
        .unwrap();
        assert_eq!(ep_rec.inferred_media_type, "tv");
        assert_eq!(ep_rec.season_number, 1);
        assert_eq!(ep_rec.episode_number, 1);

        // 4. 电影合集原盘 "最佳拍档1-5集" 不得误判为电视剧
        let movie_iso = parse_strm_line(
            "ISO/电影/香港/1980s/最佳拍档 (1982)/{tmdb-2644}/最佳拍档.strm#http://127.0.0.1:5678/d/ISO/[最佳拍档1-5集 Aces Go Places1-5 1982-1989]最佳拍档1 1982.iso",
        )
        .unwrap();
        assert_eq!(movie_iso.inferred_media_type, "movie");
        assert_eq!(movie_iso.season_number, 0);
        assert_eq!(movie_iso.episode_number, 1);
    }

    #[test]
    fn test_multi_tmdb_collection_refinement_and_tv_guard() {
        // 1. 迪士尼动画/国语版/{tmdb-xxx}（合集在祖父层 + 父层为国语版）-> 直接从文件名取片名
        let disney = parse_strm_line(
            "动漫/【合集】迪士尼动画/国语版/{tmdb-10681}/WALL.E.2008.1080p.strm#http://127.0.0.1:5678/d/迪士尼/WALL.E.2008.1080p.mkv",
        )
        .unwrap();
        assert_eq!(disney.clean_title, "WALL E");
        assert_eq!(disney.year, Some(2008));

        // 2. 无关键词但下辖 >=2 个不同纯 {tmdb-xxx} 的非剧集合集 -> 批量 Pass 自动回填片名
        let mut records = vec![
            parse_strm_line(
                "纪录片/音乐，艺术与设计/诗画中国/{tmdb-1001}/诗画中国之山水.2022.strm#http://127.0.0.1:5678/d/doc/诗画中国之山水.2022.mp4",
            )
            .unwrap(),
            parse_strm_line(
                "纪录片/音乐，艺术与设计/诗画中国/{tmdb-1002}/诗画中国之花鸟.2023.strm#http://127.0.0.1:5678/d/doc/诗画中国之花鸟.2023.mp4",
            )
            .unwrap(),
            // 剧集 Season 1 下多 tmdb 不得被拆成合集
            parse_strm_line(
                "电视剧/韩国/密会 (2014)/Season 1/{tmdb-2001}/S01E01.strm#http://127.0.0.1:5678/d/密会/S01E01.mkv",
            )
            .unwrap(),
            parse_strm_line(
                "电视剧/韩国/密会 (2014)/Season 1/{tmdb-2002}/S01E02.strm#http://127.0.0.1:5678/d/密会/S01E02.mkv",
            )
            .unwrap(),
        ];
        refine_multi_tmdb_collection_titles(&mut records);
        assert_eq!(records[0].clean_title, "诗画中国之山水");
        assert_eq!(records[0].year, Some(2022));
        assert_eq!(records[1].clean_title, "诗画中国之花鸟");
        assert_eq!(records[1].year, Some(2023));
        assert_eq!(records[2].clean_title, "密会");
        assert_eq!(records[3].clean_title, "密会");

        // 3. 泛词拦截校验
        assert!(is_generic_non_title("Specials"));
        assert!(is_generic_non_title("Special"));
        assert!(is_generic_non_title("国语版"));
        assert!(is_generic_non_title("第一季"));
        assert!(is_generic_non_title("Season 5"));
        assert!(!is_generic_non_title("豪斯医生"));
    }
}
