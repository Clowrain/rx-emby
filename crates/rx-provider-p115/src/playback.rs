use crate::{
    client::{check_response, P115Account, P115Error},
    share::PAGE_SIZE,
    types::{identifier, number, valid_code, valid_id},
    P115Provider, P115ShareLink,
};
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use rx_core::{
    cache::{Cache, Singleflight},
    Error, Result,
};
use rx_provider::{PlaybackRequest, PlaybackResolver, PlaybackResponse, ProviderKind};
use std::{collections::HashSet, time::Duration};
use xxhash_rust::xxh3::xxh3_64;

const CACHE_CAPACITY: u64 = 4096;
const DIRECT_URL_TTL: u64 = 60;

#[derive(Clone, PartialEq, Eq, Hash)]
enum Resource {
    Drive(String),
    Share {
        share: P115ShareLink,
        file_id: String,
    },
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct DirectUrlKey {
    resource: Resource,
    user_agent: String,
}

#[derive(Clone)]
struct TempFile {
    pick_code: String,
    expires_at: DateTime<Utc>,
}

struct DriveFile {
    id: String,
    pick_code: Option<String>,
    sha1: Option<String>,
    created_at: Option<i64>,
}

impl DriveFile {
    fn matches_sha1(&self, sha1: &str) -> bool {
        self.sha1
            .as_deref()
            .is_some_and(|actual| actual.eq_ignore_ascii_case(sha1))
    }
}

pub(crate) struct PlaybackCache {
    urls: Cache<DirectUrlKey, PlaybackResponse>,
    temp_files: Cache<Resource, TempFile>,
    path_locks: Singleflight<Resource>,
    // share/receive 不保证返回新 ID，转存、续期和回收必须串行。
    receive_lock: tokio::sync::Mutex<()>,
}

impl PlaybackCache {
    pub(crate) fn new(temp_ttl: u64) -> Self {
        Self {
            urls: Cache::builder()
                .max_capacity(CACHE_CAPACITY)
                .time_to_live(Duration::from_secs(DIRECT_URL_TTL))
                .build(),
            temp_files: Cache::builder()
                .max_capacity(CACHE_CAPACITY)
                .time_to_live(Duration::from_secs(temp_ttl))
                .build(),
            path_locks: Singleflight::default(),
            receive_lock: tokio::sync::Mutex::new(()),
        }
    }

