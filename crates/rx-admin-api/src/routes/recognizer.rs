use super::AdminApiState;
use crate::ports::recognizer::{DirectoryQuery, DryRun, ExcludePrefix, Sandbox};
use crate::AdminResult;
use axum::{
    extract::{Query, State},
    routing::{get, post},
    Json, Router,
};
use serde_json::Value;

pub(super) fn router() -> Router<AdminApiState> {
    Router::new()
        .route("/recognizer/test", post(sandbox))
        .route("/recognizer/dry_run", post(dry_run))
        .route("/recognizer/directories", get(list_directories))
        .route("/recognizer/exclude_prefix", post(exclude_prefix))
}

async fn sandbox(
    State(state): State<AdminApiState>,
    Json(body): Json<Sandbox>,
) -> AdminResult<Json<Value>> {
    state.recognizer.sandbox(body).await.map(Json)
}

async fn dry_run(
    State(state): State<AdminApiState>,
    Json(body): Json<DryRun>,
) -> AdminResult<Json<Value>> {
    state.recognizer.dry_run(body).await.map(Json)
}

async fn list_directories(
    State(state): State<AdminApiState>,
    Query(query): Query<DirectoryQuery>,
) -> AdminResult<Json<Value>> {
    state.recognizer.list_directories(query).await.map(Json)
}

async fn exclude_prefix(
    State(state): State<AdminApiState>,
    Json(body): Json<ExcludePrefix>,
) -> AdminResult<Json<Value>> {
    state.recognizer.exclude_prefix(body).await.map(Json)
}
