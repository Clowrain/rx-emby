use crate::{
    auth::XiaoyaError,
    client::XiaoyaClient,
    sign::{
        build_d_url, build_signed_d_url, host_port_key, is_internal_alist_redirect,
        resolve_redirect_location,
    },
};
use reqwest::{
    header::{LOCATION, RANGE, USER_AGENT},
    Client, Response, StatusCode,
};
use rx_core::Result;
use std::time::Duration;
use tracing::{info, warn};
use url::Url;

const MAX_INTERNAL_HOPS: usize = 5;
const FIRST_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(10);
const RETRY_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(12);
const SIGNED_D_EXPIRE_SEC: u64 = 14_400;

enum HopOutcome {
    Response(Response),
    Fallback,
}

enum RedirectStep {
    Resolved(String),
    NextHop(String),
    Fallback,
}

struct HopContext<'a> {
    base_url: &'a str,
    full_path: &'a str,
    client_ua: &'a str,
    hop: usize,
}

impl XiaoyaClient {
    pub async fn resolve_d_redirect(
        &self,
        full_path: &str,
        client_ua: &str,
    ) -> Result<Option<String>> {
        let cfg = self.config();
        let mut current_url = build_d_url(&cfg.base_url, full_path);

        for hop in 0..MAX_INTERNAL_HOPS {
            let ctx = HopContext {
                base_url: &cfg.base_url,
                full_path,
                client_ua,
                hop,
            };
            match self.resolve_single_hop(&current_url, &ctx).await? {
                RedirectStep::Resolved(url) => return Ok(Some(url)),
                RedirectStep::NextHop(next_url) => current_url = next_url,
                RedirectStep::Fallback => return Ok(None),
            }
        }

        warn!(
            "[AList /d/ 超过最大跳转次数] path={}，回退 /api/fs/get",
            full_path
        );
        Ok(None)
    }

    async fn resolve_single_hop(
        &self,
        current_url: &str,
        ctx: &HopContext<'_>,
    ) -> Result<RedirectStep> {
        if ctx.hop > 0 && self.is_host_tripped(current_url, ctx.full_path).await {
            return Ok(RedirectStep::Fallback);
        }
        let HopOutcome::Response(resp) = self.send_d_hop(current_url, ctx).await? else {
            return Ok(RedirectStep::Fallback);
        };
        let (effective_url, resp) = self.maybe_retry_signed(current_url, ctx, resp).await?;
        let Some(resolved) =
            extract_redirect_target(ctx.base_url, ctx.full_path, ctx.hop, &resp)?
        else {
            return Ok(RedirectStep::Fallback);
        };
        Ok(classify_redirect_target(
            &effective_url,
            resolved,
            ctx,
            resp.status(),
        ))
    }

    async fn maybe_retry_signed(
        &self,
        current_url: &str,
        ctx: &HopContext<'_>,
        resp: Response,
    ) -> Result<(String, Response)> {
        if ctx.hop == 0 && matches!(resp.status().as_u16(), 401 | 403) {
            return self
                .retry_signed_d(ctx.base_url, ctx.full_path, ctx.client_ua)
                .await;
        }
        Ok((current_url.to_string(), resp))
    }

    async fn is_host_tripped(&self, current_url: &str, full_path: &str) -> bool {
        let Some(hp_key) = host_port_key(current_url) else {
            return false;
        };
        if self.unreachable_hosts().get(&hp_key).await.is_some() {
            warn!(
                "[AList /d/ 熔断跳过] target={} 近期建连不可达，直接回退 /api/fs/get | path={}",
                hp_key, full_path
            );
            return true;
        }
        false
    }

    async fn send_d_hop(&self, url: &str, ctx: &HopContext<'_>) -> Result<HopOutcome> {
        let client = self.http_client();
        match send_d_request(&client, url, ctx.client_ua, FIRST_ATTEMPT_TIMEOUT).await {
            Ok(resp) => Ok(HopOutcome::Response(resp)),
            Err(first_err) if first_err.is_connect() => {
                self.trip_unreachable_hop(url, ctx, first_err).await
            }
            Err(first_err) if should_retry_cold_start_timeout(&first_err) => {
                self.retry_hop_after_timeout(url, ctx).await
            }
            Err(source) => Err(XiaoyaError::Http {
                context: "调用 AList /d/ 捕获直链失败",
                source,
            }
            .into()),
        }
    }

