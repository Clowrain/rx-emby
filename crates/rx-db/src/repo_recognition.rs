use async_trait::async_trait;
use rx_core::{
    models::{BrowseNode, CatalogTitle, RecognitionKey, RecognitionRecord},
    repo::{BrowseRepo, CatalogRepo, Page, RecognitionRepo},
    Result,
};
use sqlx::{sqlite::SqliteRow, types::Json, QueryBuilder, Row, Sqlite};

use crate::{repository_error, trigram_phrase, SqliteDatabase};

const SELECT_NODES: &str =
    "SELECT node_id, parent_id, node_kind, name, full_path, folder_id, work_id,
            child_dir_count, file_count, updated_at FROM browse_nodes";

#[async_trait]
impl CatalogRepo for SqliteDatabase {
    async fn find_titles(
        &self,
        media_type: &str,
        normalized_title: &str,
        year: Option<i32>,
        page: Page,
    ) -> Result<Vec<CatalogTitle>> {
        if !self.has_catalog || normalized_title.is_empty() {
            return Ok(Vec::new());
        }

        let mut query = QueryBuilder::<Sqlite>::new(
            "SELECT id, source, tmdb_id, imdb_id, media_type, title, norm_title, year, popularity
             FROM catalog.catalog_titles WHERE media_type = ",
        );
        query.push_bind(media_type);

        if let Some(year) = year {
            query.push(" AND year = ").push_bind(year);
        }
        if normalized_title.chars().take(3).count() == 3 {
            query
                .push(
                    " AND id IN (SELECT rowid FROM catalog.catalog_titles_fts
                                  WHERE catalog_titles_fts MATCH ",
                )
                .push_bind(trigram_phrase(normalized_title))
                .push(")");
        } else {
            // Short normalized titles still have an indexed exact lookup.
            query.push(" AND norm_title = ").push_bind(normalized_title);
        }

        query
            .push(" ORDER BY (norm_title = ")
            .push_bind(normalized_title)
            .push(") DESC, popularity DESC, id LIMIT ")
            .push_bind(i64::from(page.limit))
            .push(" OFFSET ")
            .push_bind(i64::from(page.offset));
        query
            .build()
            .try_map(decode_catalog_title)
            .fetch_all(self.read_pool())
            .await
            .map_err(repository_error)
    }
}

#[async_trait]
impl RecognitionRepo for SqliteDatabase {
    async fn get_recognition(&self, key: &RecognitionKey) -> Result<Option<RecognitionRecord>> {
        sqlx::query(
            "SELECT work_id, tmdb_id, year, season_override, episode_offset,
                    metadata_source, external_id, payload
             FROM recognition_cache WHERE cache_kind = ? AND lookup_key = ? AND media_type = ?",
        )
        .bind(&key.cache_kind)
        .bind(&key.lookup_key)
        .bind(&key.media_type)
        .try_map(|row: SqliteRow| {
            Ok(RecognitionRecord {
                key: key.clone(),
                work_id: row.try_get("work_id")?,
                tmdb_id: row.try_get("tmdb_id")?,
                year: row.try_get("year")?,
                season_override: row.try_get("season_override")?,
                episode_offset: row.try_get("episode_offset")?,
                metadata_source: row.try_get("metadata_source")?,
                external_id: row.try_get("external_id")?,
                payload: row
                    .try_get::<Option<Json<_>>, _>("payload")?
                    .map(|json| json.0),
            })
        })
        .fetch_optional(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn save_recognition(&self, record: &RecognitionRecord) -> Result<()> {
        sqlx::query(
            "INSERT INTO recognition_cache
                 (cache_kind, lookup_key, media_type, work_id, tmdb_id, year, season_override,
                  episode_offset, metadata_source, external_id, payload)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (cache_kind, lookup_key, media_type) DO UPDATE SET
                 work_id = excluded.work_id, tmdb_id = excluded.tmdb_id, year = excluded.year,
                 season_override = excluded.season_override, episode_offset = excluded.episode_offset,
                 metadata_source = excluded.metadata_source, external_id = excluded.external_id,
                 payload = excluded.payload, updated_at = excluded.updated_at",
        )
        .bind(&record.key.cache_kind)
        .bind(&record.key.lookup_key)
        .bind(&record.key.media_type)
        .bind(record.work_id)
        .bind(record.tmdb_id)
        .bind(record.year)
        .bind(record.season_override)
        .bind(record.episode_offset)
        .bind(&record.metadata_source)
        .bind(&record.external_id)
        .bind(record.payload.as_ref().map(Json))
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        Ok(())
    }
}

#[async_trait]
impl BrowseRepo for SqliteDatabase {
    async fn get_node(&self, node_id: i64) -> Result<Option<BrowseNode>> {
        sqlx::query(&format!("{SELECT_NODES} WHERE node_id = ?"))
            .bind(node_id)
            .try_map(decode_browse_node)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn list_children(&self, parent_id: i64, page: Page) -> Result<Vec<BrowseNode>> {
        sqlx::query(&format!(
            "{SELECT_NODES} WHERE parent_id = ? ORDER BY node_kind, name, node_id LIMIT ? OFFSET ?"
        ))
        .bind(parent_id)
        .bind(i64::from(page.limit))
        .bind(i64::from(page.offset))
        .try_map(decode_browse_node)
        .fetch_all(self.read_pool())
        .await
        .map_err(repository_error)
    }
}

fn decode_catalog_title(row: SqliteRow) -> sqlx::Result<CatalogTitle> {
    Ok(CatalogTitle {
        id: row.try_get("id")?,
        source: row.try_get("source")?,
        tmdb_id: row.try_get("tmdb_id")?,
        imdb_id: row.try_get("imdb_id")?,
        media_type: row.try_get("media_type")?,
        title: row.try_get("title")?,
        norm_title: row.try_get("norm_title")?,
        year: row.try_get("year")?,
        popularity: row.try_get("popularity")?,
    })
}

fn decode_browse_node(row: SqliteRow) -> sqlx::Result<BrowseNode> {
    Ok(BrowseNode {
        node_id: row.try_get("node_id")?,
        parent_id: row.try_get("parent_id")?,
        node_kind: row.try_get("node_kind")?,
        name: row.try_get("name")?,
        full_path: row.try_get("full_path")?,
        folder_id: row.try_get("folder_id")?,
        work_id: row.try_get("work_id")?,
        child_dir_count: row.try_get("child_dir_count")?,
        file_count: row.try_get("file_count")?,
        updated_at: row.try_get("updated_at")?,
    })
}
