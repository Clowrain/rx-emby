use std::collections::{BTreeMap, HashMap};

use rx_core::{models::ProviderKind, repo::MediaSourceRepo, Error, Result};
use rx_provider_p115::{P115ShareLink, ShareMediaFile};
use rx_recognizer::{
    compute_dir_key, compute_path_hash,
    sync::{
        build_folder_matches, build_media_source, build_sync_folder, directory_fingerprint,
        folder_representatives, resolve_dir_shapes, FolderMatch,
    },
    ParsedStrmRecord,
};
use serde_json::{json, Value};

use crate::{adapters::storage, sync_runner::browse::upsert_path};

use super::{tasks::TaskError, VaultWorker};

const PROVIDER: ProviderKind = ProviderKind::P115Share;

impl VaultWorker {
    pub(super) async fn ingest_share(
        &self,
        share: &P115ShareLink,
        require_all: bool,
    ) -> std::result::Result<(), TaskError> {
        let media = self
            .provider
            .collect_share_media(share)
            .await
            .map_err(TaskError::Read)?;
        let subtitles: BTreeMap<_, _> = media
            .subtitles
            .into_iter()
            .map(|file| (share_path(&share.share_code, &file.relative_path), file))
            .collect();
        let mut records = Vec::with_capacity(media.videos.len());
        let mut sizes = HashMap::new();
        let mut reviews = HashMap::new();
        let mut hits = Vec::new();
        for file in &media.videos {
            hits.clear();
            let path = format!("/{}", file.relative_path);
            let escaped = path
                .replace('%', "%25")
                .replace('#', "%23")
                .replace('?', "%3F");
            let Ok((mut record, review)) = self
                .recognizer
                .parse_with_review_for_provider(&escaped, PROVIDER, &mut hits)
            else {
                continue;
            };
            record.alist_path = path;
            record.path_hash = compute_path_hash(&record.alist_path);
            if sizes
                .insert(
                    record.path_hash,
                    file.entry
                        .size_bytes
                        .and_then(|size| i64::try_from(size).ok()),
                )
                .is_some()
            {
                return Err(Error::Conflict("分享内有重复的视频路径".into()).into());
            }
            if let Some(reason) = review {
                reviews.insert(record.path_hash, reason);
            }
            record.file_name.clone_from(&file.entry.name);
            record.provider_meta_json = file_metadata(file);
            records.push(record);
        }
        if records.is_empty() || (require_all && records.len() != media.videos.len()) {
            return Err(Error::Conflict(format!(
                "分享视频识别成功 {}/{} 条，需人工处理",
                records.len(),
                media.videos.len()
            ))
            .into());
        }
        self.recognizer
            .refine_with_reviews(&mut records, &mut reviews);
        resolve_dir_shapes(
            &self.db,
            &self.db,
            &mut records,
            &mut reviews,
            &self.recognizer,
            true,
        )
        .await?;
        index_share_paths(
            &share.share_code,
            &mut records,
            &mut reviews,
            &mut sizes,
            &subtitles,
        );
        self.save_share_records(records, &reviews, &sizes).await?;
        Ok(())
    }

    async fn save_share_records(
        &self,
        mut records: Vec<ParsedStrmRecord>,
        reviews: &HashMap<i64, &'static str>,
        sizes: &HashMap<i64, Option<i64>>,
    ) -> Result<()> {
        records.sort_unstable_by(|a, b| {
            (&a.root_dir, &a.alist_path).cmp(&(&b.root_dir, &b.alist_path))
        });
        let groups = build_folder_matches(&records, reviews);
        let representatives = folder_representatives(records.iter());
        for files in records.chunk_by(|a, b| a.root_dir == b.root_dir) {
            let root = files[0].root_dir.as_str();
            let (Some(rep), Some(group)) = (representatives.get(root), groups.get(root)) else {
                return Err(Error::Conflict(format!(
                    "无法为 115 目录 {root} 建立媒体索引"
                )));
            };
            let content_hash = directory_fingerprint(files, reviews);
            self.save_share_folder(rep, group, content_hash, files, sizes)
                .await?;
        }
        Ok(())
    }

    async fn save_share_folder(
        &self,
        rep: &ParsedStrmRecord,
        group: &FolderMatch,
        content_hash: i64,
        records: &[ParsedStrmRecord],
        sizes: &HashMap<i64, Option<i64>>,
    ) -> Result<()> {
        let previous = self
            .db
            .find_provider_folder(PROVIDER, compute_dir_key(&rep.root_dir))
            .await?;
        let mut folder = build_sync_folder(rep, group, content_hash, PROVIDER, previous.as_ref());
        for key in [
            "scope",
            "share_code",
            "receive_code",
            "file_id",
            "file_name",
        ] {
            folder.provider_meta_json[key] = rep.provider_meta_json[key].clone();
        }
        let mut sources = Vec::with_capacity(records.len());
        for record in records {
            let previous = self
                .db
                .find_source_by_path_hash(PROVIDER, record.path_hash)
                .await?;
            let mut source = build_media_source(record, folder.id, PROVIDER, previous.as_ref());
            source.file_size_bytes = sizes.get(&record.path_hash).copied().flatten();
            sources.push(source);
        }
        let id = self.db.save_provider_folder(&folder, &sources).await?;
        if !folder.is_ignored {
            let mut tx = self
                .db
                .write_pool()
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(storage)?;
            let count = sqlx::query_scalar("SELECT COUNT(*) FROM sync_files WHERE folder_id = ?")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
            upsert_path(&mut tx, id, &folder.root_dir, folder.work_id, count)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
        }
        Ok(())
    }
}

fn index_share_paths(
    share_code: &str,
    records: &mut [ParsedStrmRecord],
    reviews: &mut HashMap<i64, &'static str>,
    sizes: &mut HashMap<i64, Option<i64>>,
    subtitles: &BTreeMap<String, ShareMediaFile>,
) {
    let relative_reviews = std::mem::take(reviews);
    let relative_sizes = std::mem::take(sizes);
    for record in records {
        let relative_hash = record.path_hash;
        record.alist_path = share_path(share_code, record.alist_path.trim_start_matches('/'));
        record.path_hash = compute_path_hash(&record.alist_path);
        if let Some(&review) = relative_reviews.get(&relative_hash) {
            reviews.insert(record.path_hash, review);
        }
        if let Some(&size) = relative_sizes.get(&relative_hash) {
            sizes.insert(record.path_hash, size);
        }
        record.root_dir = format!("115/{share_code}/{}", record.root_dir);
        attach_subtitles(record, subtitles);
    }
}

fn share_path(share_code: &str, relative_path: &str) -> String {
    format!("/115/{share_code}/{relative_path}")
}

fn file_metadata(file: &ShareMediaFile) -> Value {
    let mut metadata = file.entry.source.provider_meta_json.clone();
    metadata["scope"] = json!(file.entry.source.scope);
    metadata["file_name"] = json!(file.entry.name);
    metadata
}

fn attach_subtitles(record: &mut ParsedStrmRecord, subtitles: &BTreeMap<String, ShareMediaFile>) {
    let (stem, _) = record
        .alist_path
        .rsplit_once('.')
        .unwrap_or((&record.alist_path, ""));
    let prefix = format!("{stem}.");
    let mut metadata = serde_json::Map::new();
    for (path, subtitle) in subtitles.range(prefix.clone()..) {
        if !path.starts_with(&prefix) {
            break;
        }
        record.subtitles.push(path.clone());
        metadata.insert(path.clone(), file_metadata(subtitle));
    }
    if !metadata.is_empty() {
        record.provider_meta_json["subtitles"] = Value::Object(metadata);
    }
}
