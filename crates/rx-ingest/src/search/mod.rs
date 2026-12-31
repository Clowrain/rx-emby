mod pansou;
mod plugin;

use std::{collections::HashSet, io, sync::Arc, time::Duration};

use async_trait::async_trait;
use rx_core::{config::IngestSection, models::VaultInputKind, Error, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::task::JoinSet;

use crate::enqueue::ResourceLink;

pub use pansou::PansouSearcher;
pub use plugin::HttpPluginSearcher;

const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_SEARCH_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResultItem {
    pub title: String,
    pub url: String,
    pub input_kind: VaultInputKind,
    pub source_name: String,
    pub size_text: Option<String>,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchSourceError {
    pub provider: String,
    pub message: String,
}

#[async_trait]
pub trait ResourceSearcher: Send + Sync {
    fn name(&self) -> &str;
    async fn search(&self, query: &str) -> Result<Vec<SearchResultItem>>;
}

pub struct SearchAggregator {
    searchers: Vec<Arc<dyn ResourceSearcher>>,
}

impl SearchAggregator {
    pub fn new(searchers: Vec<Arc<dyn ResourceSearcher>>) -> Self {
        Self { searchers }
    }

    pub fn from_config(config: &IngestSection) -> Self {
        let mut searchers: Vec<Arc<dyn ResourceSearcher>> = Vec::new();
        if !config.pansou_base_url.trim().is_empty() {
            match PansouSearcher::new(&config.pansou_base_url) {
                Ok(searcher) => searchers.push(Arc::new(searcher)),
                Err(error) => tracing::warn!(%error, "盘搜客户端初始化失败"),
            }
        }
        for (index, url) in config.plugin_search_urls.iter().enumerate() {
            if !url.trim().is_empty() {
                let name = format!("plugin-{}", index + 1);
                match HttpPluginSearcher::new(name.clone(), url.trim().to_owned()) {
                    Ok(searcher) => searchers.push(Arc::new(searcher)),
                    Err(error) => {
                        tracing::warn!(provider = %name, %error, "搜索插件客户端初始化失败");
                    }
                }
            }
        }
        Self::new(searchers)
    }

    pub fn providers(&self) -> Vec<String> {
        self.searchers
            .iter()
            .map(|searcher| searcher.name().to_owned())
            .collect()
    }

    pub async fn search(&self, query: &str, provider: Option<&str>) -> Vec<SearchResultItem> {
        self.search_with_errors(query, provider).await.0
    }

    pub async fn search_with_errors(
        &self,
        query: &str,
        provider: Option<&str>,
    ) -> (Vec<SearchResultItem>, Vec<SearchSourceError>) {
        let mut requests = JoinSet::new();
        let mut providers = std::collections::HashMap::new();
        for searcher in &self.searchers {
            if provider.is_some_and(|name| name != searcher.name()) {
                continue;
            }
            let searcher = Arc::clone(searcher);
            let query = query.to_owned();
            let provider = searcher.name().to_owned();
            let task = requests.spawn(async move { searcher.search(&query).await });
            providers.insert(task.id(), provider);
        }

        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        let mut errors = Vec::new();
        while let Some(response) = requests.join_next_with_id().await {
            let (id, response) = match response {
                Ok((id, result)) => (id, result.map_err(search_error_message)),
                Err(error) => (error.id(), Err(error.to_string())),
            };
            let provider = providers.remove(&id).unwrap_or_default();
            let batch = match response {
                Ok(batch) => batch,
                Err(message) => {
                    tracing::warn!(%provider, %message, "搜索源请求失败");
                    errors.push(SearchSourceError { provider, message });
                    continue;
                }
            };
            entries.extend(batch.into_iter().filter_map(|mut entry| {
                let link = ResourceLink::parse(&entry.url, None)?;
                if !seen.insert((link.kind.as_str(), link.identity)) {
                    return None;
                }
                entry.url = link.url;
                entry.input_kind = link.kind;
                Some(entry)
            }));
        }
        (entries, errors)
    }
}

fn search_error_message(error: Error) -> String {
    match error {
        Error::Provider(source) => source.to_string(),
        error => error.to_string(),
    }
}

fn build_search_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(SEARCH_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(http_error)
}

async fn read_search_json<T: DeserializeOwned>(mut response: reqwest::Response) -> Result<T> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_SEARCH_BODY_BYTES as u64)
    {
        return Err(search_body_too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(http_error)? {
        if chunk.len() > MAX_SEARCH_BODY_BYTES - body.len() {
            return Err(search_body_too_large());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|error| Error::Provider(Box::new(error)))
}

fn search_body_too_large() -> Error {
    Error::Provider(Box::new(io::Error::other("搜索响应体超过 4 MiB")))
}

fn http_error(error: reqwest::Error) -> Error {
    Error::Provider(Box::new(error.without_url()))
}
