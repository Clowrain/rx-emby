use super::{storage, Repositories};
use async_trait::async_trait;
use chrono::Utc;
use rx_core::{
    models::PlayHistory,
    repo::{Page, PlayHistoryRepo},
    Result,
};
use rx_emby_api::{HistoryChange, HistoryScope, HistoryTarget, ProgressUpdate, UserDataRepo};
use serde_json::{json, Value};
use sqlx::{FromRow, SqliteConnection, SqlitePool};

#[derive(Default, FromRow)]
struct History {
    position_ticks: i64,
    duration_ticks: i64,
    play_count: i32,
    is_played: bool,
    hidden_from_resume: bool,
    last_played_at: Option<chrono::DateTime<Utc>>,
}

impl History {
    fn apply(&mut self, change: HistoryChange, progress: Option<ProgressUpdate>) {
        if let Some(progress) = progress {
            self.position_ticks = progress.position_ticks.max(0);
            self.duration_ticks = progress.duration_ticks.max(0);
            self.is_played |= progress.played;
            self.play_count = self
                .play_count
                .saturating_add(i32::from(progress.count_completion));
            self.hidden_from_resume = false;
            self.last_played_at = Some(Utc::now());
            return;
        }
        self.position_ticks = change
            .playback_position_ticks
            .unwrap_or(self.position_ticks)
            .max(0);
        self.is_played = change.played.unwrap_or(self.is_played);
        self.play_count = change.play_count.unwrap_or(self.play_count).max(0);
        self.hidden_from_resume = change.hidden_from_resume.unwrap_or(self.hidden_from_resume);
        self.last_played_at = change.last_played_date.or(self.last_played_at);
    }

    fn projection(&self, favorite: bool) -> Value {
        json!({
            "PlaybackPositionTicks": self.position_ticks,
            "PlayCount": self.play_count,
            "IsFavorite": favorite,
            "Played": self.is_played,
            "LastPlayedDate": self.last_played_at,
            "PlayedPercentage": if self.duration_ticks > 0 {
                (100.0 * self.position_ticks as f64 / self.duration_ticks as f64).clamp(0.0, 100.0)
            } else { 0.0 }
        })
    }
}

#[async_trait]
impl PlayHistoryRepo for Repositories {
    async fn list_history(&self, user_id: &str, page: Page) -> Result<Vec<PlayHistory>> {
        self.db.list_history(user_id, page).await
    }

    async fn save_history(&self, history: &PlayHistory) -> Result<()> {
        self.db.save_history(history).await
    }
}

#[async_trait]
impl UserDataRepo for Repositories {
    async fn update(
        &self,
        user_id: &str,
        target: &HistoryTarget,
        change: HistoryChange,
    ) -> Result<Value> {
        self.mutate_history(user_id, target, change, None)
            .await
            .map_err(storage)
    }

    async fn record_progress(
        &self,
        user_id: &str,
        target: &HistoryTarget,
        progress: ProgressUpdate,
    ) -> Result<Value> {
        self.mutate_history(user_id, target, HistoryChange::default(), Some(progress))
            .await
            .map_err(storage)
    }
}

impl Repositories {
    async fn mutate_history(
        &self,
        user_id: &str,
        target: &HistoryTarget,
        change: HistoryChange,
        progress: Option<ProgressUpdate>,
    ) -> sqlx::Result<Value> {
        let mut tx = self.db.write_pool().begin_with("BEGIN IMMEDIATE").await?;
        let mut history = read_history(&mut tx, user_id, target).await?;
        let favorite = change.is_favorite;
        let history_changed = progress.is_some()
            || change.playback_position_ticks.is_some()
            || change.played.is_some()
            || change.play_count.is_some()
            || change.last_played_date.is_some()
            || change.hidden_from_resume.is_some();
        if history_changed {
            history.apply(change, progress);
            history.last_played_at.get_or_insert_with(Utc::now);
            write_history(&mut tx, user_id, target, &history).await?;
        }
        if let Some(favorite) = favorite {
            write_favorite(&mut tx, user_id, target, favorite).await?;
        }
        let favorite = read_favorite(&mut tx, user_id, target).await?;
        tx.commit().await?;
        Ok(history.projection(favorite))
    }
}

