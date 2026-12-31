use async_trait::async_trait;
use rx_core::{
    models::{MediaSource, ProviderKind},
    repo::MediaSourceRepo,
    Result,
};
use sqlx::{sqlite::SqliteRow, types::Json, Row, SqliteConnection};

use crate::{repository_error, SqliteDatabase};

const SELECT_SOURCES: &str =
    "SELECT s.id, s.folder_id, s.path, s.path_hash, s.sub_dir, s.file_name, s.container,
            s.file_size_bytes, s.season_number, s.episode_number, s.priority_score,
            s.priority_override, s.version_tag, s.version_flags, s.subtitles, s.source_provider,
            s.provider_meta_json FROM sync_files s";

#[async_trait]
impl MediaSourceRepo for SqliteDatabase {
    async fn get_source(&self, id: i64) -> Result<Option<MediaSource>> {
        sqlx::query(&format!("{SELECT_SOURCES} WHERE s.id = ?"))
            .bind(id)
            .try_map(decode_source)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn find_source_by_path_hash(
        &self,
        provider: ProviderKind,
        path_hash: i64,
    ) -> Result<Option<MediaSource>> {
        sqlx::query(&format!(
            "{SELECT_SOURCES} WHERE s.source_provider = ? AND s.path_hash = ?"
        ))
        .bind(provider_name(provider))
        .bind(path_hash)
        .try_map(decode_source)
        .fetch_optional(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn list_sources(
        &self,
        work_id: i64,
        episode: Option<(i32, i32)>,
    ) -> Result<Vec<MediaSource>> {
        let base = format!(
            "{SELECT_SOURCES} JOIN sync_folders f ON f.id = s.folder_id
             WHERE f.work_id = ? AND f.is_ignored = 0"
        );
        let order = "ORDER BY coalesce(s.priority_override, s.priority_score) DESC, s.id";
        let with_episode =
            format!("{base} AND NOT f.episodes_unresolved AND s.season_number = ? AND s.episode_number = ? {order}");
        let all = format!("{base} {order}");
        let query = match episode {
            Some((season, number)) => sqlx::query(&with_episode)
                .bind(work_id)
                .bind(season)
                .bind(number),
            None => sqlx::query(&all).bind(work_id),
        };

        query
            .try_map(decode_source)
            .fetch_all(self.read_pool())
            .await
            .map_err(repository_error)
    }
}

pub(crate) async fn upsert_source(
    conn: &mut SqliteConnection,
    folder_id: i64,
    source: &MediaSource,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO sync_files
             (folder_id, path, path_hash, sub_dir, file_name, container, file_size_bytes,
              season_number, episode_number, priority_score, priority_override, version_tag,
              version_flags, subtitles, source_provider, provider_meta_json)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (source_provider, path_hash) DO UPDATE SET
             folder_id = excluded.folder_id, path = excluded.path,
             sub_dir = excluded.sub_dir, file_name = excluded.file_name, container = excluded.container,
             file_size_bytes = excluded.file_size_bytes, season_number = excluded.season_number,
             episode_number = excluded.episode_number, priority_score = excluded.priority_score,
             priority_override = excluded.priority_override, version_tag = excluded.version_tag,
             version_flags = excluded.version_flags, subtitles = excluded.subtitles,
             provider_meta_json = excluded.provider_meta_json,
             updated_at = excluded.updated_at",
    )
    .bind(folder_id)
    .bind(&source.path)
    .bind(source.path_hash)
    .bind(&source.sub_dir)
    .bind(&source.file_name)
    .bind(&source.container)
    .bind(source.file_size_bytes)
    .bind(source.season_number)
    .bind(source.episode_number)
    .bind(source.priority_score)
    .bind(source.priority_override)
    .bind(&source.version_tag)
    .bind(source.version_flags)
    .bind(Json(&source.subtitles))
    .bind(provider_name(source.source_provider))
    .bind(Json(&source.provider_meta_json))
    .execute(conn)
    .await?;
    Ok(())
}

fn decode_source(row: SqliteRow) -> sqlx::Result<MediaSource> {
    Ok(MediaSource {
        id: row.try_get("id")?,
        folder_id: row.try_get("folder_id")?,
        path: row.try_get("path")?,
        path_hash: row.try_get("path_hash")?,
        sub_dir: row.try_get("sub_dir")?,
        file_name: row.try_get("file_name")?,
        container: row.try_get("container")?,
        file_size_bytes: row.try_get("file_size_bytes")?,
        season_number: row.try_get("season_number")?,
        episode_number: row.try_get("episode_number")?,
        priority_score: row.try_get("priority_score")?,
        priority_override: row.try_get("priority_override")?,
        version_tag: row.try_get("version_tag")?,
        version_flags: row.try_get("version_flags")?,
        subtitles: row.try_get::<Json<_>, _>("subtitles")?.0,
        source_provider: decode_provider(&row)?,
        provider_meta_json: row.try_get::<Json<_>, _>("provider_meta_json")?.0,
    })
}

pub fn provider_name(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::XiaoyaStrm => "xiaoya_strm",
        ProviderKind::P115Share => "p115_share",
        ProviderKind::P115Drive => "p115_drive",
        ProviderKind::OpenList => "open_list",
    }
}

pub(crate) fn decode_provider(row: &SqliteRow) -> sqlx::Result<ProviderKind> {
    let provider: &str = row.try_get("source_provider")?;
    match provider {
        "xiaoya_strm" => Ok(ProviderKind::XiaoyaStrm),
        "p115_share" => Ok(ProviderKind::P115Share),
        "p115_drive" => Ok(ProviderKind::P115Drive),
        "open_list" => Ok(ProviderKind::OpenList),
        _ => Err(sqlx::Error::ColumnDecode {
            index: "source_provider".to_owned(),
            source: format!("unknown source provider {provider:?}").into(),
        }),
    }
}
