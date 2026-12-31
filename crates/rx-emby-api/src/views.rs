use crate::{
    auth::{authenticate, target_user},
    items::CatalogPage,
    repository, ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

#[derive(Default, Deserialize)]
pub(crate) struct ViewsQuery {
    api_key: Option<String>,
    include_hidden: Option<String>,
}

pub(crate) async fn get_user_views(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    EmbyQuery(query): EmbyQuery<ViewsQuery>,
) -> ApiResult<Json<Value>> {
    let caller = authenticate(&state, &headers, query.api_key.as_deref()).await?;
    let user = target_user(&state, caller.user, Some(&user_id)).await?;
    let mut items = state.catalog.views(&user).await.map_err(repository)?;
    let include_hidden = query
        .include_hidden
        .as_deref()
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    if !include_hidden {
        items.retain(|item| {
            view_position(&user.emby_config["MyMediaExcludes"], &item["Id"]).is_none()
        });
    }
    items.sort_by_key(|item| {
        view_position(&user.emby_config["OrderedViews"], &item["Id"]).unwrap_or(usize::MAX)
    });
    Ok(CatalogPage {
        total: items.len() as u64,
        items,
    }
    .response(0))
}

fn view_position(ids: &Value, id: &Value) -> Option<usize> {
    ids.as_array()?.iter().position(|entry| entry == id)
}

pub(crate) fn base_library_category(item_id: &str) -> Option<&'static str> {
    match item_id {
        "lib_movie" => Some("电影"),
        "lib_tv" => Some("电视剧"),
        "lib_anime" => Some("动漫"),
        "lib_doc" => Some("纪录片"),
        "lib_variety" => Some("综艺"),
        _ => None,
    }
}
