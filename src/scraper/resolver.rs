use super::{bangumi, browse_tree, douban, normalize_for_match, upsert_media_work, WorkUpsertMode};
use crate::{state::AppState, sync::{FLAG_IS_SPECIAL, FLAG_MANUAL_OVERRIDE}};
use anyhow::{ensure, Result};
use sqlx::{PgPool, Postgres, Transaction};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ExternalSearchCandidate {
    pub source: String,
    pub external_id: String,
    pub tmdb_id: Option<i32>,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub media_type: String,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    pub rating: Option<f32>,
}

pub struct ExternalDetail {
    pub candidate: ExternalSearchCandidate,
    pub imdb_id: Option<String>,
    pub aliases: Vec<String>,
    pub countries: Vec<String>,
    pub genres: Vec<String>,
}

pub struct ExternalSearchPage {
    pub candidates: Vec<ExternalSearchCandidate>,
    pub total_pages: u32,
    pub total_results: u32,
}

pub async fn search_external_candidates(
    state: &AppState,
    source: &str,
    query: &str,
    year: Option<i32>,
    media_type: Option<&str>,
) -> Result<Vec<ExternalSearchCandidate>> {
    Ok(search_external_candidates_page(state, source, query, year, media_type, 1)
        .await?
        .candidates)
}

pub async fn search_external_candidates_page(
    state: &AppState,
    source: &str,
    query: &str,
    year: Option<i32>,
    media_type: Option<&str>,
    page: u32,
) -> Result<ExternalSearchPage> {
    if query.trim().is_empty() {
        return Ok(ExternalSearchPage {
            candidates: Vec::new(),
            total_pages: 1,
            total_results: 0,
        });
    }
    ensure!(
        media_type.is_none_or(|t| matches!(t, "tv" | "movie")),
        "影视类型无效"
    );
    let mut page_res = match source {
        "tmdb" => {
            state
                .search_tmdb_candidates_page(query, year, media_type, page)
                .await?
        }
        "bangumi" => {
            let candidates = bangumi::search_bangumi_candidates(state, query).await?;
            let total_results = candidates.len() as u32;
            ExternalSearchPage {
                candidates,
                total_pages: 1,
                total_results,
            }
        }
        "douban" => {
            let candidates = douban::search_douban_candidates(state, query, media_type).await?;
            let total_results = candidates.len() as u32;
            ExternalSearchPage {
                candidates,
                total_pages: 1,
                total_results,
            }
        }
        _ => anyhow::bail!("不支持的影视元数据来源：{source}"),
    };
    page_res
        .candidates
        .retain(|c| media_type.is_none_or(|kind| c.media_type == kind));
    page_res
        .candidates
        .sort_by_key(|c| std::cmp::Reverse(score(c, query, year, media_type)));
    Ok(page_res)
}

// Normalized edit similarity, on a 0–100 scale, preserving character order.
pub(super) fn similarity(left: &str, right: &str) -> i32 {
    let left = normalize_for_match(left);
    let right: Vec<char> = normalize_for_match(right).chars().collect();
    let len = left.chars().count().max(right.len());
    if left.is_empty() || right.is_empty() {
        return 0;
    }
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (i, a) in left.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, b) in right.iter().enumerate() {
            let previous = row[j + 1];
            row[j + 1] = (diagonal + (a != *b) as usize)
                .min(previous + 1)
                .min(row[j] + 1);
            diagonal = previous;
        }
    }
    (100 * (len - row[right.len()]) / len) as i32
}

pub(super) fn score(
    c: &ExternalSearchCandidate,
    title: &str,
    year: Option<i32>,
    media_type: Option<&str>,
) -> i32 {
    let title_score = similarity(title, &c.title).max(
        c.original_title
            .as_deref()
            .map_or(0, |original| similarity(title, original)),
    );
    if title_score < 75 {
        return 0;
    }
    let year_score = match year.zip(c.year).map(|(a, b)| a.abs_diff(b)) {
        Some(0) => 25,
        Some(1) => 10,
        Some(_) => return 0,
        None => 0,
    };
    title_score * 2
        + year_score
        + if media_type == Some(c.media_type.as_str()) {
            15
        } else {
            0
        }
}

