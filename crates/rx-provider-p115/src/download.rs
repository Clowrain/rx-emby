use crate::{client::check_response, P115Account, P115Client, P115Error};
use chrono::{DateTime, Utc};
use rx_core::Result;
use rx_provider::PlaybackResponse;
use serde_json::{json, Value};
use url::Url;

impl P115Client {
    pub(crate) async fn download_url(&self, pick_code: &str, ua: &str) -> Result<PlaybackResponse> {
        let payload = json!({"pick_code": pick_code}).to_string();
        let encoded = driver115::cipher::rsa_encrypt(payload.as_bytes());
        let request = self.download_request().form(&[("data", encoded)]);
        let response = self.json(request, Some(P115Account::Vip), ua).await?;
        check_response(&response, "ufile/download")?;
        let data = decode_download_data(&response["data"])?;
        let raw_url = data["url"]
            .as_str()
            .or_else(|| data["url"]["url"].as_str())
            .or_else(|| {
                data.as_object()?.values().find_map(|file| {
                    let code = file["pick_code"]
                        .as_str()
                        .or_else(|| file["pickcode"].as_str());
                    (code == Some(pick_code))
                        .then(|| file["url"]["url"].as_str())
                        .flatten()
                })
            })
            .ok_or(P115Error::InvalidResponse("下载直链"))?;
        let url = Url::parse(raw_url)
            .ok()
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
            })
            .ok_or(P115Error::InvalidResponse("HTTP 下载直链"))?;
        if url
            .query_pairs()
            .any(|(key, value)| key == "f" && value == "3")
        {
            return Err(P115Error::DownloadCookieRequired.into());
        }
        let expires_at = url
            .query_pairs()
            .find(|(key, _)| key == "t")
            .and_then(|(_, value)| DateTime::<Utc>::from_timestamp(value.parse().ok()?, 0));
        Ok(PlaybackResponse { url, expires_at })
    }
}

fn decode_download_data(data: &Value) -> Result<Value> {
    if let Some(encoded) = data.as_str() {
        let decoded = driver115::cipher::rsa_decrypt(encoded)
            .map_err(|_| P115Error::InvalidResponse("下载响应封包"))?;
        return serde_json::from_slice(&decoded)
            .map_err(|_| P115Error::InvalidResponse("下载响应数据").into());
    }
    Ok(data.clone())
}
