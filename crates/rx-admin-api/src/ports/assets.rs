use crate::AdminResult;
use async_trait::async_trait;
use bytes::Bytes;
use futures_core::Stream;
use serde::Deserialize;
use serde_json::Value;
use std::{io, pin::Pin};

pub type AssetsExport = Pin<Box<dyn Stream<Item = Result<String, io::Error>> + Send>>;

#[async_trait]
pub trait AdminAssetsPort: Send + Sync {
    async fn export(&self) -> AdminResult<AssetsExport>;
    async fn preview(&self, bytes: Bytes) -> AdminResult<Value>;
    async fn apply(&self, query: ApplyQuery, bytes: Bytes) -> AdminResult<Value>;
}

#[derive(Deserialize)]
pub struct ApplyQuery {
    #[serde(default)]
    pub reset_sync_tables: bool,
}