    async fn trip_unreachable_hop(
        &self,
        url: &str,
        ctx: &HopContext<'_>,
        err: reqwest::Error,
    ) -> Result<HopOutcome> {
        if ctx.hop > 0 {
            if let Some(hp_key) = host_port_key(url) {
                self.unreachable_hosts().insert(hp_key.clone(), ()).await;
                warn!(
                    "[AList /d/ 内网跳建连失败] target={} 不可达，已熔断 5 分钟并回退 /api/fs/get | path={} | err={}",
                    hp_key, ctx.full_path, err
                );
                return Ok(HopOutcome::Fallback);
            }
        }
        Err(XiaoyaError::Http {
            context: "调用 AList /d/ 建连失败",
            source: err,
        }
        .into())
    }

    async fn retry_hop_after_timeout(
        &self,
        url: &str,
        ctx: &HopContext<'_>,
    ) -> Result<HopOutcome> {
        warn!(
            "[AList /d/ 冷启动首次 10s 超时] path={} | hop={}，服务端自动发起二次重连",
            ctx.full_path,
            ctx.hop + 1
        );
        let client = self.http_client();
        let resp = send_d_request(&client, url, ctx.client_ua, RETRY_ATTEMPT_TIMEOUT)
            .await
            .map_err(|source| XiaoyaError::Http {
                context: "调用 AList /d/ 二次重试捕获直链失败",
                source,
            })?;
        Ok(HopOutcome::Response(resp))
    }

    async fn retry_signed_d(
        &self,
        base_url: &str,
        full_path: &str,
        client_ua: &str,
    ) -> Result<(String, Response)> {
        let token = self.token(false).await?;
        let signed_url = build_signed_d_url(base_url, full_path, &token, SIGNED_D_EXPIRE_SEC)?;
        let client = self.http_client();
        let resp =
            match send_d_request(&client, &signed_url, client_ua, FIRST_ATTEMPT_TIMEOUT).await {
                Ok(resp) => resp,
                Err(first_err) if should_retry_cold_start_timeout(&first_err) => {
                    warn!(
                        "[AList 签名 /d/ 冷启动首次 10s 超时] path={}，服务端自动发起二次重连",
                        full_path
                    );
                    send_d_request(&client, &signed_url, client_ua, RETRY_ATTEMPT_TIMEOUT)
                        .await
                        .map_err(|source| XiaoyaError::Http {
                            context: "调用 AList 签名 /d/ 二次重试捕获直链失败",
                            source,
                        })?
                }
                Err(source) => {
                    return Err(XiaoyaError::Http {
                        context: "调用 AList 签名 /d/ 捕获直链失败",
                        source,
                    }
                    .into());
                }
            };
        Ok((signed_url, resp))
    }
}

async fn send_d_request(
    client: &Client,
    url: &str,
    client_ua: &str,
    timeout: Duration,
) -> std::result::Result<Response, reqwest::Error> {
    client
        .get(url)
        .header(USER_AGENT, client_ua)
        .header(RANGE, "bytes=0-0")
        .timeout(timeout)
        .send()
        .await
}

fn should_retry_cold_start_timeout(err: &reqwest::Error) -> bool {
    err.is_timeout() && !err.is_connect()
}

fn extract_redirect_target(
    base_url: &str,
    full_path: &str,
    hop: usize,
    resp: &Response,
) -> Result<Option<String>> {
    if !resp.status().is_redirection() {
        warn!(
            "[AList /d/ 未返回重定向] path={} | hop={} | status={}，回退 /api/fs/get",
            full_path,
            hop + 1,
            resp.status()
        );
        return Ok(None);
    }
    let Some(location) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
        warn!(
            "[AList /d/ 重定向缺少 Location] path={} | hop={}",
            full_path,
            hop + 1
        );
        return Ok(None);
    };
    let resolved = resolve_redirect_location(base_url, location)?;
    Ok(Some(resolved))
}

fn classify_redirect_target(
    current_url: &str,
    resolved: String,
    ctx: &HopContext<'_>,
    status: StatusCode,
) -> RedirectStep {
    let host = extract_host(&resolved);
    if !is_internal_alist_redirect(ctx.base_url, &resolved) {
        log_redirect_hop("AList /d/ 302", ctx, status, &host);
        return RedirectStep::Resolved(resolved);
    }
    if resolved == current_url {
        warn!(
            "[AList /d/ 出现自跳转] path={} | hop={} | target_host={}，回退 /api/fs/get",
            ctx.full_path,
            ctx.hop + 1,
            host
        );
        return RedirectStep::Fallback;
    }
    log_redirect_hop("AList /d/ 内网跳", ctx, status, &host);
    RedirectStep::NextHop(resolved)
}

fn log_redirect_hop(tag: &str, ctx: &HopContext<'_>, status: StatusCode, host: &str) {
    info!(
        "[{}] path={} | hop={} | status={} | target_host={}",
        tag,
        ctx.full_path,
        ctx.hop + 1,
        status,
        host
    );
}

fn extract_host(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_string))
        .unwrap_or_else(|| "-".to_string())
}
