use async_trait::async_trait;
use rx_admin_api::ports::system::{AdminSystemPort, RevealConfig, UpdateConfigs};
use rx_admin_api::{AdminError, AdminErrorKind};
mod resources;

pub(super) use resources::Sample;

use super::{
    bad_request, begin_write, decode_json, decode_rows, internal, ok, AdminAdapter, AdminResult,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[async_trait]
impl AdminSystemPort for AdminAdapter {
    async fn check_health(&self) -> AdminResult<()> {
        sqlx::query("SELECT 1")
            .execute(self.repos.db.read_pool())
            .await
            .map_err(super::internal)?;
        Ok(())
    }

    async fn overview(&self) -> AdminResult<Value> {
        let pool = self.repos.db.read_pool();
        let raw: String = sqlx::query_scalar(
        "WITH works AS (
           SELECT w.category, count(*) AS count FROM media_works w
           WHERE w.active_folder_count > 0 AND w.category <> '网盘目录'
           GROUP BY w.category
         ), folders AS (
           SELECT count(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'verified') AS verified,
             count(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'local_verified') AS local_verified,
             count(*) FILTER (WHERE NOT is_ignored AND scrape_state IN ('pending', 'pending_classify')) AS pending,
             count(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'conflict') AS conflict,
             count(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'failed') AS failed,
             count(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'no_match') AS no_match,
             count(*) FILTER (WHERE is_ignored) AS ignored,
             coalesce(sum(file_count) FILTER (WHERE NOT is_ignored), 0) AS total_files FROM sync_folders
         ), totals AS (SELECT coalesce(sum(count), 0) AS works FROM works)
         SELECT json_object('total_media', works, 'total_episodes', total_files,
         'scraped_count', works, 'verified_folders_count', verified + local_verified,
         'local_verified_count', local_verified, 'pending_count', pending,
         'conflict_count', conflict, 'failed_count', failed, 'no_match_count', no_match,
         'ignored_count', ignored, 'categories', json((SELECT json_group_array(json_object('category', category, 'count', count))
            FROM (SELECT category, count FROM works ORDER BY count DESC, category))))
         FROM totals CROSS JOIN folders",
    ).fetch_one(pool).await.map_err(internal)?;
        let media = decode_json(&raw)?;
        let last: Option<String> = sqlx::query_scalar(&format!(
            "SELECT {SYNC_LOG} FROM sync_logs ORDER BY id DESC LIMIT 1"
        ))
        .fetch_optional(pool)
        .await
        .map_err(internal)?;
        let (users, libraries, folders): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users), (SELECT count(*) FROM virtual_libraries WHERE is_enabled),
         (SELECT count(*) FROM sync_folders)",
    ).fetch_one(pool).await.map_err(internal)?;
        let active_sessions = resources::connected_users(self).await?;
        let cache = self.cache_stats().await?;
        let cfg = &self.config;
        Ok(json!({
            "total_works": media["total_media"], "total_files": media["total_episodes"], "total_folders": folders,
            "media": media, "cache": cache, "last_sync": last.as_deref().map(decode_json).transpose()?,
            "system": {
                "server_name": cfg.server.server_name, "server_id": cfg.server.server_id,
                "alist_base_url": cfg.alist.base_url, "auto_background_scraper": cfg.scraper.auto_background,
                "tmdb_rate_limit": cfg.tmdb.rate_limit_per_sec, "vlib_count": libraries,
                "user_count": users, "active_sessions": active_sessions,
            }
        }))
    }

    async fn resources(&self) -> AdminResult<Value> {
        resources::metrics(self).await
    }

    async fn sample_resources(&self) -> AdminResult<Value> {
        resources::sample(self).await
    }

    async fn cache_stats(&self) -> AdminResult<Value> {
        let (count, bytes): (i64, i64) =
            sqlx::query_as("SELECT count(*), coalesce(sum(size_bytes), 0) FROM image_cache_index")
                .fetch_one(self.repos.db.read_pool())
                .await
                .map_err(internal)?;
        let cfg = &self.config.image_cache;
        let usage = if cfg.max_size_mb == 0 {
            0.0
        } else {
            100.0 * bytes as f64 / (MIB as f64 * cfg.max_size_mb as f64)
        };
        Ok(json!({
            "disk_cache_enabled": cfg.disk_cache_enabled, "file_count": count, "used_mb": bytes / MIB,
            "max_mb": cfg.max_size_mb, "usage_percent": format!("{usage:.2}%"),
            "high_watermark": cfg.evict_high_watermark, "low_watermark": cfg.evict_low_watermark,
        }))
    }

    async fn evict_cache(&self) -> AdminResult<Value> {
        let cfg = &self.config.image_cache;
        let mut tx = begin_write(self).await?;
        let mut bytes: i64 =
            sqlx::query_scalar("SELECT coalesce(sum(size_bytes), 0) FROM image_cache_index")
                .fetch_one(&mut *tx)
                .await
                .map_err(internal)?;
        let before = bytes;
        let max = cfg.max_size_mb.saturating_mul(MIB as u64) as f64;
        if bytes as f64 > max * cfg.evict_high_watermark {
            let target = (max * cfg.evict_low_watermark) as i64;
            while bytes > target {
                let row: Option<(String, String, i64)> = sqlx::query_as(
                "SELECT cache_key, local_rel_path, size_bytes FROM image_cache_index ORDER BY last_accessed_at, cache_key LIMIT 1",
            ).fetch_optional(&mut *tx).await.map_err(internal)?;
                let Some((key, rel_path, size)) = row else { break };
                let path = std::path::Path::new(&rel_path);
                if !path.as_os_str().is_empty()
                    && path
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
                {
                    match tokio::fs::remove_file(cfg.cache_dir.join(path)).await {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            tx.commit().await.map_err(internal)?;
                            return Err(internal(error));
                        }
                    }
                }
                sqlx::query("DELETE FROM image_cache_index WHERE cache_key = ?")
                    .bind(key)
                    .execute(&mut *tx)
                    .await
                    .map_err(internal)?;
                bytes -= size;
            }
        }
        tx.commit().await.map_err(internal)?;
        Ok(json!({"status": "ok", "freed_mb": (before - bytes) / MIB}))
    }

    async fn sync_logs(&self) -> AdminResult<Value> {
        let pool = self.repos.db.read_pool();
        let logs = sqlx::query_scalar(&format!(
            "SELECT {SYNC_LOG} FROM sync_logs ORDER BY id DESC LIMIT 30"
        ))
        .fetch_all(pool)
        .await
        .map_err(internal)?;
        let metadata: String = sqlx::query_scalar(
        "SELECT json_object('total', count(*), 'enriched', count(*) FILTER (WHERE metadata_version >= 2),
         'queued', count(*) FILTER (WHERE metadata_refresh_requested),
         'failed', count(*) FILTER (WHERE metadata_retry_count >= 3))
         FROM media_works WHERE tmdb_id IS NOT NULL",
    ).fetch_one(pool).await.map_err(internal)?;
        Ok(
            json!({"logs": decode_rows(logs)?, "metadata": decode_json(&metadata)?, "active_progress": null}),
        )
    }

    async fn trigger_sync(&self) -> AdminResult<Value> {
        self.sync
            .trigger()
            .map_err(|error| AdminError(AdminErrorKind::Conflict, error.to_string()))?;
        Ok(json!({"status": "triggered", "message": "已启动后台同步任务"}))
    }

    async fn reparse(&self) -> AdminResult<Value> {
        let mut tx = begin_write(self).await?;
        let running: bool = sqlx::query_scalar(
        "SELECT coalesce((SELECT status = 'running' FROM sync_logs ORDER BY id DESC LIMIT 1), 0)",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
        if running {
            return Err(AdminError(
                AdminErrorKind::Conflict,
                "同步正在运行，请稍后重试".into(),
            ));
        }
        sqlx::query("UPDATE sync_folders SET content_hash = 0 WHERE source_provider = 'xiaoya_strm' AND NOT is_locked")
        .execute(&mut *tx).await.map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        self.trigger_sync().await
    }

    async fn configs(&self) -> AdminResult<Value> {
        let mut configs = bootstrap_configs(self)?;
        let rows: Vec<ConfigEntry> = sqlx::query_as(
            "SELECT config_key, config_value, value_type, description FROM system_configs
         WHERE config_key NOT LIKE 'base_lib_cover:%'",
        )
        .fetch_all(self.repos.db.read_pool())
        .await
        .map_err(internal)?;
        configs.extend(
            rows.into_iter()
                .map(|entry| (entry.config_key.clone(), entry)),
        );
        let configs: Vec<_> = configs
            .into_values()
            .map(|mut entry| {
                if entry.value_type == "secret" && !entry.config_value.is_empty() {
                    entry.config_value = "********".into();
                }
                entry
            })
            .collect();
        Ok(json!({"configs": configs}))
    }

    async fn update_configs(&self, body: UpdateConfigs) -> AdminResult<Value> {
        let known = bootstrap_configs(self)?;
        let mut tx = begin_write(self).await?;
        for (key, value) in &body.updates {
            let kind = known
                .get(key)
                .map_or("string", |entry| entry.value_type.as_str());
            if value == "********" {
                continue;
            }
            if key.trim().is_empty()
                || (kind == "bool" && value.parse::<bool>().is_err())
                || (kind == "number" && !value.parse::<f64>().is_ok_and(f64::is_finite))
            {
                return Err(bad_request(format!("配置项 {key} 的值无效")));
            }
            sqlx::query(
                "INSERT INTO system_configs (config_key, config_value, value_type) VALUES (?, ?, ?)
             ON CONFLICT(config_key) DO UPDATE SET config_value = excluded.config_value,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            )
            .bind(key)
            .bind(value)
            .bind(kind)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        }
        tx.commit().await.map_err(internal)?;
        Ok(ok())
    }

    async fn reveal_config(&self, body: RevealConfig) -> AdminResult<Value> {
        let stored: Option<String> =
            sqlx::query_scalar("SELECT config_value FROM system_configs WHERE config_key = ?")
                .bind(&body.config_key)
                .fetch_optional(self.repos.db.read_pool())
                .await
                .map_err(internal)?;
        let value = match stored {
            Some(value) => value,
            None => {
                bootstrap_configs(self)?
                    .remove(&body.config_key)
                    .ok_or_else(|| bad_request("配置项不存在"))?
                    .config_value
            }
        };
        Ok(json!({"config_key": body.config_key, "config_value": value}))
    }
}

