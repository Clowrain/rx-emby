use crate::sync::batch_db::refresh_work_counts;
use crate::{
    scraper::{promote_folder_manually, scrape_single_folder, scrape_work_seasons_by_id},
    smart_views::VirtualLibraryRule,
    state::{AppState, ScrapeTask},
    sync::{encode_version_flags, FLAG_MANUAL_OVERRIDE},
    web::emby_api::items::sql::DynSql,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{postgres::PgRow, FromRow, Row};
use std::sync::Arc;

fn db_error(error: sqlx::Error) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

fn escape_like(value: &str) -> String {
    value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

async fn fetch_page<T: for<'r> FromRow<'r, PgRow>>(
    db: &sqlx::PgPool,
    mut sql: DynSql,
    limit: i64,
    offset: i64,
) -> Result<(Vec<T>, i64), (StatusCode, String)> {
    let after = sql.bind(offset)?;
    let size = sql.bind(limit)?;
    // Keep the first row as a source of the total even when the page starts past the end.
    sql.push(&format!(
        ") SELECT * FROM filtered WHERE row_index = 1 OR (row_index > {after} AND row_index - {after} <= {size}) ORDER BY row_index"
    ));
    let rows = sqlx::query_with(&sql.sql, sql.args).fetch_all(db).await.map_err(db_error)?;
    let total = rows.first().map(|row| row.get("total_count")).unwrap_or(0);
    let items = rows.iter().skip(if offset > 0 { 1 } else { 0 })
        .map(T::from_row).collect::<Result<_, _>>().map_err(db_error)?;
    Ok((items, total))
}

fn clear_admin_caches(state: &AppState) {
    state.caches.admin_stats_cache.invalidate_all();
    state.caches.smart_view_options_cache.invalidate_all();
    state.caches.vlib_count_cache.invalidate_all();
    super::recognizer::invalidate_directory_cache();
}

fn invalidate_admin_stats(state: &AppState) {
    clear_admin_caches(state);
    crate::scraper::invalidate_admin_stats(state);
}

pub(super) async fn repair_counts(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("SET LOCAL statement_timeout = '300s'")
        .execute(&mut *tx).await.map_err(db_error)?;
    sqlx::query("SELECT repair_all_counts_and_snapshot()")
        .execute(&mut *tx).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    clear_admin_caches(&state);
    Ok(Json(json!({ "status": "ok" })))
}

async fn invalidate_work_image_meta(state: &AppState, work_id: i64) {
    for key in [
        format!("work_{work_id}:Primary"),
        format!("work_{work_id}:Backdrop"),
        format!("media_{work_id}:Primary"),
        format!("media_{work_id}:Backdrop"),
    ] {
        state.caches.image_meta_cache.invalidate(&key).await;
    }
}

#[derive(Deserialize, Default)]
pub(super) struct AdminMediaQuery {
    category: Option<String>,
    vlib_id: Option<i32>,
    keyword: Option<String>,
    media_type: Option<String>,
    sort_by: Option<String>,
    sort_order: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn broadcast_work_visibility(state: &AppState, work_id: i64, visible: bool) {
    let category: Option<String> =
        sqlx::query_scalar("SELECT category FROM media_works WHERE id = $1")
            .bind(work_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    let library = match category.as_deref() {
        Some("电影") | Some("movie") => "lib_movie",
        Some("电视剧") | Some("tv") => "lib_tv",
        Some("动漫") | Some("anime") => "lib_anime",
        Some("纪录片") | Some("documentary") => "lib_doc",
        Some("综艺") | Some("variety") => "lib_variety",
        _ => return,
    };
    state.session_hub.broadcast(
        None,
        "LibraryChanged",
        json!({
            "ItemsAdded": if visible { vec![format!("work_{work_id}")] } else { vec![] },
            "ItemsRemoved": if visible { vec![] } else { vec![format!("work_{work_id}")] },
            "ItemsUpdated": if visible { vec![format!("work_{work_id}")] } else { vec![] },
            "FoldersAddedTo": if visible { vec![library] } else { vec![] },
            "FoldersRemovedFrom": if visible { vec![] } else { vec![library] }
        }),
    );
}

fn build_admin_media_order_clause(sort_by: Option<&str>, is_asc: bool) -> &'static str {
    match sort_by.unwrap_or("updated_at") {
        "created_at" => {
            if is_asc {
                "m.created_at ASC, m.id ASC"
            } else {
                "m.created_at DESC, m.id DESC"
            }
        }
        "year" => {
            if is_asc {
                "COALESCE(NULLIF(m.premiered_at, ''), CASE WHEN m.year IS NOT NULL THEN m.year::text || '-01-01' ELSE NULL END) ASC NULLS LAST, m.id ASC"
            } else {
                "COALESCE(NULLIF(m.premiered_at, ''), CASE WHEN m.year IS NOT NULL THEN m.year::text || '-01-01' ELSE NULL END) DESC NULLS LAST, m.id DESC"
            }
        }
        "rating" => {
            if is_asc {
                "m.rating ASC, m.id ASC"
            } else {
                "m.rating DESC, m.id DESC"
            }
        }
        "title" => {
            if is_asc {
                "m.title ASC, m.id ASC"
            } else {
                "m.title DESC, m.id DESC"
            }
        }
        _ => {
            if is_asc {
                "m.updated_at ASC, m.id ASC"
            } else {
                "m.updated_at DESC, m.id DESC"
            }
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct AdminWorkRow {
    id: i64,
    media_type: String,
    tmdb_id: Option<i32>,
    metadata_source: String,
    external_id: Option<String>,
    title: String,
    year: Option<i32>,
    rating: f32,
    category: String,
    is_locked: bool,
    poster_path: Option<String>,
    episode_count: i64,
    folder_count: i64,
    updated_at: chrono::DateTime<chrono::Utc>,
}

/// 正式作品库列表 (`media_works`)
pub(super) async fn list_admin_media(
    State(state): State<Arc<AppState>>,
    Query(q): Query<AdminMediaQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let limit = q.limit.unwrap_or(30).clamp(1, 200);
    let offset = q.offset.unwrap_or(0).max(0);
    let kw_raw = q
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let is_asc = q
        .sort_order
        .as_deref()
        .map(|s| s.eq_ignore_ascii_case("asc") || s.eq_ignore_ascii_case("ascending"))
        .unwrap_or(false);
    let order_clause = build_admin_media_order_clause(q.sort_by.as_deref(), is_asc);

    let mut sql = DynSql::new(&format!(
        "WITH filtered AS (
            SELECT m.id, m.media_type, m.tmdb_id, m.metadata_source, m.external_id,
                   m.title, m.year, m.rating, m.category, m.is_locked, m.poster_path, m.updated_at,
                   m.active_file_count::bigint AS episode_count, m.active_folder_count::bigint AS folder_count,
                   COUNT(*) OVER() AS total_count, row_number() OVER (ORDER BY {order_clause}) AS row_index
            FROM media_works m LEFT JOIN media_work_details d ON d.work_id = m.id
            WHERE m.active_folder_count > 0"
    ));
    let requested_category = q.category.as_deref().filter(|v| !v.is_empty());
    if requested_category != Some(crate::scraper::browse_tree::BROWSE_CATEGORY) {
        sql.push(" AND m.category <> '网盘目录'");
    }
    for (column, value) in [("category", q.category), ("media_type", q.media_type)] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            let param = sql.bind(value)?;
            sql.push(&format!(" AND m.{column} = {param}"));
        }
    }
    if let Some(keyword) = kw_raw {
        let pattern = sql.bind(format!("%{}%", escape_like(keyword)))?;
        sql.push(&format!(r" AND (m.title ILIKE {pattern} ESCAPE '\' OR m.original_title ILIKE {pattern} ESCAPE '\'"));
        if let Ok(id) = keyword.parse::<i32>() {
            let param = sql.bind(id)?;
            sql.push(&format!(" OR m.tmdb_id = {param}"));
        }
        sql.push(")");
    }
    if let Some(vid) = q.vlib_id {
        let row: Option<Value> =
            sqlx::query_scalar("SELECT filter_rules FROM virtual_libraries WHERE id = $1")
                .bind(vid)
                .fetch_optional(&state.db)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let Some(rules) = row else {
            return Err((StatusCode::NOT_FOUND, "智能视图不存在".into()));
        };
        let rule: VirtualLibraryRule = serde_json::from_value(rules).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("智能视图规则损坏：{}", e),
            )
        })?;
        rule.validate()
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let serialized = serde_json::to_value(&rule)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let rules = sql.bind(serialized)?;
        let predicate = rule.sql_predicate(&format!("{rules}::jsonb"));
        sql.push(&format!(" AND {rules}::jsonb IS NOT NULL AND ({predicate})"));
    }
    let (items, total) = fetch_page::<AdminWorkRow>(&state.db, sql, limit, offset).await?;
    Ok(Json(json!({ "items": items, "total": total })))
}

#[derive(Serialize, sqlx::FromRow)]
struct AdminWorkFullRow {
    id: i64,
    media_type: String,
    tmdb_id: Option<i32>,
    metadata_source: String,
    external_id: Option<String>,
    title: String,
    original_title: Option<String>,
    year: Option<i32>,
    premiered_at: Option<String>,
    overview: Option<String>,
    rating: f32,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    countries: Vec<String>,
    networks: Vec<String>,
    genres: Vec<String>,
    category: String,
    is_locked: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct AdminLinkedFolderRow {
    id: i64,
    folder_path: String,
    parsed_title: String,
    parsed_year: Option<i32>,
    category: String,
    scrape_state: String,
    priority_boost: i32,
    is_locked: bool,
    is_ignored: bool,
    file_count: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct AdminFileDetailRow {
    id: i64,
    folder_id: i64,
    season_number: i32,
    episode_number: i32,
    title: Option<String>,
    overview: Option<String>,
    still_path: Option<String>,
    air_date: Option<String>,
    runtime: i32,
    version_tag: String,
    priority_score: i32,
    priority_override: Option<i32>,
    folder_priority_boost: i32,
    effective_priority: i32,
    container: String,
    file_name: String,
    alist_path: String,
    file_size_bytes: Option<i64>,
}

/// 获取正式作品详情、关联的物理目录（含目录级权重加成）及所有分集多版本物理源
pub(super) async fn get_admin_media_detail(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let media: Option<AdminWorkFullRow> = sqlx::query_as(
        r#"
        SELECT id, media_type, tmdb_id, metadata_source, external_id, title, original_title, year, premiered_at,
               d.overview, rating, poster_path, backdrop_path, countries, networks,
               genres, category, is_locked
        FROM media_works m LEFT JOIN media_work_details d ON d.work_id = m.id
        WHERE m.id = $1
        "#,
    )
    .bind(work_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let Some(media) = media else {
        return Err((StatusCode::NOT_FOUND, "作品条目不存在".to_string()));
    };

    if media.media_type == "tv" {
        if let Err(error) = state
            .scraper
            .priority_tx
            .try_send(ScrapeTask::WorkSeasons(work_id))
        {
            tracing::debug!(work_id, %error, "failed to enqueue season metadata prewarm");
        }
    }

    let folders: Vec<AdminLinkedFolderRow> = sqlx::query_as(
        r#"
        SELECT f.id, f.root_dir AS folder_path, f.clean_title AS parsed_title, f.year::int4 AS parsed_year, f.category,
               f.scrape_state, f.priority_boost, f.is_locked, f.is_ignored,
               f.file_count::bigint
        FROM sync_folders f
        WHERE f.work_id = $1
        ORDER BY f.is_ignored ASC, f.id ASC
        "#,
    )
    .bind(work_id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut files: Vec<AdminFileDetailRow> = sqlx::query_as(
        r#"
        SELECT
            sf.id, sf.folder_id, sf.season_number::int4, sf.episode_number::int4,
            we.title, we.overview, we.still_path, we.air_date, COALESCE(we.runtime::int4, 0) AS runtime,
            sf.version_tag, sf.priority_score::int4, sf.priority_override::int4,
            f.priority_boost AS folder_priority_boost,
            COALESCE(sf.priority_override, sf.priority_score + f.priority_boost) AS effective_priority,
            sf.container, sf.file_name, regexp_replace('/' || concat_ws('/', CASE WHEN left(sf.sub_dir, 1) <> '/' THEN NULLIF(trim(both '/' from regexp_replace(f.root_dir, '^(.*)::.*$', chr(92) || '1')), '') END, NULLIF(trim(both '/' from sf.sub_dir), ''), sf.file_name), '/+', '/', 'g') AS alist_path, sf.file_size_bytes
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        LEFT JOIN work_episodes we
          ON we.work_id = $1
         AND we.season_number = sf.season_number
         AND we.episode_number = sf.episode_number
        WHERE f.work_id = $1
        ORDER BY sf.season_number ASC, sf.episode_number ASC,
                 COALESCE(sf.priority_override, sf.priority_score + f.priority_boost) DESC,
                 sf.id ASC
        "#,
    )
    .bind(work_id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut idx = 0;
    while idx < files.len() {
        let s_num = files[idx].season_number;
        let e_num = files[idx].episode_number;
        let mut end = idx + 1;
        while end < files.len()
            && files[end].season_number == s_num
            && files[end].episode_number == e_num
        {
            end += 1;
        }

        let slice = &mut files[idx..end];
        let mut tuples: Vec<(String, i32, String, String)> = slice
            .iter()
            .map(|r| {
                (
                    r.version_tag.clone(),
                    r.effective_priority,
                    r.alist_path.clone(),
                    r.container.clone(),
                )
            })
            .collect();
        crate::sync::parser::disambiguate_version_tags(&mut tuples);
        for (f_row, (new_tag, _, _, _)) in slice.iter_mut().zip(tuples.into_iter()) {
            f_row.version_tag = new_tag;
        }
        slice.sort_by(|a, b| {
            b.effective_priority
                .cmp(&a.effective_priority)
                .then(a.id.cmp(&b.id))
        });
        idx = end;
    }

    Ok(Json(json!({
        "media": media,
        "folders": folders,
        "episodes": files
    })))
}

/// 手动触发该作品小雅父目录 `fs/list` 寻址预热并回填文件体积
pub(super) async fn prewarm_admin_media_dirs(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    state.spawn_prewarm_media_dirs(work_id, None);
    Ok(Json(json!({
        "status": "ok",
        "message": "已触发小雅目录寻址预热与文件体积回填，请稍候刷新详情查看"
    })))
}

#[derive(Deserialize)]
pub(super) struct BindTmdbReq {
    tmdb_id: Option<i32>,
    media_type: Option<String>,
}

/// 在正式作品上改绑 TMDB ID（会联动重新归并其下关联的物理目录）
pub(super) async fn bind_tmdb_id(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
    Json(payload): Json<BindTmdbReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(tmdb_id) = payload.tmdb_id else {
        return Err((StatusCode::BAD_REQUEST, "请提供有效的 TMDB ID".into()));
    };

    let old_category: Option<String> =
        sqlx::query_scalar("SELECT category FROM media_works WHERE id = $1")
            .bind(work_id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let folder_ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM sync_folders WHERE work_id = $1")
        .bind(work_id)
        .fetch_all(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut target_work_id = work_id;
    for fid in folder_ids {
        target_work_id =
            promote_folder_manually(&state, fid, Some(tmdb_id), payload.media_type.as_deref(), false)
                .await
                .map_err(|e| (StatusCode::BAD_GATEWAY, format!("改绑 TMDB 失败: {:#}", e)))?;
    }

    sqlx::query("UPDATE media_works SET is_locked = TRUE WHERE id = $1")
        .bind(target_work_id)
        .execute(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);
    invalidate_work_image_meta(&state, target_work_id).await;
    broadcast_work_visibility(&state, target_work_id, true).await;
    if target_work_id != work_id {
        let remaining_folders: i64 = sqlx::query_scalar(
            "SELECT COALESCE((SELECT active_folder_count::bigint FROM media_works WHERE id = $1), 0)",
        )
        .bind(work_id)
        .fetch_one(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        invalidate_work_image_meta(&state, work_id).await;
        if remaining_folders == 0 {
            if let Some(category) = old_category.as_deref() {
                let library = match category {
                    "电影" | "movie" => Some("lib_movie"),
                    "电视剧" | "tv" => Some("lib_tv"),
                    "动漫" | "anime" => Some("lib_anime"),
                    "纪录片" | "documentary" => Some("lib_doc"),
                    "综艺" | "variety" => Some("lib_variety"),
                    _ => None,
                };
                if let Some(library) = library {
                    state.session_hub.broadcast(
                        None,
                        "LibraryChanged",
                        json!({
                            "ItemsAdded": [],
                            "ItemsRemoved": [format!("work_{work_id}")],
                            "ItemsUpdated": [],
                            "FoldersAddedTo": [],
                            "FoldersRemovedFrom": [library]
                        }),
                    );
                }
            }
        }
    }

    Ok(Json(json!({
        "status": "ok",
        "work_id": target_work_id,
        "message": "已成功改绑 TMDB ID 并同步更新关联目录与分集元数据"
    })))
}

#[derive(Deserialize)]
pub(super) struct UpdateMediaMetadataReq {
    title: String,
    original_title: Option<String>,
    year: Option<i32>,
    media_type: String,
    category: String,
    overview: Option<String>,
    rating: Option<f32>,
    genres: Option<Vec<String>>,
    countries: Option<Vec<String>>,
    networks: Option<Vec<String>>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    is_locked: Option<bool>,
    detach_tmdb: Option<bool>,
}

#[derive(Deserialize, Default)]
pub(super) struct UnbindTmdbReq {
    clear_poster: Option<bool>,
    reset_to_staging: Option<bool>,
}

fn clean_opt_text(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn clean_string_list(v: Option<Vec<String>>) -> Vec<String> {
    v.unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 手动维护正式作品元数据，并默认锁定防止被自动刮削覆盖
pub(super) async fn update_media_metadata(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
    Json(payload): Json<UpdateMediaMetadataReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let title = payload.title.trim().to_string();
    if title.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "片名不能为空".into()));
    }
    let media_type = match payload.media_type.trim() {
        "movie" | "tv" => payload.media_type.trim().to_string(),
        _ => return Err((StatusCode::BAD_REQUEST, "媒体类型仅支持 movie 或 tv".into())),
    };
    let category = match payload.category.trim() {
        "电影" | "电视剧" | "动漫" | "纪录片" | "综艺" => {
            payload.category.trim().to_string()
        }
        _ => return Err((StatusCode::BAD_REQUEST, "无效的媒体分类".into())),
    };

    let original_title = clean_opt_text(payload.original_title);
    let overview = clean_opt_text(payload.overview);
    let poster_path = clean_opt_text(payload.poster_path);
    let backdrop_path = clean_opt_text(payload.backdrop_path);
    let rating = payload.rating.unwrap_or(0.0).clamp(0.0, 10.0);
    let genres = clean_string_list(payload.genres);
    let countries = clean_string_list(payload.countries);
    let networks = clean_string_list(payload.networks);
    let is_locked = payload.is_locked.unwrap_or(true);
    let detach_tmdb = payload.detach_tmdb.unwrap_or(false);

    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    sqlx::query(
        r#"
        UPDATE sync_folders
        SET category = $1,
            inferred_media_type = $2,
            parsed_tmdb_id = CASE WHEN $3 THEN NULL ELSE parsed_tmdb_id END,
            is_locked = CASE WHEN $3 OR $4 THEN TRUE ELSE is_locked END,
            updated_at = NOW()
        WHERE work_id = $5
        "#,
    )
    .bind(&category)
    .bind(&media_type)
    .bind(detach_tmdb)
    .bind(is_locked)
    .bind(work_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let updated: Option<i64> = sqlx::query_scalar(
        r#"
        UPDATE media_works
        SET title = $1,
            sort_title = $1,
            original_title = $2,
            year = $3,
            media_type = $4,
            category = $5,
            rating = $6,
            genres = $7,
            countries = $8,
            networks = $9,
            poster_path = $10,
            backdrop_path = $11,
            is_locked = $12,
            tmdb_id = CASE WHEN $13 THEN NULL ELSE tmdb_id END,
            metadata_version = 2,
            metadata_refresh_requested = FALSE,
            updated_at = NOW()
        WHERE id = $14
        RETURNING id
        "#,
    )
    .bind(&title)
    .bind(&original_title)
    .bind(payload.year)
    .bind(&media_type)
    .bind(&category)
    .bind(rating)
    .bind(&genres)
    .bind(&countries)
    .bind(&networks)
    .bind(&poster_path)
    .bind(&backdrop_path)
    .bind(is_locked)
    .bind(detach_tmdb)
    .bind(work_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if updated.is_none() {
        return Err((StatusCode::NOT_FOUND, "作品条目不存在".into()));
    }

    sqlx::query(
        "INSERT INTO media_work_details (work_id, overview) VALUES ($1, $2)
         ON CONFLICT (work_id) DO UPDATE SET overview = EXCLUDED.overview",
    ).bind(work_id).bind(overview).execute(&mut *tx).await.map_err(db_error)?;

    refresh_work_counts(&mut tx, &[work_id]).await.map_err(db_error)?;
    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);
    invalidate_work_image_meta(&state, work_id).await;
    broadcast_work_visibility(&state, work_id, true).await;

    Ok(Json(json!({
        "status": "ok",
        "work_id": work_id,
        "message": "已保存手动维护信息并锁定防覆盖"
    })))
}

/// 取消作品的 TMDB 刮削关联：默认保留在海报墙并转为手动维护；可选退回待处理中间表
pub(super) async fn unbind_media_tmdb(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
    Json(payload): Json<UnbindTmdbReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let clear_poster = payload.clear_poster.unwrap_or(false);
    let reset_to_staging = payload.reset_to_staging.unwrap_or(false);

    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if reset_to_staging {
        let folder_ids: Vec<i64> = sqlx::query_scalar(
            r#"
            UPDATE sync_folders
            SET work_id = NULL,
                parsed_tmdb_id = NULL,
                scrape_state = 'pending',
                match_tier = 0,
                is_locked = FALSE,
                retry_count = 0,
                next_retry_at = NULL,
                conflict_kind = 0, conflict_reason = NULL,
                updated_at = NOW()
            WHERE work_id = $1
            RETURNING id
            "#,
        )
        .bind(work_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let mut browse_changed = false;
        for fid in folder_ids {
            browse_changed |= crate::scraper::browse_tree::remove_browse_leaf(&mut tx, fid)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        refresh_work_counts(&mut tx, &[work_id]).await.map_err(db_error)?;
        tx.commit()
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        if browse_changed {
            state.caches.browse_node_cache.invalidate_all();
        }
        invalidate_admin_stats(&state);
        invalidate_work_image_meta(&state, work_id).await;
        broadcast_work_visibility(&state, work_id, false).await;

        return Ok(Json(json!({
            "status": "ok",
            "reset_to_staging": true,
            "message": "已取消刮削并将关联目录退回待处理中间表"
        })));
    }

    sqlx::query(
        r#"
        UPDATE sync_folders
        SET parsed_tmdb_id = NULL,
            is_locked = TRUE,
            scrape_state = 'verified',
            match_tier = 0,
            conflict_kind = 0, conflict_reason = NULL,
            updated_at = NOW()
        WHERE work_id = $1
        "#,
    )
    .bind(work_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let previous_work: Option<(String, Option<i32>, Option<i32>, String, Option<String>)> = sqlx::query_as(
        "SELECT media_type, tmdb_id, year, title, original_title FROM media_works WHERE id = $1",
    )
    .bind(work_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let updated: Option<i64> = sqlx::query_scalar(
        r#"
        UPDATE media_works
        SET tmdb_id = NULL,
            is_locked = TRUE,
            metadata_version = 2,
            metadata_refresh_requested = FALSE,
            poster_path = CASE WHEN $2 THEN NULL ELSE poster_path END,
            backdrop_path = CASE WHEN $2 THEN NULL ELSE backdrop_path END,
            updated_at = NOW()
        WHERE id = $1
        RETURNING id
        "#,
    )
    .bind(work_id)
    .bind(clear_poster)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if updated.is_none() {
        return Err((StatusCode::NOT_FOUND, "作品条目不存在".into()));
    }

    refresh_work_counts(&mut tx, &[work_id]).await.map_err(db_error)?;
    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if let Some((media_type, old_tmdb_id, year, title, original_title)) = previous_work {
        crate::scraper::invalidate_reusable_work(
            &state,
            &media_type,
            old_tmdb_id,
            year,
            &title,
            original_title.as_deref(),
        )
        .await;
    }

    invalidate_admin_stats(&state);
    invalidate_work_image_meta(&state, work_id).await;
    broadcast_work_visibility(&state, work_id, true).await;

    Ok(Json(json!({
        "status": "ok",
        "reset_to_staging": false,
        "message": "已取消 TMDB 刮削关联并转为手动维护（保留在海报墙）"
    })))
}

/// 将已合并在多目录作品中的某个物理目录拆分为独立的手动维护作品（保留在海报墙）
pub(super) async fn split_folder_to_new_work(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    #[derive(sqlx::FromRow)]
    struct FolderSplitSource {
        work_id: Option<i64>,
        clean_title: String,
        year: Option<i32>,
        inferred_media_type: String,
        category: String,
    }

    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let src: Option<FolderSplitSource> = sqlx::query_as(
        "SELECT work_id, clean_title, year::int4, inferred_media_type, category FROM sync_folders WHERE id = $1 FOR UPDATE",
    )
    .bind(folder_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let Some(src) = src else {
        return Err((StatusCode::NOT_FOUND, "物理目录不存在".into()));
    };
    let Some(old_work_id) = src.work_id else {
        return Err((StatusCode::BAD_REQUEST, "该目录尚未关联正式作品".into()));
    };

    let sibling_count: i64 = sqlx::query_scalar(
        "SELECT COALESCE((SELECT active_folder_count::bigint FROM media_works WHERE id = $1), 0)",
    )
    .bind(old_work_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if sibling_count <= 1 {
        return Err((
            StatusCode::BAD_REQUEST,
            "当前作品仅关联这一个目录，无需拆分；可直接「取消 TMDB 刮削」或「编辑信息」".into(),
        ));
    }

    let new_work_id: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO media_works (media_type, tmdb_id, title, sort_title, year, category, is_locked, metadata_version)
        VALUES ($1, NULL, $2, $2, $3, $4, TRUE, 2)
        RETURNING id
        "#,
    )
    .bind(&src.inferred_media_type)
    .bind(&src.clean_title)
    .bind(src.year)
    .bind(&src.category)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    sqlx::query(
        r#"
        UPDATE sync_folders
        SET work_id = $1,
            match_tier = 0,
            parsed_tmdb_id = NULL,
            scrape_state = 'verified',
            conflict_kind = 0, conflict_reason = NULL,
            is_locked = TRUE,
            updated_at = NOW()
        WHERE id = $2
        "#,
    )
    .bind(new_work_id)
    .bind(folder_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    refresh_work_counts(&mut tx, &[old_work_id, new_work_id]).await.map_err(db_error)?;
    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);
    invalidate_work_image_meta(&state, old_work_id).await;
    invalidate_work_image_meta(&state, new_work_id).await;
    broadcast_work_visibility(&state, old_work_id, true).await;
    broadcast_work_visibility(&state, new_work_id, true).await;

    Ok(Json(json!({
        "status": "ok",
        "old_work_id": old_work_id,
        "new_work_id": new_work_id,
        "message": "已将该目录拆分为独立手动维护条目并保留在海报墙"
    })))
}

/// 单部作品立即刷新分集/季元数据
pub(super) async fn scrape_one_now(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    sqlx::query("UPDATE work_seasons SET scrape_attempts = 0 WHERE work_id = $1")
        .bind(work_id)
        .execute(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    scrape_work_seasons_by_id(&state, work_id, true)
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                format!("作品分集刮削失败: {:#}", e),
            )
        })?;

    invalidate_admin_stats(&state);
    invalidate_work_image_meta(&state, work_id).await;
    broadcast_work_visibility(&state, work_id, true).await;

    Ok(Json(
        json!({ "status": "ok", "message": "作品及分集元数据刷新成功" }),
    ))
}

#[derive(Deserialize)]
pub(super) struct ToggleIgnoreReq {
    ignore: bool,
}

/// 屏蔽或恢复整部作品关联的所有物理目录
pub(super) async fn toggle_ignore_media(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
    Json(payload): Json<ToggleIgnoreReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("UPDATE sync_folders SET is_ignored = $1, updated_at = NOW() WHERE work_id = $2")
        .bind(payload.ignore)
        .bind(work_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    refresh_work_counts(&mut tx, &[work_id]).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;

    invalidate_admin_stats(&state);
    invalidate_work_image_meta(&state, work_id).await;
    broadcast_work_visibility(&state, work_id, !payload.ignore).await;

    Ok(Json(json!({
        "status": "ok",
        "message": if payload.ignore { "已屏蔽该作品关联目录，后续同步将自动跳过" } else { "已恢复显示到媒体库" }
    })))
}

// =========================================================================
// 多版本权重调整 (目录级 priority_boost / 单集文件级 priority_override)
// =========================================================================

#[derive(Deserialize)]
pub(super) struct FolderPriorityReq {
    priority_boost: i32,
}

pub(super) async fn update_folder_priority(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
    Json(payload): Json<FolderPriorityReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let res = sqlx::query(
        "UPDATE sync_folders SET priority_boost = $1, updated_at = NOW() WHERE id = $2",
    )
    .bind(payload.priority_boost)
    .bind(folder_id)
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if res.rows_affected() == 0 {
        return Err((StatusCode::NOT_FOUND, "物理目录不存在".into()));
    }

    Ok(Json(json!({
        "status": "ok",
        "message": format!("已将目录权重加成调整为 {}", payload.priority_boost)
    })))
}

#[derive(Deserialize)]
pub(super) struct FilePriorityReq {
    priority_override: Option<i32>,
}

pub(super) async fn update_file_priority(
    State(state): State<Arc<AppState>>,
    Path(file_id): Path<i64>,
    Json(payload): Json<FilePriorityReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let res = sqlx::query("UPDATE sync_files SET priority_override = $1::int4 WHERE id = $2")
        .bind(payload.priority_override)
        .bind(file_id)
        .execute(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if res.rows_affected() == 0 {
        return Err((StatusCode::NOT_FOUND, "物理文件不存在".into()));
    }

    Ok(Json(json!({
        "status": "ok",
        "message": match payload.priority_override {
            Some(v) => format!("已将该版本文件覆盖权重设为 {}", v),
            None => "已恢复默认自动权重计算".to_string(),
        }
    })))
}

#[derive(Deserialize)]
pub(super) struct UpdateFileEpisodeReq {
    season_number: i32,
    episode_number: i32,
    episode_title: Option<String>,
    convert_to_tv: Option<bool>,
}

/// 手动修正单个物理文件的季/集号（及可选单集标题），多集时自动切换作品为剧集并锁定
pub(super) async fn update_file_episode(
    State(state): State<Arc<AppState>>,
    Path(file_id): Path<i64>,
    Json(payload): Json<UpdateFileEpisodeReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if payload.season_number < 0 || payload.episode_number < 1 {
        return Err((
            StatusCode::BAD_REQUEST,
            "季号必须 >= 0，集号必须 >= 1".into(),
        ));
    }
    let ep_title = clean_opt_text(payload.episode_title);

    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let work_id: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT f.work_id
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE sf.id = $1
        "#,
    )
    .bind(file_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .flatten();

    let Some(work_id) = work_id else {
        return Err((StatusCode::NOT_FOUND, "物理文件不存在或尚未关联正式作品".into()));
    };

    sqlx::query("UPDATE sync_files SET season_number = $1::int4, episode_number = $2::int4, flags = flags | $4 WHERE id = $3")
        .bind(payload.season_number)
        .bind(payload.episode_number)
        .bind(file_id)
        .bind(FLAG_MANUAL_OVERRIDE)
        .execute(&mut *tx)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if let Some(ref title) = ep_title {
        sqlx::query(
            r#"
            INSERT INTO work_episodes (work_id, season_number, episode_number, title)
            VALUES ($1, $2::int4, $3::int4, $4)
            ON CONFLICT (work_id, season_number, episode_number) DO UPDATE
            SET title = EXCLUDED.title
            "#,
        )
        .bind(work_id)
        .bind(payload.season_number)
        .bind(payload.episode_number)
        .bind(title)
        .execute(&mut *tx)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    let distinct_ep_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(DISTINCT (sf.season_number, sf.episode_number))
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE f.work_id = $1 AND f.is_ignored = FALSE
        "#,
    )
    .bind(work_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let should_tv = payload.convert_to_tv.unwrap_or(distinct_ep_count > 1);
    if should_tv {
        sqlx::query(
            r#"
            UPDATE media_works
            SET media_type = 'tv',
                is_locked = TRUE,
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(work_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);
    broadcast_work_visibility(&state, work_id, true).await;

    Ok(Json(json!({
        "status": "ok",
        "work_id": work_id,
        "season_number": payload.season_number,
        "episode_number": payload.episode_number,
        "converted_to_tv": should_tv,
        "message": format!(
            "已将文件归入 S{:02}E{:02}{}",
            payload.season_number,
            payload.episode_number,
            if should_tv { "（已切换为剧集并锁定）" } else { "" }
        )
    })))
}

#[derive(Deserialize)]
pub(super) struct SplitWorkEpisodesReq {
    file_ids: Vec<i64>,
    season_number: Option<i32>,
    start_episode: Option<i32>,
}

/// 将误合并为“同集多版本”的多个文件按顺序拆分为连续剧集（如上下集 -> S01E01, S01E02）
pub(super) async fn split_work_group_to_episodes(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
    Json(payload): Json<SplitWorkEpisodesReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if payload.file_ids.len() < 2 {
        return Err((StatusCode::BAD_REQUEST, "至少需要选择 2 个文件才能拆分为多集".into()));
    }
    let season_number = payload.season_number.unwrap_or(1);
    let start_episode = payload.start_episode.unwrap_or(1);
    if season_number < 0 || start_episode < 1 {
        return Err((StatusCode::BAD_REQUEST, "季号必须 >= 0，起始集号必须 >= 1".into()));
    }

    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let valid_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE f.work_id = $1 AND sf.id = ANY($2)
        "#,
    )
    .bind(work_id)
    .bind(&payload.file_ids)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if valid_count != payload.file_ids.len() as i64 {
        return Err((StatusCode::BAD_REQUEST, "部分文件不属于当前作品".into()));
    }

    for (idx, fid) in payload.file_ids.iter().enumerate() {
        let ep_num = start_episode + idx as i32;
        sqlx::query("UPDATE sync_files SET season_number = $1::int4, episode_number = $2::int4, flags = flags | $4 WHERE id = $3")
            .bind(season_number)
            .bind(ep_num)
            .bind(*fid)
            .bind(FLAG_MANUAL_OVERRIDE)
            .execute(&mut *tx)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    sqlx::query(
        r#"
        UPDATE media_works
        SET media_type = 'tv',
            is_locked = TRUE,
            updated_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(work_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);
    broadcast_work_visibility(&state, work_id, true).await;

    let end_ep = start_episode + payload.file_ids.len() as i32 - 1;
    Ok(Json(json!({
        "status": "ok",
        "message": format!(
            "已将 {} 个文件拆分为 S{:02}E{:02}-E{:02}，并切换为剧集模式",
            payload.file_ids.len(),
            season_number,
            start_episode,
            end_ep
        )
    })))
}

#[derive(sqlx::FromRow)]
struct ReparseFileRow {
    file_id: i64,
    folder_id: i64,
    file_name: String,
    alist_path: String,
    container: String,
    season_number: i32,
    episode_number: i32,
    version_tag: String,
    priority_score: i32,
}

/// 预览对当前作品关联物理文件的 STRM 重新解析结果（不写入数据库）
pub(super) async fn preview_reparse_media_strm(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let work: Option<(String, String)> =
        sqlx::query_as("SELECT title, media_type FROM media_works WHERE id = $1")
            .bind(work_id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let Some((work_title, current_media_type)) = work else {
        return Err((StatusCode::NOT_FOUND, "作品不存在".into()));
    };

    let rows: Vec<ReparseFileRow> = sqlx::query_as(
        r#"
        SELECT sf.id AS file_id, sf.folder_id, sf.file_name, regexp_replace('/' || concat_ws('/', CASE WHEN left(sf.sub_dir, 1) <> '/' THEN NULLIF(trim(both '/' from regexp_replace(f.root_dir, '^(.*)::.*$', chr(92) || '1')), '') END, NULLIF(trim(both '/' from sf.sub_dir), ''), sf.file_name), '/+', '/', 'g') AS alist_path, sf.container,
               sf.season_number::int4, sf.episode_number::int4, sf.version_tag, sf.priority_score::int4
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE f.work_id = $1 AND f.is_ignored = FALSE
        ORDER BY sf.folder_id ASC, sf.file_name ASC, sf.id ASC
        "#,
    )
    .bind(work_id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut folder_counts: std::collections::HashMap<i64, usize> = std::collections::HashMap::new();
    for r in &rows {
        *folder_counts.entry(r.folder_id).or_insert(0) += 1;
    }

    let mut distinct_proposed = std::collections::HashSet::new();
    let mut changed_count = 0usize;
    let mut items = Vec::with_capacity(rows.len());

    for r in rows {
        let f_count = folder_counts.get(&r.folder_id).copied().unwrap_or(1);
        let sug = crate::sync::parser::reparse_file_for_manual_preview(
            &r.alist_path,
            &r.file_name,
            &r.container,
            &work_title,
            f_count,
        );
        distinct_proposed.insert((sug.season_number, sug.episode_number));
        let changed = r.season_number != sug.season_number
            || r.episode_number != sug.episode_number
            || r.version_tag != sug.version_tag
            || r.priority_score != sug.priority_score;
        if changed {
            changed_count += 1;
        }
        items.push(json!({
            "file_id": r.file_id,
            "folder_id": r.folder_id,
            "file_name": r.file_name,
            "alist_path": r.alist_path,
            "current": {
                "season_number": r.season_number,
                "episode_number": r.episode_number,
                "version_tag": r.version_tag,
                "priority_score": r.priority_score,
            },
            "proposed": sug,
            "changed": changed,
        }));
    }

    let suggested_media_type = if distinct_proposed.len() > 1 {
        "tv"
    } else {
        current_media_type.as_str()
    };

    Ok(Json(json!({
        "work_id": work_id,
        "current_media_type": current_media_type,
        "suggested_media_type": suggested_media_type,
        "changed_count": changed_count,
        "items": items,
    })))
}

#[derive(Deserialize)]
pub(super) struct ApplyReparseItem {
    file_id: i64,
    season_number: i32,
    episode_number: i32,
    version_tag: Option<String>,
    priority_score: Option<i32>,
}

#[derive(Deserialize)]
pub(super) struct ApplyReparseReq {
    convert_to_tv: Option<bool>,
    items: Vec<ApplyReparseItem>,
}

/// 确认实施手动 STRM 重新解析结果
pub(super) async fn apply_reparse_media_strm(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
    Json(payload): Json<ApplyReparseReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if payload.items.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "未提交任何需要应用的文件项".into()));
    }
    for item in &payload.items {
        if item.season_number < 0 || item.episode_number < 1 {
            return Err((
                StatusCode::BAD_REQUEST,
                "季号必须 >= 0，集号必须 >= 1".into(),
            ));
        }
    }

    let file_ids: Vec<i64> = payload.items.iter().map(|i| i.file_id).collect();
    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let valid_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE f.work_id = $1 AND sf.id = ANY($2)
        "#,
    )
    .bind(work_id)
    .bind(&file_ids)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if valid_count != file_ids.len() as i64 {
        return Err((StatusCode::BAD_REQUEST, "部分文件不属于当前作品或存在重复项".into()));
    }

    for item in &payload.items {
        let vtag = item
            .version_tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        sqlx::query(
            r#"
            UPDATE sync_files
            SET season_number = $1::int4,
                episode_number = $2::int4,
                version_tag = COALESCE($3, version_tag),
                priority_score = COALESCE($4::int4, priority_score),
                version_flags = COALESCE($6, version_flags)
            WHERE id = $5
            "#,
        )
        .bind(item.season_number)
        .bind(item.episode_number)
        .bind(vtag)
        .bind(item.priority_score)
        .bind(item.file_id)
        .bind(vtag.map(encode_version_flags))
        .execute(&mut *tx)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    let distinct_ep_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(DISTINCT (sf.season_number, sf.episode_number))
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        WHERE f.work_id = $1 AND f.is_ignored = FALSE
        "#,
    )
    .bind(work_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let should_tv = payload.convert_to_tv.unwrap_or(distinct_ep_count > 1);
    if should_tv {
        sqlx::query(
            r#"
            UPDATE media_works
            SET media_type = 'tv',
                is_locked = TRUE,
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(work_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    refresh_work_counts(&mut tx, &[work_id]).await.map_err(db_error)?;
    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);
    broadcast_work_visibility(&state, work_id, true).await;

    Ok(Json(json!({
        "status": "ok",
        "updated_count": payload.items.len(),
        "converted_to_tv": should_tv,
        "message": format!(
            "已应用 {} 个文件的 STRM 重新解析结果{}",
            payload.items.len(),
            if should_tv { "（已切换为剧集并锁定）" } else { "" }
        )
    })))
}

// =========================================================================
// Staging 中间表管理工作台 (`sync_folders`: pending / conflict / failed / ignored)
// =========================================================================

#[derive(Deserialize, Default)]
pub(super) struct StagingFoldersQuery {
    scrape_state: Option<String>,
    is_ignored: Option<bool>,
    category: Option<String>,
    keyword: Option<String>,
    reason_kind: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct StagingFolderRow {
    id: i64,
    folder_path: String,
    parsed_title: String,
    parsed_year: Option<i32>,
    hint_tmdb_id: Option<i32>,
    media_type: String,
    category: String,
    scrape_state: String,
    conflict_reason: Option<String>,
    parse_reason: Option<String>,
    conflict_kind: i16,
    external_id_conflict: bool,
    episodes_unresolved: bool,
    is_browse_folder: bool,
    retry_count: i32,
    next_retry_at: Option<chrono::DateTime<chrono::Utc>>,
    is_locked: bool,
    is_ignored: bool,
    priority_boost: i32,
    work_id: Option<i64>,
    work_title: Option<String>,
    file_count: i64,
    updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(sqlx::FromRow)]
struct StagingStateCounts {
    scrape_state: String,
    count: i64,
    reasons: Value,
}

pub(super) async fn list_staging_folders(
    State(state): State<Arc<AppState>>,
    Query(q): Query<StagingFoldersQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let limit = q.limit.unwrap_or(30).clamp(1, 200);
    let offset = q.offset.unwrap_or(0).max(0);
    let ignored_filter = q.is_ignored.unwrap_or(false);
    let state_filter = q
        .scrape_state
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
        .map(str::to_string);
    let kw_raw = q
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let reason_kind = q
        .reason_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let category = q.category.filter(|category| !category.is_empty());
    let mut sql = DynSql::new(
        "WITH filtered AS (
           SELECT f.id, f.root_dir AS folder_path, f.clean_title AS parsed_title,
                  f.year::int4 AS parsed_year, f.parsed_tmdb_id AS hint_tmdb_id,
                  f.inferred_media_type AS media_type, f.category, f.scrape_state,
                  COALESCE(f.conflict_reason, f.parse_reason) AS conflict_reason,
                  f.parse_reason, f.conflict_kind, f.external_id_conflict, f.episodes_unresolved,
                  (f.match_tier = 4 AND w.category IS NOT DISTINCT FROM '网盘目录') AS is_browse_folder,
                  f.retry_count::int4, f.next_retry_at, f.is_locked, f.is_ignored, f.priority_boost,
                  f.work_id, w.title AS work_title, f.file_count::bigint, f.updated_at,
                  COUNT(*) OVER() AS total_count,
                  row_number() OVER (ORDER BY f.updated_at DESC, f.id DESC) AS row_index
           FROM sync_folders f LEFT JOIN media_works w ON w.id = f.work_id
           WHERE f.is_ignored = $1"
    );
    sql.bind(ignored_filter)?;
    for (column, value) in [("category", &category), ("scrape_state", &state_filter)] {
        if column == "scrape_state" && value.as_deref() == Some("pending") {
            sql.push(" AND f.scrape_state IN ('pending', 'pending_classify')");
        } else if let Some(value) = value {
            let param = sql.bind(value.clone())?;
            sql.push(&format!(" AND f.{column} = {param}"));
        }
    }
    if let Some(keyword) = kw_raw {
        if keyword.starts_with('/') {
            let relative = keyword.trim_start_matches('/');
            if !relative.is_empty() {
                let absolute = sql.bind(format!("/{}%", escape_like(relative)))?;
                let relative = sql.bind(format!("{}%", escape_like(relative)))?;
                sql.push(&format!(
                    r" AND f.id IN (
                         SELECT id FROM sync_folders WHERE root_dir LIKE {absolute} ESCAPE '\'
                         UNION ALL
                         SELECT id FROM sync_folders WHERE root_dir LIKE {relative} ESCAPE '\'
                         UNION ALL
                         SELECT folder_id FROM sync_dirs WHERE sub_dir LIKE {absolute} ESCAPE '\'
                     )"
                ));
            }
        } else {
            let pattern = sql.bind(format!("%{}%", escape_like(keyword)))?;
            sql.push(&format!(r" AND (f.clean_title ILIKE {pattern} ESCAPE '\'"));
            if let Ok(id) = keyword.parse::<i32>() {
                let param = sql.bind(id)?;
                sql.push(&format!(" OR f.parsed_tmdb_id = {param}"));
            }
            sql.push(")");
        }
    }
    sql.push(match reason_kind.as_deref() {
        None => "",
        Some("type_conflict") => " AND f.conflict_kind = 1",
        Some("title_conflict") => " AND f.conflict_kind = 2",
        Some("year_conflict") => " AND f.conflict_kind = 3",
        Some("parse_reason") => " AND f.parse_reason IS NOT NULL",
        Some("external_id_conflict") => " AND f.external_id_conflict",
        Some("has_hint") => " AND f.parsed_tmdb_id IS NOT NULL",
        Some("no_hint") => " AND f.parsed_tmdb_id IS NULL",
        Some("no_reason") => " AND COALESCE(f.conflict_reason, f.parse_reason) IS NULL AND NOT f.external_id_conflict",
        Some(_) => " AND FALSE",
    });
    let (items, total) = fetch_page::<StagingFolderRow>(&state.db, sql, limit, offset).await?;

    let key = format!("staging_states:{ignored_filter}:{category:?}");
    let stats = state.caches.admin_stats_cache.try_get_with(key, async {
        let use_snapshot = !ignored_filter && category.is_none();
        let rows: Vec<StagingStateCounts> = sqlx::query_as(
            "SELECT CASE WHEN scrape_state='pending_classify' THEN 'pending' ELSE scrape_state END AS scrape_state,
                    COUNT(*) AS count,
                    jsonb_build_object(
                        'type_conflict', COUNT(*) FILTER (WHERE conflict_kind = 1),
                        'title_conflict', COUNT(*) FILTER (WHERE conflict_kind = 2),
                        'year_conflict', COUNT(*) FILTER (WHERE conflict_kind = 3),
                        'parse_reason', COUNT(*) FILTER (WHERE parse_reason IS NOT NULL),
                        'external_id_conflict', COUNT(*) FILTER (WHERE external_id_conflict),
                        'has_hint', COUNT(*) FILTER (WHERE parsed_tmdb_id IS NOT NULL),
                        'no_hint', COUNT(*) FILTER (WHERE parsed_tmdb_id IS NULL),
                        'no_reason', COUNT(*) FILTER (WHERE COALESCE(conflict_reason, parse_reason) IS NULL AND NOT external_id_conflict)
                    ) AS reasons
             FROM sync_folders
             WHERE is_ignored = $1 AND ($2::text IS NULL OR category = $2)
               AND (NOT $3 OR scrape_state NOT IN ('verified', 'local_verified', 'pending', 'pending_classify'))
             GROUP BY 1"
        ).bind(ignored_filter).bind(&category).bind(use_snapshot).fetch_all(&state.db).await?;
        let mut counts: std::collections::HashMap<_, _> =
            rows.iter().map(|row| (row.scrape_state.clone(), row.count)).collect();
        if use_snapshot {
            let snapshot: Vec<(String, i64)> = sqlx::query_as(
                "SELECT s.state, s.count FROM stats_snapshot
                 CROSS JOIN LATERAL (VALUES ('verified', verified_folders),
                    ('local_verified', local_verified_folders), ('pending', pending_folders),
                    ('conflict', conflict_folders), ('failed', failed_folders), ('no_match', no_match_folders)
                 ) s(state, count) WHERE id = 1"
            ).fetch_all(&state.db).await?;
            for (status, count) in snapshot {
                if count > 0 {
                    counts.insert(status, count);
                } else {
                    counts.remove(&status);
                }
            }
        }
        let reasons: std::collections::HashMap<_, _> =
            rows.into_iter().map(|row| (row.scrape_state, row.reasons)).collect();
        Ok::<_, sqlx::Error>(json!({ "counts": counts, "reasons": reasons }))
    }).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let reason_counts = match state_filter.as_deref() {
        Some(status @ ("conflict" | "failed" | "no_match")) => stats["reasons"].get(status).cloned()
            .unwrap_or_else(|| json!({
                "type_conflict": 0, "title_conflict": 0, "year_conflict": 0,
                "parse_reason": 0, "external_id_conflict": 0,
                "has_hint": 0, "no_hint": 0, "no_reason": 0
            })),
        _ => Value::Null,
    };

    Ok(Json(json!({
        "items": items,
        "total": total,
        "reason_counts": reason_counts,
        "state_counts": stats["counts"],
    })))
}

#[derive(Serialize, sqlx::FromRow)]
struct StagingFileRow {
    id: i64,
    file_name: String,
    alist_path: String,
    season_number: i32,
    episode_number: i32,
    version_tag: String,
    container: String,
    file_size_bytes: Option<i64>,
    subtitles: Vec<String>,
}

pub(super) async fn list_staging_folder_files(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let files: Vec<StagingFileRow> = sqlx::query_as(
        r#"
        SELECT sf.id, sf.file_name, regexp_replace('/' || concat_ws('/', CASE WHEN left(sf.sub_dir, 1) <> '/' THEN NULLIF(trim(both '/' from regexp_replace(f.root_dir, '^(.*)::.*$', chr(92) || '1')), '') END, NULLIF(trim(both '/' from sf.sub_dir), ''), sf.file_name), '/+', '/', 'g') AS alist_path,
               sf.season_number::int4, sf.episode_number::int4, sf.version_tag, sf.container, sf.file_size_bytes, sf.subtitles
        FROM sync_files sf JOIN sync_folders f ON f.id = sf.folder_id
        WHERE sf.folder_id = $1
        ORDER BY sf.season_number ASC, sf.episode_number ASC, sf.id ASC
        LIMIT 500
        "#,
    )
    .bind(folder_id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(json!({ "files": files })))
}

pub(super) async fn scrape_staging_folder(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let (needs_classify, blocked): (bool, bool) = sqlx::query_as(
        "SELECT scrape_state = 'pending_classify' OR
                (work_id IS NULL AND NOT episodes_unresolved AND parse_reason IS NOT DISTINCT FROM '目录形态待定性'),
                is_ignored OR is_locked OR work_id IS NOT NULL
         FROM sync_folders WHERE id = $1 FOR UPDATE",
    ).bind(folder_id).fetch_optional(&mut *tx).await.map_err(db_error)?
        .ok_or((StatusCode::NOT_FOUND, "目录不存在".into()))?;
    if needs_classify {
        let cfg = state.config.load();
        if !cfg.scraper_llm_enabled {
            return Err((StatusCode::BAD_REQUEST, "该目录待定性，请先在设置中开启 LLM 辅助识别".into()));
        }
        if blocked {
            return Err((StatusCode::CONFLICT, "目录已忽略、锁定或绑定，无法提交定性".into()));
        }
        if cfg.scraper_llm_api_base_url.trim().is_empty() || cfg.scraper_llm_model.trim().is_empty() {
            return Err((StatusCode::BAD_REQUEST, "请先在设置中配置 LLM API 地址和模型".into()));
        }
        sqlx::query("UPDATE sync_folders SET scrape_state = 'pending_classify', next_retry_at = NULL WHERE id = $1")
            .bind(folder_id).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        state.scraper.runtime.request_classification(folder_id);
        clear_admin_caches(&state);
        return Ok(Json(json!({
            "status": "queued", "scrape_state": "pending_classify",
            "message": "已加入后台目录定性队列"
        })));
    }
    sqlx::query(
        "UPDATE sync_folders SET scrape_state = 'pending', match_tier = CASE WHEN work_id IS NULL THEN 0 ELSE match_tier END, is_locked = FALSE, retry_count = 0, next_retry_at = NULL, conflict_kind = 0, conflict_reason = NULL WHERE id = $1",
    )
    .bind(folder_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;

    scrape_single_folder(&state, folder_id)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, format!("目录刮削失败: {:#}", e)))?;

    let state_after: Option<(String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT scrape_state, conflict_reason, work_id FROM sync_folders WHERE id = $1",
    )
    .bind(folder_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);

    let (scrape_state, conflict_reason, work_id) =
        state_after.unwrap_or(("pending".into(), None, None));
    Ok(Json(json!({
        "status": "ok",
        "scrape_state": scrape_state,
        "conflict_reason": conflict_reason,
        "work_id": work_id,
        "message": match scrape_state.as_str() {
            "verified" => "刮削并通过四维校验，已自动入库正式作品表".to_string(),
            "conflict" => format!("刮削存在校验冲突：{}", conflict_reason.unwrap_or_default()),
            _ => "刮削执行完成，请查看最新状态".to_string(),
        }
    })))
}

/// 人工裁决 / 绑定 TMDB ID / 无 TMDB 直接发布到正式作品库
pub(super) async fn promote_staging_folder(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
    Json(payload): Json<BindTmdbReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    crate::scraper::resolver::ensure_quick_publish_allowed(
        &mut *state.db.acquire().await.map_err(db_error)?, folder_id,
    ).await.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    let work_id = promote_folder_manually(
        &state,
        folder_id,
        payload.tmdb_id,
        payload.media_type.as_deref(),
        true,
    )
    .await
    .map_err(|e| (StatusCode::BAD_GATEWAY, format!("手动发布失败: {:#}", e)))?;

    invalidate_admin_stats(&state);
    invalidate_work_image_meta(&state, work_id).await;
    broadcast_work_visibility(&state, work_id, true).await;

    Ok(Json(json!({
        "status": "ok",
        "work_id": work_id,
        "message": if payload.tmdb_id.is_some() {
            "已绑定 TMDB ID 并直接发布至正式作品库"
        } else {
            "已作为自定义条目直接发布至正式作品库"
        }
    })))
}

pub(super) async fn toggle_ignore_staging_folder(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
    Json(payload): Json<ToggleIgnoreReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let row: Option<(Option<i64>, i16, String, i32)> = sqlx::query_as(
        "SELECT work_id, match_tier, root_dir, file_count FROM sync_folders WHERE id = $1 FOR UPDATE",
    )
    .bind(folder_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((linked_work, match_tier, root_dir, file_count)) = row else {
        tx.rollback().await.ok();
        return Err((StatusCode::NOT_FOUND, "目录不存在".into()));
    };

    let mut browse_changed = false;
    let mut requeue_folder = false;
    if payload.ignore {
        sqlx::query(
            "UPDATE sync_folders
             SET is_ignored = TRUE,
                 work_id = CASE WHEN match_tier = 4 THEN NULL ELSE work_id END,
                 scrape_state = CASE WHEN match_tier = 4 THEN 'pending' ELSE scrape_state END,
                 match_tier = CASE WHEN match_tier = 4 THEN 0 ELSE match_tier END,
                 is_locked = CASE WHEN match_tier = 4 THEN FALSE ELSE is_locked END,
                 updated_at = NOW()
             WHERE id = $1",
        )
        .bind(folder_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        browse_changed |= crate::scraper::browse_tree::remove_browse_leaf(&mut tx, folder_id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    } else if linked_work.is_none() {
        sqlx::query(
            "UPDATE sync_folders
             SET is_ignored = FALSE,
                 scrape_state = 'pending',
                 match_tier = 0,
                 retry_count = 0,
                 next_retry_at = NULL,
                 conflict_kind = 0,
                 conflict_reason = NULL,
                 updated_at = NOW()
             WHERE id = $1",
        )
        .bind(folder_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        requeue_folder = true;
    } else {
        sqlx::query("UPDATE sync_folders SET is_ignored = FALSE, updated_at = NOW() WHERE id = $1")
            .bind(folder_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        if match_tier == 4 {
            if let Some(wid) = linked_work {
                crate::scraper::browse_tree::upsert_browse_leaf(
                    &mut tx,
                    folder_id,
                    wid,
                    &root_dir,
                    file_count,
                )
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                browse_changed = true;
            }
        }
    }
    if let Some(work_id) = linked_work {
        refresh_work_counts(&mut tx, &[work_id]).await.map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;

    if browse_changed {
        state.caches.browse_node_cache.invalidate_all();
    }
    if requeue_folder {
        let _ = state.scraper.priority_tx.try_send(ScrapeTask::Folder(folder_id));
        state.scraper.runtime.notify_wake();
    }
    invalidate_admin_stats(&state);
    if let Some(work_id) = linked_work {
        invalidate_work_image_meta(&state, work_id).await;
        broadcast_work_visibility(&state, work_id, !payload.ignore).await;
    }

    Ok(Json(json!({
        "status": "ok",
        "message": if payload.ignore { "已屏蔽该物理目录" } else { "已取消屏蔽该物理目录" }
    })))
}

#[derive(Deserialize)]
pub(super) struct BatchScrapeReq {
    folder_ids: Vec<i64>,
}

pub(super) async fn batch_scrape_staging_folders(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<BatchScrapeReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut unique_ids = Vec::with_capacity(payload.folder_ids.len());
    let mut seen = std::collections::HashSet::with_capacity(payload.folder_ids.len());
    for fid in payload.folder_ids {
        if seen.insert(fid) {
            unique_ids.push(fid);
        }
    }
    if unique_ids.is_empty() {
        return Ok(Json(json!({
            "status": "ok",
            "queued": 0,
            "rejected": 0,
            "message": "没有可提交的重刮目录"
        })));
    }

    let eligible_ids: Vec<i64> = sqlx::query_scalar(
        r#"
        UPDATE sync_folders
        SET scrape_state = 'pending',
            match_tier = 0,
            retry_count = 0,
            next_retry_at = NULL,
            conflict_kind = 0,
            conflict_reason = NULL,
            updated_at = NOW()
        WHERE id = ANY($1)
          AND NOT is_locked
          AND NOT is_ignored
          AND work_id IS NULL
          AND scrape_state IN ('pending', 'no_match', 'conflict', 'failed')
          AND (episodes_unresolved OR parse_reason IS DISTINCT FROM '目录形态待定性')
        RETURNING id
        "#,
    )
    .bind(&unique_ids)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;

    let skipped = unique_ids.len() - eligible_ids.len();
    let mut queued = 0;
    let mut rejected = 0;
    for fid in eligible_ids {
        match state.scraper.priority_tx.try_send(ScrapeTask::RetryFolder(fid)) {
            Ok(()) => queued += 1,
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => rejected += 1,
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                return Err((
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("刮削队列已关闭，成功加入 {} 个目录，剩余任务未提交", queued),
                ));
            }
        }
    }
    if queued > 0 {
        state
            .scraper
            .runtime
            .add_batch_items("批量刮削指定目录", queued);
        invalidate_admin_stats(&state);
    }
    Ok(Json(json!({
        "status": if rejected == 0 && skipped == 0 { "ok" } else { "partial" },
        "queued": queued,
        "skipped": skipped,
        "rejected": rejected,
        "message": format!("刮削入队 {queued} 个，跳过待定性等不符合条件的目录 {skipped} 个，队列已满未提交 {rejected} 个")
    })))
}

pub(super) async fn retry_failed_scrapes(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let res = sqlx::query(
        r#"
        UPDATE sync_folders
        SET scrape_state = 'pending',
            match_tier = CASE WHEN work_id IS NULL THEN 0 ELSE match_tier END,
            retry_count = 0,
            next_retry_at = NULL,
            conflict_kind = 0,
            conflict_reason = NULL
        WHERE scrape_state IN ('failed', 'conflict') AND is_locked = FALSE AND is_ignored = FALSE
        "#,
    )
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let reset_count = res.rows_affected();
    if reset_count > 0 {
        state
            .scraper
            .runtime
            .start_batch("重试全部失败/存疑项", reset_count as usize);
    }
    invalidate_admin_stats(&state);

    Ok(Json(json!({
        "status": "ok",
        "reset_count": reset_count,
        "message": format!("已将 {} 个失败/冲突目录重新加入待刮削队列", reset_count)
    })))
}

async fn build_scrape_status_json(state: &AppState) -> Result<Value, (StatusCode, String)> {
    let counts = state.caches.admin_stats_cache.try_get_with("scrape_task_counts".to_string(), async {
        let (pending, classify, refresh): (i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM sync_folders WHERE scrape_state = 'pending' AND NOT is_ignored AND NOT is_locked),
                    (SELECT COUNT(*) FROM sync_folders WHERE scrape_state = 'pending_classify'
                       AND NOT is_ignored AND NOT is_locked AND work_id IS NULL),
                    (SELECT COUNT(*) FROM media_works WHERE NOT is_locked
                       AND tmdb_id IS NOT NULL AND metadata_refresh_requested AND metadata_retry_count < 3)"
        ).fetch_one(&state.db).await?;
        Ok::<_, sqlx::Error>(json!([pending, classify, refresh]))
    }).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let pending_executable = counts[0].as_i64().unwrap_or_default();
    let pending_classify_count = counts[1].as_i64().unwrap_or_default();
    let refresh = counts[2].as_i64().unwrap_or_default();
    let cfg = state.config.load();
    let pending = pending_executable + if cfg.scraper_llm_enabled { pending_classify_count } else { 0 };
    let mut status = state.scraper.runtime.status_json(pending, refresh, cfg.scraper_auto_background);
    status["pending_executable"] = json!(pending_executable);
    status["pending_classify_count"] = json!(pending_classify_count);
    status["llm_enabled"] = json!(cfg.scraper_llm_enabled);
    Ok(status)
}

pub(super) async fn get_scrape_task_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    Ok(Json(build_scrape_status_json(&state).await?))
}

pub(super) async fn pause_scrape_task(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    state.scraper.runtime.pause();
    let mut status = build_scrape_status_json(&state).await?;
    if let Some(obj) = status.as_object_mut() {
        obj.insert("message".to_string(), json!("已暂停刮削任务，当前正在处理的单条请求结束后将停止拉取下一项"));
    }
    Ok(Json(status))
}

pub(super) async fn resume_scrape_task(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    state.scraper.runtime.resume();
    let mut status = build_scrape_status_json(&state).await?;
    if let Some(obj) = status.as_object_mut() {
        obj.insert("message".to_string(), json!("已恢复后台刮削任务"));
    }
    Ok(Json(status))
}

pub(super) async fn cancel_scrape_task(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    state.scraper.runtime.cancel();
    sqlx::query(
        "UPDATE media_works SET metadata_refresh_requested = FALSE WHERE metadata_refresh_requested = TRUE",
    )
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);
    let mut status = build_scrape_status_json(&state).await?;
    if let Some(obj) = status.as_object_mut() {
        obj.insert("message".to_string(), json!("已取消当前刮削队列并停止继续拉取"));
    }
    Ok(Json(status))
}

#[derive(Deserialize)]
pub(super) struct PauseFolderReq {
    paused: bool,
}

#[derive(Deserialize)]
pub(super) struct BatchPauseFoldersReq {
    folder_ids: Vec<i64>,
    paused: bool,
}

/// 将单个待刮削/异常目录移入“暂停刮削”或恢复为“待刮削”
pub(super) async fn toggle_pause_staging_folder(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
    Json(payload): Json<PauseFolderReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let res = if payload.paused {
        sqlx::query(
            r#"
            UPDATE sync_folders
            SET scrape_state = 'paused', updated_at = NOW()
            WHERE id = $1 AND scrape_state <> 'verified'
            "#,
        )
        .bind(folder_id)
        .execute(&state.db)
        .await
    } else {
        sqlx::query(
            r#"
            UPDATE sync_folders
            SET scrape_state = 'pending',
                retry_count = 0,
                next_retry_at = NULL,
                conflict_kind = 0, conflict_reason = NULL,
                updated_at = NOW()
            WHERE id = $1 AND scrape_state = 'paused'
            "#,
        )
        .bind(folder_id)
        .execute(&state.db)
        .await
    }
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if res.rows_affected() == 0 {
        return Err((StatusCode::BAD_REQUEST, "目录不存在或当前状态不支持该操作".into()));
    }

    invalidate_admin_stats(&state);

    Ok(Json(json!({
        "status": "ok",
        "paused": payload.paused,
        "message": if payload.paused {
            "已移入「暂停刮削」，后台不会自动拉取该目录"
        } else {
            "已恢复至「待刮削」队列"
        }
    })))
}

/// 批量将目录移入“暂停刮削”或恢复为“待刮削”
pub(super) async fn batch_pause_staging_folders(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<BatchPauseFoldersReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if payload.folder_ids.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "请至少选择一个目录".into()));
    }

    let res = if payload.paused {
        sqlx::query(
            r#"
            UPDATE sync_folders
            SET scrape_state = 'paused', updated_at = NOW()
            WHERE id = ANY($1) AND scrape_state <> 'verified'
            "#,
        )
        .bind(&payload.folder_ids)
        .execute(&state.db)
        .await
    } else {
        sqlx::query(
            r#"
            UPDATE sync_folders
            SET scrape_state = 'pending',
                retry_count = 0,
                next_retry_at = NULL,
                conflict_kind = 0, conflict_reason = NULL,
                updated_at = NOW()
            WHERE id = ANY($1) AND scrape_state = 'paused'
            "#,
        )
        .bind(&payload.folder_ids)
        .execute(&state.db)
        .await
    }
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let affected = res.rows_affected();
    invalidate_admin_stats(&state);

    Ok(Json(json!({
        "status": "ok",
        "affected": affected,
        "paused": payload.paused,
        "message": if payload.paused {
            format!("已将 {} 个目录移入「暂停刮削」", affected)
        } else {
            format!("已将 {} 个目录恢复至「待刮削」", affected)
        }
    })))
}

// =========================================================================
// 人工干预：外部元数据检索 / 目录绑定 / 本地作品转换 / 分集批量校正
// =========================================================================

#[derive(Deserialize, Default)]
pub(super) struct ScraperSearchQuery {
    source: Option<String>,
    query: Option<String>,
    year: Option<i32>,
    media_type: Option<String>,
}

/// 外部元数据检索（TMDB / 豆瓣 / Bangumi），供人工绑定使用
pub(super) async fn search_scraper_candidates(
    State(state): State<Arc<AppState>>,
    Query(q): Query<ScraperSearchQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let source = q.source.as_deref().map(str::trim).unwrap_or("");
    if source.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "source 不能为空".into()));
    }
    let query = q.query.as_deref().map(str::trim).unwrap_or("");
    if query.is_empty() {
        return Ok(Json(json!({ "status": "ok", "items": [] })));
    }
    let media_type = q
        .media_type
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());

    let items = crate::scraper::resolver::search_external_candidates(
        &state, source, query, q.year, media_type,
    )
    .await
    .map_err(|e| (StatusCode::BAD_REQUEST, format!("{e:#}")))?;

    Ok(Json(json!({ "status": "ok", "items": items })))
}

#[derive(Deserialize)]
pub(super) struct BindExternalReq {
    source: String,
    external_id: String,
    media_type: Option<String>,
    #[serde(default)]
    remember_rule: bool,
}

/// 将待处理目录人工绑定到指定外部条目
pub(super) async fn bind_folder_external(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
    Json(payload): Json<BindExternalReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let work_id = crate::scraper::resolver::bind_folder_to_external(
        &state,
        folder_id,
        payload.source.trim(),
        payload.external_id.trim(),
        payload.media_type.as_deref().map(str::trim).filter(|t| !t.is_empty()),
        payload.remember_rule,
    )
    .await
    .map_err(|e| (StatusCode::BAD_REQUEST, format!("{e:#}")))?;

    invalidate_admin_stats(&state);
    broadcast_work_visibility(&state, work_id, true).await;

    Ok(Json(json!({
        "status": "ok",
        "folder_id": folder_id,
        "work_id": work_id,
        "message": "已绑定外部条目并完成刮削"
    })))
}

/// 将待处理目录转换为本地作品（不走任何外部 API）
pub(super) async fn convert_folder_local(
    State(state): State<Arc<AppState>>,
    Path(folder_id): Path<i64>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let work_id = crate::scraper::resolver::convert_folder_to_local_work(&state, folder_id)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("{e:#}")))?;

    invalidate_admin_stats(&state);
    broadcast_work_visibility(&state, work_id, true).await;

    Ok(Json(json!({
        "status": "ok",
        "folder_id": folder_id,
        "work_id": work_id,
        "message": "已转换为本地作品"
    })))
}

#[derive(Deserialize)]
pub(super) struct BatchConvertLocalReq {
    folder_ids: Vec<i64>,
}

/// 批量将待处理目录转换为本地作品
pub(super) async fn batch_convert_folders_local(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<BatchConvertLocalReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if payload.folder_ids.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "请至少选择一个目录".into()));
    }
    let mut converted_count = 0i64;
    let mut failed_ids = Vec::new();
    let mut errors = Vec::new();
    for folder_id in payload.folder_ids {
        match crate::scraper::resolver::convert_folder_to_local_work(&state, folder_id).await {
            Ok(work_id) => {
                converted_count += 1;
                broadcast_work_visibility(&state, work_id, true).await;
            }
            Err(e) => {
                tracing::warn!("目录 {folder_id} 转换为本地作品失败: {e:#}");
                failed_ids.push(folder_id);
                errors.push(format!("目录 {folder_id}：{e:#}"));
            }
        }
    }
    invalidate_admin_stats(&state);

    Ok(Json(json!({
        "status": "ok",
        "converted_count": converted_count,
        "failed_ids": failed_ids,
        "errors": errors
    })))
}

#[derive(Deserialize, Default)]
pub(super) struct BatchAdjustEpisodesReq {
    folder_id: Option<i64>,
    season_override: Option<i32>,
    episode_offset: Option<i32>,
    #[serde(default)]
    remember_rule: bool,
    #[serde(default)]
    preview: bool,
}

#[derive(Serialize)]
struct EpisodeAdjustItem {
    file_id: i64,
    file_name: String,
    old_season: i32,
    old_episode: i32,
    new_season: i32,
    new_episode: i32,
    changed: bool,
}

/// 针对作品下全部（或指定目录）物理文件批量校正季/集号，可选择写入识别规则
pub(super) async fn batch_adjust_work_episodes(
    State(state): State<Arc<AppState>>,
    Path(work_id): Path<i64>,
    Json(payload): Json<BatchAdjustEpisodesReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let season_override = payload.season_override;
    let episode_offset = payload.episode_offset.unwrap_or(0);
    if season_override.is_none()
        && (payload.episode_offset.is_none() || (!payload.remember_rule && episode_offset == 0))
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "season_override 与 episode_offset 至少需要提供一项".into(),
        ));
    }
    if season_override.is_some_and(|s| s < 0) {
        return Err((StatusCode::BAD_REQUEST, "季号必须 >= 0".into()));
    }

    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    #[derive(sqlx::FromRow)]
    struct AdjustFile {
        id: i64,
        folder_id: i64,
        root_dir: String,
        path_hash: i64,
        file_name: String,
        alist_path: String,
        season_number: i32,
        episode_number: i32,
        season_override: Option<i32>,
        episode_offset: Option<i32>,
        file_rule: bool,
    }
    let files: Vec<AdjustFile> = sqlx::query_as(
        r#"
        SELECT sf.id, f.id AS folder_id, f.root_dir, sf.path_hash, sf.file_name, regexp_replace('/' || concat_ws('/', CASE WHEN left(sf.sub_dir, 1) <> '/' THEN NULLIF(trim(both '/' from regexp_replace(f.root_dir, '^(.*)::.*$', chr(92) || '1')), '') END, NULLIF(trim(both '/' from sf.sub_dir), ''), sf.file_name), '/+', '/', 'g') AS alist_path,
               sf.season_number::int4, sf.episode_number::int4, rule.season_override, rule.episode_offset,
               $3 AND EXISTS (
                   SELECT 1 FROM recognition_cache rc
                   WHERE rc.cache_kind = 'manual_override' AND rc.lookup_key = sf.path_hash::text
               ) AS file_rule
        FROM sync_files sf
        JOIN sync_folders f ON f.id = sf.folder_id
        LEFT JOIN LATERAL (
            SELECT rc.season_override, rc.episode_offset
            FROM recognition_cache rc
            WHERE rc.cache_kind = 'manual_override' AND rc.lookup_key = f.root_dir
            ORDER BY (rc.media_type = '') DESC, (rc.media_type = f.inferred_media_type) DESC,
                     rc.updated_at DESC, rc.id DESC LIMIT 1
        ) rule ON $3
        WHERE f.work_id = $1
          AND ($2::bigint IS NULL OR sf.folder_id = $2)
        ORDER BY sf.season_number ASC, sf.episode_number ASC, sf.id ASC
        FOR UPDATE OF sf
        "#,
    )
    .bind(work_id)
    .bind(payload.folder_id)
    .bind(payload.remember_rule)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if files.iter().all(|file| file.file_rule) {
        return Err((
            StatusCode::NOT_FOUND,
            "该作品下没有可批量调整的物理文件".into(),
        ));
    }

    let remembered_numbers = if payload.remember_rule {
        use crate::sync::batch_db::{remembered_episode_numbers, RememberedEpisodeRule};
        let specs: Vec<_> = files
            .iter()
            .map(|file| RememberedEpisodeRule {
                path: &file.alist_path,
                root_dir: &file.root_dir,
                path_hash: file.path_hash,
                season: season_override.or(file.season_override),
                offset: payload.episode_offset.or(file.episode_offset),
                file_rule: file.file_rule,
            })
            .collect();
        remembered_episode_numbers(&mut tx, &state.config.load(), work_id, &specs)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?
    } else {
        std::collections::HashMap::new()
    };
    let mut rules = std::collections::BTreeMap::new();
    let mut items = Vec::with_capacity(files.len());
    for file in files.into_iter().filter(|file| !file.file_rule) {
        let old_season = file.season_number;
        let old_episode = file.episode_number;
        let (new_season, new_episode) = if payload.remember_rule {
            // 记住的偏移以原始识别集号为基准；省略字段保留目录现有规则。
            rules.insert(
                file.folder_id,
                (
                    season_override.or(file.season_override),
                    payload.episode_offset.or(file.episode_offset),
                ),
            );
            remembered_numbers[&file.path_hash]
        } else {
            (
                season_override.unwrap_or(old_season),
                old_episode.saturating_add(episode_offset).max(1),
            )
        };
        items.push(EpisodeAdjustItem {
            file_id: file.id,
            file_name: file.file_name,
            old_season,
            old_episode,
            new_season,
            new_episode,
            changed: new_season != old_season || new_episode != old_episode,
        });
    }
    let changed_count = items.iter().filter(|i| i.changed).count();

    if payload.preview {
        return Ok(Json(json!({
            "status": "ok",
            "preview": true,
            "work_id": work_id,
            "changed_count": changed_count,
            "items": items
        })));
    }

    sqlx::query(
        r#"
        UPDATE sync_files sf
        SET season_number = x.new_season, episode_number = x.new_episode,
            flags = sf.flags | $2, updated_at = NOW()
        FROM jsonb_to_recordset($1::jsonb) AS x(file_id bigint, new_season int, new_episode int)
        WHERE sf.id = x.file_id
        "#,
    )
    .bind(sqlx::types::Json(&items))
    .bind(FLAG_MANUAL_OVERRIDE)
    .execute(&mut *tx)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if payload.remember_rule {
        let rules: Vec<_> = rules.into_iter().map(|(folder_id, (season, offset))| {
            json!({ "folder_id": folder_id, "season": season, "episode_offset": offset })
        }).collect();
        sqlx::query(
            r#"
            INSERT INTO recognition_cache
                (cache_kind, lookup_key, media_type, year, work_id, tmdb_id,
                 metadata_source, external_id, season_override, episode_offset)
            SELECT 'manual_override', f.root_dir, '',
                   f.year, w.id, w.tmdb_id, w.metadata_source, w.external_id, x.season, x.episode_offset
            FROM jsonb_to_recordset($1::jsonb) AS x(folder_id bigint, season int, episode_offset int)
            JOIN sync_folders f ON f.id = x.folder_id
            JOIN media_works w ON w.id = f.work_id
            ON CONFLICT (cache_kind, lookup_key, media_type) DO UPDATE SET
                year = EXCLUDED.year, work_id = EXCLUDED.work_id, tmdb_id = EXCLUDED.tmdb_id,
                metadata_source = EXCLUDED.metadata_source, external_id = EXCLUDED.external_id,
                season_override = EXCLUDED.season_override,
                episode_offset = EXCLUDED.episode_offset,
                updated_at = NOW()
            "#,
        )
        .bind(sqlx::types::Json(&rules))
        .execute(&mut *tx)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    invalidate_admin_stats(&state);

    Ok(Json(json!({
        "status": "ok",
        "preview": false,
        "work_id": work_id,
        "changed_count": changed_count,
        "remember_rule": payload.remember_rule,
        "items": items
    })))
}

#[cfg(test)]
mod tests {
    use super::build_admin_media_order_clause;

    #[test]
    fn year_sort_prefers_premiered_at_with_year_fallback() {
        assert_eq!(
            build_admin_media_order_clause(Some("year"), false),
            "COALESCE(NULLIF(m.premiered_at, ''), CASE WHEN m.year IS NOT NULL THEN m.year::text || '-01-01' ELSE NULL END) DESC NULLS LAST, m.id DESC"
        );
        assert_eq!(
            build_admin_media_order_clause(Some("year"), true),
            "COALESCE(NULLIF(m.premiered_at, ''), CASE WHEN m.year IS NOT NULL THEN m.year::text || '-01-01' ELSE NULL END) ASC NULLS LAST, m.id ASC"
        );
    }
}
