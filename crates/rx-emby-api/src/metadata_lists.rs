use crate::{
    items::{CatalogPage, CatalogQuery, CatalogRead, MetadataKind},
    missing, repository, ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;

macro_rules! metadata_routes {
    ($(($list:ident, $kind:ident $(, $detail:ident)?)),* $(,)?) => {$(
        pub(crate) async fn $list(
            State(state): State<Arc<EmbyApiState>>, headers: HeaderMap,
            EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
        ) -> ApiResult<Json<Value>> {
            let user = query.authorized(&state, &headers, None).await?;
            let page = state.catalog.page(&user, CatalogRead::Metadata(MetadataKind::$kind), &query)
                .await.map_err(repository)?;
            Ok(page.response(query.start_index))
        }

        $(
            pub(crate) async fn $detail(
                State(state): State<Arc<EmbyApiState>>, headers: HeaderMap, Path(name): Path<String>,
                EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
            ) -> ApiResult<Json<Value>> {
                let user = query.authorized(&state, &headers, None).await?;
                let entry = state.catalog.metadata(&user, MetadataKind::$kind, &name).await
                    .map_err(repository)?.ok_or_else(|| missing("元数据条目不存在"))?;
                Ok(Json(entry))
            }
        )?
    )*};
}

metadata_routes!(
    (get_genres, Genre, get_genre_by_name),
    (get_studios, Studio, get_studio_by_name),
    (get_persons, Person, get_person_by_name),
    (get_artists, Artist, get_artist_by_name),
    (get_tags, Tag),
    (get_years, Year),
    (get_official_ratings, OfficialRating),
);

pub(crate) async fn get_album_artists(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    query.authorized(&state, &headers, None).await?;
    Ok(CatalogPage {
        items: vec![],
        total: 0,
    }
    .response(query.start_index))
}

pub(crate) async fn get_item_counts(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    let user = query.authorized(&state, &headers, None).await?;
    Ok(Json(
        state.catalog.item_counts(&user).await.map_err(repository)?,
    ))
}

pub(crate) async fn get_similar_items(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(item_id): Path<String>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    let user = query.authorized(&state, &headers, None).await?;
    let page = state
        .catalog
        .page(&user, CatalogRead::Similar { item_id: &item_id }, &query)
        .await
        .map_err(repository)?;
    Ok(page.response(query.start_index))
}

pub(crate) async fn get_user_suggestions(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    let user = query.authorized(&state, &headers, Some(&user_id)).await?;
    let page = state
        .catalog
        .page(&user, CatalogRead::Suggestions, &query)
        .await
        .map_err(repository)?;
    Ok(page.response(query.start_index))
}

pub(crate) async fn get_movie_recommendations(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Vec<Value>>> {
    let user = query.authorized(&state, &headers, None).await?;
    Ok(Json(
        state
            .catalog
            .movie_recommendations(&user, &query)
            .await
            .map_err(repository)?,
    ))
}
pub(crate) async fn get_parental_ratings() -> Json<Value> {
    Json(json!([
        { "Name": "G", "Value": 1 },
        { "Name": "PG", "Value": 5 },
        { "Name": "PG-13", "Value": 7 },
        { "Name": "R", "Value": 9 },
        { "Name": "NC-17", "Value": 10 },
        { "Name": "TV-Y", "Value": 1 },
        { "Name": "TV-G", "Value": 1 },
        { "Name": "TV-PG", "Value": 5 },
        { "Name": "TV-14", "Value": 8 },
        { "Name": "TV-MA", "Value": 9 }
    ]))
}
