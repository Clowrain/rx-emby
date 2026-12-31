use crate::AdminResult;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

#[async_trait]
pub trait AdminMediaPort: Send + Sync {
    async fn list(&self, query: MediaQuery) -> AdminResult<Value>;
    async fn detail(&self, id: i64) -> AdminResult<Value>;
    async fn ignore(&self, id: i64, body: Ignore) -> AdminResult<Value>;
    async fn update_metadata(&self, id: i64, body: UpdateMetadata) -> AdminResult<Value>;
    async fn unbind_tmdb(&self, id: i64, body: Unbind) -> AdminResult<Value>;
    async fn prewarm_directories(&self, work: i64) -> AdminResult<Value>;
    async fn split_episodes(&self, work: i64, body: SplitEpisodes) -> AdminResult<Value>;
    async fn adjust_episodes(&self, work: i64, body: EpisodeAdjustment) -> AdminResult<Value>;
    async fn preview_reparse(&self, work: i64) -> AdminResult<Value>;
    async fn apply_reparse(&self, work: i64, body: ApplyReparse) -> AdminResult<Value>;
    async fn cleanup_cache(&self) -> AdminResult<Value>;
    async fn folder_priority(&self, id: i64, body: FolderPriority) -> AdminResult<Value>;
    async fn file_priority(&self, id: i64, body: FilePriority) -> AdminResult<Value>;
    async fn update_episode(&self, id: i64, body: UpdateEpisode) -> AdminResult<Value>;
}

#[derive(Deserialize)]
pub struct MediaQuery {
    pub keyword: Option<String>,
    pub category: Option<String>,
    pub media_type: Option<String>,
    pub vlib_id: Option<i64>,
    pub sort_by: Option<String>,
    pub sort_order: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct Ignore {
    pub ignore: bool,
}

#[derive(Deserialize)]
pub struct FolderPriority {
    pub priority_boost: i32,
}

#[derive(Deserialize)]
pub struct FilePriority {
    pub priority_override: Option<i32>,
}

#[derive(Deserialize)]
pub struct UpdateMetadata {
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub media_type: String,
    pub category: String,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub genres: Option<Vec<String>>,
    pub countries: Option<Vec<String>>,
    pub networks: Option<Vec<String>>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub is_locked: Option<bool>,
    pub detach_tmdb: Option<bool>,
}

#[derive(Deserialize)]
pub struct Unbind {
    #[serde(default)]
    pub reset_to_staging: bool,
}

#[derive(Clone, Deserialize)]
pub struct EpisodeNumber {
    pub season_number: i32,
    pub episode_number: i32,
}

#[derive(Deserialize)]
pub struct UpdateEpisode {
    #[serde(flatten)]
    pub number: EpisodeNumber,
    pub episode_title: Option<String>,
    pub convert_to_tv: Option<bool>,
}

#[derive(Deserialize)]
pub struct EpisodeChange {
    pub file_id: i64,
    #[serde(flatten)]
    pub number: EpisodeNumber,
    pub version_tag: Option<String>,
    pub priority_score: Option<i32>,
}

#[derive(Deserialize)]
pub struct SplitEpisodes {
    pub file_ids: Vec<i64>,
    pub season_number: Option<i32>,
    pub start_episode: Option<i32>,
}

#[derive(Deserialize)]
pub struct ApplyReparse {
    pub convert_to_tv: Option<bool>,
    pub items: Vec<EpisodeChange>,
}

#[derive(Deserialize)]
pub struct EpisodeAdjustment {
    pub folder_id: Option<i64>,
    pub season_override: Option<i32>,
    pub episode_offset: Option<i32>,
    #[serde(default)]
    pub remember_rule: bool,
    #[serde(default)]
    pub preview: bool,
}
