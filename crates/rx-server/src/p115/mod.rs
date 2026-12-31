mod cleanup;
mod ingest;
mod playback;
pub(crate) mod state;
mod tasks;

use std::{env, sync::Arc, time::Duration};

use chrono::Utc;
use rx_core::{
    config::{BootstrapFileConfig, P115Section},
    models::{P115Cooldown, ProviderKind},
    repo::VaultRepo,
    session_hub::SessionHub,
    Error, Result,
};
use rx_db::SqliteDatabase;
use rx_provider::ProviderRegistry;
use rx_provider_p115::P115Provider;
use rx_recognizer::Recognizer;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub(crate) struct VaultWorker {
    db: SqliteDatabase,
    provider: Arc<P115Provider>,
    recognizer: Recognizer,
    sessions: Arc<SessionHub>,
}

pub(crate) fn configured(config: &P115Section) -> bool {
    config.enabled && !config.cookie.trim().is_empty()
}

pub(crate) fn apply_env(config: &mut P115Section) -> Result<()> {
    read_env("P115_ENABLED", &mut config.enabled)?;
    read_env("P115_TEMP_FILE_TTL_SEC", &mut config.temp_file_ttl_sec)?;
    read_env("P115_RATE_LIMIT_PER_SEC", &mut config.rate_limit_per_sec)?;
    read_env("P115_COOLDOWN_SEC", &mut config.cooldown_sec)
}

fn read_env<T: std::str::FromStr>(name: &str, target: &mut T) -> Result<()> {
    if let Ok(value) = env::var(name) {
        *target = value
            .parse()
            .map_err(|_| Error::InvalidInput(format!("{name} 格式无效")))?;
    }
    Ok(())
}

impl VaultWorker {
    pub(crate) fn new(
        db: SqliteDatabase,
        config: &BootstrapFileConfig,
        registry: &mut ProviderRegistry,
        sessions: Arc<SessionHub>,
    ) -> Result<Option<Self>> {
        if !configured(&config.p115) {
            return Ok(None);
        }
        let provider = Arc::new(P115Provider::new(
            config.p115.clone(),
            Arc::new(db.clone()),
        )?);
        let playback = Arc::new(playback::Playback {
            db: db.clone(),
            provider: provider.clone(),
        });
        registry.register_playback(ProviderKind::P115Share, playback.clone());
        registry.register_playback(ProviderKind::P115Drive, playback);
        let mut options: rx_recognizer::RecognizerOptions = (&config.sync).into();
        options.path_include_prefixes.clear();
        options.path_exclude_prefixes.clear();
        Ok(Some(Self {
            db,
            provider,
            recognizer: Recognizer::new(&options),
            sessions,
        }))
    }

    pub(crate) fn spawn(self, shutdown: CancellationToken) -> JoinHandle<()> {
        tokio::spawn(async move {
            if let Err(error) = state::recover_claims(&self.db).await {
                tracing::error!(?error, "恢复 115 任务认领失败");
                return;
            }
            let mut ticker = tokio::time::interval(Duration::from_secs(5));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut orphan_scan = tokio::time::interval(Duration::from_secs(60));
            orphan_scan.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    () = shutdown.cancelled() => break,
                    _ = ticker.tick() => {
                        if let Err(error) = self.process_next_task().await {
                            tracing::error!(?error, "处理 115 任务失败");
                        }
                        if let Err(error) = self.reclaim_temp_file().await {
                            tracing::warn!(?error, "回收 115 播放文件失败");
                        }
                    }
                    _ = orphan_scan.tick() => {
                        if let Err(error) = self.reclaim_orphan_temp_files().await {
                            tracing::warn!(?error, "回收 115 未登记播放文件失败");
                        }
                    }
                }
            }
        })
    }

    async fn set_cooldown(&self, reason: String) -> Result<()> {
        set_cooldown(
            &self.db,
            self.provider.client().config().cooldown_sec,
            reason,
        )
        .await
    }
}

async fn set_cooldown(db: &SqliteDatabase, seconds: u64, reason: String) -> Result<()> {
    let seconds = i64::try_from(seconds).unwrap_or(i64::MAX);
    db.set_p115_cooldown(&P115Cooldown {
        until: Utc::now().timestamp().saturating_add(seconds),
        reason,
    })
    .await
}
