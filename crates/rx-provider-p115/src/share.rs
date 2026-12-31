use crate::{
    client::{check_response, P115Account, P115Error},
    types::{identifier, number, valid_id},
    P115Provider, P115ShareLink, ShareMediaFile, ShareMediaFiles,
};
use async_trait::async_trait;
use rx_core::{Error, Result};
use rx_provider::{BrowseRequest, BrowseResponse, ProviderKind, ShareBrowsable, ShareEntry};
use serde_json::Value;
use std::collections::HashSet;

pub(crate) const PAGE_SIZE: u32 = 100;

#[async_trait]
impl ShareBrowsable for P115Provider {
    async fn browse_share(&self, request: &BrowseRequest) -> Result<BrowseResponse> {
        let directory = &request.directory;
        if directory.source_provider != ProviderKind::P115Share {
            return Err(Error::UnsupportedCapability {
                provider: directory.source_provider,
                capability: "share browsing",
            });
        }
        let share = P115ShareLink::from_location(directory)?;
        let offset = request
            .cursor
            .as_deref()
            .unwrap_or("0")
            .parse()
            .map_err(|_| Error::InvalidInput("115 分享分页游标格式错误".into()))?;
        self.browse_page(
            &share,
            &directory.path,
            offset,
            request.limit.clamp(1, PAGE_SIZE),
        )
        .await
    }
}

impl P115Provider {
    pub async fn collect_share_media(&self, share: &P115ShareLink) -> Result<ShareMediaFiles> {
        let mut media = ShareMediaFiles::default();
        let mut pending = vec![("0".to_owned(), String::new())];
        let mut visited = HashSet::new();
        while let Some((cid, parent)) = pending.pop() {
            if !visited.insert(cid.clone()) {
                continue;
            }
            for entry in self.list_share_directory(share, &cid).await? {
                let path = if parent.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{parent}/{}", entry.name)
                };
                if entry.is_directory {
                    pending.push((entry.source.path, path));
                } else {
                    collect_media_file(&mut media, entry, path);
                }
            }
        }
        Ok(media)
    }

    pub async fn list_share_directory(
        &self,
        share: &P115ShareLink,
        cid: &str,
    ) -> Result<Vec<ShareEntry>> {
        let mut entries = Vec::new();
        let mut offset = 0;
        loop {
            let page = self.browse_page(share, cid, offset, PAGE_SIZE).await?;
            entries.extend(page.entries);
            let Some(next) = page.next_cursor else {
                return Ok(entries);
            };
            offset = next
                .parse()
                .map_err(|_| P115Error::InvalidResponse("分页游标"))?;
        }
    }

    async fn browse_page(
        &self,
        share: &P115ShareLink,
        cid: &str,
        offset: u64,
        limit: u32,
    ) -> Result<BrowseResponse> {
        let response = self
            .share_snapshot(
                share,
                cid,
                offset,
                limit,
                Some(self.client.browse_account()),
            )
            .await?;
        check_response(&response, "share/snap")?;
        let data = &response["data"];
        let list = data["list"]
            .as_array()
            .ok_or(P115Error::InvalidResponse("分享文件列表"))?;
        let entries = list
            .iter()
            .map(|item| share_entry(share, cid, item))
            .collect::<Result<Vec<_>>>()?;
        let next = offset + entries.len() as u64;
        let count = data["count"]
            .as_u64()
            .or_else(|| u64::try_from(number(&data["count"])?).ok())
            .ok_or(P115Error::InvalidResponse("分享文件总数"))?;
        if list.is_empty() && offset < count {
            return Err(P115Error::InvalidResponse("分享分页提前结束").into());
        }
        Ok(BrowseResponse {
            entries,
            next_cursor: (next < count).then(|| next.to_string()),
        })
    }

    pub(crate) async fn share_snapshot(
        &self,
        share: &P115ShareLink,
        cid: &str,
        offset: u64,
        limit: u32,
        account: Option<P115Account>,
    ) -> Result<Value> {
        if cid != "0" && !valid_id(cid) {
            return Err(Error::InvalidInput("115 分享目录 ID 无效".into()));
        }
        let share = P115ShareLink::new(&share.share_code, &share.receive_code)?;
        let request = self.client.get("/share/snap").query(&[
            ("share_code", share.share_code.as_str()),
            ("receive_code", share.receive_code.as_str()),
            ("cid", cid),
            ("offset", &offset.to_string()),
            ("limit", &limit.to_string()),
        ]);
        self.client.json(request, account, "Mozilla/5.0").await
    }
}

fn share_entry(share: &P115ShareLink, cid: &str, item: &Value) -> Result<ShareEntry> {
    let file_id = identifier(&item["fid"]).filter(|id| valid_id(id));
    let is_directory = file_id.is_none();
    let id = file_id
        .or_else(|| identifier(&item["cid"]).filter(|id| valid_id(id)))
        .ok_or(P115Error::InvalidResponse("分享文件 ID"))?;
    let name = item["n"]
        .as_str()
        .ok_or(P115Error::InvalidResponse("分享文件名"))?;
    let mut source = share.location(&id);
    source.provider_meta_json["file_id"] = Value::String(id);
    source.provider_meta_json["parent_id"] = Value::String(cid.into());
    source.provider_meta_json["sha1"] = item["sha"].clone();
    Ok(ShareEntry {
        source,
        name: name.into(),
        is_directory,
        size_bytes: if is_directory {
            None
        } else {
            identifier(&item["s"]).and_then(|value| value.parse().ok())
        },
    })
}

fn collect_media_file(media: &mut ShareMediaFiles, entry: ShareEntry, relative_path: String) {
    let Some((_, extension)) = entry.name.rsplit_once('.') else {
        return;
    };
    let files = match extension.to_ascii_lowercase().as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "m4v" | "flv" | "ts" | "m2ts" | "webm" | "mpg"
        | "mpeg" | "rmvb" | "rm" | "3gp" | "vob" | "ogv" | "m2v" => &mut media.videos,
        "srt" | "ass" | "ssa" | "vtt" | "sub" | "idx" | "sup" | "smi" => &mut media.subtitles,
        _ => return,
    };
    files.push(ShareMediaFile {
        entry,
        relative_path,
    });
}
