use rx_core::{
    models::{P115TempFile, VaultTask, VaultTaskEvent, VaultTaskInput, VaultTaskProgress},
    Error,
};
use sqlx::{sqlite::SqliteRow, Row};

pub(super) fn decode_temp_file(row: SqliteRow) -> sqlx::Result<P115TempFile> {
    Ok(P115TempFile {
        file_id: row.try_get("file_id")?,
        source_path_hash: row.try_get("source_path_hash")?,
        expires_at: row.try_get("expires_at")?,
        deleted_at: row.try_get("deleted_at")?,
        claim_until: row.try_get("claim_until")?,
    })
}

pub(super) fn decode_task(row: SqliteRow) -> sqlx::Result<VaultTask> {
    Ok(VaultTask {
        id: row.try_get("id")?,
        input: VaultTaskInput {
            input_hash: row.try_get("input_hash")?,
            mode: decode_enum(&row, "mode")?,
            input_kind: decode_enum(&row, "input_kind")?,
            input_raw: row.try_get("input_raw")?,
        },
        stage: decode_enum(&row, "stage")?,
        progress: VaultTaskProgress {
            remote_cid: row.try_get("remote_cid")?,
            remote_info_hash: row.try_get("remote_info_hash")?,
            share_code: row.try_get("share_code")?,
            receive_code: row.try_get("receive_code")?,
            observe_until: row.try_get("observe_until")?,
            last_error: row.try_get("last_error")?,
        },
        attempt_count: row.try_get("attempt_count")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(super) fn decode_event(row: SqliteRow) -> sqlx::Result<VaultTaskEvent> {
    let previous: Option<&str> = row.try_get("from_stage")?;
    Ok(VaultTaskEvent {
        id: row.try_get("id")?,
        task_id: row.try_get("task_id")?,
        from_stage: previous
            .map(str::parse)
            .transpose()
            .map_err(sqlx::Error::decode)?,
        to_stage: decode_enum(&row, "to_stage")?,
        action: row.try_get("action")?,
        detail: row.try_get("detail")?,
        created_at: row.try_get("created_at")?,
    })
}

fn decode_enum<T>(row: &SqliteRow, column: &str) -> sqlx::Result<T>
where
    T: std::str::FromStr<Err = Error>,
{
    row.try_get::<&str, _>(column)?
        .parse()
        .map_err(sqlx::Error::decode)
}
