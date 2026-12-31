use crate::{
    images::image_path_tag, items::CatalogQuery, repository, ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{extract::State, http::HeaderMap, Json};
use rx_core::models::{MediaWork, WorkEpisode};
use serde_json::{json, Value};
use std::sync::Arc;

pub struct SearchRequest<'a> {
    pub term: &'a str,
    pub tmdb_id: Option<i32>,
    pub work_limit: Option<u32>,
    pub episode_limit: Option<u32>,
}

pub struct EpisodeMatch {
    pub episode: WorkEpisode,
    pub series_name: String,
}

pub struct SearchMatches {
    pub works: Vec<MediaWork>,
    pub episodes: Vec<EpisodeMatch>,
}

pub(crate) async fn get_search_hints(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(mut query): EmbyQuery<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    let user = query.authorized(&state, &headers, None).await?;
    let term = query.search_term.as_deref().unwrap_or_default().trim();
    if term.is_empty() {
        return Ok(Json(json!({"SearchHints": [], "TotalRecordCount": 0})));
    }
    let types = search_types(&query);
    let limit = query.limit.unwrap_or(20).clamp(1, 50) as u32;
    let work_limit = (limit / 2).max(8);
    let request = SearchRequest {
        term,
        tmdb_id: term.parse::<i32>().ok().filter(|id| *id > 0),
        work_limit: types.0.then_some(work_limit),
        episode_limit: types.1.then_some(limit.saturating_sub(work_limit).max(4)),
    };
    let matches = state
        .catalog
        .search(&user, request)
        .await
        .map_err(repository)?;
    let server = &state.config.server_id;
    let hints = matches
        .works
        .iter()
        .map(|work| work_hint(work, server, term))
        .chain(
            matches
                .episodes
                .iter()
                .map(|episode| episode_hint(episode, server, term)),
        )
        .collect::<Vec<_>>();
    Ok(Json(
        json!({"TotalRecordCount": hints.len(), "SearchHints": hints}),
    ))
}

fn search_types(query: &CatalogQuery) -> (bool, bool) {
    let mut present = false;
    let mut works = false;
    let mut episodes = false;
    for kind in [
        query.include_item_types.as_deref(),
        query.media_types.as_deref(),
    ]
    .into_iter()
    .flatten()
    .flat_map(|types| types.split(','))
    .map(str::trim)
    .filter(|kind| !kind.is_empty())
    {
        present = true;
        let kind = kind.to_ascii_lowercase();
        works |= matches!(kind.as_str(), "movie" | "series" | "tv" | "video");
        episodes |= matches!(kind.as_str(), "episode" | "video");
    }
    (works || !present, episodes || !present)
}

fn work_hint(work: &MediaWork, server_id: &str, term: &str) -> Value {
    let id = format!("work_{}", work.id);
    json!({
        "Id": id, "ItemId": id, "Name": work.title, "MatchedTerm": term,
        "Type": if work.media_type == "movie" { "Movie" } else { "Series" },
        "ProductionYear": work.year, "PrimaryImageTag": image_path_tag(work.poster_path.as_deref()),
        "ServerId": server_id, "ProviderIds": work.tmdb_id.map(|id| json!({"Tmdb": id.to_string()}))
    })
}

fn episode_hint(hit: &EpisodeMatch, server_id: &str, term: &str) -> Value {
    let episode = &hit.episode;
    let (work, season, number) = (
        episode.work_id,
        episode.season_number,
        episode.episode_number,
    );
    let id = format!("ep_{work}_{season}_{number}");
    let title = episode
        .title
        .clone()
        .unwrap_or_else(|| format!("第 {number} 集"));
    json!({
        "Id": id, "ItemId": id, "Name": title, "MatchedTerm": term, "Type": "Episode",
        "SeriesName": hit.series_name, "SeasonId": format!("season_{work}_{season}"),
        "IndexNumber": number, "ParentIndexNumber": season,
        "PrimaryImageTag": image_path_tag(episode.still_path.as_deref()), "ServerId": server_id
    })
}
