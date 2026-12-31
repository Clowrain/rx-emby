mod mutations;

pub(crate) use mutations::{
    add_collection_items, add_playlist_items, create_collection, create_playlist, delete_list,
    move_playlist_item, remove_collection_items, remove_playlist_items,
};

use crate::{
    auth::{authenticate, target_user},
    forbidden, invalid, missing, repository, ApiResult, CatalogPage, EmbyApiState, EmbyQuery,
};
use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use rx_core::models::User;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Playlist,
    Collection,
}

impl ListKind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Playlist => "pl_",
            Self::Collection => "col_",
        }
    }
}

#[derive(Clone, Copy)]
pub struct ListTarget {
    pub kind: ListKind,
    pub id: i64,
}

impl ListTarget {
    fn parse(raw: &str, kind: ListKind) -> ApiResult<Self> {
        Ok(Self {
            kind,
            id: parse_id(raw, kind.prefix())?,
        })
    }

    fn emby_id(self) -> String {
        format!("{}{}", self.kind.prefix(), self.id)
    }
}

pub struct CreateList<'a> {
    pub kind: ListKind,
    pub name: &'a str,
    pub media_type: &'a str,
    pub parent_id: Option<&'a str>,
    pub locked: bool,
    pub item_ids: &'a [String],
}

pub enum ListChange<'a> {
    Add(&'a [String]),
    RemoveItems(&'a [String]),
    RemoveEntries(&'a [i64]),
    Move {
        entry_or_item_id: &'a str,
        index: i32,
    },
    Delete,
}

pub enum ListAccess<T> {
    Allowed(T),
    Forbidden,
    Missing,
}

#[async_trait]
pub trait PlaylistRepo: Send + Sync {
    /// Creates the list and its entries atomically, preserving playlist order and duplicates.
    async fn create(&self, owner: &User, list: CreateList<'_>) -> rx_core::Result<i64>;
    /// Applies list ownership and item visibility before counting and paginating.
    async fn entries(
        &self,
        user: &User,
        list: ListTarget,
        offset: usize,
        limit: Option<usize>,
    ) -> rx_core::Result<ListAccess<CatalogPage>>;
    /// Checks ownership within the transaction, updates ordering, and returns the owner for notification.
    async fn change(
        &self,
        user: &User,
        list: ListTarget,
        change: ListChange<'_>,
    ) -> rx_core::Result<ListAccess<Option<String>>>;
}

fn authorized<T>(access: ListAccess<T>) -> ApiResult<T> {
    match access {
        ListAccess::Allowed(value) => Ok(value),
        ListAccess::Forbidden => Err(forbidden("无权访问该列表")),
        ListAccess::Missing => Err(missing("列表不存在")),
    }
}

#[derive(Default, Deserialize)]
pub(crate) struct ListQuery {
    api_key: Option<String>,
    user_id: Option<String>,
    name: Option<String>,
    ids: Option<String>,
    entry_ids: Option<String>,
    media_type: Option<String>,
    parent_id: Option<String>,
    is_locked: Option<bool>,
    #[serde(default)]
    start_index: usize,
    limit: Option<usize>,
}

impl ListQuery {
    async fn user(
        &self,
        state: &EmbyApiState,
        headers: &HeaderMap,
        payload: &Value,
    ) -> ApiResult<User> {
        let caller = authenticate(state, headers, self.api_key.as_deref()).await?;
        let requested = self
            .user_id
            .as_deref()
            .or_else(|| payload["UserId"].as_str());
        target_user(state, caller.user, requested).await
    }
}

fn parse_id(raw: &str, prefix: &str) -> ApiResult<i64> {
    raw.strip_prefix(prefix)
        .unwrap_or(raw)
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("无效的列表 ID"))
}

async fn list_entries(
    state: &EmbyApiState,
    headers: &HeaderMap,
    query: ListQuery,
    target: ListTarget,
) -> ApiResult<Json<Value>> {
    let user = query.user(state, headers, &Value::Null).await?;
    let entries = state
        .playlists
        .entries(&user, target, query.start_index, query.limit)
        .await
        .map_err(repository)?;
    Ok(authorized(entries)?.response(i64::try_from(query.start_index).unwrap_or(i64::MAX)))
}

pub(crate) async fn get_playlist_items(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    EmbyQuery(query): EmbyQuery<ListQuery>,
) -> ApiResult<Json<Value>> {
    list_entries(
        &state,
        &headers,
        query,
        ListTarget::parse(&id, ListKind::Playlist)?,
    )
    .await
}

pub(crate) async fn get_collection_items(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    EmbyQuery(query): EmbyQuery<ListQuery>,
) -> ApiResult<Json<Value>> {
    list_entries(
        &state,
        &headers,
        query,
        ListTarget::parse(&id, ListKind::Collection)?,
    )
    .await
}