pub(super) async fn fetch_external_detail(
    state: &AppState,
    source: &str,
    external_id: &str,
    media_type: Option<&str>,
) -> Result<ExternalDetail> {
    let prefix = match source {
        "bangumi" => "bgm:",
        "douban" => "douban:",
        _ => anyhow::bail!("不支持的影视元数据来源：{source}"),
    };
    let id: i64 = external_id
        .strip_prefix(prefix)
        .unwrap_or(external_id)
        .parse()?;
    ensure!(id > 0, "外部条目 ID 无效");
    match source {
        "bangumi" => bangumi::fetch_detail(state, id).await,
        _ => douban::fetch_douban_detail(state, id, media_type).await,
    }
}

pub async fn bind_folder_to_external(
    state: &AppState,
    folder_id: i64,
    source: &str,
    external_id: &str,
    media_type: Option<&str>,
    remember_rule: bool,
) -> Result<i64> {
    bind_folder_to_external_inner(state, folder_id, source, external_id, media_type, remember_rule, false).await
}

pub async fn promote_browse_folder_to_external(
    state: &AppState,
    folder_id: i64,
    source: &str,
    external_id: &str,
    media_type: Option<&str>,
    remember_rule: bool,
) -> Result<i64> {
    bind_folder_to_external_inner(state, folder_id, source, external_id, media_type, remember_rule, true).await
}

async fn lock_tier4_browse_leaf(
    tx: &mut Transaction<'_, Postgres>,
    folder_id: i64,
) -> Result<Option<i64>> {
    sqlx::query_scalar(
        "SELECT f.work_id
         FROM sync_folders f
         JOIN media_works w ON w.id = f.work_id
         JOIN browse_nodes b ON b.folder_id = f.id AND b.work_id = w.id AND b.node_kind = 1
         WHERE f.id = $1 AND f.match_tier = 4 AND w.metadata_source = 'local' AND w.category = $2
         FOR UPDATE OF f, w",
    )
    .bind(folder_id)
    .bind(browse_tree::BROWSE_CATEGORY)
    .fetch_optional(&mut **tx)
    .await
    .map_err(Into::into)
}

