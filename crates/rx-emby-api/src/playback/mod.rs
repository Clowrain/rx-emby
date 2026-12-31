mod info;
mod source;
mod stream;

pub(crate) use info::{get_playback_info, get_user_playback_info, media_sources_json};
pub(crate) use source::{
    accessible_work, checked_source, indexed_source, item_sources, playback_url, prewarm,
    source_folder, source_id, user_agent, ItemId,
};
pub(crate) use stream::{download_item, stream_by_d_path, stream_video, stream_video_with_file};

use crate::EmbyQuery as Query;
use axum::{
    http::{header, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize, Default)]
pub(crate) struct PlaybackQuery {
    #[serde(rename = "MediaSourceId", alias = "mediaSourceId")]
    media_source_id: Option<String>,
    #[serde(rename = "IsPlayback", alias = "isPlayback")]
    is_playback: Option<bool>,
    #[serde(rename = "UserId", alias = "userId")]
    user_id: Option<String>,
    api_key: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct BitrateTestQuery {
    #[serde(rename = "Size", alias = "size")]
    size: Option<usize>,
}

struct BitrateChunks(usize);

impl futures_core::Stream for BitrateChunks {
    type Item = Result<bytes::Bytes, std::convert::Infallible>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        static CHUNK: [u8; 16384] = [0; 16384];
        if self.0 == 0 {
            return std::task::Poll::Ready(None);
        }
        let len = self.0.min(CHUNK.len());
        self.0 -= len;
        std::task::Poll::Ready(Some(Ok(bytes::Bytes::from_static(&CHUNK[..len]))))
    }
}

pub(crate) async fn bitrate_test(
    method: axum::http::Method,
    Query(q): Query<BitrateTestQuery>,
) -> Result<Response, (StatusCode, String)> {
    let size = q.size.unwrap_or(100_000).clamp(1, 10_000_000);
    let payload = if method == axum::http::Method::HEAD {
        axum::body::Body::empty()
    } else {
        axum::body::Body::from_stream(BitrateChunks(size))
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, size)
        .body(payload)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

pub(crate) async fn get_media_segments() -> Json<Value> {
    Json(json!({
        "Items": [],
        "TotalRecordCount": 0,
        "StartIndex": 0
    }))
}
