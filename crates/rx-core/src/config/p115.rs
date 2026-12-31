use std::fmt;

use serde::{Deserialize, Serialize};

use super::{env_parse, env_str};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct P115Section {
    pub enabled: bool,
    pub cookie: String,
    pub browse_cookie: String,
    pub inbox_cid: String,
    pub temp_play_cid: String,
    pub observe_minutes: u32,
    pub temp_file_ttl_sec: u64,
    pub rate_limit_per_sec: u32,
    pub cooldown_sec: u64,
}

impl Default for P115Section {
    fn default() -> Self {
        Self {
            enabled: false,
            cookie: String::new(),
            browse_cookie: String::new(),
            inbox_cid: String::new(),
            temp_play_cid: String::new(),
            observe_minutes: 10,
            temp_file_ttl_sec: 1800,
            rate_limit_per_sec: 2,
            cooldown_sec: 900,
        }
    }
}

impl fmt::Debug for P115Section {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("P115Section")
            .field("enabled", &self.enabled)
            .field("inbox_cid", &self.inbox_cid)
            .field("temp_play_cid", &self.temp_play_cid)
            .field("observe_minutes", &self.observe_minutes)
            .field("temp_file_ttl_sec", &self.temp_file_ttl_sec)
            .field("rate_limit_per_sec", &self.rate_limit_per_sec)
            .field("cooldown_sec", &self.cooldown_sec)
            .finish_non_exhaustive()
    }
}

impl P115Section {
    pub(super) fn apply_env(&mut self) {
        env_str("P115_COOKIE", &mut self.cookie);
        env_str("P115_BROWSE_COOKIE", &mut self.browse_cookie);
        env_str("P115_INBOX_CID", &mut self.inbox_cid);
        env_str("P115_TEMP_PLAY_CID", &mut self.temp_play_cid);
        env_parse("P115_OBSERVE_MINUTES", &mut self.observe_minutes);
    }
}
