pub(crate) mod browse;
mod input;

use crate::adapters::{provider_sync::SyncStore, storage};
use async_trait::async_trait;
use chrono::Utc;
use rx_core::{config::SyncSection, repo::Page, session_hub::SessionHub, Error, Result};
use rx_db::SqliteDatabase;
use rx_emby_api::{ScheduledTask, SystemBackend};
use rx_recognizer::{Recognizer, SyncDiffStats};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Mutex, task::JoinHandle};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) struct SyncRunner {
    db: SqliteDatabase,
    settings: SyncSection,
    http: reqwest::Client,
    sessions: Arc<SessionHub>,
    running: Arc<Mutex<()>>,
}

impl SyncRunner {
    pub fn new(
        db: SqliteDatabase,
        settings: SyncSection,
        http: reqwest::Client,
        sessions: Arc<SessionHub>,
    ) -> Self {
        Self {
            db,
            settings,
            http,
            sessions,
            running: Arc::default(),
        }
    }

    pub fn schedule(self: &Arc<Self>, shutdown: CancellationToken) -> JoinHandle<()> {
        let runner = Arc::clone(self);
        tokio::spawn(async move {
            let interval = runner.settings.sync_interval_sec;
            if interval == 0 {
                return;
            }
            let mut ticker = tokio::time::interval(Duration::from_secs(interval));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    () = shutdown.cancelled() => break,
                    _ = ticker.tick() => {
                        if let Err(error) = runner.trigger() {
                            tracing::debug!(%error, "跳过计划同步");
                        }
                    }
                }
            }
        })
    }

    pub fn trigger(&self) -> Result<()> {
        let guard = Arc::clone(&self.running)
            .try_lock_owned()
            .map_err(|_| Error::Conflict("同步任务正在运行".into()))?;
        let runner = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            if let Err(error) = runner.run().await {
                tracing::error!(?error, "小雅同步失败");
            }
        });
        Ok(())
    }

    pub async fn wait(&self) {
        let _guard = self.running.lock().await;
    }

    async fn run(&self) -> Result<()> {
        let started = Utc::now();
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO sync_logs (started_at, status) VALUES (?, 'running') RETURNING id",
        )
        .bind(started)
        .fetch_one(self.db.write_pool())
        .await
        .map_err(storage)?;
        let outcome = self.sync().await;
        let (status, message, stats) = match &outcome {
            Ok(stats) => ("success", None, stats.clone()),
            Err(error) => (
                "failed",
                Some(format!("{error:#?}")),
                SyncDiffStats::default(),
            ),
        };
        let finished = Utc::now();
        sqlx::query(
            "UPDATE sync_logs SET finished_at = ?, duration_ms = ?, total_lines = ?, added_episodes = ?,
             deleted_episodes = ?, new_media_items = ?, status = ?, error_message = ? WHERE id = ?",
        )
        .bind(finished).bind((finished - started).num_milliseconds()).bind(stats.total_lines)
        .bind(stats.added_episodes).bind(stats.deleted_episodes).bind(stats.new_media_items)
        .bind(status).bind(message).bind(id).execute(self.db.write_pool()).await.map_err(storage)?;
        if outcome.is_ok() {
            self.sessions.broadcast(None, "LibraryChanged", json!({}));
        }
        outcome.map(|_| ())
    }

    async fn sync(&self) -> Result<SyncDiffStats> {
        let reader = input::open_source(&self.http, &self.settings.strm_txt_source).await?;
        let mut index = input::Index::stage(&self.db, reader, self.settings.max_lines_limit).await?;
        let recognizer = Recognizer::new(&(&self.settings).into());
        let mut stats = SyncDiffStats {
            total_lines: index.lines,
            ..SyncDiffStats::default()
        };
        let store = SyncStore(&self.db);
        let existing_count = store.snapshot_sources(&mut index.connection).await?;
        let mut found_video = false;
        while let Some((records, reviews)) = index.next_bucket(&recognizer).await? {
            if records.is_empty() {
                continue;
            }
            found_video = true;
            store
                .save_bucket(
                    &mut index.connection,
                    &recognizer,
                    records,
                    reviews,
                    index.truncated,
                    &mut stats,
                )
                .await?;
        }
        if existing_count > 0 && !found_video {
            return Err(Error::Conflict(format!(
                "安全熔断：本次解析出 0 条有效视频，拒绝清空现有 {existing_count} 条记录"
            )));
        }
        if index.truncated {
            tracing::warn!(total_lines = stats.total_lines, "索引因行数上限截断，已跳过失效片源删除对账");
        } else {
            stats.deleted_episodes = store.reconcile(&mut index.connection, existing_count).await?;
        }
        browse::refresh(&self.db, &mut index.connection).await?;
        Ok(stats)
    }
}

#[async_trait]
impl SystemBackend for SyncRunner {
    async fn run_task(&self, task: ScheduledTask) -> Result<()> {
        match task {
            ScheduledTask::LibraryRefresh => self.trigger(),
            ScheduledTask::MetadataRefresh => {
                sqlx::query(
                    "UPDATE media_works SET metadata_refresh_requested = 1, metadata_retry_count = 0
                     WHERE tmdb_id IS NOT NULL AND NOT is_locked",
                ).execute(self.db.write_pool()).await.map_err(storage)?;
                Ok(())
            }
        }
    }

    async fn scheduled_tasks(&self) -> Result<Vec<Value>> {
        let (entries, _) = self
            .activity_log(Page {
                offset: 0,
                limit: 1,
            })
            .await?;
        let running = self.running.try_lock().is_err();
        Ok(vec![json!({
            "Id": "rx_sync_strm", "Key": "rx_sync_strm", "Name": "同步小雅媒体库",
            "Category": "媒体库", "State": if running { "Running" } else { "Idle" },
            "LastExecutionResult": entries.first(),
        })])
    }

    async fn activity_log(&self, page: Page) -> Result<(Vec<Value>, u64)> {
        let total: i64 = sqlx::query_scalar("SELECT count(*) FROM sync_logs")
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;
        let logs: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT id, started_at, status FROM sync_logs ORDER BY id DESC LIMIT ? OFFSET ?",
        )
        .bind(i64::from(page.limit))
        .bind(i64::from(page.offset))
        .fetch_all(self.db.read_pool())
        .await
        .map_err(storage)?;
        Ok((
            logs.into_iter()
                .map(|(id, date, status)| {
                    json!({
                        "Id": id, "Date": date, "Name": "小雅同步", "Type": "LibraryRefresh",
                        "Severity": if status == "failed" { "Error" } else { "Info" },
                        "Overview": status,
                    })
                })
                .collect(),
            total as u64,
        ))
    }
}
