use super::{bad_request, begin_write, decode_rows, internal, ok, AdminResult, AdminState};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{digest, pbkdf2};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{types::Json as DbJson, SqliteConnection};
use std::num::NonZeroU32;
use uuid::Uuid;

pub(super) fn router() -> Router<AdminState> {
    Router::new()
        .route("/users", get(list).post(save))
        .route("/users/:uid", delete(remove))
        .route("/tokens/:token", delete(revoke))
}

async fn list(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let pool = state.repos.db.read_pool();
    let users = sqlx::query_scalar(
        "SELECT json_object('id', u.id, 'username', u.username, 'created_at', u.created_at,
         'is_admin', json(iif(u.is_admin, 'true', 'false')), 'can_download', json(iif(u.can_download, 'true', 'false')),
         'has_password', json(iif(u.password_hash <> '', 'true', 'false')),
         'allowed_categories', json(u.allowed_categories),
         'hidden_views', json((SELECT json_group_array(view_id) FROM user_hidden_views WHERE user_id = u.id)))
         FROM users u ORDER BY u.created_at, u.id",
    ).fetch_all(pool).await.map_err(internal)?;
    let tokens = sqlx::query_scalar(
        "SELECT json_object('token', a.token, 'user_id', a.user_id, 'username', u.username,
         'device_id', a.device_id, 'device_name', a.device_name, 'client_name', a.client_name,
         'last_used_at', a.last_used_at) FROM access_tokens a JOIN users u ON u.id = a.user_id
         ORDER BY a.last_used_at DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(internal)?;
    let mut tokens = decode_rows(tokens)?;
    for token in &mut tokens {
        if let Some(raw) = token
            .as_object_mut()
            .and_then(|entry| entry.remove("token"))
        {
            let raw = raw.as_str().unwrap_or_default();
            token["token_id"] = json!(token_id(raw));
            token["token_preview"] = json!(format!("{}…", raw.chars().take(8).collect::<String>()));
        }
    }
    let users = decode_rows(users)?;
    let sessions: Vec<_> = users
        .iter()
        .filter_map(|user| {
            let id = user["id"].as_str()?;
            state
                .emby
                .session_hub
                .has_user_connections(id)
                .then(|| json!({"session_id": id, "user_id": id, "username": user["username"]}))
        })
        .collect();
    Ok(Json(
        json!({"users": users, "tokens": tokens, "sessions": sessions, "active_sessions": sessions}),
    ))
}

#[derive(Deserialize)]
struct SaveUser {
    id: Option<String>,
    username: String,
    password: Option<String>,
    #[serde(default)]
    is_admin: bool,
    can_download: Option<bool>,
    allowed_categories: Option<Vec<String>>,
    hidden_views: Option<Vec<String>>,
}

async fn save(
    State(state): State<AdminState>,
    Json(body): Json<SaveUser>,
) -> AdminResult<Json<Value>> {
    let username = body.username.trim();
    let editing = body.id.as_deref().filter(|id| !id.is_empty());
    if username.is_empty()
        || body.password.as_deref() == Some("")
        || (editing.is_none() && body.is_admin && body.password.is_none())
    {
        return Err(bad_request("请输入用户名，并为新管理员设置密码"));
    }
    let hash = match body.password {
        Some(password) => Some(
            tokio::task::spawn_blocking(move || encode_password(&password))
                .await
                .map_err(internal)?,
        ),
        None => None,
    };
    let id = editing.map_or_else(|| Uuid::new_v4().simple().to_string(), str::to_owned);
    let mut tx = begin_write(&state).await?;
    let previous_role: Option<bool> = if editing.is_some() {
        sqlx::query_scalar("SELECT is_admin FROM users WHERE id = ?")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?
    } else {
        None
    };
    if !body.is_admin && editing.is_some() {
        ensure_admin_remains(&mut tx, &id).await?;
    }
    let updated = if editing.is_some() {
        sqlx::query(
            "UPDATE users SET username = ?, password_hash = coalesce(?, password_hash), is_admin = ?,
             can_download = coalesce(?, can_download), allowed_categories = coalesce(?, allowed_categories)
             WHERE id = ? AND (NOT ? OR coalesce(?, password_hash) <> '')",
        ).bind(username).bind(&hash).bind(body.is_admin).bind(body.can_download)
            .bind(body.allowed_categories.map(DbJson)).bind(&id).bind(body.is_admin).bind(&hash)
            .execute(&mut *tx).await
    } else {
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, is_admin, can_download, allowed_categories)
             VALUES (?, ?, ?, ?, ?, ?)",
        ).bind(&id).bind(username).bind(hash.as_deref().unwrap_or_default()).bind(body.is_admin)
            .bind(body.can_download.unwrap_or(true))
            .bind(DbJson(body.allowed_categories.unwrap_or_else(|| vec!["*".into()])))
            .execute(&mut *tx).await
    }.map_err(user_write_error)?;
    if updated.rows_affected() == 0 {
        return Err(bad_request("用户不存在，或管理员尚未设置密码"));
    }
    if let Some(views) = body.hidden_views {
        replace_hidden_views(&mut tx, &id, views).await?;
    }
    let revoked = if previous_role.is_some_and(|role| hash.is_some() || role != body.is_admin) {
        sqlx::query_scalar("DELETE FROM access_tokens WHERE user_id = ? RETURNING token")
            .bind(&id)
            .fetch_all(&mut *tx)
            .await
            .map_err(internal)?
    } else {
        vec![]
    };
    tx.commit().await.map_err(internal)?;
    state.emby.disconnect_tokens(&revoked).await;
    Ok(Json(
        json!({"status": "ok", "id": id, "message": "用户已保存"}),
    ))
}

