use super::{
    filters::{categories, ACTIVE},
    pagination, Repositories,
};
use crate::adapters::{history::userdata, storage};
use rx_core::{
    models::{MediaWork, User, WorkEpisode},
    repo::WorkRepo,
    Result,
};
use rx_emby_api::{
    CatalogPage, CatalogQuery, CatalogRepo, EpisodeMatch, HistoryScope, HistoryTarget,
    SearchRequest,
};
use serde_json::{json, Value};
use sqlx::{FromRow, QueryBuilder, Sqlite};

#[derive(FromRow)]
struct SeasonEntry {
    season_number: i32,
    name: Option<String>,
    poster_path: Option<String>,
    count: i64,
}

#[derive(FromRow)]
struct EpisodeEntry {
    source_id: Option<i64>,
    file_name: Option<String>,
    season_number: i32,
    episode_number: i32,
    title: Option<String>,
    overview: Option<String>,
    still_path: Option<String>,
    runtime: i32,
    air_date: Option<String>,
}

impl Repositories {
    pub(super) async fn seasons(
        &self,
        user: &User,
        work_id: i64,
        query: &CatalogQuery,
    ) -> Result<CatalogPage> {
        if !self.can_access_work(user, work_id).await? {
            return Ok(super::empty_page());
        }
        let rows: Vec<SeasonEntry> = sqlx::query_as(
            "SELECT s.season_number, m.name, m.poster_path, COUNT(DISTINCT CASE WHEN NOT f.episodes_unresolved THEN s.episode_number END)
               + SUM(f.episodes_unresolved) AS count
             FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id
             LEFT JOIN work_seasons m ON m.work_id = f.work_id AND m.season_number = s.season_number
             WHERE f.work_id = ? AND NOT f.is_ignored GROUP BY s.season_number ORDER BY s.season_number",
        ).bind(work_id).fetch_all(self.db.read_pool()).await.map_err(storage)?;
        let total = rows.len() as u64;
        let items = rows.into_iter().skip(query.start_index.max(0) as usize).take(super::limit(query) as usize)
            .map(|row| {
                let season = row.season_number;
                json!({"Id": format!("season_{work_id}_{season}"), "SeriesId": format!("work_{work_id}"),
                    "Name": row.name.unwrap_or_else(|| format!("第 {season} 季")), "Type": "Season",
                    "IndexNumber": season, "IsFolder": true, "ServerId": self.server_id, "ChildCount": row.count,
                    "ImageTags": row.poster_path.map_or_else(|| json!({}), |path| json!({"Primary": path}))})
            }).collect();
        Ok(CatalogPage { items, total })
    }

