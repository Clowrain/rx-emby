use axum::{extract::State, Json};
use rx_core::{
    models::{VaultInputKind, VaultMode, VaultTaskInput},
    Error, Result,
};
use rx_provider_p115::{normalize_offline_url, parse_share_link, P115ShareLink};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use xxhash_rust::xxh3::xxh3_64;

use super::{internal, AdminResult, AdminState};

#[derive(Deserialize)]
pub(super) struct ImportRequest {
    urls: Vec<String>,
    mode: VaultMode,
    receive_code: Option<String>,
}

pub(super) async fn import(
    State(state): State<AdminState>,
    Json(body): Json<ImportRequest>,
) -> AdminResult<Json<Value>> {
    let mut inputs = Vec::new();
    let mut skipped = 0;
    for line in body
        .urls
        .iter()
        .flat_map(|url| url.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        match task_input(line, body.mode, body.receive_code.as_deref()) {
            Ok(input) => inputs.push(input),
            Err(_) => skipped += 1,
        }
    }
    let mut ids = Vec::new();
    if !inputs.is_empty() {
        let mut tx = state
            .repos
            .db
            .write_pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(internal)?;
        for input in inputs {
            match insert_task(&mut tx, &input).await.map_err(internal)? {
                Some(id) => ids.push(id),
                None => skipped += 1,
            }
        }
        tx.commit().await.map_err(internal)?;
    }
    Ok(Json(
        json!({"created": ids.len(), "skipped": skipped, "task_ids": ids}),
    ))
}

pub(in crate::admin) fn task_input(
    line: &str,
    mode: VaultMode,
    receive_code: Option<&str>,
) -> Result<VaultTaskInput> {
    let (input_kind, input_raw, identity) = if let Ok(mut share) = parse_share_link(line) {
        if let Some(code) = receive_code
            .map(str::trim)
            .filter(|code| share.receive_code.is_empty() && !code.is_empty())
        {
            share = P115ShareLink::new(&share.share_code, code)?;
        }
        let raw = format!(
            "https://115.com/s/{}?password={}",
            share.share_code, share.receive_code
        );
        (
            VaultInputKind::Share,
            raw,
            format!("{}:{}", share.share_code, share.receive_code),
        )
    } else {
        if mode == VaultMode::DirectShare {
            return Err(Error::InvalidInput("直接入库只支持 115 分享".into()));
        }
        let (kind, raw) = normalize_offline_url(line)?;
        let identity = offline_identity(kind, &raw)?;
        (kind, raw, identity)
    };
    let identity = format!("{}:{}:{identity}", mode.as_str(), input_kind.as_str());
    Ok(VaultTaskInput {
        input_hash: format!("{:016x}", xxh3_64(identity.as_bytes())),
        mode,
        input_kind,
        input_raw,
    })
}

fn offline_identity(kind: VaultInputKind, url: &str) -> Result<String> {
    match kind {
        VaultInputKind::Magnet => url.split_once('?').and_then(|(_, query)| {
            url::form_urlencoded::parse(query.as_bytes()).find_map(|(key, value)| {
                (key == "xt")
                    .then(|| value.strip_prefix("urn:btih:").map(str::to_owned))
                    .flatten()
            })
        }),
        VaultInputKind::Ed2k => url.split('|').nth(4).map(str::to_owned),
        VaultInputKind::Share => None,
    }
    .ok_or_else(|| Error::InvalidInput("离线链接缺少文件标识".into()))
}

pub(in crate::admin) async fn insert_task(
    conn: &mut SqliteConnection,
    input: &VaultTaskInput,
) -> sqlx::Result<Option<i64>> {
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO vault_tasks (input_hash, mode, input_kind, input_raw) VALUES (?, ?, ?, ?)
         ON CONFLICT (input_hash) DO NOTHING RETURNING id",
    )
    .bind(&input.input_hash)
    .bind(input.mode.as_str())
    .bind(input.input_kind.as_str())
    .bind(&input.input_raw)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = id {
        sqlx::query(
            "INSERT INTO vault_task_events (task_id, to_stage, action, created_at)
             SELECT id, stage, 'created', created_at FROM vault_tasks WHERE id = ?",
        )
        .bind(id)
        .execute(conn)
        .await?;
    }
    Ok(id)
}
