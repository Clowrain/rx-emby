pub mod bangumi;
pub mod browse_tree;
pub mod catalog_matcher;
pub mod douban;
pub mod llm;
pub mod resolver;
pub mod tmdb;

const STATS_DIRTY: usize = 1;
const STATS_REFRESH_RUNNING: usize = 2;

pub(crate) fn invalidate_admin_stats(state: &AppState) {
    let refresh = &state.scraper.runtime.stats_refresh;
    if refresh.fetch_or(STATS_DIRTY | STATS_REFRESH_RUNNING, Ordering::AcqRel)
        & STATS_REFRESH_RUNNING != 0
    {
        return;
    }

    let refresh = Arc::clone(refresh);
    let db = state.db.clone();
    let admin_stats = state.caches.admin_stats_cache.clone();
    let view_options = state.caches.smart_view_options_cache.clone();
    let view_counts = state.caches.vlib_count_cache.clone();
    tokio::spawn(async move {
        loop {
            sleep(Duration::from_secs(5)).await;
            refresh.fetch_and(!STATS_DIRTY, Ordering::AcqRel);
            if let Err(err) = sqlx::query("SELECT refresh_stats_snapshot()").execute(&db).await {
                error!("刷新刮削统计快照失败: {err:#}");
            }
            admin_stats.invalidate_all();
            view_options.invalidate_all();
            view_counts.invalidate_all();
            if refresh.compare_exchange(STATS_REFRESH_RUNNING, 0, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                break;
            }
        }
    });
}

#[derive(Default)]
struct LibraryChanges {
    works: HashSet<i64>,
    libraries: HashSet<&'static str>,
}

fn broadcast_verified_work(state: &AppState, work_id: i64, category: &str) {
    let library = match category {
        "电影" | "movie" => "lib_movie",
        "电视剧" | "tv" => "lib_tv",
        "动漫" | "anime" => "lib_anime",
        "纪录片" | "documentary" => "lib_doc",
        "综艺" | "variety" => "lib_variety",
        _ => return,
    };
    let buffer = &state.scraper.runtime.library_changes;
    {
        let mut pending = buffer.lock().unwrap_or_else(|err| err.into_inner());
        let scheduled = pending.is_some();
        let changes = pending.get_or_insert_with(LibraryChanges::default);
        changes.works.insert(work_id);
        changes.libraries.insert(library);
        if scheduled {
            return;
        }
    }

    let buffer = Arc::clone(buffer);
    let hub = state.session_hub.clone();
    tokio::spawn(async move {
        sleep(Duration::from_secs(15)).await;
        let changes = buffer.lock().unwrap_or_else(|err| err.into_inner()).take();
        if let Some(changes) = changes {
            let items: Vec<_> = changes.works.into_iter().map(|id| format!("work_{id}")).collect();
            hub.broadcast(
                None,
                "LibraryChanged",
                serde_json::json!({
                    "ItemsAdded": items, "ItemsUpdated": items,
                    "ItemsRemoved": [], "FoldersAddedTo": changes.libraries, "FoldersRemovedFrom": []
                }),
            );
        }
    });
}

use crate::state::{AppState, ScrapeTask};
use crate::sync::{FLAG_IS_SPECIAL, FLAG_MANUAL_OVERRIDE};
use anyhow::Result;
use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, Utc};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tmdb::ScrapedMetadata;
use tokio::{
    sync::{mpsc, Notify},
    time::sleep,
};
use tracing::{debug, error, info, warn};

async fn invalidate_work_image_meta(
    cache: &moka::future::Cache<String, Option<(String, String)>>,
    work_id: i64,
) {
    for key in [
        format!("work_{work_id}:Primary"),
        format!("work_{work_id}:Backdrop"),
        format!("media_{work_id}:Primary"),
        format!("media_{work_id}:Backdrop"),
    ] {
        cache.invalidate(&key).await;
    }
}

#[derive(sqlx::FromRow, Debug)]
struct PendingFolderRow {
    id: i64,
    content_hash: i64,
    root_dir: String,
    raw_folder_name: String,
    inferred_media_type: String,
    category: String,
    parsed_tmdb_id: Option<i32>,
    parsed_imdb_id: Option<String>,
    parse_reason: Option<String>,
    external_id_conflict: bool,
    en_title: Option<String>,
    clean_title: String,
    year: Option<i32>,
    parse_confidence: i16,
    retry_count: i16,
    scrape_state: String,
    work_id: Option<i64>,
    is_locked: bool,
}

#[derive(sqlx::FromRow, Debug)]
struct WorkSummaryRow {
    id: i64,
    media_type: String,
    tmdb_id: Option<i32>,
    title: String,
    year: Option<i32>,
    is_locked: bool,
    metadata_refresh_requested: bool,
    metadata_retry_count: i16,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ScrapeTaskRecord {
    pub id: u64,
    pub task_name: String,
    pub status: String,
    pub started_at: chrono::DateTime<Utc>,
    pub finished_at: Option<chrono::DateTime<Utc>>,
    pub total: usize,
    pub done: usize,
    pub succeeded: usize,
    pub failed: usize,
}

/// 所有刮削入口共享活动状态与暂停/取消/批次进度控制
#[derive(Default)]
pub struct ScrapeRuntime {
    active: AtomicUsize,
    stats_refresh: Arc<AtomicUsize>,
    library_changes: Arc<std::sync::Mutex<Option<LibraryChanges>>>,
    reusable_works: ReusableWorks,
    manual_sweep: AtomicBool,
    priority_classifications: std::sync::Mutex<VecDeque<i64>>,
    paused: AtomicBool,
    auto_suppressed: AtomicBool,
    control_epoch: AtomicU64,
    control_lock: std::sync::Mutex<()>,
    last_finished_unix: AtomicI64,
    next_poll_unix: AtomicI64,
    batch_total: AtomicUsize,
    batch_done: AtomicUsize,
    batch_succeeded: AtomicUsize,
    batch_failed: AtomicUsize,
    next_history_id: AtomicU64,
    task_name: std::sync::Mutex<Option<String>>,
    current_item: std::sync::Mutex<Option<String>>,
    history: std::sync::Mutex<VecDeque<ScrapeTaskRecord>>,
    wake: Notify,
    pub llm_throttle: llm::LlmThrottle,
    pub catalog_sync: catalog_matcher::CatalogSyncRuntime,
}

pub struct ScrapeSnapshot {
    pub running: bool,
    pub current_progress_percentage: Option<f64>,
    pub last_execution_finished: Option<chrono::DateTime<Utc>>,
}

struct ScrapeActivity<'a>(&'a ScrapeRuntime);

impl Drop for ScrapeActivity<'_> {
    fn drop(&mut self) {
        if self.0.active.fetch_sub(1, Ordering::Relaxed) == 1 {
            self.0
                .last_finished_unix
                .store(Utc::now().timestamp(), Ordering::Relaxed);
            self.0.set_current_item(None);
        }
    }
}

