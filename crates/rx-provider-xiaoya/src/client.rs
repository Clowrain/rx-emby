use crate::{
    auth::{read_json_bounded, AlistAuthManager, AlistResp, XiaoyaError},
    sign::{build_full_alist_path, build_signed_d_url},
    subtitle::{build_subtitle_http_client, fetch_subtitle, SubtitleFetchResult},
};
use arc_swap::ArcSwap;
use reqwest::{header::USER_AGENT, Client, Response, StatusCode};
use rx_core::{cache::Cache, config::AlistSection, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use tracing::warn;

const UNREACHABLE_HOST_TTL: Duration = Duration::from_secs(300);

#[derive(Serialize)]
struct FsGetReq<'a> {
    path: &'a str,
    password: &'a str,
}

#[derive(Serialize)]
struct FsListReq<'a> {
    path: &'a str,
    password: &'a str,
    page: i32,
    per_page: i32,
    refresh: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct FsGetData {
    pub size: i64,
    pub raw_url: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
struct FsListData {
    content: Option<Vec<FsListItem>>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct FsListItem {
    pub name: String,
    pub size: i64,
    pub is_dir: bool,
}

/// 构建内网 AList 专用客户端：禁用代理、禁止自动重定向、3s 建连快速失败。
pub fn build_alist_http_client() -> Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(35))
        .tcp_keepalive(Duration::from_secs(60))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(32)
        .build()
        .map_err(|source| {
            XiaoyaError::Http {
                context: "构建 AList HTTP Client 失败",
                source,
            }
            .into()
        })
}

pub struct XiaoyaClient {
    config: ArcSwap<AlistSection>,
    http: ArcSwap<Client>,
    subtitle_http: Client,
    auth: AlistAuthManager,
    unreachable_hosts: Cache<String, ()>,
}

impl XiaoyaClient {
    pub fn new(config: AlistSection) -> Result<Self> {
        let http = build_alist_http_client()?;
        let subtitle_http = build_subtitle_http_client()?;
        let unreachable_hosts = Cache::builder()
            .max_capacity(128)
            .time_to_live(UNREACHABLE_HOST_TTL)
            .build();
        Ok(Self {
            config: ArcSwap::from_pointee(config),
            http: ArcSwap::from_pointee(http),
            subtitle_http,
            auth: AlistAuthManager::new(),
            unreachable_hosts,
        })
    }

    pub async fn update_config(&self, next: AlistSection) {
        let prev = self.config.load();
        let auth_changed = prev.base_url != next.base_url
            || prev.username != next.username
            || prev.password != next.password
            || prev.otp_secret != next.otp_secret;
        self.config.store(Arc::new(next));
        if auth_changed {
            self.auth.invalidate().await;
        }
    }

    pub fn config(&self) -> Arc<AlistSection> {
        self.config.load_full()
    }

    pub(crate) fn http_client(&self) -> Arc<Client> {
        self.http.load_full()
    }

    pub(crate) fn unreachable_hosts(&self) -> &Cache<String, ()> {
        &self.unreachable_hosts
    }

    pub fn build_full_path(&self, alist_path: &str) -> String {
        let cfg = self.config.load();
        build_full_alist_path(&cfg.path_prefix, alist_path)
    }

    pub async fn token(&self, force_refresh: bool) -> Result<String> {
        let cfg = self.config.load();
        let client = self.http.load();
        self.auth
            .token(&client, &cfg, force_refresh)
            .await
            .map_err(Into::into)
    }

    pub fn signed_d_url(&self, full_path: &str, token: &str, expire_sec: u64) -> Result<String> {
        let cfg = self.config.load();
        build_signed_d_url(&cfg.base_url, full_path, token, expire_sec).map_err(Into::into)
    }

    pub async fn run_pending_tasks(&self) {
        self.unreachable_hosts.run_pending_tasks().await;
    }

