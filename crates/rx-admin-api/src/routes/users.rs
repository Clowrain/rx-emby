use super::AdminApiState;
use crate::ports::users::SaveUser;
use crate::AdminResult;
use axum::{
    extract::{Path, State},
    routing::{delete, get},
    Json, Router,
};
use serde_json::Value;

pub(super) fn router() -> Router<AdminApiState> {
    Router::new()
        .route("/users", get(list).post(save))
        .route("/users/:uid", delete(remove))
        .route("/tokens/:token", delete(revoke))
}

async fn list(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.users.list().await.map(Json)
}

async fn save(
    State(state): State<AdminApiState>,
    Json(body): Json<SaveUser>,
) -> AdminResult<Json<Value>> {
    state.users.save(body).await.map(Json)
}

async fn remove(
    State(state): State<AdminApiState>,
    Path(id): Path<String>,
) -> AdminResult<Json<Value>> {
    state.users.remove(id).await.map(Json)
}

async fn revoke(
    State(state): State<AdminApiState>,
    Path(id): Path<String>,
) -> AdminResult<Json<Value>> {
    state.users.revoke(id).await.map(Json)
}
