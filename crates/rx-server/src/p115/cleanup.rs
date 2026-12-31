use chrono::Utc;
use rx_core::{repo::VaultRepo, Result};
use rx_provider_p115::P115Error;

use crate::adapters::storage;

use super::VaultWorker;

impl VaultWorker {
    pub(super) async fn reclaim_temp_file(&self) -> Result<()> {
        let _guard = self.provider.lock_temp_files().await;
        let now = Utc::now().timestamp();
        let Some(file) = self.db.claim_p115_temp_file(now, now + 60).await? else {
            return Ok(());
        };
        self.delete_temp_files(std::slice::from_ref(&file.file_id))
            .await?;
        self.db
            .mark_p115_temp_file_deleted(&file, Utc::now().timestamp())
            .await?;
        Ok(())
    }

    pub(super) async fn reclaim_orphan_temp_files(&self) -> Result<()> {
        let _guard = self.provider.lock_temp_files().await;
        let now = Utc::now().timestamp();
        if self
            .db
            .p115_cooldown()
            .await?
            .is_some_and(|cooldown| cooldown.until > now)
        {
            return Ok(());
        }
        let mut orphans = Vec::new();
        for id in self.provider.expired_temp_file_ids(now).await? {
            let registered: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM p115_temp_files WHERE file_id = ?)",
            )
            .bind(&id)
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;
            if !registered {
                orphans.push(id);
            }
        }
        for ids in orphans.chunks(100) {
            self.delete_temp_files(ids).await?;
        }
        Ok(())
    }

    async fn delete_temp_files(&self, ids: &[String]) -> Result<()> {
        let result = self.provider.delete_files(ids).await;
        if let Err(error) = &result {
            if let Some(risk @ P115Error::Risk { .. }) = P115Error::from_core(error) {
                self.set_cooldown(risk.to_string()).await?;
            }
        }
        result
    }
}
