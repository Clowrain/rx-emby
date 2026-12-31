use super::scrape_unavailable;
use super::AdminApiState;
use crate::ports::media::Ignore;
use crate::ports::staging::{ConvertBatch, Pause, PauseBatch, Promote, StagingQuery};
use crate::AdminResult;
use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde_json::Value;

pub(super) fn router() -> Router<AdminApiState> {
    Router::new()
        .route("/staging/folders", get(list))
        .route("/staging/folders/:id/files", get(files))
        .route("/staging/folders/:id/scrape", post(scrape_unavailable))
        .route("/staging/folders/:id/promote", post(promote))
        .route("/staging/folders/:id/ignore", post(ignore))
        .route("/staging/folders/:id/pause", post(pause))
        .route("/staging/retry_failed", post(retry_failed))
        .route("/staging/pause_batch", post(pause_batch))
        .route("/staging/scrape_batch", post(scrape_unavailable))
        .route("/scrape/status", get(scrape_status))
        .route("/scrape/pause", post(scrape_unavailable))
        .route("/scrape/resume", post(scrape_unavailable))
        .route("/scrape/cancel", post(scrape_unavailable))
        .route("/folders/:id/split", post(split))
        .route("/folders/:id/bind_external", post(scrape_unavailable))
        .route("/folders/:id/convert_local", post(convert_local))
        .route("/folders/batch_convert_local", post(convert_batch))
}

async fn list(
    State(state): State<AdminApiState>,
    Query(query): Query<StagingQuery>,
) -> AdminResult<Json<Value>> {
    state.staging.list(query).await.map(Json)
}

async fn files(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.staging.files(id).await.map(Json)
}

async fn promote(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<Promote>,
) -> AdminResult<Json<Value>> {
    state.staging.promote(id, body).await.map(Json)
}

async fn ignore(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<Ignore>,
) -> AdminResult<Json<Value>> {
    state.staging.ignore(id, body).await.map(Json)
}

async fn pause(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<Pause>,
) -> AdminResult<Json<Value>> {
    state.staging.pause(id, body).await.map(Json)
}

async fn retry_failed(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.staging.retry_failed().await.map(Json)
}

async fn pause_batch(
    State(state): State<AdminApiState>,
    Json(body): Json<PauseBatch>,
) -> AdminResult<Json<Value>> {
    state.staging.pause_batch(body).await.map(Json)
}

async fn scrape_status(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.staging.scrape_status().await.map(Json)
}

async fn split(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.staging.split(id).await.map(Json)
}

async fn convert_local(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.staging.convert_local(id).await.map(Json)
}

async fn convert_batch(
    State(state): State<AdminApiState>,
    Json(body): Json<ConvertBatch>,
) -> AdminResult<Json<Value>> {
    state.staging.convert_batch(body).await.map(Json)
}
