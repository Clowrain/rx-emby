use axum::{
    extract::{Path, State},
    http::StatusCode,
    middleware,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use rx_core::{
    models::{NewChannelRule, NewSubscription, SubscriptionKind, SubscriptionPatch, VaultMode},
    repo::{IngestRepo, Page},
    Error,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ingest::resolve_chat_id;

use super::{
    authenticate, internal,
    p115::import::{insert_task, task_input},
    AdminResult, AdminState,
};

const ALL_ITEMS: Page = Page {
    offset: 0,
    limit: u32::MAX,
};

pub(super) fn router(state: &AdminState) -> Router<AdminState> {
    Router::new()
        .route("/status", get(status))
        .route(
            "/subscriptions",
            get(subscriptions).post(create_subscription),
        )
        .route(
            "/subscriptions/:id",
            axum::routing::patch(update_subscription).delete(delete_subscription),
        )
        .route("/subscriptions/:id/run", post(run_subscription))
        .route("/channels", get(channels).post(create_channel))
        .route("/channels/:id", axum::routing::delete(delete_channel))
        .route("/search", post(search))
        .route("/search/enqueue", post(enqueue))
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate))
}

async fn status(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let db = &state.repos.db;
    let (subscriptions, channels): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM ingest_subscriptions WHERE enabled = 1),
                (SELECT count(*) FROM ingest_channel_rules WHERE enabled = 1)",
    )
    .fetch_one(db.read_pool())
    .await
    .map_err(internal)?;
    let last_poll_at = db
        .ingest_last_poll_at()
        .await
        .map_err(internal)?
        .and_then(|seconds| DateTime::<Utc>::from_timestamp(seconds, 0));
    Ok(Json(json!({
        "telegram_enabled": state.ingest.telegram_enabled(),
        "bot_running": state.ingest.bot_running(),
        "search_providers": state.ingest.search.providers(),
        "active_subscriptions": subscriptions,
        "active_channel_rules": channels,
        "last_poll_at": last_poll_at,
    })))
}

async fn subscriptions(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let subscriptions = state
        .repos
        .db
        .list_subscriptions(ALL_ITEMS)
        .await
        .map_err(internal)?;
    Ok(Json(json!({"items": subscriptions})))
}

#[derive(Deserialize)]
struct CreateSubscription {
    kind: SubscriptionKind,
    title: String,
    tmdb_id: Option<i32>,
    media_type: Option<String>,
    query: Option<String>,
    vault_mode: VaultMode,
    #[serde(default)]
    quality_keywords: Vec<String>,
    #[serde(default)]
    exclude_keywords: Vec<String>,
}

async fn create_subscription(
    State(state): State<AdminState>,
    Json(body): Json<CreateSubscription>,
) -> AdminResult<Json<Value>> {
    let subscription = NewSubscription {
        kind: body.kind,
        title: required_text(&body.title, "订阅标题不能为空")?.to_owned(),
        tmdb_id: body.tmdb_id,
        media_type: body.media_type,
        query: body.query,
        vault_mode: body.vault_mode,
        quality_keywords: body.quality_keywords,
        exclude_keywords: body.exclude_keywords,
        enabled: true,
    };
    let subscription = state
        .repos
        .db
        .create_subscription(&subscription)
        .await
        .map_err(ingest_error)?;
    Ok(Json(json!({"item": subscription})))
}

async fn update_subscription(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
    Json(mut patch): Json<SubscriptionPatch>,
) -> AdminResult<Json<Value>> {
    if let Some(title) = &mut patch.title {
        *title = required_text(title, "订阅标题不能为空")?.to_owned();
    }
    let subscription = state
        .repos
        .db
        .update_subscription(id, &patch)
        .await
        .map_err(ingest_error)?
        .ok_or_else(|| missing("订阅", id))?;
    Ok(Json(json!({"item": subscription})))
}

async fn delete_subscription(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    if !state
        .repos
        .db
        .delete_subscription(id)
        .await
        .map_err(internal)?
    {
        return Err(missing("订阅", id));
    }
    Ok(Json(json!({"ok": true})))
}

