mod configuration;
mod identity;

pub(crate) use configuration::post_user_configuration;
pub(crate) use identity::{
    authenticate, extract_emby_token, parse_emby_client_identity, scoped_user, target_user,
    AuthQuery, Identity,
};

use crate::{invalid, repository, ApiResult, EmbyApiState, EmbyQuery, LoginRequest, LoginResult};
use axum::{
    extract::{ConnectInfo, Path, State},
    http::{header, HeaderMap, StatusCode},
    Json,
};
use rx_core::models::User;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{net::SocketAddr, sync::Arc};

#[derive(Deserialize)]
pub(crate) struct AuthReq {
    #[serde(rename = "Username")]
    username: String,
    #[serde(rename = "Pw", default)]
    password: String,
}

pub(crate) async fn authenticate_by_name(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    Json(payload): Json<AuthReq>,
) -> ApiResult<Json<Value>> {
    let username = payload.username.trim();
    if username.is_empty() {
        return Err(invalid("请输入用户名"));
    }
    let (device_id, device_name, client_name) = parse_emby_client_identity(&headers);
    let request = LoginRequest {
        username,
        password: &payload.password,
        client_ip: client_ip(&headers, peer.map(|ConnectInfo(address)| address)),
        device_id: &device_id,
        device_name: &device_name,
        client_name: &client_name,
    };
    let (user, access, revoked) = match state.accounts.login(request).await.map_err(repository)? {
        LoginResult::Accepted(account) => (account.user, account.access, account.revoked_tokens),
        LoginResult::InvalidCredentials => {
            return Err((StatusCode::UNAUTHORIZED, "用户名或密码错误".into()));
        }
        LoginResult::RateLimited => {
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                "登录失败次数过多，请稍后重试".into(),
            ));
        }
    };
    state.disconnect_tokens(&revoked).await;
    Ok(Json(json!({
        "User": user_json(&state, &user),
        "SessionInfo": {
            "Id": format!("{}:{}", access.device_id, user.id),
            "UserId": user.id, "UserName": user.username, "Client": access.client_name,
            "DeviceId": access.device_id, "DeviceName": access.device_name,
            "SupportsRemoteControl": true
        },
        "AccessToken": access.token,
        "ServerId": state.config.server_id
    })))
}

fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> Option<std::net::IpAddr> {
    let peer = peer?.ip();
    if !peer.is_loopback() {
        return Some(peer);
    }
    ["x-real-ip", "x-forwarded-for"]
        .into_iter()
        .filter_map(|name| headers.get(name)?.to_str().ok()?.split(',').next())
        .find_map(|address| address.trim().parse().ok())
        .or(Some(peer))
}

fn user_json(state: &EmbyApiState, user: &User) -> Value {
    json!({
        "Id": user.id, "Name": user.username, "ServerId": state.config.server_id,
        "Policy": configuration::user_policy(user.is_admin, user.can_download),
        "Configuration": configuration::user_configuration(&user.emby_config)
    })
}

fn add_password_fields(user: &mut Value, has_password: bool) {
    user["HasPassword"] = json!(has_password);
    user["HasConfiguredPassword"] = json!(has_password);
    user["EnableAutoLogin"] = json!(!has_password);
    user["PrimaryImageTag"] = json!("default-user-avatar-v1");
}

pub(crate) async fn get_public_users(
    State(state): State<Arc<EmbyApiState>>,
) -> ApiResult<Json<Vec<Value>>> {
    let users = state.accounts.public_users().await.map_err(repository)?;
    Ok(Json(
        users
            .into_iter()
            .map(|user| {
                let mut fields =
                    json!({"Id": user.id, "Name": user.name, "ServerId": state.config.server_id});
                add_password_fields(&mut fields, user.has_password);
                fields
            })
            .collect(),
    ))
}

pub(crate) async fn get_user_info(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<Json<Value>> {
    let user = scoped_user(&state, &headers, &query, Some(&user_id)).await?;
    let mut fields = user_json(&state, &user);
    add_password_fields(
        &mut fields,
        state
            .accounts
            .has_password(&user.id)
            .await
            .map_err(repository)?,
    );
    Ok(Json(fields))
}

pub(crate) async fn system_ping() -> &'static str {
    "Emby Server"
}

fn local_address(headers: &HeaderMap) -> String {
    headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .filter(|host| !host.is_empty() && !host.contains(['@', '/', '\\']))
        .map(|host| format!("http://{host}"))
        .unwrap_or_else(|| "http://127.0.0.1:8096".into())
}

fn server_info(state: &EmbyApiState, headers: &HeaderMap) -> Value {
    json!({
        "Id": state.config.server_id, "ServerName": state.config.server_name,
        "Version": "4.8.8.0", "OperatingSystem": std::env::consts::OS,
        "LocalAddress": local_address(headers)
    })
}

pub(crate) async fn system_info_public(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
) -> Json<Value> {
    Json(server_info(&state, &headers))
}

pub(crate) async fn system_info(
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<AuthQuery>,
) -> ApiResult<Json<Value>> {
    authenticate(&state, &headers, query.api_key.as_deref()).await?;
    let mut server = server_info(&state, &headers);
    if let Some(fields) = server.as_object_mut() {
        fields.extend([
            ("HasPendingRestart".into(), json!(false)),
            (
                "IsShuttingDown".into(),
                json!(state.shutdown.is_cancelled()),
            ),
            ("SupportsLibraryMonitor".into(), json!(true)),
            ("WebSocketPortNumber".into(), json!(8096)),
            ("CanSelfRestart".into(), json!(false)),
            ("CanLaunchWebBrowser".into(), json!(false)),
            ("SupportsAutoRunAtStartup".into(), json!(false)),
            ("HasUpdateAvailable".into(), json!(false)),
            ("EncoderLocationType".into(), json!("System")),
        ]);
    }
    Ok(Json(server))
}
