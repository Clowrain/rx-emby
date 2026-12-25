use super::sql::*;
use super::*;
use serde_json::json;
use std::collections::HashMap;
pub async fn get_user_items(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(path_user_id): Path<String>,
    Query(q): Query<ItemsQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let user_id = resolve_valid_user_id_with_query(
        &state,
        Some(&path_user_id),
        &headers,
        q.api_key.as_deref(),
    )
    .await?;
    Ok(Json(get_user_items_inner(&state, &user_id, &headers, &q).await?))
}

/// 用户视图根条目（`GET /Users/:user_id/Items/Root`）：
/// 部分客户端（VidHub / Yamby 等）展开媒体库前会先请求 Root 文件夹
pub async fn get_root_folder(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(path_user_id): Path<String>,
    Query(q): Query<ItemsQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let _user_id = resolve_valid_user_id_with_query(
        &state,
        Some(&path_user_id),
        &headers,
        q.api_key.as_deref(),
    )
    .await?;
    let cfg = state.config.load();
    Ok(Json(json!({
        "Id": "root",
        "Name": "Root",
        "ServerId": cfg.server_id,
        "Type": "Folder",
        "CanDownload": false,
        "IsFolder": true,
        "UserData": {
            "PlaybackPositionTicks": 0,
            "PlayCount": 0,
            "IsFavorite": false,
            "Played": false
        }
    })))
}

/// 非 user-scoped 别名 `GET /Items`：从令牌 / UserId / api_key 解析用户
pub async fn get_items_unscoped(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<ItemsQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let user_id = resolve_valid_user_id_with_query(
        &state,
        q.user_id.as_deref(),
        &headers,
        q.api_key.as_deref(),
    )
    .await?;
    Ok(Json(get_user_items_inner(&state, &user_id, &headers, &q).await?))
}

pub(in crate::web::emby_api) async fn get_user_items_inner(
    state: &AppState,
    user_id: &str,
    headers: &HeaderMap,
    q: &ItemsQuery,
) -> Result<Value, (StatusCode, String)> {
    get_user_items_with_default_sort(state, user_id, headers, q, "", &[]).await
}

