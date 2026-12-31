use std::{sync::Arc, time::Duration};

use chrono::Utc;
use rx_core::{
    config::IngestSection,
    models::Subscription,
    repo::{IngestRepo, VaultRepo},
    Error, Result,
};
use tokio::{
    sync::Mutex,
    time::{self, MissedTickBehavior},
};
use tokio_util::sync::CancellationToken;

use crate::{enqueue_search_results, matches_keywords, SearchAggregator, SearchResultItem};

pub struct SubscriptionRunner {
    ingest: Arc<dyn IngestRepo>,
    vault: Arc<dyn VaultRepo>,
    search: Arc<SearchAggregator>,
    interval: Duration,
    run_lock: Mutex<()>,
}

impl SubscriptionRunner {
    pub fn new(
        config: &IngestSection,
        ingest: Arc<dyn IngestRepo>,
        vault: Arc<dyn VaultRepo>,
        search: Arc<SearchAggregator>,
    ) -> Self {
        Self {
            ingest,
            vault,
            search,
            interval: Duration::from_secs(config.subscription_poll_interval_sec.max(1)),
            run_lock: Mutex::new(()),
        }
    }

    pub async fn run(&self, shutdown: CancellationToken) {
        let mut ticks = time::interval(self.interval);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                _ = shutdown.cancelled() => return,
                _ = ticks.tick() => {}
            }
            if let Err(error) = self.poll_due(&shutdown).await {
                tracing::warn!(%error, "订阅轮询失败");
            }
        }
    }

    /// 手动检查可用于已暂停的订阅。
    pub async fn run_subscription(&self, id: i64) -> Result<usize> {
        let _run = self.run_lock.lock().await;
        let subscription = self
            .ingest
            .get_subscription(id)
            .await?
            .ok_or_else(|| Error::NotFound(format!("订阅 {id}")))?;
        let checked_at = Utc::now().timestamp();
        let entries = self.search_subscription(&subscription).await;
        let count = self.record_check(&subscription, entries, checked_at).await?;
        self.ingest
            .set_ingest_last_poll_at(Utc::now().timestamp())
            .await?;
        Ok(count)
    }

    async fn poll_due(&self, shutdown: &CancellationToken) -> Result<()> {
        let interval = i64::try_from(self.interval.as_secs()).unwrap_or(i64::MAX);
        let checked_at = Utc::now().timestamp();
        let checked_before = checked_at.saturating_sub(interval);
        for due in self.ingest.list_due_subscriptions(checked_before).await? {
            if !self
                .poll_single_due(due.id, checked_before, checked_at, shutdown)
                .await
            {
                return Ok(());
            }
        }
        if shutdown.is_cancelled() {
            return Ok(());
        }
        self.ingest
            .set_ingest_last_poll_at(Utc::now().timestamp())
            .await
    }

    async fn poll_single_due(
        &self,
        id: i64,
        checked_before: i64,
        checked_at: i64,
        shutdown: &CancellationToken,
    ) -> bool {
        let Some(_run) = self.lock_or_cancel(shutdown).await else {
            return false;
        };
        let subscription = match self.due_subscription(id, checked_before).await {
            Ok(Some(subscription)) => subscription,
            Ok(None) => return true,
            Err(error) => {
                tracing::warn!(subscription_id = id, %error, "订阅检查失败");
                return true;
            }
        };
        let Some(entries) = self.search_or_cancel(&subscription, shutdown).await else {
            return false;
        };
        if let Err(error) = self.record_check(&subscription, entries, checked_at).await {
            tracing::warn!(subscription_id = id, %error, "订阅检查失败");
        }
        true
    }

    async fn lock_or_cancel(
        &self,
        shutdown: &CancellationToken,
    ) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => None,
            guard = self.run_lock.lock() => Some(guard),
        }
    }

    async fn search_or_cancel(
        &self,
        subscription: &Subscription,
        shutdown: &CancellationToken,
    ) -> Option<Vec<SearchResultItem>> {
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => None,
            entries = self.search_subscription(subscription) => Some(entries),
        }
    }

    async fn due_subscription(&self, id: i64, checked_before: i64) -> Result<Option<Subscription>> {
        // 等待手动检查结束后重新读取状态，避免重复搜索或执行已暂停的订阅。
        let subscription = self.ingest.get_subscription(id).await?;
        Ok(subscription.filter(|subscription| {
            subscription.enabled
                && subscription
                    .last_checked_at
                    .is_none_or(|last| last <= checked_before)
        }))
    }

    async fn search_subscription(&self, subscription: &Subscription) -> Vec<SearchResultItem> {
        let query = subscription
            .query
            .as_deref()
            .map(str::trim)
            .filter(|query| !query.is_empty())
            .unwrap_or(&subscription.title);
        self.search.search(query, None).await
    }

    async fn record_check(
        &self,
        subscription: &Subscription,
        mut entries: Vec<SearchResultItem>,
        checked_at: i64,
    ) -> Result<usize> {
        self.ingest
            .record_subscription_check(subscription.id, checked_at)
            .await?;
        entries.retain(|entry| {
            matches_keywords(
                &entry.title,
                &subscription.quality_keywords,
                &subscription.exclude_keywords,
            )
        });
        let task_ids =
            enqueue_search_results(self.vault.as_ref(), &entries, subscription.vault_mode).await?;
        for _ in &task_ids {
            self.ingest
                .record_subscription_match(subscription.id, checked_at)
                .await?;
        }
        Ok(task_ids.len())
    }
}
