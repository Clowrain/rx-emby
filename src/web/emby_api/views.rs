use super::auth::resolve_valid_user_id_with_query;
use super::images::compute_cover_image_tag;
use super::query::EmbyQuery as Query;
use crate::smart_views::VirtualLibraryRule;
use crate::state::{AppState, EnabledVirtualLibrary};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, sync::Arc};

#[derive(Clone, Debug)]
pub(crate) struct AccessibleVirtualLibrary {
    pub filter_rules: Value,
}

#[derive(Clone, Debug)]
pub(crate) struct UserAccessScope {
    pub allowed_categories: Option<Vec<String>>,
    pub virtual_libraries: Vec<AccessibleVirtualLibrary>,
}

impl UserAccessScope {
    pub(crate) fn has_no_access(&self) -> bool {
        matches!(&self.allowed_categories, Some(categories) if categories.is_empty())
            && self.virtual_libraries.is_empty()
    }
}

pub(crate) async fn user_access_scope(
    _state: &AppState,
    _user_id: &str,
) -> Result<Arc<UserAccessScope>, (axum::http::StatusCode, String)> {
    // Authentication is resolved by callers. View preferences only affect GetViews.
    Ok(Arc::new(UserAccessScope {
        allowed_categories: None,
        virtual_libraries: Vec::new(),
    }))
}

#[derive(Default, serde::Deserialize)]
pub(super) struct ViewsQuery {
    api_key: Option<String>,
    #[serde(rename = "IncludeHidden", alias = "includeHidden")]
    include_hidden: Option<String>,
}