async fn bind_folder_to_external_inner(
    state: &AppState,
    folder_id: i64,
    source: &str,
    external_id: &str,
    media_type: Option<&str>,
    remember_rule: bool,
    require_tier4_browse_leaf: bool,
) -> Result<i64> {
    ensure!(
        media_type.is_none_or(|t| matches!(t, "tv" | "movie")),
        "影视类型无效"
    );
    let (inferred, category): (String, String) = if require_tier4_browse_leaf {
        sqlx::query_as(
            "SELECT f.inferred_media_type, f.category
             FROM sync_folders f
             JOIN media_works w ON w.id = f.work_id
             JOIN browse_nodes b ON b.folder_id = f.id AND b.work_id = w.id AND b.node_kind = 1
             WHERE f.id = $1 AND f.match_tier = 4 AND w.metadata_source = 'local' AND w.category = $2",
        )
        .bind(folder_id)
        .bind(browse_tree::BROWSE_CATEGORY)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("网盘目录叶节点不存在"))?
    } else {
        sqlx::query_as("SELECT inferred_media_type, category FROM sync_folders WHERE id = $1")
            .bind(folder_id)
            .fetch_one(&state.db)
            .await?
    };
    let kind = media_type.unwrap_or(&inferred);
    let id = if source == "tmdb" {
        let tmdb_id: i32 = external_id
            .strip_prefix("tmdb:")
            .unwrap_or(external_id)
            .parse()?;
        ensure!(tmdb_id > 0, "TMDB ID 无效");
        let existing: Option<(i64, bool)> = sqlx::query_as(
            "SELECT id, metadata_refresh_requested FROM media_works WHERE tmdb_id=$1 AND media_type=$2",
        ).bind(tmdb_id).bind(kind).fetch_optional(&state.db).await?;
        let work_id = if let Some((id, false)) = existing {
            id
        } else {
            let meta = state.fetch_tmdb_by_id(tmdb_id, kind).await?;
            upsert_media_work(state, &meta, WorkUpsertMode::ContentChange).await?
        };
        let mut tx = state.db.begin().await?;
        if require_tier4_browse_leaf && lock_tier4_browse_leaf(&mut tx, folder_id).await?.is_none() {
            tx.rollback().await?;
            anyhow::bail!("网盘目录叶节点不存在");
        }
        attach(&mut tx, folder_id, work_id, "verified", true, Some(tmdb_id)).await?;
        remember(&mut tx, folder_id, work_id, remember_rule).await?;
        tx.commit().await?;
        if kind == "tv" {
            if let Err(err) = super::scrape_work_seasons_by_id(state, work_id, true).await {
                tracing::warn!("人工绑定后分集刮削失败 work_id={work_id}: {err:#}");
            }
        }
        work_id
    } else {
        let mut detail = fetch_external_detail(state, source, external_id, Some(kind)).await?;
        if let Some(media_type) = media_type {
            detail.candidate.media_type = media_type.into();
        }
        store_detail(
            state,
            folder_id,
            &category,
            detail,
            true,
            remember_rule,
            require_tier4_browse_leaf,
        )
        .await?
    };
    state.caches.browse_node_cache.invalidate_all();
    super::invalidate_admin_stats(state);
    super::broadcast_verified_work(state, id, &category);
    Ok(id)
}

pub(crate) async fn ensure_quick_publish_allowed(
    conn: &mut sqlx::PgConnection,
    folder_id: i64,
) -> Result<()> {
    let (needs_classify, unresolved): (bool, bool) = sqlx::query_as(
        "SELECT scrape_state = 'pending_classify' OR
                (work_id IS NULL AND NOT episodes_unresolved AND parse_reason IS NOT DISTINCT FROM '目录形态待定性'),
                episodes_unresolved FROM sync_folders WHERE id = $1 FOR UPDATE",
    ).bind(folder_id).fetch_one(conn).await?;
    ensure!(!needs_classify, "目录待定性，请先完成定性或手动绑定 TMDB");
    ensure!(!unresolved, "集号未定，请先解决集号冲突或手动绑定 TMDB");
    Ok(())
}

pub async fn convert_folder_to_local_work(state: &AppState, folder_id: i64) -> Result<i64> {
    convert_local_checked(state, folder_id, true, None)
        .await?
        .ok_or_else(|| anyhow::anyhow!("目录不存在或已由其他操作处理"))
}

/// 本地作品的跨实例稳定标识：基于归一化后的目录路径取 sha256 前 16 位 hex，
/// 避免使用自增 folder_id 导致导入目标实例后与他人作品静默串绑。
pub(super) fn local_external_id(root_dir: &str) -> String {
    use sha2::{Digest, Sha256};
    let normalized = root_dir
        .trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase();
    let digest = Sha256::digest(normalized.as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        hex.push_str(&format!("{byte:02x}"));
    }
    format!("local:{hex}")
}