    pub async fn fs_get(&self, full_path: &str, client_ua: &str) -> Result<FsGetData> {
        let cfg = self.config.load();
        let client = self.http.load();
        let lease = self.auth.acquire_token(&client, &cfg).await?;
        match self.fs_get_with_token(full_path, client_ua, &lease.token).await {
            Ok(data) => Ok(data),
            Err(XiaoyaError::Unauthorized) => {
                warn!("AList Token 失效，触发自动重登并重试 /api/fs/get");
                let cfg = self.config.load();
                let client = self.http.load();
                let refreshed = self
                    .auth
                    .refresh_rejected(&client, &cfg, lease.version)
                    .await?;
                self.fs_get_with_token(full_path, client_ua, &refreshed.token)
                    .await
                    .map_err(Into::into)
            }
            Err(err) => Err(err.into()),
        }
    }

    pub async fn fs_list(&self, full_dir: &str) -> Result<Vec<FsListItem>> {
        let cfg = self.config.load();
        let client = self.http.load();
        let lease = self.auth.acquire_token(&client, &cfg).await?;
        match self.fs_list_with_token(full_dir, &lease.token).await {
            Ok(items) => Ok(items),
            Err(XiaoyaError::Unauthorized) => {
                warn!("AList Token 失效，触发自动重登并重试 /api/fs/list");
                let cfg = self.config.load();
                let client = self.http.load();
                let refreshed = self
                    .auth
                    .refresh_rejected(&client, &cfg, lease.version)
                    .await?;
                self.fs_list_with_token(full_dir, &refreshed.token)
                    .await
                    .map_err(Into::into)
            }
            Err(err) => Err(err.into()),
        }
    }

    pub async fn fetch_subtitle(
        &self,
        url: &str,
        client_ua: &str,
        head_only: bool,
    ) -> Result<SubtitleFetchResult> {
        fetch_subtitle(&self.subtitle_http, url, client_ua, head_only).await
    }

    async fn fs_get_with_token(
        &self,
        full_path: &str,
        client_ua: &str,
        token: &str,
    ) -> std::result::Result<FsGetData, XiaoyaError> {
        let cfg = self.config.load();
        let client = self.http.load();
        let url = format!("{}/api/fs/get", cfg.base_url.trim_end_matches('/'));

        let resp = client
            .post(&url)
            .header("Authorization", token)
            .header(USER_AGENT, client_ua)
            .json(&FsGetReq {
                path: full_path,
                password: "",
            })
            .send()
            .await
            .map_err(|source| XiaoyaError::Http {
                context: "调用 AList /api/fs/get 失败",
                source,
            })?;

        let data: Option<FsGetData> = parse_alist_response(resp, "/api/fs/get").await?;
        data.ok_or_else(|| XiaoyaError::Message("AList fs/get 未返回文件数据".to_string()))
    }

    async fn fs_list_with_token(
        &self,
        full_dir: &str,
        token: &str,
    ) -> std::result::Result<Vec<FsListItem>, XiaoyaError> {
        let cfg = self.config.load();
        let client = self.http.load();
        let url = format!("{}/api/fs/list", cfg.base_url.trim_end_matches('/'));

        let resp = client
            .post(&url)
            .header("Authorization", token)
            .json(&FsListReq {
                path: full_dir,
                password: "",
                page: 1,
                per_page: 0,
                refresh: false,
            })
            .send()
            .await
            .map_err(|source| XiaoyaError::Http {
                context: "调用 AList /api/fs/list 失败",
                source,
            })?;

        let data: Option<FsListData> = parse_alist_response(resp, "/api/fs/list").await?;
        Ok(data.and_then(|d| d.content).unwrap_or_default())
    }
}

async fn parse_alist_response<T: DeserializeOwned>(
    resp: Response,
    endpoint: &'static str,
) -> std::result::Result<Option<T>, XiaoyaError> {
    let status = resp.status();
    if status == StatusCode::UNAUTHORIZED {
        return Err(XiaoyaError::Unauthorized);
    }
    if !status.is_success() {
        return Err(XiaoyaError::Message(format!(
            "AList {endpoint} HTTP 错误: {status}"
        )));
    }
    let body: AlistResp<T> = read_json_bounded(resp, "解析 AList API 响应失败").await?;
    if body.code == 401 {
        return Err(XiaoyaError::Unauthorized);
    }
    if body.code != 200 {
        return Err(XiaoyaError::Message(format!(
            "AList {endpoint} 错误 (code={}): {}",
            body.code, body.message
        )));
    }
    Ok(body.data)
}
