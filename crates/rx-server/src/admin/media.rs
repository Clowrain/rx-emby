mod episodes;
mod metadata;
mod prewarm;

use super::{
    begin_write, decode_json, decode_rows, internal, missing_record, ok, read_page, unavailable,
    AdminResult, AdminState,
};
use axum::{
    extract::{Path, Query, State},
    routing::{get, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{types::Json as DbJson, QueryBuilder, SqliteConnection};

pub(super) fn router() -> Router<AdminState> {
    Router::new()
        .route("/media", get(list))
        .route("/media/:id/detail", get(detail))
        .route("/media/:id/ignore", post(ignore))
        .route("/media/:id/metadata", put(metadata::update))
        .route("/media/:id/unbind_tmdb", post(metadata::unbind))
        .route("/media/:id/scrape", post(scrape_unavailable))
        .route("/media/:id/bind_tmdb", post(scrape_unavailable))
        .route("/media/:id/prewarm_dirs", post(prewarm::directories))
        .route("/media/:id/split_episodes", post(episodes::split))
        .route(
            "/media/:id/batch_adjust_episodes",
            post(episodes::batch_adjust),
        )
        .route(
            "/media/:id/reparse_strm/preview",
            post(episodes::preview_reparse),
        )
        .route(
            "/media/:id/reparse_strm/apply",
            post(episodes::apply_reparse),
        )
        .route("/media/cleanup_orphan_cache", post(cleanup_cache))
        .route("/folders/:id/priority", post(folder_priority))
        .route("/files/:id/priority", post(file_priority))
        .route("/files/:id/episode", put(episodes::update))
}

#[derive(Deserialize)]
struct MediaQuery {
    keyword: Option<String>,
    category: Option<String>,
    media_type: Option<String>,
    vlib_id: Option<i64>,
    sort_by: Option<String>,
    sort_order: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn list(
    State(state): State<AdminState>,
    Query(query): Query<MediaQuery>,
) -> AdminResult<Json<Value>> {
    let mut sql = QueryBuilder::new(
        "WITH page AS (SELECT json_object('id', w.id, 'title', w.title, 'original_title', w.original_title,
         'media_type', w.media_type, 'category', w.category, 'year', w.year, 'tmdb_id', w.tmdb_id,
         'metadata_source', w.metadata_source, 'external_id', w.external_id,
         'poster_path', w.poster_path, 'rating', w.rating, 'updated_at', w.updated_at,
         'is_locked', json(iif(w.is_locked, 'true', 'false')),
         'active_file_count', (SELECT count(*) FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id WHERE f.work_id = w.id AND NOT f.is_ignored),
         'episode_count', (SELECT count(*) FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id WHERE f.work_id = w.id AND NOT f.is_ignored),
         'folder_count', (SELECT count(*) FROM sync_folders f WHERE f.work_id = w.id AND NOT f.is_ignored)) AS item,
         count(*) OVER () AS total, row_number() OVER (ORDER BY ",
    );
    let order = match query.sort_by.as_deref() {
        Some("title") => "w.title",
        Some("year") => "w.year",
        Some("rating") => "w.rating",
        Some("created_at") => "w.created_at",
        _ => "w.updated_at",
    };
    let direction = if query
        .sort_order
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("asc"))
    {
        " ASC"
    } else {
        " DESC"
    };
    sql.push(order).push(direction).push(" NULLS LAST, w.id").push(direction)
        .push(") AS position FROM media_works w WHERE EXISTS (SELECT 1 FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id WHERE f.work_id = w.id AND NOT f.is_ignored)");
    for (column, value) in [
        ("w.category", query.category.as_deref()),
        ("w.media_type", query.media_type.as_deref()),
    ] {
        if let Some(value) = value.filter(|s| !s.is_empty()) {
            sql.push(" AND ").push(column).push(" = ").push_bind(value);
        }
    }
    if query.category.as_deref() != Some("网盘目录") {
        sql.push(" AND w.category <> '网盘目录'");
    }
    if let Some(keyword) = query
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sql.push(" AND (instr(lower(w.title), lower(")
            .push_bind(keyword)
            .push(")) > 0 OR instr(lower(w.original_title), lower(")
            .push_bind(keyword)
            .push(")) > 0 OR w.tmdb_id = ")
            .push_bind(keyword.parse::<i32>().ok())
            .push(")");
    }
    if let Some(id) = query.vlib_id {
        super::virtual_libraries::filter_media(&state, id, &mut sql).await?;
    }
    let (items, total) = read_page(
        &state,
        sql,
        query.limit.unwrap_or(30).clamp(1, 200),
        query.offset.unwrap_or(0).max(0),
    )
    .await?;
    Ok(Json(json!({"items": items, "total": total})))
}

async fn detail(State(state): State<AdminState>, Path(id): Path<i64>) -> AdminResult<Json<Value>> {
    let pool = state.repos.db.read_pool();
    let media: String = sqlx::query_scalar(
        "SELECT json_object('id', w.id, 'media_type', w.media_type, 'tmdb_id', w.tmdb_id,
         'metadata_source', w.metadata_source, 'external_id', w.external_id, 'title', w.title,
         'original_title', w.original_title, 'year', w.year, 'premiered_at', w.premiered_at,
         'overview', d.overview, 'rating', w.rating, 'poster_path', w.poster_path,
         'backdrop_path', w.backdrop_path, 'countries', json(w.countries), 'networks', json(w.networks),
         'genres', json(w.genres), 'category', w.category, 'is_locked', json(iif(w.is_locked, 'true', 'false')))
         FROM media_works w LEFT JOIN media_work_details d ON d.work_id = w.id WHERE w.id = ?",
    ).bind(id).fetch_optional(pool).await.map_err(internal)?
        .ok_or_else(|| missing_record("作品不存在"))?;
    let folders = sqlx::query_scalar(
        "SELECT json_object('id', id, 'folder_path', root_dir, 'parsed_title', clean_title, 'parsed_year', year,
         'category', category, 'scrape_state', scrape_state, 'priority_boost', priority_boost,
         'is_locked', json(iif(is_locked, 'true', 'false')), 'is_ignored', json(iif(is_ignored, 'true', 'false')),
         'file_count', (SELECT count(*) FROM sync_files WHERE folder_id = sync_folders.id)) FROM sync_folders WHERE work_id = ? ORDER BY is_ignored, id",
    ).bind(id).fetch_all(pool).await.map_err(internal)?;
    let episodes = sqlx::query_scalar(
        "SELECT json_object('id', s.id, 'folder_id', s.folder_id, 'season_number', s.season_number,
         'episode_number', s.episode_number, 'title', e.title, 'overview', e.overview, 'still_path', e.still_path,
         'air_date', coalesce(e.air_date, s.air_date), 'runtime', coalesce(e.runtime, 0),
         'version_tag', s.version_tag, 'priority_score', s.priority_score, 'priority_override', s.priority_override,
         'folder_priority_boost', f.priority_boost, 'effective_priority', coalesce(s.priority_override, s.priority_score + f.priority_boost),
         'container', s.container, 'file_name', s.file_name, 'alist_path', s.path, 'file_size_bytes', s.file_size_bytes)
         FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id LEFT JOIN work_episodes e
         ON e.work_id = f.work_id AND e.season_number = s.season_number AND e.episode_number = s.episode_number
         WHERE f.work_id = ? ORDER BY s.season_number, s.episode_number,
         coalesce(s.priority_override, s.priority_score + f.priority_boost) DESC, s.id",
    ).bind(id).fetch_all(pool).await.map_err(internal)?;
    Ok(Json(
        json!({"media": decode_json(&media)?, "folders": decode_rows(folders)?, "episodes": decode_rows(episodes)?}),
    ))
}