pub(super) async fn userdata(
    pool: &SqlitePool,
    user_id: &str,
    target: &HistoryTarget,
) -> Result<Value> {
    let mut tx = pool.begin().await.map_err(storage)?;
    let history = read_history(&mut tx, user_id, target)
        .await
        .map_err(storage)?;
    let favorite = read_favorite(&mut tx, user_id, target)
        .await
        .map_err(storage)?;
    tx.commit().await.map_err(storage)?;
    Ok(history.projection(favorite))
}

fn coordinates(scope: HistoryScope) -> (i32, i32) {
    match scope {
        HistoryScope::Work => (0, 1),
        HistoryScope::Season(season) => (season, 0),
        HistoryScope::Episode(season, episode) => (season, episode),
    }
}

const IDENTITY: &str = "user_id = ? AND ((tmdb_id IS NOT NULL AND tmdb_id = ? AND media_type = ?)
                                       OR (tmdb_id IS NULL AND work_id = ?))";

async fn read_history(
    conn: &mut SqliteConnection,
    user_id: &str,
    target: &HistoryTarget,
) -> sqlx::Result<History> {
    let (season, episode) = coordinates(target.scope);
    let sql = format!("SELECT position_ticks, duration_ticks, play_count, is_played,
                           hidden_from_resume, last_played_at FROM play_histories WHERE {IDENTITY}
                           AND season_number = ? AND episode_number = ? ORDER BY tmdb_id DESC LIMIT 1");
    Ok(sqlx::query_as(&sql)
        .bind(user_id)
        .bind(target.tmdb_id)
        .bind(&target.media_type)
        .bind(target.work_id)
        .bind(season)
        .bind(episode)
        .fetch_optional(conn)
        .await?
        .unwrap_or_default())
}

async fn write_history(
    conn: &mut SqliteConnection,
    user_id: &str,
    target: &HistoryTarget,
    history: &History,
) -> sqlx::Result<()> {
    let (season, episode) = coordinates(target.scope);
    let sql = format!(
        "DELETE FROM play_histories WHERE {IDENTITY} AND season_number = ? AND episode_number = ?"
    );
    sqlx::query(&sql)
        .bind(user_id)
        .bind(target.tmdb_id)
        .bind(&target.media_type)
        .bind(target.work_id)
        .bind(season)
        .bind(episode)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO play_histories (user_id, work_id, tmdb_id, media_type, season_number, episode_number,
         position_ticks, duration_ticks, last_played_at, play_count, is_played, hidden_from_resume)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(user_id).bind(target.work_id).bind(target.tmdb_id).bind(&target.media_type).bind(season).bind(episode)
    .bind(history.position_ticks).bind(history.duration_ticks).bind(history.last_played_at)
    .bind(history.play_count).bind(history.is_played).bind(history.hidden_from_resume)
    .execute(conn).await?;
    Ok(())
}

async fn read_favorite(
    conn: &mut SqliteConnection,
    user_id: &str,
    target: &HistoryTarget,
) -> sqlx::Result<bool> {
    let sql = format!("SELECT EXISTS (SELECT 1 FROM user_favorites WHERE {IDENTITY})");
    sqlx::query_scalar(&sql)
        .bind(user_id)
        .bind(target.tmdb_id)
        .bind(&target.media_type)
        .bind(target.work_id)
        .fetch_one(conn)
        .await
}

async fn write_favorite(
    conn: &mut SqliteConnection,
    user_id: &str,
    target: &HistoryTarget,
    favorite: bool,
) -> sqlx::Result<()> {
    let sql = format!("DELETE FROM user_favorites WHERE {IDENTITY}");
    sqlx::query(&sql)
        .bind(user_id)
        .bind(target.tmdb_id)
        .bind(&target.media_type)
        .bind(target.work_id)
        .execute(&mut *conn)
        .await?;
    if favorite {
        sqlx::query("INSERT INTO user_favorites (user_id, work_id, tmdb_id, media_type) VALUES (?, ?, ?, ?)")
            .bind(user_id).bind(target.work_id).bind(target.tmdb_id).bind(&target.media_type)
            .execute(conn).await?;
    }
    Ok(())
}
