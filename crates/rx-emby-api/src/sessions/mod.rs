mod lifecycle;
mod progress;
mod user_data;

pub(crate) use lifecycle::{active_sessions, get_sessions, post_capabilities, post_logout};
pub(crate) use progress::{
    report_playback, session_playing, session_progress, session_stopped, ReportKind,
    SessionReportPayload,
};
pub(crate) use user_data::{
    mark_item_favorite, mark_item_played, post_hide_from_resume, post_user_item_data,
    unmark_item_favorite, unmark_item_played,
};
pub use user_data::{HistoryChange, HistoryScope, HistoryTarget, ProgressUpdate, UserDataRepo};

use dashmap::DashMap;
use rx_core::{cache::Singleflight, models::PlaybackSession};

#[derive(Clone, PartialEq, Eq, Hash)]
struct SessionKey {
    user: String,
    device: String,
    session: String,
}

#[derive(Default)]
pub struct SessionStore {
    active: DashMap<SessionKey, ActiveSession>,
    writes: Singleflight<(String, String)>,
}

#[derive(Clone)]
struct ActiveSession {
    playback: PlaybackSession,
    target: HistoryTarget,
}