#[derive(Deserialize)]
pub(super) struct Ignore {
    pub(super) ignore: bool,
}

async fn ignore(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<Ignore>,
) -> AdminResult<Json<Value>> {
    let mut tx = begin_write(&state).await?;
    let folders: Vec<i64> = sqlx::query_scalar("SELECT id FROM sync_folders WHERE work_id = ?")
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(internal)?;
    if folders.is_empty() {
        return Err(missing_record("作品没有关联目录"));
    }
    set_folder_visibility(&mut tx, folders, body.ignore).await?;
    refresh_counts(&mut tx, id).await?;
    tx.commit().await.map_err(internal)?;
    state
        .emby
        .session_hub
        .broadcast(None, "LibraryChanged", json!({}));
    Ok(Json(
        json!({"status": "ok", "message": if body.ignore { "已屏蔽关联目录" } else { "已恢复关联目录" }}),
    ))
}

pub(super) async fn set_folder_visibility(
    conn: &mut SqliteConnection,
    ids: Vec<i64>,
    ignore: bool,
) -> AdminResult<()> {
    let ids = DbJson(ids);
    sqlx::query(
        "UPDATE sync_folders SET is_ignored = ? WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(ignore)
    .bind(&ids)
    .execute(&mut *conn)
    .await
    .map_err(internal)?;
    if ignore {
        sqlx::query("DELETE FROM browse_nodes WHERE folder_id IN (SELECT value FROM json_each(?))")
            .bind(&ids)
            .execute(&mut *conn)
            .await
            .map_err(internal)?;
        sqlx::query(
            "WITH RECURSIVE live(id) AS (SELECT node_id FROM browse_nodes WHERE node_kind = 1
             UNION SELECT b.parent_id FROM browse_nodes b JOIN live ON live.id = b.node_id WHERE b.parent_id <> 0)
             DELETE FROM browse_nodes WHERE node_kind = 0 AND node_id NOT IN (SELECT id FROM live)",
        ).execute(&mut *conn).await.map_err(internal)?;
    } else {
        let folders: Vec<(i64, String, Option<i64>, i64)> = sqlx::query_as(
            "SELECT f.id, f.root_dir, f.work_id, count(s.id) FROM sync_folders f
             JOIN sync_files s ON s.folder_id = f.id WHERE f.id IN (SELECT value FROM json_each(?))
             AND (f.work_id IS NULL OR f.source_provider = 'xiaoya_strm') GROUP BY f.id",
        )
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(internal)?;
        for (folder, root, work, count) in folders {
            crate::sync_runner::browse::upsert_path(conn, folder, &root, work, count)
                .await
                .map_err(internal)?;
        }
    }
    Ok(())
}

