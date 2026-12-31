mod episodes;
mod filters;
mod views;
mod works;

use super::{storage, Repositories};
use async_trait::async_trait;
use filters::{categories, category_allowed, work_id, ACTIVE};
use rx_core::{
    models::User,
    repo::{MediaSourceRepo, SyncRepo, WorkRepo},
    Result,
};
use rx_emby_api::{
    CatalogPage, CatalogQuery, CatalogRead, CatalogRepo, ListAccess, ListKind, ListTarget,
    MetadataKind, PlaylistRepo, SearchMatches, SearchRequest,
};
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Sqlite};
use views::{browse_parent, prefixed_id};

#[async_trait]
impl CatalogRepo for Repositories {
    async fn can_access_work(&self, user: &User, work_id: i64) -> Result<bool> {
        let mut sql = QueryBuilder::new("SELECT EXISTS (SELECT 1 FROM media_works w WHERE w.id = ");
        sql.push_bind(work_id).push(" AND ").push(ACTIVE);
        categories(&mut sql, user, "w.category");
        sql.push(")");
        sql.build_query_scalar()
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)
    }

    async fn page(
        &self,
        user: &User,
        read: CatalogRead<'_>,
        query: &CatalogQuery,
    ) -> Result<CatalogPage> {
        match read {
            CatalogRead::Items => self.items(user, query).await,
            CatalogRead::Seasons { work_id } => self.seasons(user, work_id, query).await,
            CatalogRead::Episodes { work_id, season } => {
                self.episodes(user, work_id, season, query, None).await
            }
            CatalogRead::Metadata(kind) => self.metadata_page(user, kind, query).await,
            CatalogRead::Resume => self.history_page(user, query, false).await,
            CatalogRead::NextUp => self.history_page(user, query, true).await,
            CatalogRead::Similar { item_id } => match work_id(item_id) {
                Some(id) if self.can_access_work(user, id).await? => {
                    self.work_page(user, read, query).await
                }
                _ => Ok(empty_page()),
            },
            _ => self.work_page(user, read, query).await,
        }
    }

    async fn detail(&self, user: &User, id: &str, query: &CatalogQuery) -> Result<Option<Value>> {
        if let Some(work_id) = work_id(id) {
            return self.work_detail(user, work_id, query).await;
        }
        if let Some(node) = prefixed_id(id, "bdir_") {
            return self.browse_detail(user, node).await;
        }
        if let Some(source) = prefixed_id(id, "src_") {
            return self.source_detail(user, source).await;
        }
        if id.starts_with("lib_") {
            return Ok(self
                .view_items(user)
                .await?
                .into_iter()
                .find(|item| item["Id"] == id));
        }
        self.episode_detail(user, id).await
    }

    async fn views(&self, user: &User) -> Result<Vec<Value>> {
        self.view_items(user).await
    }

    async fn search(&self, user: &User, request: SearchRequest<'_>) -> Result<SearchMatches> {
        let mut works = Vec::new();
        if let Some(limit) = request.work_limit {
            let mut sql = QueryBuilder::new("SELECT w.id FROM media_works w WHERE ");
            sql.push(ACTIVE);
            categories(&mut sql, user, "w.category");
            filters::title_filter(&mut sql, request.term);
            sql.push(" ORDER BY (w.tmdb_id = ")
                .push_bind(request.tmdb_id)
                .push(") DESC, w.title COLLATE NOCASE, w.id LIMIT ")
                .push_bind(i64::from(limit));
            let ids: Vec<i64> = sql
                .build_query_scalar()
                .fetch_all(self.db.read_pool())
                .await
                .map_err(storage)?;
            for id in ids {
                works.extend(self.db.get_work(id).await?);
            }
        }
        Ok(SearchMatches {
            works,
            episodes: self.search_episodes(user, &request).await?,
        })
    }

    async fn item_counts(&self, user: &User) -> Result<Value> {
        let mut sql = QueryBuilder::new("SELECT COUNT(*) FILTER (WHERE w.media_type = 'movie'),
                                         COUNT(*) FILTER (WHERE w.media_type = 'tv') FROM media_works w WHERE ");
        sql.push(ACTIVE);
        categories(&mut sql, user, "w.category");
        let (movies, series): (i64, i64) = sql
            .build_query_as()
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;
        let mut episodes = QueryBuilder::new(
            "SELECT COUNT(*) FROM (SELECT w.id, s.season_number, s.episode_number
             FROM media_works w JOIN sync_folders f ON f.work_id = w.id JOIN sync_files s ON s.folder_id = f.id
             WHERE w.media_type = 'tv' AND NOT f.is_ignored",
        );
        categories(&mut episodes, user, "w.category");
        episodes.push(" GROUP BY w.id, s.season_number, s.episode_number)");
        let episodes: i64 = episodes
            .build_query_scalar()
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;
        Ok(json!({"MovieCount": movies, "SeriesCount": series, "EpisodeCount": episodes}))
    }

    async fn metadata(&self, user: &User, kind: MetadataKind, name: &str) -> Result<Option<Value>> {
        let mut sql = self
            .filtered_works(user, CatalogRead::Items, &CatalogQuery::default())
            .await?;
        sql.push(", names AS (SELECT ")
            .push(works::metadata_source(kind))
            .push(") SELECT EXISTS (SELECT 1 FROM names WHERE name = ")
            .push_bind(name.to_owned())
            .push(" COLLATE NOCASE)");
        let exists: bool = sql
            .build_query_scalar()
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;
        Ok(exists.then(|| self.metadata_item(kind, name)))
    }

    async fn movie_recommendations(&self, user: &User, query: &CatalogQuery) -> Result<Vec<Value>> {
        let query = CatalogQuery {
            include_item_types: Some("Movie".into()),
            ..query.clone()
        };
        let page = self
            .work_page(user, CatalogRead::Suggestions, &query)
            .await?;
        Ok(vec![
            json!({"CategoryId": "movies", "RecommendationType": "SimilarToRecentlyPlayed",
                       "Basename": "推荐电影", "Items": page.items}),
        ])
    }
}

