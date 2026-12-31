use super::media::Ignore;
use crate::AdminResult;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

#[async_trait]
pub trait AdminStagingPort: Send + Sync {
    async fn list(&self, query: StagingQuery) -> AdminResult<Value>;
    async fn files(&self, id: i64) -> AdminResult<Value>;
    async fn promote(&self, id: i64, body: Promote) -> AdminResult<Value>;
    async fn ignore(&self, id: i64, body: Ignore) -> AdminResult<Value>;
    async fn pause(&self, id: i64, body: Pause) -> AdminResult<Value>;
    async fn retry_failed(&self) -> AdminResult<Value>;
    async fn pause_batch(&self, body: PauseBatch) -> AdminResult<Value>;
    async fn scrape_status(&self) -> AdminResult<Value>;
    async fn split(&self, id: i64) -> AdminResult<Value>;
    async fn convert_local(&self, id: i64) -> AdminResult<Value>;
    async fn convert_batch(&self, body: ConvertBatch) -> AdminResult<Value>;
}

#[derive(Default, Deserialize)]
pub struct Promote {
    pub tmdb_id: Option<i64>,
    pub media_type: Option<String>,
    pub title: Option<String>,
    pub category: Option<String>,
}

#[derive(Deserialize)]
pub struct ConvertBatch {
    pub folder_ids: Vec<i64>,
}

#[derive(Deserialize)]
pub struct StagingQuery {
    pub scrape_state: Option<String>,
    pub is_ignored: Option<bool>,
    pub category: Option<String>,
    pub keyword: Option<String>,
    pub reason_kind: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct Pause {
    pub paused: bool,
}

#[derive(Deserialize)]
pub struct PauseBatch {
    pub folder_ids: Vec<i64>,
    pub paused: bool,
}
