use std::{collections::BTreeSet, io, sync::Arc, time::Duration};

use chrono::Utc;
use rx_core::{
    config::IngestSection,
    models::{VaultMode, VaultStage},
    repo::{IngestRepo, VaultRepo},
    Error, Result,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use crate::{enqueue::has_resource_link, enqueue_text, matches_keywords};

const POLL_TIMEOUT_SECS: u64 = 30;
const RETRY_DELAY: Duration = Duration::from_secs(5);

pub struct TelegramBotRunner {
    config: IngestSection,
    ingest: Arc<dyn IngestRepo>,
    vault: Arc<dyn VaultRepo>,
    client: reqwest::Client,
}

impl TelegramBotRunner {
    pub fn new(
        config: IngestSection,
        ingest: Arc<dyn IngestRepo>,
        vault: Arc<dyn VaultRepo>,
    ) -> Result<Self> {
        let mut client = reqwest::Client::builder()
            .timeout(Duration::from_secs(POLL_TIMEOUT_SECS + 10))
            .redirect(reqwest::redirect::Policy::none());
        if !config.tg_proxy_url.trim().is_empty() {
            let proxy = reqwest::Proxy::all(config.tg_proxy_url.trim())
                .map_err(|_| telegram_error("Telegram 代理地址无效"))?;
            client = client.proxy(proxy);
        }
        let client = client
            .build()
            .map_err(|_| telegram_error("Telegram 客户端初始化失败"))?;
        Ok(Self {
            config,
            ingest,
            vault,
            client,
        })
    }

    pub async fn run(&self, shutdown: CancellationToken) {
        if self.config.tg_bot_token.trim().is_empty() {
            return;
        }
        loop {
            let batch = tokio::select! {
                biased;
                _ = shutdown.cancelled() => return,
                batch = self.fetch_updates() => batch,
            };
            let outcome = match batch {
                Ok(updates) => self.apply_updates(updates, &shutdown).await,
                Err(error) => Err(error),
            };
            if let Err(error) = outcome {
                tracing::warn!(%error, "Telegram 轮询失败");
                tokio::select! {
                    _ = shutdown.cancelled() => return,
                    _ = sleep(RETRY_DELAY) => {}
                }
            }
        }
    }

    async fn fetch_updates(&self) -> Result<Vec<Update>> {
        let offset = self.ingest.tg_update_offset().await?.unwrap_or_default();
        self.request(
            "getUpdates",
            &json!({
                "offset": offset,
                "timeout": POLL_TIMEOUT_SECS,
                "allowed_updates": ["message", "channel_post"],
            }),
        )
        .await
    }

    async fn apply_updates(
        &self,
        updates: Vec<Update>,
        shutdown: &CancellationToken,
    ) -> Result<()> {
        for update in updates {
            if shutdown.is_cancelled() {
                break;
            }
            let reply = self.dispatch(update.message, update.channel_post).await?;
            // 回复失败时保留已经完成的入库和计数，避免重放整条消息。
            self.ingest
                .set_tg_update_offset(update.update_id + 1)
                .await?;
            if let Some((chat_id, text)) = reply {
                let sent = tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => break,
                    sent = self.send_message(chat_id, &text) => sent,
                };
                if let Err(error) = sent {
                    tracing::warn!(chat_id, %error, "Telegram 回复失败");
                }
            }
        }
        Ok(())
    }

    async fn dispatch(
        &self,
        message: Option<Message>,
        channel_post: Option<Message>,
    ) -> Result<Option<(i64, String)>> {
        if let Some(post) = channel_post {
            self.monitor_message(&post, &post.resource_text()).await?;
            return Ok(None);
        }
        let Some(message) = message else {
            return Ok(None);
        };
        let chat_id = message.chat.id;
        let allowed = self
            .config
            .tg_allowed_chat_ids
            .contains(&chat_id.to_string());
        let text = message.resource_text();
        let (command, arguments) = split_command(&text);
        let reply = match command {
            Some("/status") if allowed => Some(self.status().await?),
            Some("/vault") if allowed => {
                self.import_message(arguments, VaultMode::PermanentSharePurge)
                    .await?
            }
            Some("/direct") if allowed => {
                self.import_message(arguments, VaultMode::DirectShare)
                    .await?
            }
            Some(_) => None,
            None => self.import_or_monitor(&message, &text, allowed).await?,
        };
        Ok(reply.map(|text| (chat_id, text)))
    }

    async fn import_or_monitor(
        &self,
        message: &Message,
        text: &str,
        allowed: bool,
    ) -> Result<Option<String>> {
        if matches!(message.chat.kind.as_str(), "group" | "supergroup") {
            let task_ids = self.monitor_message(message, text).await?;
            if !task_ids.is_empty() {
                return Ok(allowed.then(|| {
                    import_reply(task_ids.into_iter(), self.config.tg_default_vault_mode)
                }));
            }
        }
        if allowed && has_resource_link(text) {
            return self
                .import_message(text, self.config.tg_default_vault_mode)
                .await;
        }
        Ok(None)
    }

    async fn monitor_message(&self, message: &Message, text: &str) -> Result<BTreeSet<i64>> {
        let mut task_ids = BTreeSet::new();
        if text.is_empty() {
            return Ok(task_ids);
        }
        let rules = self
            .ingest
            .list_enabled_channel_rules(&message.chat.id.to_string())
            .await?;
        for rule in rules {
            if !matches_keywords(
                message.text(),
                &rule.include_keywords,
                &rule.exclude_keywords,
            ) {
                continue;
            }
            let rule_tasks = enqueue_text(self.vault.as_ref(), text, rule.vault_mode).await?;
            for _ in &rule_tasks {
                self.ingest.record_channel_rule_match(rule.id).await?;
            }
            task_ids.extend(rule_tasks);
        }
        Ok(task_ids)
    }

    async fn import_message(&self, text: &str, mode: VaultMode) -> Result<Option<String>> {
        let task_ids = enqueue_text(self.vault.as_ref(), text, mode).await?;
        Ok(Some(import_reply(task_ids.into_iter(), mode)))
    }

    async fn status(&self) -> Result<String> {
        let (queued, cooldown, subscriptions, last_poll) = tokio::try_join!(
            self.vault.count_vault_tasks(Some(VaultStage::Queued)),
            self.vault.p115_cooldown(),
            self.ingest.list_enabled_subscriptions(),
            self.ingest.ingest_last_poll_at(),
        )?;
        let cooldown = cooldown
            .filter(|entry| entry.until > Utc::now().timestamp())
            .map_or_else(
                || "无".into(),
                |entry| format!("至 {}", timestamp(entry.until)),
            );
        let last_poll = last_poll.map_or_else(|| "尚未轮询".into(), timestamp);
        Ok(format!(
            "排队 {queued} 个\n115 冷却 {cooldown}\n启用订阅 {} 个\n上次轮询 {last_poll}",
            subscriptions.len()
        ))
    }

    async fn send_message(&self, chat_id: i64, text: &str) -> Result<()> {
        self.request::<Value>("sendMessage", &json!({ "chat_id": chat_id, "text": text }))
            .await?;
        Ok(())
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: &str,
        payload: &impl Serialize,
    ) -> Result<T> {
        let token = self.config.tg_bot_token.trim();
        let url = format!("https://api.telegram.org/bot{token}/{method}");
        // 请求 URL 含 Bot token，错误中只保留 HTTP 状态和本地固定文案。
        let response = self
            .client
            .post(url)
            .json(payload)
            .send()
            .await
            .map_err(|_| telegram_error("Telegram 请求失败"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(telegram_error(format!("Telegram HTTP {status}")));
        }
        let response: TelegramResponse<T> = response
            .json()
            .await
            .map_err(|_| telegram_error("Telegram 响应格式错误"))?;
        response
            .result
            .filter(|_| response.ok)
            .ok_or_else(|| telegram_error("Telegram 拒绝请求"))
    }
}

fn import_reply(mut task_ids: impl ExactSizeIterator<Item = i64>, mode: VaultMode) -> String {
    match (task_ids.len(), task_ids.next()) {
        (0, _) if mode == VaultMode::DirectShare => {
            "没有新建 115 分享任务。磁力和 ED2K 请用 /vault。".into()
        }
        (0, _) => "没有新建入库任务。".into(),
        (1, Some(id)) => format!("已受理，任务 #{id}。"),
        (count, _) => format!("已受理 {count} 个任务。"),
    }
}

fn telegram_error(message: impl Into<String>) -> Error {
    Error::Provider(Box::new(io::Error::other(message.into())))
}

fn split_command(text: &str) -> (Option<&str>, &str) {
    let text = text.trim_start();
    if !text.starts_with('/') {
        return (None, text);
    }
    let (command, arguments) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    (Some(command), arguments.trim_start())
}

fn timestamp(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map_or_else(|| seconds.to_string(), |time| time.to_rfc3339())
}

#[derive(Deserialize)]
struct TelegramResponse<T> {
    ok: bool,
    result: Option<T>,
}

#[derive(Deserialize)]
struct Update {
    update_id: i64,
    message: Option<Message>,
    channel_post: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    chat: Chat,
    text: Option<String>,
    caption: Option<String>,
    #[serde(default)]
    entities: Vec<MessageEntity>,
    #[serde(default)]
    caption_entities: Vec<MessageEntity>,
}

impl Message {
    fn text(&self) -> &str {
        self.text
            .as_deref()
            .or(self.caption.as_deref())
            .unwrap_or_default()
    }

    fn resource_text(&self) -> String {
        let mut text = self.text().to_owned();
        for url in self
            .entities
            .iter()
            .chain(&self.caption_entities)
            .filter_map(|entity| entity.url.as_deref())
        {
            text.push('\n');
            text.push_str(url);
        }
        text
    }
}

#[derive(Deserialize)]
struct MessageEntity {
    url: Option<String>,
}

#[derive(Deserialize)]
struct Chat {
    id: i64,
    #[serde(rename = "type")]
    kind: String,
}
