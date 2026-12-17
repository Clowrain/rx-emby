pub mod asset_bundle;
pub mod batch_db;
pub mod parser;
pub mod recognizer;
// 识别和后台目录定性共用同一份编译规则。
include!("recognizer/words.rs");
pub mod scanner;

use crate::state::AppState;
use anyhow::{anyhow, Context, Result};
pub use batch_db::SyncDryRunReport;
use batch_db::{
    deduplicate_paths_with_reviews, deduplicate_records_with_reviews, SyncStreamSession,
};
use chrono::Utc;
use recognizer::{Recognizer, RecognizerOptions};
use reqwest::{Client, Proxy, StatusCode};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc, Mutex, OnceLock},
    time::{Duration, Instant, UNIX_EPOCH},
};
use tokio::{
    fs,
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt},
    time::sleep,
};
use tracing::{debug, error, info, warn};
use xxhash_rust::xxh3::{xxh3_64, Xxh3};

pub const FLAG_IS_SPECIAL: i16 = 1;
pub const FLAG_MANUAL_OVERRIDE: i16 = 2;

pub fn encode_version_flags(version_tag: &str) -> i32 {
    const TAGS: [&str; 25] = [
        "4K", "1080p", "720p", "REMUX", "BluRay", "WEB-DL", "120FPS", "60FPS",
        "杜比视界", "HDR10+", "HDR", "SDR", "IMAX", "Atmos", "TrueHD", "DTS-HD",
        "FLAC", "DDP5.1", "DDP", "国粤双语", "国语", "粤语", "泰语中字", "特效字幕", "中字",
    ];
    version_tag.split('·').fold(0, |flags, tag| {
        match TAGS.iter().position(|&known| known == tag.trim()) {
            Some(bit) => flags | (1 << bit),
            None => flags,
        }
    })
}

pub fn compute_dir_key(root_dir: &str) -> i64 {
    xxh3_64(root_dir.as_bytes()) as i64
}

fn physical_root_dir(root_dir: &str) -> &str {
    root_dir.rsplit_once("::").map_or(root_dir, |(path, _)| path)
}

pub fn compose_alist_path(root_dir: &str, sub_dir: &str, file_name: &str) -> String {
    let root = physical_root_dir(root_dir);
    let mut path = String::with_capacity(root.len() + sub_dir.len() + file_name.len() + 3);
    // 带前导斜杠的 sub_dir 保存无法由逻辑根目录推导的物理父目录。
    let base = if sub_dir.starts_with('/') { "" } else { root };
    for segment in [base, sub_dir, file_name]
        .into_iter()
        .flat_map(|part| part.split('/'))
        .filter(|part| !part.is_empty())
    {
        path.push('/');
        path.push_str(segment);
    }
    path
}

const MIN_SYNC_INTERVAL_SEC: u64 = 60;
const STARTUP_OVERDUE_GRACE: Duration = Duration::from_secs(15);
const CONFIG_RELOAD_GRACE: Duration = Duration::from_secs(1);
// 连续失败指数退避阶梯：5 分钟 -> 15 分钟 -> 30 分钟 -> 1 小时 -> 恢复正常 sync_interval_sec
const SYNC_ERROR_BACKOFF_SECS: &[u64] = &[300, 900, 1800, 3600];
const SYNC_LAST_CHECK_KEY: &str = "sync.last_check_at";
const MAX_SYNC_DOWNLOAD_BYTES: usize = 256 * 1024 * 1024;
const MAX_ZIP_TXT_BYTES: usize = 256 * 1024 * 1024;
const SYNC_BUCKET_COUNT: usize = 32;

#[derive(Clone, PartialEq, Eq)]
struct LocalFileStat {
    source: String,
    size: u64,
    mtime_sec: i64,
    mtime_nsec: u32,
}

static LAST_LOCAL_STAT: OnceLock<Mutex<Option<LocalFileStat>>> = OnceLock::new();

