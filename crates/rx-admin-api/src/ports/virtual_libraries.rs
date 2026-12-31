use crate::AdminResult;
use async_trait::async_trait;
use bytes::Bytes;
use serde::Deserialize;
use serde::Serialize;
use serde_json::json;
use serde_json::Value;

#[async_trait]
pub trait AdminVirtualLibrariesPort: Send + Sync {
    async fn list(&self) -> AdminResult<Value>;
    async fn save(&self, body: View) -> AdminResult<Value>;
    async fn remove(&self, id: i64) -> AdminResult<Value>;
    async fn options(&self) -> AdminResult<Value>;
    async fn search_facets(&self, q: FacetQuery) -> AdminResult<Value>;
    async fn preview_rules(&self, rule: Value) -> AdminResult<Value>;
    async fn reorder(&self, body: Reorder) -> AdminResult<Value>;
    async fn export(&self) -> AdminResult<Vec<u8>>;
    async fn preview_import(&self, bytes: Bytes) -> AdminResult<Value>;
    async fn apply_import(&self, query: ImportQuery, bytes: Bytes) -> AdminResult<Value>;
    async fn base_covers(&self) -> AdminResult<Value>;
    async fn save_base_cover(&self, body: BaseCover) -> AdminResult<Value>;
}

#[derive(Clone, Deserialize, Serialize)]
pub struct View {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub name: String,
    pub icon_type: String,
    #[serde(default)]
    pub sort_order: i64,
    #[serde(default = "default_rule")]
    pub filter_rules: Value,
    #[serde(default = "default_audience")]
    pub audience: Vec<String>,
    #[serde(default = "enabled")]
    pub is_enabled: bool,
    pub cover_image: Option<String>,
}

#[derive(Deserialize)]
pub struct Reorder {
    pub ids: Vec<i64>,
}

#[derive(Deserialize)]
pub struct BaseCover {
    pub id: String,
    pub cover_image: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Facet {
    Networks,
    Companies,
    Collections,
    Keywords,
    Directors,
    Cast,
    WatchProviders,
}

#[derive(Deserialize)]
pub struct FacetQuery {
    pub kind: Facet,
    pub q: Option<String>,
    pub ids: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct ImportQuery {
    #[serde(default)]
    pub prune_missing: bool,
}

fn enabled() -> bool {
    true
}
fn default_audience() -> Vec<String> {
    vec!["*".into()]
}
fn default_rule() -> Value {
    json!({})
}
