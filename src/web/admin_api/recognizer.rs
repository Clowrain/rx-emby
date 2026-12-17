use crate::{
    state::AppState,
    sync::{
        recognizer::{test_recognize_lines, RecognizerOptions},
        run_full_reparse_once, run_sync_dry_run, DryRunOverrides,
    },
};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use moka::sync::Cache;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

static DIR_PERSPECTIVE_CACHE: Lazy<Cache<(String, i64, String), Value>> = Lazy::new(|| {
    Cache::builder()
        .max_capacity(128)
        .time_to_live(Duration::from_secs(60))
        .build()
});

pub(crate) fn invalidate_directory_cache() {
    DIR_PERSPECTIVE_CACHE.invalidate_all();
}

#[derive(Deserialize)]
pub(super) struct RecognizerTestReq {
    lines: Vec<String>,
    #[serde(default)]
    overrides: Option<DryRunOverrides>,
}

fn merge_options(cfg: &crate::config::DynamicConfig, overrides: Option<DryRunOverrides>) -> RecognizerOptions {
    let mut options = RecognizerOptions {
        path_include_prefixes: cfg.sync_path_include_prefixes.clone(),
        path_exclude_prefixes: cfg.sync_path_exclude_prefixes.clone(),
        filename_exclude_patterns: cfg.sync_filename_exclude_patterns.clone(),
        ignore_left_path: cfg.sync_ignore_left_path,
        custom_recognition_words: cfg.sync_custom_recognition_words.clone(),
        special_mode: cfg.sync_special_mode.clone(),
    };
    if let Some(overrides) = overrides {
        if let Some(value) = overrides.path_include_prefixes {
            options.path_include_prefixes = value;
        }
        if let Some(value) = overrides.path_exclude_prefixes {
            options.path_exclude_prefixes = value;
        }
        if let Some(value) = overrides.filename_exclude_patterns {
            options.filename_exclude_patterns = value;
        }
        if let Some(value) = overrides.ignore_left_path {
            options.ignore_left_path = value;
        }
        if let Some(value) = overrides.custom_recognition_words {
            options.custom_recognition_words = value;
        }
        if let Some(value) = overrides.special_mode {
            options.special_mode = value;
        }
    }
    options
}

#[derive(Serialize, sqlx::FromRow)]
struct LocalMatchInfo {
    work_id: i64,
    title: String,
    metadata_source: String,
}

pub(super) async fn test_recognizer(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<RecognizerTestReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if payload.lines.len() > 5000 {
        return Err((StatusCode::BAD_REQUEST, "单次最多测试 5000 行".into()));
    }
    let cfg = state.config.load();
    let options = merge_options(&cfg, payload.overrides);
    let mut results = test_recognize_lines(&payload.lines, &options);
    let mut conn = state.db.acquire().await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let groups = crate::sync::batch_db::sandbox_matches(&mut conn, &mut results, &options).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    let ids: Vec<_> = groups.values().filter_map(|group| group.work_id).collect();
    let works: HashMap<_, _> = sqlx::query_as::<_, LocalMatchInfo>(
        "SELECT id AS work_id, title, metadata_source FROM media_works WHERE id = ANY($1)",
    ).bind(&ids).fetch_all(&mut *conn).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .into_iter().map(|work| (work.work_id, work)).collect();

    let mut items = Vec::with_capacity(results.len());
    for result in results {
        let group = result.record.as_ref().and_then(|r| groups.get(&r.root_dir));
        let local_match = group.and_then(|g| g.work_id).and_then(|id| works.get(&id));
        let action = group.map(|g| {
            let unmatched = if crate::scraper::browse_unmatched(&cfg.scraper_no_match_policy, g.confidence) {
                "browse"
            } else {
                "archive"
            };
            if g.is_manual() { "manual" }
            else if g.work_id.is_some() { "reuse" }
            else if g.is_non_film || g.episodes_unresolved { unmatched }
            else if g.needs_dir_classify { "classify" }
            else if g.confidence == 3 { "verify" }
            else if g.confidence == 2 { "exact" }
            else if cfg.scraper_llm_enabled { "llm" }
            else { unmatched }
        });
        // 解析记录默认跳过内部标记，沙盒需要展示分流依据。
        let record = result.record.map(|r| {
            let mut value = json!(r);
            value["needs_dir_classify"] = json!(group.is_some_and(|g| g.needs_dir_classify));
            value["episodes_unresolved"] = json!(group.is_some_and(|g| g.episodes_unresolved));
            value["is_non_film"] = json!(group.is_some_and(|g| g.is_non_film));
            value
        });
        items.push(json!({
            "line_number": result.line_number,
            "record": record,
            "excluded_reason": result.excluded_reason,
            "matched_rules": result.matched_rules,
            "local_match": local_match,
            "parse_confidence": group.map(|g| g.confidence),
            "parse_reason": group.and_then(|g| g.reason),
            "action": action,
        }));
    }

    Ok(Json(json!({ "status": "ok", "items": items })))
}

