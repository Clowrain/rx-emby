use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogTitle {
    pub id: i64,
    pub source: String,
    pub tmdb_id: Option<i32>,
    pub imdb_id: Option<String>,
    pub media_type: String,
    pub title: String,
    pub norm_title: String,
    pub year: Option<i32>,
    pub popularity: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecognitionKey {
    pub cache_kind: String,
    pub lookup_key: String,
    pub media_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecognitionRecord {
    pub key: RecognitionKey,
    pub work_id: Option<i64>,
    pub tmdb_id: Option<i32>,
    pub year: Option<i32>,
    pub season_override: Option<i32>,
    pub episode_offset: Option<i32>,
    pub metadata_source: Option<String>,
    pub external_id: Option<String>,
    pub payload: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowseNode {
    pub node_id: i64,
    pub parent_id: i64,
    pub node_kind: i16,
    pub name: String,
    pub full_path: String,
    pub folder_id: Option<i64>,
    pub work_id: Option<i64>,
    pub child_dir_count: i32,
    pub file_count: i32,
    pub updated_at: DateTime<Utc>,
}
