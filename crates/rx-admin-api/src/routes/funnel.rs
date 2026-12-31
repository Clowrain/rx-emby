use super::AdminApiState;
use super::{scrape_unavailable, unavailable};
use crate::ports::funnel::{Archive, BrowseQuery};
use crate::ports::staging::Promote;
use crate::AdminResult;
use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde_json::Value;

pub(super) fn router() -> Router<AdminApiState> {
    Router::new()
        .route("/funnel/status", get(status))
        .route("/catalog/sync", post(catalog_sync))
        .route("/llm/models", get(llm_unavailable))
        .route("/llm/dry-run", post(llm_unavailable))
        .route("/llm/run-batch", post(llm_unavailable))
        .route("/browse-nodes", get(browse))
        .route("/browse-nodes/:id/promote", post(scrape_unavailable))
        .route("/browse-nodes/:id/promote-local", post(promote_local))
        .route("/browse-nodes/:id/ignore", post(ignore))
        .route("/browse-nodes/archive-no-match", post(archive))
        .route("/scraper/search", get(scrape_unavailable))
}

async fn status(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.funnel.status().await.map(Json)
}

async fn browse(
    State(state): State<AdminApiState>,
    Query(query): Query<BrowseQuery>,
) -> AdminResult<Json<Value>> {
    state.funnel.browse(query).await.map(Json)
}

async fn promote_local(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<Promote>,
) -> AdminResult<Json<Value>> {
    state.funnel.promote_local(id, body).await.map(Json)
}

async fn ignore(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.funnel.ignore(id).await.map(Json)
}

async fn archive(
    State(state): State<AdminApiState>,
    Json(body): Json<Archive>,
) -> AdminResult<Json<Value>> {
    state.funnel.archive(body).await.map(Json)
}

async fn catalog_sync() -> AdminResult<Json<Value>> {
    Err(unavailable(
        "离线词典以只读方式挂载，当前版本尚未接入在线更新",
    ))
}

async fn llm_unavailable() -> AdminResult<Json<Value>> {
    Err(unavailable("当前版本尚未接入 LLM 刮削服务"))
}
