use super::super::{bad_request, begin_write, internal, missing_record, AdminAdapter, AdminResult};
use rx_admin_api::ports::media::{
    ApplyReparse, EpisodeAdjustment, EpisodeChange, EpisodeNumber, SplitEpisodes, UpdateEpisode,
};
use rx_recognizer::{
    encode_version_flags, recognizer::reparse_file_for_manual_preview, FLAG_MANUAL_OVERRIDE,
};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;

fn validate_number(number: &EpisodeNumber) -> AdminResult<()> {
    if number.season_number < 0 || number.episode_number < 1 {
        return Err(bad_request("季号必须 ≥ 0，集号必须 ≥ 1"));
    }
    Ok(())
}

pub(super) async fn update(
    state: &AdminAdapter,
    id: i64,
    body: UpdateEpisode,
) -> AdminResult<Value> {
    validate_number(&body.number)?;
    let mut tx = begin_write(state).await?;
    let work: i64 = sqlx::query_scalar(
        "SELECT f.work_id FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id
         WHERE s.id = ? AND f.work_id IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?
    .ok_or_else(|| missing_record("文件没有关联作品"))?;
    let entry = EpisodeChange {
        file_id: id,
        number: body.number,
        version_tag: None,
        priority_score: None,
    };
    change_file(&mut tx, work, &entry).await?;
    if let Some(title) = body.episode_title {
        sqlx::query(
            "INSERT INTO work_episodes (work_id, season_number, episode_number, title) VALUES (?, ?, ?, ?)
             ON CONFLICT(work_id, season_number, episode_number) DO UPDATE SET title = excluded.title",
        ).bind(work).bind(entry.number.season_number).bind(entry.number.episode_number)
            .bind(title).execute(&mut *tx).await.map_err(internal)?;
    }
    let to_tv = body
        .convert_to_tv
        .unwrap_or(entry.number.season_number > 0 || entry.number.episode_number > 1);
    if to_tv {
        convert_to_tv(&mut tx, work).await?;
    }
    tx.commit().await.map_err(internal)?;
    Ok(
        json!({"status": "ok", "work_id": work, "season_number": entry.number.season_number,
        "episode_number": entry.number.episode_number, "converted_to_tv": to_tv, "message": "已更新季号和集号"}),
    )
}

async fn change_file(
    conn: &mut SqliteConnection,
    work: i64,
    entry: &EpisodeChange,
) -> AdminResult<()> {
    validate_number(&entry.number)?;
    let result = sqlx::query(
        "UPDATE sync_files SET season_number = ?, episode_number = ?, flags = flags | ?,
         version_tag = coalesce(?, version_tag), priority_score = coalesce(?, priority_score),
         version_flags = coalesce(?, version_flags) WHERE id = ?
         AND folder_id IN (SELECT id FROM sync_folders WHERE work_id = ?)",
    )
    .bind(entry.number.season_number)
    .bind(entry.number.episode_number)
    .bind(FLAG_MANUAL_OVERRIDE)
    .bind(&entry.version_tag)
    .bind(entry.priority_score)
    .bind(entry.version_tag.as_deref().map(encode_version_flags))
    .bind(entry.file_id)
    .bind(work)
    .execute(conn)
    .await
    .map_err(internal)?;
    if result.rows_affected() == 0 {
        return Err(missing_record("文件不属于该作品"));
    }
    Ok(())
}

async fn convert_to_tv(conn: &mut SqliteConnection, work: i64) -> AdminResult<()> {
    sqlx::query("UPDATE media_works SET media_type = 'tv', category = iif(category = '电影', '电视剧', category), is_locked = 1 WHERE id = ? AND media_type <> 'tv'")
        .bind(work).execute(&mut *conn).await.map_err(internal)?;
    sqlx::query("UPDATE sync_folders SET inferred_media_type = 'tv', category = iif(category = '电影', '电视剧', category) WHERE work_id = ?")
        .bind(work).execute(conn).await.map_err(internal)?;
    Ok(())
}

pub(super) async fn split(
    state: &AdminAdapter,
    work: i64,
    body: SplitEpisodes,
) -> AdminResult<Value> {
    let ids = body.file_ids;
    if ids.len() < 2 || ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len() {
        return Err(bad_request("至少选择两个不同文件"));
    }
    let mut tx = begin_write(state).await?;
    let start = body.start_episode.unwrap_or(1);
    for (offset, file_id) in ids.into_iter().enumerate() {
        let number = EpisodeNumber {
            season_number: body.season_number.unwrap_or(1),
            episode_number: start.saturating_add(offset as i32),
        };
        change_file(
            &mut tx,
            work,
            &EpisodeChange {
                file_id,
                number,
                version_tag: None,
                priority_score: None,
            },
        )
        .await?;
    }
    convert_to_tv(&mut tx, work).await?;
    tx.commit().await.map_err(internal)?;
    Ok(json!({"status": "ok", "message": "已拆分为连续剧集"}))
}

#[derive(sqlx::FromRow, Serialize)]
struct ReparseFile {
    file_id: i64,
    folder_id: i64,
    file_name: String,
    alist_path: String,
    container: String,
    season_number: i32,
    episode_number: i32,
    version_tag: String,
    priority_score: i32,
    clean_title: String,
    file_count: i64,
}

pub(super) async fn preview_reparse(state: &AdminAdapter, work: i64) -> AdminResult<Value> {
    let pool = state.repos.db.read_pool();
    let current: String = sqlx::query_scalar("SELECT media_type FROM media_works WHERE id = ?")
        .bind(work)
        .fetch_optional(pool)
        .await
        .map_err(internal)?
        .ok_or_else(|| missing_record("作品不存在"))?;
    let files: Vec<ReparseFile> = sqlx::query_as(
        "SELECT s.id AS file_id, s.folder_id, s.file_name, s.path AS alist_path, s.container,
         s.season_number, s.episode_number, s.version_tag, s.priority_score, f.clean_title, f.file_count
         FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id WHERE f.work_id = ?
         ORDER BY s.season_number, s.episode_number, s.id",
    ).bind(work).fetch_all(pool).await.map_err(internal)?;
    let mut changed_count = 0;
    let mut suggested = current.as_str();
    let items: Vec<_> = files.into_iter().map(|file| {
        let proposal = reparse_file_for_manual_preview(&file.alist_path, &file.file_name,
            &file.container, &file.clean_title, file.file_count.max(0) as usize);
        let changed = proposal.season_number != file.season_number || proposal.episode_number != file.episode_number
            || proposal.version_tag != file.version_tag || proposal.priority_score != file.priority_score;
        changed_count += usize::from(changed);
        if proposal.season_number > 0 || proposal.episode_number > 1 { suggested = "tv"; }
        json!({"file_id": file.file_id, "folder_id": file.folder_id, "file_name": file.file_name,
            "alist_path": file.alist_path, "current": file, "proposed": proposal, "changed": changed})
    }).collect();
    Ok(json!({"work_id": work, "current_media_type": current,
        "suggested_media_type": suggested, "changed_count": changed_count, "items": items}))
}

pub(super) async fn apply_reparse(
    state: &AdminAdapter,
    work: i64,
    body: ApplyReparse,
) -> AdminResult<Value> {
    let mut tx = begin_write(state).await?;
    for entry in &body.items {
        change_file(&mut tx, work, entry).await?;
    }
    let to_tv = body.convert_to_tv.unwrap_or(false);
    if to_tv {
        convert_to_tv(&mut tx, work).await?;
    }
    tx.commit().await.map_err(internal)?;
    Ok(json!({"status": "ok", "updated_count": body.items.len(),
        "converted_to_tv": to_tv, "message": "已应用重新解析结果"}))
}

#[derive(sqlx::FromRow, Serialize)]
struct AdjustmentRow {
    file_id: i64,
    folder_id: i64,
    file_name: String,
    old_season: i32,
    old_episode: i32,
    new_season: i32,
    new_episode: i32,
    changed: bool,
}

pub(super) async fn batch_adjust(
    state: &AdminAdapter,
    work: i64,
    body: EpisodeAdjustment,
) -> AdminResult<Value> {
    if (body.season_override.is_none() && body.episode_offset.is_none())
        || body.season_override.is_some_and(|s| s < 0)
    {
        return Err(bad_request("请输入有效的季号或集号偏移"));
    }
    let mut tx = begin_write(state).await?;
    let items: Vec<AdjustmentRow> = sqlx::query_as(
        "SELECT s.id AS file_id, s.folder_id, s.file_name, s.season_number AS old_season, s.episode_number AS old_episode,
         coalesce(?1, s.season_number) AS new_season, max(1, min(2147483647, s.episode_number + ?2)) AS new_episode,
         coalesce(?1, s.season_number) <> s.season_number OR max(1, min(2147483647, s.episode_number + ?2)) <> s.episode_number AS changed
         FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id WHERE f.work_id = ?3
         AND (?4 IS NULL OR f.id = ?4) ORDER BY s.season_number, s.episode_number, s.id",
    ).bind(body.season_override).bind(body.episode_offset.unwrap_or_default()).bind(work)
        .bind(body.folder_id).fetch_all(&mut *tx).await.map_err(internal)?;
    let changed = items.iter().filter(|entry| entry.changed).count();
    if !body.preview {
        apply_adjustment(&mut tx, work, &body, &items).await?;
    }
    tx.commit().await.map_err(internal)?;
    Ok(
        json!({"status": "ok", "items": items, "changed_count": changed, "updated_count": changed,
        "message": format!("调整 {changed} 个文件的季号或集号")}),
    )
}

async fn apply_adjustment(
    conn: &mut SqliteConnection,
    work: i64,
    body: &EpisodeAdjustment,
    items: &[AdjustmentRow],
) -> AdminResult<()> {
    for row in items.iter().filter(|entry| entry.changed) {
        let number = EpisodeNumber {
            season_number: row.new_season,
            episode_number: row.new_episode,
        };
        change_file(
            conn,
            work,
            &EpisodeChange {
                file_id: row.file_id,
                number,
                version_tag: None,
                priority_score: None,
            },
        )
        .await?;
    }
    if body.remember_rule {
        sqlx::query(
            "INSERT INTO recognition_cache (cache_kind, lookup_key, work_id, season_override, episode_offset)
             SELECT 'manual_override', root_dir, work_id, ?1, ?2 FROM sync_folders
             WHERE work_id = ?3 AND (?4 IS NULL OR id = ?4)
             ON CONFLICT(cache_kind, lookup_key, media_type) DO UPDATE SET
             season_override = coalesce(excluded.season_override, recognition_cache.season_override),
             episode_offset = coalesce(excluded.episode_offset, recognition_cache.episode_offset)",
        ).bind(body.season_override).bind(body.episode_offset).bind(work).bind(body.folder_id)
            .execute(&mut *conn).await.map_err(internal)?;
    }
    if items
        .iter()
        .any(|row| row.new_season > 0 || row.new_episode > 1)
    {
        convert_to_tv(conn, work).await?;
    }
    Ok(())
}
