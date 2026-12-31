use super::{authorized, parse_id, CreateList, ListChange, ListKind, ListQuery, ListTarget};
use crate::{
    ids::{parse_episode_id, parse_season_id, parse_work_id},
    invalid,
    playback::accessible_work,
    repository, ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use rx_core::models::User;
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Arc};

fn parse_csv_ids(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
fn body_ids(query: Option<&str>, body: &Value, key: &str) -> Vec<String> {
    if let Some(value) = query {
        return parse_csv_ids(Some(value));
    }
    match body.get(key) {
        Some(Value::String(value)) => parse_csv_ids(Some(value)),
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(Value::as_str)
            .flat_map(|s| parse_csv_ids(Some(s)))
            .collect(),
        _ => Vec::new(),
    }
}
fn text<'a>(query: &'a Option<String>, body: &'a Value, key: &str) -> Option<&'a str> {
    query
        .as_deref()
        .or_else(|| body.get(key).and_then(Value::as_str))
}

async fn verify_works(state: &EmbyApiState, user: &User, ids: &[String]) -> ApiResult<()> {
    let work_ids = ids
        .iter()
        .map(|id| {
            parse_episode_id(id)
                .map(|entry| entry.0)
                .or_else(|| parse_season_id(id).map(|entry| entry.0))
                .or_else(|| parse_work_id(id))
                .filter(|id| *id > 0)
                .ok_or_else(|| invalid("无效的媒体 ID"))
        })
        .collect::<ApiResult<HashSet<_>>>()?;
    for id in work_ids {
        accessible_work(state, user, id).await?;
    }
    Ok(())
}

fn list_fields<'a>(
    kind: ListKind,
    query: &'a ListQuery,
    body: &'a Value,
    item_ids: &'a [String],
) -> ApiResult<CreateList<'a>> {
    let name = text(&query.name, body, "Name");
    let media_type = text(&query.media_type, body, "MediaType").unwrap_or("Video");
    let parent_id = text(&query.parent_id, body, "ParentId");
    if name.is_some_and(|name| name.trim().is_empty() || name.chars().count() > 255)
        || media_type.chars().count() > 32
        || parent_id.is_some_and(|id| id.chars().count() > 64)
    {
        return Err(invalid("列表字段长度无效"));
    }
    let default_name = match kind {
        ListKind::Playlist => "未命名播放列表",
        ListKind::Collection => "未命名合集",
    };
    Ok(CreateList {
        kind,
        item_ids,
        parent_id,
        media_type,
        name: name.map(str::trim).unwrap_or(default_name),
        locked: query
            .is_locked
            .or_else(|| body["IsLocked"].as_bool())
            .unwrap_or(false),
    })
}

async fn create(
    state: &EmbyApiState,
    headers: &HeaderMap,
    query: &ListQuery,
    body: Value,
    kind: ListKind,
) -> ApiResult<Json<Value>> {
    let user = query.user(state, headers, &body).await?;
    let ids = body_ids(query.ids.as_deref(), &body, "Ids");
    let list = list_fields(kind, query, &body, &ids)?;
    verify_works(state, &user, &ids).await?;
    let name = list.name;
    let id = state
        .playlists
        .create(&user, list)
        .await
        .map_err(repository)?;
    let target = ListTarget { kind, id };
    notify(state, Some(&user.id), "ItemsAdded", target);
    Ok(Json(json!({"Id": target.emby_id(), "Name": name})))
}

pub(crate) async fn create_playlist(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<ListQuery>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    create(
        &state,
        &headers,
        &query,
        body.map(|Json(body)| body).unwrap_or_default(),
        ListKind::Playlist,
    )
    .await
}

pub(crate) async fn create_collection(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<ListQuery>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    create(
        &state,
        &headers,
        &query,
        body.map(|Json(body)| body).unwrap_or_default(),
        ListKind::Collection,
    )
    .await
}

fn notify(state: &EmbyApiState, owner: Option<&str>, event: &str, target: ListTarget) {
    let mut data = json!({
        "ItemsAdded": [], "ItemsUpdated": [], "ItemsRemoved": [], "FoldersAddedTo": [], "FoldersRemovedFrom": []
    });
    data[event] = json!([target.emby_id()]);
    state.session_hub.broadcast(owner, "LibraryChanged", data);
}

