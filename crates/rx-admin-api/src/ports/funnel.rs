use super::staging::Promote;
use crate::AdminResult;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

#[async_trait]
pub trait AdminFunnelPort: Send + Sync {
    async fn status(&self) -> AdminResult<Value>;
    async fn browse(&self, query: BrowseQuery) -> AdminResult<Value>;
    async fn promote_local(&self, id: i64, body: Promote) -> AdminResult<Value>;
    async fn ignore(&self, id: i64) -> AdminResult<Value>;
    async fn archive(&self, body: Archive) -> AdminResult<Value>;
}

#[derive(Deserialize)]
pub struct BrowseQuery {
    pub parent_id: Option<i64>,
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct Archive {
    pub limit: Option<i64>,
}
