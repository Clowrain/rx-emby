mod assets_io;
mod funnel;
mod ingest;
mod media;
mod p115;
mod recognizer;
mod staging;
mod system;
mod users;
mod virtual_libraries;

use crate::{adapters::Repositories, ingest::IngestService, sync_runner::SyncRunner};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use rx_core::{config::BootstrapFileConfig, models::User, repo::UserRepo};
use rx_emby_api::{AccountBackend, EmbyApiState, LoginRequest, LoginResult};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use std::{collections::VecDeque, net::SocketAddr, sync::Arc};

type AdminResult<T> = Result<T, (StatusCode, String)>;

#[derive(Clone)]
struct AdminState {
    repos: Arc<Repositories>,
    sync: Arc<SyncRunner>,
    emby: Arc<EmbyApiState>,
    config: Arc<BootstrapFileConfig>,
    started_at: chrono::DateTime<chrono::Utc>,
    resource_samples: Arc<tokio::sync::Mutex<VecDeque<system::Sample>>>,
    ingest: Arc<IngestService>,
}

pub(crate) fn router(
    repos: Arc<Repositories>,
    sync: Arc<SyncRunner>,
    emby: Arc<EmbyApiState>,
    config: BootstrapFileConfig,
    ingest: Arc<IngestService>,
) -> Router {
    let state = AdminState {
        repos,
        sync,
        emby,
        config: Arc::new(config),
        started_at: chrono::Utc::now(),
        resource_samples: Arc::default(),
        ingest,
    };
    let protected = Router::new()
        .route("/auth/me", get(me))
        .route("/auth/logout", post(logout))
        .merge(system::router())
        .merge(users::router())
        .merge(media::router())
        .merge(staging::router())
        .merge(virtual_libraries::router())
        .merge(funnel::router())
        .merge(recognizer::router())
        .merge(assets_io::router())
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate));

    Router::new()
        .nest(
            "/api/admin",
            protected
                .route("/health", get(health))
                .route("/auth/login", post(login))
                .nest("/p115", p115::router(&state))
                .nest("/ingest", ingest::router(&state)),
        )
        .with_state(state)
}

async fn health(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    sqlx::query("SELECT 1")
        .execute(state.repos.db.read_pool())
        .await
        .map_err(internal)?;
    Ok(Json(json!({"status": "ok"})))
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

async fn login(
    State(state): State<AdminState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(credentials): Json<Credentials>,
) -> AdminResult<Json<Value>> {
    let request = LoginRequest {
        username: &credentials.username,
        password: &credentials.password,
        client_ip: Some(peer.ip()),
        device_id: "rx-admin",
        device_name: "Web",
        client_name: "RX-Emby Admin",
    };
    match state.repos.login(request).await.map_err(internal)? {
        LoginResult::Accepted(account) if account.user.is_admin => {
            state.emby.disconnect_tokens(&account.revoked_tokens).await;
            Ok(Json(
                json!({"token": account.access.token, "user": user_json(&account.user)}),
            ))
        }
        LoginResult::Accepted(account) => {
            state
                .repos
                .db
                .revoke_access_token(&account.access.token)
                .await
                .map_err(internal)?;
            Err(unauthorized())
        }
        LoginResult::InvalidCredentials => Err(unauthorized()),
        LoginResult::RateLimited => Err((StatusCode::TOO_MANY_REQUESTS, "登录请求过多".into())),
    }
}

async fn me(axum::Extension(user): axum::Extension<User>) -> Json<Value> {
    Json(json!({"user": user_json(&user)}))
}

async fn logout(State(state): State<AdminState>, headers: HeaderMap) -> AdminResult<Json<Value>> {
    let token = bearer(&headers).ok_or_else(unauthorized)?;
    state
        .repos
        .db
        .revoke_access_token(token)
        .await
        .map_err(internal)?;
    state.emby.disconnect_tokens(&[token.to_owned()]).await;
    Ok(Json(json!({"status": "ok"})))
}

async fn authenticate(
    State(state): State<AdminState>,
    mut request: Request,
    next: Next,
) -> AdminResult<Response> {
    let admin = require_admin(&state, request.headers()).await?;
    request.extensions_mut().insert(admin);
    Ok(next.run(request).await)
}

async fn require_admin(state: &AdminState, headers: &HeaderMap) -> AdminResult<User> {
    let token = bearer(headers).ok_or_else(unauthorized)?;
    let access = state
        .repos
        .db
        .get_access_token(token)
        .await
        .map_err(internal)?
        .ok_or_else(unauthorized)?;
    let user = state
        .repos
        .db
        .get_user(&access.user_id)
        .await
        .map_err(internal)?
        .ok_or_else(unauthorized)?;
    if !user.is_admin {
        return Err((StatusCode::FORBIDDEN, "仅管理员可访问".into()));
    }
    Ok(user)
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("Bearer")
        .then_some(token.trim())
}

fn user_json(user: &User) -> Value {
    json!({"id": user.id, "username": user.username, "is_admin": user.is_admin})
}

fn unauthorized() -> (StatusCode, String) {
    (StatusCode::UNAUTHORIZED, "管理员凭据无效".into())
}

fn internal(error: impl std::fmt::Debug) -> (StatusCode, String) {
    tracing::error!(?error, "管理接口操作失败");
    (StatusCode::INTERNAL_SERVER_ERROR, "管理接口操作失败".into())
}

async fn begin_write(state: &AdminState) -> AdminResult<Transaction<'static, Sqlite>> {
    state
        .repos
        .db
        .write_pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(internal)
}

fn bad_request(message: impl Into<String>) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, message.into())
}

fn ok() -> Json<Value> {
    Json(json!({"status": "ok"}))
}

fn unavailable(message: &str) -> (StatusCode, String) {
    (StatusCode::NOT_IMPLEMENTED, message.into())
}

fn decode_json(text: &str) -> AdminResult<Value> {
    serde_json::from_str(text).map_err(internal)
}

fn decode_rows(rows: Vec<String>) -> AdminResult<Vec<Value>> {
    rows.iter().map(|row| decode_json(row)).collect()
}

async fn read_page(
    state: &AdminState,
    mut sql: sqlx::QueryBuilder<'_, Sqlite>,
    limit: i64,
    offset: i64,
) -> AdminResult<(Vec<Value>, i64)> {
    sql.push(") SELECT item, total FROM page WHERE position = 1 OR (position > ")
        .push_bind(offset)
        .push(" AND position - ")
        .push_bind(offset)
        .push(" <= ")
        .push_bind(limit)
        .push(") ORDER BY position");
    let rows: Vec<(String, i64)> = sql
        .build_query_as()
        .fetch_all(state.repos.db.read_pool())
        .await
        .map_err(internal)?;
    let total = rows.first().map_or(0, |row| row.1);
    let items = rows
        .into_iter()
        .skip(usize::from(offset > 0))
        .map(|(row, _)| decode_json(&row))
        .collect::<AdminResult<_>>()?;
    Ok((items, total))
}

fn missing_record(message: &str) -> (StatusCode, String) {
    (StatusCode::UNPROCESSABLE_ENTITY, message.into())
}
