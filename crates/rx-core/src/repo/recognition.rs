use super::Page;
use crate::{
    models::{BrowseNode, CatalogTitle, RecognitionKey, RecognitionRecord},
    Result,
};
use async_trait::async_trait;

#[async_trait]
pub trait CatalogRepo: Send + Sync {
    async fn find_titles(
        &self,
        media_type: &str,
        normalized_title: &str,
        year: Option<i32>,
        page: Page,
    ) -> Result<Vec<CatalogTitle>>;
}

#[async_trait]
pub trait RecognitionRepo: Send + Sync {
    async fn get_recognition(&self, key: &RecognitionKey) -> Result<Option<RecognitionRecord>>;
    async fn save_recognition(&self, record: &RecognitionRecord) -> Result<()>;
}

#[async_trait]
pub trait BrowseRepo: Send + Sync {
    async fn get_node(&self, node_id: i64) -> Result<Option<BrowseNode>>;
    async fn list_children(&self, parent_id: i64, page: Page) -> Result<Vec<BrowseNode>>;
}
