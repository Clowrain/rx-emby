use crate::AdminResult;
use async_trait::async_trait;
use rx_core::models::{SubscriptionKind, SubscriptionPatch, VaultMode};
use serde::Deserialize;
use serde_json::Value;

#[async_trait]
pub trait AdminIngestPort: Send + Sync {
    async fn status(&self) -> AdminResult<Value>;
    async fn subscriptions(&self) -> AdminResult<Value>;
    async fn create_subscription(&self, body: CreateSubscription) -> AdminResult<Value>;
    async fn update_subscription(&self, id: i64, patch: SubscriptionPatch) -> AdminResult<Value>;
    async fn delete_subscription(&self, id: i64) -> AdminResult<Value>;
    async fn run_subscription(&self, id: i64) -> AdminResult<Value>;
    async fn channels(&self) -> AdminResult<Value>;
    async fn create_channel(&self, body: CreateChannel) -> AdminResult<Value>;
    async fn delete_channel(&self, id: i64) -> AdminResult<Value>;
    async fn search(&self, body: SearchRequest) -> AdminResult<Value>;
    async fn enqueue(&self, body: EnqueueRequest) -> AdminResult<Value>;
}

#[derive(Deserialize)]
pub struct CreateSubscription {
    pub kind: SubscriptionKind,
    pub title: String,
    pub tmdb_id: Option<i32>,
    pub media_type: Option<String>,
    pub query: Option<String>,
    pub vault_mode: VaultMode,
    #[serde(default)]
    pub quality_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
}

#[derive(Deserialize)]
pub struct CreateChannel {
    pub chat_id: String,
    pub name: String,
    #[serde(default)]
    pub include_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
    pub vault_mode: VaultMode,
}

#[derive(Deserialize)]
pub struct SearchRequest {
    pub query: String,
    pub provider: Option<String>,
}

#[derive(Deserialize)]
pub struct EnqueueRequest {
    pub url: String,
    pub mode: VaultMode,
    pub receive_code: Option<String>,
}