pub(super) async fn get_user_items_with_default_sort(
    state: &AppState,
    user_id: &str,
    headers: &HeaderMap,
    q: &ItemsQuery,
    default_sort: &str,
    exclude_categories: &[String],
) -> Result<Value, (StatusCode, String)> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let offset = q.start_index.max(0);
    // Media works are already the direct children of base-library folders; this
    // flag is consumed here without changing the stable default response shape.
    let _recursive = q.recursive;
    let cfg = state.config.load();

    if let Some(parent) = q
        .parent_id
        .as_deref()
        .filter(|p| p.starts_with("pl_") || p.starts_with("col_"))
    {
        return crate::web::emby_api::playlists::list_items(
            state,
            user_id,
            parent,
            parent.starts_with("col_"),
            offset as usize,
            Some(limit as usize),
        )
        .await;
    }

    // Tier 4（方案 4B）：按预计算 browse_nodes 分层懒加载网盘物理目录树（O(1) 索引 + Moka 缓存）
    if let Some(parent) = q
        .parent_id
        .as_deref()
        .filter(|p| *p == "lib_folders" || p.starts_with("bdir_"))
    {
        let parent_node_id = if parent == "lib_folders" {
            0i64
        } else {
            parent
                .strip_prefix("bdir_")
                .and_then(|s| s.parse::<i64>().ok())
                .ok_or_else(|| (StatusCode::BAD_REQUEST, "无效的目录节点 ID".to_string()))?
        };
        let search = q
            .search_term
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let mut page = list_browse_nodes_emby(
            state,
            &cfg.server_id,
            parent_node_id,
            offset,
            limit,
            search.as_deref(),
        )
        .await?;
        // 目录缓存由所有账号共享，下载权限只写入当前响应。
        let (can_download, _) = super::super::auth::load_user_prefs(state, user_id).await?;
        if let Some(items) = page["Items"].as_array_mut() {
            for item in items {
                item["CanDownload"] = json!(can_download && item["Type"] == "Movie");
            }
        }
        return Ok(page);
    }

    let merge_discovery = discovery_merge_allowed(q);

    // 1. 解析 Filters 参数（如 IsFavorite, IsResumable, IsPlayed, IsUnplayed）
    let filter_set: HashSet<&str> = q
        .filters
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    if filter_set.contains("IsResumable") {
        return get_resume_items_inner(state, user_id, limit, q).await;
    }

    // 2. 解析 IncludeItemTypes 参数（如 Series, Movie, Episode, Season, Video）
    let mut type_set: HashSet<&str> = q
        .include_item_types
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if let Some(excluded) = q.exclude_item_types.as_deref() {
        for kind in excluded
            .split(',')
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
        {
            type_set.remove(kind);
        }
    }

    let has_media_type = type_set
        .iter()
        .any(|t| matches!(*t, "Series" | "Movie" | "Episode" | "Season" | "Video"));

    if !has_media_type && (type_set.contains("Playlist") || type_set.contains("BoxSet")) {
        return crate::web::emby_api::playlists::discover(
            state,
            user_id,
            type_set.contains("Playlist"),
            type_set.contains("BoxSet"),
            offset as usize,
            limit as usize,
            q.search_term.as_deref(),
        )
        .await;
    }

    // 客户端仅请求尚未支持的集合类型时返回空集
    if !type_set.is_empty() && !has_media_type {
        return Ok(json!({ "Items": [], "TotalRecordCount": 0, "StartIndex": offset }));
    }
    // 收藏的 Episode/Season/Video 按整部影视维度收藏，直接返回空列表防止把剧集主条目混入
    if favorite_filter_has_no_supported_media_type(filter_set.contains("IsFavorite"), &type_set) {
        return Ok(json!({ "Items": [], "TotalRecordCount": 0, "StartIndex": offset }));
    }

    // 3. 展开某部剧/某季的子列表（ParentId = work_123 / media_123 / season_123_2）
    if let Some(ref pid) = q.parent_id {
        let work_parent = pid
            .strip_prefix("work_")
            .or_else(|| pid.strip_prefix("media_"))
            .and_then(parse_work_id);
        if let Some(mid) = work_parent {
            ensure_media_accessible(state, user_id, mid).await?;
            let search_term = q.search_term.as_deref();
            if type_set.contains("Season")
                && !type_set.contains("Episode")
                && !type_set.contains("Video")
            {
                return get_seasons_for_media(
                    state,
                    user_id,
                    mid,
                    search_term,
                    q.start_index,
                    limit,
                )
                .await;
            }
            return get_episodes_for_media(
                state,
                user_id,
                mid,
                None,
                search_term,
                q.start_index,
                limit,
            )
            .await;
        }
        if let Some((wid, snum)) = parse_season_id(pid) {
            ensure_media_accessible(state, user_id, wid).await?;
            return get_episodes_for_media(
                state,
                user_id,
                wid,
                Some(snum),
                q.search_term.as_deref(),
                q.start_index,
                limit,
            )
            .await;
        }
    }

    let access_scope = crate::web::emby_api::views::user_access_scope(state, user_id).await?;
    let mut vlib_rule: Option<VirtualLibraryRule> = None;
    if let Some(pid) = q
        .parent_id
        .as_deref()
        .filter(|p| p.starts_with("lib_vlib_"))
    {
        let vid = pid
            .strip_prefix("lib_vlib_")
            .unwrap_or(pid)
            .parse::<i32>()
            .map_err(|_| (StatusCode::BAD_REQUEST, "无效的智能视图 ID".into()))?;
        let row: Option<Value> = sqlx::query_scalar(
            "SELECT filter_rules FROM virtual_libraries WHERE id=$1 AND is_enabled=TRUE",
        )
        .bind(vid)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let Some(rules) = row else {
            return Err((StatusCode::NOT_FOUND, "智能视图不存在或已停用".into()));
        };
        let rule: VirtualLibraryRule = serde_json::from_value(rules).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("智能视图规则损坏：{}", e),
            )
        })?;
        rule.validate()
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        vlib_rule = Some(rule);
    }
    let rule_json = vlib_rule
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let category_filter = match q.parent_id.as_deref() {
        Some("lib_movie") => Some("电影"),
        Some("lib_tv") => Some("电视剧"),
        Some("lib_anime") => Some("动漫"),
        Some("lib_doc") => Some("纪录片"),
        Some("lib_variety") => Some("综艺"),
        _ => None,
    };

    // 客户端类型与视图规则各自过滤，冲突时结果为空。
    let media_type_filter = match (type_set.contains("Movie"), type_set.contains("Series")) {
        (true, false) => Some("movie"),
        (false, true) => Some("tv"),
        _ => None,
    };

    // 全局单集列表（IncludeItemTypes=Episode 无剧集父级）：真正查询 sync_files + work_episodes
    if type_set.contains("Episode") && !type_set.contains("Series") && !type_set.contains("Movie") {
        let media = get_episodes_listing(
            state,
            user_id,
            q,
            EpisodeListingOptions {
                category_filter: category_filter.map(str::to_string),
                exclude_categories: exclude_categories.to_vec(),
                access_scope: access_scope.clone(),
                vlib_rule: vlib_rule.clone(),
                limit,
                offset,
            },
        )
        .await?;
        return crate::web::emby_api::playlists::merge_discovery_page(
            state,
            user_id,
            media,
            type_set.contains("Playlist") && merge_discovery,
            type_set.contains("BoxSet") && merge_discovery,
            q,
        )
        .await;
    }

    let only_favorite = filter_set.contains("IsFavorite");
    let only_played = filter_set.contains("IsPlayed");
    let only_unplayed = filter_set.contains("IsUnplayed");

    let search_term = q.search_term.as_deref();
    let search_pattern = build_search_pattern(search_term);
    let search_tmdb = numeric_tmdb_id(search_term);

    // 解析指定 Ids 批量查询：空 Ids= 视为未过滤；支持 work_* / media_* / season_* / ep_* / 纯数字
    let explicit_ids = parse_explicit_work_ids(q.ids.as_deref());

    // 4. 组装排序规则（完整支持逗号分隔多字段 SortBy 与 SortOrder）
    let requested_sort = q
        .sort_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let vlib_sort = vlib_rule.as_ref().and_then(|r| r.sort_by.as_deref());
    let sort_key = requested_sort.or(vlib_sort).unwrap_or(default_sort);

    let normalized =
        super::super::metadata_lists::normalize_metadata_query(state, user_id, q).await?;
    let q = &normalized;
    let requested_fields: HashSet<String> = q
        .fields
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let genre_names = super::super::metadata_lists::resolve_metadata_ids(
        state,
        user_id,
        q.genre_ids.as_deref(),
        "m.genres",
        "genre",
    )
    .await?;
    let studio_names = super::super::metadata_lists::resolve_metadata_ids(
        state,
        user_id,
        q.studio_ids.as_deref(),
        "m.networks",
        "studio",
    )
    .await?;
    let person_names = super::super::metadata_lists::resolve_metadata_ids(
        state,
        user_id,
        q.person_ids.as_deref(),
        super::super::metadata_lists::PERSON_NAMES,
        "person",
    )
    .await?;
    let mut person_values = split_metadata_values(q.persons.as_deref());
    person_values.extend(person_names.unwrap_or_default());
    let person_filter = person_values.join("|");
    let artists_filter = [q.artists.as_deref(), q.artist_ids.as_deref()]
        .into_iter()
        .flatten()
        .filter(|value| !value.trim().is_empty())
        .collect::<Vec<_>>()
        .join("|");
    let filters = MediaListFilters {
        user_id,
        access_scope: access_scope.as_ref(),
        category_filter,
        media_type_filter,
        search_pattern: search_pattern.as_deref(),
        search_tmdb,
        explicit_ids: explicit_ids.as_deref(),
        genres: q.genres.as_deref(),
        studios: q.studios.as_deref(),
        tags: q.tags.as_deref(),
        years: q.years.as_deref(),
        official_ratings: q.official_ratings.as_deref(),
        persons: (!person_filter.is_empty()).then_some(person_filter.as_str()),
        artists: (!artists_filter.is_empty()).then_some(artists_filter.as_str()),
        genre_ids: genre_names.as_deref(),
        studio_ids: studio_names.as_deref(),
        only_favorite,
        only_played,
        only_unplayed,
        rule_json: rule_json.as_ref(),
        rule: vlib_rule.as_ref(),
    };

    let mut sql = DynSql::new(
        r#"SELECT m.id, m.media_type, m.tmdb_id, m.title, m.sort_title, m.original_title, m.year, m.premiered_at, d.overview, m.genres,
                  m.rating, m.poster_path, m.backdrop_path, m.created_at,
                  CASE WHEN m.media_type = 'tv' THEN m.number_of_seasons END AS num_seasons,
                  CASE WHEN m.media_type = 'tv' THEN m.number_of_episodes END AS num_episodes
           FROM media_works m LEFT JOIN media_work_details d ON d.work_id = m.id
           WHERE "#,
    );
    push_media_filters(&mut sql, &filters)?;
    push_category_exclusions(&mut sql, exclude_categories)?;
    sql.push(" ORDER BY ");

    // DatePlayed / PlayCount 排序子查询需要 user_id：预占下一个参数编号
    let user_param = sql.next_param();
    let sort_order = if requested_sort.is_none() && vlib_sort.is_some() {
        None
    } else {
        q.sort_order.as_deref()
    };
    let (order_clause, user_uses) = build_emby_order_clause(sort_key, sort_order, Some(&user_param));
    sql.push(&order_clause);
    if user_uses > 0 {
        let _ = sql.bind(user_id.to_string())?;
    }

    sql.push_pagination(limit, offset)?;

    let can_cache_vlib = vlib_rule.is_some()
        && !only_favorite
        && !only_played
        && !only_unplayed
        && user_uses == 0
        && !sort_key
            .split(',')
            .any(|f| f.trim().eq_ignore_ascii_case("Random"))
        && search_pattern.is_none()
        && search_tmdb.is_none()
        && explicit_ids.is_none()
        && filters.genres.is_none()
        && filters.studios.is_none()
        && filters.tags.is_none()
        && filters.years.is_none()
        && filters.official_ratings.is_none()
        && filters.persons.is_none()
        && filters.artists.is_none()
        && filters.genre_ids.is_none()
        && filters.studio_ids.is_none();

    let fetch_page = async {
        let rows: Vec<MediaListRow> =
            sqlx::query_as_with::<Postgres, MediaListRow, _>(&sql.sql, sql.args)
                .fetch_all(&state.db)
                .await
                .map_err(|e| {
                    tracing::error!("查询媒体列表失败: {}", e);
                    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
                })?;

        let total = if rows.is_empty() && offset == 0 && limit > 0 {
            0
        } else if !rows.is_empty() && (rows.len() as i64) < limit {
            offset + rows.len() as i64
        } else {
            let mut count_sql = DynSql::new("SELECT COUNT(*) FROM media_works m LEFT JOIN media_work_details d ON d.work_id = m.id WHERE ");
            push_media_filters(&mut count_sql, &filters)?;
            push_category_exclusions(&mut count_sql, exclude_categories)?;
            sqlx::query_scalar_with::<Postgres, i64, _>(&count_sql.sql, count_sql.args)
                .fetch_one(&state.db)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        };
        Ok::<_, (StatusCode, String)>(Arc::new((rows, total)))
    };

    let (rows, total) = if can_cache_vlib {
        let key_payload = format!(
            "{}|{}|{:?}|{:?}|{}|{:?}|{}|{}",
            q.parent_id.as_deref().unwrap_or(""),
            rule_json
                .as_ref()
                .map(|v| v.to_string())
                .unwrap_or_default(),
            access_scope,
            media_type_filter,
            sort_key,
            sort_order,
            limit,
            offset
        );
        let cache_key = format!(
            "vlib:{:016x}",
            xxhash_rust::xxh3::xxh3_64(key_payload.as_bytes())
        );
        let cached = state
            .caches
            .vlib_list_cache
            .try_get_with(cache_key, fetch_page)
            .await
            .map_err(|e| (*e).clone())?;
        (cached.0.clone(), cached.1)
    } else {
        let page = fetch_page.await?;
        match Arc::try_unwrap(page) {
            Ok(inner) => inner,
            Err(shared) => (shared.0.clone(), shared.1),
        }
    };

    // 批量加载当前用户的收藏集合与播放历史，填充 UserData
    let page_mids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let page_tids: Vec<i32> = rows.iter().filter_map(|r| r.tmdb_id).collect();
    let fav_rows: Vec<(Option<i64>, Option<i32>, String)> = if page_mids.is_empty() {
        vec![]
    } else {
        sqlx::query_as(
            "SELECT work_id, tmdb_id, media_type FROM user_favorites WHERE user_id = $1 AND (work_id = ANY($2) OR (tmdb_id IS NOT NULL AND tmdb_id = ANY($3)))",
        )
        .bind(user_id)
        .bind(&page_mids)
        .bind(&page_tids)
        .fetch_all(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    };
    let mut favorite_work_ids = HashSet::new();
    let mut favorite_tmdb_ids: HashMap<String, HashSet<i32>> = HashMap::new();
    for (work_id, tmdb_id, media_type) in &fav_rows {
        if let Some(work_id) = work_id {
            favorite_work_ids.insert(*work_id);
        }
        if let Some(tmdb_id) = tmdb_id {
            favorite_tmdb_ids
                .entry(media_type.clone())
                .or_default()
                .insert(*tmdb_id);
        }
    }
    let fav_set = (favorite_work_ids, favorite_tmdb_ids);
    let hist_rows: Vec<PageHistoryRow> = if page_mids.is_empty() {
        vec![]
    } else {
        sqlx::query_as(
            r#"
            SELECT work_id, tmdb_id, media_type, season_number, episode_number, position_ticks, is_played, play_count, last_played_at
            FROM play_histories
            WHERE user_id = $1
              AND (work_id = ANY($2) OR (tmdb_id IS NOT NULL AND tmdb_id = ANY($3)))
            "#,
        )
        .bind(user_id)
        .bind(&page_mids)
        .bind(&page_tids)
        .fetch_all(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    };

    let tv_present_counts: std::collections::HashMap<i64, (i64, i64)> = if page_mids.is_empty() {
        Default::default()
    } else {
        let present: Vec<(i64, i32, i32)> = sqlx::query_as("SELECT DISTINCT f.work_id, sf.season_number::int4, sf.episode_number::int4 FROM sync_files sf JOIN sync_folders f ON f.id=sf.folder_id WHERE f.work_id=ANY($1) AND f.is_ignored=FALSE")
            .bind(&page_mids).fetch_all(&state.db).await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,e.to_string()))?;
        let mut played_by_work: HashMap<i64, HashSet<(i32, i32)>> = HashMap::new();
        let mut played_by_tmdb: HashMap<(i32, String), HashSet<(i32, i32)>> = HashMap::new();
        for h in hist_rows.iter().filter(|h| h.is_played) {
            let key = (h.season_number, h.episode_number);
            if let Some(wid) = h.work_id {
                played_by_work.entry(wid).or_default().insert(key);
            }
            if let Some(tid) = h.tmdb_id {
                played_by_tmdb
                    .entry((tid, h.media_type.clone()))
                    .or_default()
                    .insert(key);
            }
        }
        let work_tmdb_keys: HashMap<i64, (i32, &str)> = rows
            .iter()
            .filter_map(|r| r.tmdb_id.map(|tid| (r.id, (tid, r.media_type.as_str()))))
            .collect();
        let mut result: HashMap<i64, (i64, i64)> = HashMap::new();
        for (wid, season, episode) in present {
            let entry = result.entry(wid).or_default();
            entry.0 += 1;
            let tmdb_played = work_tmdb_keys
                .get(&wid)
                .and_then(|(tmdb_id, media_type)| {
                    played_by_tmdb.get(&(*tmdb_id, (*media_type).to_string()))
                })
                .is_some_and(|eps| eps.contains(&(season, episode)));
            let played = played_by_work
                .get(&wid)
                .is_some_and(|eps| eps.contains(&(season, episode)))
                || tmdb_played;
            if played {
                entry.1 += 1;
            }
        }
        result
    };
    let mut histories_by_work: HashMap<i64, Vec<&PageHistoryRow>> = HashMap::new();
    let mut histories_by_tmdb: HashMap<(i32, &str), Vec<&PageHistoryRow>> = HashMap::new();
    for history in &hist_rows {
        if let Some(wid) = history.work_id {
            histories_by_work.entry(wid).or_default().push(history);
        }
        if let Some(tid) = history.tmdb_id {
            histories_by_tmdb
                .entry((tid, history.media_type.as_str()))
                .or_default()
                .push(history);
        }
    }
    let (can_download, _) = super::super::auth::load_user_prefs(state, user_id).await?;
    let mut items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let emby_type = if r.media_type == "movie" {
                "Movie"
            } else {
                "Series"
            };
            let is_folder = r.media_type != "movie";
            let mut image_tags = json!({});
            if r.poster_path.is_some() {
                image_tags["Primary"] = json!(crate::web::emby_api::images::image_path_tag(
                    r.poster_path.as_deref()
                ));
            }

            let is_fav =
                only_favorite || is_media_favorited(&fav_set, r.id, r.tmdb_id, &r.media_type);
            let mut matching_histories: Vec<&PageHistoryRow> = histories_by_work.get(&r.id).into_iter().flatten().copied().collect();
            if let Some(tid) = r.tmdb_id {
                matching_histories.extend(histories_by_tmdb.get(&(tid, r.media_type.as_str())).into_iter().flatten().copied());
            }
            matching_histories.retain(|h| r.media_type != "movie" || (h.season_number == 0 && h.episode_number == 1));
            let play_count = matching_histories
                .iter()
                .map(|h| h.play_count)
                .max()
                .unwrap_or(0);
            let last_played_date = matching_histories.iter().map(|h| h.last_played_at).max();
            let (pos_ticks, is_played) = if r.media_type == "movie" {
                matching_histories
                    .iter()
                    .find(|h| h.season_number == 0 && h.episode_number == 1)
                    .map(|h| (h.position_ticks, h.is_played))
                    .unwrap_or((0, false))
            } else {
                let present = tv_present_counts.get(&r.id).copied().unwrap_or((0, 0));
                (0, present.0 > 0 && present.0 == present.1)
            };

            let tv_present = tv_present_counts.get(&r.id).copied().unwrap_or((0, 0));
            let mut obj = json!({
                "Id": format!("work_{}", r.id),
                "Name": r.title,
                "SortName": r.sort_title.as_deref().filter(|name| !name.is_empty()).unwrap_or(&r.title),
                "OriginalTitle": r.original_title,
                "ServerId": cfg.server_id,
                "Type": emby_type,
                "CanDownload": can_download && r.media_type == "movie",
                "IsFolder": is_folder,
                "ProductionYear": r.year,
                "DateCreated": r.created_at.to_rfc3339(),
                "Overview": r.overview,
                "CommunityRating": r.rating,
                "ImageTags": image_tags,
                "UserData": {
                    "PlaybackPositionTicks": pos_ticks,
                    "PlayCount": play_count,
                    "LastPlayedDate": last_played_date,
                    "IsFavorite": is_fav,
                    "Played": is_played,
                    "UnplayedItemCount": if r.media_type == "tv" { tv_present.0.saturating_sub(tv_present.1) } else { 0 }
                }
            });
            if requested_fields.contains("genres") {
                obj["Genres"] = json!(r.genres);
            }
            if let Some(ref pdate) = r.premiered_at {
                if !pdate.is_empty() {
                    obj["PremiereDate"] = json!(pdate);
                }
            }
            if r.backdrop_path.is_some() {
                obj["BackdropImageTags"] = json!([crate::web::emby_api::images::image_path_tag(
                    r.backdrop_path.as_deref()
                )]);
            }
            if let Some(tid) = r.tmdb_id {
                obj["ProviderIds"] = json!({ "Tmdb": tid.to_string() });
            }
            if r.media_type == "tv" {
                if let Some(seasons) = r.num_seasons {
                    obj["ChildCount"] = json!(seasons);
                }
                if let Some(episodes) = r.num_episodes {
                    obj["RecursiveItemCount"] = json!(episodes);
                }
            } else {
                obj["RecursiveItemCount"] = json!(1);
            }
            obj
        })
        .collect();

    if requested_fields.contains("mediasources") {
        let token = extract_emby_token(headers, q.api_key.as_deref()).unwrap_or_default();
        let mut movie_work_ids = Vec::new();
        for item in &items {
            if item.get("Type").and_then(Value::as_str) == Some("Movie") {
                let work_id = item
                    .get("Id")
                    .and_then(Value::as_str)
                    .and_then(parse_work_id)
                    .ok_or_else(|| {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "invalid generated item id".into(),
                        )
                    })?;
                movie_work_ids.push(work_id);
            }
        }
        let mut sources_by_work =
            build_media_sources_for_movies(state, &token, "", &movie_work_ids).await?;
        for item in &mut items {
            let media_sources = if item.get("Type").and_then(Value::as_str) == Some("Movie") {
                let work_id = item
                    .get("Id")
                    .and_then(Value::as_str)
                    .and_then(parse_work_id)
                    .ok_or_else(|| {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "invalid generated item id".into(),
                        )
                    })?;
                sources_by_work.remove(&work_id).unwrap_or_default()
            } else {
                Vec::new()
            };
            item["MediaSources"] = json!(media_sources);
        }
    }

    // 混合查询先保持媒体的既有筛选/排序，再分页接续按名称排序的列表。
    crate::web::emby_api::playlists::merge_discovery_page(
        state,
        user_id,
        json!({
            "Items": items,
            "StartIndex": offset,
            "TotalRecordCount": total
        }),
        type_set.contains("Playlist") && merge_discovery,
        type_set.contains("BoxSet") && merge_discovery,
        q,
    )
    .await
}

