use crate::{config::BootstrapFileConfig, image_cache::enforce_image_cache_quota, state::AppState};
use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc};

#[derive(Serialize, sqlx::FromRow)]
struct ConfigRow {
    config_key: String,
    config_value: String,
    value_type: String,
    description: Option<String>,
}

pub(super) async fn list_configs(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut rows: Vec<ConfigRow> = sqlx::query_as(
        "SELECT config_key, config_value, value_type, description FROM system_configs ORDER BY config_key ASC",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    for r in &mut rows {
        let is_secret = r.value_type == "secret" && !r.config_value.is_empty();
        let has_proxy_credentials = r.config_key == "tmdb.proxy_url"
            && reqwest::Url::parse(&r.config_value)
                .is_ok_and(|url| !url.username().is_empty() || url.password().is_some());
        if is_secret || has_proxy_credentials {
            r.config_value = "********".to_string();
        }
    }

    Ok(Json(json!({ "configs": rows })))
}

#[derive(Deserialize)]
pub(super) struct RevealConfigReq {
    config_key: String,
}

/// 管理员按需查看单条敏感配置原文（仅返回指定 key，避免常规列表暴露全部密钥）
pub(super) async fn reveal_config(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<RevealConfigReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let key = payload.config_key.trim();
    if key.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "config_key 不能为空".into()));
    }
    let row: Option<ConfigRow> = sqlx::query_as(
        "SELECT config_key, config_value, value_type, description FROM system_configs WHERE config_key = $1",
    )
    .bind(key)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let Some(row) = row else {
        return Err((StatusCode::NOT_FOUND, "配置项不存在".into()));
    };

    Ok(Json(json!({
        "config_key": row.config_key,
        "config_value": row.config_value
    })))
}

#[derive(Deserialize)]
pub(super) struct UpdateConfigsReq {
    updates: HashMap<String, String>,
}

async fn validate_config_update(key: &str, value: &str) -> Result<(), String> {
    match key {
        "sync.special_mode" if !matches!(value, "season0" | "filter") => {
            return Err("sync.special_mode 必须为 season0 或 filter".into());
        }
        "scraper.no_match_policy"
            if !matches!(value, "archive" | "auto_local" | "browse_folder") =>
        {
            return Err(
                "scraper.no_match_policy 必须为 archive、auto_local 或 browse_folder".into(),
            );
        }
        "scraper.llm_reasoning_effort"
            if !matches!(value.trim().to_ascii_lowercase().as_str(), "" | "none" | "low" | "medium") =>
        {
            return Err("scraper.llm_reasoning_effort 必须为空或 none / low / medium".into());
        }
        _ => {}
    }
    let url_scheme = match key {
        "tmdb.api_base_url"
        | "tmdb.image_base_url"
        | "alist.base_url"
        | "scraper.llm_api_base_url"
        | "scraper.catalog_download_url" => Some(&["http", "https"][..]),
        "tmdb.proxy_url" => Some(&["http", "https", "socks5", "socks5h"][..]),
        _ => None,
    };
    if let Some(schemes) = url_scheme {
        if value.trim().is_empty()
            && matches!(
                key,
                "alist.base_url" | "scraper.llm_api_base_url" | "scraper.catalog_download_url"
            )
        {
            return Ok(());
        }
        let url = reqwest::Url::parse(value).map_err(|_| format!("配置 {} 必须是有效 URL", key))?;
        if !schemes.contains(&url.scheme()) || url.host_str().is_none() {
            return Err(format!("配置 {} URL scheme/host 无效", key));
        }
    }
    if key == "sync.strm_txt_source" {
        if value.starts_with("http://") || value.starts_with("https://") {
            reqwest::Url::parse(value).map_err(|_| "同步源 URL 无效".to_string())?;
        } else {
            if ["/dev/", "/proc/", "/sys/"]
                .iter()
                .any(|prefix| value.starts_with(prefix))
            {
                return Err("禁止读取系统伪文件路径".into());
            }
            let metadata = tokio::fs::metadata(value)
                .await
                .map_err(|_| "本地同步源必须是常规文件".to_string())?;
            if !metadata.is_file() {
                return Err("本地同步源必须是常规文件".into());
            }
        }
    }
    if key == "image_cache.cache_dir" {
        let path = std::path::Path::new(value);
        if value.trim().is_empty()
            || path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            return Err("图片缓存目录不能为空或包含 .. 路径段".into());
        }
    }
    Ok(())
}

