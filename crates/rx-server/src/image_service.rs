use crate::adapters::Repositories;
use async_trait::async_trait;
use axum::{
    body::Body,
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
};
use rx_core::{
    cache::Singleflight,
    config::{ImageCacheSection, TmdbSection},
};
use rx_emby_api::{CatalogQuery, CatalogRepo, ImageBackend, ImageRequest, ImageSubject};
use std::{
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{fs, sync::Mutex};
use url::Url;
use uuid::Uuid;
use xxhash_rust::xxh3::xxh3_64;

type ImageResult<T> = Result<T, (StatusCode, String)>;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const POSTER_SIZE: &str = "w500";
const BACKDROP_SIZE: &str = "w1280";
const AVATAR: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96"><rect width="96" height="96" rx="18" fill="#263246"/><circle cx="48" cy="35" r="15" fill="#b9c7dc"/><path d="M20 80a28 28 0 0 1 56 0" fill="#b9c7dc"/></svg>"##;

pub(crate) struct ImageService {
    repos: Arc<Repositories>,
    config: ImageCacheSection,
    base: Url,
    http: reqwest::Client,
    downloads: Singleflight<String>,
    disk: Mutex<()>,
}

impl ImageService {
    pub fn new(
        repos: Arc<Repositories>,
        config: ImageCacheSection,
        tmdb: &TmdbSection,
    ) -> anyhow::Result<Self> {
        let base = Url::parse(&format!("{}/", tmdb.image_base_url.trim_end_matches('/')))?;
        anyhow::ensure!(
            matches!(base.scheme(), "https" | "http") && base.host().is_some(),
            "图片源须为 HTTP(S) 地址"
        );
        let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(30));
        if !tmdb.proxy_url.is_empty() {
            builder = builder.proxy(reqwest::Proxy::all(&tmdb.proxy_url)?);
        }
        Ok(Self {
            repos,
            config,
            base,
            http: builder.build()?,
            downloads: Singleflight::default(),
            disk: Mutex::new(()),
        })
    }

    async fn resolve_image_path(&self, subject: ImageSubject<'_>) -> ImageResult<(String, String, &'static str)> {
        let ImageSubject::Item {
            user,
            id,
            image_type,
            index,
        } = subject
        else {
            return Err(missing());
        };
        let is_backdrop = image_type.eq_ignore_ascii_case("Backdrop");
        if is_backdrop {
            let idx = index.unwrap_or("0").parse::<usize>().map_err(|_| missing())?;
            if idx > 0 && parse_work_id(id).is_some() {
                return Err(missing());
            }
        } else if index.is_some_and(|value| value != "0") {
            return Err(missing());
        }

        // 高频作品海报直接走主键单行查询，保留可见性校验并避开完整详情子查询。
        if let Some(work_id) = parse_work_id(id) {
            let row: Option<(Option<String>, Option<String>, String, i64)> = sqlx::query_as(
                "SELECT poster_path, backdrop_path, category, active_folder_count
                 FROM media_works WHERE id = ?",
            )
            .bind(work_id)
            .fetch_optional(self.repos.db.read_pool())
            .await
            .map_err(image_error)?;
            let (poster, backdrop, category, active_folders) = row.ok_or_else(missing)?;
            let visible = active_folders > 0
                && (user.is_admin
                    || user
                        .allowed_categories
                        .iter()
                        .any(|allowed| allowed == "*" || allowed == &category));
            if !visible {
                return Err(missing());
            }
            let raw = if is_backdrop { backdrop } else { poster }.ok_or_else(missing)?;
            let size = if is_backdrop { BACKDROP_SIZE } else { POSTER_SIZE };
            return Ok((format!("work_{work_id}"), raw, size));
        }

        let item = self
            .repos
            .detail(user, id, &CatalogQuery::default())
            .await
            .map_err(image_error)?
            .ok_or_else(missing)?;
        let raw = if is_backdrop {
            let idx = index.unwrap_or("0").parse::<usize>().map_err(|_| missing())?;
            item["BackdropImageTags"]
                .get(idx)
                .and_then(serde_json::Value::as_str)
        } else {
            item["ImageTags"]["Primary"].as_str()
        }
        .ok_or_else(missing)?;
        let resolved_id = item["Id"].as_str().unwrap_or(id).to_owned();
        let size = if is_backdrop { BACKDROP_SIZE } else { POSTER_SIZE };
        Ok((resolved_id, raw.to_owned(), size))
    }

    async fn item_image(&self, subject: ImageSubject<'_>) -> ImageResult<(Vec<u8>, &'static str)> {
        if matches!(subject, ImageSubject::DefaultUserAvatar) {
            return Ok((AVATAR.as_bytes().to_vec(), "image/svg+xml"));
        }
        let (resolved_id, path, size) = self.resolve_image_path(subject).await?;
        if let Some(cover_path) = path.strip_prefix("covers/") {
            return crate::assets::cover(cover_path).ok_or_else(missing);
        }
        let name = path.trim_start_matches('/');
        if name.is_empty() || name.contains(['/', '\\', '?', '#', '%']) {
            return Err(missing());
        }
        let mime = mime_for_name(name).ok_or_else(missing)?;
        let cache_key = format!("{size}/{name}");
        let legacy_key = format!(
            "{:016x}-{:016x}",
            xxh3_64(resolved_id.as_bytes()),
            xxh3_64(name.as_bytes())
        );
        let bytes = self
            .downloads
            .run(
                cache_key.clone(),
                self.read_or_fetch(&cache_key, &legacy_key, size, name),
            )
            .await?;
        Ok((bytes, mime))
    }

    async fn read_or_fetch(
        &self,
        cache_key: &str,
        legacy_key: &str,
        size: &str,
        name: &str,
    ) -> ImageResult<Vec<u8>> {
        let sharded_rel = shard_rel_path(size, name);
        if self.config.disk_cache_enabled {
            let candidates = [
                self.config.cache_dir.join(&sharded_rel),
                self.config.cache_dir.join(size).join(name),
                self.config.cache_dir.join(legacy_key),
            ];
            for path in candidates {
                match fs::read(&path).await {
                    Ok(bytes) => return Ok(bytes),
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(image_error(error)),
                }
            }
        }
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| missing())?
            .pop_if_empty()
            .push(size)
            .push(name);
        let mut response = self.http.get(url).send().await.map_err(upstream)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Err(missing());
        }
        response = response.error_for_status().map_err(upstream)?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(upstream)? {
            if bytes.len() + chunk.len() > MAX_IMAGE_BYTES {
                return Err((StatusCode::BAD_GATEWAY, "上游图片超过 16 MiB".into()));
            }
            bytes.extend_from_slice(&chunk);
        }
        if self.config.disk_cache_enabled {
            if let Err(error) = self.store(cache_key, &sharded_rel, &bytes).await {
                tracing::warn!(%error, cache_key, "写入图片磁盘缓存失败");
            }
        }
        Ok(bytes)
    }

    async fn store(&self, cache_key: &str, rel_path: &str, bytes: &[u8]) -> anyhow::Result<()> {
        let _guard = self.disk.lock().await;
        let target = self.config.cache_dir.join(rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).await?;
        }
        let temp = target.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
        if let Err(error) = fs::write(&temp, bytes).await {
            let _ = fs::remove_file(&temp).await;
            return Err(error.into());
        }
        if let Err(error) = fs::rename(&temp, &target).await {
            let _ = fs::remove_file(&temp).await;
            return Err(error.into());
        }
        sqlx::query(
            "INSERT INTO image_cache_index (cache_key, local_rel_path, size_bytes, last_accessed_at)
             VALUES (?1, ?2, ?3, ?4) ON CONFLICT(cache_key) DO UPDATE SET
             local_rel_path = excluded.local_rel_path,
             size_bytes = excluded.size_bytes,
             last_accessed_at = excluded.last_accessed_at",
        )
        .bind(cache_key)
        .bind(rel_path)
        .bind(bytes.len() as i64)
        .bind(chrono::Utc::now())
        .execute(self.repos.db.write_pool())
        .await?;
        self.evict().await
    }

    async fn evict(&self) -> anyhow::Result<()> {
        let pool = self.repos.db.write_pool();
        let total: i64 =
            sqlx::query_scalar("SELECT COALESCE(SUM(size_bytes), 0) FROM image_cache_index")
                .fetch_one(pool)
                .await?;
        let max = self.config.max_size_mb.saturating_mul(1024 * 1024) as f64;
        if total as f64 <= max * self.config.evict_high_watermark {
            return Ok(());
        }
        let mut remaining = total;
        while remaining > (max * self.config.evict_low_watermark) as i64 {
            let rows: Vec<(String, String, i64)> = sqlx::query_as(
                "SELECT cache_key, local_rel_path, size_bytes FROM image_cache_index
                 ORDER BY last_accessed_at, cache_key LIMIT 100",
            )
            .fetch_all(pool)
            .await?;
            if rows.is_empty() {
                break;
            }
            for (key, rel_path, size) in rows {
                self.remove_cached(&key, &rel_path).await?;
                remaining -= size;
                if remaining <= (max * self.config.evict_low_watermark) as i64 {
                    break;
                }
            }
        }
        Ok(())
    }

    async fn remove_cached(&self, key: &str, rel_path: &str) -> anyhow::Result<()> {
        if let Some(full) = safe_cache_path(&self.config.cache_dir, rel_path) {
            match fs::remove_file(full).await {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        sqlx::query("DELETE FROM image_cache_index WHERE cache_key = ?")
            .bind(key)
            .execute(self.repos.db.write_pool())
            .await?;
        Ok(())
    }
}

#[async_trait]
impl ImageBackend for ImageService {
    async fn image(&self, request: ImageRequest<'_>) -> ImageResult<Response> {
        let (bytes, mime) = self.item_image(request.subject).await?;
        let tag = format!("\"{:016x}\"", xxh3_64(&bytes));
        if request
            .headers
            .get(header::IF_NONE_MATCH)
            .is_some_and(|value| value == tag.as_str())
        {
            return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, tag)]).into_response());
        }
        let length = bytes.len().to_string();
        let body = if request.method == Method::HEAD {
            Body::empty()
        } else {
            Body::from(bytes)
        };
        Ok((
            [
                (header::CONTENT_TYPE, mime.to_owned()),
                (header::CONTENT_LENGTH, length),
                (header::ETAG, tag),
                (header::CACHE_CONTROL, "private, max-age=86400".into()),
            ],
            body,
        )
            .into_response())
    }

    async fn invalidate_item(&self, id: &str) {
        let _guard = self.disk.lock().await;
        let pattern = format!("{:016x}-%", xxh3_64(id.as_bytes()));
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT cache_key, local_rel_path FROM image_cache_index WHERE cache_key LIKE ?",
        )
        .bind(pattern)
        .fetch_all(self.repos.db.read_pool())
        .await;
        match rows {
            Ok(rows) => {
                for (key, rel_path) in rows {
                    if let Err(error) = self.remove_cached(&key, &rel_path).await {
                        tracing::warn!(%error, %id, "无法移除图片缓存");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, %id, "无法查询图片缓存"),
        }
    }
}

