use async_trait::async_trait;
use rx_core::{
    models::{P115Cooldown, P115TempFile, VaultStage, VaultTask, VaultTaskEvent, VaultTaskInput},
    repo::{Page, VaultRepo, VaultTransition},
    Error, Result,
};
use sqlx::{SqliteConnection, Transaction};

use crate::{repository_error, SqliteDatabase};

mod rows;

use rows::{decode_event, decode_task, decode_temp_file};

const COOLDOWN_UNTIL_KEY: &str = "p115_cooldown_until";
const COOLDOWN_REASON_KEY: &str = "p115_cooldown_reason";

#[async_trait]
impl VaultRepo for SqliteDatabase {
    async fn create_vault_task_if_absent(&self, input: &VaultTaskInput) -> Result<(VaultTask, bool)> {
        let mut transaction = self.begin_vault_write().await?;
        let task = match insert_task(&mut transaction, input).await? {
            Some(task) => {
                append_event(&mut transaction, &task, None, "created").await?;
                (task, true)
            }
            None => sqlx::query("SELECT * FROM vault_tasks WHERE input_hash = ?")
                .bind(&input.input_hash)
                .try_map(decode_task)
                .fetch_one(&mut *transaction)
                .await
                .map(|task| (task, false))
                .map_err(repository_error)?,
        };
        transaction.commit().await.map_err(repository_error)?;
        Ok(task)
    }

