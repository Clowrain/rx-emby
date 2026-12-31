use super::{
    begin_write, decode_rows, internal,
    media::{scrape_unavailable, Ignore},
    read_page, staging, unavailable, AdminResult, AdminState,
};
use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::QueryBuilder;

pub(super) fn router() -> Router<AdminState> {
    Router::new()
        .route("/funnel/status", get(status))
        .route("/catalog/sync", post(catalog_sync))
        .route("/llm/models", get(llm_unavailable))
        .route("/llm/dry-run", post(llm_unavailable))
        .route("/llm/run-batch", post(llm_unavailable))
        .route("/browse-nodes", get(browse))
        .route("/browse-nodes/:id/promote", post(scrape_unavailable))
        .route(
            "/browse-nodes/:id/promote-local",
            post(staging::promote_browse_local),
        )
        .route("/browse-nodes/:id/ignore", post(ignore))
        .route("/browse-nodes/archive-no-match", post(archive))
        .route("/scraper/search", get(scrape_unavailable))
}

async fn status(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let pool = state.repos.db.read_pool();
    let mut conn = pool.acquire().await.map_err(internal)?;
    let attached: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pragma_database_list WHERE name = 'catalog')",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(internal)?;
    let sources: Vec<(String, i64)> = if attached {
        sqlx::query_as("SELECT source, count(*) FROM catalog.catalog_titles GROUP BY source ORDER BY count(*) DESC")
            .fetch_all(&mut *conn).await.map_err(internal)?
    } else {
        vec![]
    };
    let total: i64 = sources.iter().map(|(_, count)| count).sum();
    let sources: Vec<_> = sources
        .into_iter()
        .map(|(source, count)| json!({"source": source, "count": count}))
        .collect();
    let tiers = sqlx::query_scalar(
        "SELECT json_object('match_tier', match_tier, 'scrape_state', scrape_state,
         'folders', count(*), 'files', sum(file_count)) FROM sync_folders WHERE NOT is_ignored
         GROUP BY match_tier, scrape_state ORDER BY match_tier, scrape_state",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(internal)?;
    let (nodes, leaf, files): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE node_kind = 1), coalesce(sum(file_count), 0) FROM browse_nodes",
    ).fetch_one(&mut *conn).await.map_err(internal)?;
    let cache: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recognition_cache WHERE cache_kind = 'llm_parse'")
            .fetch_one(&mut *conn)
            .await
            .map_err(internal)?;
    let cfg = &state.config.scraper;
    Ok(Json(json!({
        "catalog": {"enabled": attached && cfg.enable_catalog_reverse_match, "auto_sync": false,
            "download_url": cfg.catalog_download_url, "total": total, "by_source": sources,
            "sync": {"running": false}},
        "llm": {"enabled": false, "api_base_url": cfg.llm_api_base_url, "model": cfg.llm_model,
            "reasoning_effort": cfg.llm_reasoning_effort, "batch_size": cfg.llm_batch_size,
            "min_interval_sec": cfg.llm_min_interval_sec, "daily_limit": cfg.llm_daily_limit, "cache_count": cache},
        "browse": {"policy": cfg.no_match_policy, "total_nodes": nodes, "leaf_folders": leaf, "total_files": files},
        "tiers": decode_rows(tiers)?,
    })))
}

#[derive(Deserialize)]
struct BrowseQuery {
    parent_id: Option<i64>,
    q: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn browse(
    State(state): State<AdminState>,
    Query(query): Query<BrowseQuery>,
) -> AdminResult<Json<Value>> {
    let parent = query.parent_id.unwrap_or_default();
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let offset = query.offset.unwrap_or_default().max(0);
    let mut sql = QueryBuilder::new(
        "WITH page AS (SELECT json_object('node_id', CAST(b.node_id AS TEXT), 'parent_id', CAST(b.parent_id AS TEXT),
         'node_kind', b.node_kind, 'name', b.name, 'full_path', b.full_path, 'folder_id', b.folder_id,
         'work_id', b.work_id, 'child_dir_count', (SELECT count(*) FROM browse_nodes c WHERE c.parent_id = b.node_id),
         'file_count', b.file_count, 'category', f.category, 'inferred_media_type', f.inferred_media_type,
         'clean_title', f.clean_title, 'year', f.year, 'scrape_state', f.scrape_state) AS item,
         count(*) OVER () AS total, row_number() OVER (ORDER BY b.node_kind, b.name, b.node_id) AS position
         FROM browse_nodes b LEFT JOIN sync_folders f ON f.id = b.folder_id WHERE ",
    );
    if let Some(keyword) = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|keyword| !keyword.is_empty())
    {
        sql.push("b.node_kind = 1 AND instr(lower(b.full_path), lower(")
            .push_bind(keyword)
            .push(")) > 0");
    } else {
        sql.push("b.parent_id = ").push_bind(parent);
    }
    let (items, total) = read_page(&state, sql, limit, offset).await?;
    let breadcrumbs = sqlx::query_scalar(
        "WITH RECURSIVE crumbs(node_id, parent_id, name, depth) AS (
           SELECT node_id, parent_id, name, 0 FROM browse_nodes WHERE node_id = ?
           UNION ALL SELECT b.node_id, b.parent_id, b.name, c.depth + 1 FROM browse_nodes b
           JOIN crumbs c ON b.node_id = c.parent_id WHERE c.parent_id <> 0 AND c.depth < 16
         ) SELECT json_object('node_id', CAST(node_id AS TEXT), 'name', name) FROM crumbs ORDER BY depth DESC",
    ).bind(parent).fetch_all(state.repos.db.read_pool()).await.map_err(internal)?;
    Ok(Json(
        json!({"parent_id": parent.to_string(), "total": total, "offset": offset,
        "limit": limit, "breadcrumbs": decode_rows(breadcrumbs)?, "items": items}),
    ))
}

async fn ignore(state: State<AdminState>, path: Path<i64>) -> AdminResult<Json<Value>> {
    staging::ignore(state, path, Json(Ignore { ignore: true })).await
}

#[derive(Deserialize)]
struct Archive {
    limit: Option<i64>,
}

async fn archive(
    State(state): State<AdminState>,
    Json(body): Json<Archive>,
) -> AdminResult<Json<Value>> {
    let mut tx = begin_write(&state).await?;
    let folders: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT f.id, f.root_dir, count(s.id) FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id
         WHERE f.scrape_state = 'no_match' AND NOT f.is_ignored AND NOT f.is_locked AND f.work_id IS NULL
         GROUP BY f.id ORDER BY count(s.id) DESC, f.id DESC LIMIT ?",
    )
    .bind(body.limit.unwrap_or(300).clamp(1, 500))
    .fetch_all(&mut *tx)
    .await
    .map_err(internal)?;
    for (id, root, count) in &folders {
        crate::sync_runner::browse::upsert_path(&mut tx, *id, root, None, *count)
            .await
            .map_err(internal)?;
        sqlx::query(
            "UPDATE sync_folders SET match_tier = 4, scrape_state = 'archived' WHERE id = ?",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    state
        .emby
        .session_hub
        .broadcast(None, "LibraryChanged", json!({}));
    Ok(Json(
        json!({"status": "ok", "requested": folders.len(), "converted": folders.len()}),
    ))
}

async fn catalog_sync() -> AdminResult<Json<Value>> {
    Err(unavailable(
        "离线词典以只读方式挂载，当前版本尚未接入在线更新",
    ))
}

async fn llm_unavailable() -> AdminResult<Json<Value>> {
    Err(unavailable("当前版本尚未接入 LLM 刮削服务"))
}
