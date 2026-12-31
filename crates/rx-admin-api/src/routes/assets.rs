use super::AdminApiState;
use crate::ports::assets::ApplyQuery;
use crate::AdminResult;
use axum::{
    body::Body,
    extract::DefaultBodyLimit,
    http::header,
    response::{IntoResponse, Response},
};
use axum::{
    extract::{Query, State},
    routing::{get, post},
    Json, Router,
};
use bytes::Bytes;
use serde_json::Value;

const MAX_UPLOAD: usize = 32 * 1024 * 1024;

pub(super) fn router() -> Router<AdminApiState> {
    Router::new()
        .route("/assets/export", get(export))
        .route("/assets/import/preview", post(preview))
        .route("/assets/import/apply", post(apply))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD))
}

async fn export(State(state): State<AdminApiState>) -> AdminResult<Response> {
    let export = Body::from_stream(state.assets.export().await?);
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=rx-emby-assets.json",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        export,
    )
        .into_response())
}

async fn preview(State(state): State<AdminApiState>, bytes: Bytes) -> AdminResult<Json<Value>> {
    state.assets.preview(bytes).await.map(Json)
}

async fn apply(
    State(state): State<AdminApiState>,
    Query(query): Query<ApplyQuery>,
    bytes: Bytes,
) -> AdminResult<Json<Value>> {
    state.assets.apply(query, bytes).await.map(Json)
}
