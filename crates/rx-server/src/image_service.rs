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
use std::{io::ErrorKind, sync::Arc, time::Duration};
use tokio::{fs, sync::Mutex};
use url::Url;
use uuid::Uuid;
use xxhash_rust::xxh3::xxh3_64;

type ImageResult<T> = Result<T, (StatusCode, String)>;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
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

    async fn item_image(&self, subject: ImageSubject<'_>) -> ImageResult<(Vec<u8>, &'static str)> {
        let ImageSubject::Item {
            user,
            id,
            image_type,
            index,
        } = subject
        else {
            return Ok((AVATAR.as_bytes().to_vec(), "image/svg+xml"));
        };
        let item = self
            .repos
            .detail(user, id, &CatalogQuery::default())
            .await
            .map_err(image_error)?
            .ok_or_else(missing)?;
        let path = if image_type.eq_ignore_ascii_case("Backdrop") {
            let index = index
                .unwrap_or("0")
                .parse::<usize>()
                .map_err(|_| missing())?;
            item["BackdropImageTags"]
                .get(index)
                .and_then(serde_json::Value::as_str)
        } else {
            if index.is_some_and(|index| index != "0") {
                return Err(missing());
            }
            item["ImageTags"]["Primary"].as_str()
        }
        .ok_or_else(missing)?;
        if let Some(path) = path.strip_prefix("covers/") {
            return crate::assets::cover(path).ok_or_else(missing);
        }
        let name = path.trim_start_matches('/');
        if name.contains(['/', '\\', '?', '#', '%']) {
            return Err(missing());
        }
        let mime = match name
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
            .as_deref()
        {
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("png") => "image/png",
            Some("webp") => "image/webp",
            _ => return Err(missing()),
        };
        let id = item["Id"].as_str().unwrap_or(id);
        let key = format!(
            "{:016x}-{:016x}",
            xxh3_64(id.as_bytes()),
            xxh3_64(name.as_bytes())
        );
        let bytes = self
            .downloads
            .run(key.clone(), self.read_or_fetch(&key, name))
            .await?;
        Ok((bytes, mime))
    }

    async fn read_or_fetch(&self, key: &str, name: &str) -> ImageResult<Vec<u8>> {
        let path = self.config.cache_dir.join(key);
        if self.config.disk_cache_enabled {
            match fs::read(&path).await {
                Ok(bytes) => {
                    sqlx::query(
                        "UPDATE image_cache_index SET last_accessed_at = ? WHERE cache_key = ?",
                    )
                    .bind(chrono::Utc::now())
                    .bind(key)
                    .execute(self.repos.db.write_pool())
                    .await
                    .map_err(image_error)?;
                    return Ok(bytes);
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(image_error(error)),
            }
        }
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| missing())?
            .pop_if_empty()
            .push("original")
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
            self.store(key, &bytes).await.map_err(image_error)?;
        }
        Ok(bytes)
    }

    async fn store(&self, key: &str, bytes: &[u8]) -> anyhow::Result<()> {
        let _guard = self.disk.lock().await;
        fs::create_dir_all(&self.config.cache_dir).await?;
        let temp = self
            .config
            .cache_dir
            .join(Uuid::new_v4().simple().to_string());
        fs::write(&temp, bytes).await?;
        fs::rename(&temp, self.config.cache_dir.join(key)).await?;
        sqlx::query(
            "INSERT INTO image_cache_index (cache_key, local_rel_path, size_bytes, last_accessed_at)
             VALUES (?1, ?1, ?2, ?3) ON CONFLICT(cache_key) DO UPDATE SET
             size_bytes = excluded.size_bytes, last_accessed_at = excluded.last_accessed_at",
        ).bind(key).bind(bytes.len() as i64).bind(chrono::Utc::now())
            .execute(self.repos.db.write_pool()).await?;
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
            let rows: Vec<(String, i64)> = sqlx::query_as(
                "SELECT cache_key, size_bytes FROM image_cache_index ORDER BY last_accessed_at, cache_key LIMIT 100",
            ).fetch_all(pool).await?;
            if rows.is_empty() {
                break;
            }
            for (key, size) in rows {
                self.remove_cached(&key).await?;
                remaining -= size;
                if remaining <= (max * self.config.evict_low_watermark) as i64 {
                    break;
                }
            }
        }
        Ok(())
    }

    async fn remove_cached(&self, key: &str) -> anyhow::Result<()> {
        if key.len() == 33
            && key
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        {
            match fs::remove_file(self.config.cache_dir.join(key)).await {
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
                (header::CACHE_CONTROL, "private, max-age=600".into()),
            ],
            body,
        )
            .into_response())
    }

    async fn invalidate_item(&self, id: &str) {
        let _guard = self.disk.lock().await;
        let pattern = format!("{:016x}-%", xxh3_64(id.as_bytes()));
        let keys = sqlx::query_scalar::<_, String>(
            "SELECT cache_key FROM image_cache_index WHERE cache_key LIKE ?",
        )
        .bind(pattern)
        .fetch_all(self.repos.db.read_pool())
        .await;
        match keys {
            Ok(keys) => {
                for key in keys {
                    if let Err(error) = self.remove_cached(&key).await {
                        tracing::warn!(%error, %id, "无法移除图片缓存");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, %id, "无法查询图片缓存"),
        }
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
