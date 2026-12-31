use crate::{
    client::{check_response, error_code, P115Account, P115Error},
    normalize_offline_url,
    types::{identifier, number, valid_id},
    OfflineTaskStatus, P115Provider, P115ShareLink, ShareHealth,
};
use async_trait::async_trait;
use rx_core::{Error, Result};
use rx_provider::{ProviderKind, SourceLocation, VaultCapable, VaultRequest, VaultResponse};
use serde_json::{json, Value};

#[async_trait]
impl VaultCapable for P115Provider {
    async fn save_to_vault(&self, request: &VaultRequest) -> Result<VaultResponse> {
        if request.source.source_provider != ProviderKind::P115Share
            || request.destination.source_provider != ProviderKind::P115Drive
        {
            return Err(Error::InvalidInput(
                "115 转存需要 115 分享来源和网盘目标".into(),
            ));
        }
        let share = P115ShareLink::from_location(&request.source)?;
        let ids = self.share_ids(&share, &request.source.path).await?;
        let parent = if request.destination.path.is_empty() {
            self.client.config().inbox_cid.as_str()
        } else {
            request.destination.path.as_str()
        };
        let folder_name = request.destination.provider_meta_json["folder_name"]
            .as_str()
            .unwrap_or(&share.share_code);
        let cid = self
            .receive_into_subdirectory(&share, &ids, parent, folder_name)
            .await?;
        Ok(VaultResponse {
            stored: SourceLocation {
                source_provider: ProviderKind::P115Drive,
                scope: request.destination.scope.clone(),
                provider_meta_json: json!({"cid": cid}),
                path: cid,
            },
        })
    }
}

impl P115Provider {
    pub async fn receive_share(&self, share: &P115ShareLink, folder_name: &str) -> Result<String> {
        let ids = self.share_ids(share, "0").await?;
        self.receive_into_subdirectory(share, &ids, &self.client.config().inbox_cid, folder_name)
            .await
    }

    async fn receive_into_subdirectory(
        &self,
        share: &P115ShareLink,
        ids: &[String],
        parent: &str,
        name: &str,
    ) -> Result<String> {
        let ids = checked_ids(ids)?;
        if !valid_id(parent) || name.trim().is_empty() {
            return Err(Error::InvalidInput("115 收件目录或子目录名无效".into()));
        }
        let folder = self
            .client
            .write(
                "/files/add",
                &[("pid", parent), ("cname", name)],
                "files/add",
            )
            .await?;
        let cid = identifier(&folder["cid"])
            .or_else(|| identifier(&folder["data"]["cid"]))
            .filter(|id| valid_id(id))
            .ok_or(P115Error::InvalidResponse("新建目录 ID"))?;
        self.receive_share_items(share, &ids, &cid).await?;
        Ok(cid)
    }

    async fn share_ids(&self, share: &P115ShareLink, id: &str) -> Result<Vec<String>> {
        if !id.is_empty() && id != "0" {
            return Ok(vec![id.into()]);
        }
        Ok(self
            .list_share_directory(share, "0")
            .await?
            .into_iter()
            .map(|entry| entry.source.path)
            .collect())
    }

    pub(crate) async fn receive_share_items(
        &self,
        share: &P115ShareLink,
        ids: &str,
        cid: &str,
    ) -> Result<()> {
        let share = P115ShareLink::new(&share.share_code, &share.receive_code)?;
        if !valid_id(cid) {
            return Err(Error::InvalidInput("115 转存目标目录 ID 无效".into()));
        }
        self.client
            .write(
                "/share/receive",
                &[
                    ("share_code", share.share_code.as_str()),
                    ("receive_code", share.receive_code.as_str()),
                    ("file_id", ids),
                    ("cid", cid),
                ],
                "share/receive",
            )
            .await?;
        Ok(())
    }

    pub async fn add_offline_url(&self, url: &str) -> Result<String> {
        let (_, url) = normalize_offline_url(url)?;
        let cid = self.client.config().inbox_cid.as_str();
        if !valid_id(cid) {
            return Err(Error::InvalidInput("115 收件目录 ID 无效".into()));
        }
        let response = self
            .client
            .write(
                "/web/lixian/?ct=lixian&ac=add_task_url",
                &[("url", url.as_str()), ("wp_path_id", cid)],
                "add_task_url",
            )
            .await?;
        identifier(&response["info_hash"])
            .or_else(|| identifier(&response["data"]["info_hash"]))
            .ok_or_else(|| P115Error::InvalidResponse("云下载任务 info_hash").into())
    }