    async fn cached_url(&self, key: &DirectUrlKey) -> Option<PlaybackResponse> {
        self.urls
            .get(key)
            .await
            .filter(|entry| entry.expires_at.is_some_and(|expiry| expiry > Utc::now()))
    }
}

#[async_trait]
impl PlaybackResolver for P115Provider {
    async fn resolve_playback(&self, request: &PlaybackRequest) -> Result<PlaybackResponse> {
        let resource = Resource::from_request(request)?;
        let key = DirectUrlKey {
            resource: resource.clone(),
            user_agent: request.user_agent.clone(),
        };
        if let Some(response) = self.playback.cached_url(&key).await {
            return Ok(response);
        }
        self.playback
            .path_locks
            .run(resource.clone(), async {
                if let Some(response) = self.playback.cached_url(&key).await {
                    return Ok(response);
                }
                let response = self.resolve_direct_url(&resource, request).await?;
                self.playback.urls.insert(key, response.clone()).await;
                Ok(response)
            })
            .await
    }
}

impl Resource {
    fn from_request(request: &PlaybackRequest) -> Result<Self> {
        let source = &request.source;
        let metadata = &source.provider_meta_json;
        match source.source_provider {
            ProviderKind::P115Drive => {
                let code = metadata["pick_code"].as_str().unwrap_or(&source.path);
                if !valid_code(code) {
                    return Err(Error::InvalidInput("115 pick code 无效".into()));
                }
                Ok(Self::Drive(code.into()))
            }
            ProviderKind::P115Share => {
                let id = identifier(&metadata["file_id"]).unwrap_or_else(|| source.path.clone());
                if !valid_id(&id) {
                    return Err(Error::InvalidInput("115 分享文件 ID 无效".into()));
                }
                Ok(Self::Share {
                    share: P115ShareLink::from_location(source)?,
                    file_id: id,
                })
            }
            provider => Err(Error::UnsupportedCapability {
                provider,
                capability: "playback",
            }),
        }
    }
}

impl P115Provider {
    async fn resolve_direct_url(
        &self,
        resource: &Resource,
        request: &PlaybackRequest,
    ) -> Result<PlaybackResponse> {
        let temp = match resource {
            Resource::Drive(_) => None,
            Resource::Share { share, file_id } => {
                Some(self.temp_file(resource, share, file_id, request).await?)
            }
        };
        let pick_code = match (resource, &temp) {
            (Resource::Drive(pick_code), _) => pick_code,
            (_, Some(file)) => &file.pick_code,
            _ => return Err(P115Error::InvalidResponse("临时文件 pick code").into()),
        };
        let mut response = self
            .client
            .download_url(pick_code, &request.user_agent)
            .await?;
        let now = Utc::now();
        let expiry = now + TimeDelta::seconds(DIRECT_URL_TTL as i64);
        let expiry = response
            .expires_at
            .map_or(expiry, |upstream| expiry.min(upstream));
        let expiry = temp.map_or(expiry, |file| expiry.min(file.expires_at));
        if expiry <= now {
            return Err(P115Error::InvalidResponse("可用的直链过期时间").into());
        }
        response.expires_at = Some(expiry);
        Ok(response)
    }

    async fn temp_file(
        &self,
        resource: &Resource,
        share: &P115ShareLink,
        file_id: &str,
        request: &PlaybackRequest,
    ) -> Result<TempFile> {
        if let Some(file) = self.playback.temp_files.get(resource).await {
            if file.expires_at > Utc::now() {
                return Ok(file);
            }
        }
        let ttl = self.temp_file_ttl()?;
        let cid = self.temp_play_cid()?;
        let metadata = &request.source.provider_meta_json;
        let parent_id = identifier(&metadata["parent_id"]).unwrap_or_else(|| "0".into());
        let source = self
            .list_share_directory(share, &parent_id)
            .await?
            .into_iter()
            .find(|entry| !entry.is_directory && entry.source.path == file_id)
            .ok_or_else(|| Error::NotFound("115 分享文件".into()))?;
        let sha1 = source.source.provider_meta_json["sha1"]
            .as_str()
            .filter(|sha1| !sha1.is_empty());
        let _guard = self.lock_temp_files().await;
        let source_hash = xxh3_64(request.source.path.as_bytes()) as i64;
        let temp = self
            .receive_temp_file(share, file_id, cid, sha1, source_hash, ttl)
            .await?;
        self.playback
            .temp_files
            .insert(resource.clone(), temp.clone())
            .await;
        Ok(temp)
    }

    async fn receive_temp_file(
        &self,
        share: &P115ShareLink,
        file_id: &str,
        cid: &str,
        sha1: Option<&str>,
        source_hash: i64,
        ttl: TimeDelta,
    ) -> Result<TempFile> {
        let files = self.list_drive_files(cid).await?;
        if let Some(sha1) = sha1 {
            for file in files
                .iter()
                .filter(|file| file.matches_sha1(sha1) && file.pick_code.is_some())
            {
                match self.register_temp_file(file, source_hash, ttl).await {
                    Err(Error::Conflict(_)) => continue,
                    result => return result,
                }
            }
        }
        let before = files.into_iter().map(|file| file.id).collect();
        self.receive_share_items(share, file_id, cid).await?;
        let file = find_received_file(self.list_drive_files(cid).await?, &before, sha1)?;
        self.register_temp_file(&file, source_hash, ttl).await
    }