async fn change(
    state: &EmbyApiState,
    user: &User,
    target: ListTarget,
    change: ListChange<'_>,
) -> ApiResult<StatusCode> {
    let event = match &change {
        ListChange::Add(ids) => {
            verify_works(state, user, ids).await?;
            "ItemsAdded"
        }
        ListChange::Move { .. } => "ItemsUpdated",
        ListChange::RemoveEntries(_) | ListChange::RemoveItems(_) | ListChange::Delete => {
            "ItemsRemoved"
        }
    };
    let outcome = state
        .playlists
        .change(user, target, change)
        .await
        .map_err(repository)?;
    let owner = authorized(outcome)?;
    state.images.invalidate_item(&target.emby_id()).await;
    notify(state, owner.as_deref(), event, target);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Clone, Copy)]
enum EntryOperation {
    Add,
    Remove,
}

struct EntryRequest<'a> {
    query: ListQuery,
    body: Value,
    id: &'a str,
    kind: ListKind,
    operation: EntryOperation,
}

async fn change_entries(
    state: &EmbyApiState,
    headers: &HeaderMap,
    request: EntryRequest<'_>,
) -> ApiResult<StatusCode> {
    let EntryRequest {
        query,
        body,
        id,
        kind,
        operation,
    } = request;
    let user = query.user(state, headers, &body).await?;
    let target = ListTarget::parse(id, kind)?;
    let ids = body_ids(query.ids.as_deref(), &body, "Ids");
    let entries = body_ids(query.entry_ids.as_deref(), &body, "EntryIds");
    let entries = if kind == ListKind::Playlist && matches!(operation, EntryOperation::Remove) {
        entries
            .iter()
            .map(|id| parse_id(id, "ple_"))
            .collect::<ApiResult<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let edit = match operation {
        EntryOperation::Add => ListChange::Add(&ids),
        EntryOperation::Remove if !entries.is_empty() => ListChange::RemoveEntries(&entries),
        EntryOperation::Remove => ListChange::RemoveItems(&ids),
    };
    change(state, &user, target, edit).await
}

macro_rules! entry_mutation {
    ($handler:ident, $kind:ident, $operation:ident) => {
        pub(crate) async fn $handler(
            State(state): State<Arc<EmbyApiState>>,
            headers: HeaderMap,
            Path(id): Path<String>,
            EmbyQuery(query): EmbyQuery<ListQuery>,
            body: Option<Json<Value>>,
        ) -> ApiResult<StatusCode> {
            change_entries(
                &state,
                &headers,
                EntryRequest {
                    query,
                    body: body.map(|Json(body)| body).unwrap_or_default(),
                    id: &id,
                    kind: ListKind::$kind,
                    operation: EntryOperation::$operation,
                },
            )
            .await
        }
    };
}

entry_mutation!(add_playlist_items, Playlist, Add);
entry_mutation!(remove_playlist_items, Playlist, Remove);
entry_mutation!(add_collection_items, Collection, Add);
entry_mutation!(remove_collection_items, Collection, Remove);

pub(crate) async fn move_playlist_item(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path((id, entry, index)): Path<(String, String, i32)>,
    EmbyQuery(query): EmbyQuery<ListQuery>,
) -> ApiResult<StatusCode> {
    let user = query.user(&state, &headers, &Value::Null).await?;
    let target = ListTarget::parse(&id, ListKind::Playlist)?;
    change(
        &state,
        &user,
        target,
        ListChange::Move {
            entry_or_item_id: &entry,
            index,
        },
    )
    .await
}

pub(crate) async fn delete_list(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    EmbyQuery(query): EmbyQuery<ListQuery>,
) -> ApiResult<StatusCode> {
    let user = query.user(&state, &headers, &Value::Null).await?;
    let kind = match id.split_once('_').map(|(prefix, _)| prefix) {
        Some("pl") => ListKind::Playlist,
        Some("col") => ListKind::Collection,
        _ => return Err(invalid("无效的列表 ID")),
    };
    change(
        &state,
        &user,
        ListTarget::parse(&id, kind)?,
        ListChange::Delete,
    )
    .await
}
