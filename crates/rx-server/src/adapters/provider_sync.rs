use super::storage;
use rx_core::{models::ProviderKind, repo::MediaSourceRepo, Error, Result};
use rx_db::{provider_name, SqliteDatabase};
use rx_recognizer::{
    compute_dir_key,
    sync::{
        build_folder_matches, build_media_source, build_sync_folder, directory_fingerprint,
        folder_representatives, resolve_dir_shapes, FolderMatch,
    },
    ParsedStrmRecord, Recognizer, SyncDiffStats,
};
use sqlx::{types::Json, Connection, SqliteConnection};
use std::collections::HashMap;

const PROVIDER: ProviderKind = ProviderKind::XiaoyaStrm;
const CIRCUIT_BREAKER_MIN_DELETE: i64 = 100;
const CIRCUIT_BREAKER_MAX_PERCENT: i64 = 15;

pub(crate) struct SyncStore<'a>(pub &'a SqliteDatabase);

impl SyncStore<'_> {
    pub async fn snapshot_sources(&self, stage: &mut SqliteConnection) -> Result<i64> {
        let result = sqlx::query(
            "INSERT INTO stale_sources (path_hash, folder_id)
             SELECT s.path_hash, s.folder_id FROM sync_files s
             JOIN sync_folders f ON f.id = s.folder_id
             WHERE s.source_provider = ? AND f.source_provider = ?",
        )
        .bind(provider_name(PROVIDER))
        .bind(provider_name(PROVIDER))
        .execute(stage)
        .await
        .map_err(storage)?;
        Ok(i64::try_from(result.rows_affected()).unwrap_or(i64::MAX))
    }

    pub async fn save_bucket(
        &self,
        stage: &mut SqliteConnection,
        recognizer: &Recognizer,
        mut records: Vec<ParsedStrmRecord>,
        mut reviews: HashMap<i64, &'static str>,
        truncated: bool,
        stats: &mut SyncDiffStats,
    ) -> Result<()> {
        resolve_dir_shapes(
            self.0,
            self.0,
            &mut records,
            &mut reviews,
            recognizer,
            !truncated,
        )
        .await?;
        records.sort_unstable_by(|a, b| {
            (&a.root_dir, &a.alist_path, a.path_hash).cmp(&(
                &b.root_dir,
                &b.alist_path,
                b.path_hash,
            ))
        });
        let groups = build_folder_matches(&records, &reviews);
        let representatives = folder_representatives(records.iter());
        for files in records.chunk_by(|a, b| a.root_dir == b.root_dir) {
            let root_dir = files[0].root_dir.as_str();
            let Some(rep) = representatives.get(root_dir).copied() else {
                continue;
            };
            let Some(group) = groups.get(root_dir) else {
                continue;
            };
            let fingerprint = directory_fingerprint(files, &reviews);
            let content_hash = if truncated { 0 } else { fingerprint };
            self.save_folder(stage, files, rep, group, (fingerprint, content_hash), stats)
                .await?;
        }
        Ok(())
    }

    async fn save_folder(
        &self,
        stage: &mut SqliteConnection,
        files: &[ParsedStrmRecord],
        rep: &ParsedStrmRecord,
        group: &FolderMatch,
        (fingerprint, content_hash): (i64, i64),
        stats: &mut SyncDiffStats,
    ) -> Result<()> {
        let dir_key = compute_dir_key(&rep.root_dir);
        let existing = self.0.find_provider_folder(PROVIDER, dir_key).await?;
        if let Some(folder) = existing
            .as_ref()
            .filter(|folder| folder.content_hash == fingerprint)
        {
            sqlx::query("DELETE FROM stale_sources WHERE folder_id = ?")
                .bind(folder.id)
                .execute(stage)
                .await
                .map_err(storage)?;
            return Ok(());
        }

        let folder = build_sync_folder(rep, group, content_hash, PROVIDER, existing.as_ref());
        let mut sources = Vec::with_capacity(files.len());
        for record in files {
            let previous = self
                .0
                .find_source_by_path_hash(PROVIDER, record.path_hash)
                .await?;
            if previous.is_none() {
                stats.added_episodes += 1;
            }
            sources.push(build_media_source(
                record,
                folder.id,
                PROVIDER,
                previous.as_ref(),
            ));
        }
        let folder_id = self.0.save_provider_folder(&folder, &sources).await?;
        let hashes = files
            .iter()
            .map(|record| record.path_hash)
            .collect::<Vec<_>>();
        sqlx::query(
            "DELETE FROM stale_sources WHERE path_hash IN (SELECT value FROM json_each(?))",
        )
        .bind(Json(hashes))
        .execute(&mut *stage)
        .await
        .map_err(storage)?;
        sqlx::query("INSERT OR IGNORE INTO updated_folders (id) VALUES (?)")
            .bind(folder_id)
            .execute(stage)
            .await
            .map_err(storage)?;
        if existing.is_none() {
            stats.new_media_items += 1;
        }
        Ok(())
    }

    pub async fn reconcile(
        &self,
        stage: &mut SqliteConnection,
        existing_count: i64,
    ) -> Result<i32> {
        let stale: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stale_sources")
            .fetch_one(&mut *stage)
            .await
            .map_err(storage)?;
        if stale > CIRCUIT_BREAKER_MIN_DELETE
            && i128::from(stale) * 100
                > i128::from(existing_count) * i128::from(CIRCUIT_BREAKER_MAX_PERCENT)
        {
            return Err(Error::Conflict(format!(
                "安全熔断：待移除 {stale} 条片源，占原有 {existing_count} 条的比例超过 {CIRCUIT_BREAKER_MAX_PERCENT}%"
            )));
        }
        if stale == 0 {
            return Ok(0);
        }
        let provider = provider_name(PROVIDER);
        let mut tx = stage.begin_with("BEGIN IMMEDIATE").await.map_err(storage)?;
        let deleted = sqlx::query(
            "DELETE FROM sync_files WHERE source_provider = ?
             AND path_hash IN (SELECT path_hash FROM stale_sources)
             AND folder_id IN (SELECT id FROM sync_folders WHERE source_provider = ?)",
        )
        .bind(provider)
        .bind(provider)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
        sqlx::query(
            "DELETE FROM sync_folders WHERE source_provider = ?
             AND id IN (SELECT folder_id FROM stale_sources)
             AND NOT EXISTS (SELECT 1 FROM sync_files s WHERE s.folder_id = sync_folders.id)",
        )
        .bind(provider)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        Ok(i32::try_from(deleted.rows_affected()).unwrap_or(i32::MAX))
    }
}
