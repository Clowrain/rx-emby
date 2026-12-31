use crate::AdminResult;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[async_trait]
pub trait AdminSystemPort: Send + Sync {
    async fn check_health(&self) -> AdminResult<()>;
    async fn overview(&self) -> AdminResult<Value>;
    async fn resources(&self) -> AdminResult<Value>;
    async fn sample_resources(&self) -> AdminResult<Value>;
    async fn cache_stats(&self) -> AdminResult<Value>;
    async fn evict_cache(&self) -> AdminResult<Value>;
    async fn sync_logs(&self) -> AdminResult<Value>;
    async fn trigger_sync(&self) -> AdminResult<Value>;
    async fn reparse(&self) -> AdminResult<Value>;
    async fn configs(&self) -> AdminResult<Value>;
    async fn update_configs(&self, body: UpdateConfigs) -> AdminResult<Value>;
    async fn reveal_config(&self, body: RevealConfig) -> AdminResult<Value>;
}

#[derive(Deserialize)]
pub struct RevealConfig {
    pub config_key: String,
}

#[derive(Deserialize)]
pub struct UpdateConfigs {
    pub updates: BTreeMap<String, String>,
}
