mod client;
mod download;
mod link;
mod playback;
mod share;
mod types;
mod vault;

use rx_core::{config::P115Section, repo::VaultRepo, Result};
use std::sync::Arc;

pub use client::{P115Account, P115Client, P115Error, P115RiskSignal};
pub use link::{normalize_offline_url, parse_share_link, P115ShareLink};
pub use types::{OfflineTaskStatus, ShareHealth, ShareMediaFile, ShareMediaFiles};

pub struct P115Provider {
    client: P115Client,
    playback: playback::PlaybackCache,
    vault_repo: Arc<dyn VaultRepo>,
    delete_lock: tokio::sync::Mutex<()>,
}

impl P115Provider {
    pub fn new(config: P115Section, vault_repo: Arc<dyn VaultRepo>) -> Result<Self> {
        let playback = playback::PlaybackCache::new(config.temp_file_ttl_sec);
        Ok(Self {
            client: P115Client::new(config)?,
            playback,
            vault_repo,
            delete_lock: tokio::sync::Mutex::new(()),
        })
    }

    pub fn client(&self) -> &P115Client {
        &self.client
    }
}
