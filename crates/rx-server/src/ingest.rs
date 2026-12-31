use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use rx_core::{config::IngestSection, Error, Result};
use rx_db::SqliteDatabase;
use rx_ingest::{SearchAggregator, SubscriptionRunner, TelegramBotRunner};
use serde::Deserialize;
use serde_json::json;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub(crate) struct IngestService {
    pub search: Arc<SearchAggregator>,
    pub subscriptions: SubscriptionRunner,
    telegram: Option<TelegramBotRunner>,
    bot_running: Arc<AtomicBool>,
}

pub(crate) async fn resolve_chat_id(config: &IngestSection, chat: &str) -> Result<i64> {
    let chat = chat.trim();
    if let Some(id) = chat.parse::<i64>().ok().filter(|&id| id != 0) {
        return Ok(id);
    }
    let valid_username = chat.strip_prefix('@').is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    });
    if !valid_username {
        return Err(Error::InvalidInput(
            "请填写 Telegram 数字会话 ID 或 @频道名".into(),
        ));
    }
    if config.tg_bot_token.trim().is_empty() {
        return Err(Error::InvalidInput(
            "使用 @频道名需要先配置 Telegram Bot".into(),
        ));
    }
    lookup_chat_id(config, chat).await
}

async fn lookup_chat_id(config: &IngestSection, username: &str) -> Result<i64> {
    let client = telegram_lookup_client(&config.tg_proxy_url)?;
    let token = config.tg_bot_token.trim();
    let response = client
        .post(format!("https://api.telegram.org/bot{token}/getChat"))
        .json(&json!({"chat_id": username}))
        .send()
        .await
        .map_err(telegram_request_error)?;
    if response.status() == reqwest::StatusCode::BAD_REQUEST {
        return Err(Error::InvalidInput("Telegram Bot 无法访问该频道".into()));
    }
    let chat = response
        .error_for_status()
        .map_err(telegram_request_error)?
        .json::<ChatLookup>()
        .await
        .map_err(telegram_request_error)?;
    Ok(chat.result.id)
}

fn telegram_lookup_client(proxy: &str) -> Result<reqwest::Client> {
    let mut client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none());
    if !proxy.trim().is_empty() {
        client = client.proxy(reqwest::Proxy::all(proxy.trim()).map_err(telegram_request_error)?);
    }
    client.build().map_err(telegram_request_error)
}

fn telegram_request_error(error: reqwest::Error) -> Error {
    Error::Provider(Box::new(error.without_url()))
}

#[derive(Deserialize)]
struct ChatLookup {
    result: TelegramChat,
}

#[derive(Deserialize)]
struct TelegramChat {
    id: i64,
}

impl IngestService {
    pub(crate) fn new(config: &IngestSection, db: SqliteDatabase) -> Result<Self> {
        let db = Arc::new(db);
        let search = Arc::new(SearchAggregator::from_config(config));
        let subscriptions = SubscriptionRunner::new(config, db.clone(), db.clone(), search.clone());
        let telegram = if config.tg_bot_token.trim().is_empty() {
            None
        } else {
            Some(TelegramBotRunner::new(config.clone(), db.clone(), db)?)
        };
        Ok(Self {
            search,
            subscriptions,
            telegram,
            bot_running: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn telegram_enabled(&self) -> bool {
        self.telegram.is_some()
    }

    pub(crate) fn bot_running(&self) -> bool {
        self.bot_running.load(Ordering::Relaxed)
    }

    pub(crate) fn spawn(self: Arc<Self>, shutdown: CancellationToken) -> JoinHandle<()> {
        tokio::spawn(async move {
            tokio::join!(
                self.subscriptions.run(shutdown.clone()),
                self.run_telegram(shutdown),
            );
        })
    }

    async fn run_telegram(&self, shutdown: CancellationToken) {
        if let Some(telegram) = &self.telegram {
            self.bot_running.store(true, Ordering::Relaxed);
            telegram.run(shutdown).await;
            self.bot_running.store(false, Ordering::Relaxed);
        }
    }
}
