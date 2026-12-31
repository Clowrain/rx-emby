use async_trait::async_trait;
use rx_core::{
    models::{MediaWork, MediaWorkDetails},
    repo::{Page, WorkFilter, WorkRepo},
    Result,
};
use sqlx::{sqlite::SqliteRow, types::Json, QueryBuilder, Row, Sqlite};

use crate::{repository_error, trigram_phrase, SqliteDatabase};

const SELECT_WORKS: &str =
    "SELECT id, title, original_title, sort_title, media_type, category, year, tmdb_id,
            external_id, metadata_source, poster_path, backdrop_path, genres, tags, rating,
            created_at, updated_at FROM media_works";

#[async_trait]
impl WorkRepo for SqliteDatabase {
    async fn get_work(&self, id: i64) -> Result<Option<MediaWork>> {
        sqlx::query(&format!("{SELECT_WORKS} WHERE id = ?"))
            .bind(id)
            .try_map(decode_work)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn list_works(&self, filter: &WorkFilter, page: Page) -> Result<Vec<MediaWork>> {
        let mut query = QueryBuilder::<Sqlite>::new(SELECT_WORKS);
        query.push(" WHERE 1 = 1");

        if !filter.categories.is_empty() {
            query.push(" AND category IN (SELECT value FROM json_each(");
            query.push_bind(Json(&filter.categories)).push("))");
        }
        if let Some(media_type) = &filter.media_type {
            query.push(" AND media_type = ").push_bind(media_type);
        }
        if let Some(title) = filter.title.as_deref().filter(|title| !title.is_empty()) {
            push_title_filter(&mut query, title);
        }

        query
            .push(" ORDER BY id DESC LIMIT ")
            .push_bind(i64::from(page.limit));
        query.push(" OFFSET ").push_bind(i64::from(page.offset));
        query
            .build()
            .try_map(decode_work)
            .fetch_all(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn get_work_details(&self, work_id: i64) -> Result<Option<MediaWorkDetails>> {
        sqlx::query(
            "SELECT work_id, overview, tmdb_metadata FROM media_work_details WHERE work_id = ?",
        )
        .bind(work_id)
        .try_map(|row: SqliteRow| {
            Ok(MediaWorkDetails {
                work_id: row.try_get("work_id")?,
                overview: row.try_get("overview")?,
                tmdb_metadata: row.try_get::<Json<_>, _>("tmdb_metadata")?.0,
            })
        })
        .fetch_optional(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn save_work_details(&self, details: &MediaWorkDetails) -> Result<()> {
        sqlx::query(
            "INSERT INTO media_work_details (work_id, overview, tmdb_metadata) VALUES (?, ?, ?)
             ON CONFLICT (work_id) DO UPDATE SET
                 overview = excluded.overview, tmdb_metadata = excluded.tmdb_metadata",
        )
        .bind(details.work_id)
        .bind(&details.overview)
        .bind(Json(&details.tmdb_metadata))
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        Ok(())
    }
}

fn push_title_filter(query: &mut QueryBuilder<'_, Sqlite>, title: &str) {
    if title.chars().take(3).count() == 3 {
        query
            .push(" AND id IN (SELECT rowid FROM media_works_fts WHERE media_works_fts MATCH ")
            .push_bind(trigram_phrase(title))
            .push(")");
    } else {
        // FTS5 trigram cannot match one- or two-character titles.
        query
            .push(" AND (instr(lower(title), lower(")
            .push_bind(title.to_owned())
            .push(")) > 0 OR instr(lower(original_title), lower(")
            .push_bind(title.to_owned())
            .push(")) > 0 OR instr(lower(sort_title), lower(")
            .push_bind(title.to_owned())
            .push(")) > 0)");
    }
}

fn decode_work(row: SqliteRow) -> sqlx::Result<MediaWork> {
    Ok(MediaWork {
        id: row.try_get("id")?,
        title: row.try_get("title")?,
        original_title: row.try_get("original_title")?,
        sort_title: row.try_get("sort_title")?,
        media_type: row.try_get("media_type")?,
        category: row.try_get("category")?,
        year: row.try_get("year")?,
        tmdb_id: row.try_get("tmdb_id")?,
        external_id: row.try_get("external_id")?,
        metadata_source: row.try_get("metadata_source")?,
        poster_path: row.try_get("poster_path")?,
        backdrop_path: row.try_get("backdrop_path")?,
        genres: row.try_get::<Json<_>, _>("genres")?.0,
        tags: row.try_get::<Json<_>, _>("tags")?.0,
        rating: row.try_get("rating")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}
