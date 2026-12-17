use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Serialize, sqlx::FromRow)]
struct CatalogSourceStat {
    source: String,
    count: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct TierStatRow {
    match_tier: i16,
    scrape_state: String,
    folders: i64,
    files: i64,
}

pub(super) async fn get_funnel_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let cfg = state.config.load();

    let catalog_sources: Vec<CatalogSourceStat> = sqlx::query_as(
        "SELECT source, COUNT(*)::bigint AS count FROM catalog_titles GROUP BY source ORDER BY count DESC",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let catalog_total: i64 = catalog_sources.iter().map(|s| s.count).sum();

    let llm_cache_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM recognition_cache WHERE cache_kind = 'llm_parse'",
    )
    .fetch_one(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let (browse_total_nodes, browse_leaf_folders, browse_total_files): (i64, i64, i64) =
        sqlx::query_as(
            r#"
            SELECT
                COUNT(*)::bigint,
                COUNT(*) FILTER (WHERE node_kind = 1)::bigint,
                COALESCE(SUM(file_count) FILTER (WHERE node_kind = 1), 0)::bigint
            FROM browse_nodes
            "#,
        )
        .fetch_one(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let tiers: Vec<TierStatRow> = sqlx::query_as(
        r#"
        SELECT match_tier, scrape_state, COUNT(*)::bigint AS folders, COALESCE(SUM(file_count), 0)::bigint AS files
        FROM sync_folders
        WHERE NOT is_ignored
        GROUP BY match_tier, scrape_state
        ORDER BY match_tier ASC, folders DESC
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(json!({
        "catalog": {
            "enabled": cfg.scraper_enable_catalog_reverse_match,
            "auto_sync": cfg.scraper_catalog_auto_sync,
            "download_url": cfg.scraper_catalog_download_url,
            "total": catalog_total,
            "by_source": catalog_sources,
            "sync": state.scraper.runtime.catalog_sync.snapshot(),
        },
        "llm": {
            "enabled": cfg.scraper_llm_enabled,
            "api_base_url": cfg.scraper_llm_api_base_url,
            "model": cfg.scraper_llm_model,
            "reasoning_effort": cfg.scraper_llm_reasoning_effort,
            "batch_size": cfg.scraper_llm_batch_size,
            "min_interval_sec": cfg.scraper_llm_min_interval_sec,
            "daily_limit": cfg.scraper_llm_daily_limit,
            "cache_count": llm_cache_count,
            "throttle": state.scraper.runtime.llm_throttle.status_json(cfg.scraper_llm_daily_limit),
        },
        "browse": {
            "policy": cfg.scraper_no_match_policy,
            "total_nodes": browse_total_nodes,
            "leaf_folders": browse_leaf_folders,
            "total_files": browse_total_files,
        },
        "tiers": tiers,
    })))
}

pub(super) async fn list_llm_models(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let models = crate::scraper::llm::fetch_llm_models(&state)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Json(json!({ "models": models })))
}

#[derive(Deserialize, Default)]
pub(super) struct LlmDryRunReq {
    limit: Option<usize>,
}

pub(super) async fn dry_run_llm(
    State(state): State<Arc<AppState>>,
    body: Option<Json<LlmDryRunReq>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let limit = body.and_then(|b| b.0.limit).unwrap_or(10);
    let report = crate::scraper::llm::dry_run_llm_sample(&state, limit)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Json(serde_json::to_value(report).unwrap_or_else(|_| json!({}))))
}

pub(super) async fn run_llm_batch(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let report = crate::scraper::llm::run_llm_batch_once(&state, false)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Json(serde_json::to_value(report).unwrap_or_else(|_| json!({}))))
}

#[derive(Deserialize, Default)]
pub(super) struct TriggerCatalogSyncReq {
    force: Option<bool>,
}