async fn run_subscription(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    let enqueued = state
        .ingest
        .subscriptions
        .run_subscription(id)
        .await
        .map_err(ingest_error)?;
    Ok(Json(json!({"ok": true, "enqueued": enqueued})))
}

async fn channels(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let channels = state
        .repos
        .db
        .list_channel_rules(ALL_ITEMS)
        .await
        .map_err(internal)?;
    Ok(Json(json!({"items": channels})))
}

#[derive(Deserialize)]
struct CreateChannel {
    chat_id: String,
    name: String,
    #[serde(default)]
    include_keywords: Vec<String>,
    #[serde(default)]
    exclude_keywords: Vec<String>,
    vault_mode: VaultMode,
}

async fn create_channel(
    State(state): State<AdminState>,
    Json(body): Json<CreateChannel>,
) -> AdminResult<Json<Value>> {
    let name = required_text(&body.name, "频道名称不能为空")?.to_owned();
    let chat_id = resolve_chat_id(&state.config.ingest, &body.chat_id)
        .await
        .map_err(ingest_error)?;
    let rule = NewChannelRule {
        chat_id: chat_id.to_string(),
        name,
        include_keywords: body.include_keywords,
        exclude_keywords: body.exclude_keywords,
        vault_mode: body.vault_mode,
        enabled: true,
    };
    let rule = state
        .repos
        .db
        .create_channel_rule(&rule)
        .await
        .map_err(ingest_error)?;
    Ok(Json(json!({"item": rule})))
}

async fn delete_channel(
    State(state): State<AdminState>,
    Path(id): Path<i64>,
) -> AdminResult<Json<Value>> {
    if !state
        .repos
        .db
        .delete_channel_rule(id)
        .await
        .map_err(internal)?
    {
        return Err(missing("频道规则", id));
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct SearchRequest {
    query: String,
    provider: Option<String>,
}

async fn search(
    State(state): State<AdminState>,
    Json(body): Json<SearchRequest>,
) -> AdminResult<Json<Value>> {
    let query = required_text(&body.query, "搜索关键词不能为空")?;
    let (entries, errors) = state
        .ingest
        .search
        .search_with_errors(query, body.provider.as_deref())
        .await;
    let items: Vec<_> = entries
        .into_iter()
        .map(|entry| {
            json!({
                "title": entry.title,
                "url": entry.url,
                "source_name": entry.source_name,
                "provider": entry.source_name,
                "input_kind": entry.input_kind,
                "link_kind": entry.input_kind,
                "size_text": entry.size_text,
                "published_at": entry.published_at,
            })
        })
        .collect();
    Ok(Json(json!({
        "items": items,
        "providers_count": state.ingest.search.providers().len(),
        "errors": errors,
    })))
}

#[derive(Deserialize)]
struct EnqueueRequest {
    url: String,
    mode: VaultMode,
    receive_code: Option<String>,
}

async fn enqueue(
    State(state): State<AdminState>,
    Json(body): Json<EnqueueRequest>,
) -> AdminResult<Json<Value>> {
    let input = task_input(body.url.trim(), body.mode, body.receive_code.as_deref())
        .map_err(ingest_error)?;
    let mut tx = state
        .repos
        .db
        .write_pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(internal)?;
    let task_id = insert_task(&mut tx, &input).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(Json(
        json!({"created": task_id.is_some(), "task_id": task_id}),
    ))
}

fn required_text<'a>(text: &'a str, message: &str) -> AdminResult<&'a str> {
    let text = text.trim();
    if text.is_empty() {
        return Err((StatusCode::BAD_REQUEST, message.into()));
    }
    Ok(text)
}

fn missing(resource: &str, id: i64) -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, format!("找不到{resource} {id}"))
}

fn ingest_error(error: Error) -> (StatusCode, String) {
    match &error {
        Error::InvalidInput(_) => (StatusCode::BAD_REQUEST, error.to_string()),
        Error::NotFound(_) => (StatusCode::NOT_FOUND, error.to_string()),
        Error::Conflict(_) => (StatusCode::CONFLICT, error.to_string()),
        _ => internal(error),
    }
}
