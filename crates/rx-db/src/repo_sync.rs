use async_trait::async_trait;
use rx_core::{
    models::{MediaSource, ProviderKind, SyncFolder},
    repo::SyncRepo,
    Error, Result,
};
use sqlx::{sqlite::SqliteRow, types::Json, Row, SqliteConnection};

use crate::{
    repo_source::{decode_provider, provider_name, upsert_source},
    repository_error, SqliteDatabase,
};

const SELECT_FOLDERS: &str =
    "SELECT id, work_id, dir_key, content_hash, root_dir, raw_folder_name, clean_title,
            inferred_media_type, category, year, parsed_tmdb_id, parsed_imdb_id, scrape_state,
            parse_confidence, match_tier, episodes_unresolved, is_locked, is_ignored,
            source_provider, provider_meta_json FROM sync_folders";

impl SqliteDatabase {
    pub async fn provider_folders(&self, provider: ProviderKind) -> Result<Vec<SyncFolder>> {
        sqlx::query(&format!("{SELECT_FOLDERS} WHERE source_provider = ?"))
            .bind(provider_name(provider))
            .try_map(decode_folder)
            .fetch_all(self.read_pool())
            .await
            .map_err(repository_error)
    }

    pub async fn find_provider_folder(
        &self,
        provider: ProviderKind,
        dir_key: i64,
    ) -> Result<Option<SyncFolder>> {
        sqlx::query(&format!("{SELECT_FOLDERS} WHERE source_provider = ? AND dir_key = ?"))
            .bind(provider_name(provider))
            .bind(dir_key)
            .try_map(decode_folder)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    pub async fn save_provider_folder(
        &self,
        folder: &SyncFolder,
        sources: &[MediaSource],
    ) -> Result<i64> {
        if let Some(source) = sources.iter().find(|source| {
            source.folder_id != folder.id || source.source_provider != folder.source_provider
        }) {
            return Err(Error::InvalidInput(format!(
                "媒体源 {} 不属于目录 {}",
                source.id, folder.id
            )));
        }
        let mut transaction = self
            .write_pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(repository_error)?;
        let folder_id = upsert_folder(&mut transaction, folder)
            .await
            .map_err(repository_error)?;
        for source in sources {
            upsert_source(&mut transaction, folder_id, source)
                .await
                .map_err(repository_error)?;
        }
        sqlx::query(
            "UPDATE sync_folders SET file_count = (SELECT count(*) FROM sync_files WHERE folder_id = ?1)
             WHERE id = ?1",
        )
        .bind(folder_id)
        .execute(&mut *transaction)
        .await
        .map_err(repository_error)?;
        if let Some(work_id) = folder.work_id {
            sqlx::query(
                "UPDATE media_works SET
                 active_folder_count = (SELECT count(*) FROM sync_folders WHERE work_id = ?1 AND NOT is_ignored),
                 active_file_count = (SELECT coalesce(sum(file_count), 0) FROM sync_folders WHERE work_id = ?1 AND NOT is_ignored)
                 WHERE id = ?1",
            )
            .bind(work_id)
            .execute(&mut *transaction)
            .await
            .map_err(repository_error)?;
        }
        transaction.commit().await.map_err(repository_error)?;
        Ok(folder_id)
    }
}

#[async_trait]
impl SyncRepo for SqliteDatabase {
    async fn get_folder(&self, id: i64) -> Result<Option<SyncFolder>> {
        sqlx::query(&format!("{SELECT_FOLDERS} WHERE id = ?"))
            .bind(id)
            .try_map(decode_folder)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn save_folder(&self, folder: &SyncFolder, sources: &[MediaSource]) -> Result<()> {
        self.save_provider_folder(folder, sources).await.map(|_| ())
    }
}

async fn upsert_folder(conn: &mut SqliteConnection, folder: &SyncFolder) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "INSERT INTO sync_folders
             (work_id, dir_key, content_hash, root_dir, raw_folder_name, clean_title,
              inferred_media_type, category, year, parsed_tmdb_id, parsed_imdb_id, scrape_state,
              parse_confidence, match_tier, episodes_unresolved, is_locked, is_ignored,
              source_provider, provider_meta_json)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (source_provider, dir_key) DO UPDATE SET
             work_id = excluded.work_id,
             content_hash = excluded.content_hash, root_dir = excluded.root_dir,
             raw_folder_name = excluded.raw_folder_name, clean_title = excluded.clean_title,
             inferred_media_type = excluded.inferred_media_type, category = excluded.category,
             year = excluded.year, parsed_tmdb_id = excluded.parsed_tmdb_id,
             parsed_imdb_id = excluded.parsed_imdb_id, scrape_state = excluded.scrape_state,
             parse_confidence = excluded.parse_confidence, match_tier = excluded.match_tier,
             episodes_unresolved = excluded.episodes_unresolved, is_locked = excluded.is_locked,
             is_ignored = excluded.is_ignored, updated_at = excluded.updated_at,
             provider_meta_json = excluded.provider_meta_json
         RETURNING id",
    )
    .bind(folder.work_id)
    .bind(folder.dir_key)
    .bind(folder.content_hash)
    .bind(&folder.root_dir)
    .bind(&folder.raw_folder_name)
    .bind(&folder.clean_title)
    .bind(&folder.inferred_media_type)
    .bind(&folder.category)
    .bind(folder.year)
    .bind(folder.parsed_tmdb_id)
    .bind(&folder.parsed_imdb_id)
    .bind(&folder.scrape_state)
    .bind(folder.parse_confidence)
    .bind(folder.match_tier)
    .bind(folder.episodes_unresolved)
    .bind(folder.is_locked)
    .bind(folder.is_ignored)
    .bind(provider_name(folder.source_provider))
    .bind(Json(&folder.provider_meta_json))
    .fetch_one(conn)
    .await
}

fn decode_folder(row: SqliteRow) -> sqlx::Result<SyncFolder> {
    Ok(SyncFolder {
        id: row.try_get("id")?,
        work_id: row.try_get("work_id")?,
        dir_key: row.try_get("dir_key")?,
        content_hash: row.try_get("content_hash")?,
        root_dir: row.try_get("root_dir")?,
        raw_folder_name: row.try_get("raw_folder_name")?,
        clean_title: row.try_get("clean_title")?,
        inferred_media_type: row.try_get("inferred_media_type")?,
        category: row.try_get("category")?,
        year: row.try_get("year")?,
        parsed_tmdb_id: row.try_get("parsed_tmdb_id")?,
        parsed_imdb_id: row.try_get("parsed_imdb_id")?,
        scrape_state: row.try_get("scrape_state")?,
        parse_confidence: row.try_get("parse_confidence")?,
        match_tier: row.try_get("match_tier")?,
        episodes_unresolved: row.try_get("episodes_unresolved")?,
        is_locked: row.try_get("is_locked")?,
        is_ignored: row.try_get("is_ignored")?,
        source_provider: decode_provider(&row)?,
        provider_meta_json: row.try_get::<Json<_>, _>("provider_meta_json")?.0,
    })
}
