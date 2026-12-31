mod ingest;
mod p115;

use crate::{adapters::Repositories, ingest::IngestService, sync_runner::SyncRunner};
use axum::{
    extract::{ConnectInfo, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
    routing::{get, post},
    Json, Router,
};
use rx_core::{
    config::BootstrapFileConfig,
    models::User,
    repo::{Page, UserRepo},
};
use rx_emby_api::{AccountBackend, EmbyApiState, LoginRequest, LoginResult};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::QueryBuilder;
use std::{net::SocketAddr, sync::Arc};

type AdminResult<T> = Result<T, (StatusCode, String)>;

#[derive(Clone)]
struct AdminState {
    repos: Arc<Repositories>,
    sync: Arc<SyncRunner>,
    emby: Arc<EmbyApiState>,
    config: Arc<BootstrapFileConfig>,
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
        ingest,
    };
    Router::new()
        .nest(
            "/api/admin",
            Router::new()
                .route("/health", get(health))
                .route("/overview", get(overview))
                .route("/configs", get(configs))
                .route("/sync/trigger", post(trigger_sync))
                .route("/media", get(media))
                .route("/auth/login", post(login))
                .route("/auth/me", get(me))
                .route("/auth/logout", post(logout))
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

async fn overview(State(state): State<AdminState>, headers: HeaderMap) -> AdminResult<Json<Value>> {
    require_admin(&state, &headers).await?;
    let (works, files, folders): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM media_works), (SELECT count(*) FROM sync_files),
                (SELECT count(*) FROM sync_folders)",
    )
    .fetch_one(state.repos.db.read_pool())
    .await
    .map_err(internal)?;
    Ok(Json(
        json!({"total_works": works, "total_files": files, "total_folders": folders}),
    ))
}

async fn configs(State(state): State<AdminState>, headers: HeaderMap) -> AdminResult<Json<Value>> {
    require_admin(&state, &headers).await?;
    let cfg = &state.config;
    let entries = [
        ("server.bind_addr", json!(cfg.server.bind_addr), "监听地址"),
        (
            "server.server_name",
            json!(cfg.server.server_name),
            "服务器名称",
        ),
        (
            "sync.sync_interval_sec",
            json!(cfg.sync.sync_interval_sec),
            "同步间隔（秒）",
        ),
        (
            "sync.max_lines_limit",
            json!(cfg.sync.max_lines_limit),
            "同步行数上限",
        ),
        (
            "image_cache.cache_dir",
            json!(cfg.image_cache.cache_dir),
            "图片缓存目录",
        ),
        (
            "image_cache.max_size_mb",
            json!(cfg.image_cache.max_size_mb),
            "图片缓存上限（MiB）",
        ),
    ];
    let configs = entries.map(|(key, value, description)| json!({
        "config_key": key, "config_value": value.as_str().map_or_else(|| value.to_string(), str::to_owned),
        "description": description, "value_type": if value.is_number() { "number" } else { "string" },
        "is_readonly": true,
    }));
    Ok(Json(json!({"configs": configs})))
}

async fn trigger_sync(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> AdminResult<Json<Value>> {
    require_admin(&state, &headers).await?;
    state
        .sync
        .trigger()
        .map_err(|error| (StatusCode::CONFLICT, error.to_string()))?;
    Ok(Json(json!({"status": "accepted"})))
}

#[derive(Deserialize)]
struct MediaQuery {
    keyword: Option<String>,
    category: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

async fn media(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Query(query): Query<MediaQuery>,
) -> AdminResult<Json<Value>> {
    require_admin(&state, &headers).await?;
    let page = Page {
        offset: query.offset.unwrap_or_default(),
        limit: query.limit.unwrap_or(50).clamp(1, 200),
    };
    let mut sql = QueryBuilder::new("SELECT id, title, original_title, media_type, category, year, tmdb_id,
                                   poster_path, rating, active_file_count, COUNT(*) OVER () AS total FROM media_works WHERE 1");
    if let Some(category) = query.category.as_deref() {
        sql.push(" AND category = ").push_bind(category);
    }
    if let Some(keyword) = query.keyword.as_deref() {
        sql.push(" AND (instr(lower(title), lower(")
            .push_bind(keyword)
            .push(")) > 0 OR instr(lower(original_title), lower(")
            .push_bind(keyword)
            .push(")) > 0 OR tmdb_id = ")
            .push_bind(keyword.parse::<i32>().ok())
            .push(")");
    }
    sql.push(" ORDER BY id DESC LIMIT ")
        .push_bind(i64::from(page.limit))
        .push(" OFFSET ")
        .push_bind(i64::from(page.offset));
    let rows = sql
        .build_query_as::<MediaRow>()
        .fetch_all(state.repos.db.read_pool())
        .await
        .map_err(internal)?;
    let total = rows.first().map_or(0, |row| row.total);
    Ok(Json(json!({"items": rows, "total": total})))
}

#[derive(serde::Serialize, sqlx::FromRow)]
struct MediaRow {
    id: i64,
    title: String,
    original_title: Option<String>,
    media_type: String,
    category: String,
    year: Option<i32>,
    tmdb_id: Option<i32>,
    poster_path: Option<String>,
    rating: f64,
    active_file_count: i64,
    #[serde(skip)]
    total: i64,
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

async fn me(State(state): State<AdminState>, headers: HeaderMap) -> AdminResult<Json<Value>> {
    let user = require_admin(&state, &headers).await?;
    Ok(Json(json!({"user": user_json(&user)})))
}

async fn logout(State(state): State<AdminState>, headers: HeaderMap) -> AdminResult<Json<Value>> {
    require_admin(&state, &headers).await?;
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
    request: Request,
    next: Next,
) -> AdminResult<Response> {
    require_admin(&state, request.headers()).await?;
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
