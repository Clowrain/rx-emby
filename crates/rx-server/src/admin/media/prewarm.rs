use super::super::{begin_write, internal, AdminResult, AdminState};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use futures_util::{stream, StreamExt, TryStreamExt};
use rx_provider_xiaoya::XiaoyaClient;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

pub(super) async fn directories(
    State(state): State<AdminState>,
    Path(work): Path<i64>,
) -> AdminResult<Json<Value>> {
    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT s.path FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id
         WHERE f.work_id = ? AND NOT f.is_ignored AND s.source_provider = 'xiaoya_strm'",
    )
    .bind(work)
    .fetch_all(state.repos.db.read_pool())
    .await
    .map_err(internal)?;
    let mut dirs = BTreeMap::<String, Vec<String>>::new();
    for path in paths {
        if let Some((dir, _)) = path.rsplit_once('/') {
            dirs.entry(dir.to_owned()).or_default().push(path);
        }
    }
    if dirs.is_empty() {
        return Ok(Json(
            json!({"status": "ok", "updated": 0, "message": "该作品没有小雅片源"}),
        ));
    }
    let client = XiaoyaClient::new(state.config.alist.clone()).map_err(internal)?;
    let client = &client;
    let directories: Vec<Vec<(String, i64)>> = stream::iter(
        dirs.into_iter()
            .map(|(dir, paths)| async move { fetch_sizes(client, &dir, paths).await }),
    )
    .buffer_unordered(4)
    .try_collect()
    .await?;
    let updated = save_sizes(&state, work, directories.into_iter().flatten()).await?;
    Ok(Json(
        json!({"status": "ok", "updated": updated, "message": format!("已回填 {updated} 个片源的文件体积")}),
    ))
}

async fn fetch_sizes(
    client: &XiaoyaClient,
    dir: &str,
    paths: Vec<String>,
) -> AdminResult<Vec<(String, i64)>> {
    let remote = client.build_full_path(dir);
    let listing = client.fs_list(&remote).await.map_err(|error| {
        tracing::warn!(%error, "小雅目录预热失败");
        (StatusCode::BAD_GATEWAY, "读取小雅目录失败".into())
    })?;
    let sizes: HashMap<_, _> = listing
        .into_iter()
        .filter(|item| !item.is_dir && item.size > 0)
        .map(|item| (item.name, item.size))
        .collect();
    Ok(paths
        .into_iter()
        .filter_map(|path| {
            let name = path.rsplit_once('/')?.1;
            let size = *sizes.get(name)?;
            Some((path, size))
        })
        .collect())
}

async fn save_sizes(
    state: &AdminState,
    work: i64,
    sizes: impl Iterator<Item = (String, i64)>,
) -> AdminResult<u64> {
    let mut tx = begin_write(state).await?;
    let mut updated = 0;
    for (path, bytes) in sizes {
        let changed = sqlx::query(
            "UPDATE sync_files SET file_size_bytes = ? WHERE source_provider = 'xiaoya_strm' AND path_hash = ?
             AND path = ? AND file_size_bytes IS NOT ? AND folder_id IN (SELECT id FROM sync_folders WHERE work_id = ? AND NOT is_ignored)",
        ).bind(bytes).bind(rx_recognizer::compute_path_hash(&path)).bind(path).bind(bytes).bind(work)
            .execute(&mut *tx).await.map_err(internal)?;
        updated += changed.rows_affected();
    }
    tx.commit().await.map_err(internal)?;
    Ok(updated)
}
