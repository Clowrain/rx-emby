use crate::{
    auth::XiaoyaError,
    client::XiaoyaClient,
    sign::{effective_user_agent, is_internal_alist_redirect, is_ua_bound_cdn_url},
    subtitle::SubtitleFetchResult,
};
use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use rx_core::{
    cache::{Cache, Singleflight},
    Error, Result,
};
use rx_provider::{PlaybackRequest, PlaybackResolver, PlaybackResponse, ProviderKind};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tracing::{debug, info, warn};
use url::Url;
use xxhash_rust::xxh3::xxh3_64;

const SIGNED_D_FALLBACK_EXPIRE_SEC: u64 = 14_400;
const DIRECT_URL_CACHE_CAPACITY: u64 = 20_000;

#[derive(Debug, Clone)]
pub struct ResolvedPlayback {
    pub url: Url,
    pub file_size_bytes: Option<i64>,
    pub source: &'static str,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
struct CachedDirectUrl {
    url: String,
    file_size_bytes: Option<i64>,
    source: &'static str,
}

pub struct XiaoyaPlaybackResolver {
    client: Arc<XiaoyaClient>,
    direct_urls: Cache<String, CachedDirectUrl>,
    ua_agnostic_urls: Cache<i64, CachedDirectUrl>,
    path_locks: Singleflight<i64>,
}

impl XiaoyaPlaybackResolver {
    pub fn new(client: Arc<XiaoyaClient>) -> Self {
        let ttl_sec = client.config().direct_url_ttl_sec;
        let ttl = Duration::from_secs(ttl_sec.max(1));
        Self {
            client,
            direct_urls: Cache::builder()
                .max_capacity(DIRECT_URL_CACHE_CAPACITY)
                .time_to_live(ttl)
                .build(),
            ua_agnostic_urls: Cache::builder()
                .max_capacity(DIRECT_URL_CACHE_CAPACITY)
                .time_to_live(ttl)
                .build(),
            path_locks: Singleflight::default(),
        }
    }

    pub fn client(&self) -> &Arc<XiaoyaClient> {
        &self.client
    }

    pub async fn run_pending_tasks(&self) {
        self.direct_urls.run_pending_tasks().await;
        self.ua_agnostic_urls.run_pending_tasks().await;
        self.client.run_pending_tasks().await;
    }

    pub async fn resolve_path(
        &self,
        path_hash: i64,
        alist_path: &str,
        client_ua: &str,
    ) -> Result<ResolvedPlayback> {
        let effective_ua = effective_user_agent(client_ua);
        let cache_key = format!("{path_hash}:{effective_ua}");

        if let Some(cached) = self.lookup_cached_before_lock(&cache_key, path_hash).await {
            return self.to_resolved(cached);
        }

        // 同一路径的不同 UA 串行换链，避免并发触发小雅/ali2115 转存锁冲突。
        let resolved = self
            .path_locks
            .run(path_hash, async {
                if let Some(cached) = self.lookup_cached_after_lock(&cache_key, path_hash).await {
                    return Ok(cached);
                }
                let full_path = self.client.build_full_path(alist_path);
                let fetched = self
                    .direct_urls
                    .try_get_with(cache_key, async {
                        self.fetch_direct_url(&full_path, effective_ua).await
                    })
                    .await
                    .map_err(|err| {
                        Error::Provider(Box::new(XiaoyaError::Message(err.to_string())))
                    })?;

                self.record_ua_agnostic_if_eligible(path_hash, &full_path, &fetched)
                    .await;
                Ok::<CachedDirectUrl, Error>(fetched)
            })
            .await?;

        self.to_resolved(resolved)
    }

    pub async fn fetch_subtitle_by_path(
        &self,
        alist_path: &str,
        client_ua: &str,
        head_only: bool,
    ) -> Result<SubtitleFetchResult> {
        let path_hash = xxh3_64(alist_path.as_bytes()) as i64;
        let resolved = self.resolve_path(path_hash, alist_path, client_ua).await?;
        let effective_ua = effective_user_agent(client_ua);
        self.client
            .fetch_subtitle(resolved.url.as_str(), effective_ua, head_only)
            .await
    }

    async fn lookup_cached_before_lock(
        &self,
        cache_key: &str,
        path_hash: i64,
    ) -> Option<CachedDirectUrl> {
        if let Some(cached) = self.direct_urls.get(cache_key).await {
            log_cache_hit("DirectURL HIT", path_hash, "命中精确 UA 直链缓存");
            return Some(cached);
        }
        let agnostic = self.ua_agnostic_urls.get(&path_hash).await?;
        log_cache_hit(
            "DirectURL UA-Agnostic HIT",
            path_hash,
            "跨 UA 命中免校验网盘直链缓存",
        );
        Some(agnostic)
    }