fn clear_last_local_stat() {
    if let Some(lock) = LAST_LOCAL_STAT.get() {
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn local_stat_matches(stat: &LocalFileStat) -> bool {
    LAST_LOCAL_STAT
        .get()
        .and_then(|lock| lock.lock().unwrap_or_else(|e| e.into_inner()).clone())
        .is_some_and(|prev| prev == *stat)
}

fn save_last_local_stat(stat: LocalFileStat) {
    let lock = LAST_LOCAL_STAT.get_or_init(|| Mutex::new(None));
    *lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(stat);
}

fn extract_local_file_stat(source: &str, meta: &std::fs::Metadata) -> LocalFileStat {
    let (mtime_sec, mtime_nsec) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs() as i64, d.subsec_nanos()))
        .unwrap_or((0, 0));
    LocalFileStat {
        source: source.to_string(),
        size: meta.len(),
        mtime_sec,
        mtime_nsec,
    }
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn create(prefix: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "rx-emby-{}-{}",
            prefix,
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("创建同步临时目录失败: {}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn try_trigger_sync(state: &AppState) -> bool {
    if state.sync_ctrl.is_syncing.load(Ordering::SeqCst) {
        return false;
    }
    state.sync_ctrl.manual_trigger.notify_one();
    true
}

enum FetchedSourceFile {
    NotModified,
    Ready {
        path: PathBuf,
        file_hash: u64,
        etag: Option<String>,
        is_zip: bool,
        local_stat: Option<LocalFileStat>,
    },
}

fn compute_next_run_at(
    last_sync_utc: Option<chrono::DateTime<Utc>>,
    interval: Duration,
    overdue_grace: Duration,
) -> tokio::time::Instant {
    let now = tokio::time::Instant::now();
    if let Some(last_utc) = last_sync_utc {
        let elapsed_sec = Utc::now()
            .signed_duration_since(last_utc)
            .num_seconds()
            .max(0) as u64;
        let interval_sec = interval.as_secs();
        if elapsed_sec >= interval_sec {
            now + overdue_grace
        } else {
            now + Duration::from_secs(interval_sec - elapsed_sec)
        }
    } else {
        now + interval
    }
}

fn remaining_wait_secs(next_run_at: tokio::time::Instant) -> u64 {
    next_run_at
        .saturating_duration_since(tokio::time::Instant::now())
        .as_secs()
}

fn compute_retry_backoff_sec(consecutive_failures: u32, interval_sec: u64) -> u64 {
    let idx = consecutive_failures.saturating_sub(1) as usize;
    match SYNC_ERROR_BACKOFF_SECS.get(idx) {
        Some(&step_sec) => interval_sec.min(step_sec),
        None => interval_sec,
    }
}

fn schedule_after_sync(
    succeeded: bool,
    interval_sec: u64,
    consecutive_failures: &mut u32,
    cycle_anchor_utc: &mut chrono::DateTime<Utc>,
) -> tokio::time::Instant {
    let now = tokio::time::Instant::now();
    if succeeded {
        // 仅在同步/检查成功时重置连续失败计数并推进周期锚点；失败时保持原锚点并按指数退避重试
        *consecutive_failures = 0;
        *cycle_anchor_utc = Utc::now();
        now + Duration::from_secs(interval_sec)
    } else {
        *consecutive_failures = consecutive_failures.saturating_add(1);
        let wait_sec = compute_retry_backoff_sec(*consecutive_failures, interval_sec);
        now + Duration::from_secs(wait_sec)
    }
}

fn should_fold_consecutive_failure(
    prev_status: Option<&str>,
    prev_error: Option<&str>,
    current_error: &str,
) -> bool {
    prev_status == Some("failed")
        && prev_error
            .map(str::trim)
            .is_some_and(|prev| !prev.is_empty() && prev == current_error.trim())
}

async fn record_sync_failure(
    db: &sqlx::PgPool,
    log_id: i64,
    started_at: chrono::DateTime<Utc>,
    finished_at: chrono::DateTime<Utc>,
    duration_ms: i64,
    err_msg: &str,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let prev: Option<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, status, error_message FROM sync_logs WHERE id < $1 ORDER BY id DESC LIMIT 1 FOR UPDATE",
    )
    .bind(log_id)
    .fetch_optional(&mut *tx)
    .await?;

    if let Some((prev_id, prev_status, prev_err)) = prev {
        if should_fold_consecutive_failure(
            Some(prev_status.as_str()),
            prev_err.as_deref(),
            err_msg,
        ) {
            let repeat_count: i32 = sqlx::query_scalar(
                r#"
                UPDATE sync_logs
                SET started_at = $1,
                    finished_at = $2,
                    duration_ms = $3,
                    repeat_count = repeat_count + 1
                WHERE id = $4
                RETURNING repeat_count
                "#,
            )
            .bind(started_at)
            .bind(finished_at)
            .bind(duration_ms)
            .bind(prev_id)
            .fetch_one(&mut *tx)
            .await?;

            sqlx::query("DELETE FROM sync_logs WHERE id = $1")
                .bind(log_id)
                .execute(&mut *tx)
                .await?;

            tx.commit().await?;
            info!(
                "连续相同同步错误已合并至批次 #{}（累计 {} 次）",
                prev_id, repeat_count
            );
            return Ok(());
        }
    }

    sqlx::query(
        "UPDATE sync_logs SET finished_at = $1, duration_ms = $2, status = 'failed', error_message = $3, repeat_count = 1 WHERE id = $4",
    )
    .bind(finished_at)
    .bind(duration_ms)
    .bind(err_msg)
    .bind(log_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

async fn load_last_sync_utc(state: &AppState) -> Option<chrono::DateTime<Utc>> {
    let log_ts = match sqlx::query_scalar::<_, Option<chrono::DateTime<Utc>>>(
        "SELECT MAX(started_at) FROM sync_logs WHERE status = 'success'",
    )
    .fetch_one(&state.db)
    .await
    {
        Ok(ts) => ts,
        Err(e) => {
            warn!("读取最近成功同步时间失败，将回退到检查游标: {}", e);
            None
        }
    };

    let check_ts = load_persisted_cursor(state, SYNC_LAST_CHECK_KEY)
        .await
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
        .map(|dt| dt.with_timezone(&Utc));

    match (log_ts, check_ts) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

pub fn spawn_sync_worker(state: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut config_rx = state.config_tx.subscribe();
        let (mut current_interval_sec, mut current_source, mut current_proxy) = {
            let cfg = state.config.load();
            (
                cfg.sync_interval_sec.max(MIN_SYNC_INTERVAL_SEC),
                cfg.strm_txt_source.clone(),
                cfg.tmdb_proxy_url.clone(),
            )
        };
        let mut consecutive_failures: u32 = 0;

        let last_sync_utc = load_last_sync_utc(&state).await;
        // 即使历史从未同步，也以启动时刻作为当前周期锚点，保证调整周期时保留已等待时长
        let mut cycle_anchor_utc = last_sync_utc.unwrap_or_else(Utc::now);
        let mut next_run_at = compute_next_run_at(
            last_sync_utc,
            Duration::from_secs(current_interval_sec),
            STARTUP_OVERDUE_GRACE,
        );

        info!(
            "增量同步调度器已启动，当前同步周期: {} 秒，距下次定时检查: {} 秒",
            current_interval_sec,
            remaining_wait_secs(next_run_at)
        );

        loop {
            let timer = tokio::time::sleep_until(next_run_at);
            tokio::pin!(timer);

            tokio::select! {
                _ = state.shutdown_token.cancelled() => {
                    info!("收到停机信号，增量同步调度器退出");
                    break;
                }
                _ = &mut timer => {
                    info!("定时同步周期到达，开始执行索引增量同步");
                    let result = tokio::select! {
                        _ = state.shutdown_token.cancelled() => {
                            info!("停机时取消正在运行的定时同步");
                            break;
                        }
                        result = run_sync_once(&state, false) => result,
                    };
                    let ok = match result {
                        Ok(()) => true,
                        Err(e) => {
                            error!("定时增量同步执行失败: {:#}", e);
                            false
                        }
                    };
                    next_run_at = schedule_after_sync(
                        ok,
                        current_interval_sec,
                        &mut consecutive_failures,
                        &mut cycle_anchor_utc,
                    );
                    if !ok {
                        warn!(
                            "索引同步连续失败 {} 次，将在 {} 秒后重试",
                            consecutive_failures,
                            remaining_wait_secs(next_run_at)
                        );
                    }
                }
                _ = state.sync_ctrl.manual_trigger.notified() => {
                    info!("收到手动触发指令，立即执行全量对账同步");
                    let result = tokio::select! {
                        _ = state.shutdown_token.cancelled() => {
                            info!("停机时取消正在运行的手动同步");
                            break;
                        }
                        result = run_sync_once(&state, true) => result,
                    };
                    let ok = match result {
                        Ok(()) => true,
                        Err(e) => {
                            error!("手动触发同步执行失败: {:#}", e);
                            false
                        }
                    };
                    next_run_at = schedule_after_sync(
                        ok,
                        current_interval_sec,
                        &mut consecutive_failures,
                        &mut cycle_anchor_utc,
                    );
                    if !ok {
                        warn!(
                            "索引同步连续失败 {} 次，将在 {} 秒后重试",
                            consecutive_failures,
                            remaining_wait_secs(next_run_at)
                        );
                    }
                }
                changed = config_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let (new_interval, new_source, new_proxy) = {
                        let cfg = config_rx.borrow_and_update();
                        (
                            cfg.sync_interval_sec.max(MIN_SYNC_INTERVAL_SEC),
                            cfg.strm_txt_source.clone(),
                            cfg.tmdb_proxy_url.clone(),
                        )
                    };
                    let proxy_changed = new_proxy != current_proxy;
                    current_proxy = new_proxy;

                    if new_source != current_source {
                        current_source = new_source;
                        current_interval_sec = new_interval;
                        consecutive_failures = 0;
                        // 索引源地址变更时清理旧 ETag/哈希/本地 stat 游标，避免新源命中旧缓存并立即触发同步
                        *state.sync_ctrl.last_file_hash.write().await = None;
                        clear_last_local_stat();
                        if let Err(err) = sqlx::query(
                            "DELETE FROM system_configs WHERE config_key IN ('sync.last_etag', 'sync.last_file_hash')",
                        )
                        .execute(&state.db)
                        .await
                        {
                            warn!("清理旧同步游标失败: {:#}", err);
                        }
                        next_run_at = tokio::time::Instant::now() + CONFIG_RELOAD_GRACE;
                        info!(
                            "检测到索引源变更为 {}，已清理旧游标并将在 {} 秒后触发同步",
                            current_source,
                            remaining_wait_secs(next_run_at)
                        );
                    } else if proxy_changed && consecutive_failures > 0 {
                        current_interval_sec = new_interval;
                        consecutive_failures = 0;
                        next_run_at = tokio::time::Instant::now() + CONFIG_RELOAD_GRACE;
                        info!(
                            "检测到代理地址变更且此前同步失败，已重置退避计数并将在 {} 秒后重试",
                            remaining_wait_secs(next_run_at)
                        );
                    } else if new_interval != current_interval_sec {
                        current_interval_sec = new_interval;
                        if consecutive_failures > 0 {
                            let wait_sec = compute_retry_backoff_sec(
                                consecutive_failures,
                                current_interval_sec,
                            );
                            next_run_at = tokio::time::Instant::now() + Duration::from_secs(wait_sec);
                        } else {
                            next_run_at = compute_next_run_at(
                                Some(cycle_anchor_utc),
                                Duration::from_secs(current_interval_sec),
                                CONFIG_RELOAD_GRACE,
                            );
                        }
                        info!(
                            "检测到同步周期热更新为 {} 秒，距下次定时检查: {} 秒",
                            current_interval_sec,
                            remaining_wait_secs(next_run_at)
                        );
                    }
                }
            }
        }
    })
}

struct SyncFlagGuard<'a>(&'a AppState);

