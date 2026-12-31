use super::{
    lifecycle::broadcast_sessions,
    user_data::{broadcast_user_data, history_target},
    ActiveSession, HistoryScope, HistoryTarget, ProgressUpdate, SessionKey,
};
use crate::{
    auth::{authenticate, parse_emby_client_identity, target_user, Identity},
    playback::{playback_url, user_agent, ItemId},
    repository, ApiResult, EmbyApiState, EmbyQuery,
};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use rx_core::models::{AccessToken, PlaybackSession};
use serde::Deserialize;
use std::{sync::Arc, time::Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReportKind {
    Start,
    Progress,
    Stop,
}

#[derive(serde::Serialize, Deserialize, Default)]
pub(crate) struct SessionReportPayload {
    #[serde(rename = "ItemId", alias = "itemId")]
    item_id: Option<String>,
    #[serde(rename = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(rename = "PlaySessionId", alias = "playSessionId")]
    play_session_id: Option<String>,
    #[serde(rename = "PositionTicks", alias = "positionTicks", default)]
    position_ticks: i64,
    #[serde(rename = "RunTimeTicks", alias = "runTimeTicks", default)]
    run_time_ticks: i64,
    #[serde(
        rename = "api_key",
        alias = "ApiKey",
        alias = "X-Emby-Token",
        alias = "x-emby-token"
    )]
    api_key: Option<String>,
}

fn merge_session_report(
    body: Option<SessionReportPayload>,
    query: &SessionReportPayload,
) -> SessionReportPayload {
    let mut body = body.unwrap_or_default();
    if body.item_id.is_none() {
        body.item_id.clone_from(&query.item_id);
    }
    if body.user_id.is_none() {
        body.user_id.clone_from(&query.user_id);
    }
    if body.play_session_id.is_none() {
        body.play_session_id.clone_from(&query.play_session_id);
    }
    if body.api_key.is_none() {
        body.api_key.clone_from(&query.api_key);
    }
    if body.position_ticks == 0 {
        body.position_ticks = query.position_ticks;
    }
    if body.run_time_ticks == 0 {
        body.run_time_ticks = query.run_time_ticks;
    }
    body
}

macro_rules! report_route {
    ($handler:ident, $kind:ident) => {
        pub(crate) async fn $handler(
            State(state): State<Arc<EmbyApiState>>,
            headers: HeaderMap,
            EmbyQuery(query): EmbyQuery<SessionReportPayload>,
            body: Option<Json<SessionReportPayload>>,
        ) -> ApiResult<StatusCode> {
            let report = merge_session_report(body.map(|Json(report)| report), &query);
            let mut identity = authenticate(&state, &headers, report.api_key.as_deref()).await?;
            if identity.access.device_id.starts_with("anonymous:") {
                let (device, name, client) = parse_emby_client_identity(&headers);
                if !device.starts_with("anonymous:") {
                    identity.access.device_id = device;
                    identity.access.device_name = name;
                    identity.access.client_name = client;
                }
            }
            report_playback(
                &state,
                identity,
                ReportKind::$kind,
                report,
                user_agent(&headers),
            )
            .await?;
            Ok(StatusCode::NO_CONTENT)
        }
    };
}

report_route!(session_playing, Start);
report_route!(session_progress, Progress);
report_route!(session_stopped, Stop);

struct Report<'a> {
    kind: ReportKind,
    item_id: Option<&'a str>,
    target: Option<HistoryTarget>,
    session_id: Option<String>,
    position: i64,
    duration: i64,
    ua: &'a str,
}

pub(crate) async fn report_playback(
    state: &Arc<EmbyApiState>,
    identity: Identity,
    kind: ReportKind,
    payload: SessionReportPayload,
    ua: &str,
) -> ApiResult<()> {
    if payload.item_id.is_none() && kind != ReportKind::Stop {
        return Ok(());
    }
    let user = target_user(state, identity.user, payload.user_id.as_deref()).await?;
    let target = match payload.item_id.as_deref() {
        Some(item) => Some(history_target(state, &user, ItemId::parse(item)?).await?),
        None => None,
    };
    let report = Report {
        kind,
        target,
        item_id: payload.item_id.as_deref(),
        session_id: payload.play_session_id,
        position: payload.position_ticks,
        duration: payload.run_time_ticks.max(0),
        ua,
    };
    let device = (user.id.clone(), identity.access.device_id.clone());
    state
        .sessions
        .writes
        .run(
            device,
            update_session(state, &user.id, &identity.access, report),
        )
        .await
}

