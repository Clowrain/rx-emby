mod assets;
mod auth;
mod funnel;
mod ingest;
mod media;
mod p115;
mod recognizer;
mod staging;
mod system;
mod users;
mod virtual_libraries;

use self::auth::{authenticate, login, logout, me};
use crate::{AdminApiState, AdminError, AdminErrorKind, AdminResult};
use axum::{
    extract::State,
    middleware,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};

pub fn router(state: AdminApiState) -> Router {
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
        .merge(assets::router())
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

async fn health(State(state): State<AdminApiState>) -> AdminResult<Json<Value>> {
    state.system.check_health().await?;
    Ok(Json(json!({"status": "ok"})))
}

async fn scrape_unavailable() -> AdminResult<Json<Value>> {
    Err(unavailable("当前版本尚未接入外部元数据刮削"))
}

fn unavailable(message: &str) -> AdminError {
    AdminError(AdminErrorKind::Unavailable, message.into())
}
