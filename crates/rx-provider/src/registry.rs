use crate::{
    BrowseRequest, BrowseResponse, PlaybackRequest, PlaybackResolver, PlaybackResponse,
    ProviderKind, ShareBrowsable, SourceLocation, VaultCapable, VaultRequest, VaultResponse,
};
use chrono::Utc;
use moka::Expiry;
use rx_core::{
    cache::{Cache, Singleflight},
    Error, Result,
};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

pub struct ProviderRegistry {
    playback: HashMap<ProviderKind, Arc<dyn PlaybackResolver>>,
    shares: HashMap<ProviderKind, Arc<dyn ShareBrowsable>>,
    vaults: HashMap<ProviderKind, Arc<dyn VaultCapable>>,
    direct_urls: Cache<PlaybackKey, PlaybackResponse>,
    path_locks: Singleflight<PathKey>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct PathKey {
    provider: ProviderKind,
    scope: String,
    path: String,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct PlaybackKey {
    path: PathKey,
    user_agent: String,
}

impl ProviderRegistry {
    pub fn new(cache_capacity: u64, direct_url_ttl: Duration) -> Self {
        Self {
            playback: HashMap::new(),
            shares: HashMap::new(),
            vaults: HashMap::new(),
            direct_urls: Cache::builder()
                .max_capacity(cache_capacity)
                .time_to_live(direct_url_ttl)
                .expire_after(DirectUrlExpiry)
                .build(),
            path_locks: Singleflight::default(),
        }
    }

    pub fn register_playback(&mut self, kind: ProviderKind, resolver: Arc<dyn PlaybackResolver>) {
        if self.playback.insert(kind, resolver).is_some() {
            self.direct_urls.invalidate_all();
        }
    }

    pub fn register_share_browser(&mut self, kind: ProviderKind, browser: Arc<dyn ShareBrowsable>) {
        self.shares.insert(kind, browser);
    }

    pub fn register_vault(&mut self, kind: ProviderKind, vault: Arc<dyn VaultCapable>) {
        self.vaults.insert(kind, vault);
    }

    pub async fn resolve_playback(&self, request: &PlaybackRequest) -> Result<PlaybackResponse> {
        let path = PathKey::from(&request.source);
        let key = PlaybackKey {
            path: path.clone(),
            user_agent: request.user_agent.clone(),
        };
        if let Some(response) = self.direct_urls.get(&key).await {
            return Ok(response);
        }

        let resolver = self
            .playback
            .get(&path.provider)
            .ok_or(Error::UnsupportedCapability {
                provider: path.provider,
                capability: "playback",
            })?;

        // 同一资源的不同 UA 共用路径锁，避免并行触发上游转存。
        self.path_locks
            .run(path, async {
                if let Some(response) = self.direct_urls.get(&key).await {
                    return Ok(response);
                }
                let response = resolver.resolve_playback(request).await?;
                self.direct_urls.insert(key, response.clone()).await;
                Ok(response)
            })
            .await
    }

    pub async fn browse_share(&self, request: &BrowseRequest) -> Result<BrowseResponse> {
        let provider = request.directory.source_provider;
        self.shares
            .get(&provider)
            .ok_or(Error::UnsupportedCapability {
                provider,
                capability: "share browsing",
            })?
            .browse_share(request)
            .await
    }

    pub async fn save_to_vault(&self, request: &VaultRequest) -> Result<VaultResponse> {
        let provider = request.destination.source_provider;
        self.vaults
            .get(&provider)
            .ok_or(Error::UnsupportedCapability {
                provider,
                capability: "vault",
            })?
            .save_to_vault(request)
            .await
    }
}

impl From<&SourceLocation> for PathKey {
    fn from(source: &SourceLocation) -> Self {
        Self {
            provider: source.source_provider,
            scope: source.scope.clone(),
            path: source.path.clone(),
        }
    }
}

struct DirectUrlExpiry;

impl Expiry<PlaybackKey, PlaybackResponse> for DirectUrlExpiry {
    fn expire_after_create(
        &self,
        _key: &PlaybackKey,
        response: &PlaybackResponse,
        _created_at: Instant,
    ) -> Option<Duration> {
        response.expires_at.as_ref().map(|expires_at| {
            expires_at
                .signed_duration_since(Utc::now())
                .to_std()
                .unwrap_or_default()
        })
    }
}
