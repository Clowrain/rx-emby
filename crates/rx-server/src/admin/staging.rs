mod promotion;

use super::{
    begin_write, decode_rows, internal,
    media::{refresh_counts, scrape_unavailable, set_folder_visibility, Ignore},
    missing_record, ok, read_page, unavailable, AdminResult, AdminState,
};
use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{types::Json as DbJson, QueryBuilder};

pub(super) use promotion::promote_browse_local;

pub(super) fn router() -> Router<AdminState> {
    Router::new()
        .route("/staging/folders", get(list))
        .route("/staging/folders/:id/files", get(files))
        .route("/staging/folders/:id/scrape", post(scrape_unavailable))
        .route("/staging/folders/:id/promote", post(promotion::promote))
        .route("/staging/folders/:id/ignore", post(ignore))
        .route("/staging/folders/:id/pause", post(pause))
        .route("/staging/retry_failed", post(retry_failed))
        .route("/staging/pause_batch", post(pause_batch))
        .route("/staging/scrape_batch", post(scrape_unavailable))
        .route("/scrape/status", get(scrape_status))
        .route("/scrape/pause", post(scrape_unavailable))
        .route("/scrape/resume", post(scrape_unavailable))
        .route("/scrape/cancel", post(scrape_unavailable))
        .route("/folders/:id/split", post(promotion::split))
        .route("/folders/:id/bind_external", post(scrape_unavailable))
        .route("/folders/:id/convert_local", post(promotion::convert))
        .route(
            "/folders/batch_convert_local",
            post(promotion::convert_batch),
        )
}

#[derive(Deserialize)]
struct StagingQuery {
    scrape_state: Option<String>,
    is_ignored: Option<bool>,
    category: Option<String>,
    keyword: Option<String>,
    reason_kind: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn list(
    State(state): State<AdminState>,
    Query(query): Query<StagingQuery>,
) -> AdminResult<Json<Value>> {
    let ignored = query.is_ignored.unwrap_or(false);
    let mut sql = QueryBuilder::new(
        "WITH page AS (SELECT json_object('id', f.id, 'folder_path', f.root_dir, 'parsed_title', f.clean_title,
         'parsed_year', f.year, 'hint_tmdb_id', f.parsed_tmdb_id, 'media_type', f.inferred_media_type,
         'category', f.category, 'scrape_state', f.scrape_state, 'conflict_reason', coalesce(f.conflict_reason, f.parse_reason),
         'parse_reason', f.parse_reason, 'conflict_kind', f.conflict_kind,
         'external_id_conflict', json(iif(f.external_id_conflict, 'true', 'false')),
         'episodes_unresolved', json(iif(f.episodes_unresolved, 'true', 'false')),
         'is_browse_folder', json(iif(f.match_tier = 4, 'true', 'false')),
         'retry_count', f.retry_count, 'next_retry_at', f.next_retry_at,
         'is_locked', json(iif(f.is_locked, 'true', 'false')), 'is_ignored', json(iif(f.is_ignored, 'true', 'false')),
         'priority_boost', f.priority_boost, 'work_id', f.work_id, 'work_title', w.title,
         'file_count', (SELECT count(*) FROM sync_files WHERE folder_id = f.id), 'updated_at', f.updated_at) AS item,
         count(*) OVER () AS total, row_number() OVER (ORDER BY f.updated_at DESC, f.id DESC) AS position
         FROM sync_folders f LEFT JOIN media_works w ON w.id = f.work_id WHERE f.is_ignored = ",
    );
    sql.push_bind(ignored);
    if let Some(category) = query.category.filter(|value| !value.is_empty()) {
        sql.push(" AND f.category = ").push_bind(category);
    }
    match query.scrape_state.as_deref() {
        Some("pending") => {
            sql.push(" AND f.scrape_state IN ('pending', 'pending_classify')");
        }
        Some(filter) if !matches!(filter, "" | "all") => {
            sql.push(" AND f.scrape_state = ").push_bind(filter);
        }
        _ => {}
    }
    if let Some(keyword) = query
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        sql.push(" AND (instr(lower(f.clean_title), lower(")
            .push_bind(keyword)
            .push(")) > 0 OR instr(trim(f.root_dir, '/'), ")
            .push_bind(keyword.trim_start_matches('/'))
            .push(") = 1 OR f.parsed_tmdb_id = ")
            .push_bind(keyword.parse::<i32>().ok())
            .push(")");
    }
    let reasons = reason_filters();
    if let Some((_, filter)) = reasons
        .iter()
        .find(|(key, _)| query.reason_kind.as_deref() == Some(*key))
    {
        sql.push(" AND ").push(*filter);
    }
    let (items, total) = read_page(
        &state,
        sql,
        query.limit.unwrap_or(30).clamp(1, 200),
        query.offset.unwrap_or_default().max(0),
    )
    .await?;
    let states: Vec<(String, i64)> = sqlx::query_as(
        "SELECT scrape_state, count(*) FROM sync_folders WHERE is_ignored = ? GROUP BY scrape_state",
    ).bind(ignored).fetch_all(state.repos.db.read_pool()).await.map_err(internal)?;
    let mut state_counts: std::collections::BTreeMap<String, i64> = states.into_iter().collect();
    if let Some(count) = state_counts.remove("pending_classify") {
        *state_counts.entry("pending".into()).or_default() += count;
    }
    Ok(Json(
        json!({"items": items, "total": total, "state_counts": state_counts,
        "reason_counts": reason_counts(&state, ignored).await?}),
    ))
}