pub(super) async fn get_user_views(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(path_user_id): Path<String>,
    Query(q): Query<ViewsQuery>,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let cfg = state.config.load();
    let user_id = resolve_valid_user_id_with_query(
        &state,
        Some(&path_user_id),
        &headers,
        q.api_key.as_deref(),
    )
    .await?;

    let include_hidden = q.include_hidden.as_deref()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let (_, emby_config) = super::auth::load_user_prefs(&state, &user_id).await?;
    let view_ids = |key: &str| {
        emby_config[key].as_array().into_iter().flatten()
            .filter_map(Value::as_str).map(str::to_owned)
    };
    let ordered_views: Vec<String> = view_ids("OrderedViews").collect();
    let my_media_excludes: HashSet<String> = view_ids("MyMediaExcludes").collect();

    let hidden_views = state
        .caches
        .user_hidden_views_cache
        .try_get_with(user_id.clone(), async {
            sqlx::query_scalar::<_, String>(
                "SELECT view_id FROM user_hidden_views WHERE user_id = $1",
            )
            .bind(&user_id)
            .fetch_all(&state.db)
            .await
        })
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let base_libs = vec![
        ("lib_movie", "电影", "movies"),
        ("lib_tv", "电视剧", "tvshows"),
        ("lib_anime", "动漫", "tvshows"),
        ("lib_doc", "纪录片", "movies"),
        ("lib_variety", "综艺", "tvshows"),
    ];

    let base_cover_rows: Vec<(String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT config_key, config_value, updated_at FROM system_configs WHERE config_key LIKE 'base_lib_cover:%'",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| {
        tracing::warn!("查询基础库封面配置失败: {}", e);
        (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?;
    let base_cover_map: HashMap<String, (String, i64)> = base_cover_rows
        .into_iter()
        .filter_map(|(k, v, updated_at)| {
            k.strip_prefix("base_lib_cover:")
                .map(|id| (id.to_string(), (v, updated_at.timestamp())))
        })
        .collect();

    let mut items: Vec<Value> = base_libs
        .into_iter()
        .filter(|(id, _, _)| !hidden_views.iter().any(|hidden| hidden == id))
        .map(|(id, name, ctype)| {
            let (cover, revision) = base_cover_map
                .get(id)
                .map(|(v, r)| (Some(v.as_str()), *r))
                .unwrap_or((None, 1));
            let tag = compute_cover_image_tag(cover, revision);
            json!({
                "Id": id,
                "Name": name,
                "ServerId": cfg.server_id,
                "Type": "CollectionFolder",
                "CollectionType": ctype,
                "IsFolder": true,
                "ImageTags": { "Primary": tag }
            })
        })
        .collect();

    // 追加已启用的自定义虚拟媒体库 (Smart Views)
    let vlibs = state
        .caches
        .enabled_vlibs_cache
        .try_get_with("enabled".to_string(), async {
            sqlx::query_as::<_, EnabledVirtualLibrary>(
                "SELECT id, name, icon_type, cover_image, cover_revision, audience
                 FROM virtual_libraries WHERE is_enabled ORDER BY sort_order, id",
            )
            .fetch_all(&state.db)
            .await
        })
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    for EnabledVirtualLibrary { id, name, icon_type, cover_image, cover_revision, audience } in vlibs {
        let view_id = format!("lib_vlib_{id}");
        if hidden_views.contains(&view_id)
            || !audience.iter().any(|member| member == "*" || member == &user_id)
        {
            continue;
        }
        let ctype = if icon_type == "movies" || icon_type == "movie" {
            "movies"
        } else {
            "tvshows"
        };
        let image_tag = compute_cover_image_tag(cover_image.as_deref(), cover_revision);
        // 视图仅投放 Primary：图片接口对视图的 Backdrop 与 Primary 返回同一资源，
        // 同时投放会诱发客户端冗余拉取
        items.push(json!({
            "Id": view_id,
            "Name": name,
            "ServerId": cfg.server_id,
            "Type": "CollectionFolder",
            "CollectionType": ctype,
            "IsFolder": true,
            "ImageTags": { "Primary": image_tag }
        }));
    }

    // 追加 Tier 4（方案 4B）独立物理「网盘目录」视图（仅当存在 browse_nodes 且未被用户隐藏时展示）
    if !hidden_views.iter().any(|hidden| hidden == "lib_folders") {
        let has_browse_nodes = state
            .caches
            .browse_node_cache
            .try_get_with("has_any".to_string(), async {
                let exists = crate::scraper::browse_tree::has_any_browse_nodes(&state.db).await?;
                Ok::<_, anyhow::Error>(json!(exists))
            })
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if has_browse_nodes {
            let (cover, revision) = base_cover_map
                .get("lib_folders")
                .map(|(v, r)| (Some(v.as_str()), *r))
                .unwrap_or((None, 1));
            let tag = compute_cover_image_tag(cover, revision);
            items.push(json!({
                "Id": "lib_folders",
                "Name": crate::scraper::browse_tree::BROWSE_CATEGORY,
                "ServerId": cfg.server_id,
                "Type": "CollectionFolder",
                "CollectionType": "folders",
                "IsFolder": true,
                "ImageTags": { "Primary": tag }
            }));
        }
    }

    if !include_hidden {
        items.retain(|item| !my_media_excludes.contains(item["Id"].as_str().unwrap()));
    }
    items.sort_by_key(|item| {
        ordered_views.iter().position(|id| item["Id"] == id.as_str()).unwrap_or(usize::MAX)
    });

    Ok(Json(json!({
        "Items": items,
        "TotalRecordCount": items.len(),
        "StartIndex": 0
    })))
}

#[cfg(test)]
fn normalize_allowed_categories(categories: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::with_capacity(categories.len());
    for category in categories {
        let value = match category.as_str() {
            "lib_movie" => "电影",
            "lib_tv" => "电视剧",
            "lib_anime" => "动漫",
            "lib_doc" => "纪录片",
            "lib_variety" => "综艺",
            _ => category.as_str(),
        };
        if !normalized.iter().any(|existing| existing == value) {
            normalized.push(value.to_owned());
        }
    }
    normalized
}

/// 统计某个虚拟媒体库规则当前在库内命中的影视作品数（5 分钟 Singleflight 缓存）
pub async fn count_virtual_library_matches(
    state: &AppState,
    rule: &VirtualLibraryRule,
) -> Result<i64, sqlx::Error> {
    let rule_json = serde_json::to_value(rule).map_err(|e| sqlx::Error::Configuration(e.into()))?;
    let cache_key = format!(
        "vlib_cnt:{:016x}",
        xxhash_rust::xxh3::xxh3_64(rule_json.to_string().as_bytes())
    );
    let sql = format!(
        "SELECT COUNT(*) FROM media_works m LEFT JOIN media_work_details d ON d.work_id = m.id WHERE m.active_folder_count > 0 AND m.category <> '网盘目录' AND $1::jsonb IS NOT NULL AND {}",
        rule.sql_predicate("$1::jsonb")
    );
    state
        .caches
        .vlib_count_cache
        .try_get_with(cache_key, async {
            sqlx::query_scalar::<_, i64>(&sql)
                .bind(&rule_json)
                .fetch_one(&state.db)
                .await
        })
        .await
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))
}

pub(super) fn base_library_category(item_id: &str) -> Option<&'static str> {
    match item_id {
        "lib_movie" => Some("电影"),
        "lib_tv" => Some("电视剧"),
        "lib_anime" => Some("动漫"),
        "lib_doc" => Some("纪录片"),
        "lib_variety" => Some("综艺"),
        _ => None,
    }
}

#[cfg(test)]
mod access_scope_tests {
    use super::{normalize_allowed_categories, AccessibleVirtualLibrary, UserAccessScope};

    #[test]
    fn category_ids_and_display_names_normalize_to_same_acl_value() {
        assert_eq!(
            normalize_allowed_categories(vec!["lib_movie".into(), "电影".into()]),
            vec!["电影"]
        );
    }

    #[test]
    fn empty_restricted_categories_and_no_libraries_means_no_access() {
        assert!(UserAccessScope {
            allowed_categories: Some(vec![]),
            virtual_libraries: vec![],
        }
        .has_no_access());
        assert!(!UserAccessScope {
            allowed_categories: None,
            virtual_libraries: vec![],
        }
        .has_no_access());
        assert!(!UserAccessScope {
            allowed_categories: Some(vec![]),
            virtual_libraries: vec![AccessibleVirtualLibrary {
                filter_rules: serde_json::json!({"media_type":"movie"}),
            }],
        }
        .has_no_access());
    }
}
