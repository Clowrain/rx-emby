use async_trait::async_trait;
use rx_core::{
    models::{WorkEpisode, WorkSeason},
    repo::{EpisodeRepo, Page},
    Result,
};
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection};

use crate::{repository_error, SqliteDatabase};

#[async_trait]
impl EpisodeRepo for SqliteDatabase {
    async fn list_seasons(&self, work_id: i64) -> Result<Vec<WorkSeason>> {
        sqlx::query(
            "SELECT work_id, season_number, episode_count, name, overview, poster_path, air_date
             FROM work_seasons WHERE work_id = ? ORDER BY season_number",
        )
        .bind(work_id)
        .try_map(decode_season)
        .fetch_all(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn list_episodes(
        &self,
        work_id: i64,
        season: i32,
        page: Page,
    ) -> Result<Vec<WorkEpisode>> {
        sqlx::query(
            "SELECT work_id, season_number, episode_number, title, overview, still_path,
                    air_date, runtime, meta_incomplete
             FROM work_episodes WHERE work_id = ? AND season_number = ?
             ORDER BY episode_number LIMIT ? OFFSET ?",
        )
        .bind(work_id)
        .bind(season)
        .bind(i64::from(page.limit))
        .bind(i64::from(page.offset))
        .try_map(decode_episode)
        .fetch_all(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn save_season(&self, season: &WorkSeason) -> Result<()> {
        sqlx::query(
            "INSERT INTO work_seasons
                 (work_id, season_number, episode_count, name, overview, poster_path, air_date)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (work_id, season_number) DO UPDATE SET
                 episode_count = excluded.episode_count, name = excluded.name,
                 overview = excluded.overview, poster_path = excluded.poster_path,
                 air_date = excluded.air_date",
        )
        .bind(season.work_id)
        .bind(season.season_number)
        .bind(season.episode_count)
        .bind(&season.name)
        .bind(&season.overview)
        .bind(&season.poster_path)
        .bind(&season.air_date)
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        Ok(())
    }

    async fn save_episodes(&self, episodes: &[WorkEpisode]) -> Result<()> {
        if episodes.is_empty() {
            return Ok(());
        }
        let mut transaction = self
            .write_pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(repository_error)?;
        for episode in episodes {
            upsert_episode(&mut transaction, episode)
                .await
                .map_err(repository_error)?;
        }
        transaction.commit().await.map_err(repository_error)
    }
}

async fn upsert_episode(conn: &mut SqliteConnection, episode: &WorkEpisode) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO work_episodes
             (work_id, season_number, episode_number, title, overview, still_path, air_date,
              runtime, meta_incomplete)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (work_id, season_number, episode_number) DO UPDATE SET
             title = excluded.title, overview = excluded.overview, still_path = excluded.still_path,
             air_date = excluded.air_date, runtime = excluded.runtime,
             meta_incomplete = excluded.meta_incomplete, updated_at = excluded.updated_at",
    )
    .bind(episode.work_id)
    .bind(episode.season_number)
    .bind(episode.episode_number)
    .bind(&episode.title)
    .bind(&episode.overview)
    .bind(&episode.still_path)
    .bind(&episode.air_date)
    .bind(episode.runtime)
    .bind(episode.meta_incomplete)
    .execute(conn)
    .await?;
    Ok(())
}

fn decode_season(row: SqliteRow) -> sqlx::Result<WorkSeason> {
    Ok(WorkSeason {
        work_id: row.try_get("work_id")?,
        season_number: row.try_get("season_number")?,
        episode_count: row.try_get("episode_count")?,
        name: row.try_get("name")?,
        overview: row.try_get("overview")?,
        poster_path: row.try_get("poster_path")?,
        air_date: row.try_get("air_date")?,
    })
}

fn decode_episode(row: SqliteRow) -> sqlx::Result<WorkEpisode> {
    Ok(WorkEpisode {
        work_id: row.try_get("work_id")?,
        season_number: row.try_get("season_number")?,
        episode_number: row.try_get("episode_number")?,
        title: row.try_get("title")?,
        overview: row.try_get("overview")?,
        still_path: row.try_get("still_path")?,
        air_date: row.try_get("air_date")?,
        runtime: row.try_get("runtime")?,
        meta_incomplete: row.try_get("meta_incomplete")?,
    })
}
