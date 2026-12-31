use async_trait::async_trait;
use rx_admin_api::ports::media::Ignore;
use rx_admin_api::ports::staging::{
    AdminStagingPort, ConvertBatch, Pause, PauseBatch, Promote, StagingQuery,
};
mod promotion;

use super::{
    begin_write, decode_rows, internal,
    media::{refresh_counts, set_folder_visibility},
    missing_record, ok, unavailable, AdminAdapter, AdminResult,
};
use serde_json::{json, Value};
use sqlx::{types::Json as DbJson, QueryBuilder};

pub(super) use promotion::promote as promote_browse_local;

#[async_trait]
impl AdminStagingPort for AdminAdapter {
    async fn list(&self, query: StagingQuery) -> AdminResult<Value> {
        let ignored = query.is_ignored.unwrap_or(false);
        let mut count_sql = QueryBuilder::new("SELECT count(*) FROM sync_folders f WHERE ");
        push_staging_filters(&query, ignored, &mut count_sql);
        let total: i64 = count_sql
            .build_query_scalar()
            .fetch_one(self.repos.db.read_pool())
            .await
            .map_err(internal)?;

        let mut sql = QueryBuilder::new(
            "SELECT json_object('id', f.id, 'folder_path', f.root_dir, 'parsed_title', f.clean_title,
             'parsed_year', f.year, 'hint_tmdb_id', f.parsed_tmdb_id, 'media_type', f.inferred_media_type,
             'category', f.category, 'scrape_state', f.scrape_state, 'conflict_reason', coalesce(f.conflict_reason, f.parse_reason),
             'parse_reason', f.parse_reason, 'conflict_kind', f.conflict_kind,
             'external_id_conflict', json(iif(f.external_id_conflict, 'true', 'false')),
             'episodes_unresolved', json(iif(f.episodes_unresolved, 'true', 'false')),
             'is_browse_folder', json(iif(f.match_tier = 4, 'true', 'false')),
             'retry_count', f.retry_count, 'next_retry_at', f.next_retry_at,
             'is_locked', json(iif(f.is_locked, 'true', 'false')), 'is_ignored', json(iif(f.is_ignored, 'true', 'false')),
             'priority_boost', f.priority_boost, 'work_id', f.work_id, 'work_title', w.title,
             'file_count', f.file_count, 'updated_at', f.updated_at)
             FROM sync_folders f LEFT JOIN media_works w ON w.id = f.work_id WHERE ",
        );
        push_staging_filters(&query, ignored, &mut sql);
        sql.push(" ORDER BY f.updated_at DESC, f.id DESC LIMIT ")
            .push_bind(query.limit.unwrap_or(30).clamp(1, 200))
            .push(" OFFSET ")
            .push_bind(query.offset.unwrap_or_default().max(0));
        let rows: Vec<String> = sql
            .build_query_scalar()
            .fetch_all(self.repos.db.read_pool())
            .await
            .map_err(internal)?;
        let items = decode_rows(rows)?;
        let states: Vec<(String, i64)> = sqlx::query_as(
            "SELECT scrape_state, count(*) FROM sync_folders WHERE is_ignored = ? GROUP BY scrape_state",
        )
        .bind(ignored)
        .fetch_all(self.repos.db.read_pool())
        .await
        .map_err(internal)?;
        let mut state_counts: std::collections::BTreeMap<String, i64> =
            states.into_iter().collect();
        if let Some(count) = state_counts.remove("pending_classify") {
            *state_counts.entry("pending".into()).or_default() += count;
        }
        Ok(
            json!({"items": items, "total": total, "state_counts": state_counts,
        "reason_counts": reason_counts(self, ignored).await?}),
        )
    }

    async fn files(&self, id: i64) -> AdminResult<Value> {
        let files = sqlx::query_scalar(
        "SELECT json_object('id', id, 'file_name', file_name, 'alist_path', path, 'sub_dir', sub_dir,
         'season_number', season_number, 'episode_number', episode_number, 'file_size_bytes', file_size_bytes,
         'container', container, 'version_tag', version_tag, 'priority_score', priority_score)
         FROM sync_files WHERE folder_id = ? ORDER BY season_number, episode_number, id",
    ).bind(id).fetch_all(self.repos.db.read_pool()).await.map_err(internal)?;
        Ok(json!({"files": decode_rows(files)?}))
    }

    async fn promote(&self, id: i64, body: Promote) -> AdminResult<Value> {
        promotion::promote(self, id, body).await
    }

    async fn ignore(&self, id: i64, body: Ignore) -> AdminResult<Value> {
        let mut tx = begin_write(self).await?;
        let work: Option<i64> = sqlx::query_scalar("SELECT work_id FROM sync_folders WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?
            .ok_or_else(|| missing_record("目录不存在"))?;
        set_folder_visibility(&mut tx, vec![id], body.ignore).await?;
        if let Some(work) = work {
            refresh_counts(&mut tx, work).await?;
        }
        tx.commit().await.map_err(internal)?;
        self.emby
            .session_hub
            .broadcast(None, "LibraryChanged", json!({}));
        Ok(ok())
    }

    async fn pause(&self, id: i64, body: Pause) -> AdminResult<Value> {
        pause_folders(self, vec![id], body.paused).await
    }

    async fn retry_failed(&self) -> AdminResult<Value> {
        let updated = sqlx::query(
        "UPDATE sync_folders SET scrape_state = 'pending', retry_count = 0, next_retry_at = NULL,
         conflict_reason = NULL, conflict_kind = 0 WHERE scrape_state IN ('failed', 'conflict')
         AND NOT is_ignored AND NOT is_locked",
    )
    .execute(self.repos.db.write_pool())
    .await
    .map_err(internal)?;
        Ok(
            json!({"status": "ok", "reset_count": updated.rows_affected(),
        "message": format!("已重置 {} 个目录的刮削状态", updated.rows_affected())}),
        )
    }

    async fn pause_batch(&self, body: PauseBatch) -> AdminResult<Value> {
        pause_folders(self, body.folder_ids, body.paused).await
    }

    async fn scrape_status(&self) -> AdminResult<Value> {
        let (pending, classify): (i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE scrape_state = 'pending'),
         count(*) FILTER (WHERE scrape_state = 'pending_classify') FROM sync_folders
         WHERE NOT is_ignored AND NOT is_locked",
        )
        .fetch_one(self.repos.db.read_pool())
        .await
        .map_err(internal)?;
        Ok(
            json!({"running": false, "paused": false, "pending_executable": pending,
        "pending_classify_count": classify, "llm_enabled": false,
        "message": unavailable("当前版本尚未接入外部元数据刮削").1}),
        )
    }

    async fn split(&self, id: i64) -> AdminResult<Value> {
        promotion::split(self, id).await
    }

    async fn convert_local(&self, id: i64) -> AdminResult<Value> {
        promotion::convert(self, id).await
    }

    async fn convert_batch(&self, body: ConvertBatch) -> AdminResult<Value> {
        promotion::convert_batch(self, body).await
    }
}

