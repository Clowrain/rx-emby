use crate::state::AppState;
use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::URL_SAFE, Engine as _};
use hmac::{Hmac, Mac};
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tracing::{debug, info, warn};

type HmacSha256 = Hmac<Sha256>;
#[derive(Debug)]
struct AlistUnauthorized;
impl std::fmt::Display for AlistUnauthorized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AList Unauthorized")
    }
}
impl std::error::Error for AlistUnauthorized {}
fn is_unauthorized(error: &anyhow::Error) -> bool {
    error.downcast_ref::<AlistUnauthorized>().is_some()
}

const MAX_API_JSON_BYTES: usize = 16 * 1024 * 1024;

async fn read_json_bounded<T: serde::de::DeserializeOwned>(
    mut response: reqwest::Response,
) -> Result<T> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_API_JSON_BYTES as u64)
    {
        return Err(anyhow!(
            "AList JSON 响应超过 {} 字节上限",
            MAX_API_JSON_BYTES
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > MAX_API_JSON_BYTES {
            return Err(anyhow!(
                "AList JSON 响应超过 {} 字节上限",
                MAX_API_JSON_BYTES
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn refresh_completed_since(request_started: Instant, last_refresh: Option<Instant>) -> bool {
    last_refresh.is_some_and(|refreshed_at| refreshed_at > request_started)
}

#[cfg(test)]
mod tests {
    use super::refresh_completed_since;
    use std::time::Instant;

    #[test]
    fn recognizes_refresh_completed_after_request_started() {
        let started = Instant::now();
        let completed = started + std::time::Duration::from_millis(1);

        assert!(refresh_completed_since(started, Some(completed)));
        assert!(!refresh_completed_since(started, Some(started)));
        assert!(!refresh_completed_since(started, None));
    }

    #[test]
    fn resolve_redirect_location_accepts_absolute_and_relative_http_urls() {
        assert_eq!(
            super::resolve_redirect_location(
                "http://127.0.0.1:5678",
                "https://cdnfhnfile.115cdn.net/test.mp4?t=1"
            )
            .unwrap(),
            "https://cdnfhnfile.115cdn.net/test.mp4?t=1"
        );
        assert_eq!(
            super::resolve_redirect_location("http://127.0.0.1:5678", "/p/test.mp4?sign=abc")
                .unwrap(),
            "http://127.0.0.1:5678/p/test.mp4?sign=abc"
        );
        assert!(super::resolve_redirect_location("http://127.0.0.1:5678", "file:///etc/passwd").is_err());
    }

    #[test]
    fn internal_alist_redirect_is_detected_for_same_host_and_private_ips() {
        assert!(super::is_internal_alist_redirect(
            "http://172.23.0.2:45678",
            "http://172.23.0.2:45678/d/test.mp4"
        ));
        assert!(super::is_internal_alist_redirect(
            "http://xiaoya.host:5678",
            "http://xiaoya.host:5678/p/test.mp4"
        ));
        assert!(!super::is_internal_alist_redirect(
            "http://172.23.0.2:45678",
            "https://cdnfhnfile.115cdn.net/test.mp4"
        ));
    }

    #[test]
    fn recognizes_ua_bound_cdn_urls_accurately() {
        assert!(super::is_ua_bound_cdn_url(
            "https://cdnfhnfile.115cdn.net/video.mkv?t=123"
        ));
        assert!(super::is_ua_bound_cdn_url(
            "https://d.pcs.baidu.com/file/test.mp4"
        ));
        assert!(!super::is_ua_bound_cdn_url(
            "https://cn-beijing-data.aliyundrive.net/test.mkv"
        ));
        assert!(!super::is_ua_bound_cdn_url(
            "https://pds-bj29.alicloudccp.com/test.mkv"
        ));
    }

    #[test]
    fn host_port_key_extracts_explicit_and_default_ports() {
        assert_eq!(
            super::host_port_key("http://172.17.0.2:45678/d/test.mkv").as_deref(),
            Some("172.17.0.2:45678")
        );
        assert_eq!(
            super::host_port_key("http://xiaoya.host/d/test.mkv").as_deref(),
            Some("xiaoya.host:80")
        );
        assert_eq!(
            super::host_port_key("https://cdn.example.com/a.mp4").as_deref(),
            Some("cdn.example.com:443")
        );
        assert_eq!(super::host_port_key("not-a-url"), None);
    }
}

fn host_port_key(target_url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(target_url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let port = parsed.port_or_known_default()?;
    Some(format!("{host}:{port}"))
}

fn should_retry_cold_start_timeout(err: &reqwest::Error) -> bool {
    err.is_timeout() && !err.is_connect()
}

/// 判断网盘 CDN 直链是否强绑定客户端 User-Agent（仅 115 与百度网盘 CDN 强校验 UA，阿里云盘/天翼/夸克/UC/移动等不校验 UA）
fn is_ua_bound_cdn_url(target_url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(target_url) else {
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

fn is_internal_alist_redirect(base_url: &str, target_url: &str) -> bool {
    let Ok(target) = reqwest::Url::parse(target_url) else {
        return false;
    };
    let Some(target_host) = target.host_str() else {
        return false;
    };
    if let Ok(base) = reqwest::Url::parse(base_url) {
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
    if let Ok(ip) = target_host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_private() || v4.is_link_local()
            }
            std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
        };
    }
    false
}

fn resolve_redirect_location(base_url: &str, location: &str) -> Result<String> {
    let resolved = if location.starts_with('/') {
        let base = reqwest::Url::parse(base_url).context("无效的 AList 基础地址")?;
        base.join(location).context("拼接 AList 重定向地址失败")?
    } else {
        reqwest::Url::parse(location).context("无效的 AList 重定向地址")?
    };
    if !matches!(resolved.scheme(), "http" | "https") || resolved.host_str().is_none() {
        return Err(anyhow!("非法的 AList 重定向协议: {}", resolved.scheme()));
    }
    Ok(resolved.to_string())
}

/// URL 路径段百分号编码字符集（保留 `/` 分隔符，安全编码中文、空格与 Emoji）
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

#[derive(Serialize)]
struct LoginReq<'a> {
    username: &'a str,
    password: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    otp_code: Option<&'a str>,
}

#[derive(Deserialize)]
struct AlistResp<T> {
    code: i32,
    message: String,
    data: Option<T>,
}

#[derive(Deserialize)]
struct LoginData {
    token: String,
}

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
struct FsListItem {
    name: String,
    size: i64,
    is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub redirect_url: String,
}

impl AppState {
    /// 获取有效 AList Token（带并发防雪崩锁）
    pub async fn get_alist_token(&self, force_refresh: bool) -> Result<String> {
        let request_started = Instant::now();
        if !force_refresh {
            let guard = self.alist_auth.current_token.read().await;
            if let Some(ref token) = *guard {
                return Ok(token.clone());
            }
        }

        // 加互斥锁防止并发请求同时触发多次登录
        let _lock = self.alist_auth.refresh_lock.lock().await;

        // 双重检查；强制刷新请求若等待期间已有请求完成刷新，则复用新 Token。
        if force_refresh {
            let last_refresh = *self.alist_auth.last_refresh_at.read().await;
            if refresh_completed_since(request_started, last_refresh) {
                if let Some(token) = self.alist_auth.current_token.read().await.as_ref() {
                    return Ok(token.clone());
                }
            }
        } else {
            let guard = self.alist_auth.current_token.read().await;
            if let Some(ref token) = *guard {
                return Ok(token.clone());
            }
        }

        let cfg = self.config.load();
        let login_url = format!("{}/api/auth/login", cfg.alist_base_url);
        let client = self.alist_client.load();

        let resp = client
            .post(&login_url)
            .json(&LoginReq {
                username: &cfg.alist_username,
                password: &cfg.alist_password,
                otp_code: None,
            })
            .send()
            .await
            .context("请求 AList 登录接口失败")?;

        let body: AlistResp<LoginData> = read_json_bounded(resp)
            .await
            .context("解析 AList 登录响应失败")?;
        if body.code != 200 {
            return Err(anyhow!(
                "AList 登录失败 (code={}): {}",
                body.code,
                body.message
            ));
        }

        let token = body
            .data
            .map(|d| d.token)
            .ok_or_else(|| anyhow!("AList 登录成功但未返回 token"))?;

        let mut guard = self.alist_auth.current_token.write().await;
        *guard = Some(token.clone());
        *self.alist_auth.last_refresh_at.write().await = Some(Instant::now());
        info!("AList 自动登录成功并已刷新内存 Token");
        Ok(token)
    }

    /// 结合路径前缀拼装最终在 AList 中的完整路径
    pub fn build_full_alist_path(&self, alist_path: &str) -> String {
        let cfg = self.config.load();
        if cfg.alist_path_prefix.is_empty() {
            alist_path.to_string()
        } else {
            format!("{}{}", cfg.alist_path_prefix, alist_path)
        }
    }

    /// 获取播放器 302 跳转直链（支持路径级转存防撞车锁、跨 UA 通用直链复用、Singleflight 并发合并、阶梯超时自动重试与 /d/ 签名降级）
    pub async fn resolve_playback_url(
        &self,
        path_hash: i64,
        alist_path: &str,
        client_ua: &str,
    ) -> Result<ResolvedStream> {
        let effective_ua = if client_ua.trim().is_empty() {
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36"
        } else {
            client_ua.trim()
        };

        let cache_key = format!("{}:{}", path_hash, effective_ua);
        if let Some(cached_url) = self.caches.alist_direct_urls.get(&cache_key).await {
            debug!(
                "⚡ [DirectURL HIT] path_hash={} 命中精确 UA 直链缓存",
                path_hash
            );
            return Ok(ResolvedStream {
                redirect_url: cached_url,
            });
        }
        if let Some(agnostic_url) = self.caches.alist_ua_agnostic_urls.get(&path_hash).await {
            debug!(
                "⚡ [DirectURL UA-Agnostic HIT] path_hash={} 跨 UA 命中免校验网盘直链缓存",
                path_hash
            );
            return Ok(ResolvedStream {
                redirect_url: agnostic_url,
            });
        }

        // 获取该 path_hash 的路径级互斥锁：
        // 当 PlaybackInfo（客户端 UI 的 UA）与 /Videos/:id/stream（播放器内核的 UA）先后到达时，
        // 严禁同时向小雅发起两个并发转存请求（避免小雅/ali2115 内部转存锁冲突导致首次拉起卡死）。
        let path_mutex = self
            .caches
            .alist_path_locks
            .get_with(path_hash, async { Arc::new( tokio::sync::Mutex::new(()) ) })
            .await;
        let _path_guard = path_mutex.lock().await;

        // 拿到路径锁后二次检查缓存：若前序 PlaybackInfo 预热刚完成且为免 UA 校验网盘（如阿里云盘/夸克/天翼），直接 0ms 复用！
        // 若为 115 等锁 UA 网盘，前序预热已完成最耗时的“分享转存到个人网盘”，接下来用播放器真实 UA 换链仅需 <200ms。
        if let Some(cached_url) = self.caches.alist_direct_urls.get(&cache_key).await {
            return Ok(ResolvedStream {
                redirect_url: cached_url,
            });
        }
        if let Some(agnostic_url) = self.caches.alist_ua_agnostic_urls.get(&path_hash).await {
            debug!(
                "⚡ [DirectURL Post-Lock HIT] path_hash={} 等待预热锁后直接复用直链",
                path_hash
            );
            return Ok(ResolvedStream {
                redirect_url: agnostic_url,
            });
        }

        let full_path = self.build_full_alist_path(alist_path);
        let db = self.db.clone();
        // Singleflight：同 UA 并发请求共享同一个换链 Future
        let final_url = self
            .caches
            .alist_direct_urls
            .try_get_with(cache_key, async {
                let total_start = Instant::now();
                // 优先与 Emby 一致直接请求小雅 /d/ 路径捕获 302 Location（触发 ali2115 等转存直链）
                let d_redirect = match self.call_alist_d_redirect(&full_path, effective_ua).await {
                    Ok(res) => res,
                    Err(e) => {
                        warn!(
                            "⚠️ [AList /d/ 失败] path={} | err={:#}，回退 /api/fs/get",
                            full_path, e
                        );
                        None
                    }
                };
                let (url, source) = if let Some(redirect_url) = d_redirect {
                    (redirect_url, "d_302")
                } else {
                    let fs_data =
                        match self.call_alist_fs_get(&full_path, effective_ua, false).await {
                            Ok(data) => data,
                            Err(e) if is_unauthorized(&e) => {
                                warn!("AList Token 失效，触发自动重登并重试 /api/fs/get");
                                self.call_alist_fs_get(&full_path, effective_ua, true)
                                    .await?
                            }
                            Err(e) => return Err(e),
                        };

                    let file_size = if fs_data.size > 0 {
                        Some(fs_data.size)
                    } else {
                        None
                    };
                    if let Some(sz) = file_size {
                        let db_clone = db.clone();
                        tokio::spawn(async move {
                            let _ = sqlx::query(
                                "UPDATE sync_files SET file_size_bytes = $1 WHERE path_hash = $2 AND file_size_bytes IS NULL",
                            )
                            .bind(sz)
                            .bind(path_hash)
                            .execute(&db_clone)
                            .await;
                        });
                    }

                    // 优先使用单跳网盘 CDN raw_url；若为空（强制中转网盘）则降级走 AList /d/ 签名直链
                    match fs_data.raw_url.filter(|u| !u.trim().is_empty()) {
                        Some(raw_url) => (raw_url, "fs_get_raw_url"),
                        None => {
                            let token = self.get_alist_token(false).await?;
                            let signed_url = self.build_signed_d_url(&full_path, &token, 14400)?;
                            (signed_url, "fs_get_signed_d")
                        }
                    }
                };

                let target_host = reqwest::Url::parse(&url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| "-".to_string());
                info!(
                    "🔗 [DirectURL FETCH] source={} | target_host={} | path={} | 换链总耗时={}ms",
                    source,
                    target_host,
                    full_path,
                    total_start.elapsed().as_millis()
                );
                Ok::<String, anyhow::Error>(url)
            })
            .await
            .map_err(|e| anyhow!("{}", e))?;

        let cfg = self.config.load();
        let is_internal = is_internal_alist_redirect(&cfg.alist_base_url, &final_url);
        if is_internal {
            let target_host = reqwest::Url::parse(&final_url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_else(|| "-".to_string());
            warn!(
                "⚠️ [DirectURL Internal] 最终直链仍指向内网地址 (target_host={})，公网客户端可能无法直接播放 | path={}",
                target_host, full_path
            );
        } else if !is_ua_bound_cdn_url(&final_url) {
            self.caches
                .alist_ua_agnostic_urls
                .insert(path_hash, final_url.clone())
                .await;
        }

        Ok(ResolvedStream {
            redirect_url: final_url,
        })
    }

    /// 零转存浪费的目录寻址预热：用户点进详情页/分集列表时，在后台对父目录执行只读 `/api/fs/list`，
    /// 让小雅提前把挂载目录树和分享文件列表加载进内存，并顺手把整季单集的真实文件体积批量回填到数据库。
    pub fn spawn_prewarm_media_dirs(self: &Arc<Self>, work_id: i64, season_number: Option<i32>) {
        let state = self.clone();
        tokio::spawn(async move {
            let sample_dirs: Vec<(i64, String, String)> = sqlx::query_as(
                r#"
                SELECT DISTINCT ON (sf.folder_id, sf.season_number) f.id, f.root_dir, d.sub_dir
                FROM sync_files sf
                JOIN sync_folders f ON f.id = sf.folder_id
                JOIN sync_dirs d ON d.folder_id = f.id AND d.sub_dir = sf.sub_dir
                WHERE f.work_id = $1 AND NOT f.is_ignored
                  AND ($2::int4 IS NULL OR sf.season_number = $2)
                ORDER BY sf.folder_id, sf.season_number,
                         COALESCE(sf.priority_override, sf.priority_score + f.priority_boost) DESC, sf.id
                LIMIT 4
                "#,
            )
            .bind(work_id)
            .bind(season_number)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();

            for (folder_id, root_dir, sub_dir) in sample_dirs {
                let parent_dir = crate::sync::compose_alist_path(&root_dir, &sub_dir, "");
                let full_dir = state.build_full_alist_path(if parent_dir.is_empty() { "/" } else { &parent_dir });
                if state
                    .caches
                    .alist_dir_prewarmed
                    .get(&full_dir)
                    .await
                    .is_some()
                {
                    continue;
                }

                let state_inner = state.clone();
                let dir_key = full_dir.clone();
                let _ = state
                    .caches
                    .alist_dir_prewarmed
                    .try_get_with(dir_key, async move {
                        let start = Instant::now();
                        let items = state_inner.call_alist_fs_list(&full_dir).await?;
                        let elapsed = start.elapsed().as_millis();

                        let mut sizes_by_name = std::collections::HashMap::new();
                        for item in &items {
                            if !item.is_dir && item.size > 0 {
                                sizes_by_name.entry(item.name.clone()).or_insert(item.size);
                            }
                        }
                        let (file_names, file_sizes): (Vec<_>, Vec<_>) =
                            sizes_by_name.into_iter().unzip();
                        let updated = if file_names.is_empty() {
                            0
                        } else {
                            sqlx::query(
                                r#"
                                UPDATE sync_files sf SET file_size_bytes = listing.file_size_bytes
                                FROM sync_folders f,
                                     unnest($2::text[], $3::bigint[]) AS listing(file_name, file_size_bytes)
                                WHERE sf.folder_id = f.id
                                  AND f.work_id = $1
                                  AND f.is_ignored = FALSE
                                  AND sf.file_name = listing.file_name
                                  AND sf.file_size_bytes IS NULL
                                  AND sf.folder_id = $4 AND sf.sub_dir = $5
                                "#,
                            )
                            .bind(work_id)
                            .bind(file_names)
                            .bind(file_sizes)
                            .bind(folder_id)
                            .bind(sub_dir)
                            .execute(&state_inner.db)
                            .await
                            .map(|result| result.rows_affected() as usize)
                            .unwrap_or_default()
                        };

                        info!(
                            "📂 [DirPrewarm] 小雅目录寻址预热完成: dir={} | 条目数={} | 回填体积={}条 | 耗时={}ms",
                            full_dir,
                            items.len(),
                            updated,
                            elapsed
                        );
                        Ok::<(), anyhow::Error>(())
                    })
                    .await;
            }
        });
    }

    async fn call_alist_fs_list(&self, full_dir: &str) -> Result<Vec<FsListItem>> {
        match self.call_alist_fs_list_inner(full_dir, false).await {
            Ok(items) => Ok(items),
            Err(e) if is_unauthorized(&e) => {
                warn!("AList Token 失效，触发自动重登并重试 /api/fs/list");
                self.call_alist_fs_list_inner(full_dir, true).await
            }
            Err(e) => Err(e),
        }
    }

    async fn call_alist_fs_list_inner(
        &self,
        full_dir: &str,
        force_refresh_token: bool,
    ) -> Result<Vec<FsListItem>> {
        let token = self.get_alist_token(force_refresh_token).await?;
        let cfg = self.config.load();
        let url = format!("{}/api/fs/list", cfg.alist_base_url);
        let client = self.alist_client.load();

        let resp = client
            .post(&url)
            .header("Authorization", &token)
            .json(&FsListReq {
                path: full_dir,
                password: "",
                page: 1,
                per_page: 0,
                refresh: false,
            })
            .send()
            .await
            .context("调用 AList /api/fs/list 失败")?;

        let status = resp.status();
        if status.as_u16() == 401 {
            return Err(AlistUnauthorized.into());
        }
        if !status.is_success() {
            return Err(anyhow!("AList /api/fs/list HTTP 错误: {}", status));
        }

        let body: AlistResp<FsListData> = read_json_bounded(resp)
            .await
            .context("解析 /api/fs/list 响应失败")?;
        if body.code == 401 {
            return Err(AlistUnauthorized.into());
        }
        if body.code != 200 {
            return Err(anyhow!(
                "AList fs/list 错误 (code={}): {}",
                body.code,
                body.message
            ));
        }

        Ok(body.data.and_then(|d| d.content).unwrap_or_default())
    }

    async fn call_alist_d_redirect(
        &self,
        full_path: &str,
        client_ua: &str,
    ) -> Result<Option<String>> {
        const MAX_INTERNAL_HOPS: usize = 5;
        // 单次请求阶梯超时（10 秒）：若冷资源首次触发小雅/ali2115 转存导致第 1 个连接挂起超过 10s，
        // 服务端内部自动发起第 2 次重试（在服务端内部完成“退出重进”的二次请求），避免死等 35s 拖死播放器。
        const FIRST_ATTEMPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
        const RETRY_ATTEMPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(12);

        let cfg = self.config.load();
        let encoded_path = utf8_percent_encode(full_path, PATH_ENCODE_SET).to_string();
        let mut current_url = format!("{}/d{}", cfg.alist_base_url, encoded_path);
        let client = self.alist_client.load();
        let mut tried_signed = false;

        for hop in 0..MAX_INTERNAL_HOPS {
            if hop > 0 {
                if let Some(hp_key) = host_port_key(&current_url) {
                    if self
                        .caches
                        .alist_unreachable_hosts
                        .get(&hp_key)
                        .await
                        .is_some()
                    {
                        warn!(
                            "⏭️ [AList /d/ 熔断跳过] target={} 近期建连不可达，直接回退 /api/fs/get | path={}",
                            hp_key, full_path
                        );
                        return Ok(None);
                    }
                }
            }

            let send_hop = |url: &str, timeout: std::time::Duration| {
                client
                    .get(url)
                    .header("User-Agent", client_ua)
                    .header("Range", "bytes=0-0")
                    .timeout(timeout)
                    .send()
            };

            let mut resp = match send_hop(&current_url, FIRST_ATTEMPT_TIMEOUT).await {
                Ok(resp) => resp,
                Err(first_err) if first_err.is_connect() => {
                    if hop > 0 {
                        if let Some(hp_key) = host_port_key(&current_url) {
                            self.caches
                                .alist_unreachable_hosts
                                .insert(hp_key.clone(), ())
                                .await;
                            warn!(
                                "⚠️ [AList /d/ 内网跳建连失败] target={} 不可达（疑似跨 Docker 网桥隔离，建议为 rx-emby 启用 network_mode: host），已熔断 5 分钟并回退 /api/fs/get | path={} | err={}",
                                hp_key, full_path, first_err
                            );
                            return Ok(None);
                        }
                    }
                    return Err(first_err).context("调用 AList /d/ 建连失败");
                }
                Err(first_err) if should_retry_cold_start_timeout(&first_err) => {
                    warn!(
                        "⏳ [AList /d/ 冷启动首次 10s 超时] path={} | hop={}，服务端自动发起二次重连捕获已转存直链",
                        full_path,
                        hop + 1
                    );
                    send_hop(&current_url, RETRY_ATTEMPT_TIMEOUT)
                        .await
                        .context("调用 AList /d/ 二次重试捕获直链失败")?
                }
                Err(err) => return Err(err).context("调用 AList /d/ 捕获直链失败"),
            };

            if hop == 0 && !tried_signed && matches!(resp.status().as_u16(), 401 | 403) {
                tried_signed = true;
                let token = self.get_alist_token(false).await?;
                current_url = self.build_signed_d_url(full_path, &token, 14400)?;
                resp = match send_hop(&current_url, FIRST_ATTEMPT_TIMEOUT).await {
                    Ok(resp) => resp,
                    Err(first_err) if should_retry_cold_start_timeout(&first_err) => {
                        warn!(
                            "⏳ [AList 签名 /d/ 冷启动首次 10s 超时] path={}，服务端自动发起二次重连",
                            full_path
                        );
                        send_hop(&current_url, RETRY_ATTEMPT_TIMEOUT)
                            .await
                            .context("调用 AList 签名 /d/ 二次重试捕获直链失败")?
                    }
                    Err(err) => return Err(err).context("调用 AList 签名 /d/ 捕获直链失败"),
                };
            }

            if !resp.status().is_redirection() {
                warn!(
                    "⚠️ [AList /d/ 未返回重定向] path={} | hop={} | status={}，回退 /api/fs/get",
                    full_path,
                    hop + 1,
                    resp.status()
                );
                return Ok(None);
            }

            let Some(location) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                warn!(
                    "⚠️ [AList /d/ 重定向缺少 Location] path={} | hop={}",
                    full_path,
                    hop + 1
                );
                return Ok(None);
            };
            let resolved = resolve_redirect_location(&cfg.alist_base_url, location)?;
            let host = reqwest::Url::parse(&resolved)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_else(|| "-".to_string());

            if is_internal_alist_redirect(&cfg.alist_base_url, &resolved) {
                if resolved == current_url {
                    warn!(
                        "⚠️ [AList /d/ 出现自跳转] path={} | hop={} | target_host={}，回退 /api/fs/get",
                        full_path,
                        hop + 1,
                        host
                    );
                    return Ok(None);
                }
                info!(
                    "↪️ [AList /d/ 内网跳] path={} | hop={} | status={} | target_host={}",
                    full_path,
                    hop + 1,
                    resp.status(),
                    host
                );
                current_url = resolved;
                continue;
            }

            info!(
                "↪️ [AList /d/ 302] path={} | hop={} | status={} | target_host={}",
                full_path,
                hop + 1,
                resp.status(),
                host
            );
            return Ok(Some(resolved));
        }

        warn!(
            "⚠️ [AList /d/ 超过最大跳转次数] path={}，回退 /api/fs/get",
            full_path
        );
        Ok(None)
    }

    async fn call_alist_fs_get(
        &self,
        full_path: &str,
        client_ua: &str,
        force_refresh_token: bool,
    ) -> Result<FsGetData> {
        let token = self.get_alist_token(force_refresh_token).await?;
        let cfg = self.config.load();
        let url = format!("{}/api/fs/get", cfg.alist_base_url);
        let client = self.alist_client.load();

        let resp = client
            .post(&url)
            .header("Authorization", &token)
            .header("User-Agent", client_ua) // 关键：透传播放器真实 UA，防止网盘 CDN 403
            .json(&FsGetReq {
                path: full_path,
                password: "",
            })
            .send()
            .await
            .context("调用 AList /api/fs/get 失败")?;

        let status = resp.status();
        if status.as_u16() == 401 {
            return Err(AlistUnauthorized.into());
        }
        if !status.is_success() {
            return Err(anyhow!("AList /api/fs/get HTTP 错误: {}", status));
        }

        let body: AlistResp<FsGetData> = read_json_bounded(resp)
            .await
            .context("解析 /api/fs/get 响应失败")?;
        if body.code == 401 {
            return Err(AlistUnauthorized.into());
        }
        if body.code != 200 {
            return Err(anyhow!(
                "AList fs/get 错误 (code={}): {}",
                body.code,
                body.message
            ));
        }

        body.data
            .ok_or_else(|| anyhow!("AList fs/get 未返回文件数据"))
    }

    /// 本地计算 AList /d/ 路径的 HMAC-SHA256 签名直链（用于强制中转网盘兜底）
    pub fn build_signed_d_url(
        &self,
        full_path: &str,
        token: &str,
        expire_sec: u64,
    ) -> Result<String> {
        let cfg = self.config.load();
        let expire_ts = if expire_sec == 0 {
            0
        } else {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                + expire_sec
        };

        let to_sign = format!("{}:{}", full_path, expire_ts);
        let mut mac = HmacSha256::new_from_slice(token.as_bytes())
            .map_err(|_| anyhow!("初始化 HMAC-SHA256 失败"))?;
        mac.update(to_sign.as_bytes());
        let signature = URL_SAFE.encode(mac.finalize().into_bytes());
        let sign_param = format!("{}:{}", signature, expire_ts);

        let encoded_path = utf8_percent_encode(full_path, PATH_ENCODE_SET).to_string();
        Ok(format!(
            "{}/d{}?sign={}",
            cfg.alist_base_url, encoded_path, sign_param
        ))
    }
}
