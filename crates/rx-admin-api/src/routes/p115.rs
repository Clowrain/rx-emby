use super::authenticate;
use super::AdminApiState;
use crate::ports::p115::{ImportRequest, RetryRequest, TaskQuery};
use crate::AdminResult;
use axum::middleware;
use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde_json::Value;

pub(super) fn router(state: &AdminApiState) -> Router<AdminApiState> {
    Router::new()
        .route("/status", get(status))
        .route("/tasks", get(tasks))
        .route("/import", post(import))
        .route("/tasks/:id/events", get(events))
        .route("/tasks/:id/retry", post(retry))
        .route("/tasks/:id/cancel", post(cancel))
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate))
}

async fn status(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.p115.status().await.map(Json)
}

async fn tasks(
    State(state): State<AdminApiState>,
    Query(query): Query<TaskQuery>,
) -> AdminResult<Json<Value>> {
    state.p115.tasks(query).await.map(Json)
}

async fn import(
    State(state): State<AdminApiState>,
    Json(body): Json<ImportRequest>,
) -> AdminResult<Json<Value>> {
    state.p115.import(body).await.map(Json)
}

async fn events(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.p115.events(id).await.map(Json)
}

async fn retry(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<RetryRequest>,
) -> AdminResult<Json<Value>> {
    state.p115.retry(id, body).await.map(Json)
}

async fn cancel(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.p115.cancel(id).await.map(Json)
}
