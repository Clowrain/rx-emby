use async_trait::async_trait;

use super::Page;
use crate::{
    models::{ChannelRule, NewChannelRule, NewSubscription, Subscription, SubscriptionPatch},
    Result,
};

#[async_trait]
pub trait IngestRepo: Send + Sync {
    async fn create_subscription(&self, subscription: &NewSubscription) -> Result<Subscription>;
    async fn get_subscription(&self, id: i64) -> Result<Option<Subscription>>;
    async fn list_subscriptions(&self, page: Page) -> Result<Vec<Subscription>>;
    async fn list_enabled_subscriptions(&self) -> Result<Vec<Subscription>>;
    /// Includes subscriptions that have never been checked.
    async fn list_due_subscriptions(&self, checked_before_or_at: i64) -> Result<Vec<Subscription>>;
    async fn update_subscription(
        &self,
        id: i64,
        patch: &SubscriptionPatch,
    ) -> Result<Option<Subscription>>;
    async fn delete_subscription(&self, id: i64) -> Result<bool>;
    async fn record_subscription_check(&self, id: i64, checked_at: i64) -> Result<bool>;
    async fn record_subscription_match(&self, id: i64, matched_at: i64) -> Result<bool>;

    async fn create_channel_rule(&self, rule: &NewChannelRule) -> Result<ChannelRule>;
    async fn get_channel_rule(&self, id: i64) -> Result<Option<ChannelRule>>;
    async fn list_channel_rules(&self, page: Page) -> Result<Vec<ChannelRule>>;
    async fn list_enabled_channel_rules(&self, chat_id: &str) -> Result<Vec<ChannelRule>>;
    async fn update_channel_rule(
        &self,
        id: i64,
        rule: &NewChannelRule,
    ) -> Result<Option<ChannelRule>>;
    async fn delete_channel_rule(&self, id: i64) -> Result<bool>;
    async fn record_channel_rule_match(&self, id: i64) -> Result<bool>;

    async fn tg_update_offset(&self) -> Result<Option<i64>>;
    async fn set_tg_update_offset(&self, offset: i64) -> Result<()>;
    async fn ingest_last_poll_at(&self) -> Result<Option<i64>>;
    async fn set_ingest_last_poll_at(&self, polled_at: i64) -> Result<()>;
}
