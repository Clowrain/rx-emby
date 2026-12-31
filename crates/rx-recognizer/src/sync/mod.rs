pub mod dedup;
pub mod dir_shape;
pub mod fingerprint;
pub mod group;

pub use dedup::{
    deduplicate_paths_with_reviews, deduplicate_records, deduplicate_records_with_reviews,
    folder_representatives,
};
pub use dir_shape::resolve_dir_shapes;
pub use fingerprint::{
    dir_shape_fingerprint, directory_fingerprint, normalize_catalog_title, record_digest,
};
pub use group::{build_folder_matches, build_media_source, build_sync_folder, FolderMatch};

use crate::{compute_dir_key, model::ParsedStrmRecord, recognizer::Recognizer};
use async_trait::async_trait;
use rx_core::{
    models::{ProviderKind, SyncFolder},
    repo::{CatalogRepo, MediaSourceRepo, RecognitionRepo, SyncRepo},
    Error, Result,
};
use std::collections::{HashMap, HashSet};
use tracing::warn;

const CIRCUIT_BREAKER_MIN_DELETE: usize = 100;
const CIRCUIT_BREAKER_MAX_RATIO: f64 = 0.15;

#[derive(Debug, Default, Clone)]
pub struct SyncDiffStats {
    pub total_lines: i32,
    pub added_episodes: i32,
    pub deleted_episodes: i32,
    pub new_media_items: i32,
    pub updated_folder_ids: Vec<i64>,
    pub deleted_folder_ids: Vec<i64>,
}

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub provider: ProviderKind,
    pub force: bool,
    pub reparse: bool,
    pub truncated: bool,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            provider: ProviderKind::XiaoyaStrm,
            force: false,
            reparse: false,
            truncated: false,
        }
    }
}

/// 同源片源轻量索引项，用于按 `source_provider` 隔离执行失效对账与熔断检查。
#[derive(Debug, Clone)]
pub struct ProviderSourceRef {
    pub path_hash: i64,
    pub folder_id: i64,
    pub dir_key: i64,
    pub source_provider: ProviderKind,
    pub is_protected: bool,
}

/// 面向多源同步的仓储扩展接口，复用 `rx_core::repo::{SyncRepo, MediaSourceRepo}`
/// 并严格按 `ProviderKind` 隔离存量查询与失效清理，防止跨源误删。
#[async_trait]
pub trait ProviderSyncStore: SyncRepo + MediaSourceRepo + Send + Sync {
    async fn list_provider_folders(&self, provider: ProviderKind) -> Result<Vec<SyncFolder>>;
    async fn list_provider_source_hashes(
        &self,
        provider: ProviderKind,
    ) -> Result<Vec<ProviderSourceRef>>;
    async fn delete_provider_sources(
        &self,
        provider: ProviderKind,
        path_hashes: &[i64],
    ) -> Result<usize>;
    async fn delete_empty_provider_folders(
        &self,
        provider: ProviderKind,
        folder_ids: &[i64],
    ) -> Result<usize>;
}

pub struct SyncPipeline<'a, S: ?Sized, R: ?Sized, C: ?Sized> {
    store: &'a S,
    recognition_repo: &'a R,
    catalog_repo: &'a C,
    recognizer: &'a Recognizer,
}

