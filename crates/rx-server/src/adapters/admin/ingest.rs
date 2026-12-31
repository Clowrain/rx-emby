use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rx_admin_api::ports::ingest::{
    AdminIngestPort, CreateChannel, CreateSubscription, EnqueueRequest, SearchRequest,
};
use rx_admin_api::{AdminError, AdminErrorKind};
use rx_core::{
    models::{NewChannelRule, NewSubscription, SubscriptionPatch},
    repo::{IngestRepo, Page},
    Error,
};
use serde_json::{json, Value};

use crate::ingest::resolve_chat_id;

use super::{
    internal,
    p115::import::{insert_task, task_input},
    AdminAdapter, AdminResult,
};

#[async_trait]
impl AdminIngestPort for AdminAdapter {
    async fn status(&self) -> AdminResult<Value> {
        let db = &self.repos.db;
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
        Ok(json!({
            "telegram_enabled": self.ingest.telegram_enabled(),
            "bot_running": self.ingest.bot_running(),
            "search_providers": self.ingest.search.providers(),
            "active_subscriptions": subscriptions,
            "active_channel_rules": channels,
            "last_poll_at": last_poll_at,
        }))
    }

    async fn subscriptions(&self) -> AdminResult<Value> {
        let subscriptions = self
            .repos
            .db
            .list_subscriptions(ALL_ITEMS)
            .await
            .map_err(internal)?;
        Ok(json!({"items": subscriptions}))
    }

    async fn create_subscription(&self, body: CreateSubscription) -> AdminResult<Value> {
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
        let subscription = self
            .repos
            .db
            .create_subscription(&subscription)
            .await
            .map_err(ingest_error)?;
        Ok(json!({"item": subscription}))
    }

    async fn update_subscription(
        &self,
        id: i64,
        mut patch: SubscriptionPatch,
    ) -> AdminResult<Value> {
        if let Some(title) = &mut patch.title {
            *title = required_text(title, "订阅标题不能为空")?.to_owned();
        }
        let subscription = self
            .repos
            .db
            .update_subscription(id, &patch)
            .await
            .map_err(ingest_error)?
            .ok_or_else(|| missing("订阅", id))?;
        Ok(json!({"item": subscription}))
    }

    async fn delete_subscription(&self, id: i64) -> AdminResult<Value> {
        if !self
            .repos
            .db
            .delete_subscription(id)
            .await
            .map_err(internal)?
        {
            return Err(missing("订阅", id));
        }
        Ok(json!({"ok": true}))
    }

    async fn run_subscription(&self, id: i64) -> AdminResult<Value> {
        let enqueued = self
            .ingest
            .subscriptions
            .run_subscription(id)
            .await
            .map_err(ingest_error)?;
        Ok(json!({"ok": true, "enqueued": enqueued}))
    }

    async fn channels(&self) -> AdminResult<Value> {
        let channels = self
            .repos
            .db
            .list_channel_rules(ALL_ITEMS)
            .await
            .map_err(internal)?;
        Ok(json!({"items": channels}))
    }

    async fn create_channel(&self, body: CreateChannel) -> AdminResult<Value> {
        let name = required_text(&body.name, "频道名称不能为空")?.to_owned();
        let chat_id = resolve_chat_id(&self.config.ingest, &body.chat_id)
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
        let rule = self
            .repos
            .db
            .create_channel_rule(&rule)
            .await
            .map_err(ingest_error)?;
        Ok(json!({"item": rule}))
    }

    async fn delete_channel(&self, id: i64) -> AdminResult<Value> {
        if !self
            .repos
            .db
            .delete_channel_rule(id)
            .await
            .map_err(internal)?
        {
            return Err(missing("频道规则", id));
        }
        Ok(json!({"ok": true}))
    }

    async fn search(&self, body: SearchRequest) -> AdminResult<Value> {
        let query = required_text(&body.query, "搜索关键词不能为空")?;
        let (entries, errors) = self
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
        Ok(json!({
            "items": items,
            "providers_count": self.ingest.search.providers().len(),
            "errors": errors,
        }))
    }

    async fn enqueue(&self, body: EnqueueRequest) -> AdminResult<Value> {
        let input = task_input(body.url.trim(), body.mode, body.receive_code.as_deref())
            .map_err(ingest_error)?;
        let mut tx = self
            .repos
            .db
            .write_pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(internal)?;
        let task_id = insert_task(&mut tx, &input).await.map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({"created": task_id.is_some(), "task_id": task_id}))
    }
}

const ALL_ITEMS: Page = Page {
    offset: 0,
    limit: u32::MAX,
};

fn required_text<'a>(text: &'a str, message: &str) -> AdminResult<&'a str> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AdminError(AdminErrorKind::InvalidInput, message.into()));
    }
    Ok(text)
}

fn missing(resource: &str, id: i64) -> AdminError {
    AdminError(AdminErrorKind::NotFound, format!("找不到{resource} {id}"))
}

fn ingest_error(error: Error) -> AdminError {
    match &error {
        Error::InvalidInput(_) => AdminError(AdminErrorKind::InvalidInput, error.to_string()),
        Error::NotFound(_) => AdminError(AdminErrorKind::NotFound, error.to_string()),
        Error::Conflict(_) => AdminError(AdminErrorKind::Conflict, error.to_string()),
        _ => internal(error),
    }
}