#[derive(Deserialize, Default)]
pub(super) struct RecognizerDryRunReq {
    #[serde(default)]
    overrides: Option<DryRunOverrides>,
}

/// 同步 Dry-Run：下载索引并按当前识别规则对比数据库差异，不写库
pub(super) async fn dry_run_sync(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<RecognizerDryRunReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let report = run_sync_dry_run(&state, payload.overrides)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    Ok(Json(json!({ "status": "ok", "report": report })))
}

/// 全量重解析：异步启动，复用 `is_syncing` 并发锁避免与其它同步任务并行
pub(super) async fn reparse_sync(State(state): State<Arc<AppState>>) -> Json<Value> {
    if state.sync_ctrl.is_syncing.load(Ordering::SeqCst) {
        return Json(json!({
            "status": "already_running",
            "message": "同步任务已在运行中，无法同时启动全量重解析"
        }));
    }

    let task_state = state.clone();
    tokio::spawn(async move {
        match run_full_reparse_once(&task_state).await {
            Ok(()) => {
                invalidate_directory_cache();
                tracing::info!("手动全量重解析已完成");
            }
            Err(err) => tracing::error!("手动全量重解析失败: {err:#}"),
        }
    });

    Json(json!({ "status": "triggered", "message": "已启动后台全量重解析任务" }))
}

#[derive(Deserialize)]
pub(super) struct DirectoryStatsQuery {
    parent: Option<String>,
    limit: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct DirectoryStatsRow {
    name: String,
    prefix: String,
    file_count: i64,
    folder_count: i64,
    failed_count: i64,
    has_children: bool,
}

fn escape_like_prefix(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn normalize_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|idx| &rest[idx..]))
        .unwrap_or(trimmed);
    let normalized = stripped.trim_end_matches('/');
    if normalized.is_empty() || normalized == "/" {
        String::new()
    } else if normalized.starts_with('/') {
        normalized.to_string()
    } else {
        format!("/{normalized}")
    }
}

