use async_trait::async_trait;
use rx_core::Result;
use serde::Deserialize;
use serde_json::json;

use super::{build_search_client, http_error, read_search_json, ResourceSearcher, SearchResultItem};
use crate::enqueue::ResourceLink;

pub struct HttpPluginSearcher {
    name: String,
    url: String,
    client: reqwest::Client,
}

impl HttpPluginSearcher {
    pub fn new(name: String, url: String) -> Result<Self> {
        Ok(Self {
            name,
            url,
            client: build_search_client()?,
        })
    }
}

#[derive(Deserialize)]
struct PluginResponse {
    items: Vec<PluginEntry>,
}

#[derive(Deserialize)]
struct PluginEntry {
    title: String,
    url: String,
    source_name: Option<String>,
    #[serde(alias = "password")]
    receive_code: Option<String>,
    size_text: Option<String>,
    published_at: Option<String>,
}

#[async_trait]
impl ResourceSearcher for HttpPluginSearcher {
    fn name(&self) -> &str {
        &self.name
    }

    async fn search(&self, query: &str) -> Result<Vec<SearchResultItem>> {
        let response = self
            .client
            .post(&self.url)
            .json(&json!({ "query": query }))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(http_error)?;
        let response: PluginResponse = read_search_json(response).await?;
        Ok(response
            .items
            .into_iter()
            .filter_map(|entry| {
                let link = ResourceLink::parse(&entry.url, entry.receive_code.as_deref())?;
                Some(SearchResultItem {
                    title: entry.title,
                    url: link.url,
                    input_kind: link.kind,
                    source_name: entry.source_name.unwrap_or_else(|| self.name.clone()),
                    size_text: entry.size_text,
                    published_at: entry.published_at,
                })
            })
            .collect())
    }
}
