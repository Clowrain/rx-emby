use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    pub is_admin: bool,
    pub allowed_categories: Vec<String>,
    pub can_download: bool,
    pub emby_config: Value,
}

#[derive(Clone)]
pub struct AccessToken {
    pub token: String,
    pub user_id: String,
    pub device_id: String,
    pub device_name: String,
    pub client_name: String,
    pub last_used_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayHistory {
    pub user_id: String,
    pub work_id: Option<i64>,
    pub tmdb_id: Option<i32>,
    pub media_type: String,
    pub season_number: i32,
    pub episode_number: i32,
    pub position_ticks: i64,
    pub duration_ticks: i64,
    pub last_played_at: DateTime<Utc>,
    pub play_count: i32,
    pub is_played: bool,
    pub hidden_from_resume: bool,
}