async fn update_session(
    state: &Arc<EmbyApiState>,
    user: &str,
    access: &AccessToken,
    report: Report<'_>,
) -> ApiResult<()> {
    // 注销前已排队的 WebSocket 报告不能重新创建会话。
    if state
        .users
        .get_access_token(&access.token)
        .await
        .map_err(repository)?
        .is_none()
    {
        return Err((StatusCode::UNAUTHORIZED, "访问令牌已注销".into()));
    }
    let key = session_key(user, access, &report);
    let existing = key
        .as_ref()
        .and_then(|key| previous_session(state, key, &report));
    let duration = if report.duration > 0 {
        report.duration
    } else {
        existing
            .as_ref()
            .map(|entry| entry.playback.duration_ticks)
            .unwrap_or_default()
    };
    let position = report.position.max(0);
    let completed = report.kind != ReportKind::Start && threshold(position, duration, 90);
    let has_completed = existing
        .as_ref()
        .is_some_and(|entry| entry.playback.completed_in_session);
    let progress = ProgressUpdate {
        position_ticks: if completed { 0 } else { position },
        duration_ticks: duration,
        played: completed,
        count_completion: completed && !has_completed && report.kind == ReportKind::Progress,
    };
    persist_report(state, user, &report, progress).await?;
    if report.kind == ReportKind::Stop {
        clear_session(
            state,
            user,
            &access.device_id,
            key.as_ref(),
            report.target.as_ref(),
        );
    } else if let (Some(key), Some(target)) = (key, report.target) {
        let mut session = playback_session(access, &key, existing, target.source_id);
        session.position_ticks = position;
        session.duration_ticks = duration;
        session.completed_in_session |= completed;
        session.last_activity = Instant::now();
        maybe_prewarm(state, &mut session, &target, &report.kind, report.ua);
        if report.kind == ReportKind::Start {
            state
                .sessions
                .active
                .retain(|active, _| active.user != key.user || active.device != key.device);
        }
        state.sessions.active.insert(
            key,
            ActiveSession {
                playback: session,
                target,
            },
        );
    }
    broadcast_sessions(state, user);
    Ok(())
}

fn previous_session(
    state: &EmbyApiState,
    key: &SessionKey,
    report: &Report<'_>,
) -> Option<ActiveSession> {
    if report.kind == ReportKind::Start {
        return None;
    }
    state
        .sessions
        .active
        .get(key)
        .filter(|entry| {
            report
                .target
                .as_ref()
                .is_none_or(|target| same_item(&entry.target, target))
        })
        .map(|entry| entry.value().clone())
}

async fn persist_report(
    state: &EmbyApiState,
    user: &str,
    report: &Report<'_>,
    progress: ProgressUpdate,
) -> ApiResult<()> {
    let (Some(target), Some(item)) = (&report.target, report.item_id) else {
        return Ok(());
    };
    if report.position > 0 || (report.kind == ReportKind::Stop && report.position == 0) {
        let data = state
            .user_data
            .record_progress(user, target, progress)
            .await
            .map_err(repository)?;
        broadcast_user_data(state, user, item, data);
    }
    Ok(())
}

fn session_key(user: &str, access: &AccessToken, report: &Report<'_>) -> Option<SessionKey> {
    let session = report
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| report.item_id.map(|id| format!("sess_{id}")))?;
    Some(SessionKey {
        user: user.into(),
        device: access.device_id.clone(),
        session,
    })
}

fn playback_session(
    access: &AccessToken,
    key: &SessionKey,
    existing: Option<ActiveSession>,
    source_id: Option<i64>,
) -> PlaybackSession {
    if let Some(entry) = existing {
        return entry.playback;
    }
    PlaybackSession {
        session_id: key.session.clone(),
        user_id: key.user.clone(),
        device_id: key.device.clone(),
        device_name: access.device_name.clone(),
        client_name: access.client_name.clone(),
        current_episode_id: source_id,
        position_ticks: 0,
        duration_ticks: 0,
        next_ep_prewarmed: false,
        completed_in_session: false,
        last_activity: Instant::now(),
    }
}

fn same_item(left: &HistoryTarget, right: &HistoryTarget) -> bool {
    left.work_id == right.work_id && left.scope == right.scope
}

fn clear_session(
    state: &EmbyApiState,
    user: &str,
    device: &str,
    key: Option<&SessionKey>,
    target: Option<&HistoryTarget>,
) {
    state.sessions.active.retain(|active, entry| {
        if active.user != user || active.device != device {
            return true;
        }
        key != Some(active) && !target.is_some_and(|target| same_item(&entry.target, target))
    });
}

fn threshold(position: i64, duration: i64, percent: i128) -> bool {
    duration > 0 && i128::from(position) * 100 >= i128::from(duration) * percent
}

fn maybe_prewarm(
    state: &Arc<EmbyApiState>,
    session: &mut PlaybackSession,
    target: &HistoryTarget,
    kind: &ReportKind,
    ua: &str,
) {
    let HistoryScope::Episode(season, episode) = target.scope else {
        return;
    };
    let reached = threshold(session.position_ticks, session.duration_ticks, 85)
        || (session.duration_ticks == 0 && session.position_ticks >= 30 * 60 * 10_000_000);
    if *kind != ReportKind::Progress || session.next_ep_prewarmed || !reached {
        return;
    }
    session.next_ep_prewarmed = true;
    let state = state.clone();
    let ua = ua.to_owned();
    let work_id = target.work_id;
    tokio::spawn(async move {
        match state
            .media
            .list_sources(work_id, Some((season, episode.saturating_add(1))))
            .await
        {
            Ok(sources) => {
                if let Some(source) = sources.first() {
                    let _ = playback_url(&state, source, &source.path, &ua).await;
                }
            }
            Err(error) => tracing::warn!(%work_id, %error, "查询下一集片源失败"),
        }
    });
}
