use async_trait::async_trait;
use rx_core::{
    models::{ChannelRule, NewChannelRule, NewSubscription, Subscription, SubscriptionPatch},
    repo::{IngestRepo, Page},
    Error, Result,
};
use sqlx::{sqlite::SqliteRow, types::Json, Row};

use crate::{repository_error, SqliteDatabase};

const TG_UPDATE_OFFSET: &str = "tg_update_offset";
const INGEST_LAST_POLL_AT: &str = "ingest_last_poll_at";

#[async_trait]
impl IngestRepo for SqliteDatabase {
    async fn create_subscription(&self, subscription: &NewSubscription) -> Result<Subscription> {
        sqlx::query(
            "INSERT INTO ingest_subscriptions
                (kind, title, tmdb_id, media_type, query, vault_mode,
                 quality_keywords, exclude_keywords, enabled)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(subscription.kind.as_str())
        .bind(&subscription.title)
        .bind(subscription.tmdb_id)
        .bind(&subscription.media_type)
        .bind(&subscription.query)
        .bind(subscription.vault_mode.as_str())
        .bind(Json(&subscription.quality_keywords))
        .bind(Json(&subscription.exclude_keywords))
        .bind(subscription.enabled)
        .try_map(decode_subscription)
        .fetch_one(self.write_pool())
        .await
        .map_err(repository_error)
    }

    async fn get_subscription(&self, id: i64) -> Result<Option<Subscription>> {
        sqlx::query("SELECT * FROM ingest_subscriptions WHERE id = ?")
            .bind(id)
            .try_map(decode_subscription)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn list_subscriptions(&self, page: Page) -> Result<Vec<Subscription>> {
        sqlx::query("SELECT * FROM ingest_subscriptions ORDER BY id DESC LIMIT ? OFFSET ?")
            .bind(page.limit)
            .bind(page.offset)
            .try_map(decode_subscription)
            .fetch_all(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn list_enabled_subscriptions(&self) -> Result<Vec<Subscription>> {
        sqlx::query("SELECT * FROM ingest_subscriptions WHERE enabled = 1 ORDER BY id")
            .try_map(decode_subscription)
            .fetch_all(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn list_due_subscriptions(&self, checked_before_or_at: i64) -> Result<Vec<Subscription>> {
        sqlx::query(
            "SELECT * FROM ingest_subscriptions
             WHERE enabled = 1 AND (last_checked_at IS NULL OR last_checked_at <= ?)
             ORDER BY last_checked_at, id",
        )
        .bind(checked_before_or_at)
        .try_map(decode_subscription)
        .fetch_all(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn update_subscription(
        &self,
        id: i64,
        patch: &SubscriptionPatch,
    ) -> Result<Option<Subscription>> {
        sqlx::query(
            "UPDATE ingest_subscriptions SET
                kind = COALESCE(?, kind),
                title = COALESCE(?, title),
                tmdb_id = CASE WHEN ? THEN ? ELSE tmdb_id END,
                media_type = CASE WHEN ? THEN ? ELSE media_type END,
                query = CASE WHEN ? THEN ? ELSE query END,
                vault_mode = COALESCE(?, vault_mode),
                quality_keywords = COALESCE(?, quality_keywords),
                exclude_keywords = COALESCE(?, exclude_keywords),
                enabled = COALESCE(?, enabled)
             WHERE id = ? RETURNING *",
        )
        .bind(patch.kind.map(|kind| kind.as_str()))
        .bind(&patch.title)
        .bind(patch.tmdb_id.is_some())
        .bind(patch.tmdb_id.flatten())
        .bind(patch.media_type.is_some())
        .bind(patch.media_type.as_ref().and_then(Option::as_deref))
        .bind(patch.query.is_some())
        .bind(patch.query.as_ref().and_then(Option::as_deref))
        .bind(patch.vault_mode.map(|mode| mode.as_str()))
        .bind(patch.quality_keywords.as_ref().map(Json))
        .bind(patch.exclude_keywords.as_ref().map(Json))
        .bind(patch.enabled)
        .bind(id)
        .try_map(decode_subscription)
        .fetch_optional(self.write_pool())
        .await
        .map_err(repository_error)
    }

    async fn delete_subscription(&self, id: i64) -> Result<bool> {
        sqlx::query("DELETE FROM ingest_subscriptions WHERE id = ?")
            .bind(id)
            .execute(self.write_pool())
            .await
            .map(|outcome| outcome.rows_affected() != 0)
            .map_err(repository_error)
    }

    async fn record_subscription_check(&self, id: i64, checked_at: i64) -> Result<bool> {
        sqlx::query(
            "UPDATE ingest_subscriptions
             SET last_checked_at = MAX(COALESCE(last_checked_at, ?1), ?1) WHERE id = ?2",
        )
        .bind(checked_at)
        .bind(id)
        .execute(self.write_pool())
        .await
        .map(|outcome| outcome.rows_affected() != 0)
        .map_err(repository_error)
    }

    async fn record_subscription_match(&self, id: i64, matched_at: i64) -> Result<bool> {
        sqlx::query(
            "UPDATE ingest_subscriptions
             SET last_matched_at = MAX(COALESCE(last_matched_at, ?1), ?1),
                 matched_count = matched_count + 1
             WHERE id = ?2",
        )
        .bind(matched_at)
        .bind(id)
        .execute(self.write_pool())
        .await
        .map(|outcome| outcome.rows_affected() != 0)
        .map_err(repository_error)
    }

    async fn create_channel_rule(&self, rule: &NewChannelRule) -> Result<ChannelRule> {
        sqlx::query(
            "INSERT INTO ingest_channel_rules
                (chat_id, name, include_keywords, exclude_keywords, vault_mode, enabled)
             VALUES (?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(&rule.chat_id)
        .bind(&rule.name)
        .bind(Json(&rule.include_keywords))
        .bind(Json(&rule.exclude_keywords))
        .bind(rule.vault_mode.as_str())
        .bind(rule.enabled)
        .try_map(decode_channel_rule)
        .fetch_one(self.write_pool())
        .await
        .map_err(repository_error)
    }

    async fn get_channel_rule(&self, id: i64) -> Result<Option<ChannelRule>> {
        sqlx::query("SELECT * FROM ingest_channel_rules WHERE id = ?")
            .bind(id)
            .try_map(decode_channel_rule)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn list_channel_rules(&self, page: Page) -> Result<Vec<ChannelRule>> {
        sqlx::query("SELECT * FROM ingest_channel_rules ORDER BY id DESC LIMIT ? OFFSET ?")
            .bind(page.limit)
            .bind(page.offset)
            .try_map(decode_channel_rule)
            .fetch_all(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn list_enabled_channel_rules(&self, chat_id: &str) -> Result<Vec<ChannelRule>> {
        sqlx::query(
            "SELECT * FROM ingest_channel_rules WHERE chat_id = ? AND enabled = 1 ORDER BY id",
        )
        .bind(chat_id)
        .try_map(decode_channel_rule)
        .fetch_all(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn update_channel_rule(
        &self,
        id: i64,
        rule: &NewChannelRule,
    ) -> Result<Option<ChannelRule>> {
        sqlx::query(
            "UPDATE ingest_channel_rules
             SET chat_id = ?, name = ?, include_keywords = ?, exclude_keywords = ?,
                 vault_mode = ?, enabled = ?
             WHERE id = ? RETURNING *",
        )
        .bind(&rule.chat_id)
        .bind(&rule.name)
        .bind(Json(&rule.include_keywords))
        .bind(Json(&rule.exclude_keywords))
        .bind(rule.vault_mode.as_str())
        .bind(rule.enabled)
        .bind(id)
        .try_map(decode_channel_rule)
        .fetch_optional(self.write_pool())
        .await
        .map_err(repository_error)
    }

    async fn delete_channel_rule(&self, id: i64) -> Result<bool> {
        sqlx::query("DELETE FROM ingest_channel_rules WHERE id = ?")
            .bind(id)
            .execute(self.write_pool())
            .await
            .map(|outcome| outcome.rows_affected() != 0)
            .map_err(repository_error)
    }

    async fn record_channel_rule_match(&self, id: i64) -> Result<bool> {
        sqlx::query(
            "UPDATE ingest_channel_rules SET matched_count = matched_count + 1 WHERE id = ?",
        )
        .bind(id)
        .execute(self.write_pool())
        .await
        .map(|outcome| outcome.rows_affected() != 0)
        .map_err(repository_error)
    }

    async fn tg_update_offset(&self) -> Result<Option<i64>> {
        self.ingest_state(TG_UPDATE_OFFSET).await
    }

    async fn set_tg_update_offset(&self, offset: i64) -> Result<()> {
        self.set_ingest_state(TG_UPDATE_OFFSET, offset).await
    }

    async fn ingest_last_poll_at(&self) -> Result<Option<i64>> {
        self.ingest_state(INGEST_LAST_POLL_AT).await
    }

    async fn set_ingest_last_poll_at(&self, polled_at: i64) -> Result<()> {
        self.set_ingest_state(INGEST_LAST_POLL_AT, polled_at).await
    }
}

impl SqliteDatabase {
    async fn ingest_state(&self, key: &str) -> Result<Option<i64>> {
        sqlx::query_scalar("SELECT value FROM ingest_kv WHERE key = ?")
            .bind(key)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn set_ingest_state(&self, key: &str, state: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO ingest_kv (key, value) VALUES (?, ?)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(state)
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        Ok(())
    }
}

fn decode_subscription(row: SqliteRow) -> sqlx::Result<Subscription> {
    Ok(Subscription {
        id: row.try_get("id")?,
        kind: decode_enum(&row, "kind")?,
        title: row.try_get("title")?,
        tmdb_id: row.try_get("tmdb_id")?,
        media_type: row.try_get("media_type")?,
        query: row.try_get("query")?,
        vault_mode: decode_enum(&row, "vault_mode")?,
        quality_keywords: row.try_get::<Json<_>, _>("quality_keywords")?.0,
        exclude_keywords: row.try_get::<Json<_>, _>("exclude_keywords")?.0,
        enabled: row.try_get("enabled")?,
        last_checked_at: row.try_get("last_checked_at")?,
        last_matched_at: row.try_get("last_matched_at")?,
        matched_count: row.try_get("matched_count")?,
        created_at: row.try_get("created_at")?,
    })
}

fn decode_channel_rule(row: SqliteRow) -> sqlx::Result<ChannelRule> {
    Ok(ChannelRule {
        id: row.try_get("id")?,
        chat_id: row.try_get("chat_id")?,
        name: row.try_get("name")?,
        include_keywords: row.try_get::<Json<_>, _>("include_keywords")?.0,
        exclude_keywords: row.try_get::<Json<_>, _>("exclude_keywords")?.0,
        vault_mode: decode_enum(&row, "vault_mode")?,
        enabled: row.try_get("enabled")?,
        matched_count: row.try_get("matched_count")?,
        created_at: row.try_get("created_at")?,
    })
}

fn decode_enum<T>(row: &SqliteRow, column: &str) -> sqlx::Result<T>
where
    T: std::str::FromStr<Err = Error>,
{
    row.try_get::<&str, _>(column)?
        .parse()
        .map_err(sqlx::Error::decode)
}
