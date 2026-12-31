use super::super::{
    bad_request, begin_write, internal, media::refresh_counts, missing_record, unavailable,
    AdminResult, AdminState,
};
use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;

#[derive(Default, Deserialize)]
pub(in super::super) struct Promote {
    tmdb_id: Option<i64>,
    media_type: Option<String>,
    title: Option<String>,
    category: Option<String>,
}

pub(super) async fn promote(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<Promote>,
) -> AdminResult<Json<Value>> {
    promote_one(&state, id, body, false).await
}

pub(in super::super) async fn promote_browse_local(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<Promote>,
) -> AdminResult<Json<Value>> {
    promote_one(&state, id, body, false).await
}

pub(super) async fn convert(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    promote_one(&state, id, Promote::default(), false).await
}

pub(super) async fn split(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    promote_one(&state, id, Promote::default(), true).await
}

async fn promote_one(
    state: &AdminState,
    id: i64,
    body: Promote,
    split: bool,
) -> AdminResult<Json<Value>> {
    if body.tmdb_id.is_some() {
        return Err(unavailable("当前版本尚未接入 TMDB 条目核实"));
    }
    let mut tx = begin_write(state).await?;
    let (new_work, old_work) = local_work(&mut tx, id, &body, split).await?;
    tx.commit().await.map_err(internal)?;
    state
        .emby
        .session_hub
        .broadcast(None, "LibraryChanged", json!({}));
    Ok(Json(
        json!({"status": "ok", "folder_id": id, "work_id": new_work,
        "old_work_id": old_work, "new_work_id": new_work, "message": "已将目录发布为本地作品"}),
    ))
}

#[derive(Deserialize)]
pub(super) struct ConvertBatch {
    folder_ids: Vec<i64>,
}

pub(super) async fn convert_batch(
    State(state): State<AdminState>,
    Json(body): Json<ConvertBatch>,
) -> AdminResult<Json<Value>> {
    let mut tx = begin_write(&state).await?;
    let mut ids = body.folder_ids;
    ids.sort_unstable();
    ids.dedup();
    for id in &ids {
        local_work(&mut tx, *id, &Promote::default(), false).await?;
    }
    tx.commit().await.map_err(internal)?;
    state
        .emby
        .session_hub
        .broadcast(None, "LibraryChanged", json!({}));
    Ok(Json(
        json!({"status": "ok", "converted": ids.len(), "message": format!("已发布 {} 个本地作品", ids.len())}),
    ))
}

#[derive(sqlx::FromRow)]
struct Folder {
    work_id: Option<i64>,
    clean_title: String,
    inferred_media_type: String,
    category: String,
    year: Option<i32>,
    scrape_state: String,
}

async fn local_work(
    conn: &mut SqliteConnection,
    id: i64,
    body: &Promote,
    split: bool,
) -> AdminResult<(i64, Option<i64>)> {
    let folder: Folder = sqlx::query_as(
        "SELECT work_id, clean_title, inferred_media_type, category, year, scrape_state FROM sync_folders WHERE id = ?",
    ).bind(id).fetch_optional(&mut *conn).await.map_err(internal)?
        .ok_or_else(|| missing_record("目录不存在"))?;
    let kind = body
        .media_type
        .as_deref()
        .unwrap_or(&folder.inferred_media_type);
    if !matches!(kind, "movie" | "tv") {
        return Err(bad_request("请选择电影或剧集"));
    }
    if split && folder.work_id.is_none() {
        return Err(bad_request("目录尚未关联作品"));
    }
    if !split && folder.scrape_state == "local_verified" {
        if let Some(work) = folder.work_id {
            return Ok((work, Some(work)));
        }
    }
    let category = body.category.as_deref().unwrap_or(&folder.category);
    let category = if category == "网盘目录" {
        if kind == "movie" {
            "电影"
        } else {
            "电视剧"
        }
    } else {
        category
    };
    let new_work: i64 = sqlx::query_scalar(
        "INSERT INTO media_works (title, media_type, category, year, metadata_source, is_locked)
         VALUES (?, ?, ?, ?, 'local', 1) RETURNING id",
    )
    .bind(body.title.as_deref().unwrap_or(&folder.clean_title))
    .bind(kind)
    .bind(category)
    .bind(folder.year)
    .fetch_one(&mut *conn)
    .await
    .map_err(internal)?;
    sqlx::query(
        "UPDATE sync_folders SET work_id = ?, category = ?, inferred_media_type = ?, scrape_state = 'local_verified',
         parsed_tmdb_id = NULL, is_locked = 1, is_ignored = 0, match_tier = 0,
         retry_count = 0, next_retry_at = NULL, conflict_reason = NULL, conflict_kind = 0 WHERE id = ?",
    ).bind(new_work).bind(category).bind(kind).bind(id).execute(&mut *conn).await.map_err(internal)?;
    sqlx::query("DELETE FROM browse_nodes WHERE folder_id = ?")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(internal)?;
    refresh_counts(conn, new_work).await?;
    if let Some(old_work) = folder.work_id {
        refresh_counts(conn, old_work).await?;
    }
    Ok((new_work, folder.work_id))
}