pub(super) async fn update_configs(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<UpdateConfigsReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    for (key, value) in &payload.updates {
        validate_config_update(key, value)
            .await
            .map_err(|error| (StatusCode::BAD_REQUEST, error))?;
    }
    let updates: Vec<(String, String)> = payload
        .updates
        .into_iter()
        .filter(|(_, value)| value != "********")
        .collect();
    if !updates.is_empty() {
        let (keys, values): (Vec<String>, Vec<String>) = updates.into_iter().unzip();
        sqlx::query(
            r#"
            UPDATE system_configs AS config
            SET config_value = update_data.config_value, updated_at = NOW()
            FROM UNNEST($1::text[], $2::text[]) AS update_data(config_key, config_value)
            WHERE config.config_key = update_data.config_key
            "#,
        )
        .bind(&keys)
        .bind(&values)
        .execute(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    let base_cfg = BootstrapFileConfig::load_with_env("config.toml")
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let merged = base_cfg
        .into_dynamic()
        .sync_with_db(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    state
        .reload_config(merged)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;

    Ok(Json(
        json!({ "status": "ok", "message": "设置已保存并立即生效" }),
    ))
}

pub(super) async fn trigger_sync(State(state): State<Arc<AppState>>) -> Json<Value> {
    if !crate::sync::try_trigger_sync(&state) {
        return Json(json!({
            "status": "already_running",
            "message": "同步任务已在运行中，正在展示实时进度"
        }));
    }

    // 短暂等待后台任务写入 running 日志行，确保前端立即查询即可看到对应批次
    for _ in 0..10 {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        if state
            .sync_ctrl
            .progress
            .read()
            .await
            .as_ref()
            .and_then(|p| p.log_id)
            .is_some()
        {
            break;
        }
    }

    Json(json!({ "status": "triggered", "message": "已启动后台媒体库同步任务" }))
}

#[derive(Serialize, sqlx::FromRow)]
struct SyncLogRow {
    id: i64,
    started_at: chrono::DateTime<chrono::Utc>,
    finished_at: Option<chrono::DateTime<chrono::Utc>>,
    duration_ms: Option<i64>,
    total_lines: i32,
    added_episodes: i32,
    deleted_episodes: i32,
    new_media_items: i32,
    status: String,
    error_message: Option<String>,
    repeat_count: i32,
}

pub(super) async fn list_sync_logs(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let logs: Vec<SyncLogRow> = sqlx::query_as(
        "SELECT id, started_at, finished_at, duration_ms, total_lines, added_episodes, deleted_episodes, new_media_items, status, error_message, repeat_count FROM sync_logs ORDER BY id DESC LIMIT 30",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let metadata = state.caches.admin_stats_cache
        .try_get_with("sync_metadata_stats".to_string(), async {
            let stats: (i64, i64, i64, i64) = sqlx::query_as(
                r#"
                SELECT
                    COUNT(*),
                    COUNT(*) FILTER (WHERE m.metadata_version >= 2),
                    COUNT(*) FILTER (WHERE m.metadata_refresh_requested),
                    COUNT(*) FILTER (WHERE m.metadata_refresh_requested AND m.metadata_retry_count >= 3)
                FROM media_works m
                WHERE m.active_folder_count > 0
                "#,
            )
            .fetch_one(&state.db)
            .await?;

            Ok::<_, sqlx::Error>(json!({
                "total": stats.0,
                "enriched": stats.1,
                "queued": stats.2,
                "failed": stats.3
            }))
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let active_progress = state.sync_ctrl.progress.read().await.clone();
    Ok(Json(json!({
        "logs": logs,
        "metadata": metadata,
        "active_progress": active_progress
    })))
}

pub(super) async fn image_cache_stats(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let cfg = state.config.load();
    let (file_count, total_bytes): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0)::bigint FROM image_cache_index",
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let max_bytes = (cfg.image_max_size_mb * 1024 * 1024) as f64;
    let usage_ratio = if max_bytes > 0.0 {
        (total_bytes as f64 / max_bytes) * 100.0
    } else {
        0.0
    };

    Ok(Json(json!({
        "disk_cache_enabled": cfg.image_disk_cache_enabled,
        "file_count": file_count,
        "used_mb": total_bytes / 1024 / 1024,
        "max_mb": cfg.image_max_size_mb,
        "usage_percent": format!("{:.2}%", usage_ratio),
        "high_watermark": cfg.image_evict_high_watermark,
        "low_watermark": cfg.image_evict_low_watermark
    })))
}

pub(super) async fn trigger_cache_evict(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let freed = enforce_image_cache_quota(&state)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(json!({
        "status": "ok",
        "freed_mb": freed / 1024 / 1024
    })))
}

pub(super) async fn get_admin_overview(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let state_for_load = state.clone();
    let mut payload = state
        .caches
        .admin_stats_cache
        .try_get_with("overview".to_string(), async move {
            build_admin_overview_payload(&state_for_load)
                .await
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;

    let active_sessions = state
        .sessions
        .iter()
        .filter(|entry| entry.is_active())
        .count();
    if let Some(system) = payload.get_mut("system").and_then(Value::as_object_mut) {
        system.insert("active_sessions".to_string(), json!(active_sessions));
    }
    Ok(Json(payload))
}

async fn build_admin_overview_payload(state: &AppState) -> Result<Value, sqlx::Error> {
    let cfg = state.config.load();
    let (scraped_count, total_episodes, verified_folders_count, pending_count,
         conflict_count, failed_count, ignored_count, category_counts):
         (i64, i64, i64, i64, i64, i64, i64, sqlx::types::Json<std::collections::HashMap<String, i64>>) =
        sqlx::query_as(
            "SELECT total_works, total_files, verified_folders, pending_folders, conflict_folders,
                    failed_folders, ignored_folders, category_counts FROM stats_snapshot WHERE id = 1"
        ).fetch_one(&state.db).await?;
    let mut cat_rows: Vec<_> = category_counts.0.into_iter().collect();
    cat_rows.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let categories: Vec<Value> = cat_rows.into_iter()
        .map(|(cat, count)| json!({ "category": cat, "count": count }))
        .collect();
    let (cache_files, cache_bytes): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0)::bigint FROM image_cache_index",
    )
    .fetch_one(&state.db)
    .await?;
    let last_sync: Option<SyncLogRow> = sqlx::query_as(
        "SELECT id, started_at, finished_at, duration_ms, total_lines, added_episodes, deleted_episodes, new_media_items, status, error_message, repeat_count FROM sync_logs ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await?;
    let vlib_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM virtual_libraries WHERE is_enabled = TRUE")
            .fetch_one(&state.db)
            .await?;
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.db)
        .await?;

    Ok(json!({
        "media": {
            "total_media": scraped_count,
            "total_episodes": total_episodes,
            "scraped_count": scraped_count,
            "verified_folders_count": verified_folders_count,
            "pending_count": pending_count,
            "conflict_count": conflict_count,
            "failed_count": failed_count,
            "ignored_count": ignored_count,
            "categories": categories
        },
        "cache": {
            "file_count": cache_files,
            "used_mb": cache_bytes / 1024 / 1024,
            "max_mb": cfg.image_max_size_mb
        },
        "system": {
            "server_name": cfg.server_name,
            "server_id": cfg.server_id,
            "alist_base_url": cfg.alist_base_url,
            "auto_background_scraper": cfg.scraper_auto_background,
            "tmdb_rate_limit": cfg.tmdb_rate_limit_per_sec,
            "vlib_count": vlib_count,
            "user_count": user_count
        },
        "last_sync": last_sync
    }))
}

pub(super) async fn get_resource_metrics(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut recent: Vec<crate::monitor::ResourceSample> = {
        let guard = state.monitor.recent_samples.read().await;
        guard.iter().cloned().collect()
    };

    if recent.is_empty() {
        if let Ok(sample) = crate::monitor::collect_and_record(&state).await {
            recent.push(sample);
        }
    }

    let current = recent.last().cloned();
    let daily_stats: Vec<crate::monitor::ResourceDailyRow> = sqlx::query_as(
        r#"
        SELECT
            stat_date, sample_count,
            app_cpu_avg, app_cpu_max, app_mem_avg_mb, app_mem_max_mb,
            db_cpu_avg, db_cpu_max, db_mem_avg_mb, db_mem_max_mb,
            db_size_max_mb, db_conn_avg, db_conn_max,
            disk_used_max_gb, disk_usage_max_pct,
            peak_cpu_at, peak_cpu_scenario, peak_mem_at, peak_mem_scenario,
            updated_at
        FROM resource_daily_stats
        ORDER BY stat_date DESC
        LIMIT 30
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let uptime_sec = (chrono::Utc::now() - state.monitor.started_at)
        .num_seconds()
        .max(0);
    let live_scenario = crate::monitor::detect_current_scenario(&state);

    Ok(Json(json!({
        "started_at": state.monitor.started_at,
        "uptime_sec": uptime_sec,
        "live_scenario": live_scenario,
        "current": current,
        "recent_samples": recent,
        "daily_stats": daily_stats
    })))
}

pub(super) async fn trigger_resource_sample(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    crate::monitor::collect_and_record(&state)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    get_resource_metrics(State(state)).await
}