pub(super) async fn refresh_counts(conn: &mut SqliteConnection, id: i64) -> AdminResult<()> {
    sqlx::query(
        "UPDATE media_works SET
         active_folder_count = (SELECT count(*) FROM sync_folders WHERE work_id = ?1 AND NOT is_ignored),
         active_file_count = (SELECT count(*) FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id
                              WHERE f.work_id = ?1 AND NOT f.is_ignored),
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?1",
    ).bind(id).execute(conn).await.map_err(internal)?;
    Ok(())
}

#[derive(Deserialize)]
struct FolderPriority {
    priority_boost: i32,
}

async fn folder_priority(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<FolderPriority>,
) -> AdminResult<Json<Value>> {
    let changed = sqlx::query("UPDATE sync_folders SET priority_boost = ? WHERE id = ?")
        .bind(body.priority_boost)
        .bind(id)
        .execute(state.repos.db.write_pool())
        .await
        .map_err(internal)?;
    if changed.rows_affected() == 0 {
        return Err(missing_record("目录不存在"));
    }
    Ok(ok())
}

#[derive(Deserialize)]
struct FilePriority {
    priority_override: Option<i32>,
}

async fn file_priority(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(body): Json<FilePriority>,
) -> AdminResult<Json<Value>> {
    let changed = sqlx::query("UPDATE sync_files SET priority_override = ? WHERE id = ?")
        .bind(body.priority_override)
        .bind(id)
        .execute(state.repos.db.write_pool())
        .await
        .map_err(internal)?;
    if changed.rows_affected() == 0 {
        return Err(missing_record("文件不存在"));
    }
    Ok(ok())
}

async fn cleanup_cache(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let deleted = sqlx::query(
        "DELETE FROM recognition_cache WHERE cache_kind = 'path_snapshot'
         AND NOT EXISTS (SELECT 1 FROM sync_files WHERE lookup_key = CAST(path_hash AS TEXT))",
    )
    .execute(state.repos.db.write_pool())
    .await
    .map_err(internal)?;
    Ok(Json(
        json!({"status": "ok", "deleted_count": deleted.rows_affected()}),
    ))
}

pub(super) async fn scrape_unavailable() -> AdminResult<Json<Value>> {
    Err(unavailable("当前版本尚未接入外部元数据刮削"))
}
