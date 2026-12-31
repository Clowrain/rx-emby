use crate::ProviderKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceLocation {
    pub source_provider: ProviderKind,
    /// 同一来源下的账号、挂载点或分享标识；单一来源实例可使用空字符串。
    pub scope: String,
    /// 来源内的路径或文件 ID。
    pub path: String,
    #[serde(default)]
    pub provider_meta_json: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackRequest {
    pub source: SourceLocation,
    pub user_agent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackResponse {
    pub url: Url,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowseRequest {
    pub directory: SourceLocation,
    pub cursor: Option<String>,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareEntry {
    pub source: SourceLocation,
    pub name: String,
    pub is_directory: bool,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowseResponse {
    pub entries: Vec<ShareEntry>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultRequest {
    pub source: SourceLocation,
    pub destination: SourceLocation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultResponse {
    pub stored: SourceLocation,
}
