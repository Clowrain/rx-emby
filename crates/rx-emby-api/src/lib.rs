mod auth;
mod display_prefs;
mod ids;
mod images;
mod items;
mod metadata_lists;
mod playback;
mod playlists;
mod query;
mod routes;
mod search;
mod sessions;
mod state;
mod subtitles;
mod system_ops;
mod views;
mod ws;

pub use images::{ImageBackend, ImageRequest, ImageSubject};
pub use items::{CatalogPage, CatalogQuery, CatalogRead, CatalogRepo, MetadataKind};
pub use playlists::{CreateList, ListAccess, ListChange, ListKind, ListTarget, PlaylistRepo};
pub use query::EmbyQuery;
pub use routes::router;
pub use search::{EpisodeMatch, SearchMatches, SearchRequest};
pub use sessions::{
    HistoryChange, HistoryScope, HistoryTarget, ProgressUpdate, SessionStore, UserDataRepo,
};
pub use state::{
    AccountBackend, AuthenticatedAccount, EmbyApiState, LoginRequest, LoginResult, PublicUser,
};
pub use system_ops::{ScheduledTask, SystemBackend};

use axum::http::StatusCode;

type ApiError = (StatusCode, String);
type ApiResult<T> = Result<T, ApiError>;

fn invalid(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

fn missing(message: impl Into<String>) -> ApiError {
    (StatusCode::NOT_FOUND, message.into())
}

fn forbidden(message: impl Into<String>) -> ApiError {
    (StatusCode::FORBIDDEN, message.into())
}

fn upstream(error: impl std::fmt::Display) -> ApiError {
    tracing::warn!(%error, "上游请求失败");
    (StatusCode::BAD_GATEWAY, "上游请求失败".into())
}

fn repository(error: rx_core::Error) -> ApiError {
    match error {
        rx_core::Error::InvalidInput(message) => invalid(message),
        rx_core::Error::NotFound(message) => missing(message),
        rx_core::Error::Conflict(message) => (StatusCode::CONFLICT, message),
        error => {
            tracing::error!(%error, "仓储操作失败");
            (StatusCode::INTERNAL_SERVER_ERROR, "仓储操作失败".into())
        }
    }
}
