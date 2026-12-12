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
use tracing::{debug, error, info};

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
    root_dir: String,
    raw_folder_name: String,
    inferred_media_type: String,
    category: String,
    parsed_tmdb_id: Option<i32>,
    parsed_imdb_id: Option<String>,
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
    paused: AtomicBool,
    auto_suppressed: AtomicBool,
    last_finished_unix: AtomicI64,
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

    pub fn request_sweep(&self) {
        self.auto_suppressed.store(false, Ordering::SeqCst);
        self.manual_sweep.store(true, Ordering::Relaxed);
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

    pub fn start_batch(&self, name: impl Into<String>, total: usize) {
        let name_str = name.into();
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
        let name_str = name.into();
        self.paused.store(false, Ordering::SeqCst);
        self.auto_suppressed.store(false, Ordering::SeqCst);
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
        } else {
            self.batch_total.fetch_add(count, Ordering::SeqCst);
            self.sync_front_history(Some("running"));
        }
        self.manual_sweep.store(true, Ordering::SeqCst);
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
        self.paused.store(true, Ordering::SeqCst);
        self.sync_front_history(Some("paused"));
        self.wake.notify_one();
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.auto_suppressed.store(false, Ordering::SeqCst);
        self.sync_front_history(Some("running"));
        self.manual_sweep.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn cancel(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.manual_sweep.store(false, Ordering::SeqCst);
        self.auto_suppressed.store(true, Ordering::SeqCst);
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
        let current_item = self.current_item.lock().ok().and_then(|g| g.clone());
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
                tokio::select! {
                    _ = state.shutdown_token.cancelled() => {
                        info!("收到停机信号，刮削调度器退出");
                        break;
                    }
                    _ = state.scraper.runtime.wake.notified() => continue,
                    _ = sleep(Duration::from_secs(2)) => continue,
                }
            }
            let task = tokio::select! {
                _ = state.shutdown_token.cancelled() => {
                    info!("收到停机信号，刮削调度器退出");
                    break;
                }
                Some(task) = priority_rx.recv() => Some((task, true)),
                _ = state.scraper.runtime.wake.notified() => None,
                _ = sleep(poll_delay) => None,
            };
            if state.scraper.runtime.is_auto_suppressed() {
                while priority_rx.try_recv().is_ok() {}
                poll_delay = Duration::from_secs(600);
                continue;
            }
            if state.scraper.runtime.is_paused() {
                if let Some((t, _)) = task {
                    let _ = state.scraper.priority_tx.try_send(t);
                }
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
                // Tier 3 自动批量 LLM 兜底：当主队列排空且开启自动刮削与 LLM 开关时，按节流策略处理一批未命中长尾目录
                let cfg_now = state.config.load();
                if cfg_now.scraper_llm_enabled
                    && cfg_now.scraper_auto_background
                    && !state.scraper.runtime.is_auto_suppressed()
                {
                    match llm::run_llm_batch_once(&state, true).await {
                        Ok(report) if report.eligible_requeued > 0 => {
                            poll_delay = Duration::from_millis(200);
                            continue;
                        }
                        Ok(_) => {}
                        Err(e) => {
                            debug!("后台 LLM 批量兜底跳过或失败: {e:#}");
                        }
                    }
                }
                state.scraper.runtime.set_current_item(None);
                state.scraper.runtime.clear_idle_counters_if_done();
                // 队列为空时进入 10 分钟低功耗休眠，新同步/手动触发/P0 请求会通过 wake 或 priority_rx 立即唤醒
                poll_delay = Duration::from_secs(600);
                continue;
            };
            let result = match task {
                ScrapeTask::Folder(fid) => {
                    // 同步和管理端批量匹配共用队列，目录入队只提高匹配优先级。
                    scrape_single_folder_with_mode(&state, fid, false).await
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
    s.chars()
        .filter(|c| c.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(c))
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn titles_similar(local_title: &str, tmdb_title: &str, tmdb_orig: Option<&str>) -> bool {
    let a = normalize_for_match(local_title);
    if a.chars().count() < 2 {
        return true;
    }

    let mut chars_a: Vec<char> = a.chars().collect();
    chars_a.sort_unstable();
    chars_a.dedup();
    for cand_raw in std::iter::once(tmdb_title).chain(tmdb_orig) {
        let b = normalize_for_match(cand_raw);
        if b.is_empty() {
            continue;
        }
        if a.contains(&b) || b.contains(&a) {
            return true;
        }
        let mut chars_b: Vec<char> = b.chars().collect();
        chars_b.sort_unstable();
        chars_b.dedup();
        let (mut left, mut right, mut common) = (0, 0, 0);
        while left < chars_a.len() && right < chars_b.len() {
            match chars_a[left].cmp(&chars_b[right]) {
                std::cmp::Ordering::Less => left += 1,
                std::cmp::Ordering::Greater => right += 1,
                std::cmp::Ordering::Equal => {
                    left += 1;
                    right += 1;
                    common += 1;
                }
            }
        }
        let min_len = chars_a.len().min(chars_b.len()).max(1);
        if (common as f64 / min_len as f64) >= 0.45 {
            return true;
        }
    }
    false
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
        year: tmdb_year,
    } = candidate;
    if (ep_count > 1 || max_season > 0) && tmdb_media_type != "tv" {
        return Err(format!(
            "类型冲突：本地包含多集/季({}集, S{})，TMDB 返回电影《{}》",
            ep_count, max_season, tmdb_title
        ));
    }

    let title_ok = titles_similar(clean_title, tmdb_title, tmdb_orig);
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
        RETURNING id, metadata_source, category, title, original_title, year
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
    state.scraper.runtime.reusable_works.by_tmdb.insert((meta.media_type.clone(), meta.tmdb_id), work).await;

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
        "SELECT id, root_dir, raw_folder_name, inferred_media_type, category, parsed_tmdb_id, parsed_imdb_id, en_title, clean_title, year::int AS year, parse_confidence, retry_count, scrape_state, work_id, is_locked FROM sync_folders WHERE id = $1",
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

    if matches!(folder.scrape_state.as_str(), "no_match" | "local_verified") {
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

    if folder.scrape_state == "verified" {
        if let Some(wid) = folder.work_id {
            if is_p0 {
                scrape_work_seasons_by_id(state, wid, true).await?;
            }
            broadcast_verified_work(state, wid, &folder.category);
            return Ok(());
        }
    }

    let (ep_count, max_season): (i64, i32) = sqlx::query_as(
        "SELECT COUNT(DISTINCT (season_number, episode_number)), COALESCE(MAX(season_number), 0)::int FROM sync_files WHERE folder_id = $1",
    )
    .bind(folder.id)
    .fetch_one(&state.db)
    .await?;

    let is_tv = folder.inferred_media_type == "tv" || ep_count > 1 || max_season > 0;

    // 若目录末级仅为 {tmdb-xxx}（如历史同步误取上级合集名或 Season X），按统一规则自愈纠正片名与年份
    if crate::sync::parser::is_pure_tmdb_root_dir(&folder.root_dir) {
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
            if new_title != folder.clean_title || (new_year.is_some() && folder.year.is_none()) {
                folder.clean_title = new_title;
                if folder.year.is_none() {
                    folder.year = new_year;
                }
                sqlx::query(
                    "UPDATE sync_folders SET clean_title = $1, year = $2, conflict_reason = NULL, conflict_kind = 0 WHERE id = $3",
                )
                .bind(&folder.clean_title)
                .bind(folder.year.map(i16::try_from).transpose()?)
                .bind(folder.id)
                .execute(&state.db)
                .await?;
            }
        }
    }

    // 0. 泛词/结构目录名安全拦截：禁止将 Specials / 国语版 / 第一季 / 剧场版 等非片名目录送往 TMDB 关键词搜索，
    // 防止跨作品“黑洞归并”。若无有效 parsed_tmdb_id 则直接标记 conflict。
    let is_generic_title = crate::sync::parser::is_generic_non_title(&folder.clean_title);
    if is_generic_title && folder.parsed_tmdb_id.is_none() && folder.parsed_imdb_id.is_none() {
        let conflict_reason = format!(
            "泛词/结构目录名「{}」无法直接刮削，请检查目录归属或重新同步",
            folder.clean_title
        );
        let mut tx = state.db.begin().await?;
        let previous_work = resolver::lock_folder(&mut tx, folder.id).await?;
        sqlx::query(
            r#"
            UPDATE sync_folders SET
                scrape_state = 'conflict',
                conflict_reason = $1,
                conflict_kind = 2,
                work_id = NULL,
                updated_at = NOW()
            WHERE id = $2
            "#,
        )
        .bind(&conflict_reason)
        .bind(folder.id)
        .execute(&mut *tx)
        .await?;
        resolver::refresh_work_counts(&mut tx, &[previous_work]).await?;
        tx.commit().await?;
        invalidate_admin_stats(state);
        info!(
            "⚠️ [Scraper] 拦截泛词目录 folder_id={}: {}",
            folder.id, conflict_reason
        );
        return Ok(());
    }

    let effective_type = if is_tv { "tv" } else { "movie" };

    // 外部请求前置缓存：命中 recognition_cache(cache_kind='no_match') 时不再请求 TMDB / Bangumi / 豆瓣。
    // 键与写入完全一致（lookup_key + media_type），已包含片名/英文名/年份/已解析 ID/分类，故无新识别证据即复用。
    // 显式强制重试（reuse_no_match=false）以及自带新 parsed_tmdb_id / parsed_imdb_id 的目录一律跳过缓存。
    if reuse_no_match && folder.parsed_tmdb_id.is_none() && folder.parsed_imdb_id.is_none() {
        let cached: Option<(Option<i32>,)> = sqlx::query_as(
            "SELECT year FROM recognition_cache WHERE cache_kind='no_match' AND lookup_key=$1 AND media_type=$2",
        )
        .bind(no_match_key(&folder))
        .bind(effective_type)
        .fetch_optional(&state.db)
        .await?;
        if let Some((cached_year,)) = cached {
            let cfg = state.config.load();
            let llm_cached = llm::load_llm_cache(
                &state.db,
                &folder.root_dir,
                &folder.raw_folder_name,
                effective_type,
            )
            .await
            .ok()
            .flatten();
            // 若已有 LLM 缓存且判定 eligible=true，说明待二次校验，不能被旧 no_match 缓存短路
            if !llm_cached.as_ref().is_some_and(|p| p.eligible) {
                let auto_local = cfg.scraper_no_match_policy != "browse_folder"
                    && (cfg.scraper_no_match_policy == "auto_local"
                        || cfg
                            .scraper_auto_local_categories
                            .split(',')
                            .any(|cat| cat.trim() == folder.category.as_str()));
                let browse_folder = cfg.scraper_no_match_policy == "browse_folder"
                    && (!cfg.scraper_llm_enabled || llm_cached.is_some());
                if browse_folder {
                    resolver::convert_browse_folder(state, folder.id).await?;
                } else if auto_local {
                    resolver::convert_local(state, folder.id, false).await?;
                } else {
                    sqlx::query(
                        "UPDATE sync_folders SET scrape_state='no_match', conflict_reason=NULL,conflict_kind=0,
                         retry_count=0, next_retry_at=NULL, updated_at=NOW()
                         WHERE id=$1 AND NOT is_locked AND NOT is_ignored AND scrape_state IN ('pending','failed')",
                    )
                    .bind(folder.id)
                    .execute(&state.db)
                    .await?;
                    invalidate_admin_stats(state);
                }
                debug!(
                    "命中 no_match 缓存，跳过外部请求 folder_id={} cached_year={cached_year:?}",
                    folder.id
                );
                return Ok(());
            }
        }
    }

    match resolve_folder(state, &folder, effective_type, is_generic_title, ep_count, max_season).await {
        Ok(ResolvedFolder::Work { id: work_id, source, category, is_tv, match_tier }) => {
            let mut tx = state.db.begin().await?;
            resolver::attach(&mut tx, folder.id, work_id,
                if source == "local" { "local_verified" } else { "verified" }, false, None).await?;
            sqlx::query("UPDATE sync_folders SET match_tier = $1 WHERE id = $2")
                .bind(match_tier)
                .bind(folder.id)
                .execute(&mut *tx)
                .await?;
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
            invalidate_admin_stats(state);
            broadcast_verified_work(state, work_id, &category);
            if is_p0 && is_tv && source == "tmdb" {
                if let Err(e) = scrape_work_seasons_by_id(state, work_id, true).await {
                    debug!("作品 work_id={work_id} 分集或刷新异常: {e:#}");
                }
            }
        }
        Ok(ResolvedFolder::External { detail, match_tier }) => {
            let id = resolver::store_detail(state, folder.id, &folder.category, detail, false, false).await?;
            let _ = sqlx::query("UPDATE sync_folders SET match_tier = $1 WHERE id = $2")
                .bind(match_tier)
                .bind(folder.id)
                .execute(&state.db)
                .await;
            invalidate_admin_stats(state);
            broadcast_verified_work(state, id, &folder.category);
        }
        Ok(ResolvedFolder::LlmIneligible) => {
            let cfg = state.config.load();
            if cfg.scraper_no_match_policy == "browse_folder" {
                resolver::convert_browse_folder(state, folder.id).await?;
            } else {
                let mut tx = state.db.begin().await?;
                let previous_work = resolver::lock_folder(&mut tx, folder.id).await?;
                sqlx::query(
                    "UPDATE sync_folders SET work_id=NULL,scrape_state='no_match',match_tier=4,conflict_reason=NULL,conflict_kind=0,
                     retry_count=0,next_retry_at=NULL,updated_at=NOW()
                     WHERE id=$1 AND NOT is_locked AND NOT is_ignored AND scrape_state IN ('pending','failed')",
                ).bind(folder.id).execute(&mut *tx).await?;
                resolver::refresh_work_counts(&mut tx, &[previous_work]).await?;
                tx.commit().await?;
                invalidate_admin_stats(state);
            }
        }
        Ok(ResolvedFolder::NoMatch) => {
            let mut tx = state.db.begin().await?;
            sqlx::query(
                "INSERT INTO recognition_cache (cache_kind,lookup_key,media_type,year)
                 VALUES ('no_match',$1,$2,$3)
                 ON CONFLICT (cache_kind,lookup_key,media_type) DO UPDATE SET updated_at=NOW()",
            ).bind(no_match_key(&folder)).bind(effective_type).bind(folder.year).execute(&mut *tx).await?;
            let cfg = state.config.load();
            let has_llm_cache = if cfg.scraper_llm_enabled {
                llm::load_llm_cache(
                    &state.db,
                    &folder.root_dir,
                    &folder.raw_folder_name,
                    effective_type,
                )
                .await
                .ok()
                .flatten()
                .is_some()
            } else {
                true
            };
            let browse_folder = cfg.scraper_no_match_policy == "browse_folder" && has_llm_cache;
            let auto_local = cfg.scraper_no_match_policy != "browse_folder"
                && (cfg.scraper_no_match_policy == "auto_local"
                    || cfg
                        .scraper_auto_local_categories
                        .split(',')
                        .any(|cat| cat.trim() == folder.category.as_str()));
            if browse_folder {
                tx.commit().await?;
                resolver::convert_browse_folder(state, folder.id).await?;
            } else if auto_local {
                tx.commit().await?;
                resolver::convert_local(state, folder.id, false).await?;
            } else {
                let previous_work = resolver::lock_folder(&mut tx, folder.id).await?;
                sqlx::query(
                    "UPDATE sync_folders SET work_id=NULL,scrape_state='no_match',conflict_reason=NULL,conflict_kind=0,
                     retry_count=0,next_retry_at=NULL,updated_at=NOW()
                     WHERE id=$1 AND NOT is_locked AND NOT is_ignored AND scrape_state IN ('pending','failed')",
                ).bind(folder.id).execute(&mut *tx).await?;
                resolver::refresh_work_counts(&mut tx, &[previous_work]).await?;
                tx.commit().await?;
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

            sqlx::query(
                "UPDATE sync_folders SET scrape_state = 'failed', conflict_reason = $1, conflict_kind = 0, retry_count = $2, next_retry_at = $3, updated_at = NOW() WHERE id = $4 AND NOT is_locked AND NOT is_ignored AND scrape_state IN ('pending','failed')",
            )
            .bind(&fail_reason)
            .bind(next_retry)
            .bind(next_at)
            .bind(folder.id)
            .execute(&state.db)
            .await?;
            invalidate_admin_stats(state);
            return Err(e);
        }
    }

    Ok(())
}

fn tmdb_configured(state: &AppState) -> bool {
    let cfg = state.config.load();
    !cfg.tmdb_api_key.is_empty() && cfg.tmdb_api_key != "your_tmdb_api_key"
}

fn no_match_key(folder: &PendingFolderRow) -> String {
    serde_json::json!([normalize_for_match(&folder.clean_title),
        folder.en_title.as_deref().map(normalize_for_match), folder.year,
        folder.parsed_tmdb_id, folder.parsed_imdb_id, folder.category]).to_string()
}

enum ResolvedFolder {
    Work { id: i64, source: String, category: String, is_tv: bool, match_tier: i16 },
    External { detail: resolver::ExternalDetail, match_tier: i16 },
    LlmIneligible,
    NoMatch,
}

impl ResolvedFolder {
    fn with_tier(self, tier: i16) -> Self {
        match self {
            Self::Work { id, source, category, is_tv, .. } => {
                Self::Work { id, source, category, is_tv, match_tier: tier }
            }
            Self::External { detail, .. } => Self::External { detail, match_tier: tier },
            Self::LlmIneligible => Self::LlmIneligible,
            Self::NoMatch => Self::NoMatch,
        }
    }
}

#[derive(Clone, sqlx::FromRow)]
struct IndexedWork {
    id: i64,
    metadata_source: String,
    category: String,
    title: String,
    original_title: Option<String>,
    year: Option<i32>,
}

impl IndexedWork {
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
        return Ok(Some(work));
    }

    let work = sqlx::query_as::<_, IndexedWork>(
        "SELECT id, metadata_source, category, title, original_title, year FROM media_works
         WHERE tmdb_id = $1 AND media_type = $2",
    ).bind(tmdb_id).bind(kind).fetch_optional(&state.db).await?;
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
    if let Some(works) = cache.get(&key).await {
        return Ok(works);
    }

    // 两个分支分别使用 title 和 original_title 的表达式索引。
    let sql = "(SELECT id, metadata_source, category, title, original_title, year FROM media_works
          WHERE media_type = $1 AND year = $3 AND metadata_source <> 'local' AND lower(title) = lower($2)
          LIMIT 2)
         UNION
         (SELECT id, metadata_source, category, title, original_title, year FROM media_works
          WHERE media_type = $1 AND year = $3 AND metadata_source <> 'local'
            AND original_title IS NOT NULL AND lower(original_title) = lower($2)
          LIMIT 2)
         LIMIT 2";
    let works = sqlx::query_as::<_, IndexedWork>(sql)
        .bind(kind).bind(title).bind(year).fetch_all(&state.db).await?;
    if !works.is_empty() {
        cache.insert(key, works.clone()).await;
    }
    Ok(works)
}

async fn resolve_folder(
    state: &AppState, folder: &PendingFolderRow, kind: &str, generic: bool,
    ep_count: i64, max_season: i32,
) -> Result<ResolvedFolder> {
    let mut titles = vec![folder.clean_title.as_str()];
    if let Some(en) = folder.en_title.as_deref().filter(|t| !t.is_empty() && *t != folder.clean_title.as_str()) {
        titles.push(en);
    }

    let allow_title_search = !generic && folder.parse_confidence > 1;
    if let Some(id) = folder.work_id {
        let work = sqlx::query_as::<_, IndexedWork>(
            "SELECT id, metadata_source, category, title, original_title, year FROM media_works
             WHERE id = $1 AND media_type = $2",
        ).bind(id).bind(kind).fetch_optional(&state.db).await?;
        if let Some(work) = work {
            return Ok(work.into_resolution(kind));
        }
    }

    if let Some(id) = folder.parsed_tmdb_id {
        if let Some(work) = reusable_by_tmdb(state, kind, id).await? {
            if !folder.year.zip(work.year).is_some_and(|(a, b)| a.abs_diff(b) > 2)
                && (generic || titles.iter().any(|t| {
                    verify_tmdb_match(TmdbMatch {
                        clean_title: t, local_year: folder.year, ep_count, max_season,
                        strict_title_check: true, media_type: kind, title: &work.title,
                        original_title: work.original_title.as_deref(), year: work.year,
                    }).is_ok()
                }))
            {
                return Ok(work.into_resolution(kind));
            }
        }
    } else if allow_title_search {
        let mut matched: Option<IndexedWork> = None;
        'titles: for title in &titles {
            for work in reusable_by_title(state, kind, folder.year, title).await? {
                if matched.as_ref().is_some_and(|previous| previous.id != work.id) {
                    matched = None;
                    break 'titles;
                }
                matched = Some(work);
            }
        }
        if let Some(work) = matched {
            return Ok(work.into_resolution(kind));
        }
    }

    let has_tmdb = tmdb_configured(state);
    let mut ambiguous_title = false;
    if has_tmdb {
        if let Some(id) = folder.parsed_tmdb_id {
            for try_kind in [kind, if kind == "tv" { "movie" } else { "tv" }] {
                if try_kind == "movie" && (ep_count > 1 || max_season > 1) { continue; }
                let verify_max_season = if try_kind == "movie" && ep_count <= 1 { 0 } else { max_season };
                match state.fetch_tmdb_by_id(id, try_kind).await {
                    Ok(meta) => {
                        let matched = generic || titles.iter().any(|title| verify_tmdb_match(TmdbMatch {
                            clean_title: title, local_year: folder.year, ep_count, max_season: verify_max_season,
                            strict_title_check: true, media_type: &meta.media_type, title: &meta.title,
                            original_title: meta.original_title.as_deref(), year: meta.year,
                        }).is_ok());
                        if matched && !folder.year.zip(meta.year).is_some_and(|(a,b)| a.abs_diff(b) > 2) {
                            return persist_tmdb(state, meta).await;
                        }
                    }
                    Err(e) if tmdb_not_found(&e) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        if let Some(candidate) = find_imdb(state, folder.parsed_imdb_id.as_deref(), kind).await? {
            if let Some(work) = resolve_tmdb_candidate(state, &candidate).await? { return Ok(work); }
        }
        if allow_title_search {
            match search_tmdb_titles(state, &titles, folder.year, kind).await? {
                TitleSearch::Matched(work) => return Ok(work),
                TitleSearch::Ambiguous => ambiguous_title = true,
                TitleSearch::NoMatch => {}
            }
        }
        if !generic && !ambiguous_title {
            if let Some(work) = try_catalog_reverse_match(state, folder, kind, has_tmdb).await? {
                return Ok(work);
            }
        }
    }
    if generic { return Ok(ResolvedFolder::NoMatch); }

    let source = if folder.category == "动漫" { Some("bangumi") }
        else if state.config.load().scraper_enable_douban_fallback
            && matches!(folder.category.as_str(), "电影" | "电视剧" | "纪录片" | "综艺") { Some("douban") }
        else { None };
    if let Some(source) = source.filter(|_| allow_title_search && !ambiguous_title) {
        let best = if folder.year.is_none() {
            let mut hits = search_yearless_titles(state, source, &titles, kind).await?;
            if hits.len() == 1 { hits.pop() } else { None }
        } else {
            let mut best = None;
            for title in &titles {
                let hits = resolver::search_external_candidates(state, source, title, folder.year, Some(kind)).await?;
                best = hits.into_iter().next().filter(|c| resolver::score(c, title, folder.year, Some(kind)) > 0);
                if best.is_some() { break; }
            }
            best
        };
        if let Some(best) = best {
            let detail = resolver::fetch_external_detail(state, source, &best.external_id, Some(kind)).await?;
            if has_tmdb {
                if let Some(hit) = find_imdb(state, detail.imdb_id.as_deref(), kind).await? {
                    if let Some(work) = resolve_tmdb_candidate(state, &hit).await? { return Ok(work); }
                }
                let aliases: Vec<&str> = detail.candidate.original_title.as_deref().into_iter()
                    .chain(detail.aliases.iter().map(String::as_str)).filter(|s| !s.is_empty()).collect();
                if let TitleSearch::Matched(work) = search_tmdb_titles(state, &aliases, detail.candidate.year.or(folder.year), kind).await? {
                    return Ok(work);
                }
            }
            return Ok(ResolvedFolder::External { detail, match_tier: 1 });
        }
    }

    // Tier 3：消费已缓存的 LLM 长尾语义解析结果（LLM 永不直接定 ID，必须经过 TMDB/库内严格校验）
    if let Some(parsed) = llm::load_llm_cache(
        &state.db,
        &folder.root_dir,
        &folder.raw_folder_name,
        kind,
    )
    .await?
    {
        if !parsed.eligible {
            return Ok(ResolvedFolder::LlmIneligible);
        }
        let llm_kind = if ep_count > 1 || max_season > 0 {
            "tv"
        } else {
            parsed.media_type.as_str()
        };
        let mut llm_titles: Vec<&str> = Vec::new();
        if let Some(zh) = parsed.title_zh.as_deref() {
            llm_titles.push(zh);
        }
        if let Some(en) = parsed.title_en.as_deref() {
            if !llm_titles.contains(&en) {
                llm_titles.push(en);
            }
        }
        let llm_year = parsed.year.or(folder.year);
        if !llm_titles.is_empty() {
            for t in &llm_titles {
                let works = reusable_by_title(state, llm_kind, llm_year, t).await?;
                if works.len() == 1 {
                    return Ok(works[0].clone().into_resolution(llm_kind).with_tier(3));
                }
            }
            if has_tmdb {
                if let TitleSearch::Matched(work) = search_tmdb_titles(state, &llm_titles, llm_year, llm_kind).await? {
                    return Ok(work.with_tier(3));
                }
            }
        }
    }

    Ok(ResolvedFolder::NoMatch)
}

async fn try_catalog_reverse_match(
    state: &AppState,
    folder: &PendingFolderRow,
    kind: &str,
    has_tmdb: bool,
) -> Result<Option<ResolvedFolder>> {
    if !state.config.load().scraper_enable_catalog_reverse_match {
        return Ok(None);
    }
    let sample_file: Option<String> = sqlx::query_scalar(
        "SELECT file_name FROM sync_files WHERE folder_id = $1 ORDER BY id ASC LIMIT 1",
    )
    .bind(folder.id)
    .fetch_optional(&state.db)
    .await?;

    let Some(hit) = catalog_matcher::match_catalog_in_db(
        &state.db,
        kind,
        &folder.raw_folder_name,
        &folder.clean_title,
        folder.year,
        sample_file.as_deref(),
    )
    .await?
    else {
        return Ok(None);
    };

    debug!(
        "📚 [Tier2-Catalog] folder_id={} 命中离线词典: source={} title=「{}」 year={:?} tmdb={:?} imdb={:?}",
        folder.id, hit.source, hit.title, hit.year, hit.tmdb_id, hit.imdb_id
    );

    if let Some(tid) = hit.tmdb_id {
        if let Some(work) = reusable_by_tmdb(state, kind, tid).await? {
            if !folder.year.zip(work.year).is_some_and(|(a, b)| a.abs_diff(b) > 2) {
                return Ok(Some(work.into_resolution(kind).with_tier(2)));
            }
        }
        if has_tmdb {
            match state.fetch_tmdb_by_id(tid, kind).await {
                Ok(meta)
                    if !folder
                        .year
                        .zip(meta.year)
                        .is_some_and(|(a, b)| a.abs_diff(b) > 2) =>
                {
                    return Ok(Some(persist_tmdb(state, meta).await?.with_tier(2)));
                }
                Ok(_) => {}
                Err(e) if tmdb_not_found(&e) => {}
                Err(e) => return Err(e),
            }
        }
    }

    if has_tmdb {
        if let Some(candidate) = find_imdb(state, hit.imdb_id.as_deref(), kind).await? {
            if let Some(work) = resolve_tmdb_candidate(state, &candidate).await? {
                return Ok(Some(work.with_tier(2)));
            }
        }
        if let TitleSearch::Matched(work) =
            search_tmdb_titles(state, &[hit.title.as_str()], hit.year.or(folder.year), kind).await?
        {
            return Ok(Some(work.with_tier(2)));
        }
    }
    Ok(None)
}

fn tmdb_not_found(error: &anyhow::Error) -> bool {
    error.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status)
        == Some(reqwest::StatusCode::NOT_FOUND)
}

async fn find_imdb(state: &AppState, id: Option<&str>, kind: &str) -> Result<Option<resolver::ExternalSearchCandidate>> {
    let Some(id) = id else { return Ok(None); };
    Ok(state.find_tmdb_by_imdb_id(id).await?.into_iter().find(|hit| hit.media_type == kind))
}

enum TitleSearch {
    NoMatch,
    Ambiguous,
    Matched(ResolvedFolder),
}

fn eligible_yearless_title(title: &str) -> bool {
    let name = normalize_for_match(title);
    if name.is_ascii() {
        return name.len() >= 6;
    }
    !(name.chars().all(|c| ('一'..='鿿').contains(&c)) && name.chars().count() <= 2)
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

async fn search_yearless_titles(
    state: &AppState, source: &str, titles: &[&str], kind: &str,
) -> Result<Vec<resolver::ExternalSearchCandidate>> {
    let mut matches = Vec::new();
    for &title in titles.iter().filter(|t| eligible_yearless_title(t)) {
        let hits = resolver::search_external_candidates(state, source, title, None, Some(kind)).await?;
        collect_exact_matches(&mut matches, title, hits);
        if matches.len() == 2 { break; }
    }
    Ok(matches)
}

async fn search_tmdb_titles(state: &AppState, titles: &[&str], year: Option<i32>, kind: &str) -> Result<TitleSearch> {
    let Some(y) = year else {
        let hits = search_yearless_titles(state, "tmdb", titles, kind).await?;
        return Ok(match hits.as_slice() {
            [] => TitleSearch::NoMatch,
            [hit] => resolve_tmdb_candidate(state, hit).await?.map_or(TitleSearch::NoMatch, TitleSearch::Matched),
            _ => TitleSearch::Ambiguous,
        });
    };
    for search_year in [None, year, y.checked_sub(1), y.checked_add(1)] {
        for title in titles {
            let mut hits = state.search_tmdb_candidates(title, search_year, Some(kind)).await?;
            hits.sort_by_key(|hit| std::cmp::Reverse(resolver::score(hit, title, year, Some(kind))));
            for hit in hits.iter().take_while(|hit| resolver::score(hit, title, year, Some(kind)) > 0) {
                if let Some(work) = resolve_tmdb_candidate(state, hit).await? { return Ok(TitleSearch::Matched(work)); }
            }
        }
    }
    // 剧集去尾单数字季号兜底（如 `家政夫三田园4` -> `家政夫三田园`）
    if kind == "tv" {
        for title in titles {
            let trimmed = title.trim();
            if let Some(last) = trimmed.chars().last().filter(|c| ('2'..='9').contains(c)) {
                let base = trimmed[..trimmed.len() - last.len_utf8()].trim();
                if base.chars().filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c)).count() >= 2 {
                    let mut hits = state.search_tmdb_candidates(base, year, Some(kind)).await?;
                    hits.sort_by_key(|hit| std::cmp::Reverse(resolver::score(hit, base, year, Some(kind))));
                    for hit in hits.iter().take_while(|hit| resolver::score(hit, base, year, Some(kind)) > 0) {
                        if let Some(work) = resolve_tmdb_candidate(state, hit).await? { return Ok(TitleSearch::Matched(work)); }
                    }
                }
            }
        }
    }
    Ok(TitleSearch::NoMatch)
}

async fn resolve_tmdb_candidate(state: &AppState, candidate: &resolver::ExternalSearchCandidate) -> Result<Option<ResolvedFolder>> {
    let Some(id) = candidate.tmdb_id else { return Ok(None); };
    if let Some(work) = reusable_by_tmdb(state, &candidate.media_type, id).await? {
        return Ok(Some(work.into_resolution(&candidate.media_type)));
    }
    match state.fetch_tmdb_by_id(id, &candidate.media_type).await {
        Ok(meta) => Ok(Some(persist_tmdb(state, meta).await?)),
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

    // 确保新同步进来的单集占位在 work_episodes 中存在（便于追踪 meta_incomplete）
    sqlx::query(
        r#"
        INSERT INTO work_episodes (work_id, season_number, episode_number, meta_incomplete)
        SELECT DISTINCT $1, sf.season_number, sf.episode_number, TRUE
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE f.work_id = $1 AND f.is_ignored = FALSE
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
    sqlx::query("SELECT id FROM media_works WHERE id=$1 FOR NO KEY UPDATE")
        .bind(work_id).execute(&mut *tx).await?;
    let files: Vec<DatedFile> = sqlx::query_as(
        "SELECT sf.id,sf.season_number,sf.episode_number,sf.air_date,sf.sub_title,(sf.flags & $2) <> 0 AS is_special
         FROM sync_files sf JOIN sync_folders f ON f.id=sf.folder_id
         WHERE f.work_id=$1 AND NOT f.is_ignored AND (sf.flags & $3) = 0 AND sf.air_date IS NOT NULL
         ORDER BY sf.air_date,sf.id FOR UPDATE OF sf",
    ).bind(work_id).bind(FLAG_IS_SPECIAL).bind(FLAG_MANUAL_OVERRIDE).fetch_all(&mut *tx).await?;
    if files.is_empty() { return Ok(()); }
    let mut episodes: Vec<DatedEpisode> = sqlx::query_as(
        "SELECT season_number,episode_number,title,air_date FROM work_episodes
         WHERE work_id=$1 AND (season_number=0 OR air_date IS NOT NULL)",
    ).bind(work_id).fetch_all(&mut *tx).await?;
    let mut last_special = episodes.iter().filter(|e| e.season_number == 0)
        .map(|e| e.episode_number).max().unwrap_or(0);
    for file in files {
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
            inferred_media_type: "movie".into(),
            inferred_category: "电影".into(),
            season_number: 0,
            episode_number: 1,
            file_name: "old.mkv".into(),
            container: "mkv".into(),
            version_tag: "1080P".into(),
            priority_score: 10,
            has_noise_prefix: false,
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
