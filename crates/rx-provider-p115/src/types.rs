use rx_provider::ShareEntry;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareHealth {
    Healthy,
    PendingReview,
    Violated(String),
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfflineTaskStatus {
    Pending,
    Completed { file_id: String },
    Failed(String),
    NotFound,
}

#[derive(Debug, Clone)]
pub struct ShareMediaFile {
    pub entry: ShareEntry,
    pub relative_path: String,
}

#[derive(Debug, Clone, Default)]
pub struct ShareMediaFiles {
    pub videos: Vec<ShareMediaFile>,
    pub subtitles: Vec<ShareMediaFile>,
}

pub(crate) fn number(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

pub(crate) fn identifier(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|id| id.to_string()))
        .filter(|value| !value.is_empty())
}

pub(crate) fn valid_id(value: &str) -> bool {
    value.bytes().all(|byte| byte.is_ascii_digit()) && value.parse::<u64>().is_ok_and(|id| id > 0)
}

pub(crate) fn valid_code(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}
