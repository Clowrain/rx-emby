use crate::types::number;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use reqwest::{
    header::{HeaderValue, COOKIE, REFERER, USER_AGENT},
    redirect::Policy,
    RequestBuilder, Response, StatusCode,
};
use rx_core::{config::P115Section, Error, Result};
use serde_json::Value;
use std::{num::NonZeroU32, time::Duration};

const WEB: &str = "https://webapi.115.com";
const WEB_UA: &str = "Mozilla/5.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P115Account {
    Vip,
    Browse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P115RiskSignal {
    VerificationRequired,
    RateLimited,
    LoginExpired,
}

#[derive(Debug, thiserror::Error)]
pub enum P115Error {
    #[error("115 {account:?} 风控 {signal:?}，状态码 {code}")]
    Risk {
        account: P115Account,
        signal: P115RiskSignal,
        code: i64,
    },
    #[error("115 接口 {operation} 拒绝请求，错误码 {code:?}")]
    Rejected {
        operation: &'static str,
        code: Option<i64>,
    },
    #[error("115 接口返回 HTTP {0}")]
    Http(StatusCode),
    #[error("115 HTTP 请求失败")]
    Transport(#[source] reqwest::Error),
    #[error("115 响应缺少有效的 {0}")]
    InvalidResponse(&'static str),
    #[error("115 直链需要 CDN Cookie")]
    DownloadCookieRequired,
}

impl P115Error {
    pub fn from_core(error: &Error) -> Option<&Self> {
        match error {
            Error::Provider(source) => source.downcast_ref(),
            _ => None,
        }
    }
}

impl From<P115Error> for Error {
    fn from(error: P115Error) -> Self {
        Self::Provider(Box::new(error))
    }
}

pub struct P115Client {
    config: P115Section,
    http: reqwest::Client,
    cookie: HeaderValue,
    browse_cookie: Option<HeaderValue>,
    limiter: DefaultDirectRateLimiter,
}

impl P115Client {
    pub fn new(config: P115Section) -> Result<Self> {
        let rate = NonZeroU32::new(config.rate_limit_per_sec)
            .ok_or_else(|| Error::InvalidInput("115 限速必须大于零".into()))?;
        let cookie = cookie_header(&config.cookie)?;
        let browse_cookie = (!config.browse_cookie.trim().is_empty())
            .then(|| cookie_header(&config.browse_cookie))
            .transpose()?;
        let http = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(transport)?;
        Ok(Self {
            config,
            http,
            cookie,
            browse_cookie,
            limiter: RateLimiter::direct(Quota::per_second(rate).allow_burst(NonZeroU32::MIN)),
        })
    }

    pub fn config(&self) -> &P115Section {
        &self.config
    }

    pub(crate) fn browse_account(&self) -> P115Account {
        if self.browse_cookie.is_some() {
            P115Account::Browse
        } else {
            P115Account::Vip
        }
    }

    pub(crate) fn get(&self, path: &str) -> RequestBuilder {
        self.http.get(api_url(path))
    }

    pub(crate) fn post(&self, path: &str) -> RequestBuilder {
        self.http.post(api_url(path))
    }

    pub(crate) async fn read(
        &self,
        request: RequestBuilder,
        account: P115Account,
    ) -> Result<Value> {
        self.json(request, Some(account), WEB_UA).await
    }

    pub(crate) async fn write(
        &self,
        path: &str,
        form: &[(&str, &str)],
        operation: &'static str,
    ) -> Result<Value> {
        let response = self
            .read(self.post(path).form(form), P115Account::Vip)
            .await?;
        check_response(&response, operation)?;
        Ok(response)
    }

    pub(crate) async fn json(
        &self,
        request: RequestBuilder,
        account: Option<P115Account>,
        ua: &str,
    ) -> Result<Value> {
        let response = self.send(request, account, ua).await?;
        let effective_account = account.unwrap_or(P115Account::Vip);
        check_http(response.status(), effective_account)?;
        let body = response.json().await.map_err(transport)?;
        check_risk(&body, effective_account)?;
        Ok(body)
    }

    pub(crate) fn download_request(&self) -> RequestBuilder {
        self.http
            .post("https://proapi.115.com/android/2.0/ufile/download")
    }

    pub(crate) async fn send(
        &self,
        request: RequestBuilder,
        account: Option<P115Account>,
        ua: &str,
    ) -> Result<Response> {
        let request = match account {
            Some(P115Account::Vip) => request.header(COOKIE, self.cookie.clone()),
            Some(P115Account::Browse) => {
                let cookie = self
                    .browse_cookie
                    .as_ref()
                    .ok_or_else(|| Error::InvalidInput("未配置 115 浏览 Cookie".into()))?;
                request.header(COOKIE, cookie.clone())
            }
            None => request,
        };
        self.limiter.until_ready().await;
        request
            .header(USER_AGENT, ua)
            .header(REFERER, "https://115.com/")
            .send()
            .await
            .map_err(|error| transport(error).into())
    }
}

fn api_url(path: &str) -> String {
    if path.starts_with("/web/lixian/") {
        format!("https://115.com{path}")
    } else if path.starts_with("/lixian/") {
        format!("https://clouddownload.115.com{}", &path["/lixian".len()..])
    } else {
        format!("{WEB}{path}")
    }
}

pub(crate) fn transport(error: reqwest::Error) -> P115Error {
    P115Error::Transport(error.without_url())
}

pub(crate) fn check_http(status: StatusCode, account: P115Account) -> Result<()> {
    let signal = match status {
        StatusCode::UNAUTHORIZED => P115RiskSignal::LoginExpired,
        StatusCode::FORBIDDEN => P115RiskSignal::VerificationRequired,
        StatusCode::TOO_MANY_REQUESTS => P115RiskSignal::RateLimited,
        _ if status.is_success() => return Ok(()),
        _ => return Err(P115Error::Http(status).into()),
    };
    Err(P115Error::Risk {
        account,
        signal,
        code: status.as_u16().into(),
    }
    .into())
}

pub(crate) fn check_risk(body: &Value, account: P115Account) -> Result<()> {
    let Some(code) = error_code(body) else {
        return Ok(());
    };
    let signal = match code {
        911 => P115RiskSignal::VerificationRequired,
        429 | 590075 => P115RiskSignal::RateLimited,
        99 | 990001 => P115RiskSignal::LoginExpired,
        _ => return Ok(()),
    };
    Err(P115Error::Risk {
        account,
        signal,
        code,
    }
    .into())
}

pub(crate) fn check_response(body: &Value, operation: &'static str) -> Result<()> {
    match body.get("state") {
        Some(Value::Bool(true)) => Ok(()),
        Some(state) if number(state) == Some(1) => Ok(()),
        _ => Err(P115Error::Rejected {
            operation,
            code: error_code(body),
        }
        .into()),
    }
}

pub(crate) fn error_code(body: &Value) -> Option<i64> {
    ["errno", "errNo", "errcode", "errCode", "msg_code", "code"]
        .iter()
        .filter_map(|key| number(&body[*key]))
        .find(|code| *code != 0)
}

fn cookie_header(input: &str) -> Result<HeaderValue> {
    let input = input.trim();
    if input.is_empty() {
        return Err(Error::InvalidInput("缺少 115 Cookie".into()));
    }
    let mut value = HeaderValue::from_str(input)
        .map_err(|_| Error::InvalidInput("115 Cookie 含无效字符".into()))?;
    value.set_sensitive(true);
    Ok(value)
}
