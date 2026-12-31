use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct PlaybackSession {
    pub session_id: String,
    pub user_id: String,
    pub device_id: String,
    pub device_name: String,
    pub client_name: String,
    pub current_episode_id: Option<i64>,
    pub position_ticks: i64,
    pub duration_ticks: i64,
    pub next_ep_prewarmed: bool,
    pub completed_in_session: bool,
    pub last_activity: Instant,
}

impl PlaybackSession {
    pub fn is_active(&self) -> bool {
        self.last_activity.elapsed()
            <= if self.position_ticks <= 0 {
                SESSION_ZERO_PROGRESS_TIMEOUT
            } else {
                SESSION_IDLE_TIMEOUT
            }
    }
}

/// 播放会话最大无心跳存活时间（Emby 客户端正常播放时每 10 秒上报一次 Progress）
const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
/// 刚发起 Playing 但进度仍为 0（如流失败或秒退）的会话最大存活时间
const SESSION_ZERO_PROGRESS_TIMEOUT: Duration = Duration::from_secs(60);
