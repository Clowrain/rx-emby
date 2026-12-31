use super::Page;
use crate::{
    models::{AccessToken, PlayHistory, User},
    Result,
};
use async_trait::async_trait;

#[async_trait]
pub trait UserRepo: Send + Sync {
    async fn get_user(&self, id: &str) -> Result<Option<User>>;
    async fn find_user_by_name(&self, username: &str) -> Result<Option<User>>;
    async fn get_access_token(&self, token: &str) -> Result<Option<AccessToken>>;
    async fn save_access_token(&self, token: &AccessToken) -> Result<()>;
    async fn revoke_access_token(&self, token: &str) -> Result<()>;
}

#[async_trait]
pub trait PlayHistoryRepo: Send + Sync {
    async fn list_history(&self, user_id: &str, page: Page) -> Result<Vec<PlayHistory>>;
    async fn save_history(&self, history: &PlayHistory) -> Result<()>;
}

#[async_trait]
pub trait ConfigRepo: Send + Sync {
    async fn get_config(&self, key: &str) -> Result<Option<String>>;
    async fn set_config(&self, key: &str, value: &str) -> Result<()>;
}