impl Repositories {
    async fn items(&self, user: &User, query: &CatalogQuery) -> Result<CatalogPage> {
        let parent = query.parent_id.as_deref().unwrap_or_default();
        if let Some(node) = browse_parent(parent) {
            return self.browse_page(user, node, query).await;
        }
        if let Some(list) = list_target(parent) {
            let access = self
                .entries(
                    user,
                    list,
                    query.start_index.max(0) as usize,
                    Some(limit(query) as usize),
                )
                .await?;
            return Ok(match access {
                ListAccess::Allowed(page) => page,
                ListAccess::Missing | ListAccess::Forbidden => empty_page(),
            });
        }
        if let Some((work, season)) = season_id(parent) {
            return self.episodes(user, work, Some(season), query, None).await;
        }
        if let Some(work) = work_id(parent).filter(|_| !matches!(parent, "" | "0")) {
            if query.recursive
                || filters::values(query.include_item_types.as_deref())
                    .any(|value| value.eq_ignore_ascii_case("Episode"))
            {
                return self.episodes(user, work, query.season, query, None).await;
            }
            return self.seasons(user, work, query).await;
        }
        if let Some(work) = query.series_id.as_deref().and_then(work_id) {
            return self.episodes(user, work, query.season, query, None).await;
        }
        self.work_page(user, CatalogRead::Items, query).await
    }

    async fn work_detail(
        &self,
        user: &User,
        id: i64,
        query: &CatalogQuery,
    ) -> Result<Option<Value>> {
        let detail_query = CatalogQuery {
            ids: Some(id.to_string()),
            limit: Some(1),
            ..CatalogQuery::default()
        };
        let Some(mut item) = self
            .work_page(user, CatalogRead::Items, &detail_query)
            .await?
            .items
            .pop()
        else {
            return Ok(None);
        };
        if let Some(details) = self.db.get_work_details(id).await? {
            item["Overview"] = json!(details.overview);
        }
        if filters::values(query.fields.as_deref()).any(|value| value.eq_ignore_ascii_case("Path"))
        {
            let sources = self.db.list_sources(id, None).await?;
            item["Path"] = json!(sources.first().map(|source| &source.path));
        }
        item["CanDownload"] = json!(user.can_download);
        Ok(Some(item))
    }

    async fn source_detail(&self, user: &User, id: i64) -> Result<Option<Value>> {
        let Some(source) = self.db.get_source(id).await? else {
            return Ok(None);
        };
        let Some(folder) = self.db.get_folder(source.folder_id).await? else {
            return Ok(None);
        };
        if folder.is_ignored {
            return Ok(None);
        }
        let allowed = match folder.work_id {
            Some(work_id) => self.can_access_work(user, work_id).await?,
            None => category_allowed(user, &folder.category),
        };
        if !allowed {
            return Ok(None);
        }
        let mut item = self.file_item(id, &source.file_name);
        item["CanDownload"] = json!(user.can_download);
        Ok(Some(item))
    }

    async fn episode_detail(&self, user: &User, id: &str) -> Result<Option<Value>> {
        if let Some((work, season)) = season_id(id) {
            let query = CatalogQuery {
                limit: Some(i64::MAX),
                ..CatalogQuery::default()
            };
            return Ok(self
                .seasons(user, work, &query)
                .await?
                .items
                .into_iter()
                .find(|item| item["IndexNumber"] == season));
        }
        if let Some((work, season, episode)) = episode_id(id) {
            return Ok(self
                .episodes(
                    user,
                    work,
                    Some(season),
                    &CatalogQuery::default(),
                    Some(episode),
                )
                .await?
                .items
                .pop());
        }
        Ok(None)
    }
}

fn list_target(id: &str) -> Option<ListTarget> {
    if let Some(id) = prefixed_id(id, "pl_") {
        Some(ListTarget {
            id,
            kind: ListKind::Playlist,
        })
    } else {
        prefixed_id(id, "col_").map(|id| ListTarget {
            id,
            kind: ListKind::Collection,
        })
    }
}

pub(crate) fn season_id(id: &str) -> Option<(i64, i32)> {
    let (work, season) = id.strip_prefix("season_")?.rsplit_once('_')?;
    Some((work_id(work)?, season.parse().ok()?))
}

pub(crate) fn episode_id(id: &str) -> Option<(i64, i32, i32)> {
    let (head, episode) = id.strip_prefix("ep_")?.rsplit_once('_')?;
    let (work, season) = head.rsplit_once('_')?;
    Some((work_id(work)?, season.parse().ok()?, episode.parse().ok()?))
}

fn pagination(sql: &mut QueryBuilder<'_, Sqlite>, query: &CatalogQuery) {
    sql.push(" LIMIT ")
        .push_bind(limit(query))
        .push(" OFFSET ")
        .push_bind(query.start_index.max(0));
}

fn limit(query: &CatalogQuery) -> i64 {
    query.limit.unwrap_or(100).clamp(0, 500)
}

fn empty_page() -> CatalogPage {
    CatalogPage {
        items: Vec::new(),
        total: 0,
    }
}