pub(super) fn push_category_exclusions(
    sql: &mut DynSql,
    categories: &[String],
) -> Result<(), (StatusCode, String)> {
    if !categories.is_empty() {
        sql.push_bind_push(" AND m.category <> ALL(", categories.to_vec(), ")")?;
    }
    Ok(())
}

fn discovery_merge_allowed(q: &ItemsQuery) -> bool {
    let root_parent = q.parent_id.as_deref().is_none_or(|p| p == "root");
    let has_values = [
        &q.genres,
        &q.genre_ids,
        &q.studios,
        &q.studio_ids,
        &q.tags,
        &q.years,
        &q.official_ratings,
        &q.person_ids,
        &q.persons,
        &q.artist_ids,
        &q.artists,
    ]
    .iter()
    .any(|v| v.as_deref().is_some_and(|s| !s.trim().is_empty()));
    let filters: HashSet<_> = q
        .filters
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .collect();
    root_parent
        && !has_values
        && q.ids.as_deref().is_none_or(|s| s.trim().is_empty())
        && !["IsFavorite", "IsPlayed", "IsUnplayed"]
            .iter()
            .any(|f| filters.contains(f))
}

/// 收藏过滤仅在客户端明确指定了不支持的非空类型集合时返回空列表。
fn favorite_filter_has_no_supported_media_type(is_favorite: bool, types: &HashSet<&str>) -> bool {
    is_favorite && !types.is_empty() && !types.contains("Series") && !types.contains("Movie")
}

