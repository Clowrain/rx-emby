use super::super::{bad_request, begin_write, internal, missing_record, AdminResult, AdminState};
use super::refresh_counts;
use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::types::Json as DbJson;

#[derive(Deserialize)]
pub(super) struct UpdateMetadata {
    title: String,
    original_title: Option<String>,
    year: Option<i32>,
    media_type: String,
    category: String,
    overview: Option<String>,
    rating: Option<f64>,
    genres: Option<Vec<String>>,
    countries: Option<Vec<String>>,
    networks: Option<Vec<String>>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    is_locked: Option<bool>,
    detach_tmdb: Option<bool>,
}

pub(super) async fn update(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateMetadata>,
) -> AdminResult<Json<Value>> {
    if body.title.trim().is_empty()
        || body.category.trim().is_empty()
        || !matches!(body.media_type.as_str(), "movie" | "tv")
    {
        return Err(bad_request("作品标题、分类或类型无效"));
    }
    let mut tx = begin_write(&state).await?;
    let detach = body.detach_tmdb.unwrap_or(false);
    let changed = sqlx::query(
        "UPDATE media_works SET title = ?, original_title = ?, year = ?, media_type = ?, category = ?,
         rating = coalesce(?, rating), genres = coalesce(?, genres), countries = coalesce(?, countries),
         networks = coalesce(?, networks), poster_path = ?, backdrop_path = ?, is_locked = ?,
         tmdb_id = CASE WHEN ? THEN NULL ELSE tmdb_id END,
         metadata_source = CASE WHEN ? THEN 'manual' ELSE metadata_source END,
         metadata_refresh_requested = CASE WHEN ? THEN 0 ELSE metadata_refresh_requested END,
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
    ).bind(body.title.trim()).bind(body.original_title).bind(body.year).bind(&body.media_type)
        .bind(&body.category).bind(body.rating).bind(body.genres.map(DbJson)).bind(body.countries.map(DbJson))
        .bind(body.networks.map(DbJson)).bind(body.poster_path).bind(body.backdrop_path)
        .bind(body.is_locked.unwrap_or(true)).bind(detach).bind(detach).bind(detach).bind(id)
        .execute(&mut *tx).await.map_err(internal)?;
    if changed.rows_affected() == 0 {
        return Err(missing_record("作品不存在"));
    }
    sqlx::query(
        "INSERT INTO media_work_details (work_id, overview) VALUES (?, ?)
         ON CONFLICT(work_id) DO UPDATE SET overview = excluded.overview",
    )
    .bind(id)
    .bind(body.overview)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    sqlx::query("UPDATE sync_folders SET category = ?, inferred_media_type = ?, parsed_tmdb_id = iif(?, NULL, parsed_tmdb_id) WHERE work_id = ?")
        .bind(body.category).bind(body.media_type).bind(detach).bind(id)
        .execute(&mut *tx).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    state
        .emby
        .session_hub
        .broadcast(None, "LibraryChanged", json!({}));
    Ok(Json(
        json!({"status": "ok", "work_id": id, "message": "已保存作品元数据"}),
    ))
}

#[derive(Deserialize)]
pub(super) struct Unbind {
    #[serde(default)]
    reset_to_staging: bool,
}

pub(super) async fn unbind(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<Unbind>,
) -> AdminResult<Json<Value>> {
    let mut tx = begin_write(&state).await?;
    let changed = sqlx::query(
        "UPDATE media_works SET tmdb_id = NULL, metadata_source = 'manual', external_id = NULL,
         metadata_refresh_requested = 0, is_locked = 1 WHERE id = ?",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    if changed.rows_affected() == 0 {
        return Err(missing_record("作品不存在"));
    }
    if body.reset_to_staging {
        sqlx::query("UPDATE browse_nodes SET work_id = NULL WHERE work_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        sqlx::query(
            "UPDATE sync_folders SET work_id = NULL, parsed_tmdb_id = NULL, is_locked = 0,
             retry_count = 0, scrape_state = 'pending' WHERE work_id = ?",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        refresh_counts(&mut tx, id).await?;
    } else {
        sqlx::query(
            "UPDATE sync_folders SET parsed_tmdb_id = NULL, is_locked = 1 WHERE work_id = ?",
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
        json!({"status": "ok", "reset_to_staging": body.reset_to_staging, "message": "已解除 TMDB 绑定"}),
    ))
}