fn excluded_prefixes(raw: &str) -> Vec<String> {
    raw.split([',', '\n'])
        .map(normalize_prefix)
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_excluded(prefix: &str, excludes: &[String]) -> bool {
    excludes.iter().any(|exclude| {
        prefix == exclude
            || prefix
                .strip_prefix(exclude.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// 按物理目录汇总直属文件和各子目录的文件数。
pub(super) async fn list_recognizer_directories(
    State(state): State<Arc<AppState>>,
    Query(q): Query<DirectoryStatsQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let parent = q.parent.as_deref().map(normalize_prefix).unwrap_or_default();
    let limit = q.limit.unwrap_or(200).clamp(1, 500);
    let exclude_raw = state.config.load().sync_path_exclude_prefixes.clone();
    let cache_key = (parent.clone(), limit, exclude_raw.clone());

    if let Some(cached) = DIR_PERSPECTIVE_CACHE.get(&cache_key) {
        return Ok(Json(cached));
    }

    let parent_segments: Vec<&str> = parent.split('/').filter(|s| !s.is_empty()).collect();
    let parent_depth = parent_segments.len() as i32;
    let target_depth = parent_depth + 1;
    let like_pattern = if parent.is_empty() {
        "/%".to_string()
    } else {
        format!("{}/%", escape_like_prefix(&parent))
    };

    let rows: Vec<DirectoryStatsRow> = sqlx::query_as(
        r#"
        WITH candidate_ids AS (
            SELECT id FROM sync_folders WHERE $8
            UNION
            SELECT id FROM sync_folders WHERE NOT $8 AND (
                root_dir LIKE $1 ESCAPE '\' OR root_dir LIKE $9 ESCAPE '\'
                OR dir_key = $4 OR root_dir = ANY($5))
            UNION
            SELECT id FROM sync_folders WHERE NOT $8 AND root_dir LIKE ANY($7)
            UNION
            SELECT folder_id FROM sync_dirs WHERE NOT $8
                AND (sub_dir LIKE $1 ESCAPE '\' OR sub_dir = $6)
        ), candidate_folders AS (
            SELECT f.id, f.root_dir, f.scrape_state
            FROM sync_folders f JOIN candidate_ids c ON c.id = f.id
        ), child_counts AS (
            SELECT d.folder_id, regexp_replace(d.sub_dir, '/?[^/]+$', '') AS parent,
                   SUM(d.file_count) AS file_count
            FROM sync_dirs d JOIN candidate_folders f ON f.id = d.folder_id
            WHERE d.sub_dir NOT IN ('', '/')
            GROUP BY d.folder_id, parent
        ), directories AS (
            SELECT d.folder_id, d.file_count - COALESCE(c.file_count, 0) AS file_count, f.scrape_state,
                   CASE WHEN left(d.sub_dir, 1) = '/' THEN d.sub_dir
                        ELSE '/' || concat_ws('/', NULLIF(trim(both '/' FROM regexp_replace(f.root_dir, '^(.*)::.*$', chr(92) || '1')), ''), d.sub_dir) END AS path
            FROM sync_dirs d JOIN candidate_folders f ON f.id = d.folder_id
            LEFT JOIN child_counts c ON c.folder_id = d.folder_id AND c.parent = d.sub_dir
        ), parsed AS (
            SELECT string_to_array(trim(both '/' from path), '/') AS segs,
                   folder_id, file_count, scrape_state
            FROM directories
            WHERE file_count > 0 AND ($8 OR path LIKE $1 ESCAPE '\' OR rtrim(path, '/') = $6)
        ), classified AS (
            SELECT COALESCE(segs[$2], '') AS name,
                   CASE WHEN cardinality(segs) >= $2 THEN '/' || array_to_string(segs[1:$2], '/')
                        ELSE '' END AS prefix,
                   cardinality(segs) > $2 AS has_child, folder_id, file_count, scrape_state
            FROM parsed
        )
        SELECT name, prefix, SUM(file_count)::bigint AS file_count,
               COUNT(DISTINCT folder_id)::bigint AS folder_count,
               COALESCE(SUM(file_count) FILTER (WHERE scrape_state IN ('failed', 'conflict', 'no_match')), 0)::bigint AS failed_count,
               BOOL_OR(has_child) AS has_children
        FROM classified
        GROUP BY name, prefix
        ORDER BY (name = '') DESC, failed_count DESC, file_count DESC, name ASC
        LIMIT $3
        "#,
    )
    .bind(&like_pattern)
    .bind(target_depth)
    .bind(limit + 1)
    .bind(crate::sync::compute_dir_key(&parent))
    .bind((0..=parent_segments.len()).flat_map(|depth| {
        let relative = parent_segments[..depth].join("/");
        [format!("/{relative}"), relative]
    }).collect::<Vec<_>>())
    .bind(&parent)
    .bind((1..=parent_segments.len()).flat_map(|depth| {
        let relative = escape_like_prefix(&parent_segments[..depth].join("/"));
        [format!("/{relative}::%"), format!("{relative}::%")]
    }).collect::<Vec<_>>())
    .bind(parent.is_empty())
    .bind(like_pattern.trim_start_matches('/'))
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let excludes = excluded_prefixes(&exclude_raw);
    let mut direct_file_count = 0_i64;
    let mut seen_prefixes: HashMap<String, usize> = HashMap::new();
    let mut items: Vec<Value> = Vec::with_capacity(rows.len());

    for row in rows {
        if row.name.is_empty() {
            direct_file_count = row.file_count;
            continue;
        }
        let failure_rate = if row.file_count > 0 {
            (row.failed_count as f64 / row.file_count as f64 * 10000.0).round() / 100.0
        } else {
            0.0
        };
        let is_exact = excludes.iter().any(|e| e == &row.prefix);
        let excluded = is_exact || is_excluded(&row.prefix, &excludes);
        let repaired = crate::sync::recognizer::mojibake::repair_if_mojibake(&row.name);
        let repaired_name = (repaired != row.name).then_some(repaired);
        seen_prefixes.insert(row.prefix.clone(), items.len());
        items.push(json!({
            "name": row.name,
            "repaired_name": repaired_name,
            "prefix": row.prefix,
            "file_count": row.file_count,
            "folder_count": row.folder_count,
            "failed_count": row.failed_count,
            "failure_rate": failure_rate,
            "has_children": row.has_children,
            "is_excluded": excluded,
            "is_exact_excluded": is_exact,
        }));
    }

    // 虚拟回显：即使某些已排除目录已被重解析移出 sync_files，仍在对应层级保留可见，方便一键恢复挂载
    for exc in &excludes {
        let exc_segs: Vec<&str> = exc.split('/').filter(|s| !s.is_empty()).collect();
        if exc_segs.len() < target_depth as usize {
            continue;
        }
        if !parent_segments
            .iter()
            .zip(exc_segs.iter())
            .all(|(a, b)| a == b)
        {
            continue;
        }
        let child_name = exc_segs[(target_depth - 1) as usize];
        let child_prefix = format!("/{}", exc_segs[..target_depth as usize].join("/"));
        let has_deeper = exc_segs.len() > target_depth as usize;
        if let Some(&idx) = seen_prefixes.get(&child_prefix) {
            if has_deeper {
                if let Some(obj) = items[idx].as_object_mut() {
                    obj.insert("has_children".into(), json!(true));
                }
            }
            continue;
        }
        let is_exact = excludes.iter().any(|e| e == &child_prefix);
        let excluded = is_exact || is_excluded(&child_prefix, &excludes);
        let repaired = crate::sync::recognizer::mojibake::repair_if_mojibake(child_name);
        let repaired_name = (repaired != child_name).then_some(repaired);
        seen_prefixes.insert(child_prefix.clone(), items.len());
        items.push(json!({
            "name": child_name,
            "repaired_name": repaired_name,
            "prefix": child_prefix,
            "file_count": 0,
            "folder_count": 0,
            "failed_count": 0,
            "failure_rate": 0.0,
            "has_children": has_deeper,
            "is_excluded": excluded,
            "is_exact_excluded": is_exact,
        }));
    }

    let breadcrumbs: Vec<Value> = parent_segments
        .iter()
        .enumerate()
        .map(|(idx, seg)| {
            let repaired = crate::sync::recognizer::mojibake::repair_if_mojibake(seg);
            let repaired_name = (repaired != *seg).then_some(repaired);
            json!({
                "name": *seg,
                "repaired_name": repaired_name,
                "path": format!("/{}", parent_segments[..=idx].join("/")),
            })
        })
        .collect();

    let payload = json!({
        "parent": parent,
        "breadcrumbs": breadcrumbs,
        "depth": target_depth,
        "direct_file_count": direct_file_count,
        "parent_excluded": !parent.is_empty() && is_excluded(&parent, &excludes),
        "parent_exact_excluded": !parent.is_empty() && excludes.iter().any(|e| e == &parent),
        "items": items
    });
    DIR_PERSPECTIVE_CACHE.insert(cache_key, payload.clone());
    Ok(Json(payload))
}

#[derive(Deserialize)]
pub(super) struct ExcludePrefixReq {
    prefix: String,
    #[serde(default)]
    action: Option<String>,
}

/// 增删右侧路径排除前缀并热更新配置
pub(super) async fn update_exclude_prefix(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<ExcludePrefixReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let prefix = normalize_prefix(&payload.prefix);
    if prefix.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "路径前缀不能为空".into()));
    }
    let remove = matches!(payload.action.as_deref(), Some("remove"));
    if let Some(action) = payload.action.as_deref() {
        if !matches!(action, "add" | "remove") {
            return Err((StatusCode::BAD_REQUEST, "action 仅支持 add 或 remove".into()));
        }
    }

    let mut prefixes: Vec<String> =
        excluded_prefixes(&state.config.load().sync_path_exclude_prefixes);
    if remove {
        prefixes.retain(|p| p != &prefix);
    } else {
        prefixes.push(prefix.clone());
    }
    let mut seen = HashSet::new();
    let joined = prefixes
        .into_iter()
        .filter(|p| seen.insert(p.clone()))
        .collect::<Vec<_>>()
        .join("\n");

    sqlx::query(
        r#"
        INSERT INTO system_configs (config_key, config_value, value_type, description, updated_at)
        VALUES ('sync.path_exclude_prefixes', $1, 'string', '同步路径排除前缀（每行一个）', NOW())
        ON CONFLICT (config_key) DO UPDATE
        SET config_value = EXCLUDED.config_value, updated_at = NOW()
        "#,
    )
    .bind(&joined)
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let merged = crate::config::BootstrapFileConfig::load_with_env("config.toml")
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .into_dynamic()
        .sync_with_db(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state
        .reload_config(merged)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    invalidate_directory_cache();

    Ok(Json(json!({
        "status": "ok",
        "action": if remove { "remove" } else { "add" },
        "prefix": prefix,
        "path_exclude_prefixes": joined,
    })))
}

/// 清理无任何目录、缓存与播放记录引用的孤立作品
pub(super) async fn cleanup_orphan_cache(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let deleted_count = crate::scraper::resolver::cleanup_orphan_media_works(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;

    Ok(Json(json!({ "status": "ok", "deleted_count": deleted_count })))
}
