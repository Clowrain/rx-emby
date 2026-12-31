use rx_core::models::ProviderKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    /// 提取出的 TMDB ID
    pub tmdb_id: Option<i32>,
    /// 季号 (电影为 0)
    pub season_number: i32,
    /// 集号 (电影为 1)
    pub episode_number: i32,
    /// 剥离域名与 sign 后的纯净逻辑路径
    pub alist_path: String,
    /// alist_path 的 64 位 xxh3 哈希
    pub path_hash: i64,
    /// 真实视频文件名
    pub file_name: String,
    /// 封装格式 (mkv / mp4 等)
    pub container: String,
    /// 清洗或兜底生成的版本标签
    pub version_tag: String,
    /// 多版本排序权重 (4K/DV > 1080p > 未知)
    pub priority_score: i32,
    /// 左侧逻辑路径是否带有 刮削失败/ 等噪声前缀
    pub has_noise_prefix: bool,
    /// 检测到不可自动消解的互斥外部 ID 冲突
    pub external_id_conflict: bool,
    /// 来源提供方标识（默认 XiaoyaStrm，支持 115 / OpenList 等多源）
    pub source_provider: ProviderKind,
    /// 来源扩展元数据
    pub provider_meta_json: Value,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct RecognizerOptions {
    pub path_include_prefixes: String,
    pub path_exclude_prefixes: String,
    pub filename_exclude_patterns: String,
    pub ignore_left_path: bool,
    pub custom_recognition_words: String,
    pub special_mode: String,
    pub source_provider: ProviderKind,
}

impl Default for RecognizerOptions {
    fn default() -> Self {
        Self {
            path_include_prefixes: String::new(),
            path_exclude_prefixes: String::new(),
            filename_exclude_patterns: "sample,trailer,preview,ncop,nced,menu".into(),
            ignore_left_path: true,
            custom_recognition_words: String::new(),
            special_mode: "season0".into(),
            source_provider: ProviderKind::XiaoyaStrm,
        }
    }
}

impl From<&rx_core::config::SyncSection> for RecognizerOptions {
    fn from(section: &rx_core::config::SyncSection) -> Self {
        Self {
            path_include_prefixes: section.path_include_prefixes.clone(),
            path_exclude_prefixes: section.path_exclude_prefixes.clone(),
            filename_exclude_patterns: section.filename_exclude_patterns.clone(),
            ignore_left_path: section.ignore_left_path,
            custom_recognition_words: section.custom_recognition_words.clone(),
            special_mode: section.special_mode.clone(),
            source_provider: ProviderKind::XiaoyaStrm,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManualReparseSuggestion {
    pub season_number: i32,
    pub episode_number: i32,
    pub version_tag: String,
    pub priority_score: i32,
    pub detected_rule: String,
}
