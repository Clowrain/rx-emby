use crate::totp::generate_totp_code;
use rx_core::config::AlistSection;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};
use tracing::info;

pub const MAX_API_JSON_BYTES: usize = 16 * 1024 * 1024;
const BASE_LOGIN_BACKOFF_MS: u64 = 500;
const MAX_LOGIN_BACKOFF_MS: u64 = 5_000;

#[derive(Debug, thiserror::Error)]
pub enum XiaoyaError {
    #[error("AList 未授权")]
    Unauthorized,
    #[error("{0}")]
    Message(String),
    #[error("{context}: {source}")]
    Http {
        context: &'static str,
        #[source]
        source: reqwest::Error,
    },
    #[error("{context}: {source}")]
    Url {
        context: &'static str,
        #[source]
        source: url::ParseError,
    },
    #[error("{context}: {source}")]
    Json {
        context: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

impl From<XiaoyaError> for rx_core::Error {
    fn from(err: XiaoyaError) -> Self {
        Self::Provider(Box::new(err))
    }
}

#[derive(Debug, Clone)]
pub struct TokenLease {
    pub token: String,
    pub version: u64,
}

#[derive(Deserialize)]
pub(crate) struct AlistResp<T> {
    pub code: i32,
    pub message: String,
    pub data: Option<T>,
}

#[derive(Serialize)]
struct LoginReq<'a> {
    username: &'a str,
    password: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    otp_code: Option<&'a str>,
}

#[derive(Deserialize)]
struct LoginData {
    token: String,
}

pub(crate) async fn read_json_bounded<T: DeserializeOwned>(
    mut response: reqwest::Response,
    context: &'static str,
) -> Result<T, XiaoyaError> {
    if response
        .content_length()
        .is_some_and(|len| len > MAX_API_JSON_BYTES as u64)
    {
        return Err(XiaoyaError::Message(format!(
            "AList JSON 响应超过 {MAX_API_JSON_BYTES} 字节上限"
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|source| XiaoyaError::Http { context, source })?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_API_JSON_BYTES {
            return Err(XiaoyaError::Message(format!(
                "AList JSON 响应超过 {MAX_API_JSON_BYTES} 字节上限"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|source| XiaoyaError::Json { context, source })
}

#[derive(Default)]
struct TokenState {
    token: Option<String>,
    version: u64,
}

#[derive(Default)]
struct LoginBackoff {
    consecutive_failures: u32,
    retry_after: Option<Instant>,
}

impl LoginBackoff {
    fn check_ready(&self) -> Result<(), XiaoyaError> {
        let Some(retry_after) = self.retry_after else {
            return Ok(());
        };
        let now = Instant::now();
        if now < retry_after {
            let wait_ms = retry_after.saturating_duration_since(now).as_millis();
            return Err(XiaoyaError::Message(format!(
                "AList 登录退避中，请在 {wait_ms}ms 后重试"
            )));
        }
        Ok(())
    }

    fn record_failure(&mut self) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let shift = self.consecutive_failures.saturating_sub(1).min(4);
        let delay_ms = BASE_LOGIN_BACKOFF_MS
            .saturating_mul(1u64 << shift)
            .min(MAX_LOGIN_BACKOFF_MS);
        self.retry_after = Some(Instant::now() + Duration::from_millis(delay_ms));
    }

    fn reset(&mut self) {
        self.consecutive_failures = 0;
        self.retry_after = None;
    }
}

#[derive(Default)]
pub struct AlistAuthManager {
    state: RwLock<TokenState>,
    refresh_lock: Mutex<()>,
    backoff: Mutex<LoginBackoff>,
}

impl AlistAuthManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn invalidate(&self) {
        let mut state = self.state.write().await;
        state.token = None;
        state.version = state.version.wrapping_add(1);
        drop(state);
        self.backoff.lock().await.reset();
    }

    pub async fn acquire_token(
        &self,
        client: &reqwest::Client,
        cfg: &AlistSection,
    ) -> Result<TokenLease, XiaoyaError> {
        if let Some(lease) = self.current_lease().await {
            return Ok(lease);
        }
        self.refresh_inner(client, cfg, None).await
    }

    /// 按被拒 Token 的代际合并刷新：若已有更新代际且 Token 有效，直接复用，避免旧 Token 迟到 401 重复登录。
    pub async fn refresh_rejected(
        &self,
        client: &reqwest::Client,
        cfg: &AlistSection,
        rejected_version: u64,
    ) -> Result<TokenLease, XiaoyaError> {
        if let Some(lease) = self.newer_lease_than(rejected_version).await {
            return Ok(lease);
        }
        self.refresh_inner(client, cfg, Some(rejected_version))
            .await
    }

    pub async fn token(
        &self,
        client: &reqwest::Client,
        cfg: &AlistSection,
        force_refresh: bool,
    ) -> Result<String, XiaoyaError> {
        let lease = if force_refresh {
            let current_version = self.state.read().await.version;
            self.refresh_rejected(client, cfg, current_version).await?
        } else {
            self.acquire_token(client, cfg).await?
        };
        Ok(lease.token)
    }

    async fn refresh_inner(
        &self,
        client: &reqwest::Client,
        cfg: &AlistSection,
        rejected_version: Option<u64>,
    ) -> Result<TokenLease, XiaoyaError> {
        let _guard = self.refresh_lock.lock().await;
        if let Some(lease) = self.reusable_lease_after_lock(rejected_version).await {
            return Ok(lease);
        }

        self.backoff.lock().await.check_ready()?;
        match request_login(client, cfg).await {
            Ok(token) => {
                let lease = self.store_new_token(token).await;
                self.backoff.lock().await.reset();
                info!(
                    version = lease.version,
                    "AList 自动登录成功并已刷新内存 Token"
                );
                Ok(lease)
            }
            Err(err) => {
                self.backoff.lock().await.record_failure();
                Err(err)
            }
        }
    }

    async fn current_lease(&self) -> Option<TokenLease> {
        let state = self.state.read().await;
        state.token.as_ref().map(|token| TokenLease {
            token: token.clone(),
            version: state.version,
        })
    }

    async fn newer_lease_than(&self, rejected_version: u64) -> Option<TokenLease> {
        let state = self.state.read().await;
        if state.version != rejected_version {
            return state.token.as_ref().map(|token| TokenLease {
                token: token.clone(),
                version: state.version,
            });
        }
        None
    }

    async fn reusable_lease_after_lock(&self, rejected_version: Option<u64>) -> Option<TokenLease> {
        match rejected_version {
            Some(version) => self.newer_lease_than(version).await,
            None => self.current_lease().await,
        }
    }

    async fn store_new_token(&self, token: String) -> TokenLease {
        let mut state = self.state.write().await;
        state.version = state.version.wrapping_add(1);
        state.token = Some(token.clone());
        TokenLease {
            token,
            version: state.version,
        }
    }
}

async fn request_login(
    client: &reqwest::Client,
    cfg: &AlistSection,
) -> Result<String, XiaoyaError> {
    let base = cfg.base_url.trim_end_matches('/');
    let login_url = format!("{base}/api/auth/login");
    let otp_secret = cfg.otp_secret.trim();
    let otp_code = if otp_secret.is_empty() {
        None
    } else {
        Some(generate_totp_code(otp_secret)?)
    };

    let resp = client
        .post(&login_url)
        .json(&LoginReq {
            username: &cfg.username,
            password: &cfg.password,
            otp_code: otp_code.as_deref(),
        })
        .send()
        .await
        .map_err(|source| XiaoyaError::Http {
            context: "请求 AList 登录接口失败",
            source,
        })?;

    let body: AlistResp<LoginData> =
        read_json_bounded(resp, "解析 AList 登录响应失败").await?;
    if body.code != 200 {
        return Err(XiaoyaError::Message(format!(
            "AList 登录失败 (code={}): {}",
            body.code, body.message
        )));
    }
    body.data
        .map(|data| data.token)
        .ok_or_else(|| XiaoyaError::Message("AList 登录成功但未返回 token".to_string()))
}
