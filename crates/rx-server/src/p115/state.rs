use chrono::Utc;
use rx_core::{models::VaultTask, Error, Result};
use rx_db::SqliteDatabase;

use crate::adapters::storage;

pub(super) const OFFLINE_FAILED_PREFIX: &str = "115 离线下载失败：";

pub(crate) const CANCELLED: &str = "管理员取消";

pub(super) async fn recover_claims(db: &SqliteDatabase) -> Result<()> {
    let mut tx = db
        .write_pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage)?;
    let now = Utc::now().timestamp();
    let reason = "服务在任务执行期间退出，远端结果待确认";
    sqlx::query(
        "INSERT INTO vault_task_events (task_id, from_stage, to_stage, action, detail, created_at)
         SELECT id, stage, 'uncertain', 'interrupted', ?, ? FROM vault_tasks WHERE claimed = 1",
    )
    .bind(reason)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    sqlx::query(
        "UPDATE vault_tasks SET stage = 'uncertain', claimed = 0, last_error = ?, updated_at = ?
         WHERE claimed = 1",
    )
    .bind(reason)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    tx.commit().await.map_err(storage)
}

pub(super) async fn defer_claim(db: &SqliteDatabase, task: &VaultTask, reason: &str) -> Result<()> {
    let mut tx = db
        .write_pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage)?;
    let now = Utc::now().timestamp();
    let stage = task.stage.as_str();
    let next = if stage == "receiving" {
        "queued"
    } else {
        stage
    };
    let updated = sqlx::query(
        "UPDATE vault_tasks SET stage = ?, claimed = 0, last_error = ?, updated_at = ?
         WHERE id = ? AND stage = ? AND attempt_count = ? AND claimed = 1",
    )
    .bind(next)
    .bind(reason)
    .bind(now)
    .bind(task.id)
    .bind(stage)
    .bind(task.attempt_count)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    if updated.rows_affected() != 1 {
        return Err(Error::Conflict(format!(
            "115 任务 {} 的认领已失效",
            task.id
        )));
    }
    sqlx::query(
        "INSERT INTO vault_task_events (task_id, from_stage, to_stage, action, detail, created_at)
         VALUES (?, ?, ?, 'cooldown', ?, ?)",
    )
    .bind(task.id)
    .bind(stage)
    .bind(next)
    .bind(reason)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    tx.commit().await.map_err(storage)
}

pub(crate) async fn update_admin_task(
    db: &SqliteDatabase,
    id: i64,
    action: AdminAction,
) -> Result<()> {
    let mut tx = db
        .write_pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage)?;
    let (stage, claimed, last_error): (String, bool, Option<String>) =
        sqlx::query_as("SELECT stage, claimed, last_error FROM vault_tasks WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or_else(|| Error::NotFound(format!("115 任务 {id}")))?;
    if claimed || last_error.as_deref() == Some(CANCELLED) {
        return Err(Error::Conflict("任务正在执行或已取消".into()));
    }
    let (operation, reason) = action.validate(&stage)?;
    let restart_download = last_error.is_some_and(|error| error.starts_with(OFFLINE_FAILED_PREFIX));
    let now = Utc::now().timestamp();
    // 取消沿用数据库的终止阶段，API 通过取消记录显示 cancelled。
    let next: String = sqlx::query_scalar(
        "UPDATE vault_tasks SET stage = CASE
             WHEN ? = 'cancelled' THEN 'failed'
             WHEN share_code IS NOT NULL AND observe_until IS NOT NULL THEN 'observing'
             WHEN remote_cid IS NOT NULL THEN 'sharing'
             WHEN remote_info_hash IS NOT NULL AND NOT ? THEN 'offline_downloading'
             ELSE 'queued'
         END,
         remote_info_hash = CASE WHEN ? AND remote_cid IS NULL THEN NULL ELSE remote_info_hash END,
         updated_at = ?, last_error = ? WHERE id = ? RETURNING stage",
    )
    .bind(operation)
    .bind(restart_download)
    .bind(restart_download)
    .bind(now)
    .bind(reason)
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(storage)?;
    sqlx::query(
        "INSERT INTO vault_task_events (task_id, from_stage, to_stage, action, detail, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(stage)
    .bind(next)
    .bind(operation)
    .bind(reason)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    tx.commit().await.map_err(storage)
}

pub(crate) enum AdminAction {
    Retry { force: bool },
    Cancel,
}

impl AdminAction {
    fn validate(&self, stage: &str) -> Result<(&'static str, Option<&'static str>)> {
        match (self, stage) {
            (Self::Cancel, "queued") => Ok(("cancelled", Some(CANCELLED))),
            (Self::Retry { .. }, "failed" | "manual_review")
            | (Self::Retry { force: true }, "uncertain") => Ok(("retried", None)),
            (Self::Retry { force: false }, "uncertain") => {
                Err(Error::Conflict("结果待确认，重试需要 force: true".into()))
            }
            _ => Err(Error::Conflict("当前任务状态不支持此操作".into())),
        }
    }
}
