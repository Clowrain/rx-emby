use chrono::Utc;
use rx_core::{
    models::{VaultInputKind, VaultMode, VaultStage, VaultTask, VaultTaskProgress},
    repo::{VaultRepo, VaultTransition},
    Error, Result,
};
use rx_provider_p115::{
    parse_share_link, OfflineTaskStatus, P115Error, P115ShareLink, ShareHealth,
};
use serde_json::json;

use super::{state, VaultWorker};

#[derive(Debug)]
pub(super) enum TaskError {
    Local(Error),
    Read(Error),
    Write(Error),
}

impl From<Error> for TaskError {
    fn from(error: Error) -> Self {
        Self::Local(error)
    }
}

type TaskResult = std::result::Result<VaultTransition, TaskError>;

impl VaultWorker {
    pub(super) async fn process_next_task(&self) -> Result<()> {
        let Some(task) = self.db.claim_vault_task(Utc::now().timestamp()).await? else {
            return Ok(());
        };
        let mut transition = match self.advance(&task).await {
            Ok(transition) => transition,
            Err(error) => {
                let Some(transition) = self.handle_task_error(&task, error).await? else {
                    return Ok(());
                };
                transition
            }
        };
        let now = Utc::now().timestamp();
        if let Some(deadline) = &mut transition.progress.observe_until {
            *deadline = (*deadline).max(now);
        }
        self.db
            .transition_vault_task(&task, &transition, now)
            .await?;
        if transition.stage == VaultStage::Ingested {
            self.sessions.broadcast(None, "LibraryChanged", json!({}));
        }
        Ok(())
    }

    async fn advance(&self, task: &VaultTask) -> TaskResult {
        match task.stage {
            VaultStage::Receiving => self.receive(task).await,
            VaultStage::OfflineDownloading => self.poll_download(task).await,
            VaultStage::Sharing => self.share(task).await,
            VaultStage::Observing => self.observe(task).await,
            stage => Err(Error::Conflict(format!("无法处理 115 阶段 {}", stage.as_str())).into()),
        }
    }

    async fn receive(&self, task: &VaultTask) -> TaskResult {
        if task.input.input_kind != VaultInputKind::Share {
            let hash = self
                .provider
                .add_offline_url(&task.input.input_raw)
                .await
                .map_err(TaskError::Write)?;
            return Ok(transition(
                VaultStage::OfflineDownloading,
                VaultTaskProgress {
                    remote_info_hash: Some(hash),
                    ..VaultTaskProgress::default()
                },
            ));
        }

        let share = parse_share_link(&task.input.input_raw)?;
        if task.input.mode == VaultMode::DirectShare {
            self.ingest_share(&share, false).await?;
            return Ok(transition(
                VaultStage::Ingested,
                VaultTaskProgress {
                    share_code: Some(share.share_code),
                    receive_code: Some(share.receive_code),
                    ..VaultTaskProgress::default()
                },
            ));
        }

        let folder_name = format!("rx-emby-{}-{}", task.id, task.attempt_count);
        let cid = self
            .provider
            .receive_share(&share, &folder_name)
            .await
            .map_err(TaskError::Write)?;
        Ok(transition(
            VaultStage::Sharing,
            VaultTaskProgress {
                remote_cid: Some(cid),
                ..VaultTaskProgress::default()
            },
        ))
    }

    async fn poll_download(&self, task: &VaultTask) -> TaskResult {
        let hash = required(&task.progress.remote_info_hash, "离线任务标识")?;
        let status = self
            .provider
            .poll_offline_task(hash)
            .await
            .map_err(TaskError::Read)?;
        Ok(match status {
            OfflineTaskStatus::Pending => {
                transition(VaultStage::OfflineDownloading, VaultTaskProgress::default())
            }
            OfflineTaskStatus::Completed { file_id } => transition(
                VaultStage::Sharing,
                VaultTaskProgress {
                    remote_cid: Some(file_id),
                    ..VaultTaskProgress::default()
                },
            ),
            OfflineTaskStatus::Failed(reason) => failure(
                VaultStage::Failed,
                format!("{}{reason}", state::OFFLINE_FAILED_PREFIX),
            ),
            OfflineTaskStatus::NotFound => {
                failure(VaultStage::ManualReview, "找不到 115 离线任务".into())
            }
        })
    }

