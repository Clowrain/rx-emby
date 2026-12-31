use super::Page;
use crate::{
    models::{
        MediaSource, MediaWork, MediaWorkDetails, ProviderKind, SyncFolder, WorkEpisode, WorkSeason,
    },
    Result,
};
use async_trait::async_trait;

#[derive(Debug, Default)]
pub struct WorkFilter {
    pub categories: Vec<String>,
    pub media_type: Option<String>,
    pub title: Option<String>,
}

#[async_trait]
pub trait WorkRepo: Send + Sync {
    async fn get_work(&self, id: i64) -> Result<Option<MediaWork>>;
    async fn list_works(&self, filter: &WorkFilter, page: Page) -> Result<Vec<MediaWork>>;
    async fn get_work_details(&self, work_id: i64) -> Result<Option<MediaWorkDetails>>;
    async fn save_work_details(&self, details: &MediaWorkDetails) -> Result<()>;
}

#[async_trait]
pub trait EpisodeRepo: Send + Sync {
    async fn list_seasons(&self, work_id: i64) -> Result<Vec<WorkSeason>>;
    async fn list_episodes(
        &self,
        work_id: i64,
        season: i32,
        page: Page,
    ) -> Result<Vec<WorkEpisode>>;
    async fn save_season(&self, season: &WorkSeason) -> Result<()>;
    async fn save_episodes(&self, episodes: &[WorkEpisode]) -> Result<()>;
}

#[async_trait]
pub trait MediaSourceRepo: Send + Sync {
    async fn get_source(&self, id: i64) -> Result<Option<MediaSource>>;
    async fn find_source_by_path_hash(
        &self,
        provider: ProviderKind,
        path_hash: i64,
    ) -> Result<Option<MediaSource>>;
    async fn list_sources(
        &self,
        work_id: i64,
        episode: Option<(i32, i32)>,
    ) -> Result<Vec<MediaSource>>;
}

#[async_trait]
pub trait SyncRepo: Send + Sync {
    async fn get_folder(&self, id: i64) -> Result<Option<SyncFolder>>;
    async fn save_folder(&self, folder: &SyncFolder, sources: &[MediaSource]) -> Result<()>;
}

pub trait MediaRepo: WorkRepo + EpisodeRepo + MediaSourceRepo {}

impl<T: WorkRepo + EpisodeRepo + MediaSourceRepo + ?Sized> MediaRepo for T {}
