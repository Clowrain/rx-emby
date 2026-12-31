use super::{CatalogQuery, CatalogRead};
use crate::{
    auth::{scoped_user, AuthQuery},
    repository, ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;

pub(crate) async fn get_user_items(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    list_items(&state, &headers, &mut query, Some(&user_id)).await
}

pub(crate) async fn get_items_unscoped(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    list_items(&state, &headers, &mut query, None).await
}

async fn list_items(
    state: &EmbyApiState,
    headers: &HeaderMap,
    query: &mut CatalogQuery,
    path_user: Option<&str>,
) -> ApiResult<Json<Value>> {
    let user = query.authorized(state, headers, path_user).await?;
    let page = state
        .catalog
        .page(&user, CatalogRead::Items, query)
        .await
        .map_err(repository)?;
    Ok(page.response(query.start_index))
}

pub(crate) async fn get_root_folder(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<Json<Value>> {
    scoped_user(&state, &headers, &query, Some(&user_id)).await?;
    Ok(Json(json!({
        "Id": "root", "Name": "Root", "ServerId": state.config.server_id,
        "Type": "Folder", "CanDownload": false, "IsFolder": true,
        "UserData": {"PlaybackPositionTicks": 0, "PlayCount": 0, "IsFavorite": false, "Played": false}
    })))
}
