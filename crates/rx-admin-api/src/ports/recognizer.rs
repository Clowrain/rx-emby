use crate::AdminResult;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

#[async_trait]
pub trait AdminRecognizerPort: Send + Sync {
    async fn sandbox(&self, body: Sandbox) -> AdminResult<Value>;
    async fn dry_run(&self, body: DryRun) -> AdminResult<Value>;
    async fn list_directories(&self, query: DirectoryQuery) -> AdminResult<Value>;
    async fn exclude_prefix(&self, body: ExcludePrefix) -> AdminResult<Value>;
}

#[derive(Deserialize)]
pub struct Sandbox {
    pub lines: Vec<String>,
    pub overrides: Option<serde_json::Map<String, Value>>,
}

#[derive(Default, Deserialize)]
pub struct DryRun {
    pub overrides: Option<serde_json::Map<String, Value>>,
}

#[derive(Deserialize)]
pub struct DirectoryQuery {
    pub parent: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct ExcludePrefix {
    pub prefix: String,
    pub action: String,
}
