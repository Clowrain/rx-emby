use std::sync::Arc;

use async_trait::async_trait;
use rx_core::Result;
use rx_db::SqliteDatabase;
use rx_provider::{PlaybackRequest, PlaybackResolver, PlaybackResponse};
use rx_provider_p115::{P115Error, P115Provider};

use super::set_cooldown;

pub(super) struct Playback {
    pub db: SqliteDatabase,
    pub provider: Arc<P115Provider>,
}

#[async_trait]
impl PlaybackResolver for Playback {
    async fn resolve_playback(&self, request: &PlaybackRequest) -> Result<PlaybackResponse> {
        let mut request = request.clone();
        // Emby 传入正片的片源元数据，字幕请求用路径查到对应的 115 文件 ID。
        let subtitle =
            &request.source.provider_meta_json["subtitles"][request.source.path.as_str()];
        if !subtitle.is_null() {
            request.source.provider_meta_json = subtitle.clone();
        }
        let result = self.provider.resolve_playback(&request).await;
        if let Some(risk @ P115Error::Risk { .. }) =
            result.as_ref().err().and_then(P115Error::from_core)
        {
            let config = self.provider.client().config();
            set_cooldown(&self.db, config.cooldown_sec, risk.to_string()).await?;
        }
        result
    }
}
