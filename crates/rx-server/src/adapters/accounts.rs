use super::{storage, Repositories};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Utc;
use ring::pbkdf2::{self, PBKDF2_HMAC_SHA256};
use rx_core::{
    models::{AccessToken, User},
    repo::UserRepo,
    Error, Result,
};
use rx_emby_api::{AccountBackend, AuthenticatedAccount, LoginRequest, LoginResult, PublicUser};
use serde_json::{Map, Value};
use sqlx::{types::Json, SqliteConnection};
use std::net::{IpAddr, Ipv4Addr};
use std::num::NonZeroU32;
use uuid::Uuid;

const MAX_CONFIG_BYTES: usize = 64 * 1024;

#[async_trait]
impl AccountBackend for Repositories {
    async fn login(&self, request: LoginRequest<'_>) -> Result<LoginResult> {
        let ip = request
            .client_ip
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        if self.login_limit.check_key(&ip).is_err() {
            return Ok(LoginResult::RateLimited);
        }
        let Some(user) = self.db.find_user_by_name(request.username).await? else {
            return Ok(LoginResult::InvalidCredentials);
        };
        let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
            .bind(&user.id)
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;
        if user.is_admin && hash.is_empty() {
            return Ok(LoginResult::InvalidCredentials);
        }
        let password = request.password.to_owned();
        let (hash, valid) = tokio::task::spawn_blocking(move || {
            let valid = verify_password(&hash, &password);
            (hash, valid)
        })
        .await
        .map_err(storage)?;
        if !valid {
            return Ok(LoginResult::InvalidCredentials);
        }
        self.rotate_token(user, &hash, request).await
    }

    async fn public_users(&self) -> Result<Vec<PublicUser>> {
        let rows = sqlx::query_as::<_, (String, String, bool)>(
            "SELECT id, username, password_hash <> '' FROM users ORDER BY id",
        )
        .fetch_all(self.db.read_pool())
        .await
        .map_err(storage)?;
        Ok(rows
            .into_iter()
            .map(|(id, name, has_password)| PublicUser {
                id,
                name,
                has_password,
            })
            .collect())
    }

