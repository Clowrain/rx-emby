use std::{collections::BTreeMap, io};

use async_trait::async_trait;
use rx_core::{Error, Result};
use serde::Deserialize;

use super::{build_search_client, http_error, read_search_json, ResourceSearcher, SearchResultItem};
use crate::enqueue::ResourceLink;

pub struct PansouSearcher {
    endpoint: String,
    client: reqwest::Client,
}

impl PansouSearcher {
    pub fn new(base_url: &str) -> Result<Self> {
        let base_url = base_url.trim().trim_end_matches('/');
        Ok(Self {
            endpoint: format!("{base_url}/api/search"),
            client: build_search_client()?,
        })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PansouResponse {
    Wrapped {
        code: Option<i64>,
        data: PansouResults,
    },
    Flat(PansouResults),
}

#[derive(Deserialize)]
struct PansouResults {
    merged_by_type: Option<BTreeMap<String, Vec<PansouLink>>>,
    results: Option<Vec<PansouPost>>,
}

#[derive(Deserialize)]
struct PansouPost {
    title: Option<String>,
    channel: Option<String>,
    datetime: Option<String>,
    links: Vec<PansouLink>,
}

#[derive(Deserialize)]
struct PansouLink {
    url: String,
    #[serde(alias = "receive_code")]
    password: Option<String>,
    #[serde(alias = "title", alias = "work_title")]
    note: Option<String>,
    source: Option<String>,
    #[serde(alias = "published_at")]
    datetime: Option<String>,
    size_text: Option<String>,
}

impl PansouLink {
    fn into_entry(self, post: Option<&PansouPost>) -> Option<SearchResultItem> {
        let link = ResourceLink::parse(&self.url, self.password.as_deref())?;
        Some(SearchResultItem {
            title: self
                .note
                .or_else(|| post?.title.clone())
                .unwrap_or(self.url),
            url: link.url,
            input_kind: link.kind,
            source_name: self
                .source
                .or_else(|| post?.channel.clone())
                .unwrap_or_else(|| "pansou".into()),
            size_text: self.size_text,
            published_at: self.datetime.or_else(|| post?.datetime.clone()),
        })
    }
}

impl PansouResults {
    fn into_entries(self) -> Result<Vec<SearchResultItem>> {
        let mut entries = Vec::new();
        let has_sections = self.results.is_some() || self.merged_by_type.is_some();
        for post in self.results.into_iter().flatten() {
            let mut post = post;
            let links = std::mem::take(&mut post.links);
            entries.extend(
                links
                    .into_iter()
                    .filter_map(|link| link.into_entry(Some(&post))),
            );
        }
        entries.extend(
            self.merged_by_type
                .into_iter()
                .flat_map(BTreeMap::into_values)
                .flatten()
                .filter_map(|link| link.into_entry(None)),
        );
        if !has_sections {
            return Err(invalid_response());
        }
        Ok(entries)
    }
}

fn invalid_response() -> Error {
    Error::Provider(Box::new(io::Error::other("盘搜响应缺少搜索结果")))
}

#[async_trait]
impl ResourceSearcher for PansouSearcher {
    fn name(&self) -> &str {
        "pansou"
    }

    async fn search(&self, query: &str) -> Result<Vec<SearchResultItem>> {
        let response = self
            .client
            .get(&self.endpoint)
            .query(&[
                ("kw", query),
                ("res", "all"),
                ("cloud_types", "115,magnet,ed2k"),
            ])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(http_error)?;
        match read_search_json(response).await? {
            PansouResponse::Wrapped {
                code: None | Some(0 | 200),
                data: results,
            } => results.into_entries(),
            PansouResponse::Flat(results) => results.into_entries(),
            PansouResponse::Wrapped { .. } => Err(invalid_response()),
        }
    }
}