/// 解析 `Ids=` 参数为 work 主键集合：空串视为未过滤；`season_*` / `ep_*` 归并为所属作品 ID
fn parse_explicit_work_ids(raw: Option<&str>) -> Option<Vec<i64>> {
    let raw = raw.map(str::trim).filter(|s| !s.is_empty())?;
    let mut ids = Vec::new();
    for token in raw.split(',') {
        let t = token.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(wid) = parse_work_id(t) {
            ids.push(wid);
            continue;
        }
        if let Some((wid, _)) = parse_season_id(t) {
            ids.push(wid);
            continue;
        }
        if let Some((wid, _, _)) = parse_episode_id(t) {
            ids.push(wid);
        }
        // 无法识别的 ID 忽略；若全部无法识别则匹配空集
    }
    Some(ids)
}

#[derive(sqlx::FromRow)]
struct PageHistoryRow {
    work_id: Option<i64>,
    tmdb_id: Option<i32>,
    media_type: String,
    season_number: i32,
    episode_number: i32,
    position_ticks: i64,
    is_played: bool,
    play_count: i32,
    last_played_at: chrono::DateTime<chrono::Utc>,
}

/// 解析 Emby 客户端逗号分隔的 `SortBy` 与 `SortOrder` 参数，生成稳定的 PostgreSQL ORDER BY 子句。
/// `user_param` 为 user_id 绑定参数占位符；返回值附带该占位符出现的次数（调用方按此数量绑定 user_id）。
fn build_emby_order_clause(
    sort_by: &str,
    sort_order: Option<&str>,
    user_param: Option<&str>,
) -> (String, usize) {
    let orders: Vec<bool> = sort_order
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.eq_ignore_ascii_case("Ascending") || s.eq_ignore_ascii_case("asc"))
        .collect();

    let uid = user_param.unwrap_or("$1");
    let mut user_uses = 0usize;
    let mut clauses: Vec<String> = Vec::new();
    let mut first_is_asc: Option<bool> = None;
    let mut sorts_by_rating = false;
    let premiere_date = "COALESCE(NULLIF(premiered_at, ''), CASE WHEN year IS NOT NULL THEN year::text || '-01-01' ELSE NULL END)";

    for (idx, raw_field) in sort_by
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("IsFolder"))
        .enumerate()
    {
        if clauses.len() >= 3 {
            break;
        }
        let default_asc = matches!(raw_field, "SortName" | "Name" | "OriginalTitle");
        let is_asc = orders
            .get(idx)
            .copied()
            .or_else(|| orders.last().copied())
            .unwrap_or(default_asc);
        if first_is_asc.is_none() {
            first_is_asc = Some(is_asc);
        }
        let dir = if is_asc { "ASC" } else { "DESC" };

        let expr = match raw_field {
            "DateCreated" => format!("created_at {}", dir),
            "DateLastContentAdded" => format!("updated_at {}", dir),
            "PremiereDate" => format!("{premiere_date} {dir} NULLS LAST"),
            "ProductionYear" => format!("year {} NULLS LAST", dir),
            "Popularity" => format!("popularity {} NULLS LAST", dir),
            "CommunityRating" | "CriticRating" => {
                sorts_by_rating = true;
                format!("rating {dir}")
            }
            "SortName" => format!("COALESCE(NULLIF(m.sort_title, ''), m.title) {}", dir),
            "Name" => format!("m.title {}", dir),
            "OriginalTitle" => format!("m.original_title {} NULLS LAST", dir),
            "DatePlayed" => {
                user_uses += 1;
                format!(
                    "(SELECT MAX(ph.last_played_at) FROM play_histories ph WHERE ph.user_id = {uid} AND ((ph.tmdb_id IS NOT NULL AND ph.tmdb_id = m.tmdb_id AND ph.media_type = m.media_type) OR ph.work_id = m.id)) {} NULLS LAST",
                    dir
                )
            }
            "PlayCount" => {
                user_uses += 1;
                format!(
                    "(SELECT COALESCE(MAX(ph.play_count), 0) FROM play_histories ph WHERE ph.user_id = {uid} AND ((ph.tmdb_id IS NOT NULL AND ph.tmdb_id = m.tmdb_id AND ph.media_type = m.media_type) OR ph.work_id = m.id)) {}",
                    dir
                )
            }
            "Random" => "RANDOM()".to_string(),
            _ => continue,
        };
        clauses.push(expr);
    }

    if clauses.is_empty() {
        let fallback_asc = orders.first().copied().unwrap_or(false);
        let dir = if fallback_asc { "ASC" } else { "DESC" };
        return (
            format!("{premiere_date} {dir} NULLS LAST, updated_at {dir}, id {dir}"),
            user_uses,
        );
    }

    let tie_dir = if first_is_asc.unwrap_or(false) {
        "ASC"
    } else {
        "DESC"
    };
    if sorts_by_rating && clauses.len() == 1 {
        clauses.push(format!("{premiere_date} DESC NULLS LAST"));
    }
    clauses.push(format!("id {}", tie_dir));
    (clauses.join(", "), user_uses)
}