impl Drop for SyncFlagGuard<'_> {
    fn drop(&mut self) {
        self.0.sync_ctrl.is_syncing.store(false, Ordering::SeqCst);
    }
}

pub async fn run_sync_once(state: &AppState, force: bool) -> Result<()> {
    run_sync_mode(state, force, false).await
}

pub async fn run_full_reparse_once(state: &AppState) -> Result<()> {
    run_sync_mode(state, true, true).await
}

async fn run_sync_mode(state: &AppState, force: bool, reparse: bool) -> Result<()> {
    if state
        .sync_ctrl
        .is_syncing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        warn!("已有同步任务正在运行中，跳过本次重复触发");
        return Ok(());
    }

    let _sync_flag = SyncFlagGuard(state);
    let res = execute_sync_pipeline(state, force, reparse).await;
    *state.sync_ctrl.progress.write().await = None;
    res
}

struct SyncPipelineOutcome {
    total_lines: i32,
    added_episodes: i32,
    deleted_episodes: i32,
    new_media_items: i32,
    updated_folder_ids: Vec<i64>,
}

struct SyncProgressUpdate {
    log_id: i64,
    started_at: chrono::DateTime<chrono::Utc>,
    stage: &'static str,
    step: u8,
    percent: u8,
    message: String,
    scanned_lines: i32,
    valid_records: i32,
}

async fn set_sync_progress(state: &AppState, update: SyncProgressUpdate) {
    *state.sync_ctrl.progress.write().await = Some(crate::state::SyncProgress {
        log_id: Some(update.log_id),
        stage: update.stage.to_string(),
        step: update.step,
        total_steps: 5,
        percent: update.percent.min(100),
        message: update.message,
        scanned_lines: update.scanned_lines,
        valid_records: update.valid_records,
        started_at: update.started_at,
    });
}

async fn load_persisted_cursor(state: &AppState, key: &str) -> Option<String> {
    let value = match sqlx::query_scalar::<_, String>(
        "SELECT config_value FROM system_configs WHERE config_key = $1",
    )
    .bind(key)
    .fetch_optional(&state.db)
    .await
    {
        Ok(value) => value,
        Err(err) => {
            warn!("读取同步游标 {} 失败: {:#}", key, err);
            None
        }
    };
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn save_persisted_cursor(state: &AppState, key: &str, val: &str, desc: &str) {
    if let Err(err) = sqlx::query(
        r#"
        INSERT INTO system_configs (config_key, config_value, value_type, description, updated_at)
        VALUES ($1, $2, 'string', $3, NOW())
        ON CONFLICT (config_key) DO UPDATE SET
            config_value = EXCLUDED.config_value,
            updated_at = NOW()
        "#,
    )
    .bind(key)
    .bind(val)
    .bind(desc)
    .execute(&state.db)
    .await
    {
        warn!("保存同步游标 {} 失败: {:#}", key, err);
    }
}

static SYNC_HTTP_CLIENTS: OnceLock<Mutex<HashMap<Option<String>, Client>>> = OnceLock::new();

fn build_sync_http_client(proxy_url: Option<&str>) -> Result<Client> {
    let key = proxy_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let clients = SYNC_HTTP_CLIENTS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(client) = clients.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(client.clone());
    }
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(600))
        .redirect(reqwest::redirect::Policy::limited(3));
    if let Some(p) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let proxy = Proxy::all(p).with_context(|| format!("无效的同步代理地址: {}", p))?;
        builder = builder.proxy(proxy);
    }
    let client = builder.build().context("构建同步 HTTP Client 失败")?;
    let mut cache = clients.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= 8 {
        cache.clear();
    }
    Ok(cache.entry(key).or_insert(client).clone())
}