fn reason_filters() -> [(&'static str, &'static str); 8] {
    [
        ("type_conflict", "f.conflict_kind = 1"),
        ("title_conflict", "f.conflict_kind = 2"),
        ("year_conflict", "f.conflict_kind = 3"),
        ("parse_reason", "f.parse_reason IS NOT NULL"),
        ("external_id_conflict", "f.external_id_conflict"),
        ("has_hint", "f.parsed_tmdb_id IS NOT NULL"),
        ("no_hint", "f.parsed_tmdb_id IS NULL"),
        (
            "no_reason",
            "f.parse_reason IS NULL AND f.conflict_kind = 0",
        ),
    ]
}

async fn reason_counts(state: &AdminState, ignored: bool) -> AdminResult<Value> {
    let fields = reason_filters()
        .map(|(name, filter)| format!("'{name}', count(*) FILTER (WHERE {filter})"));
    let raw: String = sqlx::query_scalar(&format!(
        "SELECT json_object({}) FROM sync_folders f WHERE f.is_ignored = ?",
        fields.join(", ")
    ))
    .bind(ignored)
    .fetch_one(state.repos.db.read_pool())
    .await
    .map_err(internal)?;
    super::decode_json(&raw)
}

async fn files(State(state): State<AdminState>, Path(id): Path<i64>) -> AdminResult<Json<Value>> {
    let files = sqlx::query_scalar(
        "SELECT json_object('id', id, 'file_name', file_name, 'alist_path', path, 'sub_dir', sub_dir,
         'season_number', season_number, 'episode_number', episode_number, 'file_size_bytes', file_size_bytes,
         'container', container, 'version_tag', version_tag, 'priority_score', priority_score)
         FROM sync_files WHERE folder_id = ? ORDER BY season_number, episode_number, id",
    ).bind(id).fetch_all(state.repos.db.read_pool()).await.map_err(internal)?;
    Ok(Json(json!({"files": decode_rows(files)?})))
}

pub(super) async fn ignore(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<Ignore>,
) -> AdminResult<Json<Value>> {
    let mut tx = begin_write(&state).await?;
    let work: Option<i64> = sqlx::query_scalar("SELECT work_id FROM sync_folders WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?
        .ok_or_else(|| missing_record("目录不存在"))?;
    set_folder_visibility(&mut tx, vec![id], body.ignore).await?;
    if let Some(work) = work {
        refresh_counts(&mut tx, work).await?;
    }
    tx.commit().await.map_err(internal)?;
    state
        .emby
        .session_hub
        .broadcast(None, "LibraryChanged", json!({}));
    Ok(ok())
}

#[derive(Deserialize)]
struct Pause {
    paused: bool,
}

#[derive(Deserialize)]
struct PauseBatch {
    folder_ids: Vec<i64>,
    paused: bool,
}

async fn pause(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<Pause>,
) -> AdminResult<Json<Value>> {
    pause_folders(&state, vec![id], body.paused).await
}

async fn pause_batch(
    State(state): State<AdminState>,
    Json(body): Json<PauseBatch>,
) -> AdminResult<Json<Value>> {
    pause_folders(&state, body.folder_ids, body.paused).await
}

async fn pause_folders(
    state: &AdminState,
    ids: Vec<i64>,
    paused: bool,
) -> AdminResult<Json<Value>> {
    let changed = sqlx::query(
        "UPDATE sync_folders SET scrape_state = iif(?1, 'paused', 'pending'),
         retry_count = iif(?1, retry_count, 0), next_retry_at = iif(?1, next_retry_at, NULL),
         conflict_kind = iif(?1, conflict_kind, 0), conflict_reason = iif(?1, conflict_reason, NULL),
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id IN (SELECT value FROM json_each(?2)) AND NOT is_locked
         AND ((?1 AND scrape_state NOT IN ('verified', 'paused')) OR (NOT ?1 AND scrape_state = 'paused'))",
    ).bind(paused).bind(DbJson(ids)).execute(state.repos.db.write_pool()).await.map_err(internal)?;
    Ok(Json(
        json!({"status": "ok", "paused": paused, "updated": changed.rows_affected(),
        "message": format!("已更新 {} 个目录的暂停状态", changed.rows_affected())}),
    ))
}

async fn retry_failed(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let updated = sqlx::query(
        "UPDATE sync_folders SET scrape_state = 'pending', retry_count = 0, next_retry_at = NULL,
         conflict_reason = NULL, conflict_kind = 0 WHERE scrape_state IN ('failed', 'conflict')
         AND NOT is_ignored AND NOT is_locked",
    )
    .execute(state.repos.db.write_pool())
    .await
    .map_err(internal)?;
    Ok(Json(
        json!({"status": "ok", "reset_count": updated.rows_affected(),
        "message": format!("已重置 {} 个目录的刮削状态", updated.rows_affected())}),
    ))
}

async fn scrape_status(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let (pending, classify): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE scrape_state = 'pending'),
         count(*) FILTER (WHERE scrape_state = 'pending_classify') FROM sync_folders
         WHERE NOT is_ignored AND NOT is_locked",
    )
    .fetch_one(state.repos.db.read_pool())
    .await
    .map_err(internal)?;
    Ok(Json(
        json!({"running": false, "paused": false, "pending_executable": pending,
        "pending_classify_count": classify, "llm_enabled": false,
        "message": unavailable("当前版本尚未接入外部元数据刮削").1}),
    ))
}