impl ScrapeRuntime {
    pub fn snapshot(&self) -> ScrapeSnapshot {
        let running = self.active.load(Ordering::Relaxed) > 0;
        let finished = self.last_finished_unix.load(Ordering::Relaxed);
        let total = self.batch_total.load(Ordering::Relaxed);
        let done = self.batch_done.load(Ordering::Relaxed);
        let pct = if running && total > 0 {
            Some(((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
        } else {
            running.then_some(0.0)
        };
        ScrapeSnapshot {
            running,
            current_progress_percentage: pct,
            last_execution_finished: (finished > 0)
                .then(|| chrono::DateTime::from_timestamp(finished, 0))
                .flatten(),
        }
    }

    fn begin_task(&self) -> ScrapeActivity<'_> {
        self.active.fetch_add(1, Ordering::Relaxed);
        ScrapeActivity(self)
    }

    pub fn request_classification(&self, folder_id: i64) {
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut queue = self.priority_classifications.lock().unwrap_or_else(|e| e.into_inner());
        if !queue.contains(&folder_id) {
            queue.push_back(folder_id);
        }
        self.auto_suppressed.store(false, Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn request_sweep(&self) {
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.auto_suppressed.store(false, Ordering::SeqCst);
        self.manual_sweep.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn notify_wake(&self) {
        self.wake.notify_one();
    }

    fn push_history_record(&self, name: &str, total: usize) {
        let id = self.next_history_id.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut hist) = self.history.lock() {
            if let Some(front) = hist.front_mut() {
                if matches!(front.status.as_str(), "running" | "paused") {
                    front.status = "completed".to_string();
                    front.finished_at = Some(Utc::now());
                }
            }
            hist.push_front(ScrapeTaskRecord {
                id,
                task_name: name.to_string(),
                status: "running".to_string(),
                started_at: Utc::now(),
                finished_at: None,
                total,
                done: 0,
                succeeded: 0,
                failed: 0,
            });
            while hist.len() > 20 {
                hist.pop_back();
            }
        }
    }

    fn sync_front_history(&self, new_status: Option<&str>) {
        if let Ok(mut hist) = self.history.lock() {
            let done = self.batch_done.load(Ordering::Relaxed);
            let succeeded = self.batch_succeeded.load(Ordering::Relaxed);
            let failed = self.batch_failed.load(Ordering::Relaxed);
            let total = self.batch_total.load(Ordering::Relaxed);
            let front_is_active = hist
                .front()
                .is_some_and(|f| matches!(f.status.as_str(), "running" | "paused"));

            if front_is_active {
                if let Some(front) = hist.front_mut() {
                    front.done = done;
                    front.succeeded = succeeded;
                    front.failed = failed;
                    if total > 0 {
                        front.total = total;
                    } else if done > front.total {
                        front.total = done;
                    }
                    if let Some(st) = new_status {
                        front.status = st.to_string();
                        if matches!(st, "completed" | "cancelled") {
                            front.finished_at = Some(Utc::now());
                        } else {
                            front.finished_at = None;
                        }
                    }
                }
            } else if new_status.is_none() && done > 0 {
                let id = self.next_history_id.fetch_add(1, Ordering::Relaxed) + 1;
                hist.push_front(ScrapeTaskRecord {
                    id,
                    task_name: "后台全库自动刮削".to_string(),
                    status: "running".to_string(),
                    started_at: Utc::now(),
                    finished_at: None,
                    total: total.max(done),
                    done,
                    succeeded,
                    failed,
                });
                while hist.len() > 20 {
                    hist.pop_back();
                }
            }
        }
    }

    pub(super) fn control_epoch(&self) -> u64 {
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.control_epoch.load(Ordering::SeqCst)
    }

    pub fn start_batch(&self, name: impl Into<String>, total: usize) {
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        let name_str = name.into();
        self.control_epoch.fetch_add(1, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        self.auto_suppressed.store(false, Ordering::SeqCst);
        self.batch_total.store(total, Ordering::SeqCst);
        self.batch_done.store(0, Ordering::SeqCst);
        self.batch_succeeded.store(0, Ordering::SeqCst);
        self.batch_failed.store(0, Ordering::SeqCst);
        if let Ok(mut guard) = self.task_name.lock() {
            *guard = Some(name_str.clone());
        }
        if let Ok(mut guard) = self.current_item.lock() {
            *guard = None;
        }
        self.push_history_record(&name_str, total);
        self.manual_sweep.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn add_batch_items(&self, name: impl Into<String>, count: usize) {
        if count == 0 {
            return;
        }
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.paused.store(false, Ordering::SeqCst);
        self.auto_suppressed.store(false, Ordering::SeqCst);
        self.manual_sweep.store(true, Ordering::SeqCst);
        self.add_background_items_locked(name, count);
    }

    /// 原子校验 `control_epoch` 与暂停/取消状态：未发生控制面切换时以手动批次唤醒，
    /// 否则保持当前暂停/取消控制状态并按后台增量登记，消除检查与写入之间的临界区窗口。
    pub(super) fn add_batch_items_if_epoch(
        &self,
        expected_epoch: u64,
        name: impl Into<String>,
        count: usize,
    ) -> bool {
        if count == 0 {
            return false;
        }
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.control_epoch.load(Ordering::SeqCst) != expected_epoch
            || self.paused.load(Ordering::SeqCst)
            || self.auto_suppressed.load(Ordering::SeqCst)
        {
            self.add_background_items_locked(name, count);
            return false;
        }
        self.paused.store(false, Ordering::SeqCst);
        self.auto_suppressed.store(false, Ordering::SeqCst);
        self.manual_sweep.store(true, Ordering::SeqCst);
        self.add_background_items_locked(name, count);
        true
    }

    fn add_background_items(&self, name: impl Into<String>, count: usize) {
        if count == 0 {
            return;
        }
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.add_background_items_locked(name, count);
    }

    fn add_background_items_locked(&self, name: impl Into<String>, count: usize) {
        if count == 0 || self.auto_suppressed.load(Ordering::SeqCst) {
            return;
        }
        let name_str = name.into();
        let prev_total = self.batch_total.load(Ordering::SeqCst);
        let prev_done = self.batch_done.load(Ordering::SeqCst);
        if prev_total == 0 || prev_done >= prev_total {
            self.batch_total.store(count, Ordering::SeqCst);
            self.batch_done.store(0, Ordering::SeqCst);
            self.batch_succeeded.store(0, Ordering::SeqCst);
            self.batch_failed.store(0, Ordering::SeqCst);
            if let Ok(mut guard) = self.task_name.lock() {
                *guard = Some(name_str.clone());
            }
            self.push_history_record(&name_str, count);
            if self.paused.load(Ordering::SeqCst) {
                self.sync_front_history(Some("paused"));
            }
        } else {
            self.batch_total.fetch_add(count, Ordering::SeqCst);
            self.sync_front_history(Some(if self.paused.load(Ordering::SeqCst) {
                "paused"
            } else {
                "running"
            }));
        }
        self.wake.notify_one();
    }

    pub fn set_current_item(&self, label: Option<String>) {
        if let Ok(mut guard) = self.current_item.lock() {
            *guard = label;
        }
    }

    pub fn record_item_result(&self, succeeded: bool) {
        self.batch_done.fetch_add(1, Ordering::Relaxed);
        if succeeded {
            self.batch_succeeded.fetch_add(1, Ordering::Relaxed);
        } else {
            self.batch_failed.fetch_add(1, Ordering::Relaxed);
        }
        self.sync_front_history(None);
        self.set_current_item(None);
    }

    pub fn clear_idle_counters_if_done(&self) {
        if self.active.load(Ordering::Relaxed) == 0 && !self.paused.load(Ordering::Relaxed) {
            self.sync_front_history(Some("completed"));
            self.batch_total.store(0, Ordering::SeqCst);
            self.batch_done.store(0, Ordering::SeqCst);
            self.batch_succeeded.store(0, Ordering::SeqCst);
            self.batch_failed.store(0, Ordering::SeqCst);
            if let Ok(mut guard) = self.task_name.lock() {
                *guard = None;
            }
        }
    }

    pub fn pause(&self) {
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.control_epoch.fetch_add(1, Ordering::SeqCst);
        self.paused.store(true, Ordering::SeqCst);
        self.sync_front_history(Some("paused"));
        self.wake.notify_one();
    }

    pub fn resume(&self) {
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.control_epoch.fetch_add(1, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        self.auto_suppressed.store(false, Ordering::SeqCst);
        self.sync_front_history(Some("running"));
        self.manual_sweep.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn cancel(&self) {
        let _guard = self.control_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.control_epoch.fetch_add(1, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        self.manual_sweep.store(false, Ordering::SeqCst);
        self.auto_suppressed.store(true, Ordering::SeqCst);
        self.priority_classifications.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.sync_front_history(Some("cancelled"));
        self.batch_total.store(0, Ordering::SeqCst);
        self.batch_done.store(0, Ordering::SeqCst);
        self.batch_succeeded.store(0, Ordering::SeqCst);
        self.batch_failed.store(0, Ordering::SeqCst);
        if let Ok(mut guard) = self.task_name.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.current_item.lock() {
            *guard = None;
        }
        self.wake.notify_one();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn is_auto_suppressed(&self) -> bool {
        self.auto_suppressed.load(Ordering::Relaxed)
    }

    pub fn status_json(
        &self,
        pending_db_count: i64,
        refresh_db_count: i64,
        auto_bg: bool,
    ) -> serde_json::Value {
        let active = self.active.load(Ordering::Relaxed) > 0;
        let paused = self.paused.load(Ordering::Relaxed);
        let manual_sweep = self.manual_sweep.load(Ordering::Relaxed);
        let auto_suppressed = self.auto_suppressed.load(Ordering::Relaxed);
        let batch_total = self.batch_total.load(Ordering::Relaxed);
        let batch_done = self.batch_done.load(Ordering::Relaxed);
        let batch_succeeded = self.batch_succeeded.load(Ordering::Relaxed);
        let batch_failed = self.batch_failed.load(Ordering::Relaxed);
        let task_name = self.task_name.lock().ok().and_then(|g| g.clone());
        let pending_remaining = (pending_db_count + refresh_db_count).max(0);

        let batch_active = batch_total > 0 && batch_done < batch_total;
        let auto_active = auto_bg && !auto_suppressed && pending_remaining > 0;
        let refresh_active = !auto_suppressed && refresh_db_count > 0;
        let running = !paused
            && (active
                || batch_active
                || (manual_sweep && pending_remaining > 0)
                || auto_active
                || refresh_active);
        let status = if paused {
            "paused"
        } else if running {
            "running"
        } else {
            "idle"
        };

        let current_item = self.current_item.lock().ok().and_then(|g| g.clone()).or_else(|| {
            if !active && running {
                let rem = self.next_poll_unix.load(Ordering::Relaxed) - Utc::now().timestamp();
                if rem > 0 {
                    return Some(if rem >= 60 {
                        format!("等待下轮调度（{} 分 {} 秒后）", rem / 60, rem % 60)
                    } else {
                        format!("等待下轮调度（{} 秒后）", rem)
                    });
                }
            }
            None
        });

        let effective_total = if batch_total > 0 {
            batch_total.max(batch_done + pending_remaining as usize)
        } else if auto_active
            || refresh_active
            || (paused && pending_remaining > 0)
            || (active && pending_remaining > 0)
        {
            batch_done + pending_remaining as usize
        } else {
            0
        };

        let effective_task_name = task_name.or_else(|| {
            if refresh_active {
                Some("补齐 TMDB 扩展信息".to_string())
            } else if auto_active || (paused && auto_bg && pending_remaining > 0) {
                Some("后台全库自动刮削".to_string())
            } else {
                None
            }
        });

        let percent = if effective_total > 0 {
            Some(
                ((batch_done.min(effective_total) as f64 / effective_total as f64) * 100.0 * 10.0)
                    .round()
                    / 10.0,
            )
        } else {
            None
        };

        let can_resume_auto = status == "idle" && auto_suppressed && pending_remaining > 0;
        let history: Vec<ScrapeTaskRecord> = self
            .history
            .lock()
            .map(|h| h.iter().cloned().collect())
            .unwrap_or_default();

        serde_json::json!({
            "status": status,
            "running": status == "running",
            "paused": paused,
            "auto_suppressed": auto_suppressed,
            "can_resume_auto": can_resume_auto,
            "task_name": effective_task_name,
            "current_item": current_item,
            "batch_total": effective_total,
            "batch_done": batch_done.min(effective_total),
            "batch_succeeded": batch_succeeded,
            "batch_failed": batch_failed,
            "pending_remaining": pending_remaining,
            "percent": percent,
            "history": history,
        })
    }
}

/// 将缺少 TMDB 扩展元数据的正式作品加入既有持久化刷新队列，并唤醒目录扫描。
pub async fn request_scheduled_scrape(state: &AppState) -> Result<()> {
    if !tmdb_configured(state) {
        state.scraper.runtime.request_sweep();
        return Ok(());
    }
    let res = sqlx::query(
        r#"
        UPDATE media_works
        SET metadata_refresh_requested = TRUE,
            metadata_retry_count = 0,
            metadata_retry_at = NULL
        WHERE NOT is_locked AND tmdb_id IS NOT NULL
          AND (metadata_version < 2 OR metadata_fetched_at IS NULL)
        "#,
    )
    .execute(&state.db)
    .await?;
    if res.rows_affected() > 0 {
        state
            .scraper
            .runtime
            .add_batch_items("补齐正式作品 TMDB 元数据", res.rows_affected() as usize);
    } else {
        state.scraper.runtime.request_sweep();
    }
    Ok(())
}

/// 启动后台四级优先级智能刮削协程
pub fn spawn_scrape_worker(
    state: Arc<AppState>,
    mut priority_rx: mpsc::Receiver<ScrapeTask>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        info!("TMDB 智能刮削调度器已启动（支持 Staging 校验、P0 实时插队与分集追更补齐）");
        let mut poll_delay = Duration::from_millis(200);
        loop {
            if state.scraper.runtime.is_auto_suppressed() {
                while priority_rx.try_recv().is_ok() {}
            }
            if state.scraper.runtime.is_paused() {
                poll_delay = Duration::ZERO;
                tokio::select! {
                    _ = state.shutdown_token.cancelled() => {
                        info!("收到停机信号，刮削调度器退出");
                        break;
                    }
                    _ = state.scraper.runtime.wake.notified() => continue,
                    _ = sleep(Duration::from_secs(2)) => continue,
                }
            }
            if poll_delay >= Duration::from_secs(2) {
                let next_unix = Utc::now()
                    .timestamp()
                    .saturating_add(poll_delay.as_secs() as i64);
                state
                    .scraper
                    .runtime
                    .next_poll_unix
                    .store(next_unix, Ordering::Relaxed);
            } else {
                state
                    .scraper
                    .runtime
                    .next_poll_unix
                    .store(0, Ordering::Relaxed);
            }
            let task = tokio::select! {
                _ = state.shutdown_token.cancelled() => {
                    state.scraper.runtime.next_poll_unix.store(0, Ordering::Relaxed);
                    info!("收到停机信号，刮削调度器退出");
                    break;
                }
                Some(task) = priority_rx.recv() => Some((task, true)),
                _ = state.scraper.runtime.wake.notified() => None,
                _ = sleep(poll_delay) => None,
            };
            state
                .scraper
                .runtime
                .next_poll_unix
                .store(0, Ordering::Relaxed);
            if state.scraper.runtime.is_auto_suppressed() {
                while priority_rx.try_recv().is_ok() {}
                poll_delay = Duration::from_secs(600);
                continue;
            }
            if state.scraper.runtime.is_paused() {
                if let Some((t, _)) = task {
                    let _ = state.scraper.priority_tx.try_send(t);
                }
                poll_delay = Duration::ZERO;
                continue;
            }
            let cfg = state.config.load();
            let runtime = &state.scraper.runtime;
            let priority_classify = cfg.scraper_llm_enabled
                && !runtime.priority_classifications.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
            if task.is_none() && priority_classify
                && !cfg.scraper_llm_api_base_url.trim().is_empty() && !cfg.scraper_llm_model.trim().is_empty()
                && runtime.llm_throttle.check_budget(cfg.scraper_llm_min_interval_sec, cfg.scraper_llm_daily_limit).is_ok()
            {
                let _activity = runtime.begin_task();
                if let Err(err) = llm::run_llm_batch_once(&state, true).await {
                    warn!("手动触发目录定性失败: {err:#}");
                }
                poll_delay = Duration::from_millis(200);
                continue;
            }
            let next_task = match task {
                Some(task) => Some(task),
                None => match fetch_next_pending_task(&state).await {
                    Ok(task) => task.map(|task| (task, false)),
                    Err(e) => {
                        error!("查询待刮削队列异常: {:#}", e);
                        poll_delay = Duration::from_secs(15);
                        continue;
                    }
                },
            };
            let Some((task, priority)) = next_task else {
                // 普通队列排空后，共用一次配额检查，优先定性目录，再清洗未命中片名。
                let cfg_now = state.config.load();
                if cfg_now.scraper_llm_enabled
                    && cfg_now.scraper_auto_background
                    && !state.scraper.runtime.is_auto_suppressed()
                {
                    match llm::run_llm_batch_once(&state, true).await {
                        Ok(report) if report.eligible_requeued + report.ineligible_routed > 0 => {
                            poll_delay = Duration::from_millis(200);
                            continue;
                        }
                        Ok(report) if report.processed > 0 => {
                            let cooldown = state.scraper.runtime.llm_throttle.cooldown_seconds(cfg_now.scraper_llm_min_interval_sec);
                            poll_delay = Duration::from_secs(cooldown.max(1));
                            continue;
                        }
                        Ok(_) => {}
                        Err(e) => {
                            warn!("后台 LLM 批量兜底跳过或失败: {e:#}");
                        }
                    }
                }
                state.scraper.runtime.set_current_item(None);
                state.scraper.runtime.clear_idle_counters_if_done();
                let cooldown = state.scraper.runtime.llm_throttle.cooldown_seconds(cfg_now.scraper_llm_min_interval_sec);
                poll_delay = Duration::from_secs(if cfg_now.scraper_llm_enabled && (cfg_now.scraper_auto_background || priority_classify) && cooldown > 0 {
                    cooldown
                } else {
                    600
                });
                continue;
            };
            let result = match task {
                ScrapeTask::Folder(fid) => {
                    // 同步和管理端队列复用，常规目录入队复用 no_match 缓存。
                    scrape_single_folder_with_mode(&state, fid, false).await
                }
                ScrapeTask::RetryFolder(fid) => {
                    // 管理端显式批量重刮：跳过旧 no_match 缓存重新校验。
                    scrape_single_folder_inner(&state, fid, false, false).await
                }
                ScrapeTask::WorkSeasons(wid) => {
                    let fetch_seasons = priority || state.scraper.runtime.manual_sweep.load(Ordering::Relaxed);
                    scrape_work_by_id(&state, wid, priority, fetch_seasons).await
                }
            };
            state
                .scraper
                .runtime
                .record_item_result(result.is_ok());
            poll_delay = if let Err(e) = result {
                debug!("刮削任务 {:?} 失败: {:#}", task, e);
                Duration::from_secs(1)
            } else {
                Duration::from_millis(200)
            };
        }
    })
}

async fn fetch_next_pending_task(state: &AppState) -> Result<Option<ScrapeTask>> {
    let manual_sweep = state
        .scraper
        .runtime
        .manual_sweep
        .swap(false, Ordering::Relaxed);
    let result = fetch_next_pending_task_with_mode(state, manual_sweep).await;
    if manual_sweep && result.is_err() {
        state
            .scraper
            .runtime
            .manual_sweep
            .store(true, Ordering::SeqCst);
    } else if manual_sweep && !matches!(&result, Ok(None)) {
        state
            .scraper
            .runtime
            .manual_sweep
            .store(true, Ordering::Relaxed);
    }
    result
}

async fn fetch_next_pending_task_with_mode(
    state: &AppState,
    manual_sweep: bool,
) -> Result<Option<ScrapeTask>> {
    let cfg = state.config.load();
    if state.scraper.runtime.is_auto_suppressed() && !manual_sweep {
        return Ok(None);
    }

    let has_tmdb = tmdb_configured(state);
    // 1. 显式触发的正式作品元数据补齐任务
    let explicit_refresh: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT id FROM media_works
        WHERE $1 AND NOT is_locked AND tmdb_id IS NOT NULL
          AND metadata_refresh_requested = TRUE
          AND (metadata_retry_at IS NULL OR metadata_retry_at <= NOW())
          AND metadata_retry_count < 3
        ORDER BY metadata_version ASC, id ASC
        LIMIT 1
        "#,
    )
    .bind(has_tmdb)
    .fetch_optional(&state.db)
    .await?;
    if let Some(wid) = explicit_refresh {
        return Ok(Some(ScrapeTask::WorkSeasons(wid)));
    }

    if !cfg.scraper_auto_background && !manual_sweep {
        return Ok(None);
    }

    // 2a. 待刮削中间表目录（pending）
    let pending_fid: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT id FROM sync_folders
        WHERE scrape_state = 'pending' AND is_ignored = FALSE AND is_locked = FALSE
        ORDER BY scrape_priority ASC, id DESC
        LIMIT 1
        "#,
    )
    .fetch_optional(&state.db)
    .await?;
    if let Some(fid) = pending_fid {
        return Ok(Some(ScrapeTask::Folder(fid)));
    }

    // 2b. 到期重试的失败目录（failed）
    let retry_fid: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT id FROM sync_folders
        WHERE scrape_state = 'failed'
          AND is_ignored = FALSE
          AND is_locked = FALSE
          AND retry_count < 3
          AND (next_retry_at IS NULL OR next_retry_at <= NOW())
        ORDER BY scrape_priority ASC, id DESC
        LIMIT 1
        "#,
    )
    .fetch_optional(&state.db)
    .await?;
    if let Some(fid) = retry_fid {
        return Ok(Some(ScrapeTask::Folder(fid)));
    }

    if !has_tmdb || !manual_sweep { return Ok(None); }

    // 3a. 存在未刮削季（直接命中 idx_work_seasons_pending 部分索引）
    let pending_season_wid: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT ws.work_id
        FROM work_seasons ws
        JOIN media_works w ON w.id = ws.work_id
        WHERE ws.scrape_attempts = 0
          AND w.media_type = 'tv'
          AND w.tmdb_id IS NOT NULL
          AND EXISTS (
              SELECT 1 FROM sync_folders f
              WHERE f.work_id = w.id AND f.is_ignored = FALSE
          )
        ORDER BY ws.work_id DESC
        LIMIT 1
        "#,
    )
    .fetch_optional(&state.db)
    .await?;
    if let Some(wid) = pending_season_wid {
        return Ok(Some(ScrapeTask::WorkSeasons(wid)));
    }

    // 3b. 存在已过冷却期的残缺分集（直接命中 idx_work_episodes_incomplete 部分索引）
    let cooldown_cutoff = Utc::now() - ChronoDuration::hours(24);
    let incomplete_ep_wid: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT we.work_id
        FROM work_episodes we
        JOIN work_seasons ws ON ws.work_id = we.work_id AND ws.season_number = we.season_number
        JOIN media_works w ON w.id = we.work_id
        WHERE we.meta_incomplete = TRUE
          AND we.updated_at <= $1
          AND ws.scrape_attempts BETWEEN 1 AND 4
          AND w.media_type = 'tv'
          AND w.tmdb_id IS NOT NULL
          AND EXISTS (
              SELECT 1 FROM sync_folders f
              WHERE f.work_id = w.id AND f.is_ignored = FALSE
          )
        ORDER BY we.work_id DESC
        LIMIT 1
        "#,
    )
    .bind(cooldown_cutoff)
    .fetch_optional(&state.db)
    .await?;
    if let Some(wid) = incomplete_ep_wid {
        return Ok(Some(ScrapeTask::WorkSeasons(wid)));
    }

    // 3c. 手动扫库时补齐尚未建季的作品。
    let missing_season_wid: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT w.id
        FROM media_works w
        WHERE w.media_type = 'tv'
          AND w.tmdb_id IS NOT NULL
          AND EXISTS (
              SELECT 1 FROM sync_files sf
              JOIN sync_folders f ON f.id = sf.folder_id
              WHERE f.work_id = w.id AND f.is_ignored = FALSE
                AND NOT EXISTS (
                    SELECT 1 FROM work_seasons ws
                    WHERE ws.work_id = w.id
                      AND ws.season_number = CASE WHEN (sf.flags & 1) <> 0 AND (sf.flags & 2) = 0 THEN 0 ELSE sf.season_number END
                )
          )
        ORDER BY w.id DESC
        LIMIT 1
        "#,
    )
    .fetch_optional(&state.db)
    .await?;
    if let Some(wid) = missing_season_wid {
        return Ok(Some(ScrapeTask::WorkSeasons(wid)));
    }

    Ok(None)
}

fn normalize_for_match(s: &str) -> String {
    crate::sync::recognizer::title_key(s)
}

fn strip_tmdb_title_suffix(title: &str) -> &str {
    let mut cur = title.trim();
    loop {
        let next = [
            "3D动画版", "3d动画版", "TV动画版", "tv动画版", "动画版", "TV版", "tv版",
            "合集", "全集", "系列",
        ]
        .iter()
        .find_map(|suffix| cur.strip_suffix(suffix))
        .map(|head| head.trim_end_matches(|c: char| c.is_whitespace() || ":：·-—_.".contains(c)));
        match next {
            Some(trimmed) if !trimmed.is_empty() => cur = trimmed,
            _ => return cur,
        }
    }
}

fn tmdb_id_title_matches(
    local_title: &str,
    tmdb_title: &str,
    tmdb_orig: Option<&str>,
    alternative_titles: &[String],
) -> bool {
    let stripped = strip_tmdb_title_suffix(local_title);
    let han = |c: char| ('\u{3400}'..='\u{9fff}').contains(&c);
    let meaningful_overlap = |local: &str, remote: &str| {
        let l = normalize_for_match(local);
        let r = normalize_for_match(remote);
        if l.is_empty() || r.is_empty() {
            return false;
        }
        let shorter = if l.chars().count() <= r.chars().count() { &l } else { &r };
        let short_ok = shorter.chars().filter(|&c| han(c)).count() >= 2
            || shorter.chars().filter(char::is_ascii_alphanumeric).count() >= 4;
        if short_ok && (l.contains(&r) || r.contains(&l)) {
            return true;
        }
        if l.chars().zip(l.chars().skip(1))
            .any(|(a, b)| han(a) && han(b) && r.contains(&format!("{a}{b}")))
        {
            return true;
        }
        short_ok && resolver::similarity(local, remote) >= 60
    };
    let check_pair = |local: &str, remote: &str| {
        titles_similar(local, remote, None) || meaningful_overlap(local, remote)
    };
    std::iter::once(tmdb_title)
        .chain(tmdb_orig)
        .chain(alternative_titles.iter().map(String::as_str))
        .any(|remote| {
            check_pair(local_title, remote)
                || (stripped != local_title && check_pair(stripped, remote))
        })
}

fn titles_similar(local_title: &str, tmdb_title: &str, tmdb_orig: Option<&str>) -> bool {
    let threshold = if eligible_yearless_title(local_title) { 90 } else { 100 };
    std::iter::once(tmdb_title).chain(tmdb_orig)
        .any(|name| resolver::similarity(local_title, name) >= threshold)
}

struct TmdbMatch<'a> {
    clean_title: &'a str,
    local_year: Option<i32>,
    ep_count: i64,
    max_season: i32,
    strict_title_check: bool,
    media_type: &'a str,
    title: &'a str,
    original_title: Option<&'a str>,
    alternative_titles: &'a [String],
    year: Option<i32>,
}

/// 4 维度交叉校验：基本类型、片名相似度（含原名）、发行年份容差、本地多集结构
fn verify_tmdb_match(candidate: TmdbMatch<'_>) -> std::result::Result<(), String> {
    let TmdbMatch {
        clean_title,
        local_year,
        ep_count,
        max_season,
        strict_title_check,
        media_type: tmdb_media_type,
        title: tmdb_title,
        original_title: tmdb_orig,
        alternative_titles,
        year: tmdb_year,
    } = candidate;
    if (ep_count > 1 || max_season > 0) && tmdb_media_type != "tv" {
        return Err(format!(
            "类型冲突：本地包含多集/季({}集, S{})，TMDB 返回电影《{}》",
            ep_count, max_season, tmdb_title
        ));
    }

    let title_ok = titles_similar(clean_title, tmdb_title, tmdb_orig)
        || alternative_titles.iter().any(|alias| titles_similar(clean_title, alias, None));
    let year_diff = match (local_year, tmdb_year) {
        (Some(ly), Some(ty)) => Some((ly - ty).abs()),
        _ => None,
    };

    if strict_title_check && !title_ok {
        return Err(format!(
            "片名冲突：本地「{}」与 TMDB「{} / {}」差异过大",
            clean_title,
            tmdb_title,
            tmdb_orig.unwrap_or("-")
        ));
    }

    if !title_ok && year_diff.unwrap_or(0) > 2 {
        return Err(format!(
            "片名与年份双重冲突：本地「{}({})」vs TMDB「{}({})」",
            clean_title,
            local_year.unwrap_or(0),
            tmdb_title,
            tmdb_year.unwrap_or(0)
        ));
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkUpsertMode {
    /// 新目录入库、多源归并或人工绑定：推进 `media_works.updated_at`
    ContentChange,
    /// 后台周期保鲜 / 按需补齐 TMDB 元数据：仅更新 `metadata_fetched_at`，保持 `updated_at` 不变
    MetadataRefreshOnly,
}

impl WorkUpsertMode {
    const fn touches_updated_at(self) -> bool {
        matches!(self, Self::ContentChange)
    }
}

async fn upsert_media_work(
    state: &AppState,
    meta: &ScrapedMetadata,
    mode: WorkUpsertMode,
) -> Result<i64> {
    let mut tx = state.db.begin().await?;
    let previous: Option<(Option<String>, Option<String>, String, Option<String>, Option<i32>)> = sqlx::query_as(
        "SELECT poster_path, backdrop_path, title, original_title, year FROM media_works WHERE tmdb_id = $1 AND media_type = $2 FOR NO KEY UPDATE",
    )
    .bind(meta.tmdb_id)
    .bind(&meta.media_type)
    .fetch_optional(&mut *tx)
    .await?;
    let image_metadata_changed = previous
        .as_ref()
        .map(|(poster, backdrop, ..)| poster != &meta.poster_path || backdrop != &meta.backdrop_path)
        .unwrap_or(meta.poster_path.is_some() || meta.backdrop_path.is_some());
    let extra_json = serde_json::to_value(&meta.extra)?;
    let work: IndexedWork = sqlx::query_as(
        r#"
        INSERT INTO media_works (
            media_type, tmdb_id, title, original_title, year, premiered_at,
            rating, poster_path, backdrop_path, countries, networks, genres, category,
            metadata_version, metadata_fetched_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, 2, NOW())
        ON CONFLICT (tmdb_id, media_type) WHERE tmdb_id IS NOT NULL DO UPDATE SET
            title = CASE WHEN media_works.is_locked THEN media_works.title ELSE EXCLUDED.title END,
            original_title = CASE WHEN media_works.is_locked THEN media_works.original_title ELSE EXCLUDED.original_title END,
            year = CASE WHEN media_works.is_locked THEN media_works.year ELSE COALESCE(EXCLUDED.year, media_works.year) END,
            premiered_at = CASE WHEN media_works.is_locked THEN media_works.premiered_at ELSE EXCLUDED.premiered_at END,
            rating = CASE WHEN media_works.is_locked THEN media_works.rating ELSE EXCLUDED.rating END,
            poster_path = CASE WHEN media_works.is_locked THEN media_works.poster_path ELSE EXCLUDED.poster_path END,
            backdrop_path = CASE WHEN media_works.is_locked THEN media_works.backdrop_path ELSE EXCLUDED.backdrop_path END,
            countries = CASE WHEN media_works.is_locked THEN media_works.countries ELSE EXCLUDED.countries END,
            networks = CASE WHEN media_works.is_locked THEN media_works.networks ELSE EXCLUDED.networks END,
            genres = CASE WHEN media_works.is_locked THEN media_works.genres ELSE EXCLUDED.genres END,
            category = CASE WHEN media_works.is_locked THEN media_works.category ELSE EXCLUDED.category END,
            metadata_version = 2,
            metadata_fetched_at = NOW(),
            metadata_refresh_requested = FALSE,
            metadata_retry_count = 0,
            metadata_retry_at = NULL,
            updated_at = CASE WHEN $14 THEN NOW() ELSE media_works.updated_at END
        RETURNING id, tmdb_id, metadata_source, category, title, original_title, year
        "#,
    )
    .bind(&meta.media_type)
    .bind(meta.tmdb_id)
    .bind(&meta.title)
    .bind(&meta.original_title)
    .bind(meta.year)
    .bind(&meta.premiered_at)
    .bind(meta.rating)
    .bind(&meta.poster_path)
    .bind(&meta.backdrop_path)
    .bind(&meta.countries)
    .bind(&meta.networks)
    .bind(&meta.genres)
    .bind(&meta.category)
    .bind(mode.touches_updated_at())
    .fetch_one(&mut *tx)
    .await?;
    let wid = work.id;
    sqlx::query(
        "INSERT INTO media_work_details (work_id, overview, tmdb_metadata)
         SELECT id, CASE WHEN is_locked THEN NULL ELSE $2 END, $3::jsonb
         FROM media_works WHERE id = $1
         ON CONFLICT (work_id) DO UPDATE SET
           overview = CASE WHEN (SELECT is_locked FROM media_works WHERE id = $1)
                           THEN media_work_details.overview ELSE EXCLUDED.overview END,
           tmdb_metadata = EXCLUDED.tmdb_metadata",
    )
    .bind(wid)
    .bind(&meta.overview)
    .bind(extra_json)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if let Some((_, _, title, original_title, year)) = previous {
        invalidate_reusable_titles(state, &meta.media_type, year, &title, original_title.as_deref()).await;
    }
    invalidate_reusable_titles(state, &meta.media_type, work.year, &work.title, work.original_title.as_deref()).await;
    if work.is_auto_reusable() {
        state.scraper.runtime.reusable_works.by_tmdb.insert((meta.media_type.clone(), meta.tmdb_id), work).await;
    } else {
        state.scraper.runtime.reusable_works.by_tmdb.invalidate(&(meta.media_type.clone(), meta.tmdb_id)).await;
    }

    if image_metadata_changed {
        invalidate_work_image_meta(&state.caches.image_meta_cache, wid).await;
    }
    state.caches.metadata_tag_map_cache.invalidate_all();
    Ok(wid)
}

pub async fn scrape_single_folder(state: &AppState, folder_id: i64) -> Result<()> {
    // 管理端显式触发（调用前已把 scrape_state 置回 pending），视为强制重试：跳过 no_match 缓存。
    scrape_single_folder_inner(state, folder_id, true, false).await
}

pub async fn scrape_single_folder_with_mode(
    state: &AppState,
    folder_id: i64,
    is_p0: bool,
) -> Result<()> {
    scrape_single_folder_inner(state, folder_id, is_p0, true).await
}

async fn scrape_single_folder_inner(
    state: &AppState,
    folder_id: i64,
    is_p0: bool,
    reuse_no_match: bool,
) -> Result<()> {
    let _activity = state.scraper.runtime.begin_task();
    let row: Option<PendingFolderRow> = sqlx::query_as(
        "SELECT id, content_hash, root_dir, raw_folder_name, inferred_media_type, category, parsed_tmdb_id, parsed_imdb_id, parse_reason, external_id_conflict, en_title, clean_title, year::int AS year, parse_confidence, retry_count, scrape_state, work_id, is_locked FROM sync_folders WHERE id = $1",
    )
    .bind(folder_id)
    .fetch_optional(&state.db)
    .await?;

    let Some(mut folder) = row else {
        return Ok(());
    };
    state
        .scraper
        .runtime
        .set_current_item(Some(folder.clean_title.clone()));

    if matches!(folder.scrape_state.as_str(), "pending_classify" | "no_match" | "local_verified") {
        return Ok(());
    }

    if folder.is_locked {
        if let Some(wid) = folder.work_id {
            if is_p0 {
                scrape_work_seasons_by_id(state, wid, true).await?;
            }
            broadcast_verified_work(state, wid, &folder.category);
        }
        return Ok(());
    }

    // 管理端重刮或恢复暂停会重置为 pending，待定目录仍须先按物理目录定性。
    if folder.scrape_state == "pending" && folder.work_id.is_none()
        && folder.parse_reason.as_deref() == Some("目录形态待定性")
    {
        sqlx::query(
            "UPDATE sync_folders SET scrape_state='pending_classify'
             WHERE id=$1 AND scrape_state='pending' AND parse_reason='目录形态待定性'
               AND NOT is_ignored AND NOT is_locked AND work_id IS NULL",
        ).bind(folder.id).execute(&state.db).await?;
        return Ok(());
    }
    let effective_hash = llm::effective_llm_content_hash(&state.db, folder.id, folder.content_hash).await?;
    // 集号提取（episodes_unresolved）与作品海报刮削解耦：仅非影视合集直转 Tier 4，同集碰撞目录照常刮削海报并在分集层按文件名展示。
    if folder.parse_reason.as_deref() == Some("非影视合集目录") {
        let mut tx = state.db.begin().await?;
        if folder.scrape_state == "verified" {
            sqlx::query(
                "UPDATE sync_folders SET scrape_state='pending'
                 WHERE id=$1 AND scrape_state='verified' AND NOT is_locked AND NOT is_ignored
                   AND parse_reason='非影视合集目录'",
            ).bind(folder.id).execute(&mut *tx).await?;
        }
        return resolver::route_tier4(state, tx, folder.id, effective_hash).await;
    }

    if folder.scrape_state == "verified" {
        if let Some(wid) = folder.work_id {
            if is_p0 {
                scrape_work_seasons_by_id(state, wid, true).await?;
            }
            broadcast_verified_work(state, wid, &folder.category);
            return Ok(());
        }
    }

    let (ep_count, max_season, dates): (i64, i32, Vec<String>) = sqlx::query_as(
        "SELECT COUNT(DISTINCT (season_number, episode_number)), COALESCE(MAX(season_number), 0)::int,
                COALESCE((array_agg(DISTINCT air_date ORDER BY air_date)
                    FILTER (WHERE air_date IS NOT NULL))[1:10], '{}'::text[])
         FROM sync_files WHERE folder_id = $1",
    )
    .bind(folder.id)
    .fetch_one(&state.db)
    .await?;

    let is_tv = folder.inferred_media_type == "tv" || ep_count > 1 || max_season > 0;

    // 同步阶段已结合目录和文件清洗过片名，旧库仅补全占位值。
    if crate::sync::parser::is_pure_tmdb_root_dir(&folder.root_dir)
        && crate::sync::parser::is_generic_non_title(&folder.clean_title)
    {
        let fnames: Vec<String> = sqlx::query_scalar(
            "SELECT file_name FROM sync_files WHERE folder_id = $1 ORDER BY id ASC LIMIT 5",
        )
        .bind(folder.id)
        .fetch_all(&state.db)
        .await?;

        if let Some((new_title, new_year)) =
            crate::sync::parser::resolve_pure_tmdb_folder_title_year(
                &folder.root_dir,
                is_tv,
                &fnames,
            )
        {
            if !crate::sync::parser::is_generic_non_title(&new_title)
                && !folder.year.zip(new_year).is_some_and(|(a,b)| a.abs_diff(b) > 1)
            {
                folder.clean_title = new_title;
                if folder.year.is_none() {
                    folder.year = new_year;
                }
                // 补名不能消除同步阶段的冲突或提高低置信度。
                if folder.parsed_tmdb_id.is_none() && folder.parsed_imdb_id.is_none() {
                    folder.parse_confidence = folder.parse_confidence.min(
                        crate::sync::recognizer::compute_parse_confidence(&folder.clean_title, folder.year, folder.en_title.as_deref())
                    );
                }
                let mut tx = state.db.begin().await?;
                let current_hash: Option<i64> = sqlx::query_scalar(
                    "SELECT content_hash FROM sync_folders
                     WHERE id = $1 AND NOT is_locked AND NOT is_ignored
                     FOR UPDATE",
                )
                .bind(folder.id)
                .fetch_optional(&mut *tx)
                .await?;
                let Some(current_hash) = current_hash else {
                    tx.rollback().await?;
                    return Ok(());
                };
                let live_hash = llm::effective_folder_fingerprint(&mut *tx, folder.id, current_hash).await?;
                if live_hash != effective_hash {
                    tx.rollback().await?;
                    return Ok(());
                }
                sqlx::query(
                    "UPDATE sync_folders SET clean_title = $1, year = $2, parse_confidence = $4
                     WHERE id = $3",
                )
                .bind(&folder.clean_title)
                .bind(folder.year.map(i16::try_from).transpose()?)
                .bind(folder.id)
                .bind(folder.parse_confidence)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
            }
        }
    }

    let effective_type = if is_tv { "tv" } else { "movie" };
    // 缓存按同步推断的类型写入。多集结构可能把本次校验的类型从电影改为剧集。
    let parsed = llm::load_llm_cache(
        &state.db, &folder.root_dir, &folder.raw_folder_name, &folder.inferred_media_type, effective_hash,
    ).await?;
    let has_llm_result = parsed.is_some();
    let dates: HashSet<_> = dates.into_iter()
        .filter(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()).collect();
    let dated = is_tv && dates.len() >= 3;
    // 日播目录的年份可能是播出年，普通同名命中和 LLM 回流都不能跳过分集核验。
    let resolution = if dated {
        resolve_dated_series(state, &folder, &dates, parsed.as_ref()).await
    } else if folder.external_id_conflict
        || folder.parse_confidence <= 1
        || (has_llm_result && folder.parse_confidence == 2)
    {
        Ok(ResolvedFolder::NoMatch)
    } else {
        let generic = crate::sync::parser::is_generic_non_title(&folder.clean_title);
        let cached = if reuse_no_match && folder.parsed_tmdb_id.is_none() && folder.parsed_imdb_id.is_none() {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM recognition_cache
                 WHERE cache_kind='no_match' AND lookup_key=$1 AND media_type=$2)",
            ).bind(no_match_key(&folder, effective_hash)).bind(effective_type).fetch_one(&state.db).await?
        } else {
            false
        };
        if cached {
            Ok(ResolvedFolder::NoMatch)
        } else {
            resolve_folder(state, &mut folder, effective_type, generic, ep_count, max_season).await
        }
    };
    let resolution = match (resolution, parsed) {
        (Ok(ResolvedFolder::NoMatch), Some(parsed)) if !dated =>
            resolve_llm_result(state, &folder, parsed, ep_count, max_season).await,
        (result, _) => result,
    };
    match resolution {
        Ok(ResolvedFolder::Work { id: work_id, source, category, is_tv, match_tier }) => {
            let mut tx = state.db.begin().await?;
            let (attached, browse_removed) = resolver::attach_with_checked_hash(
                &mut tx,
                folder.id,
                work_id,
                if source == "local" { "local_verified" } else { "verified" },
                None,
                effective_hash,
                match_tier,
            )
            .await?;
            if !attached {
                tx.rollback().await?;
                return Ok(());
            }
            if source != "tmdb" && is_tv {
                resolver::seed_local_episodes(&mut tx, work_id, folder.id).await?;
            }
            // 策略 A：仅当该目录为作品带来了此前不存在的 (season_number, episode_number)（含首次入库）时，
            // 才推进 media_works.updated_at，避免老片多源归并或重解析补版本把旧作品顶到首页。
            sqlx::query(
                r#"
                UPDATE media_works SET updated_at = NOW()
                WHERE id = $1
                  AND EXISTS (
                      SELECT 1 FROM sync_files sf_new
                      WHERE sf_new.folder_id = $2
                        AND NOT EXISTS (
                            SELECT 1
                            FROM sync_files sf_old
                            JOIN sync_folders f_old ON f_old.id = sf_old.folder_id
                            WHERE f_old.work_id = $1
                              AND f_old.id <> $2
                              AND f_old.is_ignored = FALSE
                              AND sf_old.season_number = sf_new.season_number
                              AND sf_old.episode_number = sf_new.episode_number
                        )
                  )
                "#,
            )
            .bind(work_id)
            .bind(folder.id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            if browse_removed {
                state.caches.browse_node_cache.invalidate_all();
            }
            invalidate_admin_stats(state);
            broadcast_verified_work(state, work_id, &category);
            if is_p0 && is_tv && source == "tmdb" {
                if let Err(e) = scrape_work_seasons_by_id(state, work_id, true).await {
                    debug!("作品 work_id={work_id} 分集或刷新异常: {e:#}");
                }
            }
        }
        Ok(ResolvedFolder::LlmIneligible) => {
            resolver::route_tier4(state, state.db.begin().await?, folder.id, effective_hash).await?;
        }
        Ok(ResolvedFolder::NoMatch) => {
            let mut tx = state.db.begin().await?;
            let locked: Option<(Option<i64>, i64)> = sqlx::query_as(
                "SELECT work_id, content_hash FROM sync_folders
                 WHERE id=$1 AND NOT is_locked AND NOT is_ignored AND scrape_state IN ('pending','failed','conflict')
                 FOR UPDATE",
            )
            .bind(folder.id)
            .fetch_optional(&mut *tx)
            .await?;
            let Some((previous_work, current_hash)) = locked else {
                tx.rollback().await?;
                return Ok(());
            };
            let live_hash = llm::effective_folder_fingerprint(&mut *tx, folder.id, current_hash).await?;
            if live_hash != effective_hash {
                tx.rollback().await?;
                return Ok(());
            }
            sqlx::query(
                "INSERT INTO recognition_cache (cache_kind,lookup_key,media_type,year)
                 VALUES ('no_match',$1,$2,$3)
                 ON CONFLICT (cache_kind,lookup_key,media_type) DO UPDATE SET updated_at=NOW()",
            ).bind(no_match_key(&folder, effective_hash)).bind(effective_type).bind(folder.year).execute(&mut *tx).await?;
            let cfg = state.config.load();
            let waiting_for_llm = cfg.scraper_llm_enabled && !has_llm_result;
            let browse_folder = !waiting_for_llm
                && browse_unmatched(&cfg.scraper_no_match_policy, if has_llm_result { 1 } else { folder.parse_confidence });
            if browse_folder {
                tx.commit().await?;
                let _ = resolver::convert_browse_folder_checked(state, folder.id, Some(effective_hash)).await?;
            } else {
                sqlx::query(
                    "UPDATE sync_folders SET work_id=NULL,scrape_state='no_match',match_tier=0,conflict_reason=NULL,conflict_kind=0,
                     retry_count=0,next_retry_at=NULL,updated_at=NOW()
                     WHERE id=$1",
                ).bind(folder.id).execute(&mut *tx).await?;
                let browse_removed = browse_tree::remove_browse_leaf(&mut tx, folder.id).await?;
                resolver::refresh_work_counts(&mut tx, &[previous_work]).await?;
                tx.commit().await?;
                if browse_removed {
                    state.caches.browse_node_cache.invalidate_all();
                }
                invalidate_admin_stats(state);
            }
        }
        Err(e) => {
            let next_retry = folder.retry_count.saturating_add(1);
            let backoff_hours = match next_retry {
                1 => 24,
                2 => 72,
                _ => 168,
            };
            let next_at = Utc::now() + ChronoDuration::hours(backoff_hours);
            let fail_reason: String = format!("{:#}", e).chars().take(500).collect();

            let mut tx = state.db.begin().await?;
            let locked: Option<i64> = sqlx::query_scalar(
                "SELECT content_hash FROM sync_folders
                 WHERE id = $1 AND NOT is_locked AND NOT is_ignored AND scrape_state IN ('pending','failed','conflict')
                 FOR UPDATE",
            )
            .bind(folder.id)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(current_hash) = locked else {
                tx.rollback().await?;
                return Ok(());
            };
            let live_hash = llm::effective_folder_fingerprint(&mut *tx, folder.id, current_hash).await?;
            if live_hash != effective_hash {
                tx.rollback().await?;
                return Ok(());
            }
            sqlx::query(
                "UPDATE sync_folders SET scrape_state = 'failed', conflict_reason = $1, conflict_kind = 0, retry_count = $2, next_retry_at = $3, updated_at = NOW() WHERE id = $4",
            )
            .bind(&fail_reason)
            .bind(next_retry)
            .bind(next_at)
            .bind(folder.id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            invalidate_admin_stats(state);
            return Err(e);
        }
    }

    Ok(())
}

// 未经 TMDB 核验的自动未命中不得直接升入正式海报墙：browse_folder 与历史 auto_local 均归入 Tier 4 网盘目录，archive 保留待处理。
pub(crate) fn browse_unmatched(policy: &str, _confidence: i16) -> bool {
    matches!(policy, "browse_folder" | "auto_local")
}

fn tmdb_configured(state: &AppState) -> bool {
    let cfg = state.config.load();
    !cfg.tmdb_api_key.is_empty() && cfg.tmdb_api_key != "your_tmdb_api_key"
}

fn no_match_key(folder: &PendingFolderRow, effective_hash: i64) -> String {
    serde_json::json!([llm::llm_cache_key(&folder.root_dir, &folder.raw_folder_name), folder.parse_confidence, normalize_for_match(&folder.clean_title),
        folder.en_title.as_deref().map(normalize_for_match), folder.year,
        folder.parsed_tmdb_id, folder.parsed_imdb_id, folder.category, effective_hash]).to_string()
}

enum ResolvedFolder {
    Work { id: i64, source: String, category: String, is_tv: bool, match_tier: i16 },
    LlmIneligible,
    NoMatch,
}

impl ResolvedFolder {
    fn with_tier(self, tier: i16) -> Self {
        match self {
            Self::Work { id, source, category, is_tv, .. } => {
                Self::Work { id, source, category, is_tv, match_tier: tier }
            }
            Self::LlmIneligible => Self::LlmIneligible,
            Self::NoMatch => Self::NoMatch,
        }
    }
}

#[derive(Clone, sqlx::FromRow)]
struct IndexedWork {
    id: i64,
    tmdb_id: Option<i32>,
    metadata_source: String,
    category: String,
    title: String,
    original_title: Option<String>,
    year: Option<i32>,
}

impl IndexedWork {
    fn is_auto_reusable(&self) -> bool {
        self.metadata_source == "tmdb"
            && self.tmdb_id.is_some()
            && self.category != browse_tree::BROWSE_CATEGORY
    }

    fn into_resolution(self, media_type: &str) -> ResolvedFolder {
        ResolvedFolder::Work {
            id: self.id,
            source: self.metadata_source,
            category: self.category,
            is_tv: media_type == "tv",
            match_tier: 1,
        }
    }
}

type TitleKey = (String, Option<i32>, String);

struct ReusableWorks {
    by_tmdb: moka::future::Cache<(String, i32), IndexedWork>,
    by_title: moka::future::Cache<TitleKey, Vec<IndexedWork>>,
}

impl Default for ReusableWorks {
    fn default() -> Self {
        Self {
            by_tmdb: moka::future::Cache::builder()
                .max_capacity(8192).time_to_live(Duration::from_secs(60)).build(),
            by_title: moka::future::Cache::builder()
                .max_capacity(16384).time_to_live(Duration::from_secs(60)).build(),
        }
    }
}

fn reusable_title_key(kind: &str, year: Option<i32>, title: &str) -> TitleKey {
    (kind.to_owned(), year, title.to_lowercase())
}

pub(crate) async fn invalidate_reusable_work(
    state: &AppState,
    media_type: &str,
    tmdb_id: Option<i32>,
    year: Option<i32>,
    title: &str,
    original_title: Option<&str>,
) {
    if let Some(tid) = tmdb_id {
        state
            .scraper
            .runtime
            .reusable_works
            .by_tmdb
            .invalidate(&(media_type.to_owned(), tid))
            .await;
    }
    invalidate_reusable_titles(state, media_type, year, title, original_title).await;
}

async fn invalidate_reusable_titles(
    state: &AppState, kind: &str, year: Option<i32>, title: &str, original_title: Option<&str>,
) {
    let cache = &state.scraper.runtime.reusable_works.by_title;
    for name in std::iter::once(title).chain(original_title) {
        cache.invalidate(&reusable_title_key(kind, year, name)).await;
    }
}

async fn reusable_by_tmdb(state: &AppState, kind: &str, tmdb_id: i32) -> Result<Option<IndexedWork>> {
    let cache = &state.scraper.runtime.reusable_works.by_tmdb;
    let key = (kind.to_owned(), tmdb_id);
    if let Some(work) = cache.get(&key).await {
        return Ok(work.is_auto_reusable().then_some(work));
    }

    let work = sqlx::query_as::<_, IndexedWork>(
        "SELECT id, tmdb_id, metadata_source, category, title, original_title, year FROM media_works
         WHERE tmdb_id = $1 AND media_type = $2
           AND metadata_source = 'tmdb' AND tmdb_id IS NOT NULL AND category <> '网盘目录'",
    )
    .bind(tmdb_id)
    .bind(kind)
    .fetch_optional(&state.db)
    .await?
    .filter(IndexedWork::is_auto_reusable);
    if let Some(work) = &work {
        cache.insert(key, work.clone()).await;
    }
    Ok(work)
}

async fn reusable_by_title(state: &AppState, kind: &str, year: Option<i32>, title: &str) -> Result<Vec<IndexedWork>> {
    // 无年份时，库内只有一条同名记录也无法排除外部同名作品。
    let Some(year) = year else { return Ok(Vec::new()); };
    let cache = &state.scraper.runtime.reusable_works.by_title;
    let key = reusable_title_key(kind, Some(year), title);
    if let Some(mut works) = cache.get(&key).await {
        works.retain(IndexedWork::is_auto_reusable);
        return Ok(works);
    }

    // 两个分支分别使用 title 和 original_title 的表达式索引；仅允许复用经 TMDB 核验且非网盘目录的作品。
    let sql = "(SELECT id, tmdb_id, metadata_source, category, title, original_title, year FROM media_works
          WHERE media_type = $1 AND year = $3
            AND metadata_source = 'tmdb' AND tmdb_id IS NOT NULL AND category <> '网盘目录'
            AND lower(title) = lower($2)
          LIMIT 2)
         UNION
         (SELECT id, tmdb_id, metadata_source, category, title, original_title, year FROM media_works
          WHERE media_type = $1 AND year = $3
            AND metadata_source = 'tmdb' AND tmdb_id IS NOT NULL AND category <> '网盘目录'
            AND original_title IS NOT NULL AND lower(original_title) = lower($2)
          LIMIT 2)
         LIMIT 2";
    let mut works = sqlx::query_as::<_, IndexedWork>(sql)
        .bind(kind).bind(title).bind(year).fetch_all(&state.db).await?;
    works.retain(IndexedWork::is_auto_reusable);
    if !works.is_empty() {
        cache.insert(key, works.clone()).await;
    }
    Ok(works)
}

async fn resolve_folder(
    state: &AppState, folder: &mut PendingFolderRow, kind: &str, generic: bool,
    ep_count: i64, max_season: i32,
) -> Result<ResolvedFolder> {
    if folder.external_id_conflict {
        return Ok(ResolvedFolder::NoMatch);
    }
    let mut titles = vec![folder.clean_title.as_str()];
    if let Some(en) = folder.en_title.as_deref().filter(|t| !t.is_empty() && *t != folder.clean_title.as_str()) {
        titles.push(en);
    }

    let allow_title_search = !generic && folder.parse_confidence > 1;
    // 库内没有可独立核验的 IMDb 字段，双 ID 必须由同类型 TMDB 映射交叉确认。
    if folder.parsed_imdb_id.is_some() {
        if !tmdb_configured(state) { return Ok(ResolvedFolder::NoMatch); }
        let Some(candidate) = find_imdb(state, folder.parsed_imdb_id.as_deref(), kind).await? else {
            return Ok(ResolvedFolder::NoMatch);
        };
        if !matches_external_id(folder.parsed_tmdb_id, candidate.tmdb_id)
            || !year_matches(folder.year, candidate.year)
        {
            return Ok(ResolvedFolder::NoMatch);
        }
        if folder.parsed_tmdb_id.is_none() {
            if generic || titles.iter().any(|title| titles_similar(title, &candidate.title, candidate.original_title.as_deref())) {
                if let Some(work) = resolve_tmdb_candidate(state, &candidate, folder.year, &[]).await? { return Ok(work); }
            }
            return Ok(ResolvedFolder::NoMatch);
        }
    }
    if let Some(id) = folder.parsed_tmdb_id {
        let matches = |title: &str, original: Option<&str>, aliases: &[String], year| {
            year_matches(folder.year, year) && titles.iter().any(|name| {
                !crate::sync::parser::is_generic_non_title(name) && (verify_tmdb_match(TmdbMatch {
                    clean_title: name, local_year: folder.year, ep_count, max_season,
                    strict_title_check: true, media_type: kind, title, original_title: original,
                    alternative_titles: aliases, year,
                }).is_ok()
                    || (folder.year.is_some()
                        && !((ep_count > 1 || max_season > 0) && kind != "tv")
                        && tmdb_id_title_matches(name, title, original, aliases)))
            })
        };
        if let Some(work) = reusable_by_tmdb(state, kind, id).await? {
            if matches(&work.title, work.original_title.as_deref(), &[], work.year) {
                return Ok(work.into_resolution(kind));
            }
        }
        if !tmdb_configured(state) { return Ok(ResolvedFolder::NoMatch); }
        match state.fetch_tmdb_by_id(id, kind).await {
            Ok(meta) if meta.tmdb_id == id && meta.media_type == kind
                && matches(&meta.title, meta.original_title.as_deref(), &meta.extra.alternative_titles, meta.year) =>
                return persist_tmdb(state, meta).await,
            Ok(_) => {}
            Err(e) if tmdb_not_found(&e) => {}
            Err(e) => return Err(e),
        }
        if generic || folder.parsed_imdb_id.is_some() {
            return Ok(ResolvedFolder::NoMatch);
        }
        // 本轮后续搜索和 LLM 均不能再拿已否决的路径 ID 作锚点。
        folder.parsed_tmdb_id = None;
    } else if allow_title_search && folder.parsed_imdb_id.is_none() && folder.parse_confidence == 3 {
        let mut matched: Option<IndexedWork> = None;
        for title in &titles {
            for work in reusable_by_title(state, kind, folder.year, title).await? {
                if !work.is_auto_reusable() { continue; }
                if matched.as_ref().is_some_and(|previous| previous.id != work.id) {
                    return Ok(ResolvedFolder::NoMatch);
                }
                matched = Some(work);
            }
        }
        if let Some(work) = matched {
            return Ok(work.into_resolution(kind));
        }
    }

    if !allow_title_search {
        return Ok(ResolvedFolder::NoMatch);
    }
    if tmdb_configured(state) {
        match search_tmdb_titles(state, &titles, folder.year, kind, folder.parse_confidence == 2, None).await? {
            TitleSearch::Matched(work) => return Ok(work),
            TitleSearch::Ambiguous => return Ok(ResolvedFolder::NoMatch),
            TitleSearch::NoMatch => {}
        }
        match try_catalog_reverse_match(state, folder, kind).await? {
            TitleSearch::Matched(work) => return Ok(work),
            TitleSearch::Ambiguous => return Ok(ResolvedFolder::NoMatch),
            TitleSearch::NoMatch => {}
        }
    }
    resolve_external_titles(state, &folder.category, &titles, folder.year, kind, folder.parse_confidence == 2).await
}

async fn resolve_dated_series(
    state: &AppState, folder: &PendingFolderRow, dates: &HashSet<String>,
    parsed: Option<&llm::LlmExtractResult>,
) -> Result<ResolvedFolder> {
    if folder.external_id_conflict || !tmdb_configured(state)
        || matches!(folder.parse_reason.as_deref(), Some("同目录存在多个外部 ID" | "目录与文件的外部 ID 冲突"))
    {
        return Ok(ResolvedFolder::NoMatch);
    }
    let mut titles = Vec::new();
    if folder.parse_confidence > 1 {
        titles.extend(std::iter::once(folder.clean_title.as_str()).chain(folder.en_title.as_deref())
            .filter(|title| !crate::sync::parser::is_generic_non_title(title)));
    }
    let local_count = titles.len();
    if let Some(parsed) = parsed {
        if !parsed.eligible && titles.is_empty() {
            return Ok(ResolvedFolder::LlmIneligible);
        }
        if parsed.eligible && parsed.media_type == "tv"
            && !folder.year.zip(parsed.year).is_some_and(|(a, b)| a.abs_diff(b) > 1)
        {
            let path = llm_title_path(state, folder).await?;
            for title in llm_search_titles(parsed) {
                if !titles.contains(&title) && is_title_grounded_in_path(title, &path) {
                    titles.push(title);
                }
            }
        }
    }
    if titles.is_empty() {
        return Ok(ResolvedFolder::NoMatch);
    }
    let mut expected_id = folder.parsed_tmdb_id;
    if folder.parsed_imdb_id.is_some() {
        let Some(hit) = find_imdb(state, folder.parsed_imdb_id.as_deref(), "tv").await? else {
            return Ok(ResolvedFolder::NoMatch);
        };
        if !matches_external_id(expected_id, hit.tmdb_id) {
            return Ok(ResolvedFolder::NoMatch);
        }
        expected_id = hit.tmdb_id;
    }
    let mut verified: Option<(ScrapedMetadata, i16)> = None;
    for (index, name) in titles.into_iter().enumerate() {
        let title = normalize_for_match(name);
        let exact = |name: &str, original: Option<&str>| {
            std::iter::once(name).chain(original).any(|s| normalize_for_match(s) == title)
        };
        let ids = if let Some(id) = expected_id {
            vec![id]
        } else {
            let page = state.search_tmdb_candidates_page(name, None, Some("tv"), 1).await?;
            if page.total_pages > 1 || page.total_results as usize > page.candidates.len() {
                return Ok(ResolvedFolder::NoMatch);
            }
            page.candidates.into_iter().filter(|hit| hit.media_type == "tv"
                && exact(&hit.title, hit.original_title.as_deref())).filter_map(|hit| hit.tmdb_id).collect()
        };
        for id in ids {
            if verified.as_ref().is_some_and(|(meta, _)| meta.tmdb_id == id) { continue; }
            let meta = match state.fetch_tmdb_by_id(id, "tv").await {
                Ok(meta) => meta,
                Err(e) if tmdb_not_found(&e) => continue,
                Err(e) => return Err(e),
            };
            if meta.tmdb_id != id || meta.media_type != "tv"
                || !(exact(&meta.title, meta.original_title.as_deref())
                    || meta.extra.alternative_titles.iter().any(|alias| exact(alias, None)))
                || !state.verify_episode_dates(&meta, dates).await? { continue; }
            if verified.is_some() { return Ok(ResolvedFolder::NoMatch); }
            verified = Some((meta, if index < local_count { 1 } else { 3 }));
        }
    }
    match verified {
        Some((meta, tier)) => Ok(persist_tmdb(state, meta).await?.with_tier(tier)),
        None => Ok(ResolvedFolder::NoMatch),
    }
}

async fn resolve_external_titles(
    state: &AppState, category: &str, titles: &[&str], local_year: Option<i32>, kind: &str, exact: bool,
) -> Result<ResolvedFolder> {
    let cfg = state.config.load();
    let source = if category == "动漫" && cfg.scraper_enable_bangumi_fallback {
        "bangumi"
    } else if cfg.scraper_enable_douban_fallback
        && matches!(category, "电影" | "电视剧" | "纪录片" | "综艺") {
        "douban"
    } else {
        return Ok(ResolvedFolder::NoMatch);
    };
    let CandidateSearchOutcome::Hits(hits) =
        search_candidates(state, source, titles, local_year, kind, exact).await?
    else {
        return Ok(ResolvedFolder::NoMatch);
    };
    let [best] = hits.as_slice() else { return Ok(ResolvedFolder::NoMatch); };
    let detail = resolver::fetch_external_detail(state, source, &best.external_id, Some(kind)).await?;
    if detail.candidate.media_type != kind || !year_matches(local_year, detail.candidate.year) {
        return Ok(ResolvedFolder::NoMatch);
    }
    if tmdb_configured(state) {
        let year = local_year.or(detail.candidate.year);
        if let Some(hit) = find_imdb(state, detail.imdb_id.as_deref(), kind).await? {
            if year_matches(year, hit.year) {
                if let Some(work) = resolve_tmdb_candidate(state, &hit, year, &[]).await? { return Ok(work); }
            }
        }
        let aliases: Vec<&str> = detail.candidate.original_title.as_deref().into_iter()
            .chain(detail.aliases.iter().map(String::as_str)).filter(|s| !s.is_empty()).collect();
        match search_tmdb_titles(state, &aliases, year, kind, true, None).await? {
            TitleSearch::Matched(work) => return Ok(work),
            TitleSearch::Ambiguous => return Ok(ResolvedFolder::NoMatch),
            TitleSearch::NoMatch => {}
        }
    }
    Ok(ResolvedFolder::NoMatch)
}

fn year_matches(expected: Option<i32>, actual: Option<i32>) -> bool {
    expected.is_none_or(|year| actual.is_some_and(|other| year.abs_diff(other) <= 1))
}

fn matches_external_id(expected: Option<i32>, actual: Option<i32>) -> bool {
    actual.is_some() && expected.is_none_or(|id| actual == Some(id))
}

fn llm_search_titles(parsed: &llm::LlmExtractResult) -> Vec<&str> {
    let mut titles: Vec<&str> = Vec::new();
    for title in [&parsed.title_zh, &parsed.title_en, &parsed.title_alt].into_iter().flatten() {
        if !crate::sync::parser::is_generic_non_title(title)
            && !titles.iter().any(|other| other.eq_ignore_ascii_case(title))
        {
            titles.push(title);
        }
    }
    titles
}

fn llm_evidence_agrees(kind: &str, ep_count: i64, max_season: i32, local: Option<i32>, proposed: Option<i32>) -> bool {
    (kind == "tv" || (kind == "movie" && ep_count <= 1 && max_season <= 1))
        && !local.zip(proposed).is_some_and(|(a, b)| a.abs_diff(b) > 1)
}

fn is_title_grounded_in_path(candidate: &str, haystack: &str) -> bool {
    let key = |s: &str| normalize_for_match(s).chars()
        .filter(|c| c.is_ascii_alphanumeric() || ('\u{3400}'..='\u{9fff}').contains(c))
        .collect::<String>();
    let title = key(candidate);
    !title.is_empty() && haystack.lines().any(|part| key(part).contains(&title))
}

fn strong_title_overlap(left: &str, right: &str) -> bool {
    let left = normalize_for_match(left);
    let right = normalize_for_match(right);
    if left.chars().count() < 2 || right.chars().count() < 2 {
        return false;
    }
    if left.contains(&right) || right.contains(&left) {
        return true;
    }
    let han = |c: char| ('\u{3400}'..='\u{9fff}').contains(&c);
    left.chars().zip(left.chars().skip(1))
        .any(|(a, b)| han(a) && han(b) && right.contains(&format!("{a}{b}")))
}

async fn llm_title_path(state: &AppState, folder: &PendingFolderRow) -> Result<String> {
    let samples: Vec<String> = sqlx::query_scalar(
        "SELECT concat_ws('/', NULLIF(sub_dir,''), file_name) FROM sync_files
         WHERE folder_id=$1 ORDER BY season_number, episode_number, file_name LIMIT 10",
    ).bind(folder.id).fetch_all(&state.db).await?;
    let root = crate::sync::compose_alist_path(&folder.root_dir, "", "");
    Ok(format!("{}\n{}\n{}", root, folder.raw_folder_name, samples.join("\n")))
}

async fn resolve_llm_result(
    state: &AppState, folder: &PendingFolderRow, parsed: llm::LlmExtractResult,
    ep_count: i64, max_season: i32,
) -> Result<ResolvedFolder> {
    if !parsed.eligible {
        return Ok(ResolvedFolder::LlmIneligible);
    }
    if folder.external_id_conflict
        || matches!(
            folder.parse_reason.as_deref(),
            Some("同目录存在多个外部 ID" | "目录与文件的外部 ID 冲突")
        )
    {
        return Ok(ResolvedFolder::NoMatch);
    }
    let kind = parsed.media_type.as_str();
    let titles = llm_search_titles(&parsed);
    if titles.is_empty() || !llm_evidence_agrees(kind, ep_count, max_season, folder.year, parsed.year) {
        return Ok(ResolvedFolder::NoMatch);
    }
    let year = folder.year.or(parsed.year);
    let expected_id = if folder.parsed_imdb_id.is_some() {
        if !tmdb_configured(state) { return Ok(ResolvedFolder::NoMatch); }
        let Some(hit) = find_imdb(state, folder.parsed_imdb_id.as_deref(), kind).await? else {
            return Ok(ResolvedFolder::NoMatch);
        };
        if !matches_external_id(folder.parsed_tmdb_id, hit.tmdb_id) || !year_matches(year, hit.year) {
            return Ok(ResolvedFolder::NoMatch);
        }
        hit.tmdb_id
    } else {
        folder.parsed_tmdb_id
    };
    let path = llm_title_path(state, folder).await?;
    let (direct, outside): (Vec<_>, Vec<_>) = titles.into_iter().partition(|title| {
        is_title_grounded_in_path(title, &path)
    });

    // 路径 ID 只约束候选，低置信目录可能尚未核验该 ID 对应的片名。
    let mut matched: Option<IndexedWork> = None;
    for title in &direct {
        for work in reusable_by_title(state, kind, year, title).await? {
            if !work.is_auto_reusable() { continue; }
            if matched.as_ref().is_some_and(|other| other.id != work.id) {
                return Ok(ResolvedFolder::NoMatch);
            }
            matched = Some(work);
        }
    }
    if let Some(work) = matched {
        if !matches_external_id(expected_id, work.tmdb_id) {
            return Ok(ResolvedFolder::NoMatch);
        }
        return Ok(work.into_resolution(kind).with_tier(3));
    }
    if !tmdb_configured(state) { return Ok(ResolvedFolder::NoMatch); }
    if !direct.is_empty() {
        match search_tmdb_titles(state, &direct, year, kind, true, expected_id).await? {
            TitleSearch::Matched(work) => return Ok(work.with_tier(3)),
            TitleSearch::Ambiguous => return Ok(ResolvedFolder::NoMatch),
            TitleSearch::NoMatch => {}
        }
    }
    if expected_id.is_some() { return Ok(ResolvedFolder::NoMatch); }

    // 外库回查与直接搜索使用同一组有路径依据的片名。
    let mut evidence = vec![folder.clean_title.as_str(), folder.raw_folder_name.as_str()];
    if let Some(zh) = parsed.title_zh.as_deref().filter(|zh| direct.contains(zh)) {
        evidence.push(zh);
    }
    if !direct.is_empty() {
        let work = resolve_external_titles(state, &folder.category, &direct, year, kind, true).await?;
        if matches!(work, ResolvedFolder::Work { .. }) { return Ok(work.with_tier(3)); }
    }
    let aliases: Vec<_> = outside.into_iter().filter(|&title| {
        Some(title) == parsed.title_en.as_deref() || Some(title) == parsed.title_alt.as_deref()
    }).collect();
    if !aliases.is_empty() {
        if let CandidateSearchOutcome::Hits(hits) = search_candidates(state, "tmdb", &aliases, year, kind, true).await? {
            if let [hit] = hits.as_slice() {
                if let Some(work) = resolve_tmdb_candidate(state, hit, year, &evidence).await? {
                    return Ok(work.with_tier(3));
                }
            }
        }
    }
    Ok(ResolvedFolder::NoMatch)
}

async fn try_catalog_reverse_match(
    state: &AppState, folder: &PendingFolderRow, kind: &str,
) -> Result<TitleSearch> {
    use catalog_matcher::CatalogMatch;
    if !state.config.load().scraper_enable_catalog_reverse_match {
        return Ok(TitleSearch::NoMatch);
    }
    let sample_file: Option<String> = sqlx::query_scalar(
        "SELECT file_name FROM sync_files WHERE folder_id = $1 ORDER BY id ASC LIMIT 1",
    ).bind(folder.id).fetch_optional(&state.db).await?;
    let hit = match catalog_matcher::match_catalog_in_db(
        &state.db, kind, &folder.raw_folder_name, &folder.clean_title, folder.year, sample_file.as_deref(),
    ).await? {
        CatalogMatch::Hit(hit) => hit,
        CatalogMatch::Ambiguous => return Ok(TitleSearch::Ambiguous),
        CatalogMatch::NoMatch => return Ok(TitleSearch::NoMatch),
    };
    let expected = folder.year.or(hit.year);
    if let Some(tid) = hit.tmdb_id {
        if let Some(work) = reusable_by_tmdb(state, kind, tid).await? {
            if year_matches(expected, work.year) && titles_similar(&hit.title, &work.title, work.original_title.as_deref()) {
                return Ok(TitleSearch::Matched(work.into_resolution(kind).with_tier(2)));
            }
            return Ok(TitleSearch::Ambiguous);
        }
        match state.fetch_tmdb_by_id(tid, kind).await {
            Ok(meta) if year_matches(expected, meta.year)
                && titles_similar(&hit.title, &meta.title, meta.original_title.as_deref()) => {
                return Ok(TitleSearch::Matched(persist_tmdb(state, meta).await?.with_tier(2)));
            }
            Ok(_) => return Ok(TitleSearch::Ambiguous),
            Err(e) if tmdb_not_found(&e) => {}
            Err(e) => return Err(e),
        }
    }
    if let Some(candidate) = find_imdb(state, hit.imdb_id.as_deref(), kind).await? {
        if !year_matches(expected, candidate.year) { return Ok(TitleSearch::Ambiguous); }
        if let Some(work) = resolve_tmdb_candidate(state, &candidate, expected, &[]).await? {
            return Ok(TitleSearch::Matched(work.with_tier(2)));
        }
    }
    Ok(match search_tmdb_titles(state, &[&hit.title], expected, kind, true, None).await? {
        TitleSearch::Matched(work) => TitleSearch::Matched(work.with_tier(2)),
        result => result,
    })
}

fn tmdb_not_found(error: &anyhow::Error) -> bool {
    error.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status)
        == Some(reqwest::StatusCode::NOT_FOUND)
}

async fn find_imdb(state: &AppState, id: Option<&str>, kind: &str) -> Result<Option<resolver::ExternalSearchCandidate>> {
    let Some(id) = id else { return Ok(None); };
    let mut hits = state.find_tmdb_by_imdb_id(id).await?.into_iter().filter(|hit| hit.media_type == kind);
    let first = hits.next();
    Ok(first.filter(|candidate| hits.all(|other| other.tmdb_id == candidate.tmdb_id)))
}

enum TitleSearch {
    NoMatch,
    Ambiguous,
    Matched(ResolvedFolder),
}

fn eligible_yearless_title(title: &str) -> bool {
    crate::sync::recognizer::distinctive_title(title)
        && !crate::sync::parser::is_generic_non_title(title)
}

// 同一作品可能同时命中译名和原名，只有不同 ID 才构成歧义。
fn collect_exact_matches(
    matches: &mut Vec<resolver::ExternalSearchCandidate>, title: &str,
    candidates: Vec<resolver::ExternalSearchCandidate>,
) {
    let query = normalize_for_match(title);
    for hit in candidates {
        let exact = normalize_for_match(&hit.title) == query
            || hit.original_title.as_deref().is_some_and(|name| normalize_for_match(name) == query);
        if exact && !matches.iter().any(|m| m.external_id == hit.external_id) {
            matches.push(hit);
            if matches.len() == 2 { break; }
        }
    }
}

const MAX_TMDB_DISAMBIGUATION_PAGES: u32 = 3;

#[derive(Debug)]
enum CandidateSearchOutcome {
    Hits(Vec<resolver::ExternalSearchCandidate>),
    Ambiguous,
}

async fn search_yearless_with_fetcher<'a, F, Fut>(
    source: &str,
    titles: &[&'a str],
    mut fetch_page: F,
) -> Result<CandidateSearchOutcome>
where
    F: FnMut(&'a str, u32) -> Fut,
    Fut: std::future::Future<Output = Result<resolver::ExternalSearchPage>>,
{
    let mut matches = Vec::new();
    let mut unverified_overflow = false;
    for &title in titles.iter().filter(|t| eligible_yearless_title(t)) {
        let first = fetch_page(title, 1).await?;
        let first_len = first.candidates.len();
        collect_exact_matches(&mut matches, title, first.candidates);
        if matches.len() >= 2 {
            return Ok(CandidateSearchOutcome::Ambiguous);
        }
        if source == "tmdb" && first.total_pages > 1 {
            let scan_limit = first.total_pages.min(MAX_TMDB_DISAMBIGUATION_PAGES);
            for page in 2..=scan_limit {
                let next = fetch_page(title, page).await?;
                collect_exact_matches(&mut matches, title, next.candidates);
                if matches.len() >= 2 {
                    return Ok(CandidateSearchOutcome::Ambiguous);
                }
            }
            if first.total_pages > scan_limit {
                unverified_overflow = true;
            }
        } else if source == "tmdb" && first.total_results as usize > first_len {
            unverified_overflow = true;
        }
    }
    if matches.len() >= 2 || (matches.len() == 1 && unverified_overflow) {
        return Ok(CandidateSearchOutcome::Ambiguous);
    }
    Ok(CandidateSearchOutcome::Hits(matches))
}

async fn search_year_candidates_with_fetcher<'a, F, Fut>(
    source: &str,
    titles: &[&'a str],
    year: i32,
    kind: &str,
    exact: bool,
    mut fetch_page: F,
) -> Result<CandidateSearchOutcome>
where
    F: FnMut(&'a str, Option<i32>, u32) -> Fut,
    Fut: std::future::Future<Output = Result<resolver::ExternalSearchPage>>,
{
    let mut best_score = 0;
    let mut best: Vec<resolver::ExternalSearchCandidate> = Vec::new();
    let mut overflow_exact_year = false;
    let mut overflow_adjacent_year = false;

    let query_years: Vec<Option<i32>> = if source == "tmdb" {
        let mut years = vec![Some(year)];
        if let Some(prev) = year.checked_sub(1) {
            years.push(Some(prev));
        }
        if let Some(next) = year.checked_add(1) {
            years.push(Some(next));
        }
        years
    } else {
        vec![Some(year)]
    };

    let absorb = |best: &mut Vec<resolver::ExternalSearchCandidate>,
                  best_score: &mut i32,
                  title: &str,
                  hits: Vec<resolver::ExternalSearchCandidate>| {
        let require_exact = exact || !eligible_yearless_title(title);
        for hit in hits {
            if !year_matches(Some(year), hit.year) {
                continue;
            }
            let accepted = if require_exact {
                resolver::similarity(title, &hit.title) == 100
                    || hit
                        .original_title
                        .as_deref()
                        .is_some_and(|name| resolver::similarity(title, name) == 100)
            } else {
                titles_similar(title, &hit.title, hit.original_title.as_deref())
            };
            if !accepted {
                continue;
            }
            let score = resolver::score(&hit, title, Some(year), Some(kind));
            if score > *best_score {
                best.clear();
                *best_score = score;
            }
            if score == *best_score && !best.iter().any(|other| other.external_id == hit.external_id)
            {
                best.push(hit);
            }
        }
    };

    // 年份差覆盖 y / y-1 / y+1；当 y 年已取得 > 225 分（相邻年理论上限）或溢出且已有候选时早停，避免多余 TMDB 请求。
    for query_year in query_years {
        for &title in titles {
            let first = fetch_page(title, query_year, 1).await?;
            let first_len = first.candidates.len();
            absorb(&mut best, &mut best_score, title, first.candidates);
            if source == "tmdb" && first.total_pages > 1 {
                let scan_limit = first.total_pages.min(MAX_TMDB_DISAMBIGUATION_PAGES);
                for page in 2..=scan_limit {
                    let next = fetch_page(title, query_year, page).await?;
                    absorb(&mut best, &mut best_score, title, next.candidates);
                }
                if first.total_pages > scan_limit {
                    if query_year == Some(year) {
                        overflow_exact_year = true;
                    } else {
                        overflow_adjacent_year = true;
                    }
                }
            } else if source == "tmdb" && first.total_results as usize > first_len {
                if query_year == Some(year) {
                    overflow_exact_year = true;
                } else {
                    overflow_adjacent_year = true;
                }
            }
        }
        if query_year == Some(year) && (best_score > 225 || (overflow_exact_year && !best.is_empty())) {
            break;
        }
    }

    if best.len() > 1 {
        return Ok(CandidateSearchOutcome::Ambiguous);
    }
    if best.len() == 1 && (overflow_exact_year || (overflow_adjacent_year && best_score <= 225)) {
        return Ok(CandidateSearchOutcome::Ambiguous);
    }
    Ok(CandidateSearchOutcome::Hits(best))
}

async fn search_candidates(
    state: &AppState, source: &str, titles: &[&str], year: Option<i32>, kind: &str, exact: bool,
) -> Result<CandidateSearchOutcome> {
    let Some(y) = year else {
        return search_yearless_with_fetcher(source, titles, |title, page| async move {
            resolver::search_external_candidates_page(state, source, title, None, Some(kind), page)
                .await
        })
        .await;
    };
    search_year_candidates_with_fetcher(source, titles, y, kind, exact, |title, query_year, page| async move {
        resolver::search_external_candidates_page(
            state,
            source,
            title,
            query_year,
            Some(kind),
            page,
        )
        .await
    })
    .await
}

async fn search_tmdb_titles(
    state: &AppState, titles: &[&str], year: Option<i32>, kind: &str, exact: bool, expected_id: Option<i32>,
) -> Result<TitleSearch> {
    let hits = match search_candidates(state, "tmdb", titles, year, kind, exact).await? {
        CandidateSearchOutcome::Ambiguous => return Ok(TitleSearch::Ambiguous),
        CandidateSearchOutcome::Hits(hits) => hits,
    };
    Ok(match hits.as_slice() {
        [] => TitleSearch::NoMatch,
        [hit] if matches_external_id(expected_id, hit.tmdb_id) => resolve_tmdb_candidate(state, hit, year, &[]).await?.map_or(TitleSearch::NoMatch, TitleSearch::Matched),
        _ => TitleSearch::Ambiguous,
    })
}

async fn resolve_tmdb_candidate(
    state: &AppState, candidate: &resolver::ExternalSearchCandidate, local_year: Option<i32>,
    literal_evidence: &[&str],
) -> Result<Option<ResolvedFolder>> {
    let Some(id) = candidate.tmdb_id else { return Ok(None); };
    let consistent = |title: &str, original: Option<&str>, year: Option<i32>| {
        year_matches(candidate.year, year) && year_matches(local_year, year)
            && (literal_evidence.is_empty() || std::iter::once(title).chain(original)
                .any(|name| literal_evidence.iter().any(|local| strong_title_overlap(name, local))))
            && std::iter::once(candidate.title.as_str()).chain(candidate.original_title.as_deref())
                .any(|name| titles_similar(name, title, original))
    };
    if let Some(work) = reusable_by_tmdb(state, &candidate.media_type, id).await? {
        if consistent(&work.title, work.original_title.as_deref(), work.year) {
            return Ok(Some(work.into_resolution(&candidate.media_type)));
        }
        return Ok(None);
    }
    match state.fetch_tmdb_by_id(id, &candidate.media_type).await {
        Ok(meta) if consistent(&meta.title, meta.original_title.as_deref(), meta.year) =>
            Ok(Some(persist_tmdb(state, meta).await?)),
        Ok(_) => Ok(None),
        Err(e) if tmdb_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

async fn persist_tmdb(state: &AppState, meta: ScrapedMetadata) -> Result<ResolvedFolder> {
    let id = upsert_media_work(state, &meta, WorkUpsertMode::MetadataRefreshOnly).await?;
    Ok(ResolvedFolder::Work {
        id,
        source: "tmdb".into(),
        category: meta.category,
        is_tv: meta.media_type == "tv",
        match_tier: 1,
    })
}

/// 刷新正式作品（扩展元数据 + 剧集季/分集）
pub async fn scrape_work_seasons_by_id(state: &AppState, work_id: i64, is_p0: bool) -> Result<()> {
    scrape_work_by_id(state, work_id, is_p0, true).await
}

async fn scrape_work_by_id(state: &AppState, work_id: i64, is_p0: bool, fetch_seasons: bool) -> Result<()> {
    let _activity = state.scraper.runtime.begin_task();
    let row: Option<WorkSummaryRow> = sqlx::query_as(
        "SELECT id, media_type, tmdb_id, title, year, is_locked, metadata_refresh_requested, metadata_retry_count FROM media_works WHERE id = $1",
    )
    .bind(work_id)
    .fetch_optional(&state.db)
    .await?;

    let Some(work) = row else {
        return Ok(());
    };
    state
        .scraper
        .runtime
        .set_current_item(Some(work.title.clone()));

    let Some(tid) = work.tmdb_id else {
        return Ok(());
    };

    if !tmdb_configured(state) { return Ok(()); }

    if !work.is_locked && work.metadata_refresh_requested {
        match state
            .fetch_tmdb_by_id(tid, &work.media_type)
            .await
        {
            Ok(meta) if meta.media_type == work.media_type => {
                let _ =
                    upsert_media_work(state, &meta, WorkUpsertMode::MetadataRefreshOnly).await?;
                invalidate_admin_stats(state);
            }
            Ok(meta) => {
                let err = anyhow::anyhow!(
                    "刷新作品元数据返回类型不匹配 work_id={} expected={} actual={} tmdb_id={}",
                    work.id,
                    work.media_type,
                    meta.media_type,
                    meta.tmdb_id
                );
                let retries = work.metadata_retry_count.saturating_add(1);
                if let Err(update_err) = sqlx::query(
                    "UPDATE media_works SET metadata_retry_count = $2, metadata_retry_at = NOW() + INTERVAL '1 day' WHERE id = $1",
                )
                .bind(work.id)
                .bind(retries)
                .execute(&state.db)
                .await
                {
                    error!("更新作品元数据重试状态失败 work_id={}: {:#}", work.id, update_err);
                }
                return Err(err);
            }
            Err(e) => {
                let retries = work.metadata_retry_count.saturating_add(1);
                if let Err(update_err) = sqlx::query(
                    "UPDATE media_works SET metadata_retry_count = $2, metadata_retry_at = NOW() + INTERVAL '1 day' WHERE id = $1",
                )
                .bind(work.id)
                .bind(retries)
                .execute(&state.db)
                .await
                {
                    error!("更新作品元数据重试状态失败 work_id={}: {:#}", work.id, update_err);
                }
                return Err(e);
            }
        }
    }

    if fetch_seasons && work.media_type == "tv" {
        scrape_tv_seasons(state, work.id, tid, work.year, is_p0).await?;
    }
    Ok(())
}

/// 刮削正式剧集作品的季与单集元数据（全库单份存储在 work_seasons / work_episodes）
pub async fn scrape_tv_seasons(
    state: &AppState,
    work_id: i64,
    tmdb_id: i32,
    series_year: Option<i32>,
    is_p0: bool,
) -> Result<()> {
    let _activity = state.scraper.runtime.begin_task();
    // 1. 确保所有关联物理源包含的季都在 work_seasons 中存在
    sqlx::query(
        r#"
        INSERT INTO work_seasons (work_id, season_number, name, scrape_attempts)
        SELECT DISTINCT
            $1,
            CASE WHEN (sf.flags & 1) <> 0 AND (sf.flags & 2) = 0 THEN 0 ELSE sf.season_number END,
            CASE WHEN sf.season_number = 0 OR ((sf.flags & 1) <> 0 AND (sf.flags & 2) = 0) THEN '特别篇' ELSE '第 ' || sf.season_number || ' 季' END,
            0
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE f.work_id = $1 AND f.is_ignored = FALSE
        ON CONFLICT (work_id, season_number) DO NOTHING
        "#,
    )
    .bind(work_id)
    .execute(&state.db)
    .await?;

    // 确保新同步进来的单集占位在 work_episodes 中存在（仅统计集号已解开的目录，避免碰撞目录的假 S01E01 污染分集占位）
    sqlx::query(
        r#"
        INSERT INTO work_episodes (work_id, season_number, episode_number, meta_incomplete)
        SELECT DISTINCT $1, sf.season_number, sf.episode_number, TRUE
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE f.work_id = $1 AND f.is_ignored = FALSE AND f.episodes_unresolved = FALSE
          AND (sf.air_date IS NULL OR (sf.flags & 2) <> 0)
          AND ((sf.flags & 1) = 0 OR (sf.flags & 2) <> 0 OR sf.season_number=0)
        ON CONFLICT (work_id, season_number, episode_number) DO NOTHING
        "#,
    )
    .bind(work_id)
    .execute(&state.db)
    .await?;

    let cooldown_hours = if is_p0 { 12 } else { 24 };
    let cutoff = Utc::now() - ChronoDuration::hours(cooldown_hours);

    let pending_seasons: Vec<(i32, i32)> = sqlx::query_as(
        r#"
        SELECT s.season_number, s.scrape_attempts
        FROM work_seasons s
        WHERE s.work_id = $1
          AND s.scrape_attempts >= 0
          AND (
              s.scrape_attempts = 0
              OR (
                  s.scrape_attempts BETWEEN 1 AND 4
                  AND EXISTS (
                      SELECT 1 FROM work_episodes e
                      WHERE e.work_id = $1
                        AND e.season_number = s.season_number
                        AND e.meta_incomplete = TRUE
                        AND e.updated_at <= $2
                  )
              )
              OR EXISTS (
                  SELECT 1 FROM work_episodes e
                  WHERE e.work_id = $1
                    AND e.season_number = s.season_number
                    AND e.still_path IS NULL
                    AND e.overview IS NULL
                    AND e.meta_incomplete = TRUE
              )
          )
        ORDER BY s.season_number ASC
        "#,
    )
    .bind(work_id)
    .bind(cutoff)
    .fetch_all(&state.db)
    .await?;

    let current_year = Utc::now().year();
    let mut season_image_changed = false;
    let mut updated_season_posters = HashSet::new();
    let mut updated_still_episodes = HashSet::new();
    let mut specials_available = true;

    for (season_num, attempts) in pending_seasons {
        let episode_season = i16::try_from(season_num)?;
        let next_attempt = (attempts.max(0) + 1).min(5);
        match state.fetch_tmdb_season(tmdb_id, season_num).await {
            Ok(Some(season_meta)) => {
                if let Some(new_poster) = season_meta.poster_path.as_ref() {
                    let old_poster: Option<Option<String>> = sqlx::query_scalar(
                        "SELECT poster_path FROM work_seasons WHERE work_id = $1 AND season_number = $2",
                    )
                    .bind(work_id)
                    .bind(season_num)
                    .fetch_optional(&state.db)
                    .await?;
                    if old_poster.as_ref().and_then(Option::as_ref) != Some(new_poster) {
                        season_image_changed = true;
                        updated_season_posters.insert(season_num);
                    }
                }
                sqlx::query(
                    r#"
                    UPDATE work_seasons SET
                        name = COALESCE($1, name),
                        overview = COALESCE($2, overview),
                        poster_path = COALESCE($3, poster_path),
                        air_date = COALESCE($4, air_date),
                        scrape_attempts = $5,
                        episode_count = $8
                    WHERE work_id = $6 AND season_number = $7
                    "#,
                )
                .bind(&season_meta.name)
                .bind(&season_meta.overview)
                .bind(&season_meta.poster_path)
                .bind(&season_meta.air_date)
                .bind(next_attempt)
                .bind(work_id)
                .bind(season_num)
                .bind(season_meta.episodes.len() as i32)
                .execute(&state.db)
                .await?;

                let has_any_air_date = season_meta.episodes.iter().any(|e| e.air_date.is_some());
                let season_is_ongoing = season_meta
                    .episodes
                    .iter()
                    .any(|e| is_air_date_recent(e.air_date.as_deref(), 35))
                    || (!has_any_air_date
                        && series_year.map(|y| y >= current_year - 1).unwrap_or(false));

                let old_stills: HashMap<i16, Option<String>> = sqlx::query_as(
                    "SELECT episode_number, still_path FROM work_episodes WHERE work_id = $1 AND season_number = $2",
                )
                .bind(work_id)
                .bind(episode_season)
                .fetch_all(&state.db)
                .await?
                .into_iter()
                .collect();
                let mut ep_nums = Vec::with_capacity(season_meta.episodes.len());
                let mut names = Vec::with_capacity(season_meta.episodes.len());
                let mut overviews = Vec::with_capacity(season_meta.episodes.len());
                let mut still_paths = Vec::with_capacity(season_meta.episodes.len());
                let mut air_dates = Vec::with_capacity(season_meta.episodes.len());
                let mut runtimes = Vec::with_capacity(season_meta.episodes.len());
                let mut incompletes = Vec::with_capacity(season_meta.episodes.len());

                for ep in season_meta.episodes {
                    let episode_number = i16::try_from(ep.episode_number)?;
                    if ep.still_path.is_some()
                        && old_stills.get(&episode_number) != Some(&ep.still_path)
                    {
                        updated_still_episodes.insert((season_num, ep.episode_number));
                    }
                    let has_still = ep.still_path.is_some();
                    let has_overview = ep.overview.is_some();
                    let has_real_name = ep
                        .name
                        .as_deref()
                        .map(|n| !is_placeholder_episode_title(n, ep.episode_number))
                        .unwrap_or(false);

                    let is_complete = has_still && has_overview && has_real_name;
                    let ep_is_recent = is_air_date_recent(ep.air_date.as_deref(), 30)
                        || (ep.air_date.is_none() && season_is_ongoing);
                    let keep_incomplete = !is_complete && ep_is_recent && next_attempt < 5;

                    ep_nums.push(episode_number);
                    names.push(ep.name);
                    overviews.push(ep.overview);
                    still_paths.push(ep.still_path);
                    air_dates.push(ep.air_date);
                    runtimes.push(i16::try_from(ep.runtime.unwrap_or(0))?);
                    incompletes.push(keep_incomplete);
                }

                if !ep_nums.is_empty() {
                    sqlx::query(
                        r#"
                        INSERT INTO work_episodes (
                            work_id, season_number, episode_number, title, overview,
                            still_path, air_date, runtime, meta_incomplete, updated_at
                        )
                        SELECT
                            $8, $9, src.episode_number, src.name, src.overview,
                            src.still_path, src.air_date, src.runtime, src.incomplete, NOW()
                        FROM UNNEST(
                            $1::int2[], $2::varchar[], $3::text[], $4::varchar[], $5::varchar[], $6::int2[], $7::bool[]
                        ) AS src(episode_number, name, overview, still_path, air_date, runtime, incomplete)
                        ON CONFLICT (work_id, season_number, episode_number) DO UPDATE SET
                            title = COALESCE(EXCLUDED.title, work_episodes.title),
                            overview = COALESCE(EXCLUDED.overview, work_episodes.overview),
                            still_path = COALESCE(EXCLUDED.still_path, work_episodes.still_path),
                            air_date = COALESCE(EXCLUDED.air_date, work_episodes.air_date),
                            runtime = CASE WHEN EXCLUDED.runtime > 0 THEN EXCLUDED.runtime ELSE work_episodes.runtime END,
                            meta_incomplete = EXCLUDED.meta_incomplete,
                            updated_at = NOW()
                        "#,
                    )
                    .bind(&ep_nums)
                    .bind(&names)
                    .bind(&overviews)
                    .bind(&still_paths)
                    .bind(&air_dates)
                    .bind(&runtimes)
                    .bind(&incompletes)
                    .bind(work_id)
                    .bind(episode_season)
                    .execute(&state.db)
                    .await?;
                }

                let unindexed_incomplete = season_is_ongoing && next_attempt < 5;
                sqlx::query(
                    r#"
                    UPDATE work_episodes SET
                        meta_incomplete = $1,
                        updated_at = NOW()
                    WHERE work_id = $2
                      AND season_number = $3
                      AND NOT (episode_number = ANY($4))
                      AND (season_number <> 0 OR air_date IS NULL OR title IS NULL OR title NOT LIKE air_date || ' · %')
                    "#,
                )
                .bind(unindexed_incomplete)
                .bind(work_id)
                .bind(episode_season)
                .bind(&ep_nums)
                .execute(&state.db)
                .await?;

                info!(
                    "📺 [SeasonScraper] 剧集 work_id={} (tmdb_id={}) S{:02} 分集刮削完成 (TMDB集数={}, 尝试={}/5)",
                    work_id,
                    tmdb_id,
                    season_num,
                    ep_nums.len(),
                    next_attempt
                );
            }
            Ok(None) => {
                sqlx::query(
                    "UPDATE work_seasons SET scrape_attempts = -1 WHERE work_id = $1 AND season_number = $2",
                )
                .bind(work_id)
                .bind(season_num)
                .execute(&state.db)
                .await?;

                sqlx::query(
                    "UPDATE work_episodes SET meta_incomplete = FALSE, updated_at = NOW() WHERE work_id = $1 AND season_number = $2",
                )
                .bind(work_id)
                .bind(episode_season)
                .execute(&state.db)
                .await?;
            }
            Err(e) => {
                if season_num == 0 { specials_available = false; }
                debug!(
                    "拉取 TMDB 剧集季失败 (tmdb_id={}, S{:02}): {:#}",
                    tmdb_id, season_num, e
                );
                sqlx::query(
                    "UPDATE work_seasons SET scrape_attempts = LEAST(GREATEST(scrape_attempts, 0) + 1, 5) WHERE work_id = $1 AND season_number = $2",
                )
                .bind(work_id)
                .bind(season_num)
                .execute(&state.db)
                .await?;

                sqlx::query(
                    "UPDATE work_episodes SET meta_incomplete = TRUE, updated_at = NOW() WHERE work_id = $1 AND season_number = $2 AND still_path IS NULL AND overview IS NULL",
                )
                .bind(work_id)
                .bind(episode_season)
                .execute(&state.db)
                .await?;
            }
        }
    }

    align_dated_episodes(state, work_id, specials_available).await?;

    for season_num in updated_season_posters {
        state
            .caches
            .image_meta_cache
            .invalidate(&format!("season_{work_id}_{season_num}:Primary"))
            .await;
    }
    for (season_num, episode_num) in &updated_still_episodes {
        for key in [
            format!("ep_{work_id}_{season_num}_{episode_num}:Primary"),
            format!("ep_{work_id}_{season_num}_{episode_num}:Backdrop"),
        ] {
            state.caches.image_meta_cache.invalidate(&key).await;
        }
    }
    if season_image_changed || !updated_still_episodes.is_empty() {
        invalidate_work_image_meta(&state.caches.image_meta_cache, work_id).await;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct DatedFile {
    id: i64,
    file_name: String,
    season_number: i16,
    episode_number: i16,
    air_date: String,
    sub_title: Option<String>,
    is_special: bool,
}

#[derive(sqlx::FromRow)]
struct DatedEpisode {
    season_number: i16,
    episode_number: i16,
    title: Option<String>,
    air_date: Option<String>,
}

async fn align_dated_episodes(state: &AppState, work_id: i64, specials_available: bool) -> Result<()> {
    let mut tx = state.db.begin().await?;
    // 与 SyncStreamSession 保持一致的锁序：先按主键序锁 sync_files，再锁 media_works，避免同步与分集对齐 AB-BA 死锁。
    let mut files: Vec<DatedFile> = sqlx::query_as(
        "SELECT sf.id,sf.file_name,sf.season_number,sf.episode_number,sf.air_date,sf.sub_title,(sf.flags & $2) <> 0 AS is_special
         FROM sync_files sf JOIN sync_folders f ON f.id=sf.folder_id
         WHERE f.work_id=$1 AND NOT f.is_ignored AND (sf.flags & $3) = 0 AND sf.air_date IS NOT NULL
         ORDER BY sf.id FOR UPDATE OF sf",
    ).bind(work_id).bind(FLAG_IS_SPECIAL).bind(FLAG_MANUAL_OVERRIDE).fetch_all(&mut *tx).await?;
    if files.is_empty() { return Ok(()); }
    files.sort_by(|a, b| a.air_date.cmp(&b.air_date).then_with(|| a.id.cmp(&b.id)));
    sqlx::query("SELECT id FROM media_works WHERE id=$1 FOR NO KEY UPDATE")
        .bind(work_id).execute(&mut *tx).await?;
    let mut episodes: Vec<DatedEpisode> = sqlx::query_as(
        "SELECT season_number,episode_number,title,air_date FROM work_episodes
         WHERE work_id=$1 AND (season_number=0 OR air_date IS NOT NULL)",
    ).bind(work_id).fetch_all(&mut *tx).await?;
    let mut last_special = episodes.iter().filter(|e| e.season_number == 0)
        .map(|e| e.episode_number).max().unwrap_or(0);
    for file in files {
        if crate::sync::batch_db::has_explicit_episode(&file.file_name) { continue; }
        if file.is_special && !specials_available { continue; }
        let Ok(date) = NaiveDate::parse_from_str(&file.air_date, "%Y-%m-%d") else { continue; };
        let season = if file.is_special { 0 } else { file.season_number };
        if !file.is_special && season == 0 { continue; }
        let official = episodes.iter().filter(|e| e.season_number == season).filter_map(|episode| {
            let air_date = episode.air_date.as_deref()?;
            let episode_date = NaiveDate::parse_from_str(air_date, "%Y-%m-%d").ok()?;
            let days = (episode_date - date).num_days().abs();
            if days > 1 { return None; }
            let title = episode.title.as_deref().unwrap_or("");
            if file.is_special && title.strip_prefix(air_date).is_some_and(|suffix| suffix.starts_with(" · ")) {
                return None;
            }
            let similarity = file.sub_title.as_deref().map_or(0, |sub| resolver::similarity(sub,title));
            if file.is_special && similarity < 70 { return None; }
            let rank = if file.is_special { (similarity, -days) } else { (0, -days) };
            Some((rank, episode.episode_number))
        }).collect::<Vec<_>>();
        let best = official.iter().max_by_key(|(rank,_)| rank);
        let target = if let Some((_, episode)) = best.filter(|(rank,_)| official.iter().filter(|(r,_)| r == rank).count() == 1) {
            *episode
        } else if file.is_special {
            let local_title: String = format!("{} · {}", file.air_date, file.sub_title.as_deref()
                .filter(|s| !s.trim().is_empty()).unwrap_or("特别篇")).chars().take(255).collect();
            if let Some(existing) = episodes.iter().find(|e| e.season_number == 0
                && e.air_date.as_deref() == Some(file.air_date.as_str()) && e.title.as_deref() == Some(local_title.as_str())) {
                existing.episode_number
            } else {
                last_special = last_special.checked_add(1).ok_or_else(|| anyhow::anyhow!("特别篇集号超出范围"))?;
                sqlx::query(
                    "INSERT INTO work_episodes (work_id,season_number,episode_number,title,air_date)
                     VALUES ($1,0,$2,$3,$4)",
                ).bind(work_id).bind(last_special).bind(&local_title).bind(&file.air_date).execute(&mut *tx).await?;
                episodes.push(DatedEpisode { season_number: 0, episode_number: last_special,
                    title: Some(local_title), air_date: Some(file.air_date.clone()) });
                last_special
            }
        } else { continue; };
        if (file.season_number, file.episode_number) != (season, target) {
            sqlx::query("UPDATE sync_files SET season_number=$1,episode_number=$2,updated_at=NOW() WHERE id=$3 AND (flags & $4) = 0")
                .bind(season).bind(target).bind(file.id).bind(FLAG_MANUAL_OVERRIDE).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// 人工绑定 TMDB ID 或无 TMDB 强行发布到正式作品表
pub async fn promote_folder_manually(
    state: &AppState,
    folder_id: i64,
    tmdb_id: Option<i32>,
    media_type: Option<&str>,
    quick_publish: bool,
) -> Result<i64> {
    if let Some(tid) = tmdb_id {
        let folder_row: (String, String, Option<i32>) = sqlx::query_as(
            "SELECT inferred_media_type, clean_title, year::int FROM sync_folders WHERE id = $1",
        )
        .bind(folder_id)
        .fetch_one(&state.db)
        .await?;

        let mtype = media_type.unwrap_or(&folder_row.0);
        let meta = state
            .scrape_tmdb_metadata(Some(tid), mtype, &folder_row.1, folder_row.2)
            .await?;
        let work_id = upsert_media_work(state, &meta, WorkUpsertMode::ContentChange).await?;

        let mut tx = state.db.begin().await?;
        if quick_publish {
            resolver::ensure_quick_publish_allowed(&mut tx, folder_id).await?;
        }
        resolver::attach(&mut tx, folder_id, work_id, "verified", true, Some(tid)).await?;
        tx.commit().await?;
        state.caches.browse_node_cache.invalidate_all();
        broadcast_verified_work(state, work_id, &meta.category);

        invalidate_admin_stats(state);
        if meta.media_type == "tv" {
            let _ = scrape_tv_seasons(state, work_id, tid, meta.year.or(folder_row.2), true).await;
        }
        Ok(work_id)
    } else {
        resolver::convert_folder_to_local_work(state, folder_id).await
    }
}

fn is_air_date_recent(air_date: Option<&str>, within_days: i64) -> bool {
    let Some(raw) = air_date else {
        return false;
    };
    let Ok(date) = NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d") else {
        return false;
    };
    let today = Utc::now().date_naive();
    (today - date).num_days() <= within_days
}

fn is_placeholder_episode_title(name: &str, ep_num: i32) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed == format!("第{}集", ep_num)
        || trimmed == format!("第 {} 集", ep_num)
        || trimmed.eq_ignore_ascii_case(&format!("episode {}", ep_num))
}

#[cfg(test)]
mod title_search_tests {
    use super::*;

    fn candidate(id: &str, title: &str, original: &str, year: i32) -> resolver::ExternalSearchCandidate {
        serde_json::from_value(serde_json::json!({
            "source": "tmdb", "external_id": id, "media_type": "tv",
            "title": title, "original_title": original, "year": year,
        })).unwrap()
    }

    #[test]
    fn llm_aliases_require_consistent_id_year_and_episode_evidence() {
        let mut result = llm::parse_compact_response(
            r#"[[1,1,"m","主片名","Original Film","其他译名",2020,"ok"]]"#
        ).unwrap().remove(&1).unwrap();
        assert_eq!(llm_search_titles(&result), ["主片名", "Original Film", "其他译名"]);
        result.title_alt = Some("ORIGINAL FILM".into());
        assert_eq!(llm_search_titles(&result), ["主片名", "Original Film"]);
        result.title_en = Some("Original".into());
        assert_eq!(llm_search_titles(&result), ["主片名", "ORIGINAL FILM"]);
        assert!(matches_external_id(Some(11), Some(11)));
        assert!(!matches_external_id(Some(11), Some(12)));
        assert!(!matches_external_id(Some(11), None));
        assert!(llm_evidence_agrees("movie", 1, 1, Some(2021), Some(2020)));
        assert!(!llm_evidence_agrees("movie", 1, 0, Some(2000), Some(2020)));
        assert!(!llm_evidence_agrees("movie", 2, 1, None, None));
        assert!(!llm_evidence_agrees("movie", 1, 2, None, None));
        assert!(llm_evidence_agrees("tv", 2, 2, Some(2021), None));
    }

    #[test]
    fn llm_background_results_preserve_pause_and_cancellation() {
        let runtime = ScrapeRuntime::default();
        runtime.pause();
        runtime.add_background_items("LLM", 3);
        assert!(runtime.is_paused());
        assert!(!runtime.manual_sweep.load(Ordering::Relaxed));
        runtime.cancel();
        runtime.add_background_items("LLM", 3);
        assert!(runtime.is_auto_suppressed());
        assert!(!runtime.manual_sweep.load(Ordering::Relaxed));
        runtime.add_batch_items("人工", 1);
        assert!(!runtime.is_auto_suppressed());
        assert!(runtime.manual_sweep.load(Ordering::Relaxed));

        // P3-03：epoch 已变化或已暂停/取消时，add_batch_items_if_epoch 不得覆盖暂停/取消状态或开启 manual_sweep。
        let runtime2 = ScrapeRuntime::default();
        let epoch0 = runtime2.control_epoch();
        runtime2.pause();
        assert!(runtime2.control_epoch() > epoch0);
        assert!(!runtime2.add_batch_items_if_epoch(epoch0, "LLM", 2));
        assert!(runtime2.is_paused());
        assert!(!runtime2.manual_sweep.load(Ordering::Relaxed));

        let epoch1 = runtime2.control_epoch();
        runtime2.cancel();
        assert!(runtime2.control_epoch() > epoch1);
        assert!(!runtime2.add_batch_items_if_epoch(epoch1, "LLM", 2));
        assert!(runtime2.is_auto_suppressed());
        assert!(!runtime2.manual_sweep.load(Ordering::Relaxed));

        let epoch2 = runtime2.control_epoch();
        runtime2.resume();
        let epoch3 = runtime2.control_epoch();
        assert!(epoch3 > epoch2);
        assert!(runtime2.add_batch_items_if_epoch(epoch3, "LLM", 2));
        assert!(!runtime2.is_paused());
        assert!(!runtime2.is_auto_suppressed());
        assert!(runtime2.manual_sweep.load(Ordering::Relaxed));
    }

    #[test]
    fn indexed_work_auto_reuse_requires_tmdb_and_excludes_browse_category() {
        let base = IndexedWork {
            id: 1,
            tmdb_id: Some(100),
            metadata_source: "tmdb".into(),
            category: "电影".into(),
            title: "作品".into(),
            original_title: None,
            year: Some(2020),
        };
        assert!(base.is_auto_reusable());
        assert!(!IndexedWork { metadata_source: "douban".into(), ..base.clone() }.is_auto_reusable());
        assert!(!IndexedWork { metadata_source: "bangumi".into(), ..base.clone() }.is_auto_reusable());
        assert!(!IndexedWork { metadata_source: "local".into(), ..base.clone() }.is_auto_reusable());
        assert!(!IndexedWork { tmdb_id: None, ..base.clone() }.is_auto_reusable());
        assert!(!IndexedWork { category: browse_tree::BROWSE_CATEGORY.into(), ..base }.is_auto_reusable());
    }

    #[test]
    fn browse_unmatched_disables_automatic_formal_local_promotion() {
        assert!(browse_unmatched("browse_folder", 3));
        assert!(browse_unmatched("browse_folder", 1));
        assert!(browse_unmatched("auto_local", 3));
        assert!(browse_unmatched("auto_local", 1));
        assert!(!browse_unmatched("archive", 3));
        assert!(!browse_unmatched("archive", 1));
    }

    #[tokio::test]
    async fn resolve_llm_result_blocks_unresolved_multi_external_id_conflicts() {
        let mut cfg = crate::config::BootstrapFileConfig::default().into_dynamic();
        cfg.tmdb_api_key = String::new();
        let db = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://localhost/unused")
            .unwrap();
        let (tx, _rx) = mpsc::channel(4);
        let state = AppState::new(cfg, db, tx).unwrap();
        // P0-02：即使 parse_reason 被其他复核原因覆写，独立 external_id_conflict 仍必须阻断 LLM 自动绑定。
        let folder = PendingFolderRow {
            id: 1,
            content_hash: 1,
            root_dir: "电影/合集".into(),
            raw_folder_name: "合集".into(),
            inferred_media_type: "movie".into(),
            category: "电影".into(),
            parsed_tmdb_id: None,
            parsed_imdb_id: None,
            parse_reason: Some("索引路径与物理路径的年份或 ID 冲突".into()),
            external_id_conflict: true,
            en_title: None,
            clean_title: "合集".into(),
            year: Some(2020),
            parse_confidence: 1,
            retry_count: 0,
            scrape_state: "pending".into(),
            work_id: None,
            is_locked: false,
        };
        let eligible = llm::parse_compact_response(r#"[[1,1,"m","作品","","",2020,"ok"]]"#)
            .unwrap()
            .remove(&1)
            .unwrap();
        assert!(matches!(
            resolve_llm_result(&state, &folder, eligible, 1, 0).await.unwrap(),
            ResolvedFolder::NoMatch
        ));
        let ineligible = llm::parse_compact_response(r#"[[1,0,"m","","","",null,"mix"]]"#)
            .unwrap()
            .remove(&1)
            .unwrap();
        assert!(matches!(
            resolve_llm_result(&state, &folder, ineligible, 1, 0).await.unwrap(),
            ResolvedFolder::LlmIneligible
        ));
    }

    #[tokio::test]
    async fn tmdb_paged_disambiguation_checks_subsequent_pages_overflow_and_adjacent_years() {
        let page = |candidates: Vec<resolver::ExternalSearchCandidate>, total_pages: u32| {
            let total_results = candidates.len() as u32;
            resolver::ExternalSearchPage {
                candidates,
                total_pages,
                total_results,
            }
        };

        // 1. 无年份搜索：单页唯一精确命中放行。
        let unique = search_yearless_with_fetcher("tmdb", &["大块头玛泽"], |_t, _p| {
            let resp = page(vec![candidate("10", "大块头玛泽", "Big Muzzy", 1986)], 1);
            async move { Ok(resp) }
        })
        .await
        .unwrap();
        assert!(matches!(unique, CandidateSearchOutcome::Hits(ref h) if h.len() == 1));

        // 2. 无年份搜索：第 2 页存在同名翻拍 -> 必须检出歧义。
        let page2_dup = search_yearless_with_fetcher("tmdb", &["大块头玛泽"], |_t, p| {
            let resp = if p == 1 {
                page(vec![candidate("10", "大块头玛泽", "Big Muzzy", 1986)], 2)
            } else {
                page(vec![candidate("20", "大块头玛泽", "Big Muzzy", 2013)], 2)
            };
            async move { Ok(resp) }
        })
        .await
        .unwrap();
        assert!(matches!(page2_dup, CandidateSearchOutcome::Ambiguous));

        // 3. 无年份搜索：总页数超出扫描上限且无法证明全局唯一 -> 保守返回 Ambiguous。
        let overflow = search_yearless_with_fetcher("tmdb", &["大块头玛泽"], |_t, p| {
            let resp = if p == 1 {
                page(vec![candidate("10", "大块头玛泽", "Big Muzzy", 1986)], 5)
            } else {
                page(vec![], 5)
            };
            async move { Ok(resp) }
        })
        .await
        .unwrap();
        assert!(matches!(overflow, CandidateSearchOutcome::Ambiguous));

        // 4. 有年份搜索：y 年有 92% 近似候选（分值 224），不得提前跳过 y-1 年的 100% 精确候选（分值 225）。
        let adjacent_wins = search_year_candidates_with_fetcher(
            "tmdb",
            &["星际迷航发现号"],
            2020,
            "tv",
            false,
            |_t, qy, _p| {
                let resp = match qy {
                    Some(2020) => page(vec![candidate("10", "星际迷航发现号S", "Other", 2020)], 1),
                    Some(2019) => page(vec![candidate("20", "星际迷航发现号", "Star Trek", 2019)], 1),
                    _ => page(vec![], 1),
                };
                async move { Ok(resp) }
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            adjacent_wins,
            CandidateSearchOutcome::Hits(ref h) if h.len() == 1 && h[0].external_id == "20"
        ));

        // 5. 有年份搜索：同年分页第 2 页有同名冲突 -> 返回 Ambiguous。
        let year_page2 = search_year_candidates_with_fetcher(
            "tmdb",
            &["大块头玛泽"],
            2020,
            "tv",
            false,
            |_t, qy, p| {
                let resp = match (qy, p) {
                    (Some(2020), 1) => page(vec![candidate("10", "大块头玛泽", "Big Muzzy", 2020)], 2),
                    (Some(2020), 2) => page(vec![candidate("20", "大块头玛泽", "Big Muzzy", 2020)], 2),
                    _ => page(vec![], 1),
                };
                async move { Ok(resp) }
            },
        )
        .await
        .unwrap();
        assert!(matches!(year_page2, CandidateSearchOutcome::Ambiguous));

        // 6. 有年份搜索：同年单页唯一精确命中（分值 > 225）直接早停，不再发送冗余的 y-1 / y+1 查询。
        let mut queried_years = Vec::new();
        let year_unique = search_year_candidates_with_fetcher(
            "tmdb",
            &["大块头玛泽"],
            2020,
            "tv",
            false,
            |_t, qy, _p| {
                queried_years.push(qy);
                let resp = if qy == Some(2020) {
                    page(vec![candidate("10", "大块头玛泽", "Big Muzzy", 2020)], 1)
                } else {
                    page(vec![], 1)
                };
                async move { Ok(resp) }
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            year_unique,
            CandidateSearchOutcome::Hits(ref h) if h.len() == 1 && h[0].external_id == "10"
        ));
        assert_eq!(queried_years, vec![Some(2020)]);
    }

    #[test]
    fn yearless_search_requires_a_distinctive_title() {
        for title in ["Up", "Alien", "A.B.", "英雄", "雪", " [ ] "] {
            assert!(!eligible_yearless_title(title), "{title}");
        }
        for title in ["Aliens", "Big Muzzy", "大块头玛泽", "宇宙骑士"] {
            assert!(eligible_yearless_title(title), "{title}");
        }
    }

    #[test]
    fn yearless_aliases_require_one_exact_work_across_queries() {
        let original = candidate("10", "大块头玛泽", "Big Muzzy", 1986);
        let remake = candidate("20", "大块头玛泽", "Big Muzzy", 2013);
        let mut hits = Vec::new();
        collect_exact_matches(&mut hits, "Big Muzzy", vec![candidate("30", "另一部作品", "Big Fuzzy", 2000)]);
        assert!(hits.is_empty());
        collect_exact_matches(&mut hits, "BIG-MUZZY", vec![original.clone()]);
        collect_exact_matches(&mut hits, "大块头玛泽", vec![original]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].external_id, "10");
        collect_exact_matches(&mut hits, "大块头玛泽", vec![remake]);
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn release_year_alone_does_not_qualify_a_candidate() {
        let hit = candidate("10", "大块头玛泽", "Big Muzzy", 1986);
        assert_eq!(resolver::score(&hit, "English", Some(1986), Some("tv")), 0);
        assert!(resolver::score(&hit, "Big Muzzy", Some(1986), Some("tv")) > 0);
    }
}

#[cfg(test)]
mod scheduled_task_tests {
    use super::*;

    #[test]
    fn activity_guard_reports_running_until_last_concurrent_task_finishes() {
        let runtime = ScrapeRuntime::default();
        assert!(!runtime.snapshot().running);
        let first = runtime.begin_task();
        let second = runtime.begin_task();
        assert!(runtime.snapshot().running);
        drop(first);
        assert!(runtime.snapshot().running);
        drop(second);
        assert!(!runtime.snapshot().running);
    }

    #[test]
    fn work_upsert_mode_separates_content_change_from_metadata_refresh() {
        assert!(WorkUpsertMode::ContentChange.touches_updated_at());
        assert!(!WorkUpsertMode::MetadataRefreshOnly.touches_updated_at());
    }

    #[test]
    fn history_creates_separate_records_across_completed_batches_and_auto_scrapes() {
        let runtime = ScrapeRuntime::default();

        // 1. 批次 #1：提交 5 项但仅执行 3 项后队列变空 -> 仍应结算为 completed 并清零计数
        runtime.add_batch_items("批量刮削指定目录", 5);
        runtime.record_item_result(true);
        runtime.record_item_result(true);
        runtime.record_item_result(false);
        runtime.clear_idle_counters_if_done();

        // 2. 批次 #2：再次调用 add_batch_items -> 应新建 #2 而非覆盖 #1
        runtime.add_batch_items("补齐正式作品 TMDB 元数据", 2);
        runtime.record_item_result(true);
        runtime.record_item_result(true);
        runtime.clear_idle_counters_if_done();

        // 3. 批次 #3：后台自动/P0 刮削（不走 start_batch）-> 应新建 #3 而非丢弃或覆盖 #2
        runtime.record_item_result(true);
        runtime.clear_idle_counters_if_done();

        let hist = runtime.history.lock().unwrap();
        assert_eq!(hist.len(), 3);
        assert_eq!(hist[0].id, 3);
        assert_eq!(hist[0].task_name, "后台全库自动刮削");
        assert_eq!(hist[0].done, 1);
        assert_eq!(hist[0].status, "completed");

        assert_eq!(hist[1].id, 2);
        assert_eq!(hist[1].task_name, "补齐正式作品 TMDB 元数据");
        assert_eq!(hist[1].done, 2);
        assert_eq!(hist[1].succeeded, 2);
        assert_eq!(hist[1].status, "completed");

        assert_eq!(hist[2].id, 1);
        assert_eq!(hist[2].task_name, "批量刮削指定目录");
        assert_eq!(hist[2].done, 3);
        assert_eq!(hist[2].succeeded, 2);
        assert_eq!(hist[2].failed, 1);
        assert_eq!(hist[2].status, "completed");
    }

    #[tokio::test]
    async fn manual_request_wakes_worker_and_enables_sweep() {
        let runtime = ScrapeRuntime::default();
        runtime.request_sweep();
        assert!(runtime.manual_sweep.load(Ordering::Relaxed));
        tokio::time::timeout(Duration::from_millis(50), runtime.wake.notified())
            .await
            .expect("manual request should retain a wake permit");
    }

    #[tokio::test]
    #[ignore = "需要 TEST_DATABASE_URL；使用单连接临时表隔离队列数据"]
    async fn scheduled_scrape_enqueues_missing_metadata_and_manually_drains_pending_folders() {
        let url = std::env::var("TEST_DATABASE_URL").expect("设置测试数据库连接");
        let db = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .unwrap();
        sqlx::raw_sql(
            r#"
            CREATE TEMP TABLE media_works (
                id BIGINT PRIMARY KEY, tmdb_id INTEGER, is_locked BOOLEAN DEFAULT FALSE,
                metadata_version SMALLINT DEFAULT 0, metadata_fetched_at TIMESTAMPTZ,
                metadata_refresh_requested BOOLEAN DEFAULT FALSE,
                metadata_retry_count SMALLINT DEFAULT 0, metadata_retry_at TIMESTAMPTZ
            );
            CREATE TEMP TABLE sync_folders (
                id BIGINT PRIMARY KEY, scrape_state TEXT, is_ignored BOOLEAN DEFAULT FALSE,
                is_locked BOOLEAN DEFAULT FALSE, scrape_priority INTEGER DEFAULT 0
            );
            INSERT INTO media_works (id, tmdb_id, is_locked, metadata_version, metadata_fetched_at)
            VALUES (1, 101, TRUE, 0, NULL), (2, 102, FALSE, 0, NULL),
                   (3, 103, FALSE, 2, NOW()), (4, NULL, FALSE, 0, NULL);
            INSERT INTO sync_folders (id, scrape_state) VALUES (5, 'pending');
        "#,
        )
        .execute(&db)
        .await
        .unwrap();
        let mut cfg = crate::config::BootstrapFileConfig::default().into_dynamic();
        cfg.tmdb_api_key = "fixture".into();
        cfg.scraper_auto_background = false;
        let (tx, _rx) = mpsc::channel(4);
        let state = AppState::new(cfg, db.clone(), tx).unwrap();
        assert!(fetch_next_pending_task(&state).await.unwrap().is_none());
        request_scheduled_scrape(&state).await.unwrap();
        let queued: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM media_works WHERE metadata_refresh_requested ORDER BY id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(queued, vec![2]);
        assert!(matches!(
            fetch_next_pending_task(&state).await.unwrap(),
            Some(ScrapeTask::WorkSeasons(2))
        ));
        sqlx::query("UPDATE media_works SET metadata_refresh_requested = FALSE WHERE id = 2")
            .execute(&db)
            .await
            .unwrap();
        assert!(matches!(
            fetch_next_pending_task(&state).await.unwrap(),
            Some(ScrapeTask::Folder(5))
        ));
        db.close().await;
    }

    #[tokio::test]
    #[ignore = "需要 TEST_DATABASE_URL；验证被动刷新不覆写 updated_at、过滤孤儿目录，且新增分集正确推进 updated_at"]
    async fn passive_metadata_refresh_preserves_updated_at_and_skips_inactive_works() {
        let url = std::env::var("TEST_DATABASE_URL").expect("设置测试数据库连接");
        let db = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .unwrap();
        sqlx::raw_sql(
            r#"
            CREATE TEMP TABLE media_works (
                id BIGSERIAL PRIMARY KEY,
                media_type VARCHAR(16) NOT NULL,
                tmdb_id INTEGER,
                title VARCHAR(255) NOT NULL,
                original_title VARCHAR(255),
                sort_title VARCHAR(255),
                year INTEGER,
                premiered_at VARCHAR(32),
                overview TEXT,
                rating REAL NOT NULL DEFAULT 0,
                poster_path VARCHAR(255),
                backdrop_path VARCHAR(255),
                countries TEXT[] NOT NULL DEFAULT '{}',
                networks TEXT[] NOT NULL DEFAULT '{}',
                genres TEXT[] NOT NULL DEFAULT '{}',
                tags TEXT[] NOT NULL DEFAULT '{}',
                category VARCHAR(32) NOT NULL DEFAULT '电影',
                tmdb_metadata JSONB NOT NULL DEFAULT '{}',
                metadata_version SMALLINT NOT NULL DEFAULT 0,
                metadata_fetched_at TIMESTAMPTZ,
                metadata_refresh_requested BOOLEAN NOT NULL DEFAULT FALSE,
                metadata_retry_count SMALLINT NOT NULL DEFAULT 0,
                metadata_retry_at TIMESTAMPTZ,
                is_locked BOOLEAN NOT NULL DEFAULT FALSE,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            );
            CREATE UNIQUE INDEX idx_temp_media_works_tmdb
                ON media_works(tmdb_id, media_type) WHERE tmdb_id IS NOT NULL;
            CREATE TEMP TABLE sync_folders (
                id BIGSERIAL PRIMARY KEY,
                root_dir TEXT UNIQUE NOT NULL,
                raw_folder_name VARCHAR(255) NOT NULL,
                clean_title VARCHAR(255) NOT NULL,
                year INTEGER,
                inferred_media_type VARCHAR(16) NOT NULL,
                category VARCHAR(32) NOT NULL,
                parsed_tmdb_id INTEGER,
                work_id BIGINT,
                scrape_state VARCHAR(16) NOT NULL DEFAULT 'verified',
                conflict_reason TEXT,
                scrape_priority SMALLINT NOT NULL DEFAULT 3,
                retry_count SMALLINT NOT NULL DEFAULT 0,
                next_retry_at TIMESTAMPTZ,
                is_locked BOOLEAN NOT NULL DEFAULT FALSE,
                is_ignored BOOLEAN NOT NULL DEFAULT FALSE,
                updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            );
            CREATE TEMP TABLE sync_files (
                id BIGSERIAL PRIMARY KEY,
                folder_id BIGINT NOT NULL,
                season_number INTEGER NOT NULL DEFAULT 0,
                episode_number INTEGER NOT NULL DEFAULT 1,
                alist_path TEXT NOT NULL,
                path_hash BIGINT UNIQUE NOT NULL,
                file_name VARCHAR(512) NOT NULL,
                container VARCHAR(32) NOT NULL,
                version_tag VARCHAR(128) NOT NULL DEFAULT '默认版本',
                priority_score INTEGER NOT NULL DEFAULT 0,
                subtitles TEXT[] NOT NULL DEFAULT '{}'
            );
            CREATE TEMP TABLE work_seasons (
                work_id BIGINT NOT NULL,
                season_number INTEGER NOT NULL,
                scrape_attempts INTEGER NOT NULL DEFAULT 0
            );
            CREATE TEMP TABLE work_episodes (
                work_id BIGINT NOT NULL,
                season_number INTEGER NOT NULL,
                meta_incomplete BOOLEAN NOT NULL DEFAULT FALSE,
                updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            );
            INSERT INTO media_works (id, media_type, tmdb_id, title, category, metadata_version, metadata_fetched_at, updated_at)
            VALUES
                (1, 'movie', 1001, '孤儿作品', '电影', 2, NOW() - INTERVAL '8 days', NOW() - INTERVAL '8 days'),
                (2, 'movie', 1002, '已屏蔽作品', '电影', 2, NOW() - INTERVAL '8 days', NOW() - INTERVAL '8 days'),
                (3, 'movie', 1003, '在库老作品', '电影', 2, NOW() - INTERVAL '8 days', NOW() - INTERVAL '8 days');
            INSERT INTO sync_folders (id, root_dir, raw_folder_name, clean_title, inferred_media_type, category, work_id, scrape_state, is_ignored)
            VALUES
                (20, '/ignored/2', '2', '已屏蔽作品', 'movie', '电影', 2, 'verified', TRUE),
                (30, '/active/3', '3', '在库老作品', 'movie', '电影', 3, 'verified', FALSE);
            INSERT INTO sync_files (folder_id, season_number, episode_number, alist_path, path_hash, file_name, container)
            VALUES (30, 0, 1, '/active/3/old.mkv', 3001, 'old.mkv', 'mkv');
            "#,
        )
        .execute(&db)
        .await
        .unwrap();

        let mut cfg = crate::config::BootstrapFileConfig::default().into_dynamic();
        cfg.tmdb_api_key = "fixture".into();
        cfg.scraper_auto_background = true;
        let (tx, _rx) = mpsc::channel(4);
        let state = AppState::new(cfg, db.clone(), tx).unwrap();

        // 第 4 优先级应跳过孤儿作品 #1 与已屏蔽作品 #2，仅捞出在库过期作品 #3
        assert!(matches!(
            fetch_next_pending_task(&state).await.unwrap(),
            Some(ScrapeTask::WorkSeasons(3))
        ));

        let (before_updated, before_fetched): (chrono::DateTime<Utc>, Option<chrono::DateTime<Utc>>) =
            sqlx::query_as("SELECT updated_at, metadata_fetched_at FROM media_works WHERE id = 3")
                .fetch_one(&db)
                .await
                .unwrap();

        let meta = ScrapedMetadata {
            media_type: "movie".into(),
            tmdb_id: 1003,
            title: "在库老作品".into(),
            original_title: None,
            year: Some(2020),
            premiered_at: Some("2020-01-01".into()),
            overview: Some("简介".into()),
            rating: 8.1,
            poster_path: None,
            backdrop_path: None,
            countries: vec!["CN".into()],
            networks: vec![],
            genres: vec!["剧情".into()],
            extra: tmdb::TmdbExtraMetadata::default(),
            category: "电影".into(),
        };

        // 被动元数据刷新：应推进 metadata_fetched_at，但绝不修改 updated_at
        upsert_media_work(&state, &meta, WorkUpsertMode::MetadataRefreshOnly)
            .await
            .unwrap();
        let (after_refresh_updated, after_refresh_fetched): (
            chrono::DateTime<Utc>,
            Option<chrono::DateTime<Utc>>,
        ) = sqlx::query_as("SELECT updated_at, metadata_fetched_at FROM media_works WHERE id = 3")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(after_refresh_updated, before_updated);
        assert!(after_refresh_fetched > before_fetched);

        // 内容变更入库/新版本归并：应推进 updated_at
        upsert_media_work(&state, &meta, WorkUpsertMode::ContentChange)
            .await
            .unwrap();
        let after_content_updated: chrono::DateTime<Utc> =
            sqlx::query_scalar("SELECT updated_at FROM media_works WHERE id = 3")
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(after_content_updated > before_updated);

        // 重置 updated_at 后验证 sync 新增物理文件会推进已绑定作品的 updated_at
        sqlx::query("UPDATE media_works SET updated_at = NOW() - INTERVAL '8 days' WHERE id = 3")
            .execute(&db)
            .await
            .unwrap();
        let before_sync_updated: chrono::DateTime<Utc> =
            sqlx::query_scalar("SELECT updated_at FROM media_works WHERE id = 3")
                .fetch_one(&db)
                .await
                .unwrap();
        let existing_rec = crate::sync::parser::ParsedStrmRecord {
            alist_path: "/active/3/old.mkv".into(),
            path_hash: 3001,
            root_dir: "/active/3".into(),
            raw_folder_name: "3".into(),
            clean_title: "在库老作品".into(),
            en_title: None,
            imdb_id: None,
            air_date: None,
            sub_title: None,
            is_special: false,
            year: Some(2020),
            tmdb_id: Some(1003),
            file_year: None,
            needs_dir_classify: false,
            episodes_unresolved: false,
            is_non_film: false,
            inferred_media_type: "movie".into(),
            inferred_category: "电影".into(),
            season_number: 0,
            episode_number: 1,
            file_name: "old.mkv".into(),
            container: "mkv".into(),
            version_tag: "1080P".into(),
            priority_score: 10,
            has_noise_prefix: false,
            external_id_conflict: false,
            subtitles: vec![],
        };
        let new_version_rec = crate::sync::parser::ParsedStrmRecord {
            alist_path: "/active/3/4k.mkv".into(),
            path_hash: 3002,
            file_name: "4k.mkv".into(),
            version_tag: "4K".into(),
            priority_score: 50,
            ..existing_rec.clone()
        };
        let stats = crate::sync::batch_db::apply_sync_diff(
            &db,
            vec![existing_rec, new_version_rec],
            2,
            500,
            false,
        )
        .await
        .unwrap();
        assert_eq!(stats.updated_folder_ids, vec![30]);
        let after_sync_updated: chrono::DateTime<Utc> =
            sqlx::query_scalar("SELECT updated_at FROM media_works WHERE id = 3")
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(after_sync_updated > before_sync_updated);

        db.close().await;
    }
}
