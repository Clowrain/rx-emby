use super::scrape_unavailable;
use super::AdminApiState;
use crate::ports::media::{
    ApplyReparse, EpisodeAdjustment, FilePriority, FolderPriority, Ignore, MediaQuery,
    SplitEpisodes, Unbind, UpdateEpisode, UpdateMetadata,
};
use crate::AdminResult;
use axum::{
    extract::{Path, Query, State},
    routing::{get, post, put},
    Json, Router,
};
use serde_json::Value;

pub(super) fn router() -> Router<AdminApiState> {
    Router::new()
        .route("/media", get(list))
        .route("/media/:id/detail", get(detail))
        .route("/media/:id/ignore", post(ignore))
        .route("/media/:id/metadata", put(update_metadata))
        .route("/media/:id/unbind_tmdb", post(unbind_tmdb))
        .route("/media/:id/scrape", post(scrape_unavailable))
        .route("/media/:id/bind_tmdb", post(scrape_unavailable))
        .route("/media/:id/prewarm_dirs", post(prewarm_directories))
        .route("/media/:id/split_episodes", post(split_episodes))
        .route("/media/:id/batch_adjust_episodes", post(adjust_episodes))
        .route("/media/:id/reparse_strm/preview", post(preview_reparse))
        .route("/media/:id/reparse_strm/apply", post(apply_reparse))
        .route("/media/cleanup_orphan_cache", post(cleanup_cache))
        .route("/folders/:id/priority", post(folder_priority))
        .route("/files/:id/priority", post(file_priority))
        .route("/files/:id/episode", put(update_episode))
}

async fn list(
    State(state): State<AdminApiState>,
    Query(query): Query<MediaQuery>,
) -> AdminResult<Json<Value>> {
    state.media.list(query).await.map(Json)
}

async fn detail(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.media.detail(id).await.map(Json)
}

async fn ignore(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<Ignore>,
) -> AdminResult<Json<Value>> {
    state.media.ignore(id, body).await.map(Json)
}

async fn update_metadata(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateMetadata>,
) -> AdminResult<Json<Value>> {
    state.media.update_metadata(id, body).await.map(Json)
}

async fn unbind_tmdb(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<Unbind>,
) -> AdminResult<Json<Value>> {
    state.media.unbind_tmdb(id, body).await.map(Json)
}

async fn prewarm_directories(
    State(state): State<AdminApiState>,
    Path(work): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.media.prewarm_directories(work).await.map(Json)
}

async fn split_episodes(
    State(state): State<AdminApiState>,
    Path(work): Path<i64>,
    Json(body): Json<SplitEpisodes>,
) -> AdminResult<Json<Value>> {
    state.media.split_episodes(work, body).await.map(Json)
}

async fn adjust_episodes(
    State(state): State<AdminApiState>,
    Path(work): Path<i64>,
    Json(body): Json<EpisodeAdjustment>,
) -> AdminResult<Json<Value>> {
    state.media.adjust_episodes(work, body).await.map(Json)
}

async fn preview_reparse(
    State(state): State<AdminApiState>,
    Path(work): Path<i64>,
) -> AdminResult<Json<Value>> {
    state.media.preview_reparse(work).await.map(Json)
}

async fn apply_reparse(
    State(state): State<AdminApiState>,
    Path(work): Path<i64>,
    Json(body): Json<ApplyReparse>,
) -> AdminResult<Json<Value>> {
    state.media.apply_reparse(work, body).await.map(Json)
}

async fn cleanup_cache(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.media.cleanup_cache().await.map(Json)
}

async fn folder_priority(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<FolderPriority>,
) -> AdminResult<Json<Value>> {
    state.media.folder_priority(id, body).await.map(Json)
}

async fn file_priority(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<FilePriority>,
) -> AdminResult<Json<Value>> {
    state.media.file_priority(id, body).await.map(Json)
}

async fn update_episode(
    State(state): State<AdminApiState>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateEpisode>,
) -> AdminResult<Json<Value>> {
    state.media.update_episode(id, body).await.map(Json)
}