fn parse_work_id(raw: &str) -> Option<i64> {
    raw.strip_prefix("work_")
        .or_else(|| raw.strip_prefix("media_"))
        .and_then(|value| value.parse().ok())
}

fn shard_rel_path(size: &str, name: &str) -> String {
    let shard = (xxh3_64(name.as_bytes()) & 0xff) as u8;
    format!("{size}/{shard:02x}/{name}")
}

fn safe_cache_path(base: &Path, rel: &str) -> Option<PathBuf> {
    let path = Path::new(rel);
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(base.join(path))
}

fn mime_for_name(name: &str) -> Option<&'static str> {
    match name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg" | "jpeg") => Some("image/jpeg"),
        Some("png") => Some("image/png"),
        Some("webp") => Some("image/webp"),
        _ => None,
    }
}

fn missing() -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, "暂无图片".into())
}

fn image_error(error: impl std::fmt::Display) -> (StatusCode, String) {
    tracing::warn!(%error, "读取图片失败");
    (StatusCode::INTERNAL_SERVER_ERROR, "读取图片失败".into())
}

fn upstream(error: reqwest::Error) -> (StatusCode, String) {
    tracing::warn!(error = %error.without_url(), "图片源请求失败");
    (StatusCode::BAD_GATEWAY, "图片源请求失败".into())
}