    pub async fn poll_offline_task(&self, info_hash: &str) -> Result<OfflineTaskStatus> {
        let request = self
            .client
            .get("/lixian/?ac=get_user_task")
            .query(&[("info_hash", info_hash)]);
        let response = self.client.read(request, P115Account::Vip).await?;
        if error_code(&response) == Some(10021) {
            return Ok(OfflineTaskStatus::NotFound);
        }
        check_response(&response, "get_user_task")?;
        let task = response
            .get("data")
            .filter(|value| value.is_object())
            .unwrap_or(&response);
        match number(&task["status"]) {
            Some(-1) => Ok(OfflineTaskStatus::Failed("115 云下载失败".into())),
            Some(0 | 1) => Ok(OfflineTaskStatus::Pending),
            Some(2) => {
                let file_id = identifier(&task["file_id"])
                    .filter(|id| valid_id(id))
                    .ok_or(P115Error::InvalidResponse("云下载完成文件 ID"))?;
                Ok(OfflineTaskStatus::Completed { file_id })
            }
            _ => Err(P115Error::InvalidResponse("云下载任务状态").into()),
        }
    }

    pub async fn create_permanent_share(&self, file_ids: &[String]) -> Result<P115ShareLink> {
        let ids = checked_ids(file_ids)?;
        let response = self
            .client
            .write(
                "/share/send",
                &[("file_ids", ids.as_str()), ("ignore_warn", "1")],
                "share/send",
            )
            .await?;
        let code = response["data"]["share_code"]
            .as_str()
            .ok_or(P115Error::InvalidResponse("新建分享码"))?;
        let share = P115ShareLink::new(
            code,
            response["data"]["receive_code"]
                .as_str()
                .unwrap_or_default(),
        )?;
        self.client
            .write(
                "/share/updateshare",
                &[
                    ("share_code", share.share_code.as_str()),
                    ("share_duration", "-1"),
                ],
                "share/updateshare",
            )
            .await?;
        Ok(share)
    }

    pub async fn check_share_health(&self, share: &P115ShareLink) -> Result<ShareHealth> {
        // 分享创建者在审核中也能读取文件列表，复检需要使用公开访问身份。
        let response = self.share_snapshot(share, "0", 0, 1, None).await?;
        let info = &response["data"]["shareinfo"];
        let reason = info["forbid_reason"].as_str().unwrap_or_default();
        let message = [&response["error"], &response["error_msg"], &response["msg"]]
            .into_iter()
            .find_map(Value::as_str)
            .unwrap_or_default();
        if matches!(error_code(&response), Some(4100010 | 4100026))
            || matches!(number(&info["share_state"]), Some(-1 | 4 | 7))
            || [reason, message]
                .iter()
                .any(|text| text.contains("过期") || text.contains("取消"))
        {
            return Ok(ShareHealth::NotFound);
        }
        if [reason, message].iter().any(|text| {
            ["审核中", "待审核", "正在审核"]
                .iter()
                .any(|status| text.contains(status))
        }) {
            return Ok(ShareHealth::PendingReview);
        }
        if !reason.is_empty() || message.contains("违规") {
            return Ok(ShareHealth::Violated(
                if reason.is_empty() { message } else { reason }.into(),
            ));
        }
        if number(&info["share_state"]) == Some(0) {
            return Ok(ShareHealth::PendingReview);
        }
        check_response(&response, "share/snap")?;
        let has_items = response["data"]["list"]
            .as_array()
            .is_some_and(|list| !list.is_empty());
        if number(&info["share_state"]) == Some(1) && has_items {
            return Ok(ShareHealth::Healthy);
        }
        Err(P115Error::InvalidResponse("可公开访问的分享状态").into())
    }

    /// 将指定网盘文件移到回收站。
    pub async fn delete_files(&self, file_ids: &[String]) -> Result<()> {
        let ids = checked_ids(file_ids)?;
        let _guard = self.delete_lock.lock().await;
        self.client
            .write("/rb/delete", &[("fid", ids.as_str())], "rb/delete")
            .await?;
        Ok(())
    }
}

fn checked_ids(ids: &[String]) -> Result<String> {
    if ids.is_empty() || ids.iter().any(|id| !valid_id(id)) {
        return Err(Error::InvalidInput("需要有效的 115 文件或目录 ID".into()));
    }
    Ok(ids.join(","))
}
