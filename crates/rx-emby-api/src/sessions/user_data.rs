use crate::{
    auth::{scoped_user, AuthQuery},
    missing,
    playback::{accessible_work, indexed_source, source_folder, ItemId},
    repository, ApiResult, EmbyApiState, EmbyQuery,
};
use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use chrono::{DateTime, Utc};
use rx_core::{models::User, repo::PlayHistoryRepo};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryScope {
    Work,
    Season(i32),
    Episode(i32, i32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryTarget {
    pub work_id: i64,
    pub tmdb_id: Option<i32>,
    pub media_type: String,
    pub scope: HistoryScope,
    pub source_id: Option<i64>,
}

#[derive(Clone, Copy)]
pub struct ProgressUpdate {
    pub position_ticks: i64,
    pub duration_ticks: i64,
    pub played: bool,
    pub count_completion: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
pub struct HistoryChange {
    #[serde(alias = "playbackPositionTicks")]
    pub playback_position_ticks: Option<i64>,
    #[serde(alias = "played")]
    pub played: Option<bool>,
    #[serde(alias = "isFavorite")]
    pub is_favorite: Option<bool>,
    #[serde(alias = "playCount")]
    pub play_count: Option<i32>,
    #[serde(alias = "lastPlayedDate")]
    pub last_played_date: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub hidden_from_resume: Option<bool>,
}

#[async_trait]
pub trait UserDataRepo: PlayHistoryRepo {
    /// Applies the patch atomically across history and favorites, then returns the Emby UserData projection.
    async fn update(
        &self,
        user_id: &str,
        target: &HistoryTarget,
        change: HistoryChange,
    ) -> rx_core::Result<Value>;

    /// Keeps played state on heartbeats, and increments play count once per reported completion.
    async fn record_progress(
        &self,
        user_id: &str,
        target: &HistoryTarget,
        progress: ProgressUpdate,
    ) -> rx_core::Result<Value>;
}

pub(super) async fn history_target(
    state: &EmbyApiState,
    user: &User,
    item: ItemId,
) -> ApiResult<HistoryTarget> {
    let (work_id, scope, source_id) = match item {
        ItemId::Work(id) => (id, HistoryScope::Work, None),
        ItemId::Season(id, season) => (id, HistoryScope::Season(season), None),
        ItemId::Episode(id, season, episode) => (id, HistoryScope::Episode(season, episode), None),
        ItemId::Source(id) => {
            let source = indexed_source(state, id).await?;
            let work = source_folder(state, &source)
                .await?
                .work_id
                .ok_or_else(|| missing("媒体不存在"))?;
            (
                work,
                HistoryScope::Episode(source.season_number, source.episode_number),
                Some(id),
            )
        }
    };
    let work = accessible_work(state, user, work_id).await?;
    let scope = if source_id.is_some() && work.media_type != "tv" {
        HistoryScope::Work
    } else {
        scope
    };
    Ok(HistoryTarget {
        work_id,
        scope,
        source_id,
        tmdb_id: work.tmdb_id,
        media_type: work.media_type,
    })
}

pub(super) fn broadcast_user_data(
    state: &EmbyApiState,
    user_id: &str,
    item_id: &str,
    mut data: Value,
) {
    if let Some(fields) = data.as_object_mut() {
        fields.insert("Key".into(), json!(item_id));
        fields.insert("ItemId".into(), json!(item_id));
    }
    state.session_hub.broadcast(
        Some(user_id),
        "UserDataChanged",
        json!({"UserId": user_id, "UserDataList": [data]}),
    );
}

async fn change_history(
    state: &EmbyApiState,
    user: &User,
    item: &str,
    mut change: HistoryChange,
) -> ApiResult<Json<Value>> {
    let target = history_target(state, user, ItemId::parse(item)?).await?;
    change.playback_position_ticks = change
        .playback_position_ticks
        .map(|position| position.max(0));
    let data = state
        .user_data
        .update(&user.id, &target, change)
        .await
        .map_err(repository)?;
    broadcast_user_data(state, &user.id, item, data.clone());
    Ok(Json(data))
}

pub(crate) async fn post_user_item_data(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
    Path((user_id, item)): Path<(String, String)>,
    Json(change): Json<HistoryChange>,
) -> ApiResult<Json<Value>> {
    let user = scoped_user(&state, &headers, &query, Some(&user_id)).await?;
    change_history(&state, &user, &item, change).await
}

#[derive(Deserialize)]
pub(crate) struct HideQuery {
    api_key: Option<String>,
    hide: Option<bool>,
}

pub(crate) async fn post_hide_from_resume(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<HideQuery>,
    Path((user_id, item)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let query_auth = AuthQuery {
        api_key: query.api_key,
        user_id: None,
    };
    let user = scoped_user(&state, &headers, &query_auth, Some(&user_id)).await?;
    change_history(
        &state,
        &user,
        &item,
        HistoryChange {
            hidden_from_resume: Some(query.hide.unwrap_or(true)),
            ..HistoryChange::default()
        },
    )
    .await
}

macro_rules! history_mutation {
    ($handler:ident, $field:ident, $value:literal) => {
        pub(crate) async fn $handler(
            State(state): State<Arc<EmbyApiState>>,
            headers: HeaderMap,
            EmbyQuery(query): EmbyQuery<AuthQuery>,
            Path((user_id, item)): Path<(String, String)>,
        ) -> ApiResult<Json<Value>> {
            let user = scoped_user(&state, &headers, &query, Some(&user_id)).await?;
            change_history(
                &state,
                &user,
                &item,
                HistoryChange {
                    $field: Some($value),
                    ..HistoryChange::default()
                },
            )
            .await
        }
    };
}

history_mutation!(mark_item_played, played, true);
history_mutation!(unmark_item_played, played, false);
history_mutation!(mark_item_favorite, is_favorite, true);
history_mutation!(unmark_item_favorite, is_favorite, false);
