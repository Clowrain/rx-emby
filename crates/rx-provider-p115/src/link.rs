use crate::types::valid_code;
use rx_core::{models::VaultInputKind, Error, Result};
use rx_provider::{ProviderKind, SourceLocation};
use serde_json::json;
use url::Url;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct P115ShareLink {
    pub share_code: String,
    pub receive_code: String,
}

impl P115ShareLink {
    pub fn new(share_code: &str, receive_code: &str) -> Result<Self> {
        if !valid_code(share_code) || (!receive_code.is_empty() && !valid_code(receive_code)) {
            return Err(Error::InvalidInput("115 分享码或提取码格式错误".into()));
        }
        Ok(Self {
            share_code: share_code.into(),
            receive_code: receive_code.into(),
        })
    }

    pub fn root(&self) -> SourceLocation {
        self.location("0")
    }

    pub(crate) fn location(&self, id: &str) -> SourceLocation {
        SourceLocation {
            source_provider: ProviderKind::P115Share,
            scope: self.share_code.clone(),
            path: id.into(),
            provider_meta_json: json!({"share_code": self.share_code, "receive_code": self.receive_code}),
        }
    }

    pub(crate) fn from_location(location: &SourceLocation) -> Result<Self> {
        let metadata = &location.provider_meta_json;
        Self::new(
            metadata["share_code"].as_str().unwrap_or(&location.scope),
            metadata["receive_code"].as_str().unwrap_or_default(),
        )
    }
}

pub fn parse_share_link(input: &str) -> Result<P115ShareLink> {
    const HOSTS: [&str; 3] = ["115.com", "115cdn.com", "anxia.com"];
    let input = input.trim();
    for token in input.split(|ch: char| ch.is_whitespace() || "，。；）】》".contains(ch)) {
        let token = token.trim_matches(['(', ')', '<', '>', '[', ']', '"', '\'']);
        let url = if HOSTS
            .iter()
            .any(|host| token.starts_with(&format!("{host}/")))
        {
            Url::parse(&format!("https://{token}"))
        } else {
            Url::parse(token)
        };
        let Ok(url) = url else { continue };
        if !matches!(url.scheme(), "http" | "https")
            || !url.host_str().is_some_and(|host| HOSTS.contains(&host))
        {
            continue;
        }
        let Some(code) = url.path().strip_prefix("/s/") else {
            continue;
        };
        let password = url
            .query_pairs()
            .find(|(key, _)| matches!(key.as_ref(), "password" | "receive_code"))
            .map(|(_, value)| value.into_owned())
            .filter(|value| !value.is_empty())
            .or_else(|| extract_receive_code(input))
            .unwrap_or_default();
        return P115ShareLink::new(code.trim_end_matches('/'), &password);
    }
    Err(Error::InvalidInput("无效的 115 分享链接".into()))
}

fn extract_receive_code(input: &str) -> Option<String> {
    ["提取码", "访问码"].iter().find_map(|label| {
        let (_, rest) = input.split_once(label)?;
        let code: String = rest
            .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '：'))
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        (!code.is_empty()).then_some(code)
    })
}

pub fn normalize_offline_url(input: &str) -> Result<(VaultInputKind, String)> {
    let input = input.trim();
    if let Some((scheme, query)) = input.split_once(":?") {
        if scheme.eq_ignore_ascii_case("magnet") {
            return normalize_magnet(query).map(|url| (VaultInputKind::Magnet, url));
        }
    }
    if let Some((scheme, rest)) = input.split_once("://") {
        if scheme.eq_ignore_ascii_case("ed2k") {
            return normalize_ed2k(rest).map(|url| (VaultInputKind::Ed2k, url));
        }
    }
    Err(Error::InvalidInput("需要磁力或 ED2K 文件链接".into()))
}

fn normalize_magnet(query: &str) -> Result<String> {
    let mut pairs: Vec<_> = url::form_urlencoded::parse(query.as_bytes()).collect();
    let btih = pairs.iter_mut().find_map(|(key, value)| {
        if !key.eq_ignore_ascii_case("xt") {
            return None;
        }
        let (prefix, hash) = value.rsplit_once(':')?;
        let hash = prefix
            .eq_ignore_ascii_case("urn:btih")
            .then(|| hash.to_owned())?;
        Some((key, value, hash))
    });
    let Some((key, value, hash)) = btih else {
        return Err(Error::InvalidInput("磁力链接缺少 BTIH".into()));
    };
    let hexadecimal = hash.len() == 40 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
    let base32 = hash.len() == 32
        && hash
            .bytes()
            .all(|byte| matches!(byte.to_ascii_uppercase(), b'A'..=b'Z' | b'2'..=b'7'));
    if !hexadecimal && !base32 {
        return Err(Error::InvalidInput("磁力链接 BTIH 格式错误".into()));
    }
    *key = "xt".into();
    *value = format!("urn:btih:{}", hash.to_ascii_lowercase()).into();
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    Ok(format!("magnet:?{query}"))
}

fn normalize_ed2k(rest: &str) -> Result<String> {
    if let Some(file) = rest.strip_prefix("|file|") {
        let mut parts = file.splitn(4, '|');
        if let (Some(name), Some(size), Some(hash), Some(tail)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        {
            if !name.is_empty()
                && size.parse::<u64>().is_ok()
                && hash.len() == 32
                && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                && tail.ends_with('/')
            {
                return Ok(format!(
                    "ed2k://|file|{name}|{size}|{}|{tail}",
                    hash.to_ascii_lowercase()
                ));
            }
        }
    }
    Err(Error::InvalidInput("ED2K 文件链接格式错误".into()))
}
