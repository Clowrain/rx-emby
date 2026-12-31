use crate::AdminResult;
use async_trait::async_trait;
use rx_core::models::VaultMode;
use serde::Deserialize;
use serde_json::Value;

#[async_trait]
pub trait AdminP115Port: Send + Sync {
    async fn status(&self) -> AdminResult<Value>;
    async fn tasks(&self, query: TaskQuery) -> AdminResult<Value>;
    async fn import(&self, body: ImportRequest) -> AdminResult<Value>;
    async fn events(&self, id: i64) -> AdminResult<Value>;
    async fn retry(&self, id: i64, body: RetryRequest) -> AdminResult<Value>;
    async fn cancel(&self, id: i64) -> AdminResult<Value>;
}

#[derive(Deserialize)]
pub struct TaskQuery {
    pub stage: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Deserialize)]
pub struct RetryRequest {
    #[serde(default)]
    pub force: bool,
}

#[derive(Deserialize)]
pub struct ImportRequest {
    pub urls: Vec<String>,
    pub mode: VaultMode,
    pub receive_code: Option<String>,
}