fn is_zip_magic(source: &str, magic: &[u8]) -> bool {
    let clean_source = source.split('?').next().unwrap_or(source).to_lowercase();
    clean_source.ends_with(".zip") || magic.starts_with(&[0x50, 0x4B, 0x03, 0x04])
}

async fn fetch_source_to_file(
    state: &AppState,
    source: &str,
    work_dir: &Path,
    last_etag: Option<&str>,
    has_prev_hash: bool,
    force: bool,
) -> Result<FetchedSourceFile> {
    if source.starts_with("http://") || source.starts_with("https://") {
        let proxy = state.config.load().tmdb_proxy_url.clone();
        let client = build_sync_http_client(proxy.as_deref())?;
        let mut last_err = None;
        let mut resp_opt = None;
        for attempt in 1..=3 {
            let mut req = client.get(source);
            if !force {
                if let Some(etag) = last_etag {
                    req = req.header("If-None-Match", etag);
                }
            }
            match req.send().await {
                Ok(r) => {
                    resp_opt = Some(r);
                    break;
                }
                Err(e) => {
                    let is_last = attempt == 3;
                    if !is_last {
                        warn!(
                            "⚠️ [Sync] 下载索引源第 {} 次失败，1.5s 后重试 ({}): {}",
                            attempt, source, e
                        );
                        tokio::time::sleep(Duration::from_millis(1500)).await;
                    }
                    last_err = Some(e);
                }
            }
        }
        let resp = match resp_opt {
            Some(r) => r,
            None => {
                let error = match last_err {
                    Some(error) => anyhow::Error::from(error),
                    None => anyhow!("下载索引源请求未能完成"),
                };
                return Err(error).with_context(|| format!("下载索引源失败: {}", source));
            }
        };
        if resp.status() == StatusCode::NOT_MODIFIED {
            return Ok(FetchedSourceFile::NotModified);
        }
        let resp = resp.error_for_status()?;
        let new_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let out_path = work_dir.join("source.raw");
        let mut file = fs::File::create(&out_path)
            .await
            .with_context(|| format!("创建同步下载临时文件失败: {}", out_path.display()))?;
        let mut resp = resp;
        let mut hasher = Xxh3::new();
        let mut total_bytes: usize = 0;
        let mut magic = [0u8; 4];
        let mut magic_len: usize = 0;
        while let Some(chunk) = resp.chunk().await? {
            total_bytes = total_bytes.saturating_add(chunk.len());
            if total_bytes > MAX_SYNC_DOWNLOAD_BYTES {
                return Err(anyhow!("远程索引超过 {} 字节上限", MAX_SYNC_DOWNLOAD_BYTES));
            }
            if magic_len < 4 {
                let take = (4 - magic_len).min(chunk.len());
                magic[magic_len..magic_len + take].copy_from_slice(&chunk[..take]);
                magic_len += take;
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(FetchedSourceFile::Ready {
            path: out_path,
            file_hash: hasher.digest(),
            etag: new_etag,
            is_zip: is_zip_magic(source, &magic[..magic_len]),
            local_stat: None,
        })
    } else {
        let meta1 = fs::metadata(source)
            .await
            .with_context(|| format!("读取本地索引文件失败: {}", source))?;
        if !meta1.is_file() {
            return Err(anyhow!("本地索引源不是常规文件: {}", source));
        }
        if meta1.len() > MAX_SYNC_DOWNLOAD_BYTES as u64 {
            return Err(anyhow!("本地索引超过 {} 字节上限", MAX_SYNC_DOWNLOAD_BYTES));
        }
        let stat = extract_local_file_stat(source, &meta1);
        if !force && has_prev_hash && local_stat_matches(&stat) {
            return Ok(FetchedSourceFile::NotModified);
        }
        sleep(Duration::from_millis(300)).await;
        let meta2 = fs::metadata(source)
            .await
            .with_context(|| format!("读取本地索引文件失败: {}", source))?;
        if meta1.len() != meta2.len() {
            return Err(anyhow!(
                "本地索引文件 {} 正在写入中（大小变化 {} -> {}），跳过本次同步",
                source,
                meta1.len(),
                meta2.len()
            ));
        }
        let mut file = fs::File::open(source)
            .await
            .with_context(|| format!("读取本地索引文件失败: {}", source))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut hasher = Xxh3::new();
        let mut total_bytes: usize = 0;
        let mut magic = [0u8; 4];
        let mut magic_len: usize = 0;
        loop {
            let n = file
                .read(&mut buf)
                .await
                .with_context(|| format!("读取本地索引文件失败: {}", source))?;
            if n == 0 {
                break;
            }
            total_bytes = total_bytes.saturating_add(n);
            if total_bytes > MAX_SYNC_DOWNLOAD_BYTES {
                return Err(anyhow!("本地索引超过 {} 字节上限", MAX_SYNC_DOWNLOAD_BYTES));
            }
            if magic_len < 4 {
                let take = (4 - magic_len).min(n);
                magic[magic_len..magic_len + take].copy_from_slice(&buf[..take]);
                magic_len += take;
            }
            hasher.update(&buf[..n]);
        }
        Ok(FetchedSourceFile::Ready {
            path: PathBuf::from(source),
            file_hash: hasher.digest(),
            etag: None,
            is_zip: is_zip_magic(source, &magic[..magic_len]),
            local_stat: Some(stat),
        })
    }
}

async fn extract_txt_from_zip_file(zip_path: PathBuf, work_dir: PathBuf) -> Result<PathBuf> {
    tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(&zip_path)
            .with_context(|| format!("打开 .zip 压缩包失败: {}", zip_path.display()))?;
        let mut archive = zip::ZipArchive::new(file).context("解析 .zip 压缩包失败")?;
        if archive.is_empty() {
            return Err(anyhow!(".zip 压缩包内无任何文件"));
        }

        let mut target_idx: Option<usize> = None;
        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_lowercase();
            if name == "strm.txt" || name.ends_with("/strm.txt") {
                target_idx = Some(i);
                break;
            }
            if target_idx.is_none() && name.ends_with(".txt") {
                target_idx = Some(i);
            }
        }

        let idx = target_idx.ok_or_else(|| anyhow!(".zip 压缩包内未找到 .txt 索引文件"))?;
        let entry = archive.by_index(idx)?;
        if entry.size() > MAX_ZIP_TXT_BYTES as u64 {
            return Err(anyhow!("zip 内 .txt 超过 {} 字节上限", MAX_ZIP_TXT_BYTES));
        }
        let out_path = work_dir.join("extracted.txt");
        let out_file = std::fs::File::create(&out_path)
            .with_context(|| format!("创建解压临时文件失败: {}", out_path.display()))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, out_file);
        let mut limited = entry.take(MAX_ZIP_TXT_BYTES as u64 + 1);
        let copied = std::io::copy(&mut limited, &mut writer).context("流式解压 .txt 内容失败")?;
        writer.flush()?;
        if copied > MAX_ZIP_TXT_BYTES as u64 {
            return Err(anyhow!("zip 内 .txt 超过 {} 字节上限", MAX_ZIP_TXT_BYTES));
        }
        Ok(out_path)
    })
    .await?
}

