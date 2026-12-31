use super::fingerprint::{dir_shape_fingerprint, normalize_catalog_title};
use crate::{
    context::apply_dir_shape_to_records,
    model::ParsedStrmRecord,
    path,
    recognizer::{dir_shape_cache_key, scan_title_year, Recognizer},
    words,
};
use rx_core::{
    models::{CatalogTitle, RecognitionKey, RecognitionRecord},
    repo::{CatalogRepo, Page, RecognitionRepo},
    Result,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};

const DIR_SHAPE_CACHE_KIND: &str = "dir_shape";
const CATALOG_SAMPLE_PAGE: Page = Page {
    offset: 0,
    limit: 20,
};

/// 通过 `RecognitionRepo` 与 `CatalogRepo` 完成待定目录的同步定性（缓存优先，其次离线词典）。
pub async fn resolve_dir_shapes<R, C>(
    recognition_repo: &R,
    catalog_repo: &C,
    records: &mut [ParsedStrmRecord],
    reviews: &mut HashMap<i64, &'static str>,
    recognizer: &Recognizer,
    persist: bool,
) -> Result<()>
where
    R: RecognitionRepo + ?Sized,
    C: CatalogRepo + ?Sized,
{
    if !records.iter().any(|r| r.needs_dir_classify) {
        return Ok(());
    }
    records.sort_unstable_by(|a, b| {
        (
            !a.needs_dir_classify,
            &a.root_dir,
            &a.alist_path,
            a.path_hash,
        )
            .cmp(&(
                !b.needs_dir_classify,
                &b.root_dir,
                &b.alist_path,
                b.path_hash,
            ))
    });
    let count = records.partition_point(|r| r.needs_dir_classify);
    for files in records[..count].chunk_by_mut(|a, b| a.root_dir == b.root_dir) {
        let key_str = dir_shape_cache_key(&files[0].root_dir);
        let content_hash = dir_shape_fingerprint(files);
        let shape = match lookup_cached_shape(recognition_repo, &key_str, content_hash).await? {
            Some(cached) => Some(cached),
            None => {
                let inferred = infer_shape_from_catalog(catalog_repo, files, recognizer).await?;
                if let Some(ref shape) = inferred {
                    if persist {
                        persist_shape(recognition_repo, &key_str, content_hash, shape).await?;
                    }
                }
                inferred
            }
        };
        if let Some(shape) = shape {
            apply_dir_shape_to_records(files, &shape, reviews, recognizer.words());
        }
    }
    Ok(())
}

async fn lookup_cached_shape<R: RecognitionRepo + ?Sized>(
    repo: &R,
    lookup_key: &str,
    content_hash: i64,
) -> Result<Option<String>> {
    let key = RecognitionKey {
        cache_kind: DIR_SHAPE_CACHE_KIND.to_owned(),
        lookup_key: lookup_key.to_owned(),
        media_type: String::new(),
    };
    let Some(record) = repo.get_recognition(&key).await? else {
        return Ok(None);
    };
    let Some(payload) = record.payload else {
        return Ok(None);
    };
    let cached_hash = payload.get("content_hash").and_then(|v| v.as_i64());
    let shape = payload.get("shape").and_then(|v| v.as_str());
    match (cached_hash, shape) {
        (Some(h), Some(s @ ("tv_folder" | "movie_bucket" | "non_film"))) if h == content_hash => {
            Ok(Some(s.to_owned()))
        }
        _ => Ok(None),
    }
}

async fn persist_shape<R: RecognitionRepo + ?Sized>(
    repo: &R,
    lookup_key: &str,
    content_hash: i64,
    shape: &str,
) -> Result<()> {
    let record = RecognitionRecord {
        key: RecognitionKey {
            cache_kind: DIR_SHAPE_CACHE_KIND.to_owned(),
            lookup_key: lookup_key.to_owned(),
            media_type: String::new(),
        },
        work_id: None,
        tmdb_id: None,
        year: None,
        season_override: None,
        episode_offset: None,
        metadata_source: None,
        external_id: None,
        payload: Some(json!({
            "shape": shape,
            "content_hash": content_hash,
            "source": "catalog",
        })),
    };
    repo.save_recognition(&record).await
}

async fn infer_shape_from_catalog<C: CatalogRepo + ?Sized>(
    catalog_repo: &C,
    files: &[ParsedStrmRecord],
    recognizer: &Recognizer,
) -> Result<Option<String>> {
    let mut tv_identities = HashSet::new();
    let mut movie_identities = HashSet::new();
    let mut movie_names = HashSet::new();

    if let Some((norm, year)) = sample_query(&files[0].raw_folder_name, recognizer) {
        let hits = query_exact_catalog(catalog_repo, "tv", &norm, year).await?;
        for hit in hits {
            tv_identities.insert(catalog_identity(&hit));
        }
    }

    let sample_indices = [0, files.len() / 2, files.len() - 1];
    for idx in sample_indices {
        let Some((stem, _)) = path::video_stem_container(&files[idx].file_name) else {
            continue;
        };
        let Some((norm, year)) = sample_query(stem, recognizer) else {
            continue;
        };
        let hits = query_exact_catalog(catalog_repo, "movie", &norm, year).await?;
        for hit in hits {
            movie_identities.insert(catalog_identity(&hit));
            movie_names.insert(norm.clone());
        }
    }

    if movie_identities.len() >= 2 && movie_names.len() >= 2 {
        Ok(Some("movie_bucket".to_owned()))
    } else if tv_identities.len() == 1 && movie_identities.is_empty() {
        Ok(Some("tv_folder".to_owned()))
    } else {
        Ok(None)
    }
}

fn sample_query(raw: &str, recognizer: &Recognizer) -> Option<(String, Option<i32>)> {
    let cleaned = words::apply(recognizer.words(), raw, &mut Vec::new()).0;
    let (title, year) = scan_title_year(&cleaned);
    let norm = normalize_catalog_title(&title);
    (!norm.is_empty()).then_some((norm, year))
}

async fn query_exact_catalog<C: CatalogRepo + ?Sized>(
    catalog_repo: &C,
    media_type: &str,
    norm: &str,
    year: Option<i32>,
) -> Result<Vec<CatalogTitle>> {
    let candidates = catalog_repo
        .find_titles(media_type, norm, None, CATALOG_SAMPLE_PAGE)
        .await?;
    Ok(candidates
        .into_iter()
        .filter(|c| {
            c.norm_title == norm
                && match (year, c.year) {
                    (Some(a), Some(b)) => a.abs_diff(b) <= 1,
                    _ => true,
                }
        })
        .collect())
}

fn catalog_identity(hit: &CatalogTitle) -> String {
    if let Some(tid) = hit.tmdb_id {
        format!("t:{tid}")
    } else if let Some(ref iid) = hit.imdb_id {
        format!("i:{iid}")
    } else {
        format!("r:{}", hit.id)
    }
}
