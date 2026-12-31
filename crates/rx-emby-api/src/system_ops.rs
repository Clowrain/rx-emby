use crate::{
    auth::{authenticate, AuthQuery},
    forbidden, missing, repository, ApiResult, EmbyApiState, EmbyQuery,
};
use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use rx_core::repo::Page;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub enum ScheduledTask {
    LibraryRefresh,
    MetadataRefresh,
}

#[async_trait]
pub trait SystemBackend: Send + Sync {
    async fn run_task(&self, task: ScheduledTask) -> rx_core::Result<()>;
    async fn scheduled_tasks(&self) -> rx_core::Result<Vec<Value>>;
    async fn activity_log(&self, page: Page) -> rx_core::Result<(Vec<Value>, u64)>;
}

#[derive(Deserialize, Default)]
pub(crate) struct OpsQuery {
    api_key: Option<String>,
    start_index: Option<u32>,
    limit: Option<u32>,
}

async fn require_admin(
    state: &EmbyApiState,
    headers: &HeaderMap,
    api_key: Option<&str>,
) -> ApiResult<()> {
    let caller = authenticate(state, headers, api_key).await?;
    if !caller.user.is_admin {
        return Err(forbidden("仅管理员可执行该操作"));
    }
    Ok(())
}

pub(crate) async fn post_library_refresh(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<StatusCode> {
    require_admin(&state, &headers, query.api_key.as_deref()).await?;
    state
        .system
        .run_task(ScheduledTask::LibraryRefresh)
        .await
        .map_err(repository)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn get_scheduled_tasks(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<Json<Vec<Value>>> {
    require_admin(&state, &headers, query.api_key.as_deref()).await?;
    Ok(Json(
        state.system.scheduled_tasks().await.map_err(repository)?,
    ))
}

pub(crate) async fn post_run_scheduled_task(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<StatusCode> {
    require_admin(&state, &headers, query.api_key.as_deref()).await?;
    let task = match id.as_str() {
        "rx_sync_strm" => ScheduledTask::LibraryRefresh,
        "rx_scrape_tmdb" => ScheduledTask::MetadataRefresh,
        _ => return Err(missing("未找到指定的计划任务")),
    };
    state.system.run_task(task).await.map_err(repository)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn get_activity_log_entries(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<OpsQuery>,
) -> ApiResult<Json<Value>> {
    require_admin(&state, &headers, query.api_key.as_deref()).await?;
    let page = Page {
        offset: query.start_index.unwrap_or_default(),
        limit: query.limit.unwrap_or(50).clamp(1, 200),
    };
    let (entries, total) = state.system.activity_log(page).await.map_err(repository)?;
    Ok(Json(
        json!({"Items": entries, "TotalRecordCount": total, "StartIndex": page.offset}),
    ))
}

pub(crate) async fn delete_active_encodings(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(q): EmbyQuery<AuthQuery>,
) -> Result<StatusCode, (StatusCode, String)> {
    let _uid = authenticate(&state, &headers, q.api_key.as_deref()).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /LiveTv/Info` —— 最小状态桩（未启用 Live TV）
pub(crate) async fn get_livetv_info(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(q): EmbyQuery<AuthQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let _uid = authenticate(&state, &headers, q.api_key.as_deref()).await?;
    Ok(Json(json!({
        "Services": [],
        "IsEnabled": false,
        "EnabledUsers": []
    })))
}

/// `GET /Branding/Configuration`
pub(crate) async fn get_branding_configuration() -> Json<Value> {
    Json(json!({
        "LoginDisclaimer": "",
        "CustomCss": ""
    }))
}

/// `GET /System/Endpoint`
pub(crate) async fn get_system_endpoint(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(q): EmbyQuery<AuthQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let _uid = authenticate(&state, &headers, q.api_key.as_deref()).await?;
    Ok(Json(json!({
        "IsLocal": true,
        "IsInNetwork": true
    })))
}