impl<'a, S, R, C> SyncPipeline<'a, S, R, C>
where
    S: ProviderSyncStore + ?Sized,
    R: RecognitionRepo + ?Sized,
    C: CatalogRepo + ?Sized,
{
    pub fn new(
        store: &'a S,
        recognition_repo: &'a R,
        catalog_repo: &'a C,
        recognizer: &'a Recognizer,
    ) -> Self {
        Self {
            store,
            recognition_repo,
            catalog_repo,
            recognizer,
        }
    }

    /// 执行去重、目录定性、指纹增量跳过、按目录落库及同源失效片源熔断清理。
    pub async fn sync_records(
        &self,
        records: Vec<ParsedStrmRecord>,
        mut reviews: HashMap<i64, &'static str>,
        total_lines: i32,
        options: &SyncOptions,
    ) -> Result<SyncDiffStats> {
        let mut records = if options.reparse {
            deduplicate_paths_with_reviews(records, Some(&mut reviews))
        } else {
            deduplicate_records_with_reviews(records, Some(&mut reviews))
        };
        resolve_dir_shapes(
            self.recognition_repo,
            self.catalog_repo,
            &mut records,
            &mut reviews,
            self.recognizer,
            !options.truncated,
        )
        .await?;

        let existing_folders = self.store.list_provider_folders(options.provider).await?;
        let existing_sources = self
            .store
            .list_provider_source_hashes(options.provider)
            .await?;
        let existing_count = existing_sources
            .iter()
            .filter(|s| s.source_provider == options.provider)
            .count();

        if existing_count > 0 && records.is_empty() {
            return Err(Error::Conflict(format!(
                "安全熔断：来源 {:?} 本次解析出 0 条有效视频，拒绝清空现有 {existing_count} 条记录",
                options.provider
            )));
        }

        let folder_by_key: HashMap<i64, &SyncFolder> = existing_folders
            .iter()
            .filter(|f| f.source_provider == options.provider)
            .map(|f| (f.dir_key, f))
            .collect();

        // 在落盘任何新目录指纹前先计算待删集合并校验熔断比例，避免熔断中断后重跑跳过失效对账。
        let stale_sources = if options.truncated {
            Vec::new()
        } else {
            let all_seen_hashes: HashSet<i64> = records.iter().map(|r| r.path_hash).collect();
            let stale = collect_stale_sources(&existing_sources, &all_seen_hashes, options);
            check_delete_circuit_breaker(existing_count, stale.len(), options)?;
            stale
        };

        let mut stats = self
            .upsert_changed_folders(&mut records, &reviews, &folder_by_key, options)
            .await?;
        stats.total_lines = total_lines;

        if options.truncated {
            warn!(
                total_lines,
                provider = ?options.provider,
                "索引因行数上限截断，已跳过同源失效片源删除对账"
            );
            return Ok(stats);
        }

        self.cleanup_stale_provider_records(&stale_sources, options, &mut stats)
            .await?;
        Ok(stats)
    }

    async fn upsert_changed_folders(
        &self,
        records: &mut [ParsedStrmRecord],
        reviews: &HashMap<i64, &'static str>,
        folder_by_key: &HashMap<i64, &SyncFolder>,
        options: &SyncOptions,
    ) -> Result<SyncDiffStats> {
        records.sort_unstable_by(|a, b| {
            (&a.root_dir, &a.alist_path, a.path_hash).cmp(&(&b.root_dir, &b.alist_path, b.path_hash))
        });
        let groups = build_folder_matches(records, reviews);
        let reps = folder_representatives(records.iter());

        let mut stats = SyncDiffStats::default();

        for files in records.chunk_by(|a, b| a.root_dir == b.root_dir) {
            let root_dir = files[0].root_dir.as_str();
            let dir_key = compute_dir_key(root_dir);
            let raw_fp = directory_fingerprint(files, reviews);
            let existing = folder_by_key.get(&dir_key).copied();

            if !options.reparse && existing.is_some_and(|f| f.content_hash == raw_fp) {
                continue;
            }

            let content_hash = if options.truncated { 0 } else { raw_fp };
            let Some(rep) = reps.get(root_dir).copied() else {
                continue;
            };
            let Some(group) = groups.get(root_dir) else {
                continue;
            };
            let folder = build_sync_folder(rep, group, content_hash, options.provider, existing);
            let mut sources = Vec::with_capacity(files.len());
            for rec in files {
                let prev = self
                    .store
                    .find_source_by_path_hash(options.provider, rec.path_hash)
                    .await?;
                if prev.is_none() {
                    stats.added_episodes += 1;
                }
                sources.push(build_media_source(
                    rec,
                    folder.id,
                    options.provider,
                    prev.as_ref(),
                ));
            }
            self.store.save_folder(&folder, &sources).await?;
            if existing.is_none() {
                stats.new_media_items += 1;
            }
            stats.updated_folder_ids.push(folder.id);
        }

        Ok(stats)
    }

    async fn cleanup_stale_provider_records(
        &self,
        stale: &[&ProviderSourceRef],
        options: &SyncOptions,
        stats: &mut SyncDiffStats,
    ) -> Result<()> {
        if stale.is_empty() {
            return Ok(());
        }

        let stale_hashes: Vec<i64> = stale.iter().map(|s| s.path_hash).collect();
        let affected_folders: Vec<i64> = stale
            .iter()
            .map(|s| s.folder_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let deleted = self
            .store
            .delete_provider_sources(options.provider, &stale_hashes)
            .await?;
        stats.deleted_episodes = i32::try_from(deleted).unwrap_or(i32::MAX);

        let removed_folders = self
            .store
            .delete_empty_provider_folders(options.provider, &affected_folders)
            .await?;
        if removed_folders > 0 {
            stats.deleted_folder_ids = affected_folders;
        }
        Ok(())
    }
}

fn collect_stale_sources<'a>(
    existing_sources: &'a [ProviderSourceRef],
    all_seen_hashes: &HashSet<i64>,
    options: &SyncOptions,
) -> Vec<&'a ProviderSourceRef> {
    existing_sources
        .iter()
        .filter(|s| {
            s.source_provider == options.provider
                && !all_seen_hashes.contains(&s.path_hash)
                && (!options.reparse || !s.is_protected)
        })
        .collect()
}

fn check_delete_circuit_breaker(
    existing_count: usize,
    stale_count: usize,
    options: &SyncOptions,
) -> Result<()> {
    if existing_count == 0
        || options.force
        || options.reparse
        || stale_count <= CIRCUIT_BREAKER_MIN_DELETE
    {
        return Ok(());
    }
    let ratio = stale_count as f64 / existing_count as f64;
    if ratio > CIRCUIT_BREAKER_MAX_RATIO {
        return Err(Error::Conflict(format!(
            "安全熔断：来源 {:?} 检测到待移除 {} 条记录（占比 {:.1}% > 15%），已中止以防上游残缺误删",
            options.provider,
            stale_count,
            ratio * 100.0
        )));
    }
    Ok(())
}
