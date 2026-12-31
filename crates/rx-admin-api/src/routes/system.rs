use super::AdminApiState;
use crate::ports::system::{RevealConfig, UpdateConfigs};
use crate::AdminResult;
use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use serde_json::Value;

pub(super) fn router() -> Router<AdminApiState> {
    Router::new()
        .route("/overview", get(overview))
        .route("/resources", get(resources))
        .route("/resources/sample", post(sample_resources))
        .route("/cache/stats", get(cache_stats))
        .route("/cache/evict", post(evict_cache))
        .route("/sync/logs", get(sync_logs))
        .route("/sync/trigger", post(trigger_sync))
        .route("/sync/reparse", post(reparse))
        .route("/configs", get(configs).post(update_configs))
        .route("/configs/reveal", post(reveal_config))
}

async fn overview(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.overview().await.map(Json)
}

async fn resources(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.resources().await.map(Json)
}

async fn sample_resources(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.sample_resources().await.map(Json)
}

async fn cache_stats(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.cache_stats().await.map(Json)
}

async fn evict_cache(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.evict_cache().await.map(Json)
}

async fn sync_logs(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.sync_logs().await.map(Json)
}

async fn trigger_sync(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.trigger_sync().await.map(Json)
}

async fn reparse(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.reparse().await.map(Json)
}

async fn configs(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.configs().await.map(Json)
}

async fn update_configs(
    State(state): State<AdminApiState>,
    Json(body): Json<UpdateConfigs>,
) -> AdminResult<Json<Value>> {
    state.system.update_configs(body).await.map(Json)
}

async fn reveal_config(
    State(state): State<AdminApiState>,
    Json(body): Json<RevealConfig>,
) -> AdminResult<Json<Value>> {
    state.system.reveal_config(body).await.map(Json)
}
