use super::unavailable;
use super::AdminApiState;
use crate::ports::virtual_libraries::{BaseCover, FacetQuery, ImportQuery, Reorder, View};
use crate::AdminResult;
use axum::{
    extract::{Path, Query, State},
    routing::{delete, get, post},
    Json, Router,
};
use axum::{
    http::header,
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use serde_json::Value;

pub(super) fn router() -> Router<AdminApiState> {
    Router::new()
        .route("/virtual_libraries", get(list).post(save))
        .route("/virtual_libraries/:id", delete(remove))
        .route("/virtual_libraries/options", get(options))
        .route("/virtual_libraries/facet_search", get(search_facets))
        .route("/virtual_libraries/preview", post(preview_rules))
        .route("/virtual_libraries/backfill", post(backfill))
        .route("/virtual_libraries/reorder", post(reorder))
        .route("/virtual_libraries/export", get(export))
        .route("/virtual_libraries/import/preview", post(preview_import))
        .route("/virtual_libraries/import/apply", post(apply_import))
        .route(
            "/base_libraries/covers",
            get(base_covers).post(save_base_cover),
        )
        .route("/covers/refresh", post(refresh_covers))
}

async fn list(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.virtual_libraries.list().await.map(Json)
}

async fn save(
    State(state): State<AdminApiState>,
    Json(body): Json<View>,
) -> AdminResult<Json<Value>> {
    state.virtual_libraries.save(body).await.map(Json)
}

async fn remove(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.virtual_libraries.remove(id).await.map(Json)
}

async fn options(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.virtual_libraries.options().await.map(Json)
}

async fn search_facets(
    State(state): State<AdminApiState>,
    Query(q): Query<FacetQuery>,
) -> AdminResult<Json<Value>> {
    state.virtual_libraries.search_facets(q).await.map(Json)
}

async fn preview_rules(
    State(state): State<AdminApiState>,
    Json(rule): Json<Value>,
) -> AdminResult<Json<Value>> {
    state.virtual_libraries.preview_rules(rule).await.map(Json)
}

async fn reorder(
    State(state): State<AdminApiState>,
    Json(body): Json<Reorder>,
) -> AdminResult<Json<Value>> {
    state.virtual_libraries.reorder(body).await.map(Json)
}

async fn export(State(state): State<AdminApiState>) -> AdminResult<Response> {
    let export = state.virtual_libraries.export().await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=rx-emby-smart-views.zip",
            ),
        ],
        export,
    )
        .into_response())
}

async fn preview_import(
    State(state): State<AdminApiState>,
    bytes: Bytes,
) -> AdminResult<Json<Value>> {
    state
        .virtual_libraries
        .preview_import(bytes)
        .await
        .map(Json)
}

async fn apply_import(
    State(state): State<AdminApiState>,
    Query(query): Query<ImportQuery>,
    bytes: Bytes,
) -> AdminResult<Json<Value>> {
    state
        .virtual_libraries
        .apply_import(query, bytes)
        .await
        .map(Json)
}

async fn base_covers(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.virtual_libraries.base_covers().await.map(Json)
}

async fn save_base_cover(
    State(state): State<AdminApiState>,
    Json(body): Json<BaseCover>,
) -> AdminResult<Json<Value>> {
    state
        .virtual_libraries
        .save_base_cover(body)
        .await
        .map(Json)
}

async fn backfill() -> AdminResult<Json<Value>> {
    Err(unavailable("当前版本尚未接入 TMDB 深度元数据补齐"))
}

async fn refresh_covers() -> AdminResult<Json<Value>> {
    Err(unavailable("当前版本尚未接入动态封面生成"))
}
