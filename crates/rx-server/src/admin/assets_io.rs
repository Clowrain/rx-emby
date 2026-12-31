use super::{bad_request, begin_write, internal, AdminResult, AdminState};
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::{stream, TryStreamExt};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::{types::Json as DbJson, SqliteConnection};
use std::{collections::BTreeMap, io};
use tokio::sync::mpsc;

const FORMAT: u32 = 3;
const MAX_UPLOAD: usize = 32 * 1024 * 1024;
const TABLES: &[&str] = &[
    "media_works",
    "media_work_details",
    "work_seasons",
    "work_episodes",
    "users",
    "virtual_libraries",
    "user_hidden_views",
    "play_histories",
    "user_favorites",
    "collections",
    "collection_items",
    "playlists",
    "playlist_items",
    "user_display_preferences",
    "recognition_cache",
];

pub(super) fn router() -> Router<AdminState> {
    Router::new()
        .route("/assets/export", get(export))
        .route("/assets/import/preview", post(preview))
        .route("/assets/import/apply", post(apply))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD))
}

#[derive(sqlx::FromRow)]
struct Column {
    name: String,
    pk: i64,
}

async fn columns(conn: &mut SqliteConnection, table: &str) -> sqlx::Result<Vec<Column>> {
    sqlx::query_as("SELECT name, pk FROM pragma_table_info(?) ORDER BY cid")
        .bind(table)
        .fetch_all(conn)
        .await
}

async fn export(State(state): State<AdminState>) -> AdminResult<Response> {
    let tx = state.repos.db.read_pool().begin().await.map_err(internal)?;
    let (sender, receiver) = mpsc::channel(16);
    tokio::spawn(async move {
        let mut tx = tx;
        if let Err(error) = stream_export(&mut tx, &sender).await {
            tracing::warn!(%error, "资产导出中断");
            let _ = sender.send(Err(io::Error::other("资产导出中断"))).await;
        }
    });
    let body = Body::from_stream(stream::unfold(receiver, |mut receiver| async {
        receiver.recv().await.map(|item| (item, receiver))
    }));
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=rx-emby-assets.json",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response())
}

async fn stream_export(
    conn: &mut SqliteConnection,
    sender: &mpsc::Sender<Result<String, io::Error>>,
) -> anyhow::Result<()> {
    sender
        .send(Ok(format!("{{\"format_version\":{FORMAT}")))
        .await?;
    for table in TABLES {
        let fields = columns(conn, table).await?;
        let expression = fields
            .iter()
            .map(|column| format!("'{}', \"{}\"", column.name, column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("SELECT json_object({expression}) FROM {table} ORDER BY rowid");
        sender.send(Ok(format!(",\"{table}\":["))).await?;
        let mut rows = sqlx::query_scalar::<_, String>(&sql).fetch(&mut *conn);
        let mut first = true;
        while let Some(row) = rows.try_next().await? {
            let row = if first { row } else { format!(",{row}") };
            first = false;
            sender.send(Ok(row)).await?;
        }
        sender.send(Ok("]".to_owned())).await?;
    }
    sender.send(Ok("}".to_owned())).await?;
    Ok(())
}

#[derive(Deserialize)]
struct Bundle {
    format_version: u32,
    #[serde(flatten)]
    tables: BTreeMap<String, Vec<Map<String, Value>>>,
}

async fn parse(bytes: Bytes) -> AdminResult<Bundle> {
    let bundle: Bundle = tokio::task::spawn_blocking(move || serde_json::from_slice(&bytes))
        .await
        .map_err(internal)?
        .map_err(|error| bad_request(format!("资产包 JSON 无效：{error}")))?;
    if bundle.format_version != FORMAT
        || bundle
            .tables
            .keys()
            .any(|table| !TABLES.contains(&table.as_str()))
    {
        return Err(bad_request("请使用 SQLite 版后台导出的资产包"));
    }
    Ok(bundle)
}

async fn preview(State(state): State<AdminState>, bytes: Bytes) -> AdminResult<Json<Value>> {
    let bundle = parse(bytes).await?;
    let incoming: BTreeMap<_, _> = bundle
        .tables
        .iter()
        .map(|(name, rows)| (name, rows.len()))
        .collect();
    let works = bundle
        .tables
        .get("media_works")
        .map_or(&[][..], Vec::as_slice);
    let ids: Vec<_> = works
        .iter()
        .filter_map(|row| row.get("id").and_then(Value::as_i64))
        .collect();
    let existing: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media_works WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(DbJson(ids))
    .fetch_one(state.repos.db.read_pool())
    .await
    .map_err(internal)?;
    Ok(Json(
        json!({"status": "ok", "preview": {"incoming": incoming,
        "works_to_create": works.len().saturating_sub(existing as usize), "works_to_update": existing}}),
    ))
}

#[derive(Deserialize)]
struct ApplyQuery {
    #[serde(default)]
    reset_sync_tables: bool,
}

async fn apply(
    State(state): State<AdminState>,
    Query(query): Query<ApplyQuery>,
    bytes: Bytes,
) -> AdminResult<Json<Value>> {
    let mut bundle = parse(bytes).await?;
    let mut tx = begin_write(&state).await?;
    let mut imported = BTreeMap::new();
    let revoked = revoke_imported_users(&mut tx, bundle.tables.get("users")).await?;
    for table in TABLES {
        if let Some(rows) = bundle.tables.remove(*table) {
            imported.insert(*table, import_rows(&mut tx, table, rows).await?);
        }
    }
    let admin: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM users WHERE is_admin AND password_hash <> '')",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    if !admin {
        return Err(bad_request("导入后必须保留至少一个已设置密码的管理员"));
    }
    if query.reset_sync_tables {
        reset_sync_tables(&mut tx).await?;
    }
    sqlx::query(
        "UPDATE media_works AS w SET active_folder_count = (SELECT count(*) FROM sync_folders f WHERE f.work_id = w.id AND NOT f.is_ignored),
         active_file_count = (SELECT count(*) FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id
                              WHERE f.work_id = w.id AND NOT f.is_ignored)",
    ).execute(&mut *tx).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    state.emby.disconnect_tokens(&revoked).await;
    state
        .emby
        .session_hub
        .broadcast(None, "LibraryChanged", json!({}));
    Ok(Json(
        json!({"status": "ok", "report": {"imported": imported,
        "sync_tables_reset": query.reset_sync_tables, "skipped_stale_collection_items": 0}}),
    ))
}