/// 识别后的根目录可跨同级季目录，分桶键须保留共同的顶级路径。
fn bucket_index_for_line(line: &str) -> Option<usize> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let raw = trimmed
        .split_once('#')
        .map(|(_, url)| url.trim())
        .unwrap_or(trimmed);
    let clean = parser::extract_clean_alist_path(raw)?;
    let Some((top, _)) = clean.trim_start_matches('/').split_once('/') else {
        return Some(0);
    };
    Some(1 + (xxh3_64(top.as_bytes()) as usize) % (SYNC_BUCKET_COUNT - 1))
}

struct PartitionSummary {
    total_lines: i32,
    truncated: bool,
    bucket_paths: Vec<PathBuf>,
}

async fn partition_txt_into_buckets(
    txt_path: PathBuf,
    work_dir: PathBuf,
    max_lines: usize,
) -> Result<PartitionSummary> {
    tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(&txt_path)
            .with_context(|| format!("打开索引文件失败: {}", txt_path.display()))?;
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut writers: Vec<Option<BufWriter<std::fs::File>>> =
            (0..SYNC_BUCKET_COUNT).map(|_| None).collect();
        let mut paths: Vec<Option<PathBuf>> = vec![None; SYNC_BUCKET_COUNT];
        let mut line = String::with_capacity(512);
        let mut total_lines = 0_i32;
        let mut truncated = false;

        loop {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            if max_lines > 0 && (total_lines as usize) >= max_lines {
                truncated = true;
                break;
            }
            total_lines += 1;

            if let Some(bucket) = bucket_index_for_line(&line) {
                let writer = match writers[bucket].as_mut() {
                    Some(w) => w,
                    None => {
                        let path = work_dir.join(format!("bucket_{:02}.txt", bucket));
                        let f = std::fs::File::create(&path).with_context(|| {
                            format!("创建同步分桶临时文件失败: {}", path.display())
                        })?;
                        paths[bucket] = Some(path);
                        writers[bucket] = Some(BufWriter::with_capacity(16 * 1024, f));
                        writers[bucket].as_mut().unwrap()
                    }
                };
                writer.write_all(line.as_bytes())?;
                if !line.ends_with('\n') {
                    writer.write_all(b"\n")?;
                }
            }
        }

        for mut writer in writers.into_iter().flatten() {
            writer.flush()?;
        }

        Ok(PartitionSummary {
            total_lines,
            truncated,
            bucket_paths: paths.into_iter().flatten().collect(),
        })
    })
    .await?
}

struct SyncMemoryTrimGuard;

impl Drop for SyncMemoryTrimGuard {
    fn drop(&mut self) {
        crate::state::trim_process_memory();
    }
}

