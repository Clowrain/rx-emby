use crate::{
    BrowseRequest, BrowseResponse, PlaybackRequest, PlaybackResponse, VaultRequest, VaultResponse,
};
use async_trait::async_trait;
use rx_core::Result;

#[async_trait]
pub trait PlaybackResolver: Send + Sync {
    async fn resolve_playback(&self, request: &PlaybackRequest) -> Result<PlaybackResponse>;
}

#[async_trait]
pub trait ShareBrowsable: Send + Sync {
    async fn browse_share(&self, request: &BrowseRequest) -> Result<BrowseResponse>;
}

#[async_trait]
pub trait VaultCapable: Send + Sync {
    async fn save_to_vault(&self, request: &VaultRequest) -> Result<VaultResponse>;
}