async fn replace_hidden_views(
    conn: &mut SqliteConnection,
    id: &str,
    views: Vec<String>,
) -> AdminResult<()> {
    sqlx::query("DELETE FROM user_hidden_views WHERE user_id = ?")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(internal)?;
    sqlx::query("INSERT OR IGNORE INTO user_hidden_views (user_id, view_id) SELECT ?, value FROM json_each(?)")
        .bind(id).bind(DbJson(views)).execute(conn).await.map_err(internal)?;
    Ok(())
}

async fn ensure_admin_remains(conn: &mut SqliteConnection, id: &str) -> AdminResult<()> {
    let last_admin: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ? AND is_admin)
         AND NOT EXISTS (SELECT 1 FROM users WHERE id <> ? AND is_admin)",
    )
    .bind(id)
    .bind(id)
    .fetch_one(conn)
    .await
    .map_err(internal)?;
    if last_admin {
        return Err((StatusCode::CONFLICT, "至少保留一个管理员".into()));
    }
    Ok(())
}

async fn remove(
    State(state): State<AdminState>,
    Path(id): Path<String>,
) -> AdminResult<Json<Value>> {
    let mut tx = begin_write(&state).await?;
    ensure_admin_remains(&mut tx, &id).await?;
    let tokens: Vec<String> =
        sqlx::query_scalar("SELECT token FROM access_tokens WHERE user_id = ?")
            .bind(&id)
            .fetch_all(&mut *tx)
            .await
            .map_err(internal)?;
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    state.emby.disconnect_tokens(&tokens).await;
    Ok(ok())
}

async fn revoke(
    State(state): State<AdminState>,
    Path(id): Path<String>,
) -> AdminResult<Json<Value>> {
    let mut tx = begin_write(&state).await?;
    let tokens: Vec<String> = sqlx::query_scalar("SELECT token FROM access_tokens")
        .fetch_all(&mut *tx)
        .await
        .map_err(internal)?;
    let token = tokens
        .into_iter()
        .find(|token| token_id(token) == id)
        .ok_or_else(|| bad_request("令牌不存在"))?;
    sqlx::query("DELETE FROM access_tokens WHERE token = ?")
        .bind(&token)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    state.emby.disconnect_tokens(&[token]).await;
    Ok(ok())
}

fn user_write_error(error: sqlx::Error) -> (StatusCode, String) {
    if error
        .as_database_error()
        .is_some_and(|error| error.is_unique_violation())
    {
        return (StatusCode::CONFLICT, "用户名已存在".into());
    }
    internal(error)
}

fn token_id(token: &str) -> String {
    digest::digest(&digest::SHA256, token.as_bytes())
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn encode_password(password: &str) -> String {
    // 账号仓储按这个格式验证从管理后台写入的密码。
    let salt = Uuid::new_v4();
    let rounds = NonZeroU32::new(600_000).expect("固定 PBKDF2 迭代次数");
    let mut digest = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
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
