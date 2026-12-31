use crate::{
    ids::{parse_episode_id, parse_season_id, parse_work_id},
    invalid, missing, repository, upstream, ApiResult, EmbyApiState,
};
use axum::http::{header, HeaderMap};
use rx_core::models::{MediaSource, MediaWork, SyncFolder, User};
use rx_provider::{PlaybackRequest, SourceLocation};
use std::sync::Arc;
use tokio::task::JoinHandle;

#[derive(Clone, Copy)]
pub(crate) enum ItemId {
    Work(i64),
    Season(i64, i32),
    Episode(i64, i32, i32),
    Source(i64),
}

impl ItemId {
    pub(crate) fn parse(raw: &str) -> ApiResult<Self> {
        let item = match raw.split_once('_').map(|(prefix, _)| prefix) {
            Some("work" | "media") => parse_work_id(raw).map(Self::Work),
            Some("season") => parse_season_id(raw).map(|(id, season)| Self::Season(id, season)),
            Some("ep") => parse_episode_id(raw)
                .map(|(id, season, episode)| Self::Episode(id, season, episode)),
            _ => source_id(raw).ok().map(Self::Source),
        };
        item.ok_or_else(|| invalid("无效的媒体条目 ID"))
    }

    pub(crate) fn emby_id(self) -> String {
        match self {
            Self::Work(id) => format!("work_{id}"),
            Self::Season(id, season) => format!("season_{id}_{season}"),
            Self::Episode(id, season, episode) => format!("ep_{id}_{season}_{episode}"),
            Self::Source(id) => format!("src_{id}"),
        }
    }

    fn matches(self, work: Option<i64>, source: &MediaSource) -> bool {
        match self {
            Self::Work(id) => Some(id) == work,
            Self::Season(id, season) => Some(id) == work && season == source.season_number,
            Self::Episode(id, season, episode) => {
                Some(id) == work && (season, episode) == (source.season_number, source.episode_number)
            }
            Self::Source(id) => source.id == id,
        }
    }
}

pub(crate) fn source_id(raw: &str) -> ApiResult<i64> {
    raw.strip_prefix("src_")
        .unwrap_or(raw)
        .parse()
        .map_err(|_| invalid("无效的媒体源 ID"))
}

pub(crate) async fn accessible_work(
    state: &EmbyApiState,
    user: &User,
    id: i64,
) -> ApiResult<MediaWork> {
    let work = state
        .media
        .get_work(id)
        .await
        .map_err(repository)?
        .ok_or_else(|| missing("媒体不存在"))?;
    if !state
        .catalog
        .can_access_work(user, id)
        .await
        .map_err(repository)?
    {
        return Err(crate::forbidden("无权访问该媒体"));
    }
    Ok(work)
}

pub(crate) async fn source_folder(
    state: &EmbyApiState,
    source: &MediaSource,
) -> ApiResult<SyncFolder> {
    state
        .folders
        .get_folder(source.folder_id)
        .await
        .map_err(repository)?
        .filter(|folder| !folder.is_ignored)
        .ok_or_else(|| missing("播放源未关联到可用媒体"))
}

pub(crate) async fn indexed_source(state: &EmbyApiState, id: i64) -> ApiResult<MediaSource> {
    state
        .media
        .get_source(id)
        .await
        .map_err(repository)?
        .ok_or_else(|| missing("媒体源不存在"))
}

pub(crate) async fn checked_source(
    state: &EmbyApiState,
    user: &User,
    item: ItemId,
    source: MediaSource,
) -> ApiResult<MediaSource> {
    let folder = source_folder(state, &source).await?;
    if !item.matches(folder.work_id, &source)
        || (folder.episodes_unresolved && matches!(item, ItemId::Episode(..)))
    {
        return Err(missing("媒体源不属于当前条目"));
    }
    if let Some(work) = folder.work_id {
        accessible_work(state, user, work).await?;
    } else if !user.is_admin
        && !user
            .allowed_categories
            .iter()
            .any(|value| value == "*" || value == &folder.category)
    {
        return Err(crate::forbidden("无权访问该媒体"));
    }
    Ok(source)
}

pub(crate) async fn item_sources(
    state: &EmbyApiState,
    user: &User,
    item: ItemId,
) -> ApiResult<Vec<MediaSource>> {
    let (work_id, season, episode) = match item {
        ItemId::Source(id) => {
            let source = indexed_source(state, id).await?;
            return Ok(vec![checked_source(state, user, item, source).await?]);
        }
        ItemId::Work(id) => (id, None, None),
        ItemId::Season(id, season) => (id, Some(season), None),
        ItemId::Episode(id, season, episode) => (id, Some(season), Some((season, episode))),
    };
    let work = accessible_work(state, user, work_id).await?;
    let mut sources = state
        .media
        .list_sources(work_id, episode)
        .await
        .map_err(repository)?;
    if let Some(season) = season {
        sources.retain(|source| source.season_number == season);
    }
    if work.media_type == "tv" && episode.is_none() {
        if let Some(first) = sources.iter().min_by_key(|src| {
            (
                src.season_number == 0,
                src.season_number,
                src.episode_number,
            )
        }) {
            let episode = (first.season_number, first.episode_number);
            sources.retain(|source| (source.season_number, source.episode_number) == episode);
        }
    }
    sources.sort_by_key(|src| {
        (
            std::cmp::Reverse(src.priority_override.unwrap_or(src.priority_score)),
            src.id,
        )
    });
    Ok(sources)
}

pub(crate) async fn playback_url(
    state: &EmbyApiState,
    source: &MediaSource,
    path: &str,
    ua: &str,
) -> ApiResult<url::Url> {
    let response = state
        .providers
        .resolve_playback(&PlaybackRequest {
            source: SourceLocation {
                source_provider: source.source_provider,
                scope: source.provider_meta_json["scope"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                path: path.to_owned(),
                provider_meta_json: source.provider_meta_json.clone(),
            },
            user_agent: ua.to_owned(),
        })
        .await
        .map_err(upstream)?;
    if !matches!(response.url.scheme(), "http" | "https") || response.url.host_str().is_none() {
        return Err(upstream("播放源重定向地址无效"));
    }
    Ok(response.url)
}

pub(crate) fn prewarm(state: Arc<EmbyApiState>, source: MediaSource, ua: String) -> JoinHandle<()> {
    tokio::spawn(async move {
        let _ = playback_url(&state, &source, &source.path, &ua).await;
    })
}

pub(crate) fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}
