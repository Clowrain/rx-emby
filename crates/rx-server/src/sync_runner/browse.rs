use crate::adapters::storage;
use rx_core::{models::ProviderKind, Result};
use rx_db::{provider_name, SqliteDatabase};
use sqlx::{types::Json, SqliteConnection};
use xxhash_rust::xxh3::xxh3_64;

pub(super) async fn refresh(db: &SqliteDatabase, stage: &mut SqliteConnection) -> Result<()> {
    let mut tx = db.write_pool().begin_with("BEGIN IMMEDIATE").await.map_err(storage)?;
    let provider = provider_name(ProviderKind::XiaoyaStrm);
    refresh_updated_paths(&mut tx, stage, provider).await?;
    refresh_missing_paths(&mut tx, provider).await?;
    sqlx::query(
        "DELETE FROM browse_nodes WHERE folder_id IN (
           SELECT f.id FROM sync_folders f WHERE f.source_provider = ? AND
           (f.is_ignored OR NOT EXISTS (SELECT 1 FROM sync_files s WHERE s.folder_id = f.id)))",
    )
    .bind(provider)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    sqlx::query(
        "UPDATE browse_nodes AS b SET file_count = (SELECT COUNT(*) FROM sync_files s WHERE s.folder_id = b.folder_id)
         WHERE b.folder_id IN (SELECT f.id FROM sync_folders f WHERE f.source_provider = ?)",
    ).bind(provider).execute(&mut *tx).await.map_err(storage)?;
    sqlx::query(
        "WITH RECURSIVE live(id) AS (
           SELECT node_id FROM browse_nodes WHERE node_kind = 1
           UNION SELECT b.parent_id FROM browse_nodes b JOIN live ON live.id = b.node_id WHERE b.parent_id <> 0
         ) DELETE FROM browse_nodes WHERE node_kind = 0 AND node_id NOT IN (SELECT id FROM live)",
    ).execute(&mut *tx).await.map_err(storage)?;
    tx.commit().await.map_err(storage)
}

async fn refresh_updated_paths(
    conn: &mut SqliteConnection,
    stage: &mut SqliteConnection,
    provider: &str,
) -> Result<()> {
    let mut last = None::<i64>;
    loop {
        let updated: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM updated_folders WHERE (? IS NULL OR id > ?) ORDER BY id LIMIT 256",
        ).bind(last).bind(last).fetch_all(&mut *stage).await.map_err(storage)?;
        let Some(id) = updated.last().copied() else {
            return Ok(());
        };
        let folders: Vec<(i64, String, Option<i64>, i64)> = sqlx::query_as(
            "SELECT f.id, f.root_dir, f.work_id, COUNT(s.id) FROM sync_folders f
             JOIN sync_files s ON s.folder_id = f.id
             WHERE f.source_provider = ? AND NOT f.is_ignored
               AND f.id IN (SELECT value FROM json_each(?))
             GROUP BY f.id",
        ).bind(provider).bind(Json(updated)).fetch_all(&mut *conn).await.map_err(storage)?;
        for (id, root, work_id, count) in folders {
            upsert_path(conn, id, &root, work_id, count).await.map_err(storage)?;
        }
        last = Some(id);
    }
}

async fn refresh_missing_paths(conn: &mut SqliteConnection, provider: &str) -> Result<()> {
    let mut last = None::<i64>;
    loop {
        let folders: Vec<(i64, String, Option<i64>, i64)> = sqlx::query_as(
            "SELECT f.id, f.root_dir, f.work_id, COUNT(s.id) FROM sync_folders f
             JOIN sync_files s ON s.folder_id = f.id
             WHERE f.source_provider = ? AND NOT f.is_ignored AND (? IS NULL OR f.id > ?)
               AND NOT EXISTS (SELECT 1 FROM browse_nodes b WHERE b.folder_id = f.id)
             GROUP BY f.id ORDER BY f.id LIMIT 256",
        ).bind(provider).bind(last).bind(last).fetch_all(&mut *conn).await.map_err(storage)?;
        let Some((id, _, _, _)) = folders.last() else {
            return Ok(());
        };
        last = Some(*id);
        for (id, root, work_id, count) in folders {
            upsert_path(conn, id, &root, work_id, count).await.map_err(storage)?;
        }
    }
}

pub(crate) async fn upsert_path(
    conn: &mut SqliteConnection,
    folder_id: i64,
    root: &str,
    work_id: Option<i64>,
    count: i64,
) -> sqlx::Result<()> {
    let root = root.trim().trim_matches('/');
    let (dirs, name) = root
        .split_once("::")
        .or_else(|| root.rsplit_once('/'))
        .unwrap_or(("", root));
    if name.is_empty() {
        return Ok(());
    }
    let mut parent = 0;
    let mut path = String::new();
    for name in dirs.split('/').filter(|part| !part.is_empty()) {
        path.push_str(name);
        let id = node_id("d", &path);
        path.push('/');
        sqlx::query(
            "INSERT INTO browse_nodes (node_id, parent_id, node_kind, name, full_path) VALUES (?, ?, 0, ?, ?)
             ON CONFLICT (node_id) DO NOTHING",
        ).bind(id).bind(parent).bind(name).bind(&path).execute(&mut *conn).await?;
        parent = id;
    }
    sqlx::query(
        "INSERT INTO browse_nodes (node_id, parent_id, node_kind, name, full_path, folder_id, work_id, file_count)
         VALUES (?, ?, 1, ?, ?, ?, ?, ?)
         ON CONFLICT (node_id) DO UPDATE SET file_count = excluded.file_count, work_id = excluded.work_id
         WHERE browse_nodes.folder_id = excluded.folder_id",
    ).bind(node_id("f", root)).bind(parent).bind(name).bind(root).bind(folder_id).bind(work_id).bind(count)
        .execute(conn).await?;
    Ok(())
}

fn node_id(prefix: &str, key: &str) -> i64 {
    match xxh3_64(format!("{prefix}:{key}").as_bytes()) as i64 {
        0 => 1,
        id => id,
    }
}
