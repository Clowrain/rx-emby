use async_trait::async_trait;
use rx_admin_api::ports::p115::{AdminP115Port, ImportRequest, RetryRequest, TaskQuery};
use rx_admin_api::{AdminError, AdminErrorKind};
pub(super) mod import;

use chrono::{DateTime, Utc};
use rx_core::{
    models::VaultStage,
    repo::{Page, VaultRepo},
    Error,
};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Sqlite};

use super::{internal, AdminAdapter, AdminResult};
use crate::p115::{
    configured,
    state::{update_admin_task, AdminAction, CANCELLED},
};

#[async_trait]
impl AdminP115Port for AdminAdapter {
    async fn status(&self) -> AdminResult<Value> {
        let db = &self.repos.db;
        let counts = format!(
        "SELECT COUNT(*) FILTER (WHERE stage IN ('queued', 'receiving', 'offline_downloading', 'sharing')),
                COUNT(*) FILTER (WHERE stage = 'observing'),
                COUNT(*) FILTER (WHERE {MANUAL_REVIEW}),
                (SELECT COUNT(*) FROM p115_temp_files WHERE deleted_at IS NULL)
         FROM vault_tasks",
    );
        let (pending, observing, manual, temp): (i64, i64, i64, i64) = sqlx::query_as(&counts)
            .fetch_one(db.read_pool())
            .await
            .map_err(internal)?;
        let cooldown = db
            .p115_cooldown()
            .await
            .map_err(internal)?
            .filter(|cooldown| cooldown.until > Utc::now().timestamp());
        let until = cooldown
            .as_ref()
            .and_then(|cooldown| DateTime::from_timestamp(cooldown.until, 0));
        Ok(json!({
            "configured": configured(&self.config.p115),
            "has_browse_account": !self.config.p115.browse_cookie.trim().is_empty(),
            "cooldown_until": until,
            "cooldown_reason": cooldown.map(|cooldown| cooldown.reason),
            "pending_count": pending,
            "observing_count": observing,
            "manual_review_count": manual,
            "temp_files_count": temp
        }))
    }

    async fn tasks(&self, query: TaskQuery) -> AdminResult<Value> {
        let filter =
            TaskFilter::parse(query.stage.as_deref().unwrap_or_default()).map_err(api_error)?;
        let mut tx = self.repos.db.read_pool().begin().await.map_err(internal)?;
        let mut count = QueryBuilder::new("SELECT COUNT(*) FROM vault_tasks");
        filter.apply(&mut count);
        let total: i64 = count
            .build_query_scalar()
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;

        let mut rows = QueryBuilder::new(
        "SELECT id, mode, input_kind, input_raw, share_code, receive_code, observe_until, last_error,
                attempt_count, created_at, updated_at, CASE WHEN ",
    );
        rows.push(CANCELLED_SQL)
            .push_bind(CANCELLED)
            .push(" THEN 'cancelled' ELSE stage END AS stage FROM vault_tasks");
        filter.apply(&mut rows);
        rows.push(" ORDER BY id DESC LIMIT ")
            .push_bind(query.limit.unwrap_or(50).clamp(1, 200))
            .push(" OFFSET ")
            .push_bind(query.offset.unwrap_or_default());
        let items = rows
            .build_query_as::<TaskRow>()
            .fetch_all(&mut *tx)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({"items": items, "total": total}))
    }

    async fn import(&self, body: ImportRequest) -> AdminResult<Value> {
        import::import(self, body).await
    }

    async fn events(&self, id: i64) -> AdminResult<Value> {
        let db = &self.repos.db;
        let events = db
            .list_vault_task_events(
                id,
                Page {
                    limit: u32::MAX,
                    offset: 0,
                },
            )
            .await
            .map_err(api_error)?;
        if events.is_empty() {
            return Err(api_error(Error::NotFound(format!("115 任务 {id}"))));
        }
        let items: Vec<_> = events
            .into_iter()
            .map(|event| {
                let status = match (event.action.as_str(), event.to_stage) {
                    ("claimed", _) => "started",
                    ("cancelled", _) => "skipped",
                    ("cooldown", _) | (_, VaultStage::ManualReview) => "warn",
                    (_, VaultStage::Uncertain) => "uncertain",
                    (_, VaultStage::Failed) => "failed",
                    (_, VaultStage::Ingested | VaultStage::Purged) => "completed",
                    _ => "ok",
                };
                json!({
                    "id": event.id,
                    "operation": event.action,
                    "status": status,
                    "message": event.detail.unwrap_or_else(|| event.to_stage.as_str().into()),
                    "created_at": event.created_at
                })
            })
            .collect();
        Ok(json!({"items": items}))
    }

    async fn retry(&self, id: i64, body: RetryRequest) -> AdminResult<Value> {
        update_admin_task(&self.repos.db, id, AdminAction::Retry { force: body.force })
            .await
            .map_err(api_error)?;
        Ok(json!({"ok": true}))
    }

    async fn cancel(&self, id: i64) -> AdminResult<Value> {
        update_admin_task(&self.repos.db, id, AdminAction::Cancel)
            .await
            .map_err(api_error)?;
        Ok(json!({"ok": true}))
    }
}

const ACTIVE: &str =
    "stage IN ('queued', 'receiving', 'offline_downloading', 'sharing', 'observing')";
const COMPLETED: &str = "stage IN ('ingested', 'purged')";
const MANUAL_REVIEW: &str = "stage IN ('manual_review', 'uncertain')";
const CANCELLED_SQL: &str = "stage = 'failed' AND last_error = ";

#[derive(Serialize, sqlx::FromRow)]
struct TaskRow {
    id: i64,
    mode: String,
    input_kind: String,
    input_raw: String,
    stage: String,
    share_code: Option<String>,
    receive_code: Option<String>,
    observe_until: Option<i64>,
    last_error: Option<String>,
    attempt_count: i64,
    created_at: i64,
    updated_at: i64,
}

enum TaskFilter {
    All,
    Active,
    Completed,
    Cancelled,
    Stage(VaultStage),
}

impl TaskFilter {
    fn parse(stage: &str) -> rx_core::Result<Self> {
        Ok(match stage {
            "" => Self::All,
            "active" => Self::Active,
            "completed" => Self::Completed,
            "cancelled" => Self::Cancelled,
            stage => Self::Stage(stage.parse()?),
        })
    }

    fn apply(&self, query: &mut QueryBuilder<'_, Sqlite>) {
        match self {
            Self::All => {}
            Self::Active => {
                query.push(" WHERE ").push(ACTIVE);
            }
            Self::Completed => {
                query.push(" WHERE ").push(COMPLETED);
            }
            Self::Cancelled => {
                query
                    .push(" WHERE ")
                    .push(CANCELLED_SQL)
                    .push_bind(CANCELLED);
            }
            Self::Stage(VaultStage::ManualReview) => {
                query.push(" WHERE ").push(MANUAL_REVIEW);
            }
            Self::Stage(stage) => {
                query.push(" WHERE stage = ").push_bind(stage.as_str());
                if *stage == VaultStage::Failed {
                    query.push(" AND last_error IS NOT ").push_bind(CANCELLED);
                }
            }
        }
    }
}

fn api_error(error: Error) -> AdminError {
    let status = match error {
        Error::InvalidInput(_) => AdminErrorKind::InvalidInput,
        Error::NotFound(_) => AdminErrorKind::NotFound,
        Error::Conflict(_) => AdminErrorKind::Conflict,
        _ => return internal(error),
    };
    AdminError(status, error.to_string())
}