async fn list_browse_nodes_emby(
    state: &AppState,
    server_id: &str,
    parent_node_id: i64,
    offset: i64,
    limit: i64,
    search_term: Option<&str>,
) -> Result<Value, (StatusCode, String)> {
    let cache_key = format!(
        "emby:{parent_node_id}:{offset}:{limit}:{}",
        search_term.unwrap_or("")
    );
    let server_id_owned = server_id.to_string();
    let search_owned = search_term.map(str::to_string);
    let db = state.db.clone();

    state
        .caches
        .browse_node_cache
        .try_get_with(cache_key, async move {
            let (total, rows): (i64, Vec<crate::scraper::browse_tree::BrowseNodeRow>) =
                if let Some(ref q) = search_owned {
                    let pattern = format!("%{q}%");
                    let total: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM browse_nodes WHERE parent_id = $1 AND name ILIKE $2",
                    )
                    .bind(parent_node_id)
                    .bind(&pattern)
                    .fetch_one(&db)
                    .await?;
                    let rows: Vec<crate::scraper::browse_tree::BrowseNodeRow> = sqlx::query_as(
                        "SELECT node_id, parent_id, node_kind, name, full_path, folder_id, work_id, child_dir_count, file_count
                         FROM browse_nodes
                         WHERE parent_id = $1 AND name ILIKE $2
                         ORDER BY node_kind ASC, name ASC
                         LIMIT $3 OFFSET $4",
                    )
                    .bind(parent_node_id)
                    .bind(&pattern)
                    .bind(limit)
                    .bind(offset)
                    .fetch_all(&db)
                    .await?;
                    (total, rows)
                } else {
                    let total: i64 =
                        sqlx::query_scalar("SELECT COUNT(*) FROM browse_nodes WHERE parent_id = $1")
                            .bind(parent_node_id)
                            .fetch_one(&db)
                            .await?;
                    let rows: Vec<crate::scraper::browse_tree::BrowseNodeRow> = sqlx::query_as(
                        "SELECT node_id, parent_id, node_kind, name, full_path, folder_id, work_id, child_dir_count, file_count
                         FROM browse_nodes
                         WHERE parent_id = $1
                         ORDER BY node_kind ASC, name ASC
                         LIMIT $2 OFFSET $3",
                    )
                    .bind(parent_node_id)
                    .bind(limit)
                    .bind(offset)
                    .fetch_all(&db)
                    .await?;
                    (total, rows)
                };

            let work_ids: Vec<i64> = rows
                .iter()
                .filter(|r| r.node_kind == 1)
                .filter_map(|r| r.work_id)
                .collect();
            let work_map: HashMap<i64, (String, String, Option<i32>)> = if work_ids.is_empty() {
                HashMap::new()
            } else {
                let wrows: Vec<(i64, String, String, Option<i32>)> = sqlx::query_as(
                    "SELECT id, media_type, title, year FROM media_works WHERE id = ANY($1)",
                )
                .bind(&work_ids)
                .fetch_all(&db)
                .await?;
                wrows
                    .into_iter()
                    .map(|(id, mt, title, year)| (id, (mt, title, year)))
                    .collect()
            };

            let mut items = Vec::with_capacity(rows.len());
            for node in rows {
                if node.node_kind == 0 {
                    items.push(json!({
                        "Id": format!("bdir_{}", node.node_id),
                        "Name": node.name,
                        "ServerId": server_id_owned,
                        "Type": "Folder",
                        "IsFolder": true,
                        "ChildCount": node.child_dir_count,
                        "Overview": format!("{} 个视频文件", node.file_count),
                        "UserData": {
                            "PlaybackPositionTicks": 0,
                            "PlayCount": 0,
                            "IsFavorite": false,
                            "Played": false
                        }
                    }));
                } else if let Some(wid) = node.work_id {
                    let (media_type, title, year) = work_map
                        .get(&wid)
                        .cloned()
                        .unwrap_or_else(|| ("movie".to_string(), node.name.clone(), None));
                    let is_tv = media_type == "tv" || node.file_count > 1;
                    let mut obj = json!({
                        "Id": format!("work_{wid}"),
                        "Name": title,
                        "ServerId": server_id_owned,
                        "Type": if is_tv { "Series" } else { "Movie" },
                        "IsFolder": is_tv,
                        "Overview": format!("物理目录：{}（{} 个文件）", node.full_path, node.file_count),
                        "UserData": {
                            "PlaybackPositionTicks": 0,
                            "PlayCount": 0,
                            "IsFavorite": false,
                            "Played": false
                        }
                    });
                    if !is_tv {
                        obj["MediaType"] = json!("Video");
                    }
                    if let Some(y) = year {
                        obj["ProductionYear"] = json!(y);
                    }
                    items.push(obj);
                }
            }

            Ok::<_, sqlx::Error>(json!({
                "Items": items,
                "TotalRecordCount": total,
                "StartIndex": offset
            }))
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{
        build_emby_order_clause, favorite_filter_has_no_supported_media_type,
        parse_explicit_work_ids, DynSql,
    };
    use std::collections::HashSet;

    #[test]
    fn favorite_filter_only_short_circuits_when_types_are_explicitly_unsupported() {
        let empty = HashSet::new();
        let episode = HashSet::from(["Episode"]);
        let movie = HashSet::from(["Movie"]);
        assert!(!favorite_filter_has_no_supported_media_type(true, &empty));
        assert!(favorite_filter_has_no_supported_media_type(true, &episode));
        assert!(!favorite_filter_has_no_supported_media_type(true, &movie));
        assert!(!favorite_filter_has_no_supported_media_type(
            false, &episode
        ));
    }

    #[test]
    fn main_media_list_uses_flat_top_n_query() {
        let source = include_str!("list.rs");
        let select = source.find("SELECT m.id, m.media_type").unwrap();
        let from = source[select..].find("FROM media_works m").unwrap() + select;
        let limit = source[from..]
            .find("sql.push_pagination(limit, offset)")
            .unwrap()
            + from;
        let query_shape = &source[select..limit];
        assert!(!query_shape.contains("FROM ("));
        assert!(query_shape.contains("ORDER BY"));
        assert!(source[limit..].contains("sql.push_pagination(limit, offset)"));
    }

    #[test]
    fn test_emby_sort_priority_with_multi_fields() {
        let (clause, uses) =
            build_emby_order_clause("PremiereDate,SortName", Some("Descending"), Some("$9"));
        assert_eq!(
            clause,
            "COALESCE(NULLIF(premiered_at, ''), CASE WHEN year IS NOT NULL THEN year::text || '-01-01' ELSE NULL END) DESC NULLS LAST, COALESCE(NULLIF(m.sort_title, ''), m.title) DESC, id DESC"
        );
        assert_eq!(uses, 0);

        let (clause, uses) =
            build_emby_order_clause("Popularity,SortName", Some("Descending"), None);
        assert_eq!(
            clause,
            "popularity DESC NULLS LAST, COALESCE(NULLIF(m.sort_title, ''), m.title) DESC, id DESC"
        );
        assert_eq!(uses, 0);

        let (clause, _) = build_emby_order_clause(
            "CommunityRating,DateCreated",
            Some("Descending,Ascending"),
            None,
        );
        assert_eq!(clause, "rating DESC, created_at ASC, id DESC");

        let (clause, _) = build_emby_order_clause("IsFolder,SortName", None, None);
        assert_eq!(
            clause,
            "COALESCE(NULLIF(m.sort_title, ''), m.title) ASC, id ASC"
        );

        let (clause, _) = build_emby_order_clause("DateLastContentAdded", Some("Descending"), None);
        assert_eq!(clause, "updated_at DESC, id DESC");

        let (clause, _) = build_emby_order_clause("Random", None, None);
        assert_eq!(clause, "RANDOM(), id DESC");

        let (clause, uses) = build_emby_order_clause("DatePlayed,PlayCount", None, Some("$7"));
        assert!(clause.contains("ph.user_id = $7"));
        assert_eq!(uses, 2);
    }

    #[test]
    fn date_played_and_play_count_share_one_user_bind() {
        let mut sql = DynSql::new("SELECT m.id FROM media_works m ORDER BY ");
        let user_param = sql.next_param();
        let (order, user_uses) =
            build_emby_order_clause("DatePlayed,PlayCount", None, Some(&user_param));
        sql.push(&order);
        if user_uses > 0 {
            sql.bind("user-a".to_string()).unwrap();
        }
        sql.push(" LIMIT ");
        sql.bind(20_i64).unwrap();
        assert_eq!(user_uses, 2);
        assert_eq!(sql.n, 2);
        assert_eq!(sql.sql.matches("ph.user_id = $1").count(), 2);
    }

    #[test]
    fn test_parse_explicit_work_ids_supports_typed_ids() {
        // 空 Ids= 不应匹配空集
        assert_eq!(parse_explicit_work_ids(Some("")), None);
        assert_eq!(parse_explicit_work_ids(Some("   ")), None);
        assert_eq!(parse_explicit_work_ids(None), None);

        // 各类型 ID 均归并为 work 主键
        assert_eq!(
            parse_explicit_work_ids(Some("work_10,media_20,30,season_40_2,ep_50_1_3")),
            Some(vec![10, 20, 30, 40, 50])
        );
        // 全部无法识别 -> 空集（Ids 显式指定但无有效条目）
        assert_eq!(
            parse_explicit_work_ids(Some("lib_movie,lib_vlib_9")),
            Some(vec![])
        );
    }
}