    async fn lookup_cached_after_lock(
        &self,
        cache_key: &str,
        path_hash: i64,
    ) -> Option<CachedDirectUrl> {
        if let Some(cached) = self.direct_urls.get(cache_key).await {
            return Some(cached);
        }
        let agnostic = self.ua_agnostic_urls.get(&path_hash).await?;
        log_cache_hit(
            "DirectURL Post-Lock HIT",
            path_hash,
            "等待预热锁后直接复用直链",
        );
        Some(agnostic)
    }

    async fn fetch_direct_url(
        &self,
        full_path: &str,
        effective_ua: &str,
    ) -> Result<CachedDirectUrl> {
        let total_start = Instant::now();
        let d_redirect = match self.client.resolve_d_redirect(full_path, effective_ua).await {
            Ok(res) => res,
            Err(err) => {
                warn!(
                    "[AList /d/ 失败] path={} | err={}，回退 /api/fs/get",
                    full_path, err
                );
                None
            }
        };

        let cached = if let Some(redirect_url) = d_redirect {
            CachedDirectUrl {
                url: redirect_url,
                file_size_bytes: None,
                source: "d_302",
            }
        } else {
            self.fallback_fs_get(full_path, effective_ua).await?
        };

        let target_host = Url::parse(&cached.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| "-".to_string());
        info!(
            "[DirectURL FETCH] source={} | target_host={} | path={} | 换链总耗时={}ms",
            cached.source,
            target_host,
            full_path,
            total_start.elapsed().as_millis()
        );
        Ok(cached)
    }

    async fn fallback_fs_get(
        &self,
        full_path: &str,
        effective_ua: &str,
    ) -> Result<CachedDirectUrl> {
        let fs_data = self.client.fs_get(full_path, effective_ua).await?;
        let file_size_bytes = (fs_data.size > 0).then_some(fs_data.size);
        match fs_data.raw_url.filter(|u| !u.trim().is_empty()) {
            Some(raw_url) => Ok(CachedDirectUrl {
                url: raw_url,
                file_size_bytes,
                source: "fs_get_raw_url",
            }),
            None => {
                let token = self.client.token(false).await?;
                let signed_url =
                    self.client
                        .signed_d_url(full_path, &token, SIGNED_D_FALLBACK_EXPIRE_SEC)?;
                Ok(CachedDirectUrl {
                    url: signed_url,
                    file_size_bytes,
                    source: "fs_get_signed_d",
                })
            }
        }
    }

    async fn record_ua_agnostic_if_eligible(
        &self,
        path_hash: i64,
        full_path: &str,
        fetched: &CachedDirectUrl,
    ) {
        let cfg = self.client.config();
        if is_internal_alist_redirect(&cfg.base_url, &fetched.url) {
            let target_host = Url::parse(&fetched.url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_else(|| "-".to_string());
            warn!(
                "[DirectURL Internal] 最终直链仍指向内网地址 (target_host={})，公网客户端可能无法直接播放 | path={}",
                target_host, full_path
            );
        } else if !is_ua_bound_cdn_url(&fetched.url) {
            self.ua_agnostic_urls
                .insert(path_hash, fetched.clone())
                .await;
        }
    }

    fn to_resolved(&self, cached: CachedDirectUrl) -> Result<ResolvedPlayback> {
        let url = Url::parse(&cached.url).map_err(|source| XiaoyaError::Url {
            context: "解析最终直链地址失败",
            source,
        })?;
        let ttl_sec = self.client.config().direct_url_ttl_sec;
        let expires_at = (ttl_sec > 0)
            .then(|| Utc::now() + ChronoDuration::seconds(ttl_sec as i64));
        Ok(ResolvedPlayback {
            url,
            file_size_bytes: cached.file_size_bytes,
            source: cached.source,
            expires_at,
        })
    }
}

#[async_trait]
impl PlaybackResolver for XiaoyaPlaybackResolver {
    async fn resolve_playback(&self, request: &PlaybackRequest) -> Result<PlaybackResponse> {
        if request.source.source_provider != ProviderKind::XiaoyaStrm {
            return Err(Error::UnsupportedCapability {
                provider: request.source.source_provider,
                capability: "playback",
            });
        }
        let path = request.source.path.trim();
        if path.is_empty() {
            return Err(Error::InvalidInput("AList 播放路径不能为空".to_string()));
        }
        let path_hash = xxh3_64(path.as_bytes()) as i64;
        let resolved = self
            .resolve_path(path_hash, path, &request.user_agent)
            .await?;
        Ok(PlaybackResponse {
            url: resolved.url,
            expires_at: resolved.expires_at,
        })
    }
}

fn log_cache_hit(tag: &str, path_hash: i64, reason: &str) {
    debug!("[{}] path_hash={} {}", tag, path_hash, reason);
}
