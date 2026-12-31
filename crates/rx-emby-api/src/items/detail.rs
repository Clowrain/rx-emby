use super::{CatalogPage, CatalogQuery, CatalogRead};
use crate::{
    auth::extract_emby_token,
    ids::{parse_season_id, parse_work_id},
    invalid, missing,
    playback::{accessible_work, item_sources, media_sources_json, ItemId},
    repository, ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

pub(crate) async fn get_item_detail(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path((user_id, item_id)): Path<(String, String)>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    detail(&state, &headers, &mut query, Some(&user_id), &item_id).await
}

pub(crate) async fn get_item_detail_unscoped(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(item_id): Path<String>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    detail(&state, &headers, &mut query, None, &item_id).await
}

async fn detail(
    state: &EmbyApiState,
    headers: &HeaderMap,
    query: &mut CatalogQuery,
    path_user: Option<&str>,
    item_id: &str,
) -> ApiResult<Json<Value>> {
    let token = extract_emby_token(headers, query.api_key.as_deref()).unwrap_or_default();
    let user = query.authorized(state, headers, path_user).await?;
    let mut detail = state
        .catalog
        .detail(&user, item_id, query)
        .await
        .map_err(repository)?
        .ok_or_else(|| missing("媒体条目不存在"))?;
    match detail["Type"].as_str() {
        Some("Movie" | "Episode" | "Video") => {
            let id = detail["Id"].as_str().unwrap_or(item_id);
            if let Ok(item) = ItemId::parse(id) {
                let sources = item_sources(state, &user, item).await?;
                let session = Uuid::new_v4().simple().to_string();
                let media = media_sources_json(&sources, &item.emby_id(), &token, &session);
                detail["MediaSources"] = json!(media);
            }
            detail["CanDownload"] = json!(user.can_download);
        }
        Some("Series") => {
            detail["MediaSources"] = json!([]);
            detail["CanDownload"] = json!(false);
        }
        _ => {
            if detail.is_object() {
                detail["CanDownload"] = json!(false);
            }
        }
    }
    Ok(Json(detail))
}

pub(crate) async fn get_show_seasons(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(series_id): Path<String>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    let user = query.authorized(&state, &headers, None).await?;
    let work_id = parse_work_id(&series_id).ok_or_else(|| invalid("无效的剧集 ID"))?;
    accessible_work(&state, &user, work_id).await?;
    query.limit = Some(query.limit.unwrap_or(50).clamp(1, 200));
    let page = state
        .catalog
        .page(&user, CatalogRead::Seasons { work_id }, &query)
        .await
        .map_err(repository)?;
    Ok(page.response(query.start_index))
}

pub(crate) async fn get_show_episodes(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(series_id): Path<String>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    let user = query.authorized(&state, &headers, None).await?;
    let work_id = parse_work_id(&series_id).ok_or_else(|| invalid("无效的剧集 ID"))?;
    accessible_work(&state, &user, work_id).await?;
    let season = match (
        query.season,
        query.season_id.as_deref().and_then(parse_season_id),
    ) {
        (Some(season), _) => Some(season),
        (None, Some((id, season))) if id == work_id => Some(season),
        (None, Some(_)) => {
            return Ok(CatalogPage {
                items: vec![],
                total: 0,
            }
            .response(query.start_index))
        }
        (None, None) => None,
    };
    query.limit = Some(query.limit.unwrap_or(50).clamp(1, 200));
    let page = state
        .catalog
        .page(&user, CatalogRead::Episodes { work_id, season }, &query)
        .await
        .map_err(repository)?;
    Ok(page.response(query.start_index))
}