pub(super) async fn convert_local_checked(
    state: &AppState,
    folder_id: i64,
    manual: bool,
    expected_effective_hash: Option<i64>,
) -> Result<Option<i64>> {
    // 关闭自动未命中绕过 TMDB 直接创建正式本地作品的通道，仅允许人工转正调用。
    ensure!(manual, "自动未命中禁止绕过 TMDB 直接创建正式本地作品");
    let mut tx = state.db.begin().await?;
    ensure_quick_publish_allowed(&mut tx, folder_id).await?;
    let (kind, title, year, category, root_dir, current_hash): (
        String,
        String,
        Option<i32>,
        String,
        String,
        i64,
    ) = sqlx::query_as(
        "SELECT inferred_media_type, clean_title, year::int, category, root_dir, content_hash FROM sync_folders WHERE id=$1 FOR UPDATE",
    ).bind(folder_id).fetch_one(&mut *tx).await?;
    if let Some(expected) = expected_effective_hash {
        let live_hash = super::llm::effective_folder_fingerprint(&mut *tx, folder_id, current_hash).await?;
        if live_hash != expected {
            tx.rollback().await?;
            return Ok(None);
        }
    }
    let id = sqlx::query_scalar(
        "INSERT INTO media_works (media_type,title,year,category,metadata_source,external_id,metadata_version,metadata_fetched_at)
         VALUES ($1,$2,$3,$4,'local',$5,2,NOW())
         ON CONFLICT (metadata_source, external_id) WHERE external_id IS NOT NULL DO UPDATE SET external_id=EXCLUDED.external_id, updated_at=NOW()
         RETURNING id",
    ).bind(&kind).bind(title).bind(year).bind(&category).bind(local_external_id(&root_dir))
        .fetch_one(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO media_work_details (work_id, overview, tmdb_metadata)
         VALUES ($1, NULL, '{}') ON CONFLICT (work_id) DO NOTHING",
    ).bind(id).execute(&mut *tx).await?;
    if !attach_with_states(
        &mut tx,
        folder_id,
        id,
        "local_verified",
        manual,
        None,
        &["pending", "failed", "conflict"],
        expected_effective_hash,
        Some(0),
    )
    .await?
    .0
    {
        tx.rollback().await?;
        return Ok(None);
    }
    if kind == "tv" {
        seed_local_episodes(&mut tx, id, folder_id).await?;
    }
    tx.commit().await?;
    state.caches.metadata_tag_map_cache.invalidate_all();
    state.caches.browse_node_cache.invalidate_all();
    super::invalidate_admin_stats(state);
    super::broadcast_verified_work(state, id, &category);
    Ok(Some(id))
}

/// Tier 4（方案 4B）：将未匹配/非标准影视目录挂入独立「网盘目录」树，零污染海报墙且 100% 复用既有播放链。
pub async fn convert_browse_folder(state: &AppState, folder_id: i64) -> Result<i64> {
    convert_browse_folder_checked(state, folder_id, None)
        .await?
        .ok_or_else(|| anyhow::anyhow!("目录不存在或已由其他操作处理"))
}

pub(super) async fn convert_browse_folder_checked(
    state: &AppState,
    folder_id: i64,
    expected_effective_hash: Option<i64>,
) -> Result<Option<i64>> {
    convert_browse_in_tx(state, state.db.begin().await?, folder_id, expected_effective_hash).await
}