async fn revoke_imported_users(
    conn: &mut SqliteConnection,
    users: Option<&Vec<Map<String, Value>>>,
) -> AdminResult<Vec<String>> {
    let ids: Vec<_> = users
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("id").and_then(Value::as_str))
        .collect();
    sqlx::query_scalar("DELETE FROM access_tokens WHERE user_id IN (SELECT value FROM json_each(?)) RETURNING token")
        .bind(DbJson(ids)).fetch_all(conn).await.map_err(internal)
}

async fn reset_sync_tables(conn: &mut SqliteConnection) -> AdminResult<()> {
    let running: bool = sqlx::query_scalar(
        "SELECT coalesce((SELECT status = 'running' FROM sync_logs ORDER BY id DESC LIMIT 1), 0)",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(internal)?;
    if running {
        return Err((StatusCode::CONFLICT, "同步正在运行，无法重置同步表".into()));
    }
    sqlx::query("DELETE FROM browse_nodes")
        .execute(&mut *conn)
        .await
        .map_err(internal)?;
    sqlx::query("DELETE FROM sync_folders")
        .execute(conn)
        .await
        .map_err(internal)?;
    Ok(())
}

async fn import_rows(
    conn: &mut SqliteConnection,
    table: &str,
    rows: Vec<Map<String, Value>>,
) -> AdminResult<u64> {
    let columns = columns(conn, table).await.map_err(internal)?;
    let mut imported = 0;
    for row in rows {
        let names: Vec<_> = columns
            .iter()
            .filter(|column| row.contains_key(&column.name))
            .collect();
        if names.len() != row.len()
            || columns
                .iter()
                .any(|column| column.pk > 0 && row.get(&column.name).is_none_or(Value::is_null))
        {
            return Err(bad_request(format!("{table} 包含未知列或缺少主键")));
        }
        let fields = names
            .iter()
            .map(|column| format!("\"{}\"", column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let values = names
            .iter()
            .map(|column| format!("json_extract(?1, '$.{}')", column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let key = columns
            .iter()
            .filter(|column| column.pk > 0)
            .map(|column| format!("\"{}\"", column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let updates = names
            .iter()
            .filter(|column| column.pk == 0)
            .map(|column| format!("\"{0}\" = excluded.\"{0}\"", column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let action = if updates.is_empty() {
            "NOTHING".into()
        } else {
            format!("UPDATE SET {updates}")
        };
        let sql = format!(
            "INSERT INTO {table} ({fields}) VALUES ({values}) ON CONFLICT ({key}) DO {action}"
        );
        let written = sqlx::query(&sql)
            .bind(DbJson(row))
            .execute(&mut *conn)
            .await
            .map_err(|error| bad_request(format!("{table} 导入失败：{error}")))?;
        imported += written.rows_affected();
    }
    Ok(imported)
}