    pub(super) async fn episodes(
        &self,
        user: &User,
        work_id: i64,
        season: Option<i32>,
        query: &CatalogQuery,
        episode: Option<i32>,
    ) -> Result<CatalogPage> {
        if !self.can_access_work(user, work_id).await? {
            return Ok(super::empty_page());
        }
        let Some(work) = self.db.get_work(work_id).await? else {
            return Ok(super::empty_page());
        };
        let mut count = episode_query(work_id, season, episode);
        count.push(" SELECT COUNT(*) FROM available");
        let total: i64 = count
            .build_query_scalar()
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;
        let mut sql = episode_query(work_id, season, episode);
        sql.push(
            " SELECT * FROM available ORDER BY source_id IS NOT NULL,
              CASE WHEN source_id IS NULL THEN season_number END,
              CASE WHEN source_id IS NULL THEN episode_number END, file_name, source_id",
        );
        pagination(&mut sql, query);
        let rows: Vec<EpisodeEntry> = sql
            .build_query_as()
            .fetch_all(self.db.read_pool())
            .await
            .map_err(storage)?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(self.episode_item(user, &work, row).await?);
        }
        Ok(CatalogPage {
            items,
            total: total as u64,
        })
    }

    async fn episode_item(
        &self,
        user: &User,
        work: &MediaWork,
        row: EpisodeEntry,
    ) -> Result<Value> {
        if let Some(id) = row.source_id {
            let mut item = self.file_item(id, row.file_name.as_deref().unwrap_or_default());
            item["Type"] = json!("Episode");
            item["SeriesId"] = json!(format!("work_{}", work.id));
            item["SeriesName"] = json!(work.title);
            item["SeasonId"] = json!(format!("season_{}_{}", work.id, row.season_number));
            item["ParentIndexNumber"] = json!(row.season_number);
            item["CanDownload"] = json!(user.can_download);
            return Ok(item);
        }
        let (work_id, season, episode) = (work.id, row.season_number, row.episode_number);
        let target = HistoryTarget {
            work_id,
            tmdb_id: work.tmdb_id,
            media_type: work.media_type.clone(),
            scope: HistoryScope::Episode(season, episode),
            source_id: None,
        };
        let user_data = userdata(self.db.read_pool(), &user.id, &target).await?;
        Ok(json!({
            "Id": format!("ep_{work_id}_{season}_{episode}"), "SeriesId": format!("work_{work_id}"),
            "SeasonId": format!("season_{work_id}_{season}"), "SeriesName": work.title,
            "Name": row.title.unwrap_or_else(|| format!("第 {episode} 集")), "Type": "Episode",
            "IndexNumber": episode, "ParentIndexNumber": season, "Overview": row.overview,
            "ServerId": self.server_id, "MediaType": "Video", "PremiereDate": row.air_date,
            "RunTimeTicks": i64::from(row.runtime) * 60 * 10_000_000, "UserData": user_data,
            "ImageTags": row.still_path.map_or_else(|| json!({}), |path| json!({"Primary": path}))
        }))
    }

    pub(super) async fn search_episodes(
        &self,
        user: &User,
        request: &SearchRequest<'_>,
    ) -> Result<Vec<EpisodeMatch>> {
        let Some(limit) = request.episode_limit else {
            return Ok(Vec::new());
        };
        #[derive(FromRow)]
        struct SearchRow {
            work_id: i64,
            season_number: i32,
            episode_number: i32,
            title: Option<String>,
            overview: Option<String>,
            still_path: Option<String>,
            air_date: Option<String>,
            runtime: i32,
            meta_incomplete: bool,
            series_name: String,
        }
        let mut sql = QueryBuilder::new(
            "SELECT e.work_id, e.season_number, e.episode_number, e.title, e.overview, e.still_path,
             e.air_date, e.runtime, e.meta_incomplete, w.title AS series_name
             FROM work_episodes e JOIN media_works w ON w.id = e.work_id
             WHERE EXISTS (SELECT 1 FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id
               WHERE f.work_id = w.id AND NOT f.is_ignored AND NOT f.episodes_unresolved AND s.season_number = e.season_number
                                             AND s.episode_number = e.episode_number)
             AND instr(lower(e.title), lower(",
        );
        sql.push_bind(request.term).push(")) > 0");
        categories(&mut sql, user, "w.category");
        sql.push(" ORDER BY e.title, e.id LIMIT ")
            .push_bind(i64::from(limit));
        let rows: Vec<SearchRow> = sql
            .build_query_as()
            .fetch_all(self.db.read_pool())
            .await
            .map_err(storage)?;
        Ok(rows
            .into_iter()
            .map(|row| EpisodeMatch {
                series_name: row.series_name,
                episode: WorkEpisode {
                    work_id: row.work_id,
                    season_number: row.season_number,
                    episode_number: row.episode_number,
                    title: row.title,
                    overview: row.overview,
                    still_path: row.still_path,
                    air_date: row.air_date,
                    runtime: row.runtime,
                    meta_incomplete: row.meta_incomplete,
                },
            })
            .collect())
    }

    pub(super) async fn history_page(
        &self,
        user: &User,
        query: &CatalogQuery,
        next_up: bool,
    ) -> Result<CatalogPage> {
        let mut sql = QueryBuilder::new(
            "SELECT w.id, h.season_number, h.episode_number, w.media_type, COUNT(*) OVER ()
            FROM play_histories h JOIN media_works w ON w.id = h.work_id WHERE h.user_id = ",
        );
        sql.push_bind(&user.id).push(" AND ").push(ACTIVE);
        categories(&mut sql, user, "w.category");
        if next_up {
            sql.push(
                " AND w.media_type = 'tv' AND h.is_played AND h.episode_number > 0
              AND h.id = (SELECT newer.id FROM play_histories newer
                          WHERE newer.user_id = h.user_id AND newer.work_id = h.work_id
                            AND newer.episode_number > 0
                          ORDER BY newer.last_played_at DESC, newer.id DESC LIMIT 1)",
            );
        } else {
            sql.push(" AND h.position_ticks > 0 AND NOT h.is_played AND NOT h.hidden_from_resume");
        }
        sql.push(" ORDER BY h.last_played_at DESC, h.id DESC");
        pagination(&mut sql, query);
        let rows: Vec<(i64, i32, i32, String, i64)> = sql
            .build_query_as()
            .fetch_all(self.db.read_pool())
            .await
            .map_err(storage)?;
        let total = rows.first().map_or(0, |row| row.4 as u64);
        let mut items = Vec::with_capacity(rows.len());
        for (work, season, episode, media_type, _) in rows {
            let id = match (next_up, media_type.as_str()) {
                (true, _) => self.next_episode(work, season, episode).await?,
                (false, "tv") => Some(format!("ep_{work}_{season}_{episode}")),
                (false, _) => Some(format!("work_{work}")),
            };
            if let Some(id) = id {
                if let Some(item) = self.detail(user, &id, query).await? {
                    items.push(item);
                }
            }
        }
        Ok(CatalogPage { total, items })
    }

    async fn next_episode(&self, work: i64, season: i32, episode: i32) -> Result<Option<String>> {
        let next: Option<(i32, i32)> = sqlx::query_as(
            "SELECT s.season_number, s.episode_number FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id
             WHERE f.work_id = ? AND NOT f.is_ignored AND NOT f.episodes_unresolved AND (s.season_number, s.episode_number) > (?, ?)
             ORDER BY s.season_number, s.episode_number LIMIT 1",
        ).bind(work).bind(season).bind(episode).fetch_optional(self.db.read_pool()).await.map_err(storage)?;
        Ok(next.map(|(season, episode)| format!("ep_{work}_{season}_{episode}")))
    }
}

fn episode_query(
    work_id: i64,
    season: Option<i32>,
    episode: Option<i32>,
) -> QueryBuilder<'static, Sqlite> {
    let mut sql = QueryBuilder::new(
        "WITH available AS (SELECT s.season_number, s.episode_number,
         COALESCE(e.title, s.sub_title) AS title, e.overview, e.still_path,
         COALESCE(e.runtime, 0) AS runtime, COALESCE(e.air_date, s.air_date) AS air_date,
         CASE WHEN f.episodes_unresolved THEN s.id END AS source_id,
         CASE WHEN f.episodes_unresolved THEN s.file_name END AS file_name
         FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id
         LEFT JOIN work_episodes e ON e.work_id = f.work_id AND e.season_number = s.season_number
                                                         AND e.episode_number = s.episode_number
         WHERE NOT f.is_ignored AND f.work_id = ",
    );
    sql.push_bind(work_id);
    if let Some(season) = season {
        sql.push(" AND s.season_number = ").push_bind(season);
    }
    if let Some(episode) = episode {
        sql.push(" AND NOT f.episodes_unresolved AND s.episode_number = ").push_bind(episode);
    }
    sql.push(" GROUP BY s.season_number, s.episode_number, source_id)");
    sql
}
