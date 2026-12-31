use crate::auth::XiaoyaError;
use base64::{engine::general_purpose::URL_SAFE, Engine as _};
use hmac::{Hmac, Mac};
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use sha2::Sha256;
use std::{
    net::IpAddr,
    time::{SystemTime, UNIX_EPOCH},
};
use url::Url;

type HmacSha256 = Hmac<Sha256>;

const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36";

/// 保留 `/` 分隔符，安全编码中文、空格及 URL 特殊字符。
const PATH_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'[')
    .add(b']')
    .add(b'&')
    .add(b'+');

pub fn effective_user_agent(client_ua: &str) -> &str {
    let trimmed = client_ua.trim();
    if trimmed.is_empty() {
        DEFAULT_USER_AGENT
    } else {
        trimmed
    }
}

pub fn build_full_alist_path(path_prefix: &str, alist_path: &str) -> String {
    if path_prefix.is_empty() {
        alist_path.to_string()
    } else {
        format!("{path_prefix}{alist_path}")
    }
}

pub fn encode_alist_path(full_path: &str) -> String {
    utf8_percent_encode(full_path, PATH_ENCODE_SET).to_string()
}

pub fn build_d_url(base_url: &str, full_path: &str) -> String {
    let base = base_url.trim_end_matches('/');
    let encoded_path = encode_alist_path(full_path);
    format!("{base}/d{encoded_path}")
}

/// 生成 AList `/d/` 路径的 HMAC-SHA256 签名直链（用于强制中转网盘或首跳鉴权降级）。
pub fn build_signed_d_url(
    base_url: &str,
    full_path: &str,
    token: &str,
    expire_sec: u64,
) -> Result<String, XiaoyaError> {
    let expire_ts = if expire_sec == 0 {
        0
    } else {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            + expire_sec
    };

    let to_sign = format!("{full_path}:{expire_ts}");
    let mut mac = HmacSha256::new_from_slice(token.as_bytes())
        .map_err(|_| XiaoyaError::Message("初始化 HMAC-SHA256 失败".to_string()))?;
    mac.update(to_sign.as_bytes());
    let signature = URL_SAFE.encode(mac.finalize().into_bytes());

    let base = base_url.trim_end_matches('/');
    let encoded_path = encode_alist_path(full_path);
    Ok(format!("{base}/d{encoded_path}?sign={signature}:{expire_ts}"))
}

pub fn host_port_key(target_url: &str) -> Option<String> {
    let parsed = Url::parse(target_url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let port = parsed.port_or_known_default()?;
    Some(format!("{host}:{port}"))
}

/// 仅 115 与百度网盘 CDN 强校验客户端 User-Agent，其余网盘直链可跨 UA 复用。
pub fn is_ua_bound_cdn_url(target_url: &str) -> bool {
    let Ok(parsed) = Url::parse(target_url) else {
        return true;
    };
    let Some(host) = parsed.host_str() else {
        return true;
    };
    let host_lower = host.to_ascii_lowercase();
    host_lower.contains("115cdn")
        || host_lower.contains("115.com")
        || host_lower.contains("baidupcs.com")
        || host_lower.contains("baidu.com")
        || host_lower.contains("bdimg.com")
}

pub fn is_internal_alist_redirect(base_url: &str, target_url: &str) -> bool {
    let Ok(target) = Url::parse(target_url) else {
        return false;
    };
    let Some(target_host) = target.host_str() else {
        return false;
    };
    if let Ok(base) = Url::parse(base_url) {
        if base
            .host_str()
            .is_some_and(|base_host| base_host.eq_ignore_ascii_case(target_host))
        {
            return true;
        }
    }
    if target_host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Ok(ip) = target_host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
        };
    }
    false
}

pub fn resolve_redirect_location(base_url: &str, location: &str) -> Result<String, XiaoyaError> {
    let resolved = if location.starts_with('/') {
        let base = Url::parse(base_url).map_err(|source| XiaoyaError::Url {
            context: "无效的 AList 基础地址",
            source,
        })?;
        base.join(location).map_err(|source| XiaoyaError::Url {
            context: "拼接 AList 重定向地址失败",
            source,
        })?
    } else {
        Url::parse(location).map_err(|source| XiaoyaError::Url {
            context: "无效的 AList 重定向地址",
            source,
        })?
    };

    if !matches!(resolved.scheme(), "http" | "https") || resolved.host_str().is_none() {
        return Err(XiaoyaError::Message(format!(
            "非法的 AList 重定向协议: {}",
            resolved.scheme()
        )));
    }
    Ok(resolved.to_string())
}
