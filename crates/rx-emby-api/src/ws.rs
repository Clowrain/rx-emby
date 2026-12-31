use crate::{
    auth::{authenticate, Identity},
    playback::user_agent,
    repository,
    sessions::{active_sessions, report_playback, ReportKind, SessionReportPayload},
    ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
};
use rx_core::session_hub::{HubEvent, HubEventKind};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    hash::{Hash, Hasher},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{self, Instant},
};

const WS_PING_INTERVAL: Duration = Duration::from_secs(30);
const WS_IDLE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Deserialize, Default)]
pub(crate) struct WsQuery {
    api_key: Option<String>,
    device_id: Option<String>,
}

fn validated_device_id(
    requested: Option<&str>,
    registered: Option<&str>,
    token: &str,
) -> Result<String, (StatusCode, String)> {
    let valid = |id: &str| {
        !id.is_empty()
            && id.chars().count() <= 128
            && !id
                .chars()
                .any(|c| c.is_control() || matches!(c, ',' | '"' | '\\'))
    };
    if requested.is_some_and(|id| !valid(id)) {
        return Err((StatusCode::BAD_REQUEST, "设备标识无效".into()));
    }
    let registered = registered.filter(|id| valid(id));
    let registered_is_anonymous = registered.is_some_and(|id| id.starts_with("anonymous:"));
    if matches!((requested, registered), (Some(a), Some(b)) if a != b && !registered_is_anonymous) {
        return Err((StatusCode::FORBIDDEN, "设备标识与登录令牌不匹配".into()));
    }
    Ok(registered
        .filter(|_| !registered_is_anonymous)
        .or(requested)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            token.hash(&mut hasher);
            format!("token-device:{:016x}", hasher.finish())
        }))
}
fn authenticated_report(
    mut data: Value,
    user_id: &str,
    token: &str,
    is_admin: bool,
) -> Result<SessionReportPayload, serde_json::Error> {
    // 令牌始终来自握手；只有管理员可在报告中指定目标用户。
    if let Some(fields) = data.as_object_mut() {
        let requested_user = ["UserId", "userId"]
            .iter()
            .find_map(|key| fields.get(*key).and_then(Value::as_str).map(str::to_owned));
        for key in [
            "UserId",
            "userId",
            "api_key",
            "ApiKey",
            "X-Emby-Token",
            "x-emby-token",
        ] {
            fields.remove(key);
        }
        fields.insert(
            "UserId".into(),
            json!(if is_admin {
                requested_user.as_deref().unwrap_or(user_id)
            } else {
                user_id
            }),
        );

        fields.insert("api_key".into(), json!(token));
    }
    serde_json::from_value(data)
}

pub(crate) async fn emby_websocket(
    ws: WebSocketUpgrade,
    State(state): State<Arc<EmbyApiState>>,
    headers: HeaderMap,
    EmbyQuery(query): EmbyQuery<WsQuery>,
) -> ApiResult<Response> {
    let mut identity = authenticate(&state, &headers, query.api_key.as_deref()).await?;
    let device_id = validated_device_id(
        query.device_id.as_deref(),
        Some(&identity.access.device_id),
        &identity.access.token,
    )?;
    if identity.access.device_id.is_empty() || identity.access.device_id.starts_with("anonymous:") {
        state
            .accounts
            .bind_anonymous_device(&identity.access.token, &device_id)
            .await
            .map_err(repository)?;
        identity.access.device_id = device_id;
    }
    let ua = user_agent(&headers).to_owned();
    Ok(ws.on_upgrade(move |socket| socket_connection(socket, state, identity, ua)))
}

type ReportMessage = (ReportKind, Value);

async fn report_worker(
    state: Arc<EmbyApiState>,
    identity: Identity,
    ua: String,
    mut messages: mpsc::Receiver<ReportMessage>,
) {
    while let Some((kind, data)) = messages.recv().await {
        let report = match authenticated_report(
            data,
            &identity.user.id,
            &identity.access.token,
            identity.user.is_admin,
        ) {
            Ok(report) => report,
            Err(error) => {
                tracing::debug!(%error, "WebSocket 播放状态格式无效");
                continue;
            }
        };
        let caller = Identity {
            user: identity.user.clone(),
            access: identity.access.clone(),
        };
        if let Err((status, _)) = report_playback(&state, caller, kind, report, &ua).await {
            tracing::debug!(%status, "WebSocket 播放状态未保存");
        }
    }
}