fn recognizer_options(cfg: &crate::config::DynamicConfig) -> RecognizerOptions {
    RecognizerOptions {
        path_include_prefixes: cfg.sync_path_include_prefixes.clone(),
        path_exclude_prefixes: cfg.sync_path_exclude_prefixes.clone(),
        filename_exclude_patterns: cfg.sync_filename_exclude_patterns.clone(),
        ignore_left_path: cfg.sync_ignore_left_path,
        custom_recognition_words: cfg.sync_custom_recognition_words.clone(),
        special_mode: cfg.sync_special_mode.clone(),
    }
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct DryRunOverrides {
    pub path_include_prefixes: Option<String>,
    pub path_exclude_prefixes: Option<String>,
    pub filename_exclude_patterns: Option<String>,
    pub ignore_left_path: Option<bool>,
    pub custom_recognition_words: Option<String>,
    pub special_mode: Option<String>,
}

pub async fn run_sync_dry_run(
    state: &AppState,
    override_cfg: Option<DryRunOverrides>,
) -> Result<SyncDryRunReport> {
    let cfg = state.config.load();
    let source = cfg.strm_txt_source.clone();
    let mut options = recognizer_options(&cfg);
    drop(cfg);
    if let Some(overrides) = override_cfg {
        if let Some(value) = overrides.path_include_prefixes {
            options.path_include_prefixes = value;
        }
        if let Some(value) = overrides.path_exclude_prefixes {
            options.path_exclude_prefixes = value;
        }
        if let Some(value) = overrides.filename_exclude_patterns {
            options.filename_exclude_patterns = value;
        }
        if let Some(value) = overrides.ignore_left_path {
            options.ignore_left_path = value;
        }
        if let Some(value) = overrides.custom_recognition_words {
            options.custom_recognition_words = value;
        }
        if let Some(value) = overrides.special_mode {
            options.special_mode = value;
        }
    }

    let work_dir = TempDirGuard::create("dryrun")?;
    let FetchedSourceFile::Ready { path, is_zip, .. } =
        fetch_source_to_file(state, &source, work_dir.path(), None, false, true).await?
    else {
        return Err(anyhow!("Dry-Run 需要完整索引，索引源返回未变更"));
    };
    let txt_path = if is_zip {
        extract_txt_from_zip_file(path, work_dir.path().to_path_buf()).await?
    } else {
        path
    };
    let file = fs::File::open(&txt_path).await?;
    let mut lines = tokio::io::BufReader::with_capacity(64 * 1024, file).lines();
    let recognizer = Recognizer::new(&options);
    let mut report = SyncDryRunReport::default();
    let mut reviews = HashMap::new();
    let mut records = Vec::new();
    while let Some(line) = lines.next_line().await? {
        report.total_lines += 1;
        match recognizer.parse_with_review(&line, &mut Vec::new()) {
            Ok((rec, reason)) => {
                if let Some(reason) = reason {
                    reviews.entry(rec.path_hash).or_insert(reason);
                }
                records.push(rec);
            }
            Err("empty_or_comment" | "non_video") => {}
            Err(_) => report.excluded += 1,
        }
    }
    drop(lines);
    recognizer.refine_with_reviews(&mut records, &mut reviews);
    let mut deduped = deduplicate_paths_with_reviews(records, Some(&mut reviews));
    batch_db::resolve_dir_shapes(&mut *state.db.acquire().await?, &mut deduped, &mut reviews, &recognizer, false).await?;
    batch_db::dry_run_diff(&state.db, &deduped, &reviews, report).await
}

async fn execute_sync_pipeline(state: &AppState, force: bool, reparse: bool) -> Result<()> {
    let _mem_trim_guard = SyncMemoryTrimGuard;
    let start_instant = Instant::now();
    let started_at = Utc::now();
    let cfg = state.config.load();
    let source = cfg.strm_txt_source.clone();
    let batch_size = cfg.db_batch_size;
    let max_lines = if reparse { 0 } else { cfg.sync_max_lines_limit };
    let recognizer = Recognizer::new(&recognizer_options(&cfg));

    let persisted_etag = load_persisted_cursor(state, "sync.last_etag").await;
    let mut mem_hash = *state.sync_ctrl.last_file_hash.read().await;
    if mem_hash.is_none() {
        if let Some(raw_h) = load_persisted_cursor(state, "sync.last_file_hash").await {
            if let Ok(parsed_h) = u64::from_str_radix(raw_h.trim_start_matches("0x"), 16) {
                mem_hash = Some(parsed_h);
                *state.sync_ctrl.last_file_hash.write().await = mem_hash;
            }
        }
    }

    let log_id: i64 = sqlx::query_scalar(
        "INSERT INTO sync_logs (started_at, status) VALUES ($1, 'running') RETURNING id",
    )
    .bind(started_at)
    .fetch_one(&state.db)
    .await?;

    set_sync_progress(
        state,
        SyncProgressUpdate {
            log_id,
            started_at,
            stage: "downloading",
            step: 1,
            percent: 10,
            message: "正在下载/读取索引源…".to_string(),
            scanned_lines: 0,
            valid_records: 0,
        },
    )
    .await;

    let work_dir = TempDirGuard::create("sync")?;
    let fetched = match fetch_source_to_file(
        state,
        &source,
        work_dir.path(),
        persisted_etag.as_deref(),
        mem_hash.is_some(),
        force,
    )
    .await
    {
        Ok(FetchedSourceFile::NotModified) if reparse => {
            let error = anyhow!("全量重解析需要完整索引，索引源返回未变更");
            record_sync_failure(
                &state.db,
                log_id,
                started_at,
                Utc::now(),
                start_instant.elapsed().as_millis() as i64,
                &error.to_string(),
            )
            .await?;
            return Err(error);
        }
        Ok(FetchedSourceFile::NotModified) => {
            info!("索引源未变更（HTTP 304 或本地 mtime/size 一致），跳过本次同步");
            let now = Utc::now();
            *state.sync_ctrl.last_sync_time.write().await = Some(now);
            save_persisted_cursor(
                state,
                SYNC_LAST_CHECK_KEY,
                &now.to_rfc3339(),
                "最近一次索引检查时间",
            )
            .await;
            if let Err(err) = sqlx::query("DELETE FROM sync_logs WHERE id = $1")
                .bind(log_id)
                .execute(&state.db)
                .await
            {
                debug!("清理无变化同步日志 id={} 失败: {:#}", log_id, err);
            }
            return Ok(());
        }
        Ok(FetchedSourceFile::Ready {
            path,
            file_hash,
            etag,
            is_zip,
            local_stat,
        }) => (path, file_hash, etag, is_zip, local_stat),
        Err(e) => {
            let err_msg = format!("{:#}", e);
            if let Err(log_err) = record_sync_failure(
                &state.db,
                log_id,
                started_at,
                Utc::now(),
                start_instant.elapsed().as_millis() as i64,
                &err_msg,
            )
            .await
            {
                error!("记录同步下载失败状态失败 log_id={}: {:#}", log_id, log_err);
            }
            return Err(e);
        }
    };

    let (source_path, file_hash, new_etag, is_zip, local_stat) = fetched;
    if !force && mem_hash == Some(file_hash) {
        info!("索引文件哈希未变更 ({:#x})，跳过本次入库", file_hash);
        if let Some(stat) = local_stat {
            save_last_local_stat(stat);
        }
        let now = Utc::now();
        *state.sync_ctrl.last_sync_time.write().await = Some(now);
        save_persisted_cursor(
            state,
            SYNC_LAST_CHECK_KEY,
            &now.to_rfc3339(),
            "最近一次索引检查时间",
        )
        .await;
        if let Some(ref etag) = new_etag {
            save_persisted_cursor(state, "sync.last_etag", etag, "最近一次同步远程索引 ETag").await;
        }
        if let Err(err) = sqlx::query("DELETE FROM sync_logs WHERE id = $1")
            .bind(log_id)
            .execute(&state.db)
            .await
        {
            debug!("清理未变更同步日志 id={} 失败: {:#}", log_id, err);
        }
        return Ok(());
    }

    let pipeline_res: Result<SyncPipelineOutcome> = async {
        let txt_path = if is_zip {
            set_sync_progress(
                state,
                SyncProgressUpdate {
                    log_id,
                    started_at,
                    stage: "extracting",
                    step: 2,
                    percent: 22,
                    message: "正在流式解压 .zip 压缩索引…".to_string(),
                    scanned_lines: 0,
                    valid_records: 0,
                },
            )
            .await;
            info!("检测到 .zip 压缩索引源，正在流式解压至临时目录...");
            extract_txt_from_zip_file(source_path, work_dir.path().to_path_buf()).await?
        } else {
            source_path
        };

        set_sync_progress(
            state,
            SyncProgressUpdate {
                log_id,
                started_at,
                stage: "parsing",
                step: 3,
                percent: 32,
                message: "正在按目录流式分桶切分索引…".to_string(),
                scanned_lines: 0,
                valid_records: 0,
            },
        )
        .await;

        let partition = partition_txt_into_buckets(
            txt_path,
            work_dir.path().to_path_buf(),
            max_lines,
        )
        .await?;
        let total_lines = partition.total_lines;
        let truncated = partition.truncated;
        let bucket_paths = partition.bucket_paths;
        let total_buckets = bucket_paths.len().max(1);

        info!(
            "索引流式分桶完成：读取行数 {}，生成 {} 个非空目录桶，开始逐桶解析入库...",
            total_lines,
            bucket_paths.len()
        );

        let mut session = SyncStreamSession::begin(
            &state.db,
            batch_size,
            force,
            reparse,
            truncated,
        )
        .await?;
        let mut total_valid_records = 0_i32;

        for (bucket_idx, bucket_path) in bucket_paths.into_iter().enumerate() {
            let file = fs::File::open(&bucket_path)
                .await
                .with_context(|| format!("打开同步分桶文件失败: {}", bucket_path.display()))?;
            let mut lines = tokio::io::BufReader::with_capacity(64 * 1024, file).lines();
            let mut parsed_records = Vec::with_capacity(2_048);
            let mut subtitle_index = scanner::SubtitleIndex::default();
            let mut scratch = Vec::new();

            while let Some(line) = lines.next_line().await? {
                subtitle_index.add_line(&line);
                if let Ok((rec, reason)) = recognizer.parse_with_review(&line, &mut scratch) {
                    if let Some(reason) = reason {
                        session.reviews.entry(rec.path_hash).or_insert(reason);
                    }
                    parsed_records.push(rec);
                }
            }
            drop(lines);
            let _ = fs::remove_file(&bucket_path).await;

            subtitle_index.attach(&mut parsed_records);
            drop(subtitle_index);
            recognizer.refine_with_reviews(&mut parsed_records, &mut session.reviews);
            let deduped = if reparse {
                deduplicate_paths_with_reviews(parsed_records, Some(&mut session.reviews))
            } else {
                deduplicate_records_with_reviews(parsed_records, Some(&mut session.reviews))
            };
            total_valid_records += deduped.len() as i32;

            session.process_bucket(deduped, &recognizer).await?;

            let done = bucket_idx + 1;
            let pct = (40 + ((done * 50) / total_buckets) as u8).min(90);
            set_sync_progress(
                state,
                SyncProgressUpdate {
                    log_id,
                    started_at,
                    stage: if done == total_buckets {
                        "writing_db"
                    } else {
                        "deduplicating"
                    },
                    step: if done == total_buckets { 5 } else { 4 },
                    percent: pct,
                    message: format!(
                        "正在逐桶解析并入库（{}/{} 桶，累计有效视频 {} 条）…",
                        done, total_buckets, total_valid_records
                    ),
                    scanned_lines: total_lines,
                    valid_records: total_valid_records,
                },
            )
            .await;
        }

        set_sync_progress(
            state,
            SyncProgressUpdate {
                log_id,
                started_at,
                stage: "writing_db",
                step: 5,
                percent: 94,
                message: "正在完成失效资源对账与事务提交…".to_string(),
                scanned_lines: total_lines,
                valid_records: total_valid_records,
            },
        )
        .await;

        let stats = session.finish(total_lines).await?;
        if let Some(stat) = local_stat {
            save_last_local_stat(stat);
        }
        if stats.deleted_episodes > 0 {
            state.caches.collage_cache.invalidate_all();
        }
        if stats.deleted_episodes > 0 || stats.browse_changed {
            if let Err(err) = crate::scraper::browse_tree::prune_empty_browse_dirs(&state.db).await {
                warn!("清理空物理目录树节点失败: {err:#}");
            }
            state.caches.browse_node_cache.invalidate_all();
        }
        if !stats.deleted_work_ids.is_empty() {
            for work_id in &stats.deleted_work_ids {
                for key in [
                    format!("work_{work_id}:Primary"),
                    format!("work_{work_id}:Backdrop"),
                    format!("media_{work_id}:Primary"),
                    format!("media_{work_id}:Backdrop"),
                ] {
                    state.caches.image_meta_cache.invalidate(&key).await;
                }
            }
        }

        *state.sync_ctrl.last_file_hash.write().await = Some(file_hash);
        *state.sync_ctrl.last_sync_time.write().await = Some(Utc::now());
        save_persisted_cursor(
            state,
            "sync.last_file_hash",
            &format!("{:#x}", file_hash),
            "最近一次成功入库的索引文件哈希",
        )
        .await;
        if let Some(ref etag) = new_etag {
            save_persisted_cursor(state, "sync.last_etag", etag, "最近一次同步远程索引 ETag").await;
        }

        Ok(SyncPipelineOutcome {
            total_lines: stats.total_lines,
            added_episodes: stats.added_episodes,
            deleted_episodes: stats.deleted_episodes,
            new_media_items: stats.new_media_items,
            updated_folder_ids: stats.updated_folder_ids,
        })
    }
    .await;

    let duration_ms = start_instant.elapsed().as_millis() as i64;
    let finished_at = Utc::now();

    match pipeline_res {
        Ok(SyncPipelineOutcome {
            total_lines,
            added_episodes: added,
            deleted_episodes: deleted,
            new_media_items: new_media,
            updated_folder_ids,
        }) => {
            sqlx::query(
                r#"
                UPDATE sync_logs SET
                    finished_at = $1, duration_ms = $2, total_lines = $3,
                    added_episodes = $4, deleted_episodes = $5, new_media_items = $6,
                    status = 'success'
                WHERE id = $7
                "#,
            )
            .bind(finished_at)
            .bind(duration_ms)
            .bind(total_lines)
            .bind(added)
            .bind(deleted)
            .bind(new_media)
            .bind(log_id)
            .execute(&state.db)
            .await?;

            for fid in updated_folder_ids {
                if let Err(error) = state
                    .scraper
                    .priority_tx
                    .try_send(crate::state::ScrapeTask::Folder(fid))
                {
                    warn!(folder_id = fid, %error, "无法将同步变更的目录加入刮削队列");
                }
            }
            if added > 0 || new_media > 0 {
                state.scraper.runtime.notify_wake();
            }

            state.caches.admin_stats_cache.invalidate_all();
            if reparse || added > 0 || deleted > 0 {
                state.caches.metadata_tag_map_cache.invalidate_all();
                state.caches.vlib_list_cache.invalidate_all();
                state.caches.vlib_count_cache.invalidate_all();
                state.caches.smart_view_options_cache.invalidate_all();
            }
            // Newly inserted staging folders are not visible in /Items until scraping verifies them.
            // Only announce a broad library refresh when indexed content was actually removed.
            if deleted > 0 {
                state.session_hub.broadcast(
                    None,
                    "LibraryChanged",
                    serde_json::json!({
                        "ItemsAdded": [], "ItemsRemoved": [], "ItemsUpdated": [],
                        "FoldersAddedTo": [],
                        "FoldersRemovedFrom": ["lib_movie", "lib_tv", "lib_anime", "lib_doc", "lib_variety"]
                    }),
                );
            }

            info!(
                "同步任务完成 (耗时 {}ms): 新增视频源 {}, 清理失效 {}, 新增目录分组 {}",
                duration_ms, added, deleted, new_media
            );
            Ok(())
        }
        Err(e) => {
            let err_msg = format!("{:#}", e);
            if let Err(log_err) = record_sync_failure(
                &state.db,
                log_id,
                started_at,
                finished_at,
                duration_ms,
                &err_msg,
            )
            .await
            {
                error!("记录同步失败状态失败 log_id={}: {:#}", log_id, log_err);
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        bucket_index_for_line, compute_next_run_at, compute_retry_backoff_sec,
        remaining_wait_secs, schedule_after_sync, should_fold_consecutive_failure,
        SYNC_ERROR_BACKOFF_SECS,
    };
    use chrono::{Duration as ChronoDuration, Utc};
    use std::time::Duration;

    #[test]
    fn compute_next_run_triggers_after_grace_when_overdue() {
        let last = Utc::now() - ChronoDuration::seconds(7200);
        let next = compute_next_run_at(
            Some(last),
            Duration::from_secs(3600),
            Duration::from_secs(15),
        );
        let wait = remaining_wait_secs(next);
        assert!((13..=15).contains(&wait));
    }

    #[test]
    fn compute_next_run_waits_remaining_interval_when_recent() {
        let last = Utc::now() - ChronoDuration::seconds(1000);
        let next = compute_next_run_at(
            Some(last),
            Duration::from_secs(3600),
            Duration::from_secs(15),
        );
        let wait = remaining_wait_secs(next);
        assert!((2595..=2600).contains(&wait));
    }

    #[test]
    fn compute_next_run_waits_full_interval_when_never_synced() {
        let next = compute_next_run_at(None, Duration::from_secs(3600), Duration::from_secs(15));
        let wait = remaining_wait_secs(next);
        assert!((3595..=3600).contains(&wait));
    }

    #[test]
    fn compute_retry_backoff_steps_and_caps_to_interval() {
        assert_eq!(compute_retry_backoff_sec(1, 21600), 300);
        assert_eq!(compute_retry_backoff_sec(2, 21600), 900);
        assert_eq!(compute_retry_backoff_sec(3, 21600), 1800);
        assert_eq!(compute_retry_backoff_sec(4, 21600), 3600);
        assert_eq!(compute_retry_backoff_sec(5, 21600), 21600);
        assert_eq!(compute_retry_backoff_sec(10, 21600), 21600);

        // Configured interval smaller than later backoff steps caps cleanly
        assert_eq!(compute_retry_backoff_sec(1, 1200), 300);
        assert_eq!(compute_retry_backoff_sec(2, 1200), 900);
        assert_eq!(compute_retry_backoff_sec(3, 1200), 1200);
        assert_eq!(compute_retry_backoff_sec(5, 1200), 1200);
    }

    #[test]
    fn schedule_after_sync_applies_exponential_backoff_and_keeps_anchor() {
        let original_anchor = Utc::now() - ChronoDuration::seconds(5000);
        let mut anchor = original_anchor;
        let mut failures = 0;

        for (idx, expected_sec) in SYNC_ERROR_BACKOFF_SECS
            .iter()
            .copied()
            .chain(std::iter::once(21600))
            .enumerate()
        {
            let next = schedule_after_sync(false, 21600, &mut failures, &mut anchor);
            let wait = remaining_wait_secs(next);
            assert_eq!(failures, (idx + 1) as u32);
            assert_eq!(anchor, original_anchor);
            assert!((expected_sec - 2..=expected_sec).contains(&wait));
        }
    }

    #[test]
    fn schedule_after_sync_resets_failures_and_advances_anchor_on_success() {
        let original_anchor = Utc::now() - ChronoDuration::seconds(5000);
        let mut anchor = original_anchor;
        let mut failures = 4;
        let next = schedule_after_sync(true, 3600, &mut failures, &mut anchor);
        let wait = remaining_wait_secs(next);
        assert_eq!(failures, 0);
        assert!(anchor > original_anchor);
        assert!((3598..=3600).contains(&wait));
    }

    #[test]
    fn consecutive_failure_folding_matches_only_identical_failed_rows() {
        assert!(!should_fold_consecutive_failure(None, None, "tls eof"));
        assert!(!should_fold_consecutive_failure(
            Some("success"),
            None,
            "tls eof"
        ));
        assert!(!should_fold_consecutive_failure(
            Some("failed"),
            None,
            "tls eof"
        ));
        assert!(!should_fold_consecutive_failure(
            Some("failed"),
            Some("other error"),
            "tls eof"
        ));
        assert!(!should_fold_consecutive_failure(
            Some("failed"),
            Some("   "),
            "   "
        ));
        assert!(should_fold_consecutive_failure(
            Some("failed"),
            Some("下载索引源失败: tls handshake eof"),
            "下载索引源失败: tls handshake eof"
        ));
        assert!(should_fold_consecutive_failure(
            Some("failed"),
            Some("下载索引源失败: tls handshake eof\n"),
            "下载索引源失败: tls handshake eof"
        ));
    }

    #[test]
    fn bucket_index_keeps_same_folder_subtitles_and_alpha_index_together() {
        assert_eq!(bucket_index_for_line(""), None);
        assert_eq!(bucket_index_for_line("# comment"), None);

        let video = bucket_index_for_line("剧集/三体/S01E01.strm#/d/剧集/三体/S01E01.mkv");
        let sub = bucket_index_for_line("剧集/三体/S01E01.zh.srt#/d/剧集/三体/S01E01.zh.srt");
        assert!(video.is_some());
        assert_eq!(video, sub);

        let alpha_a = bucket_index_for_line("电影/A 动作/片A.strm#/d/电影/A 动作/片A.mkv");
        let alpha_b = bucket_index_for_line("电影/B 喜剧/片B.strm#/d/电影/B 喜剧/片B.mkv");
        assert!(alpha_a.is_some());
        assert_eq!(alpha_a, alpha_b);
    }
}