const MIB: i64 = 1024 * 1024;
const SYNC_LOG: &str = "json_object('id', id, 'started_at', started_at, 'finished_at', finished_at,
    'duration_ms', duration_ms, 'total_lines', total_lines, 'added_episodes', added_episodes,
    'deleted_episodes', deleted_episodes, 'new_media_items', new_media_items,
    'repeat_count', repeat_count, 'status', status, 'error_message', error_message)";

#[derive(serde::Serialize, sqlx::FromRow)]
struct ConfigEntry {
    config_key: String,
    config_value: String,
    value_type: String,
    description: Option<String>,
}

fn bootstrap_configs(state: &AdminAdapter) -> AdminResult<BTreeMap<String, ConfigEntry>> {
    let mut entries = BTreeMap::new();
    let file = serde_json::to_value(state.config.as_ref()).map_err(internal)?;
    for section in ["server", "sync", "image_cache", "alist", "tmdb", "scraper"] {
        if let Some(fields) = file[section].as_object() {
            for (name, value) in fields {
                let key = format!("{section}.{name}");
                let kind = match name.as_str() {
                    "password" | "otp_secret" | "api_key" | "llm_api_key" | "douban_cookie"
                    | "proxy_url" => "secret",
                    _ if value.is_boolean() => "bool",
                    _ if value.is_number() => "number",
                    _ => "string",
                };
                entries.insert(
                    key.clone(),
                    ConfigEntry {
                        config_key: key,
                        config_value: value
                            .as_str()
                            .map_or_else(|| value.to_string(), str::to_owned),
                        value_type: kind.into(),
                        description: None,
                    },
                );
            }
        }
    }
    Ok(entries)
}
