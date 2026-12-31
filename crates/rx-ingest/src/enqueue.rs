use std::{collections::HashSet, sync::LazyLock};

use regex::Regex;
use rx_core::{
    models::{VaultInputKind, VaultMode, VaultTaskInput},
    repo::VaultRepo,
    Result,
};
use rx_provider_p115::{normalize_offline_url, parse_share_link, P115ShareLink};
use xxhash_rust::xxh3::xxh3_64;

use crate::search::SearchResultItem;

static LINKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)\bed2k://\|file\|[^|\r\n]+\|[0-9]+\|[a-f0-9]{32}\|(?:[^|\s]+\|)*/"#,
        r#"|\bmagnet:\?[^\s<>"'`\[\]{}()）】》。，；、]+"#,
        r#"|\b(?:https?://)?(?:115\.com|115cdn\.com|anxia\.com)/s/[a-z0-9]+/?(?:\?[^\s<>"'`\[\]{}()）】》。，；、]*)?"#,
    ))
    .expect("valid resource link pattern")
});

pub(crate) struct ResourceLink {
    pub kind: VaultInputKind,
    pub url: String,
    pub identity: String,
}

impl ResourceLink {
    pub(crate) fn parse(url: &str, receive_code: Option<&str>) -> Option<Self> {
        if let Ok(mut share) = parse_share_link(url) {
            if let Some(code) = receive_code.filter(|_| share.receive_code.is_empty()) {
                share = P115ShareLink::new(&share.share_code, code.trim()).ok()?;
            }
            return Some(Self {
                kind: VaultInputKind::Share,
                url: format!(
                    "https://115.com/s/{}?password={}",
                    share.share_code, share.receive_code
                ),
                identity: format!("{}:{}", share.share_code, share.receive_code),
            });
        }

        let (kind, url) = normalize_offline_url(url).ok()?;
        let identity = match kind {
            VaultInputKind::Magnet => magnet_identity(&url),
            VaultInputKind::Ed2k => url.split('|').nth(4).map(str::to_owned),
            VaultInputKind::Share => None,
        }?;
        Some(Self {
            kind,
            url,
            identity,
        })
    }

    fn into_task(self, mode: VaultMode) -> Option<VaultTaskInput> {
        if mode == VaultMode::DirectShare && self.kind != VaultInputKind::Share {
            return None;
        }
        // 同一个链接从管理端导入和自动入库时必须命中同一个仓储去重键。
        let identity = format!("{}:{}:{}", mode.as_str(), self.kind.as_str(), self.identity);
        Some(VaultTaskInput {
            mode,
            input_kind: self.kind,
            input_raw: self.url,
            input_hash: format!("{:016x}", xxh3_64(identity.as_bytes())),
        })
    }
}

fn magnet_identity(url: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    url::form_urlencoded::parse(query.as_bytes()).find_map(|(key, value)| {
        if key != "xt" {
            return None;
        }
        value.strip_prefix("urn:btih:").map(str::to_owned)
    })
}

fn extract_links(text: &str) -> impl Iterator<Item = ResourceLink> + '_ {
    let mut matches = LINKS.find_iter(text).peekable();
    std::iter::from_fn(move || {
        let found = matches.next()?;
        let end = matches.peek().map_or(text.len(), |next| next.start());
        let url = found.as_str().trim_end_matches([')', ',', ';', '!', '.']);
        let suffix = &text[found.end()..end];
        Some(
            if url
                .get(..7)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("magnet:"))
                || url
                    .get(..5)
                    .is_some_and(|scheme| scheme.eq_ignore_ascii_case("ed2k:"))
            {
                ResourceLink::parse(url, None)
            } else {
                ResourceLink::parse(&format!("{url} {suffix}"), None)
            },
        )
    })
    .flatten()
}

pub(crate) fn has_resource_link(text: &str) -> bool {
    extract_links(text).next().is_some()
}

/// 返回本批有效链接新建的任务 ID。
pub async fn enqueue_text(repo: &dyn VaultRepo, text: &str, mode: VaultMode) -> Result<Vec<i64>> {
    enqueue_links(repo, extract_links(text), mode).await
}

/// 返回本批有效搜索结果新建的任务 ID。
pub async fn enqueue_search_results(
    repo: &dyn VaultRepo,
    results: &[SearchResultItem],
    mode: VaultMode,
) -> Result<Vec<i64>> {
    enqueue_links(
        repo,
        results
            .iter()
            .filter_map(|entry| ResourceLink::parse(&entry.url, None)),
        mode,
    )
    .await
}

async fn enqueue_links(
    repo: &dyn VaultRepo,
    links: impl Iterator<Item = ResourceLink> + Send,
    mode: VaultMode,
) -> Result<Vec<i64>> {
    let mut seen = HashSet::new();
    let mut task_ids = Vec::new();
    for input in links.filter_map(|link| link.into_task(mode)) {
        if !seen.insert(input.input_hash.clone()) {
            continue;
        }
        let (task, created) = repo.create_vault_task_if_absent(&input).await?;
        if created {
            task_ids.push(task.id);
        }
    }
    Ok(task_ids)
}
