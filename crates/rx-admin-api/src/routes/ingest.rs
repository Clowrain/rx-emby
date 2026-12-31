use super::authenticate;
use super::AdminApiState;
use crate::ports::ingest::{CreateChannel, CreateSubscription, EnqueueRequest, SearchRequest};
use crate::AdminResult;
use axum::middleware;
use axum::{
    extract::{Path, State},
    routing::{get, post},
    Json, Router,
};
use rx_core::models::SubscriptionPatch;
use serde_json::Value;

pub(super) fn router(state: &AdminApiState) -> Router<AdminApiState> {
    Router::new()
        .route("/status", get(status))
        .route(
            "/subscriptions",
            get(subscriptions).post(create_subscription),
        )
        .route(
            "/subscriptions/:id",
            axum::routing::patch(update_subscription).delete(delete_subscription),
        )
        .route("/subscriptions/:id/run", post(run_subscription))
        .route("/channels", get(channels).post(create_channel))
        .route("/channels/:id", axum::routing::delete(delete_channel))
        .route("/search", post(search))
        .route("/search/enqueue", post(enqueue))
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate))
}

async fn status(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.ingest.status().await.map(Json)
}

async fn subscriptions(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.ingest.subscriptions().await.map(Json)
}

async fn create_subscription(
    State(state): State<AdminApiState>,
    Json(body): Json<CreateSubscription>,
) -> AdminResult<Json<Value>> {
    state.ingest.create_subscription(body).await.map(Json)
}

async fn update_subscription(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(patch): Json<SubscriptionPatch>,
) -> AdminResult<Json<Value>> {
    state.ingest.update_subscription(id, patch).await.map(Json)
}

async fn delete_subscription(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.ingest.delete_subscription(id).await.map(Json)
}

async fn run_subscription(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.ingest.run_subscription(id).await.map(Json)
}

async fn channels(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.ingest.channels().await.map(Json)
}

async fn create_channel(
    State(state): State<AdminApiState>,
    Json(body): Json<CreateChannel>,
) -> AdminResult<Json<Value>> {
    state.ingest.create_channel(body).await.map(Json)
}

async fn delete_channel(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.ingest.delete_channel(id).await.map(Json)
}

async fn search(
    State(state): State<AdminApiState>,
    Json(body): Json<SearchRequest>,
) -> AdminResult<Json<Value>> {
    state.ingest.search(body).await.map(Json)
}

async fn enqueue(
    State(state): State<AdminApiState>,
    Json(body): Json<EnqueueRequest>,
) -> AdminResult<Json<Value>> {
    state.ingest.enqueue(body).await.map(Json)
}