async fn socket_connection(
    mut socket: WebSocket,
    state: Arc<EmbyApiState>,
    identity: Identity,
    ua: String,
) {
    let user = &identity.user;
    let (connection_id, events, revoked) = state.session_hub.register_with_role(
        identity.access.token.clone(),
        user.id.clone(),
        user.is_admin,
    );
    let (reports, incoming) = mpsc::channel(64);
    let caller = Identity {
        user: user.clone(),
        access: identity.access.clone(),
    };
    let mut worker = tokio::spawn(report_worker(state.clone(), caller, ua, incoming));
    let mut connection = Connection {
        state: &state,
        identity: &identity,
        reports,
        events,
        subscribed: false,
    };
    tokio::select! {
        biased;
        _ = state.shutdown.cancelled() => {},
        _ = revoked.cancelled() => {},
        _ = connection.run(&mut socket) => {},
    }
    drop(connection);
    if time::timeout(Duration::from_secs(1), &mut worker)
        .await
        .is_err()
    {
        worker.abort();
    }
    state.session_hub.unregister(&connection_id);
    let _ = time::timeout(Duration::from_secs(1), socket.send(Message::Close(None))).await;
}

struct Connection<'a> {
    state: &'a EmbyApiState,
    identity: &'a Identity,
    reports: mpsc::Sender<ReportMessage>,
    events: mpsc::Receiver<HubEvent>,
    subscribed: bool,
}

impl Connection<'_> {
    async fn run(&mut self, socket: &mut WebSocket) {
        if !send(socket, json_message("ForceKeepAlive", json!(60))).await {
            return;
        }
        let mut last_seen = Instant::now();
        let mut ticks = time::interval_at(last_seen + WS_PING_INTERVAL, WS_PING_INTERVAL);
        ticks.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = ticks.tick() => {
                    if last_seen.elapsed() >= WS_IDLE_TIMEOUT || !send(socket, Message::Ping(Vec::new())).await {
                        break;
                    }
                }
                event = self.events.recv() => {
                    let Some(event) = event else { break; };
                    if (self.subscribed || event.kind != HubEventKind::Sessions)
                        && !send(socket, Message::Text(event.message)).await {
                        break;
                    }
                }
                incoming = socket.recv() => {
                    let Some(Ok(incoming)) = incoming else { break; };
                    last_seen = Instant::now();
                    if !self.receive(socket, incoming).await {
                        break;
                    }
                }
            }
        }
    }

    async fn receive(&mut self, socket: &mut WebSocket, message: Message) -> bool {
        match message {
            Message::Text(text) => self.receive_text(socket, &text).await,
            Message::Ping(bytes) => send(socket, Message::Pong(bytes)).await,
            Message::Close(_) => false,
            _ => true,
        }
    }

    async fn receive_text(&mut self, socket: &mut WebSocket, text: &str) -> bool {
        let Ok(request) = serde_json::from_str::<Value>(text) else {
            return true;
        };
        let kind = match request["MessageType"].as_str() {
            Some("KeepAlive") => {
                return send(
                    socket,
                    Message::Text(json!({"MessageType": "KeepAlive"}).to_string()),
                )
                .await
            }
            Some("SessionsStart") => {
                self.subscribed = true;
                let user = &self.identity.user;
                let scope = (!user.is_admin).then_some(user.id.as_str());
                return send(
                    socket,
                    json_message("Sessions", active_sessions(self.state, scope)),
                )
                .await;
            }
            Some("SessionsStop") => {
                self.subscribed = false;
                return true;
            }
            Some("ReportPlaybackStart") => ReportKind::Start,
            Some("ReportPlaybackProgress") => ReportKind::Progress,
            Some("ReportPlaybackStopped") => ReportKind::Stop,
            _ => return true,
        };
        if let Some(data) = request.get("Data") {
            return self.reports.send((kind, data.clone())).await.is_ok();
        }
        true
    }
}

fn json_message(kind: &str, data: Value) -> Message {
    Message::Text(json!({"MessageType": kind, "Data": data}).to_string())
}

async fn send(socket: &mut WebSocket, message: Message) -> bool {
    matches!(
        time::timeout(Duration::from_secs(10), socket.send(message)).await,
        Ok(Ok(()))
    )
}
