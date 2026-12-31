use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    #[default]
    XiaoyaStrm,
    P115Share,
    P115Drive,
    OpenList,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaWork {
    pub id: i64,
    pub title: String,
    pub original_title: Option<String>,
    pub sort_title: Option<String>,
    pub media_type: String,
    pub category: String,
    pub year: Option<i32>,
    pub tmdb_id: Option<i32>,
    pub external_id: Option<String>,
    pub metadata_source: String,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub rating: f32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaWorkDetails {
    pub work_id: i64,
    pub overview: Option<String>,
    pub tmdb_metadata: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkSeason {
    pub work_id: i64,
    pub season_number: i32,
    pub episode_count: i32,
    pub name: Option<String>,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    pub air_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkEpisode {
    pub work_id: i64,
    pub season_number: i32,
    pub episode_number: i32,
    pub title: Option<String>,
    pub overview: Option<String>,
    pub still_path: Option<String>,
    pub air_date: Option<String>,
    pub runtime: i32,
    pub meta_incomplete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncFolder {
    pub id: i64,
    pub work_id: Option<i64>,
    pub dir_key: i64,
    pub content_hash: i64,
    pub root_dir: String,
    pub raw_folder_name: String,
    pub clean_title: String,
    pub inferred_media_type: String,
    pub category: String,
    pub year: Option<i32>,
    pub parsed_tmdb_id: Option<i32>,
    pub parsed_imdb_id: Option<String>,
    pub scrape_state: String,
    pub parse_confidence: i16,
    pub match_tier: i16,
    pub episodes_unresolved: bool,
    pub is_locked: bool,
    pub is_ignored: bool,
    #[serde(default)]
    pub source_provider: ProviderKind,
    #[serde(default)]
    pub provider_meta_json: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaSource {
    pub id: i64,
    pub folder_id: i64,
    pub path: String,
    pub path_hash: i64,
    pub sub_dir: String,
    pub file_name: String,
    pub container: String,
    pub file_size_bytes: Option<i64>,
    pub season_number: i32,
    pub episode_number: i32,
    pub priority_score: i16,
    pub priority_override: Option<i16>,
    pub version_tag: String,
    pub version_flags: i32,
    pub subtitles: Vec<String>,
    #[serde(default)]
    pub source_provider: ProviderKind,
    #[serde(default)]
    pub provider_meta_json: Value,
}
