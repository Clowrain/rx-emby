use async_trait::async_trait;

use crate::{
    models::{
        P115Cooldown, P115TempFile, VaultStage, VaultTask, VaultTaskEvent, VaultTaskInput,
        VaultTaskProgress,
    },
    Result,
};

use super::Page;

pub struct VaultTransition {
    pub stage: VaultStage,
    /// Remote identifiers and the observation deadline are merged when present.
    /// A missing last_error clears the previous error.
    pub progress: VaultTaskProgress,
}

#[async_trait]
pub trait VaultRepo: Send + Sync {
    /// Repeated input hashes return the original task.
    async fn create_vault_task(&self, input: &VaultTaskInput) -> Result<VaultTask> {
        self.create_vault_task_if_absent(input)
            .await
            .map(|(task, _)| task)
    }

    /// The flag is true only when this call inserts the task.
    async fn create_vault_task_if_absent(&self, input: &VaultTaskInput) -> Result<(VaultTask, bool)>;
    async fn list_vault_tasks(
        &self,
        stage: Option<VaultStage>,
        page: Page,
    ) -> Result<Vec<VaultTask>>;
    async fn count_vault_tasks(&self, stage: Option<VaultStage>) -> Result<i64>;
    async fn list_vault_task_events(&self, task_id: i64, page: Page)
        -> Result<Vec<VaultTaskEvent>>;

    /// The returned attempt_count identifies this claim. Remote writes may be
    /// ambiguous after a crash, so claims are never automatically replayed.
    async fn claim_vault_task(&self, now: i64) -> Result<Option<VaultTask>>;
    async fn transition_vault_task(
        &self,
        claim: &VaultTask,
        transition: &VaultTransition,
        now: i64,
    ) -> Result<VaultTask>;

    async fn record_p115_temp_file(
        &self,
        file_id: &str,
        source_path_hash: i64,
        expires_at: i64,
    ) -> Result<()>;
    async fn claim_p115_temp_file(
        &self,
        now: i64,
        claim_until: i64,
    ) -> Result<Option<P115TempFile>>;
    /// Complete only the claim returned by claim_p115_temp_file, after remote deletion.
    async fn mark_p115_temp_file_deleted(
        &self,
        claim: &P115TempFile,
        deleted_at: i64,
    ) -> Result<bool>;

    async fn p115_cooldown(&self) -> Result<Option<P115Cooldown>>;
    async fn set_p115_cooldown(&self, cooldown: &P115Cooldown) -> Result<()>;
}
