use super::super::{bad_request, begin_write, decode_rows, internal, AdminResult, AdminState};
use axum::{
    extract::{Query, State},
    Json,
};
use rx_recognizer::{extract_clean_alist_path, repair_if_mojibake};
use serde::Deserialize;
use serde_json::{json, Value};

const KEY: &str = "sync.path_exclude_prefixes";

#[derive(Deserialize)]
pub(super) struct DirectoryQuery {
    parent: Option<String>,
    limit: Option<i64>,
}

pub(super) async fn list(
    State(state): State<AdminState>,
    Query(query): Query<DirectoryQuery>,
) -> AdminResult<Json<Value>> {
    let parent = query
        .parent
        .as_deref()
        .unwrap_or_default()
        .trim_matches('/');
    let prefix = if parent.is_empty() {
        String::new()
    } else {
        format!("{parent}/")
    };
    let pool = state.repos.db.read_pool();
    let settings = super::options(&state, None).await?;
    let excludes = prefixes(&settings.path_exclude_prefixes);
    let rows = sqlx::query_scalar(
        "WITH paths AS (
           SELECT substr(trim(s.path, '/'), length(?1) + 1) AS child, f.id,
           f.scrape_state IN ('failed', 'conflict', 'no_match') AS failed
           FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id
           WHERE substr(trim(s.path, '/'), 1, length(?1)) = ?1
         ), dirs AS (
           SELECT substr(child, 1, instr(child, '/') - 1) AS name, id, failed,
           instr(substr(child, instr(child, '/') + 1), '/') > 0 AS deeper
           FROM paths WHERE instr(child, '/') > 0
         ) SELECT json_object('name', name, 'file_count', count(*), 'folder_count', count(DISTINCT id),
           'failed_count', count(DISTINCT id) FILTER (WHERE failed),
           'has_children', json(iif(max(deeper), 'true', 'false')))
           FROM dirs GROUP BY name ORDER BY count(*) DESC, name LIMIT ?2",
    ).bind(&prefix).bind(query.limit.unwrap_or(200).clamp(1, 500)).fetch_all(pool).await.map_err(internal)?;
    let direct: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sync_files WHERE substr(trim(path, '/'), 1, length(?1)) = ?1
         AND instr(substr(trim(path, '/'), length(?1) + 1), '/') = 0",
    )
    .bind(prefix)
    .fetch_one(pool)
    .await
    .map_err(internal)?;
    let mut items = decode_rows(rows)?;
    for item in &mut items {
        let name = item["name"].as_str().unwrap_or_default().to_owned();
        let child = format!("/{}/{name}", parent).replace("//", "/");
        let total = item["folder_count"].as_f64().unwrap_or(0.0);
        let failed = item["failed_count"].as_f64().unwrap_or(0.0);
        item["prefix"] = json!(child);
        item["repaired_name"] = json!(repair_if_mojibake(&name));
        item["failure_rate"] = json!(if total > 0.0 { failed / total } else { 0.0 });
        item["is_excluded"] = json!(is_excluded(&child, &excludes));
        item["is_exact_excluded"] = json!(excludes.contains(&child));
    }
    let mut path = String::new();
    let breadcrumbs: Vec<_> = parent
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            path.push('/');
            path.push_str(segment);
            json!({"name": segment, "path": path, "repaired_name": repair_if_mojibake(segment)})
        })
        .collect();
    let parent = if parent.is_empty() {
        String::new()
    } else {
        format!("/{parent}")
    };
    Ok(Json(
        json!({"parent": parent, "depth": breadcrumbs.len(), "breadcrumbs": breadcrumbs, "items": items,
        "direct_file_count": direct, "parent_excluded": is_excluded(&parent, &excludes),
        "parent_exact_excluded": excludes.contains(&parent)}),
    ))
}

#[derive(Deserialize)]
pub(super) struct ExcludePrefix {
    prefix: String,
    action: String,
}

pub(super) async fn exclude(
    State(state): State<AdminState>,
    Json(body): Json<ExcludePrefix>,
) -> AdminResult<Json<Value>> {
    let prefix = extract_clean_alist_path(&body.prefix)
        .filter(|value| !value.trim_matches('/').is_empty() && !value.contains([',', '\n']))
        .ok_or_else(|| bad_request("目录前缀无效"))?;
    let mut tx = begin_write(&state).await?;
    let existing: Option<String> =
        sqlx::query_scalar("SELECT config_value FROM system_configs WHERE config_key = ?")
            .bind(KEY)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?;
    let mut paths = prefixes(
        existing
            .as_deref()
            .unwrap_or(&state.config.sync.path_exclude_prefixes),
    );
    match body.action.as_str() {
        "add" => {
            if !paths.contains(&prefix) {
                paths.push(prefix.clone());
            }
        }
        "remove" => paths.retain(|path| path != &prefix),
        _ => return Err(bad_request("action 必须为 add 或 remove")),
    }
    let joined = paths.join(",");
    sqlx::query(
        "INSERT INTO system_configs (config_key, config_value) VALUES (?, ?)
         ON CONFLICT(config_key) DO UPDATE SET config_value = excluded.config_value,
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    )
    .bind(KEY)
    .bind(&joined)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(Json(
        json!({"status": "ok", "action": body.action, "prefix": prefix, "path_exclude_prefixes": joined}),
    ))
}

fn prefixes(value: &str) -> Vec<String> {
    value
        .split([',', '\n'])
        .filter_map(|value| extract_clean_alist_path(value.trim()))
        .map(|path| path.trim_end_matches('/').to_owned())
        .filter(|path| !path.is_empty())
        .collect()
}

fn is_excluded(path: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|prefix| {
        path == prefix
            || path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}
