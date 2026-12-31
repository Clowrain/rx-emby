use std::{env, fmt};

use serde::{Deserialize, Serialize};

use super::env_str;
use crate::models::VaultMode;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IngestSection {
    pub tg_bot_token: String,
    pub tg_allowed_chat_ids: Vec<String>,
    pub tg_proxy_url: String,
    pub tg_default_vault_mode: VaultMode,
    pub pansou_base_url: String,
    pub plugin_search_urls: Vec<String>,
    pub subscription_poll_interval_sec: u64,
}

impl Default for IngestSection {
    fn default() -> Self {
        Self {
            tg_bot_token: String::new(),
            tg_allowed_chat_ids: Vec::new(),
            tg_proxy_url: String::new(),
            tg_default_vault_mode: VaultMode::DirectShare,
            pansou_base_url: String::new(),
            plugin_search_urls: Vec::new(),
            subscription_poll_interval_sec: 1800,
        }
    }
}

impl fmt::Debug for IngestSection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IngestSection")
            .field("tg_allowed_chat_ids", &self.tg_allowed_chat_ids)
            .field("tg_default_vault_mode", &self.tg_default_vault_mode)
            .field(
                "subscription_poll_interval_sec",
                &self.subscription_poll_interval_sec,
            )
            .finish_non_exhaustive()
    }
}

impl IngestSection {
    pub(super) fn apply_env(&mut self) {
        env_str("TG_BOT_TOKEN", &mut self.tg_bot_token);
        env_list("TG_ALLOWED_CHAT_IDS", &mut self.tg_allowed_chat_ids);
        env_str("TG_PROXY_URL", &mut self.tg_proxy_url);
        env_str("PANSOU_BASE_URL", &mut self.pansou_base_url);
        env_list("INGEST_PLUGIN_SEARCH_URLS", &mut self.plugin_search_urls);
    }
}

fn env_list(key: &str, target: &mut Vec<String>) {
    if let Ok(entries) = env::var(key) {
        *target = entries
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_owned)
            .collect();
    }
}