pub(super) async fn route_tier4(
    state: &AppState,
    mut tx: Transaction<'_, Postgres>,
    folder_id: i64,
    effective_hash: i64,
) -> Result<()> {
    if super::browse_unmatched(&state.config.load().scraper_no_match_policy, 1) {
        convert_browse_in_tx(state, tx, folder_id, Some(effective_hash)).await?;
        return Ok(());
    }
    let locked: Option<(Option<i64>, i64)> = sqlx::query_as(
        "SELECT work_id, content_hash FROM sync_folders
         WHERE id=$1 AND NOT is_locked AND NOT is_ignored AND scrape_state IN ('pending','failed','conflict')
         FOR UPDATE",
    )
    .bind(folder_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((previous_work, current_hash)) = locked else {
        tx.rollback().await?;
        return Ok(());
    };
    let live_hash = super::llm::effective_folder_fingerprint(&mut *tx, folder_id, current_hash).await?;
    if live_hash != effective_hash {
        tx.rollback().await?;
        return Ok(());
    }
    sqlx::query(
        "UPDATE sync_folders SET work_id=NULL,scrape_state='no_match',match_tier=0,conflict_reason=NULL,conflict_kind=0,
         retry_count=0,next_retry_at=NULL,updated_at=NOW()
         WHERE id=$1",
    )
    .bind(folder_id)
    .execute(&mut *tx)
    .await?;
    let browse_removed = browse_tree::remove_browse_leaf(&mut tx, folder_id).await?;
    refresh_work_counts(&mut tx, &[previous_work]).await?;
    tx.commit().await?;
    if browse_removed {
        state.caches.browse_node_cache.invalidate_all();
    }
    super::invalidate_admin_stats(state);
    Ok(())
}

async fn convert_browse_in_tx(
    state: &AppState,
    mut tx: Transaction<'_, Postgres>,
    folder_id: i64,
    expected_effective_hash: Option<i64>,
) -> Result<Option<i64>> {
    let (kind, raw_name, clean_title, year, root_dir, file_count, current_hash): (
        String,
        String,
        String,
        Option<i32>,
        String,
        i32,
        i64,
    ) = sqlx::query_as(
        "SELECT inferred_media_type, raw_folder_name, clean_title, year::int, root_dir, file_count, content_hash FROM sync_folders WHERE id = $1 FOR UPDATE",
    )
    .bind(folder_id)
    .fetch_one(&mut *tx)
    .await?;
    if let Some(expected) = expected_effective_hash {
        let live_hash = super::llm::effective_folder_fingerprint(&mut *tx, folder_id, current_hash).await?;
        if live_hash != expected {
            tx.rollback().await?;
            return Ok(None);
        }
    }

    let display_title = if !raw_name.trim().is_empty() {
        raw_name.chars().take(250).collect::<String>()
    } else {
        clean_title.chars().take(250).collect::<String>()
    };

    let id: i64 = sqlx::query_scalar(
        "INSERT INTO media_works (media_type,title,year,category,metadata_source,external_id,metadata_version,metadata_fetched_at)
         VALUES ($1,$2,$3,$4,'local',$5,2,NOW())
         ON CONFLICT (metadata_source, external_id) WHERE external_id IS NOT NULL DO UPDATE SET
             title = EXCLUDED.title,
             category = EXCLUDED.category,
             updated_at = NOW()
         RETURNING id",
    )
    .bind(&kind)
    .bind(&display_title)
    .bind(year)
    .bind(browse_tree::BROWSE_CATEGORY)
    .bind(local_external_id(&root_dir))
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO media_work_details (work_id, overview, tmdb_metadata)
         VALUES ($1, NULL, '{}') ON CONFLICT (work_id) DO NOTHING",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;

    if !attach_with_states(
        &mut tx,
        folder_id,
        id,
        "local_verified",
        false,
        None,
        &["pending", "failed", "no_match", "conflict"],
        expected_effective_hash,
        Some(4),
    )
    .await?
    .0
    {
        tx.rollback().await?;
        return Ok(None);
    }

    if kind == "tv" {
        seed_local_episodes(&mut tx, id, folder_id).await?;
    }
    browse_tree::upsert_browse_leaf(&mut tx, folder_id, id, &root_dir, file_count).await?;
    tx.commit().await?;
    state.caches.metadata_tag_map_cache.invalidate_all();
    state.caches.browse_node_cache.invalidate_all();
    super::invalidate_admin_stats(state);
    Ok(Some(id))
}

pub(super) async fn store_detail(
    state: &AppState,
    folder_id: i64,
    category: &str,
    detail: ExternalDetail,
    manual: bool,
    remember_rule: bool,
    require_tier4_browse_leaf: bool,
) -> Result<i64> {
    let mut tx = state.db.begin().await?;
    if require_tier4_browse_leaf {
        if lock_tier4_browse_leaf(&mut tx, folder_id).await?.is_none() {
            tx.rollback().await?;
            anyhow::bail!("网盘目录叶节点不存在");
        }
    } else {
        lock_folder(&mut tx, folder_id).await?;
    }
    let c = detail.candidate;
    let (id, kind, year, title, original_title): (i64, String, Option<i32>, String, Option<String>) = sqlx::query_as(
        "INSERT INTO media_works (metadata_source,external_id,media_type,title,original_title,year,poster_path,rating,countries,genres,category,metadata_version,metadata_fetched_at)
         VALUES ($1,$2,$3,LEFT($4,255),LEFT($5,255),$6,$7,$8,$9,$10,$11,2,NOW())
         ON CONFLICT (metadata_source, external_id) WHERE external_id IS NOT NULL DO UPDATE SET external_id=EXCLUDED.external_id, updated_at=NOW()
         RETURNING id, media_type, year, title, original_title",
    ).bind(c.source).bind(c.external_id).bind(&c.media_type).bind(c.title).bind(c.original_title).bind(c.year)
        .bind(c.poster_path.filter(|p| p.chars().count() <= 255)).bind(c.rating.unwrap_or_default())
        .bind(detail.countries).bind(detail.genres).bind(category).fetch_one(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO media_work_details (work_id, overview, tmdb_metadata)
         SELECT id, CASE WHEN is_locked THEN NULL ELSE $2 END, '{}'
         FROM media_works WHERE id = $1
         ON CONFLICT (work_id) DO UPDATE SET overview = EXCLUDED.overview
         WHERE NOT (SELECT is_locked FROM media_works WHERE id = $1)
           AND media_work_details.overview IS DISTINCT FROM EXCLUDED.overview",
    ).bind(id).bind(c.overview).execute(&mut *tx).await?;
    attach_with_states(
        &mut tx,
        folder_id,
        id,
        "verified",
        manual,
        None,
        &["pending", "failed"],
        None,
        Some(if manual { 0 } else { 1 }),
    )
    .await?;
    if c.media_type == "tv" {
        seed_local_episodes(&mut tx, id, folder_id).await?;
    }
    remember(&mut tx, folder_id, id, remember_rule).await?;
    tx.commit().await?;
    super::invalidate_reusable_titles(state, &kind, year, &title, original_title.as_deref()).await;
    state.caches.metadata_tag_map_cache.invalidate_all();
    Ok(id)
}

pub(super) async fn attach(
    tx: &mut Transaction<'_, Postgres>,
    folder_id: i64,
    work_id: i64,
    status: &str,
    manual: bool,
    tmdb_id: Option<i32>,
) -> Result<()> {
    let _ = attach_with_states(
        tx,
        folder_id,
        work_id,
        status,
        manual,
        tmdb_id,
        &["pending", "failed"],
        None,
        None,
    )
    .await?;
    Ok(())
}

pub(super) async fn attach_with_checked_hash(
    tx: &mut Transaction<'_, Postgres>,
    folder_id: i64,
    work_id: i64,
    status: &str,
    tmdb_id: Option<i32>,
    expected_effective_hash: i64,
    match_tier: i16,
) -> Result<(bool, bool)> {
    attach_with_states(
        tx,
        folder_id,
        work_id,
        status,
        false,
        tmdb_id,
        &["pending", "failed", "conflict"],
        Some(expected_effective_hash),
        Some(match_tier),
    )
    .await
}

async fn attach_with_states(
    tx: &mut Transaction<'_, Postgres>,
    folder_id: i64,
    work_id: i64,
    status: &str,
    manual: bool,
    tmdb_id: Option<i32>,
    allowed_states: &[&str],
    expected_effective_hash: Option<i64>,
    match_tier: Option<i16>,
) -> Result<(bool, bool)> {
    let locked: Option<(Option<i64>, i64)> =
        sqlx::query_as("SELECT work_id, content_hash FROM sync_folders WHERE id = $1 FOR UPDATE")
            .bind(folder_id)
            .fetch_optional(&mut **tx)
            .await?;
    let Some((previous_work, current_hash)) = locked else {
        if !manual && expected_effective_hash.is_some() {
            return Ok((false, false));
        }
        anyhow::bail!("目录不存在或已由其他操作处理");
    };
    if !manual {
        if let Some(expected) = expected_effective_hash {
            let live_hash =
                super::llm::effective_folder_fingerprint(&mut **tx, folder_id, current_hash)
                    .await?;
            if live_hash != expected {
                return Ok((false, false));
            }
        }
    }
    let result = sqlx::query(
        "UPDATE sync_folders SET work_id=$1,scrape_state=$2,is_locked=is_locked OR $3,
           parsed_tmdb_id=CASE WHEN $3 THEN $4 ELSE parsed_tmdb_id END,
           match_tier=CASE WHEN $3 THEN 0 ELSE COALESCE($7, match_tier) END,
           conflict_reason=NULL,conflict_kind=0,retry_count=0,next_retry_at=NULL,updated_at=NOW()
         WHERE id=$5 AND ($3 OR (NOT is_locked AND NOT is_ignored AND scrape_state = ANY($6)))",
    )
    .bind(work_id)
    .bind(status)
    .bind(manual)
    .bind(tmdb_id)
    .bind(folder_id)
    .bind(allowed_states)
    .bind(match_tier)
    .execute(&mut **tx)
    .await?;
    if result.rows_affected() == 0 {
        if !manual && expected_effective_hash.is_some() {
            return Ok((false, false));
        }
        anyhow::bail!("目录不存在或已由其他操作处理");
    }
    let browse_removed = browse_tree::remove_browse_leaf(tx, folder_id).await?;
    refresh_work_counts(tx, &[Some(work_id), previous_work]).await?;
    Ok((true, browse_removed))
}

pub(super) async fn lock_folder(
    tx: &mut Transaction<'_, Postgres>,
    folder_id: i64,
) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar("SELECT work_id FROM sync_folders WHERE id = $1 FOR UPDATE")
        .bind(folder_id)
        .fetch_optional(&mut **tx)
        .await?
        .flatten())
}