    async fn list_vault_tasks(
        &self,
        stage: Option<VaultStage>,
        page: Page,
    ) -> Result<Vec<VaultTask>> {
        let mut query = sqlx::QueryBuilder::new("SELECT * FROM vault_tasks");
        if let Some(stage) = stage {
            query.push(" WHERE stage = ").push_bind(stage.as_str());
        }
        query
            .push(" ORDER BY id DESC LIMIT ")
            .push_bind(page.limit)
            .push(" OFFSET ")
            .push_bind(page.offset)
            .build()
            .try_map(decode_task)
            .fetch_all(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn count_vault_tasks(&self, stage: Option<VaultStage>) -> Result<i64> {
        let mut query = sqlx::QueryBuilder::new("SELECT COUNT(*) FROM vault_tasks");
        if let Some(stage) = stage {
            query.push(" WHERE stage = ").push_bind(stage.as_str());
        }
        query
            .build_query_scalar()
            .fetch_one(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn list_vault_task_events(
        &self,
        task_id: i64,
        page: Page,
    ) -> Result<Vec<VaultTaskEvent>> {
        sqlx::query(
            "SELECT * FROM vault_task_events WHERE task_id = ? ORDER BY id LIMIT ? OFFSET ?",
        )
        .bind(task_id)
        .bind(page.limit)
        .bind(page.offset)
        .try_map(decode_event)
        .fetch_all(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn claim_vault_task(&self, now: i64) -> Result<Option<VaultTask>> {
        let mut transaction = self.begin_vault_write().await?;
        if cooldown_active(&mut transaction, now).await? {
            return Ok(None);
        }
        let claimed = claim_task(&mut transaction, now).await?;
        if let Some(task) = &claimed {
            let previous = match task.stage {
                VaultStage::Receiving => VaultStage::Queued,
                stage => stage,
            };
            append_event(&mut transaction, task, Some(previous), "claimed").await?;
        }
        transaction.commit().await.map_err(repository_error)?;
        Ok(claimed)
    }

    async fn transition_vault_task(
        &self,
        claim: &VaultTask,
        transition: &VaultTransition,
        now: i64,
    ) -> Result<VaultTask> {
        let mut transaction = self.begin_vault_write().await?;
        let current = read_claim(&mut transaction, claim).await?;
        validate_transition(&current, transition, now)?;
        let task = update_task(&mut transaction, &current, transition, now).await?;
        append_event(&mut transaction, &task, Some(current.stage), "transitioned").await?;
        transaction.commit().await.map_err(repository_error)?;
        Ok(task)
    }

    async fn record_p115_temp_file(
        &self,
        file_id: &str,
        source_path_hash: i64,
        expires_at: i64,
    ) -> Result<()> {
        let updated = sqlx::query(
            "INSERT INTO p115_temp_files (file_id, source_path_hash, expires_at)
             VALUES (?, ?, ?) ON CONFLICT (file_id) DO UPDATE SET
                 expires_at = MAX(p115_temp_files.expires_at, excluded.expires_at)
             WHERE p115_temp_files.deleted_at IS NULL
               AND (p115_temp_files.claim_until IS NULL OR p115_temp_files.claim_until <= unixepoch())",
        )
        .bind(file_id)
        .bind(source_path_hash)
        .bind(expires_at)
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        if updated.rows_affected() == 0 {
            return Err(Error::Conflict(format!("115 临时文件 {file_id} 已回收或正在回收")));
        }
        Ok(())
    }

    async fn claim_p115_temp_file(
        &self,
        now: i64,
        claim_until: i64,
    ) -> Result<Option<P115TempFile>> {
        if claim_until <= now {
            return Err(Error::InvalidInput(
                "115 临时文件认领期限必须晚于当前时间".into(),
            ));
        }
        let mut transaction = self.begin_vault_write().await?;
        if cooldown_active(&mut transaction, now).await? {
            return Ok(None);
        }
        let file = claim_temp_file(&mut transaction, now, claim_until).await?;
        transaction.commit().await.map_err(repository_error)?;
        Ok(file)
    }

    async fn mark_p115_temp_file_deleted(
        &self,
        claim: &P115TempFile,
        deleted_at: i64,
    ) -> Result<bool> {
        let updated = sqlx::query(
            "UPDATE p115_temp_files SET deleted_at = ?, claim_until = NULL
             WHERE file_id = ? AND deleted_at IS NULL AND claim_until = ?",
        )
        .bind(deleted_at)
        .bind(&claim.file_id)
        .bind(claim.claim_until)
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        Ok(updated.rows_affected() == 1)
    }

    async fn p115_cooldown(&self) -> Result<Option<P115Cooldown>> {
        let mut connection = self.read_pool().acquire().await.map_err(repository_error)?;
        read_cooldown(&mut connection).await
    }

    async fn set_p115_cooldown(&self, cooldown: &P115Cooldown) -> Result<()> {
        sqlx::query(
            "INSERT INTO system_configs (config_key, config_value) VALUES (?, ?), (?, ?)
             ON CONFLICT (config_key) DO UPDATE SET
                 config_value = excluded.config_value, updated_at = excluded.updated_at",
        )
        .bind(COOLDOWN_UNTIL_KEY)
        .bind(cooldown.until.to_string())
        .bind(COOLDOWN_REASON_KEY)
        .bind(&cooldown.reason)
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        Ok(())
    }
}

impl SqliteDatabase {
    async fn begin_vault_write(&self) -> Result<Transaction<'static, sqlx::Sqlite>> {
        self.write_pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(repository_error)
    }
}

async fn insert_task(
    conn: &mut SqliteConnection,
    input: &VaultTaskInput,
) -> Result<Option<VaultTask>> {
    sqlx::query(
        "INSERT INTO vault_tasks (input_hash, mode, input_kind, input_raw) VALUES (?, ?, ?, ?)
         ON CONFLICT (input_hash) DO NOTHING RETURNING *",
    )
    .bind(&input.input_hash)
    .bind(input.mode.as_str())
    .bind(input.input_kind.as_str())
    .bind(&input.input_raw)
    .try_map(decode_task)
    .fetch_optional(conn)
    .await
    .map_err(repository_error)
}

async fn claim_task(conn: &mut SqliteConnection, now: i64) -> Result<Option<VaultTask>> {
    sqlx::query(
        "UPDATE vault_tasks
         SET claimed = 1, attempt_count = attempt_count + 1, updated_at = ?,
             stage = CASE stage WHEN 'queued' THEN 'receiving' ELSE stage END
         WHERE id = (
             SELECT id FROM vault_tasks
             WHERE claimed = 0 AND stage IN ('queued', 'offline_downloading', 'sharing', 'observing')
               AND (stage <> 'observing' OR observe_until <= ?)
             ORDER BY updated_at, id LIMIT 1
         ) RETURNING *",
    )
    .bind(now)
    .bind(now)
    .try_map(decode_task)
    .fetch_optional(conn)
    .await
    .map_err(repository_error)
}

async fn read_claim(conn: &mut SqliteConnection, claim: &VaultTask) -> Result<VaultTask> {
    sqlx::query("SELECT * FROM vault_tasks WHERE id = ? AND stage = ? AND attempt_count = ? AND claimed = 1")
        .bind(claim.id)
        .bind(claim.stage.as_str())
        .bind(claim.attempt_count)
        .try_map(decode_task)
        .fetch_optional(conn)
        .await
        .map_err(repository_error)?
        .ok_or_else(|| Error::Conflict(format!("Vault 任务 {} 的认领已失效", claim.id)))
}

fn validate_transition(current: &VaultTask, transition: &VaultTransition, now: i64) -> Result<()> {
    let next = transition.stage;
    if !current.can_transition_to(next) {
        return Err(Error::Conflict(format!(
            "Vault 任务 {} 无法从 {:?} 转为 {next:?}",
            current.id, current.stage
        )));
    }
    if next == VaultStage::Purged
        && current
            .progress
            .observe_until
            .is_none_or(|until| until > now)
    {
        return Err(Error::Conflict(format!(
            "Vault 任务 {} 的观察期未结束",
            current.id
        )));
    }
    if next == VaultStage::Observing
        && transition
            .progress
            .observe_until
            .is_none_or(|until| until < now)
    {
        return Err(Error::InvalidInput(
            "Vault 观察截止时间不得早于当前时间".into(),
        ));
    }
    Ok(())
}

async fn update_task(
    conn: &mut SqliteConnection,
    current: &VaultTask,
    transition: &VaultTransition,
    now: i64,
) -> Result<VaultTask> {
    let progress = &transition.progress;
    sqlx::query(
        "UPDATE vault_tasks SET stage = ?, claimed = 0, updated_at = ?,
             remote_cid = COALESCE(?, remote_cid), remote_info_hash = COALESCE(?, remote_info_hash),
             share_code = COALESCE(?, share_code), receive_code = COALESCE(?, receive_code),
             observe_until = COALESCE(?, observe_until), last_error = ?
         WHERE id = ? RETURNING *",
    )
    .bind(transition.stage.as_str())
    .bind(now)
    .bind(progress.remote_cid.as_deref())
    .bind(progress.remote_info_hash.as_deref())
    .bind(progress.share_code.as_deref())
    .bind(progress.receive_code.as_deref())
    .bind(progress.observe_until)
    .bind(progress.last_error.as_deref())
    .bind(current.id)
    .try_map(decode_task)
    .fetch_one(conn)
    .await
    .map_err(repository_error)
}

async fn append_event(
    conn: &mut SqliteConnection,
    task: &VaultTask,
    previous: Option<VaultStage>,
    action: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO vault_task_events (task_id, from_stage, to_stage, action, detail, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(task.id)
    .bind(previous.map(VaultStage::as_str))
    .bind(task.stage.as_str())
    .bind(action)
    .bind(task.progress.last_error.as_deref())
    .bind(task.updated_at)
    .execute(conn)
    .await
    .map_err(repository_error)?;
    Ok(())
}

async fn claim_temp_file(
    conn: &mut SqliteConnection,
    now: i64,
    claim_until: i64,
) -> Result<Option<P115TempFile>> {
    sqlx::query(
        "UPDATE p115_temp_files SET claim_until = ?
         WHERE file_id = (
             SELECT file_id FROM p115_temp_files
             WHERE deleted_at IS NULL AND expires_at <= ?
               AND (claim_until IS NULL OR claim_until <= ?)
             ORDER BY expires_at, file_id LIMIT 1
         ) RETURNING *",
    )
    .bind(claim_until)
    .bind(now)
    .bind(now)
    .try_map(decode_temp_file)
    .fetch_optional(conn)
    .await
    .map_err(repository_error)
}

async fn cooldown_active(conn: &mut SqliteConnection, now: i64) -> Result<bool> {
    Ok(read_cooldown(conn)
        .await?
        .is_some_and(|cooldown| cooldown.until > now))
}

async fn read_cooldown(conn: &mut SqliteConnection) -> Result<Option<P115Cooldown>> {
    let (until, reason): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT (SELECT config_value FROM system_configs WHERE config_key = ?),
                (SELECT config_value FROM system_configs WHERE config_key = ?)",
    )
    .bind(COOLDOWN_UNTIL_KEY)
    .bind(COOLDOWN_REASON_KEY)
    .fetch_one(conn)
    .await
    .map_err(repository_error)?;
    until
        .map(|stored| {
            Ok(P115Cooldown {
                until: stored.parse().map_err(repository_error)?,
                reason: reason.unwrap_or_default(),
            })
        })
        .transpose()
}