    async fn share(&self, task: &VaultTask) -> TaskResult {
        let cid = self.source_id(task)?;
        let share = self
            .provider
            .create_permanent_share(std::slice::from_ref(cid))
            .await
            .map_err(TaskError::Write)?;
        Ok(transition(
            VaultStage::Observing,
            VaultTaskProgress {
                share_code: Some(share.share_code),
                receive_code: Some(share.receive_code),
                observe_until: Some(self.observation_deadline()),
                ..VaultTaskProgress::default()
            },
        ))
    }

    async fn observe(&self, task: &VaultTask) -> TaskResult {
        let share = P115ShareLink::new(
            required(&task.progress.share_code, "永久分享码")?,
            task.progress.receive_code.as_deref().unwrap_or_default(),
        )?;
        let health = self
            .provider
            .check_share_health(&share)
            .await
            .map_err(TaskError::Read)?;
        Ok(match health {
            ShareHealth::Healthy => {
                let cid = self.source_id(task)?;
                self.ingest_share(&share, true).await?;
                self.sessions.broadcast(None, "LibraryChanged", json!({}));
                self.provider
                    .delete_files(std::slice::from_ref(cid))
                    .await
                    .map_err(TaskError::Write)?;
                transition(VaultStage::Purged, VaultTaskProgress::default())
            }
            ShareHealth::PendingReview => transition(
                VaultStage::Observing,
                VaultTaskProgress {
                    observe_until: Some(
                        self.observation_deadline().max(Utc::now().timestamp() + 5),
                    ),
                    ..VaultTaskProgress::default()
                },
            ),
            ShareHealth::Violated(reason) => failure(VaultStage::ManualReview, reason),
            ShareHealth::NotFound => failure(VaultStage::ManualReview, "永久分享已失效".into()),
        })
    }

    fn source_id<'a>(&self, task: &'a VaultTask) -> Result<&'a String> {
        let cid = required(&task.progress.remote_cid, "源文件 ID")?;
        let config = self.provider.client().config();
        if [&config.inbox_cid, &config.temp_play_cid]
            .into_iter()
            .any(|reserved| cid.trim_start_matches('0') == reserved.trim_start_matches('0'))
        {
            return Err(Error::Conflict("115 返回的源文件 ID 指向服务目录".into()));
        }
        Ok(cid)
    }

    fn observation_deadline(&self) -> i64 {
        Utc::now().timestamp() + 60 * i64::from(self.provider.client().config().observe_minutes)
    }

    async fn handle_task_error(
        &self,
        task: &VaultTask,
        error: TaskError,
    ) -> Result<Option<VaultTransition>> {
        let (error, write) = match error {
            TaskError::Local(error) | TaskError::Read(error) => (error, false),
            TaskError::Write(error) => (error, true),
        };
        let upstream = P115Error::from_core(&error);
        if let Some(risk @ P115Error::Risk { .. }) = upstream {
            self.set_cooldown(risk.to_string()).await?;
            if !write {
                state::defer_claim(&self.db, task, &risk.to_string()).await?;
                return Ok(None);
            }
        }

        // 转存和建永久分享各自包含多次远端写入，后一次被拒时前一次可能已生效。
        let stage = if write && upstream.is_some() {
            VaultStage::Uncertain
        } else if matches!(error, Error::Conflict(_)) {
            VaultStage::ManualReview
        } else {
            VaultStage::Failed
        };
        let reason = upstream.map_or_else(|| error.to_string(), ToString::to_string);
        Ok(Some(failure(stage, reason)))
    }
}

fn required<'a>(value: &'a Option<String>, label: &str) -> Result<&'a String> {
    value
        .as_ref()
        .ok_or_else(|| Error::Conflict(format!("115 任务缺少{label}")))
}

fn failure(stage: VaultStage, reason: String) -> VaultTransition {
    transition(
        stage,
        VaultTaskProgress {
            last_error: Some(reason),
            ..VaultTaskProgress::default()
        },
    )
}

fn transition(stage: VaultStage, progress: VaultTaskProgress) -> VaultTransition {
    VaultTransition { stage, progress }
}
