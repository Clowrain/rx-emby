use super::{CatalogQuery, CatalogRead};
use crate::{repository, views::base_library_category, ApiResult, EmbyApiState, EmbyQuery};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde_json::Value;
use std::sync::Arc;

pub(crate) async fn get_latest_items(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Vec<Value>>> {
    let user = query.authorized(&state, &headers, Some(&user_id)).await?;
    query.limit.get_or_insert(20);
    query
        .sort_by
        .get_or_insert_with(|| "DateLastContentAdded".into());
    query.sort_order.get_or_insert_with(|| "Descending".into());
    let excluded_categories = if query
        .parent_id
        .as_deref()
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        user.emby_config["LatestItemsExcludes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(base_library_category)
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    let page = state
        .catalog
        .page(
            &user,
            CatalogRead::Latest {
                excluded_categories: &excluded_categories,
            },
            &query,
        )
        .await
        .map_err(repository)?;
    Ok(Json(page.items))
}

pub(crate) async fn get_resume_items(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    history_page(
        &state,
        &headers,
        &mut query,
        Some(&user_id),
        CatalogRead::Resume,
    )
    .await
}

pub(crate) async fn get_next_up_items(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    history_page(&state, &headers, &mut query, None, CatalogRead::NextUp).await
}

async fn history_page(
    state: &EmbyApiState,
    headers: &HeaderMap,
    query: &mut CatalogQuery,
    path_user: Option<&str>,
    read: CatalogRead<'_>,
) -> ApiResult<Json<Value>> {
    let user = query.authorized(state, headers, path_user).await?;
    query.limit = Some(query.limit.unwrap_or(20).clamp(1, 100));
    let page = state
        .catalog
        .page(&user, read, query)
        .await
        .map_err(repository)?;
    Ok(page.response(query.start_index))
}
