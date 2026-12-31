use crate::{CatalogRepo, ImageBackend, PlaylistRepo, SystemBackend, UserDataRepo};
use async_trait::async_trait;
use rx_core::{
    config::ServerSection,
    models::{AccessToken, User},
    repo::{MediaRepo, SyncRepo, UserRepo},
    session_hub::SessionHub,
};
use rx_provider::ProviderRegistry;
use serde_json::{Map, Value};
use std::{net::IpAddr, sync::Arc};
use tokio_util::sync::CancellationToken;

pub struct EmbyApiState {
    pub media: Arc<dyn MediaRepo>,
    pub folders: Arc<dyn SyncRepo>,
    pub users: Arc<dyn UserRepo>,
    pub accounts: Arc<dyn AccountBackend>,
    pub catalog: Arc<dyn CatalogRepo>,
    pub user_data: Arc<dyn UserDataRepo>,
    pub playlists: Arc<dyn PlaylistRepo>,
    pub providers: Arc<ProviderRegistry>,
    pub indexed_path_provider: rx_core::models::ProviderKind,
    pub session_hub: Arc<SessionHub>,
    pub sessions: crate::SessionStore,
    pub client_capabilities: rx_core::cache::Cache<String, Value>,
    pub config: ServerSection,
    pub images: Arc<dyn ImageBackend>,
    pub system: Arc<dyn SystemBackend>,
    pub shutdown: CancellationToken,
}

impl EmbyApiState {
    pub async fn disconnect_tokens(&self, tokens: &[String]) {
        self.session_hub.disconnect_tokens(tokens);
        for token in tokens {
            self.client_capabilities.invalidate(token).await;
        }
    }
}

pub struct PublicUser {
    pub id: String,
    pub name: String,
    pub has_password: bool,
}

pub struct LoginRequest<'a> {
    pub username: &'a str,
    pub password: &'a str,
    pub client_ip: Option<IpAddr>,
    pub device_id: &'a str,
    pub device_name: &'a str,
    pub client_name: &'a str,
}

pub enum LoginResult {
    Accepted(Box<AuthenticatedAccount>),
    InvalidCredentials,
    RateLimited,
}

pub struct AuthenticatedAccount {
    pub user: User,
    pub access: AccessToken,
    pub revoked_tokens: Vec<String>,
}

#[async_trait]
pub trait AccountBackend: Send + Sync {
    /// Applies login throttling and rotates the device token in the same transaction.
    async fn login(&self, request: LoginRequest<'_>) -> rx_core::Result<LoginResult>;
    async fn public_users(&self) -> rx_core::Result<Vec<PublicUser>>;
    async fn has_password(&self, user_id: &str) -> rx_core::Result<bool>;
    /// Atomically merges top-level fields and enforces the merged configuration size limit.
    async fn merge_configuration(
        &self,
        user_id: &str,
        fields: Map<String, Value>,
    ) -> rx_core::Result<()>;
    /// Binds an anonymous token to a device without allowing an existing binding to change.
    async fn bind_anonymous_device(&self, token: &str, device_id: &str) -> rx_core::Result<()>;
    /// Updates last-use time only when it is at least five minutes old.
    async fn touch_token(&self, token: &str) -> rx_core::Result<()>;
    async fn display_preferences(
        &self,
        user_id: &str,
        client: &str,
        id: &str,
    ) -> rx_core::Result<Option<Value>>;
    async fn save_display_preferences(
        &self,
        user_id: &str,
        client: &str,
        id: &str,
        preferences: &Value,
    ) -> rx_core::Result<()>;
}
