use crate::AdminResult;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

#[async_trait]
pub trait AdminUsersPort: Send + Sync {
    async fn list(&self) -> AdminResult<Value>;
    async fn save(&self, body: SaveUser) -> AdminResult<Value>;
    async fn remove(&self, id: String) -> AdminResult<Value>;
    async fn revoke(&self, id: String) -> AdminResult<Value>;
}

#[derive(Deserialize)]
pub struct SaveUser {
    pub id: Option<String>,
    pub username: String,
    pub password: Option<String>,
    #[serde(default)]
    pub is_admin: bool,
    pub can_download: Option<bool>,
    pub allowed_categories: Option<Vec<String>>,
    pub hidden_views: Option<Vec<String>>,
}