fn push_staging_filters<'a>(
    query: &'a StagingQuery,
    ignored: bool,
    sql: &mut QueryBuilder<'a, sqlx::Sqlite>,
) {
    sql.push("f.is_ignored = ").push_bind(ignored);
    if let Some(category) = query.category.as_deref().filter(|value| !value.is_empty()) {
        sql.push(" AND f.category = ").push_bind(category);
    }
    match query.scrape_state.as_deref() {
        Some("pending") => {
            sql.push(" AND f.scrape_state IN ('pending', 'pending_classify')");
        }
        Some(filter) if !matches!(filter, "" | "all") => {
            sql.push(" AND f.scrape_state = ").push_bind(filter);
        }
        _ => {}
    }
    if let Some(keyword) = query
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        sql.push(" AND (instr(lower(f.clean_title), lower(")
            .push_bind(keyword)
            .push(")) > 0 OR instr(trim(f.root_dir, '/'), ")
            .push_bind(keyword.trim_start_matches('/'))
            .push(") = 1 OR f.parsed_tmdb_id = ")
            .push_bind(keyword.parse::<i32>().ok())
            .push(")");
    }
    let reasons = reason_filters();
    if let Some((_, filter)) = reasons
        .iter()
        .find(|(key, _)| query.reason_kind.as_deref() == Some(*key))
    {
        sql.push(" AND ").push(*filter);
    }
}

fn reason_filters() -> [(&'static str, &'static str); 8] {
    [
        ("type_conflict", "f.conflict_kind = 1"),
        ("title_conflict", "f.conflict_kind = 2"),
        ("year_conflict", "f.conflict_kind = 3"),
        ("parse_reason", "f.parse_reason IS NOT NULL"),
        ("external_id_conflict", "f.external_id_conflict"),
        ("has_hint", "f.parsed_tmdb_id IS NOT NULL"),
        ("no_hint", "f.parsed_tmdb_id IS NULL"),
        (
            "no_reason",
            "f.parse_reason IS NULL AND f.conflict_kind = 0",
        ),
    ]
}

async fn reason_counts(state: &AdminAdapter, ignored: bool) -> AdminResult<Value> {
    let fields = reason_filters()
        .map(|(name, filter)| format!("'{name}', count(*) FILTER (WHERE {filter})"));
    let raw: String = sqlx::query_scalar(&format!(
        "SELECT json_object({}) FROM sync_folders f WHERE f.is_ignored = ?",
        fields.join(", ")
    ))
    .bind(ignored)
    .fetch_one(state.repos.db.read_pool())
    .await
    .map_err(internal)?;
    super::decode_json(&raw)
}

async fn pause_folders(state: &AdminAdapter, ids: Vec<i64>, paused: bool) -> AdminResult<Value> {
    let changed = sqlx::query(
        "UPDATE sync_folders SET scrape_state = iif(?1, 'paused', 'pending'),
         retry_count = iif(?1, retry_count, 0), next_retry_at = iif(?1, next_retry_at, NULL),
         conflict_kind = iif(?1, conflict_kind, 0), conflict_reason = iif(?1, conflict_reason, NULL),
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id IN (SELECT value FROM json_each(?2)) AND NOT is_locked
         AND ((?1 AND scrape_state NOT IN ('verified', 'paused')) OR (NOT ?1 AND scrape_state = 'paused'))",
    ).bind(paused).bind(DbJson(ids)).execute(state.repos.db.write_pool()).await.map_err(internal)?;
    Ok(
        json!({"status": "ok", "paused": paused, "updated": changed.rows_affected(),
        "message": format!("已更新 {} 个目录的暂停状态", changed.rows_affected())}),
    )
}
