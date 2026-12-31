use crate::{
    auth::{authenticate, target_user},
    search::{SearchMatches, SearchRequest},
    ApiResult, EmbyApiState,
};
use async_trait::async_trait;
use axum::{http::HeaderMap, Json};
use rx_core::models::User;
use serde::Deserialize;
use serde_json::{json, Value};

/// Query projections whose filters or joins are not represented by the core repositories.
#[async_trait]
pub trait CatalogRepo: Send + Sync {
    /// Applies category and virtual-library policy and excludes works without active sources.
    async fn can_access_work(&self, user: &User, work_id: i64) -> rx_core::Result<bool>;
    /// Applies visibility, filters and ordering before pagination. Directory nodes are indexed
    /// by parent ID; files in unresolved folders retain individual source IDs.
    async fn page(
        &self,
        user: &User,
        read: CatalogRead<'_>,
        query: &CatalogQuery,
    ) -> rx_core::Result<CatalogPage>;
    /// Resolves Emby aliases, non-work items and user-specific fields under the same visibility policy.
    /// Returns canonical item IDs. Unresolved and directory files retain `src_` IDs.
    async fn detail(
        &self,
        user: &User,
        id: &str,
        query: &CatalogQuery,
    ) -> rx_core::Result<Option<Value>>;
    /// Returns currently visible base, virtual, and indexed folder views in their default order.
    async fn views(&self, user: &User) -> rx_core::Result<Vec<Value>>;
    /// Matches normal and original titles, directory names, numeric TMDB IDs and available episodes.
    async fn search(
        &self,
        user: &User,
        request: SearchRequest<'_>,
    ) -> rx_core::Result<SearchMatches>;
    async fn item_counts(&self, user: &User) -> rx_core::Result<Value>;
    async fn metadata(
        &self,
        user: &User,
        kind: MetadataKind,
        name: &str,
    ) -> rx_core::Result<Option<Value>>;
    async fn movie_recommendations(
        &self,
        user: &User,
        query: &CatalogQuery,
    ) -> rx_core::Result<Vec<Value>>;
}

pub struct CatalogPage {
    pub items: Vec<Value>,
    pub total: u64,
}

#[derive(Clone, Copy)]
pub enum CatalogRead<'a> {
    Items,
    Latest { excluded_categories: &'a [String] },
    Resume,
    NextUp,
    Seasons { work_id: i64 },
    Episodes { work_id: i64, season: Option<i32> },
    Metadata(MetadataKind),
    Similar { item_id: &'a str },
    Suggestions,
}

#[derive(Clone, Copy)]
pub enum MetadataKind {
    Genre,
    Studio,
    Person,
    Artist,
    Tag,
    Year,
    OfficialRating,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CatalogQuery {
    #[serde(rename = "ParentId", alias = "parentId")]
    pub parent_id: Option<String>,
    #[serde(rename = "SeriesId", alias = "seriesId")]
    pub series_id: Option<String>,
    #[serde(rename = "SearchTerm", alias = "searchTerm")]
    pub search_term: Option<String>,
    #[serde(rename = "Filters", alias = "filters")]
    pub filters: Option<String>,
    #[serde(rename = "IncludeItemTypes", alias = "includeItemTypes")]
    pub include_item_types: Option<String>,
    #[serde(rename = "SortBy", alias = "sortBy")]
    pub sort_by: Option<String>,
    #[serde(rename = "SortOrder", alias = "sortOrder")]
    pub sort_order: Option<String>,
    #[serde(rename = "Fields", alias = "fields")]
    pub fields: Option<String>,
    #[serde(rename = "Recursive", alias = "recursive", default)]
    pub recursive: bool,
    #[serde(rename = "ExcludeItemTypes", alias = "excludeItemTypes")]
    pub exclude_item_types: Option<String>,
    #[serde(rename = "Ids", alias = "ids")]
    pub ids: Option<String>,
    #[serde(rename = "Genres", alias = "genres")]
    pub genres: Option<String>,
    #[serde(rename = "GenreIds", alias = "genreIds")]
    pub genre_ids: Option<String>,
    #[serde(rename = "Studios", alias = "studios")]
    pub studios: Option<String>,
    #[serde(rename = "StudioIds", alias = "studioIds")]
    pub studio_ids: Option<String>,
    #[serde(rename = "Tags", alias = "tags")]
    pub tags: Option<String>,
    #[serde(rename = "Years", alias = "years")]
    pub years: Option<String>,
    #[serde(rename = "OfficialRatings", alias = "officialRatings")]
    pub official_ratings: Option<String>,
    #[serde(rename = "PersonIds", alias = "personIds")]
    pub person_ids: Option<String>,
    #[serde(rename = "Persons", alias = "persons")]
    pub persons: Option<String>,
    #[serde(rename = "ArtistIds", alias = "artistIds")]
    pub artist_ids: Option<String>,
    #[serde(rename = "Artists", alias = "artists")]
    pub artists: Option<String>,
    #[serde(rename = "UserId", alias = "userId")]
    pub user_id: Option<String>,
    #[serde(
        rename = "api_key",
        alias = "ApiKey",
        alias = "X-Emby-Token",
        alias = "x-emby-token"
    )]
    pub api_key: Option<String>,
    #[serde(rename = "StartIndex", alias = "startIndex", default)]
    pub start_index: i64,
    #[serde(rename = "Limit", alias = "limit")]
    pub limit: Option<i64>,
    #[serde(rename = "MediaTypes")]
    pub media_types: Option<String>,
    #[serde(rename = "Season")]
    pub season: Option<i32>,
    #[serde(rename = "SeasonId")]
    pub season_id: Option<String>,
    #[serde(rename = "IsFavorite")]
    pub is_favorite: Option<bool>,
}

impl CatalogQuery {
    pub(crate) async fn authorized(
        &mut self,
        state: &EmbyApiState,
        headers: &HeaderMap,
        path_user: Option<&str>,
    ) -> ApiResult<User> {
        let token = self.api_key.take();
        let query_user = self.user_id.take();
        let identity = authenticate(state, headers, token.as_deref()).await?;
        target_user(state, identity.user, path_user.or(query_user.as_deref())).await
    }
}

impl CatalogPage {
    pub(crate) fn response(self, start: i64) -> Json<Value> {
        Json(
            json!({"Items": self.items, "TotalRecordCount": self.total, "StartIndex": start.max(0)}),
        )
    }
}