    async fn has_password(&self, user_id: &str) -> Result<bool> {
        sqlx::query_scalar("SELECT password_hash <> '' FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)
    }

    async fn merge_configuration(&self, user_id: &str, fields: Map<String, Value>) -> Result<()> {
        let mut tx = self
            .db
            .write_pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(storage)?;
        let Json(mut config): Json<Map<String, Value>> =
            sqlx::query_scalar("SELECT emby_config FROM users WHERE id = ?")
                .bind(user_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
        config.extend(fields);
        let encoded = serde_json::to_string(&config).map_err(storage)?;
        if encoded.len() > MAX_CONFIG_BYTES {
            return Err(Error::InvalidInput("用户配置超过 64 KiB".into()));
        }
        sqlx::query("UPDATE users SET emby_config = ? WHERE id = ?")
            .bind(encoded)
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        tx.commit().await.map_err(storage)
    }

    async fn bind_anonymous_device(&self, token: &str, device_id: &str) -> Result<()> {
        let outcome = sqlx::query(
            "UPDATE access_tokens SET device_id = ? WHERE token = ?
             AND (device_id IN ('', ?) OR device_id LIKE 'anonymous:%')",
        )
        .bind(device_id)
        .bind(token)
        .bind(device_id)
        .execute(self.db.write_pool())
        .await
        .map_err(storage)?;
        if outcome.rows_affected() == 0 {
            return Err(Error::Conflict("访问令牌已失效或绑定其他设备".into()));
        }
        Ok(())
    }

    async fn touch_token(&self, token: &str) -> Result<()> {
        sqlx::query(
            "UPDATE access_tokens SET last_used_at = ? WHERE token = ? AND last_used_at <= ?",
        )
        .bind(Utc::now())
        .bind(token)
        .bind(Utc::now() - chrono::Duration::minutes(5))
        .execute(self.db.write_pool())
        .await
        .map_err(storage)?;
        Ok(())
    }

    async fn display_preferences(
        &self,
        user_id: &str,
        client: &str,
        id: &str,
    ) -> Result<Option<Value>> {
        let row = sqlx::query_scalar::<_, Json<Value>>(
            "SELECT prefs_json FROM user_display_preferences WHERE user_id = ? AND client = ? AND display_prefs_id = ?",
        )
        .bind(user_id).bind(client).bind(id)
        .fetch_optional(self.db.read_pool()).await.map_err(storage)?;
        Ok(row.map(|prefs| prefs.0))
    }

    async fn save_display_preferences(
        &self,
        user_id: &str,
        client: &str,
        id: &str,
        prefs: &Value,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO user_display_preferences (user_id, client, display_prefs_id, prefs_json)
             VALUES (?, ?, ?, ?) ON CONFLICT (user_id, client, display_prefs_id)
             DO UPDATE SET prefs_json = excluded.prefs_json, updated_at = excluded.updated_at",
        )
        .bind(user_id)
        .bind(client)
        .bind(id)
        .bind(Json(prefs))
        .execute(self.db.write_pool())
        .await
        .map_err(storage)?;
        Ok(())
    }
}

impl Repositories {
    async fn rotate_token(
        &self,
        user: User,
        hash: &str,
        request: LoginRequest<'_>,
    ) -> Result<LoginResult> {
        let mut tx = self
            .db
            .write_pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(storage)?;
        let current: Option<String> =
            sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
                .bind(&user.id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?;
        if current.as_deref() != Some(hash) {
            return Ok(LoginResult::InvalidCredentials);
        }
        let access = AccessToken {
            token: Uuid::new_v4().simple().to_string(),
            user_id: user.id.clone(),
            device_id: request.device_id.into(),
            device_name: request.device_name.into(),
            client_name: request.client_name.into(),
            last_used_at: Utc::now(),
        };
        let revoked_tokens = if access.device_id.is_empty() {
            Vec::new()
        } else {
            sqlx::query_scalar(
                "DELETE FROM access_tokens WHERE user_id = ? AND device_id = ? RETURNING token",
            )
            .bind(&user.id)
            .bind(&access.device_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(storage)?
        };
        insert_token(&mut tx, &access).await.map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        Ok(LoginResult::Accepted(Box::new(AuthenticatedAccount {
            user,
            access,
            revoked_tokens,
        })))
    }

    pub async fn create_admin(&self, username: &str, password: String) -> Result<()> {
        if username.trim().is_empty() || password.is_empty() {
            return Err(Error::InvalidInput("用户名和密码不能为空".into()));
        }
        let hash = tokio::task::spawn_blocking(move || encode_password(&password))
            .await
            .map_err(storage)?;
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, is_admin) VALUES (?, ?, ?, 1)",
        )
        .bind(Uuid::new_v4().simple().to_string())
        .bind(username)
        .bind(hash)
        .execute(self.db.write_pool())
        .await
        .map_err(storage)?;
        Ok(())
    }
}

async fn insert_token(conn: &mut SqliteConnection, token: &AccessToken) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO access_tokens (token, user_id, device_id, device_name, client_name, last_used_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&token.token).bind(&token.user_id).bind(&token.device_id)
    .bind(&token.device_name).bind(&token.client_name).bind(token.last_used_at)
    .execute(conn).await?;
    Ok(())
}

fn encode_password(password: &str) -> String {
    let salt = Uuid::new_v4();
    let rounds = NonZeroU32::new(600_000).expect("固定 PBKDF2 迭代次数");
    let mut digest = [0; 32];
    pbkdf2::derive(
        PBKDF2_HMAC_SHA256,
        rounds,
        salt.as_bytes(),
        password.as_bytes(),
        &mut digest,
    );
    format!(
        "$pbkdf2-sha256${rounds}${}${}",
        STANDARD.encode(salt.as_bytes()),
        STANDARD.encode(digest)
    )
}

fn verify_password(stored: &str, password: &str) -> bool {
    if stored.is_empty() {
        return password.is_empty();
    }
    let mut parts = stored.split('$');
    let (Some(""), Some("pbkdf2-sha256"), Some(rounds), Some(salt), Some(digest), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    let (Ok(rounds), Ok(salt), Ok(digest)) = (
        rounds.parse::<NonZeroU32>(),
        STANDARD.decode(salt),
        STANDARD.decode(digest),
    ) else {
        return false;
    };
    (100_000..=2_000_000).contains(&rounds.get())
        && digest.len() == 32
        && pbkdf2::verify(
            PBKDF2_HMAC_SHA256,
            rounds,
            &salt,
            password.as_bytes(),
            &digest,
        )
        .is_ok()
}
