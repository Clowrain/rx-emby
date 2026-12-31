use async_trait::async_trait;
use rx_core::{
    models::{AccessToken, PlayHistory, User},
    repo::{ConfigRepo, Page, PlayHistoryRepo, UserRepo},
    Result,
};
use sqlx::{sqlite::SqliteRow, types::Json, Row};

use crate::{repository_error, SqliteDatabase};

const SELECT_USERS: &str =
    "SELECT id, username, is_admin, allowed_categories, can_download, emby_config FROM users";

#[async_trait]
impl UserRepo for SqliteDatabase {
    async fn get_user(&self, id: &str) -> Result<Option<User>> {
        sqlx::query(&format!("{SELECT_USERS} WHERE id = ?"))
            .bind(id)
            .try_map(decode_user)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn find_user_by_name(&self, username: &str) -> Result<Option<User>> {
        sqlx::query(&format!("{SELECT_USERS} WHERE username = ?"))
            .bind(username)
            .try_map(decode_user)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn get_access_token(&self, token: &str) -> Result<Option<AccessToken>> {
        sqlx::query(
            "SELECT token, user_id, device_id, device_name, client_name, last_used_at
             FROM access_tokens WHERE token = ?",
        )
        .bind(token)
        .try_map(|row: SqliteRow| {
            Ok(AccessToken {
                token: row.try_get("token")?,
                user_id: row.try_get("user_id")?,
                device_id: row.try_get("device_id")?,
                device_name: row.try_get("device_name")?,
                client_name: row.try_get("client_name")?,
                last_used_at: row.try_get("last_used_at")?,
            })
        })
        .fetch_optional(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn save_access_token(&self, token: &AccessToken) -> Result<()> {
        sqlx::query(
            "INSERT INTO access_tokens (token, user_id, device_id, device_name, client_name, last_used_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (token) DO UPDATE SET
                 user_id = excluded.user_id, device_id = excluded.device_id,
                 device_name = excluded.device_name, client_name = excluded.client_name,
                 last_used_at = excluded.last_used_at",
        )
        .bind(&token.token)
        .bind(&token.user_id)
        .bind(&token.device_id)
        .bind(&token.device_name)
        .bind(&token.client_name)
        .bind(token.last_used_at)
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        Ok(())
    }

    async fn revoke_access_token(&self, token: &str) -> Result<()> {
        sqlx::query("DELETE FROM access_tokens WHERE token = ?")
            .bind(token)
            .execute(self.write_pool())
            .await
            .map_err(repository_error)?;
        Ok(())
    }
}

#[async_trait]
impl PlayHistoryRepo for SqliteDatabase {
    async fn list_history(&self, user_id: &str, page: Page) -> Result<Vec<PlayHistory>> {
        sqlx::query(
            "SELECT user_id, work_id, tmdb_id, media_type, season_number, episode_number,
                    position_ticks, duration_ticks, last_played_at, play_count, is_played,
                    hidden_from_resume
             FROM play_histories WHERE user_id = ?
             ORDER BY last_played_at DESC, id DESC LIMIT ? OFFSET ?",
        )
        .bind(user_id)
        .bind(i64::from(page.limit))
        .bind(i64::from(page.offset))
        .try_map(decode_history)
        .fetch_all(self.read_pool())
        .await
        .map_err(repository_error)
    }

    async fn save_history(&self, history: &PlayHistory) -> Result<()> {
        let identity = if history.tmdb_id.is_some() {
            "(user_id, tmdb_id, media_type, season_number, episode_number) WHERE tmdb_id IS NOT NULL"
        } else {
            "(user_id, work_id, season_number, episode_number) WHERE tmdb_id IS NULL AND work_id IS NOT NULL"
        };
        let sql = format!(
            "INSERT INTO play_histories
                 (user_id, work_id, tmdb_id, media_type, season_number, episode_number,
                  position_ticks, duration_ticks, last_played_at, play_count, is_played, hidden_from_resume)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT {identity} DO UPDATE SET
                 work_id = excluded.work_id, media_type = excluded.media_type,
                 position_ticks = excluded.position_ticks, duration_ticks = excluded.duration_ticks,
                 last_played_at = excluded.last_played_at, play_count = excluded.play_count,
                 is_played = excluded.is_played, hidden_from_resume = excluded.hidden_from_resume"
        );
        sqlx::query(&sql)
            .bind(&history.user_id)
            .bind(history.work_id)
            .bind(history.tmdb_id)
            .bind(&history.media_type)
            .bind(history.season_number)
            .bind(history.episode_number)
            .bind(history.position_ticks)
            .bind(history.duration_ticks)
            .bind(history.last_played_at)
            .bind(history.play_count)
            .bind(history.is_played)
            .bind(history.hidden_from_resume)
            .execute(self.write_pool())
            .await
            .map_err(repository_error)?;
        Ok(())
    }
}

#[async_trait]
impl ConfigRepo for SqliteDatabase {
    async fn get_config(&self, key: &str) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT config_value FROM system_configs WHERE config_key = ?")
            .bind(key)
            .fetch_optional(self.read_pool())
            .await
            .map_err(repository_error)
    }

    async fn set_config(&self, key: &str, value: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO system_configs (config_key, config_value) VALUES (?, ?)
             ON CONFLICT (config_key) DO UPDATE SET
                 config_value = excluded.config_value, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(value)
        .execute(self.write_pool())
        .await
        .map_err(repository_error)?;
        Ok(())
    }
}

fn decode_user(row: SqliteRow) -> sqlx::Result<User> {
    Ok(User {
        id: row.try_get("id")?,
        username: row.try_get("username")?,
        is_admin: row.try_get("is_admin")?,
        allowed_categories: row.try_get::<Json<_>, _>("allowed_categories")?.0,
        can_download: row.try_get("can_download")?,
        emby_config: row.try_get::<Json<_>, _>("emby_config")?.0,
    })
}

fn decode_history(row: SqliteRow) -> sqlx::Result<PlayHistory> {
    Ok(PlayHistory {
        user_id: row.try_get("user_id")?,
        work_id: row.try_get("work_id")?,
        tmdb_id: row.try_get("tmdb_id")?,
        media_type: row.try_get("media_type")?,
        season_number: row.try_get("season_number")?,
        episode_number: row.try_get("episode_number")?,
        position_ticks: row.try_get("position_ticks")?,
        duration_ticks: row.try_get("duration_ticks")?,
        last_played_at: row.try_get("last_played_at")?,
        play_count: row.try_get("play_count")?,
        is_played: row.try_get("is_played")?,
        hidden_from_resume: row.try_get("hidden_from_resume")?,
    })
}