pub(super) async fn refresh_work_counts(
    tx: &mut Transaction<'_, Postgres>,
    work_ids: &[Option<i64>],
) -> Result<()> {
    let ids: Vec<i64> = work_ids.iter().filter_map(|&id| id).collect();
    if ids.is_empty() {
        return Ok(());
    }
    // 同一作品的目录可并发绑定。加锁后再读聚合，确保读到先提交的绑定。
    sqlx::query("SELECT id FROM media_works WHERE id = ANY($1) ORDER BY id FOR NO KEY UPDATE")
        .bind(&ids).execute(&mut **tx).await?;
    sqlx::query(
        "WITH counts AS (
             SELECT w.id,
                    (SELECT count(*)::int FROM sync_folders f
                     WHERE f.work_id = w.id AND NOT f.is_ignored) AS folders,
                    (SELECT COALESCE(sum(f.file_count), 0)::int FROM sync_folders f
                     WHERE f.work_id = w.id AND NOT f.is_ignored) AS files,
                    (SELECT COALESCE(bit_or(sf.version_flags), 0) FROM sync_folders f
                     JOIN sync_files sf ON sf.folder_id = f.id
                     WHERE f.work_id = w.id AND NOT f.is_ignored) AS version_flags
             FROM media_works w WHERE w.id = ANY($1)
         )
         UPDATE media_works w
         SET active_folder_count = c.folders, active_file_count = c.files, version_flags = c.version_flags
         FROM counts c
         WHERE w.id = c.id AND (w.active_folder_count, w.active_file_count, w.version_flags)
             IS DISTINCT FROM (c.folders, c.files, c.version_flags)",
    ).bind(&ids).execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn seed_local_episodes(
    tx: &mut Transaction<'_, Postgres>,
    work_id: i64,
    folder_id: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE sync_files SET season_number=0 WHERE folder_id=$1 AND (flags & $2) <> 0 AND (flags & $3) = 0 AND season_number<>0",
    ).bind(folder_id).bind(FLAG_IS_SPECIAL).bind(FLAG_MANUAL_OVERRIDE).execute(&mut **tx).await?;
    sqlx::query(
        "INSERT INTO work_seasons (work_id,season_number,name,scrape_attempts)
         SELECT DISTINCT $1,season_number,CASE WHEN season_number=0 THEN '特别篇' ELSE '第 '||season_number||' 季' END,-1
         FROM sync_files WHERE folder_id=$2 ON CONFLICT (work_id,season_number) DO NOTHING",
    ).bind(work_id).bind(folder_id).execute(&mut **tx).await?;
    sqlx::query(
        "INSERT INTO work_episodes (work_id,season_number,episode_number,title,air_date)
         SELECT DISTINCT ON (season_number,episode_number) $1,season_number,episode_number,COALESCE(sub_title,air_date),air_date
         FROM sync_files WHERE folder_id=$2 ORDER BY season_number,episode_number,id
         ON CONFLICT (work_id,season_number,episode_number) DO NOTHING",
    ).bind(work_id).bind(folder_id).execute(&mut **tx).await?;
    sqlx::query(
        "UPDATE work_seasons s SET episode_count=(SELECT count(*) FROM work_episodes e
          WHERE e.work_id=s.work_id AND e.season_number=s.season_number) WHERE s.work_id=$1",
    )
    .bind(work_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn remember(
    tx: &mut Transaction<'_, Postgres>,
    folder_id: i64,
    work_id: i64,
    enabled: bool,
) -> Result<()> {
    if enabled {
        sqlx::query(
            "INSERT INTO recognition_cache (cache_kind,lookup_key,media_type,year,work_id,tmdb_id,metadata_source,external_id)
             SELECT 'manual_override',sf.path_hash::text,'',f.year,w.id,w.tmdb_id,w.metadata_source,w.external_id
             FROM sync_files sf JOIN sync_folders f ON f.id=sf.folder_id JOIN media_works w ON w.id=$2
             WHERE sf.folder_id=$1
             ON CONFLICT (cache_kind,lookup_key,media_type) DO UPDATE SET
               work_id=EXCLUDED.work_id,tmdb_id=EXCLUDED.tmdb_id,metadata_source=EXCLUDED.metadata_source,
               external_id=EXCLUDED.external_id,year=EXCLUDED.year,updated_at=NOW()",
        ).bind(folder_id).bind(work_id).execute(&mut **tx).await?;
    }
    Ok(())
}

pub async fn cleanup_orphan_media_works(db: &PgPool) -> Result<i64> {
    let result = sqlx::query(
        "DELETE FROM media_works w WHERE NOT w.is_locked AND w.active_folder_count = 0
          AND NOT EXISTS (SELECT 1 FROM sync_folders WHERE work_id=w.id)
          AND NOT EXISTS (SELECT 1 FROM recognition_cache WHERE work_id=w.id)
          AND NOT EXISTS (SELECT 1 FROM play_histories WHERE work_id=w.id)
          AND NOT EXISTS (SELECT 1 FROM user_favorites WHERE work_id=w.id)
          AND NOT EXISTS (SELECT 1 FROM playlist_items WHERE item_id IN (w.id::text,'work_'||w.id,'media_'||w.id)
             OR split_part(item_id,'_',1) IN ('ep','season') AND split_part(item_id,'_',2)=w.id::text)
          AND NOT EXISTS (SELECT 1 FROM collection_items WHERE item_id IN (w.id::text,'work_'||w.id,'media_'||w.id)
             OR split_part(item_id,'_',1) IN ('ep','season') AND split_part(item_id,'_',2)=w.id::text)",
    ).execute(db).await?;
    Ok(i64::try_from(result.rows_affected())?)
}
