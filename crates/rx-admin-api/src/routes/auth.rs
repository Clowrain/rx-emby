use crate::{ports::auth::AdminLogin, AdminApiState, AdminError, AdminErrorKind, AdminResult};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap},
    middleware::Next,
    response::Response,
    Extension, Json,
};
use rx_core::models::User;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;

#[derive(Deserialize)]
pub(super) struct Credentials {
    username: String,
    password: String,
}

pub(super) async fn login(
    State(state): State<AdminApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(credentials): Json<Credentials>,
) -> AdminResult<Json<Value>> {
    match state
        .auth
        .login(&credentials.username, &credentials.password, peer.ip())
        .await?
    {
        AdminLogin::Accepted { token, user } => {
            Ok(Json(json!({"token": token, "user": user_json(&user)})))
        }
        AdminLogin::InvalidCredentials => Err(unauthorized()),
        AdminLogin::RateLimited => Err(AdminError(
            AdminErrorKind::RateLimited,
            "登录请求过多".into(),
        )),
    }
}

pub(super) async fn me(Extension(user): Extension<User>) -> Json<Value> {
    Json(json!({"user": user_json(&user)}))
}

pub(super) async fn logout(
    State(state): State<AdminApiState>,
    headers: HeaderMap,
) -> AdminResult<Json<Value>> {
    let token = bearer(&headers).ok_or_else(unauthorized)?;
    state.auth.logout(token).await?;
    Ok(Json(json!({"status": "ok"})))
}

pub(super) async fn authenticate(
    State(state): State<AdminApiState>,
    mut request: Request,
    next: Next,
) -> AdminResult<Response> {
    let token = bearer(request.headers()).ok_or_else(unauthorized)?;
    let user = state
        .auth
        .user_for_token(token)
        .await?
        .ok_or_else(unauthorized)?;
    if !user.is_admin {
        return Err(AdminError(
            AdminErrorKind::Forbidden,
            "仅管理员可访问".into(),
        ));
    }
    request.extensions_mut().insert(user);
    Ok(next.run(request).await)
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

fn unauthorized() -> AdminError {
    AdminError(AdminErrorKind::Unauthorized, "管理员凭据无效".into())
}
