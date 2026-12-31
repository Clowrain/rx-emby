use serde::{Deserialize, Deserializer, Serialize};

use super::VaultMode;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionKind {
    TmdbWork,
    Keyword,
    Chart,
}

impl SubscriptionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TmdbWork => "tmdb_work",
            Self::Keyword => "keyword",
            Self::Chart => "chart",
        }
    }
}

impl std::str::FromStr for SubscriptionKind {
    type Err = Error;

    fn from_str(stored: &str) -> Result<Self> {
        match stored {
            "tmdb_work" => Ok(Self::TmdbWork),
            "keyword" => Ok(Self::Keyword),
            "chart" => Ok(Self::Chart),
            _ => Err(Error::InvalidInput(format!("SubscriptionKind: {stored}"))),
        }
    }
}

/// Timestamps use Unix seconds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subscription {
    pub id: i64,
    pub kind: SubscriptionKind,
    pub title: String,
    pub tmdb_id: Option<i32>,
    pub media_type: Option<String>,
    pub query: Option<String>,
    pub vault_mode: VaultMode,
    pub quality_keywords: Vec<String>,
    pub exclude_keywords: Vec<String>,
    pub enabled: bool,
    pub last_checked_at: Option<i64>,
    pub last_matched_at: Option<i64>,
    pub matched_count: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewSubscription {
    pub kind: SubscriptionKind,
    pub title: String,
    pub tmdb_id: Option<i32>,
    pub media_type: Option<String>,
    pub query: Option<String>,
    pub vault_mode: VaultMode,
    pub quality_keywords: Vec<String>,
    pub exclude_keywords: Vec<String>,
    pub enabled: bool,
}

/// Omitted fields keep their current values. Explicit null clears nullable fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SubscriptionPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<SubscriptionKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(
        deserialize_with = "deserialize_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub tmdb_id: Option<Option<i32>>,
    #[serde(
        deserialize_with = "deserialize_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub media_type: Option<Option<String>>,
    #[serde(
        deserialize_with = "deserialize_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub query: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vault_mode: Option<VaultMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality_keywords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude_keywords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

fn deserialize_nullable<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

/// The creation timestamp uses Unix seconds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelRule {
    pub id: i64,
    pub chat_id: String,
    pub name: String,
    pub include_keywords: Vec<String>,
    pub exclude_keywords: Vec<String>,
    pub vault_mode: VaultMode,
    pub enabled: bool,
    pub matched_count: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewChannelRule {
    pub chat_id: String,
    pub name: String,
    pub include_keywords: Vec<String>,
    pub exclude_keywords: Vec<String>,
    pub vault_mode: VaultMode,
    pub enabled: bool,
}