    async fn register_temp_file(
        &self,
        file: &DriveFile,
        source_hash: i64,
        ttl: TimeDelta,
    ) -> Result<TempFile> {
        let pick_code = file
            .pick_code
            .clone()
            .ok_or(P115Error::InvalidResponse("临时文件 pick code"))?;
        let expires_at = Utc::now()
            .checked_add_signed(ttl)
            .ok_or_else(|| Error::InvalidInput("115 周转文件 TTL 超出时间范围".into()))?;
        self.vault_repo
            .record_p115_temp_file(&file.id, source_hash, expires_at.timestamp())
            .await?;
        Ok(TempFile {
            pick_code,
            expires_at,
        })
    }

    fn temp_file_ttl(&self) -> Result<TimeDelta> {
        i64::try_from(self.client.config().temp_file_ttl_sec)
            .ok()
            .and_then(TimeDelta::try_seconds)
            .filter(|ttl| *ttl > TimeDelta::zero())
            .ok_or_else(|| Error::InvalidInput("115 周转文件 TTL 无效".into()))
    }

    fn temp_play_cid(&self) -> Result<&str> {
        let config = self.client.config();
        let cid = config.temp_play_cid.as_str();
        if !valid_id(cid) || cid == config.inbox_cid {
            return Err(Error::InvalidInput("115 播放周转目录 ID 无效".into()));
        }
        Ok(cid)
    }

    /// 持锁直到周转文件完成登记或删除，避免回收与播放交叉。
    pub async fn lock_temp_files(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.playback.receive_lock.lock().await
    }

    pub async fn expired_temp_file_ids(&self, now: i64) -> Result<Vec<String>> {
        if self.client.config().temp_play_cid.is_empty() {
            return Ok(Vec::new());
        }
        let cutoff = now - self.temp_file_ttl()?.num_seconds();
        Ok(self
            .list_drive_files(self.temp_play_cid()?)
            .await?
            .into_iter()
            .filter(|file| {
                file.created_at
                    .is_some_and(|time| time > 0 && time <= cutoff)
            })
            .map(|file| file.id)
            .collect())
    }

    async fn list_drive_files(&self, cid: &str) -> Result<Vec<DriveFile>> {
        let mut files = Vec::new();
        let mut offset = 0_i64;
        loop {
            let request = self.client.get("/files").query(&[
                ("cid", cid),
                ("show_dir", "0"),
                ("offset", &offset.to_string()),
                ("limit", &PAGE_SIZE.to_string()),
            ]);
            let response = self.client.read(request, P115Account::Vip).await?;
            check_response(&response, "files")?;
            let list = response["data"]
                .as_array()
                .ok_or(P115Error::InvalidResponse("网盘文件列表"))?;
            let count =
                number(&response["count"]).ok_or(P115Error::InvalidResponse("网盘文件总数"))?;
            files.extend(list.iter().filter_map(|entry| {
                if identifier(&entry["cid"]).as_deref() != Some(cid) {
                    return None;
                }
                Some(DriveFile {
                    id: identifier(&entry["fid"]).filter(|id| valid_id(id))?,
                    pick_code: identifier(&entry["pc"]).filter(|code| valid_code(code)),
                    sha1: identifier(&entry["sha"]),
                    created_at: number(&entry["tp"]),
                })
            }));
            offset += list.len() as i64;
            if offset >= count {
                return Ok(files);
            }
            if list.is_empty() {
                return Err(P115Error::InvalidResponse("网盘分页提前结束").into());
            }
        }
    }
}

fn find_received_file(
    files: Vec<DriveFile>,
    before: &HashSet<String>,
    sha1: Option<&str>,
) -> Result<DriveFile> {
    let mut received = files.into_iter().filter(|file| {
        !before.contains(&file.id) && sha1.is_none_or(|sha1| file.matches_sha1(sha1))
    });
    match (received.next(), received.next()) {
        (Some(file), None) => Ok(file),
        _ => Err(P115Error::InvalidResponse("唯一匹配的周转文件").into()),
    }
}
