pub mod auth;
pub mod client;
pub mod redirect;
pub mod resolver;
pub mod sign;
pub mod subtitle;
mod totp;

pub use auth::{AlistAuthManager, TokenLease, XiaoyaError};
pub use client::{build_alist_http_client, FsGetData, FsListItem, XiaoyaClient};
pub use resolver::{ResolvedPlayback, XiaoyaPlaybackResolver};
pub use sign::{
    build_d_url, build_full_alist_path, build_signed_d_url, effective_user_agent,
    encode_alist_path, host_port_key, is_internal_alist_redirect, is_ua_bound_cdn_url,
    resolve_redirect_location,
};
pub use subtitle::{build_subtitle_http_client, fetch_subtitle, SubtitleFetchResult};
