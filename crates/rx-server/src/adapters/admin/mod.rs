mod assets_io;
mod auth;
mod funnel;
mod ingest;
mod media;
mod p115;
mod recognizer;
mod staging;
mod system;
mod users;
mod virtual_libraries;

use super::Repositories;
use crate::{ingest::IngestService, sync_runner::SyncRunner};
use rx_admin_api::{AdminApiState, AdminError, AdminErrorKind, AdminResult};
use rx_core::config::BootstrapFileConfig;
use rx_emby_api::EmbyApiState;
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use std::{collections::VecDeque, sync::Arc};

struct AdminAdapter {
    repos: Arc<Repositories>,
    sync: Arc<SyncRunner>,
    emby: Arc<EmbyApiState>,
    config: Arc<BootstrapFileConfig>,
    started_at: chrono::DateTime<chrono::Utc>,
    resource_samples: Arc<tokio::sync::Mutex<VecDeque<system::Sample>>>,
    ingest: Arc<IngestService>,
}

pub(crate) fn state(
    repos: Arc<Repositories>,
    sync: Arc<SyncRunner>,
    emby: Arc<EmbyApiState>,
    config: BootstrapFileConfig,
    ingest: Arc<IngestService>,
) -> AdminApiState {
    let adapter = Arc::new(AdminAdapter {
        repos,
        sync,
        emby,
        config: Arc::new(config),
        started_at: chrono::Utc::now(),
        resource_samples: Arc::default(),
        ingest,
    });
    AdminApiState {
        auth: adapter.clone(),
        system: adapter.clone(),
        users: adapter.clone(),
        media: adapter.clone(),
        staging: adapter.clone(),
        virtual_libraries: adapter.clone(),
        funnel: adapter.clone(),
        recognizer: adapter.clone(),
        p115: adapter.clone(),
        ingest: adapter.clone(),
        assets: adapter,
    }
}

fn internal(error: impl std::fmt::Debug) -> AdminError {
    tracing::error!(?error, "管理接口操作失败");
    AdminError(AdminErrorKind::Internal, "管理接口操作失败".into())
}

async fn begin_write(state: &AdminAdapter) -> AdminResult<Transaction<'static, Sqlite>> {
    state
        .repos
        .db
        .write_pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(internal)
}

fn bad_request(message: impl Into<String>) -> AdminError {
    AdminError(AdminErrorKind::InvalidInput, message.into())
}

fn ok() -> Value {
    json!({"status": "ok"})
}

fn unavailable(message: &str) -> AdminError {
    AdminError(AdminErrorKind::Unavailable, message.into())
}

fn decode_json(text: &str) -> AdminResult<Value> {
    serde_json::from_str(text).map_err(internal)
}

fn decode_rows(rows: Vec<String>) -> AdminResult<Vec<Value>> {
    rows.iter().map(|row| decode_json(row)).collect()
}

async fn read_page(
    state: &AdminAdapter,
    mut sql: sqlx::QueryBuilder<'_, Sqlite>,
    limit: i64,
    offset: i64,
) -> AdminResult<(Vec<Value>, i64)> {
    sql.push(") SELECT item, total FROM page WHERE position = 1 OR (position > ")
        .push_bind(offset)
        .push(" AND position - ")
        .push_bind(offset)
        .push(" <= ")
        .push_bind(limit)
        .push(") ORDER BY position");
    let rows: Vec<(String, i64)> = sql
        .build_query_as()
        .fetch_all(state.repos.db.read_pool())
        .await
        .map_err(internal)?;
    let total = rows.first().map_or(0, |row| row.1);
    let items = rows
        .into_iter()
        .skip(usize::from(offset > 0))
        .map(|(row, _)| decode_json(&row))
        .collect::<AdminResult<_>>()?;
    Ok((items, total))
}

fn missing_record(message: &str) -> AdminError {
    AdminError(AdminErrorKind::Unprocessable, message.into())
}