/// 异步触发预构建精简词典包下载与流式导入，避免长连接超时。
pub(super) async fn trigger_catalog_sync(
    State(state): State<Arc<AppState>>,
    body: Option<Json<TriggerCatalogSyncReq>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let force = body.and_then(|b| b.0.force).unwrap_or(false);
    if state.scraper.runtime.catalog_sync.is_running() {
        return Ok(Json(json!({
            "status": "already_running",
            "message": "离线词典同步任务正在运行中",
            "sync": state.scraper.runtime.catalog_sync.snapshot(),
        })));
    }
    let state_clone = state.clone();
    tokio::spawn(async move {
        if let Err(err) = crate::scraper::catalog_matcher::sync_catalog_from_url(&state_clone, force).await {
            tracing::warn!("手动触发离线词典同步失败: {err:#}");
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    Ok(Json(json!({
        "status": "started",
        "message": "已启动预构建离线词典下载与流式导入任务",
        "sync": state.scraper.runtime.catalog_sync.snapshot(),
    })))
}

fn serialize_i64_str<S: serde::Serializer>(val: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&val.to_string())
}

#[derive(Deserialize)]
pub(super) struct BrowseNodesQuery {
    parent_id: Option<String>,
    q: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct AdminBrowseNodeItem {
    #[serde(serialize_with = "serialize_i64_str")]
    node_id: i64,
    #[serde(serialize_with = "serialize_i64_str")]
    parent_id: i64,
    node_kind: i16,
    name: String,
    full_path: String,
    folder_id: Option<i64>,
    work_id: Option<i64>,
    child_dir_count: i32,
    file_count: i32,
    category: Option<String>,
    inferred_media_type: Option<String>,
    clean_title: Option<String>,
    year: Option<i32>,
    scrape_state: Option<String>,
}

#[derive(Serialize)]
struct BrowseBreadcrumb {
    #[serde(serialize_with = "serialize_i64_str")]
    node_id: i64,
    name: String,
}

fn parse_parent_id(raw: Option<&str>) -> Result<i64, (StatusCode, String)> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => v
            .parse::<i64>()
            .map_err(|_| (StatusCode::BAD_REQUEST, "parent_id 格式无效".to_string())),
        None => Ok(0),
    }
}

pub(super) async fn list_browse_nodes(
    State(state): State<Arc<AppState>>,
    Query(q): Query<BrowseNodesQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let parent_id = parse_parent_id(q.parent_id.as_deref())?;
    let offset = q.offset.unwrap_or(0).max(0);
    let limit = q.limit.unwrap_or(100).clamp(1, 200);
    let keyword = q
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (total, items): (i64, Vec<AdminBrowseNodeItem>) = if let Some(kw) = keyword {
        let pattern = format!("%{kw}%");
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM browse_nodes WHERE node_kind = 1 AND full_path ILIKE $1",
        )
        .bind(&pattern)
        .fetch_one(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let items: Vec<AdminBrowseNodeItem> = sqlx::query_as(
            r#"
            SELECT
                b.node_id, b.parent_id, b.node_kind, b.name, b.full_path,
                b.folder_id, b.work_id, b.child_dir_count, b.file_count,
                f.category, f.inferred_media_type, f.clean_title, f.year::int AS year, f.scrape_state
            FROM browse_nodes b
            LEFT JOIN sync_folders f ON f.id = b.folder_id
            WHERE b.node_kind = 1 AND b.full_path ILIKE $1
            ORDER BY b.file_count DESC, b.name ASC
            LIMIT $2 OFFSET $3
            "#,
        )
        .bind(&pattern)
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        (total, items)
    } else {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM browse_nodes WHERE parent_id = $1")
            .bind(parent_id)
            .fetch_one(&state.db)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let items: Vec<AdminBrowseNodeItem> = sqlx::query_as(
            r#"
            SELECT
                b.node_id, b.parent_id, b.node_kind, b.name, b.full_path,
                b.folder_id, b.work_id, b.child_dir_count, b.file_count,
                f.category, f.inferred_media_type, f.clean_title, f.year::int AS year, f.scrape_state
            FROM browse_nodes b
            LEFT JOIN sync_folders f ON f.id = b.folder_id
            WHERE b.parent_id = $1
            ORDER BY b.node_kind ASC, b.name ASC
            LIMIT $2 OFFSET $3
            "#,
        )
        .bind(parent_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        (total, items)
    };

    // 构建面包屑（最多 16 层按主键回溯，< 1ms）
    let mut breadcrumbs = Vec::new();
    let mut cur = parent_id;
    let mut hops = 0;
    while cur != 0 && hops < 16 {
        hops += 1;
        let row: Option<(i64, String)> =
            sqlx::query_as("SELECT parent_id, name FROM browse_nodes WHERE node_id = $1")
                .bind(cur)
                .fetch_optional(&state.db)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let Some((pid, name)) = row else {
            break;
        };
        breadcrumbs.push(BrowseBreadcrumb { node_id: cur, name });
        cur = pid;
    }
    breadcrumbs.reverse();

    Ok(Json(json!({
        "parent_id": parent_id.to_string(),
        "total": total,
        "offset": offset,
        "limit": limit,
        "breadcrumbs": breadcrumbs,
        "items": items,
    })))
}

#[derive(Deserialize)]
pub(super) struct PromoteBrowseFolderReq {
    source: Option<String>,
    external_id: Option<String>,
    tmdb_id: Option<i32>,
    media_type: Option<String>,
    remember_rule: Option<bool>,
}

/// 一键将 Tier 4「网盘目录」叶子目录转正入 TMDB/外部海报墙，自动裁剪 browse_nodes 并记忆绑定规则。
pub(super) async fn promote_browse_folder(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
    Json(payload): Json<PromoteBrowseFolderReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let source = payload.source.as_deref().unwrap_or("tmdb");
    let ext_id = if let Some(ref raw) = payload.external_id {
        raw.clone()
    } else if let Some(tid) = payload.tmdb_id {
        tid.to_string()
    } else {
        return Err((StatusCode::BAD_REQUEST, "请提供 tmdb_id 或 external_id".into()));
    };

    let work_id = crate::scraper::resolver::promote_browse_folder_to_external(
        &state,
        folder_id,
        source,
        &ext_id,
        payload.media_type.as_deref(),
        payload.remember_rule.unwrap_or(true),
    )
    .await
    .map_err(|e| {
        let msg = format!("{e:#}");
        if msg.contains("网盘目录叶节点不存在") {
            (StatusCode::NOT_FOUND, msg)
        } else {
            (StatusCode::BAD_REQUEST, msg)
        }
    })?;

    // 清理被替换掉的孤儿 local 作品
    let _ = crate::scraper::resolver::cleanup_orphan_media_works(&state.db).await;

    Ok(Json(json!({
        "status": "ok",
        "folder_id": folder_id,
        "work_id": work_id,
        "message": "已转正进入海报墙并从网盘目录树移除",
    })))
}

#[derive(Deserialize, Default)]
pub(super) struct PromoteBrowseLocalReq {
    title: Option<String>,
    category: Option<String>,
    media_type: Option<String>,
    year: Option<i32>,
}

/// 将无 TMDB 条目的 Tier 4「网盘目录」叶子转正为正式海报墙的本地作品（可指定片名与分类），锁定防覆盖并移出网盘目录树。
pub(super) async fn promote_browse_folder_local(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
    body: Option<Json<PromoteBrowseLocalReq>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let req = body.map(|b| b.0).unwrap_or_default();
    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let row: Option<(i64, String, String, String, Option<i32>)> = sqlx::query_as(
        "SELECT f.work_id, f.inferred_media_type, f.category, f.clean_title, f.year::int
         FROM sync_folders f JOIN media_works w ON w.id = f.work_id
         JOIN browse_nodes b ON b.folder_id = f.id AND b.work_id = w.id AND b.node_kind = 1
         WHERE f.id = $1 AND f.match_tier = 4 AND w.metadata_source = 'local' AND w.category = $2
         FOR UPDATE OF f, w",
    )
    .bind(folder_id)
    .bind(crate::scraper::browse_tree::BROWSE_CATEGORY)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let Some((work_id, inferred_type, folder_cat, clean_title, folder_year)) = row else {
        return Err((StatusCode::NOT_FOUND, "网盘目录叶节点不存在".into()));
    };

    crate::scraper::resolver::ensure_quick_publish_allowed(&mut tx, folder_id)
        .await.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;

    let target_cat = req
        .category
        .as_deref()
        .map(str::trim)
        .filter(|c| matches!(*c, "电影" | "电视剧" | "动漫" | "纪录片" | "综艺"))
        .unwrap_or_else(|| {
            if matches!(
                folder_cat.as_str(),
                "电影" | "电视剧" | "动漫" | "纪录片" | "综艺"
            ) {
                folder_cat.as_str()
            } else {
                "电影"
            }
        });
    let target_type = req
        .media_type
        .as_deref()
        .map(str::trim)
        .filter(|t| matches!(*t, "movie" | "tv"))
        .unwrap_or(inferred_type.as_str());
    let target_title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(clean_title.as_str());
    let target_year = req.year.or(folder_year);

    sqlx::query(
        "UPDATE media_works SET category = $1, title = LEFT($2, 255), media_type = $3, year = $4, is_locked = TRUE, updated_at = NOW() WHERE id = $5",
    )
    .bind(target_cat)
    .bind(target_title)
    .bind(target_type)
    .bind(target_year)
    .bind(work_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    sqlx::query(
        "UPDATE sync_folders SET scrape_state = 'local_verified', match_tier = 0, is_locked = TRUE, updated_at = NOW() WHERE id = $1",
    )
    .bind(folder_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    crate::scraper::browse_tree::remove_browse_leaf(&mut tx, folder_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    state.caches.browse_node_cache.invalidate_all();
    state.caches.metadata_tag_map_cache.invalidate_all();
    crate::scraper::invalidate_admin_stats(&state);

    Ok(Json(json!({
        "status": "ok",
        "folder_id": folder_id,
        "work_id": work_id,
        "category": target_cat,
        "message": format!("已转正为「{target_cat}」海报墙本地作品并移出网盘目录树"),
    })))
}

pub(super) async fn ignore_browse_folder(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let prev_work: Option<i64> = sqlx::query_scalar(
        "SELECT f.work_id
         FROM sync_folders f
         JOIN media_works w ON w.id = f.work_id
         JOIN browse_nodes b ON b.folder_id = f.id AND b.work_id = w.id AND b.node_kind = 1
         WHERE f.id = $1 AND f.match_tier = 4 AND w.metadata_source = 'local' AND w.category = $2
         FOR UPDATE OF f, w",
    )
    .bind(folder_id)
    .bind(crate::scraper::browse_tree::BROWSE_CATEGORY)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let Some(prev_work) = prev_work else {
        tx.rollback().await.ok();
        return Err((StatusCode::NOT_FOUND, "网盘目录叶节点不存在".into()));
    };
    sqlx::query(
        "UPDATE sync_folders
         SET is_ignored = TRUE,
             work_id = NULL,
             scrape_state = 'pending',
             match_tier = 0,
             is_locked = FALSE,
             conflict_reason = NULL,
             conflict_kind = 0,
             retry_count = 0,
             next_retry_at = NULL,
             updated_at = NOW()
         WHERE id = $1",
    )
    .bind(folder_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    crate::scraper::browse_tree::remove_browse_leaf(&mut tx, folder_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    crate::sync::batch_db::refresh_work_counts(&mut tx, &[prev_work])
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    state.caches.browse_node_cache.invalidate_all();
    crate::scraper::invalidate_admin_stats(&state);
    Ok(Json(json!({ "status": "ok", "folder_id": folder_id })))
}

#[derive(Deserialize, Default)]
pub(super) struct ArchiveNoMatchReq {
    limit: Option<i64>,
}

/// 一键将当前未命中的 `no_match` 目录批量归入 Tier 4「网盘目录」树（单批最多 500，避免阻塞 NAS）。
pub(super) async fn archive_no_match_to_browse(
    State(state): State<Arc<AppState>>,
    body: Option<Json<ArchiveNoMatchReq>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let limit = body.and_then(|b| b.0.limit).unwrap_or(300).clamp(1, 500);
    let ids: Vec<i64> = sqlx::query_scalar(
        r#"
        SELECT id FROM sync_folders
        WHERE scrape_state = 'no_match'
          AND NOT is_ignored
          AND NOT is_locked
          AND work_id IS NULL
        ORDER BY file_count DESC, id DESC
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut converted = 0usize;
    for fid in &ids {
        if crate::scraper::resolver::convert_browse_folder(&state, *fid)
            .await
            .is_ok()
        {
            converted += 1;
        }
    }
    Ok(Json(json!({
        "status": "ok",
        "requested": ids.len(),
        "converted": converted,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browse_node_ids_serialize_as_exact_strings_and_parse_64bit_parent_id() {
        let item = AdminBrowseNodeItem {
            node_id: 4_461_650_523_909_888_424,
            parent_id: -5_871_211_702_093_112_333,
            node_kind: 0,
            name: "动漫".into(),
            full_path: "动漫/".into(),
            folder_id: None,
            work_id: None,
            child_dir_count: 2,
            file_count: 12447,
            category: None,
            inferred_media_type: None,
            clean_title: None,
            year: None,
            scrape_state: None,
        };
        let v = serde_json::to_value(&item).unwrap();
        assert_eq!(v["node_id"], "4461650523909888424");
        assert_eq!(v["parent_id"], "-5871211702093112333");

        let bc = BrowseBreadcrumb {
            node_id: 4_461_650_523_909_888_424,
            name: "动漫".into(),
        };
        assert_eq!(serde_json::to_value(&bc).unwrap()["node_id"], "4461650523909888424");

        assert_eq!(parse_parent_id(None).unwrap(), 0);
        assert_eq!(parse_parent_id(Some("4461650523909888424")).unwrap(), 4_461_650_523_909_888_424);
        assert_eq!(parse_parent_id(Some("-5871211702093112333")).unwrap(), -5_871_211_702_093_112_333);
        assert!(parse_parent_id(Some("bad")).is_err());
    }
}
