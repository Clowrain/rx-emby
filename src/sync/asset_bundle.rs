use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use std::collections::{BTreeMap, HashMap, HashSet};

const ASSET_FORMAT_VERSION: u32 = 2;

fn legacy_format_version() -> u32 {
    1
}

/// 包含用户密码哈希；资产包应与数据库备份同等保管。
#[derive(Serialize, Deserialize)]
pub struct AssetBundle {
    #[serde(default = "legacy_format_version")]
    pub format_version: u32,
    pub media_works: Vec<Value>,
    pub work_seasons: Vec<Value>,
    pub work_episodes: Vec<Value>,
    pub users: Vec<Value>,
    pub virtual_libraries: Vec<Value>,
    #[serde(default)]
    pub user_hidden_views: Option<Vec<Value>>,
    pub play_histories: Vec<Value>,
    pub user_favorites: Vec<Value>,
    pub collections: Vec<Value>,
    pub collection_items: Vec<Value>,
    pub recognition_cache: Vec<Value>,
    #[serde(default)]
    pub playlists: Vec<Value>,
    #[serde(default)]
    pub playlist_items: Vec<Value>,
    #[serde(default)]
    pub user_display_preferences: Vec<Value>,
    pub path_snapshots: Vec<PathSnapshot>,
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
pub struct PathSnapshot {
    pub path_hash: i64,
    #[serde(default)]
    pub dir_key: i64,
    #[serde(default)]
    pub sub_dir: String,
    #[serde(default)]
    pub flags: i16,
    #[serde(default)]
    pub version_flags: i32,
    pub work_id: i64,
    pub tmdb_id: Option<i32>,
    pub media_type: String,
    pub metadata_source: String,
    pub external_id: Option<String>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize)]
pub struct AssetImportPreview {
    pub incoming: BTreeMap<&'static str, usize>,
    pub works_to_create: usize,
    pub works_to_update: usize,
}

#[derive(Serialize)]
pub struct AssetImportReport {
    pub imported: BTreeMap<&'static str, u64>,
    pub skipped_stale_collection_items: usize,
    pub sync_tables_reset: bool,
}

impl AssetBundle {
    fn tables(&self) -> [(&'static str, &[Value]); 14] {
        [
            ("media_works", &self.media_works),
            ("work_seasons", &self.work_seasons),
            ("work_episodes", &self.work_episodes),
            ("users", &self.users),
            ("virtual_libraries", &self.virtual_libraries),
            ("user_hidden_views", self.user_hidden_views.as_deref().unwrap_or_default()),
            ("play_histories", &self.play_histories),
            ("user_favorites", &self.user_favorites),
            ("collections", &self.collections),
            ("collection_items", &self.collection_items),
            ("playlists", &self.playlists),
            ("playlist_items", &self.playlist_items),
            ("user_display_preferences", &self.user_display_preferences),
            ("recognition_cache", &self.recognition_cache),
        ]
    }
}

pub async fn export_asset_bundle(db: &PgPool) -> Result<AssetBundle> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;

    async fn rows(conn: &mut PgConnection, table: &str) -> Result<Vec<Value>> {
        let sql = if matches!(table, "play_histories" | "user_favorites") {
            format!(
                "SELECT to_jsonb(t) || jsonb_build_object('metadata_source', w.metadata_source,
                    'external_id', w.external_id, 'work_tmdb_id', w.tmdb_id,
                    'work_media_type', w.media_type)
                FROM {table} t LEFT JOIN media_works w ON w.id = t.work_id ORDER BY t.id"
            )
        } else if table == "media_works" {
            "SELECT to_jsonb(w) || jsonb_build_object(
                 'overview', d.overview, 'tmdb_metadata', d.tmdb_metadata)
             FROM media_works w LEFT JOIN media_work_details d ON d.work_id = w.id ORDER BY w.id"
                .to_owned()
        } else {
            format!("SELECT to_jsonb(t) FROM {table} t ORDER BY t.id")
        };
        Ok(sqlx::query_scalar(&sql).fetch_all(conn).await?)
    }

    let bundle = AssetBundle {
        format_version: ASSET_FORMAT_VERSION,
        media_works: rows(&mut tx, "media_works").await?,
        work_seasons: rows(&mut tx, "work_seasons").await?,
        work_episodes: rows(&mut tx, "work_episodes").await?,
        users: rows(&mut tx, "users").await?,
        virtual_libraries: rows(&mut tx, "virtual_libraries").await?,
        user_hidden_views: Some(sqlx::query_scalar(
            "SELECT to_jsonb(h) FROM user_hidden_views h ORDER BY user_id, view_id",
        )
        .fetch_all(&mut *tx)
        .await?),
        play_histories: rows(&mut tx, "play_histories").await?,
        user_favorites: rows(&mut tx, "user_favorites").await?,
        collections: rows(&mut tx, "collections").await?,
        collection_items: rows(&mut tx, "collection_items").await?,
        playlists: rows(&mut tx, "playlists").await?,
        playlist_items: rows(&mut tx, "playlist_items").await?,
        user_display_preferences: rows(&mut tx, "user_display_preferences").await?,
        recognition_cache: rows(&mut tx, "recognition_cache").await?,
        path_snapshots: sqlx::query_as(
            "SELECT sf.path_hash, f.dir_key, sf.sub_dir, sf.flags, sf.version_flags,
                    w.id AS work_id, w.tmdb_id, w.media_type,
                    w.metadata_source, w.external_id, sf.updated_at
             FROM sync_files sf
             JOIN sync_folders f ON f.id = sf.folder_id
             JOIN media_works w ON w.id = f.work_id
             WHERE f.scrape_state IN ('verified', 'local_verified') OR f.is_locked
             ORDER BY sf.path_hash",
        )
        .fetch_all(&mut *tx)
        .await?,
    };
    tx.commit().await?;
    Ok(bundle)
}

pub async fn preview_import_asset_bundle(
    db: &PgPool,
    bundle: &AssetBundle,
) -> Result<AssetImportPreview> {
    ensure!((1..=ASSET_FORMAT_VERSION).contains(&bundle.format_version), "不支持的资产包版本 {}", bundle.format_version);
    let mut conn = db.acquire().await?;
    let matches = match_ids(&mut conn, "media_works", &bundle.media_works, WORK_MATCH).await?;
    let mut incoming: BTreeMap<_, _> = bundle
        .tables()
        .map(|(table, rows)| (table, rows.len()))
        .into();
    incoming.insert("path_snapshots", bundle.path_snapshots.len());
    Ok(AssetImportPreview {
        incoming,
        works_to_create: bundle.media_works.len() - matches.len(),
        works_to_update: matches.len(),
    })
}

const WORK_MATCH: &str = "
    (s.tmdb_id IS NOT NULL AND t.tmdb_id = s.tmdb_id AND t.media_type = s.media_type)
    OR (s.external_id IS NOT NULL AND t.external_id = s.external_id
        AND t.metadata_source = s.metadata_source)
    OR (s.tmdb_id IS NULL AND s.external_id IS NULL AND t.tmdb_id IS NULL
        AND t.external_id IS NULL AND t.media_type = s.media_type
        AND t.created_at = s.created_at AND t.title = s.title)";

// SQL identifiers and predicates below are module constants; bundle values are bound as JSON.
async fn match_ids(
    conn: &mut PgConnection,
    table: &str,
    rows: &[Value],
    predicate: &str,
) -> Result<HashMap<i64, i64>> {
    let sql = format!(
        "SELECT s.id::bigint, t.id::bigint FROM jsonb_populate_recordset(NULL::{table}, $1) s
         JOIN {table} t ON {predicate}"
    );
    let mut mapping = HashMap::new();
    for chunk in rows.chunks(500) {
        let matches: Vec<(i64, i64)> = sqlx::query_as(&sql)
            .bind(sqlx::types::Json(chunk))
            .fetch_all(&mut *conn)
            .await?;
        for (source, target) in matches {
            ensure!(
                mapping.insert(source, target).is_none(),
                "{table} 中源记录 {source} 匹配到多条目标记录"
            );
        }
    }
    Ok(mapping)
}

async fn upsert(
    conn: &mut PgConnection,
    table: &str,
    rows: &[Value],
    columns: &str,
    conflict: &str,
    mutable_columns: &str,
) -> Result<u64> {
    let action = if mutable_columns.is_empty() {
        "DO NOTHING".to_string()
    } else {
        let assignments = mutable_columns
            .split(',')
            .map(|column| format!("{column}=EXCLUDED.{column}"))
            .collect::<Vec<_>>()
            .join(",");
        format!("DO UPDATE SET {assignments}")
    };
    let sql = format!(
        "INSERT INTO {table} ({columns}) SELECT {columns}
         FROM jsonb_populate_recordset(NULL::{table}, $1) WHERE TRUE
         ON CONFLICT {conflict} {action}"
    );
    let mut count = 0;
    for chunk in rows.chunks(500) {
        count += sqlx::query(&sql)
            .bind(sqlx::types::Json(chunk))
            .execute(&mut *conn)
            .await
            .with_context(|| format!("导入 {table} 失败"))?
            .rows_affected();
    }
    Ok(count)
}

fn id(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .ok_or_else(|| anyhow!("资产记录缺少有效的 {key}"))
}

fn target_id(mapping: &HashMap<i64, i64>, source: i64, key: &str) -> Result<i64> {
    mapping
        .get(&source)
        .copied()
        .ok_or_else(|| anyhow!("资产记录引用的 {key}={source} 不在资产包内"))
}

async fn assign_ids(
    conn: &mut PgConnection,
    table: &str,
    rows: &mut [Value],
    mut mapping: HashMap<i64, i64>,
) -> Result<HashMap<i64, i64>> {
    let mut seen = HashSet::new();
    let mut used: HashSet<i64> = mapping.values().copied().collect();
    ensure!(
        used.len() == mapping.len(),
        "{table} 的多条资产记录指向同一目标"
    );
    let sources = rows
        .iter()
        .map(|row| id(row, "id"))
        .collect::<Result<Vec<_>>>()?;
    for source in &sources {
        ensure!(seen.insert(*source), "{table} 的资产 ID {source} 重复");
    }

    let missing = sources
        .iter()
        .filter(|source| !mapping.contains_key(*source))
        .count();
    if missing > 0 {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT nextval(pg_get_serial_sequence($1, 'id')::regclass) FROM generate_series(1, $2::bigint)",
        )
        .bind(table)
        .bind(i64::try_from(missing)?)
        .fetch_all(conn)
        .await?;
        let mut ids = ids.into_iter();
        for source in &sources {
            if let std::collections::hash_map::Entry::Vacant(entry) = mapping.entry(*source) {
                let target = ids.next().context("目标 ID 分配不足")?;
                ensure!(used.insert(target), "{table} 序列生成了已占用的 ID");
                entry.insert(target);
            }
        }
    }
    for (row, source) in rows.iter_mut().zip(sources) {
        row["id"] = json!(target_id(&mapping, source, "id")?);
    }
    Ok(mapping)
}

fn remap_work(row: &mut Value, works: &HashMap<i64, i64>) -> Result<()> {
    if !row["work_id"].is_null() {
        row["work_id"] = json!(target_id(works, id(row, "work_id")?, "work_id")?);
    }
    Ok(())
}

fn remap_collection_item(raw: &str, works: &HashMap<i64, i64>) -> Result<Option<String>> {
    let (prefix, rest) = ["work_", "media_", "season_", "ep_"]
        .into_iter()
        .find_map(|prefix| raw.strip_prefix(prefix).map(|rest| (prefix, rest)))
        .unwrap_or(("", raw));
    let (work, suffix) = match prefix {
        "season_" => rest.rsplit_once('_').map(|(w, s)| (w, format!("_{s}"))),
        "ep_" => rest
            .rsplit_once('_')
            .and_then(|(head, e)| head.rsplit_once('_').map(|(w, s)| (w, format!("_{s}_{e}")))),
        _ => Some((rest, String::new())),
    }
    .with_context(|| format!("无效的合集条目 ID：{raw}"))?;
    let source = work
        .strip_prefix("work_")
        .or_else(|| work.strip_prefix("media_"))
        .unwrap_or(work)
        .parse::<i64>()?;
    Ok(works
        .get(&source)
        .map(|target| format!("{prefix}{target}{suffix}")))
}

// 作品已删除的本地播放记录没有可供 UPSERT 推断的唯一键，按整行去重。
async fn import_unlinked(
    conn: &mut PgConnection,
    table: &str,
    columns: &str,
    rows: &[Value],
) -> Result<u64> {
    let same = columns
        .split(',')
        .map(|column| format!("t.{column} IS NOT DISTINCT FROM s.{column}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let sql = format!(
        "INSERT INTO {table} ({columns})
         SELECT DISTINCT {columns} FROM jsonb_populate_recordset(NULL::{table}, $1) s
         WHERE NOT EXISTS (
             SELECT 1 FROM {table} t WHERE t.tmdb_id IS NULL AND t.work_id IS NULL AND {same}
         )"
    );
    let mut count = 0;
    for chunk in rows.chunks(500) {
        count += sqlx::query(&sql)
            .bind(sqlx::types::Json(chunk))
            .execute(&mut *conn)
            .await
            .with_context(|| format!("导入 {table} 的历史孤立记录失败"))?
            .rows_affected();
    }
    Ok(count)
}

const RECOGNITION_FIELDS: &str =
    "year,work_id,tmdb_id,metadata_source,external_id,season_override,episode_offset,updated_at";

async fn import_recognition(conn: &mut PgConnection, rows: &[Value]) -> Result<u64> {
    upsert(
        conn,
        "recognition_cache",
        rows,
        &format!("cache_kind,lookup_key,media_type,{RECOGNITION_FIELDS}"),
        "(cache_kind,lookup_key,media_type)",
        RECOGNITION_FIELDS,
    )
    .await
}

pub async fn apply_import_asset_bundle(
    db: &PgPool,
    bundle: &AssetBundle,
    reset_sync_tables: bool,
) -> Result<AssetImportReport> {
    ensure!((1..=ASSET_FORMAT_VERSION).contains(&bundle.format_version), "不支持的资产包版本 {}", bundle.format_version);
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(728314)")
        .execute(&mut *tx)
        .await?;
    if reset_sync_tables {
        sqlx::query("LOCK TABLE sync_files, sync_folders, sync_dirs IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await?;
    }
    // 这几张表的映射键并非全部有唯一约束，匹配与写入须在同一写锁下完成。
    sqlx::query(
        "LOCK TABLE media_works, virtual_libraries, collections, playlists, playlist_items IN SHARE ROW EXCLUSIVE MODE",
    )
    .execute(&mut *tx)
    .await?;
    let mut imported = BTreeMap::new();

    let mut works = bundle.media_works.clone();
    let work_matches = match_ids(&mut tx, "media_works", &works, WORK_MATCH).await?;
    let work_ids = assign_ids(&mut tx, "media_works", &mut works, work_matches).await?;
    let work_fields = concat!(
        "media_type,tmdb_id,metadata_source,external_id,title,original_title,sort_title,year,premiered_at,",
        "rating,poster_path,backdrop_path,countries,networks,genres,tags,category,",
        "metadata_version,metadata_fetched_at,metadata_refresh_requested,",
        "metadata_retry_count,metadata_retry_at,is_locked,created_at,updated_at"
    );
    imported.insert(
        "media_works",
        upsert(
            &mut tx,
            "media_works",
            &works,
            &format!("id,{work_fields}"),
            "(id)",
            work_fields,
        )
        .await?,
    );

    let details: Vec<_> = works
        .iter()
        .filter(|row| !row["overview"].is_null() || !row["tmdb_metadata"].is_null())
        .map(|row| {
            json!({
                "work_id": row["id"],
                "overview": row["overview"],
                "tmdb_metadata": if row["tmdb_metadata"].is_null() {
                    json!({})
                } else {
                    row["tmdb_metadata"].clone()
                },
            })
        })
        .collect();
    imported.insert(
        "media_work_details",
        upsert(
            &mut tx,
            "media_work_details",
            &details,
            "work_id,overview,tmdb_metadata",
            "(work_id)",
            "overview,tmdb_metadata",
        )
        .await?,
    );

    for (table, rows, key, fields) in [
        (
            "work_seasons",
            &bundle.work_seasons,
            "work_id,season_number",
            "name,overview,poster_path,air_date,episode_count,scrape_attempts",
        ),
        (
            "work_episodes",
            &bundle.work_episodes,
            "work_id,season_number,episode_number",
            "title,overview,still_path,air_date,runtime,meta_incomplete,updated_at",
        ),
    ] {
        let mut rows = rows.clone();
        for row in &mut rows {
            remap_work(row, &work_ids)?;
        }
        imported.insert(
            table,
            upsert(
                &mut tx,
                table,
                &rows,
                &format!("{key},{fields}"),
                &format!("({key})"),
                fields,
            )
            .await?,
        );
    }

    for row in &bundle.users {
        ensure!(row.is_object(), "无效的用户记录");
        ensure!(
            row["can_download"].is_null() || row["can_download"].is_boolean(),
            "用户 can_download 必须是布尔值"
        );
        ensure!(
            row["emby_config"].is_null() || row["emby_config"].is_object(),
            "用户 emby_config 必须是 JSON 对象"
        );
    }

    // 旧包缺失的字段只在新建时取默认值。同名账号沿用目标 ID，其他 ID 冲突整包回滚。
    let result = sqlx::query(
        r#"
        WITH incoming AS (
            SELECT * FROM jsonb_populate_recordset(NULL::users, $1)
        )
        INSERT INTO users (id, username, password_hash, is_admin, allowed_categories,
                           created_at, can_download, emby_config)
        SELECT id, username, password_hash, is_admin, allowed_categories, created_at,
               COALESCE(can_download, TRUE), COALESCE(emby_config, '{}'::jsonb)
        FROM incoming
        ON CONFLICT (username) DO UPDATE SET
            password_hash = EXCLUDED.password_hash,
            is_admin = EXCLUDED.is_admin,
            allowed_categories = EXCLUDED.allowed_categories,
            created_at = EXCLUDED.created_at,
            (can_download, emby_config) = (
                SELECT COALESCE(i.can_download, users.can_download),
                       COALESCE(i.emby_config, users.emby_config)
                FROM incoming i WHERE i.username = EXCLUDED.username
            )
        "#,
    )
    .bind(sqlx::types::Json(&bundle.users))
    .execute(&mut *tx)
    .await?;
    imported.insert("users", result.rows_affected());
    let users: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
        "SELECT e->>'id', u.id FROM jsonb_array_elements($1) e
         JOIN users u ON u.username = e->>'username'",
    )
    .bind(sqlx::types::Json(&bundle.users))
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    let remap_user = |row: &mut Value| -> Result<()> {
        if !row["user_id"].is_null() {
            let source = row["user_id"].as_str().context("无效的用户 ID")?;
            let target = users
                .get(source)
                .with_context(|| format!("资产包缺少用户 {source}"))?;
            row["user_id"] = json!(target);
        }
        Ok(())
    };

    let mut preferences = bundle.user_display_preferences.clone();
    for row in &mut preferences {
        remap_user(row)?;
    }
    imported.insert(
        "user_display_preferences",
        upsert(
            &mut tx,
            "user_display_preferences",
            &preferences,
            "user_id,client,display_prefs_id,prefs_json,updated_at",
            "(user_id,client,display_prefs_id)",
            "prefs_json,updated_at",
        )
        .await?,
    );

    let mut playlists = bundle.playlists.clone();
    for row in &mut playlists {
        remap_user(row)?;
    }
    let playlist_matches = match_ids(
        &mut tx,
        "playlists",
        &playlists,
        "t.user_id = s.user_id AND t.created_at = s.created_at AND t.name = s.name",
    )
    .await?;
    let playlist_ids = assign_ids(&mut tx, "playlists", &mut playlists, playlist_matches).await?;
    imported.insert(
        "playlists",
        upsert(
            &mut tx,
            "playlists",
            &playlists,
            "id,user_id,name,media_type,created_at",
            "(id)",
            "user_id,name,media_type,created_at",
        )
        .await?,
    );

    let mut playlist_items = Vec::with_capacity(bundle.playlist_items.len());
    for source in &bundle.playlist_items {
        // 播放列表把作品 ID 编码在 item_id 中，季/集后缀不变。
        let item_id = source["item_id"]
            .as_str()
            .context("无效的播放列表条目 ID")?;
        if let Some(item_id) = remap_collection_item(item_id, &work_ids)? {
            let mut row = source.clone();
            row["playlist_id"] = json!(target_id(
                &playlist_ids,
                id(&row, "playlist_id")?,
                "playlist_id",
            )?);
            row["item_id"] = json!(item_id);
            playlist_items.push(row);
        }
    }
    let playlist_item_matches = match_ids(
        &mut tx,
        "playlist_items",
        &playlist_items,
        "t.playlist_id = s.playlist_id AND t.item_id = s.item_id AND t.sort_order = s.sort_order",
    )
    .await?;
    assign_ids(
        &mut tx,
        "playlist_items",
        &mut playlist_items,
        playlist_item_matches,
    )
    .await?;
    imported.insert(
        "playlist_items",
        upsert(
            &mut tx,
            "playlist_items",
            &playlist_items,
            "id,playlist_id,item_id,sort_order",
            "(id)",
            "playlist_id,item_id,sort_order",
        )
        .await?,
    );

    let mut libraries = bundle.virtual_libraries.clone();
    let library_matches =
        match_ids(&mut tx, "virtual_libraries", &libraries, "t.name = s.name").await?;
    let library_ids = assign_ids(
        &mut tx,
        "virtual_libraries",
        &mut libraries,
        library_matches,
    )
    .await?;
    let base_views = ["lib_movie", "lib_tv", "lib_anime", "lib_doc", "lib_variety"];
    let mut imported_view_ids: Vec<String> = base_views.iter().map(|id| (*id).to_owned()).collect();
    let mut release_hides = Vec::new();
    for row in &mut libraries {
        let view_id = format!("lib_vlib_{}", id(row, "id")?);
        let audience = match row.get("audience") {
            None => vec!["*".to_owned()],
            Some(value) => serde_json::from_value::<Vec<String>>(value.clone())
                .context("无效的智能视图 audience")?,
        };
        let mapped = if audience.iter().any(|member| member == "*") {
            vec!["*".to_owned()]
        } else {
            release_hides.push(view_id.clone());
            let mut seen = HashSet::new();
            audience.iter().filter_map(|source| users.get(source))
                .filter(|target| seen.insert((*target).clone())).cloned().collect()
        };
        row["audience"] = json!(mapped);
        imported_view_ids.push(view_id);
    }
    let target_library_ids: Vec<i64> = library_ids.values().copied().collect();
    sqlx::query(
        "DELETE FROM user_hidden_views WHERE view_id = ANY($1)
         OR view_id IN (
             SELECT 'lib_vlib_' || id FROM virtual_libraries
             WHERE id = ANY($2::bigint[]) AND NOT ('*' = ANY(audience))
         )",
    )
    .bind(&release_hides)
    .bind(&target_library_ids)
    .execute(&mut *tx)
    .await?;
    let view_fields =
        "name,icon_type,sort_order,filter_rules,is_enabled,cover_image,cover_revision,audience";
    imported.insert(
        "virtual_libraries",
        upsert(
            &mut tx,
            "virtual_libraries",
            &libraries,
            &format!("id,{view_fields}"),
            "(id)",
            view_fields,
        )
        .await?,
    );

    if let Some(hidden_views) = &bundle.user_hidden_views {
        let mut hidden_views = hidden_views.clone();
        for row in &mut hidden_views {
            remap_user(row)?;
            let view_id = row["view_id"].as_str().context("无效的隐藏视图 ID")?;
            if let Some(source) = view_id.strip_prefix("lib_vlib_") {
                let target = target_id(&library_ids, source.parse()?, "view_id")?;
                row["view_id"] = json!(format!("lib_vlib_{target}"));
            } else {
                ensure!(base_views.contains(&view_id), "未知的隐藏视图 {view_id}");
            }
        }
        let target_users: Vec<&str> = users.values().map(String::as_str).collect();
        sqlx::query("DELETE FROM user_hidden_views WHERE user_id = ANY($1) AND view_id = ANY($2)")
            .bind(&target_users)
            .bind(&imported_view_ids)
            .execute(&mut *tx)
            .await?;
        imported.insert(
            "user_hidden_views",
            upsert(
                &mut tx,
                "user_hidden_views",
                &hidden_views,
                "user_id,view_id",
                "(user_id,view_id)",
                "",
            )
            .await?,
        );
    } else {
        let target_users: Vec<&str> = users.values().map(String::as_str).collect();
        let legacy_view_ids: HashMap<String, String> = library_ids
            .iter()
            .map(|(source, target)| (format!("lib_vlib_{source}"), format!("lib_vlib_{target}")))
            .collect();
        let result = sqlx::query(
            "INSERT INTO user_hidden_views (user_id, view_id)
             SELECT u.id, v.view_id
             FROM users u
             CROSS JOIN (
                 SELECT view_id, name, FALSE AS smart
                 FROM (VALUES ('lib_movie', '电影'), ('lib_tv', '电视剧'), ('lib_anime', '动漫'),
                              ('lib_doc', '纪录片'), ('lib_variety', '综艺')) AS base(view_id, name)
                 UNION ALL
                 SELECT 'lib_vlib_' || id, name, TRUE FROM virtual_libraries
             ) v
             WHERE u.id = ANY($1)
               AND NOT u.is_admin
               AND NOT ('*' = ANY(u.allowed_categories))
               AND NOT (v.name = ANY(u.allowed_categories)
                        OR (v.smart AND 'vlib_*' = ANY(u.allowed_categories))
                        OR EXISTS (
                            SELECT 1 FROM unnest(u.allowed_categories) AS c(category)
                            WHERE v.view_id = COALESCE($2::jsonb ->> c.category, c.category)
                        ))
             ON CONFLICT DO NOTHING",
        )
        .bind(&target_users)
        .bind(sqlx::types::Json(&legacy_view_ids))
        .execute(&mut *tx)
        .await?;
        imported.insert("user_hidden_views", result.rows_affected());
    }

    for (table, rows, suffix, fields) in [
        (
            "play_histories",
            &bundle.play_histories,
            ",season_number,episode_number",
            "position_ticks,duration_ticks,is_played,last_played_at,play_count,hidden_from_resume",
        ),
        ("user_favorites", &bundle.user_favorites, "", "created_at"),
    ] {
        let mut tmdb = Vec::new();
        let mut local = Vec::new();
        let mut unlinked = Vec::new();
        for source in rows {
            let mut row = source.clone();
            remap_work(&mut row, &work_ids)?;
            remap_user(&mut row)?;
            if !row["tmdb_id"].is_null() {
                tmdb.push(row);
            } else if !row["work_id"].is_null() {
                local.push(row);
            } else {
                unlinked.push(row);
            }
        }
        let columns = format!("user_id,work_id,tmdb_id,media_type{suffix},{fields}");
        let count = upsert(
            &mut tx,
            table,
            &tmdb,
            &columns,
            &format!("(user_id,tmdb_id,media_type{suffix}) WHERE tmdb_id IS NOT NULL"),
            &format!("work_id,{fields}"),
        )
        .await?
            + upsert(
                &mut tx,
                table,
                &local,
                &columns,
                &format!("(user_id,work_id{suffix}) WHERE tmdb_id IS NULL AND work_id IS NOT NULL"),
                &format!("media_type,{fields}"),
            )
            .await?
            + import_unlinked(&mut tx, table, &columns, &unlinked).await?;
        imported.insert(table, count);
    }

    let mut collections = bundle.collections.clone();
    for row in &mut collections {
        remap_user(row)?;
        if let Some(parent) = row["parent_id"]
            .as_str()
            .and_then(|p| p.strip_prefix("lib_vlib_"))
        {
            row["parent_id"] = json!(library_ids
                .get(&parent.parse::<i64>()?)
                .map(|target| format!("lib_vlib_{target}")));
        }
    }
    let collection_matches = match_ids(
        &mut tx, "collections", &collections,
        "t.user_id IS NOT DISTINCT FROM s.user_id AND t.created_at = s.created_at AND t.name = s.name",
    ).await?;
    let collection_ids =
        assign_ids(&mut tx, "collections", &mut collections, collection_matches).await?;
    let collection_fields = "user_id,name,created_at,parent_id,is_locked";
    imported.insert(
        "collections",
        upsert(
            &mut tx,
            "collections",
            &collections,
            &format!("id,{collection_fields}"),
            "(id)",
            collection_fields,
        )
        .await?,
    );
    let mut items = Vec::with_capacity(bundle.collection_items.len());
    for source in &bundle.collection_items {
        let item_id = source["item_id"].as_str().context("无效的合集条目 ID")?;
        if let Some(item_id) = remap_collection_item(item_id, &work_ids)? {
            let mut row = source.clone();
            row["collection_id"] = json!(target_id(
                &collection_ids,
                id(&row, "collection_id")?,
                "collection_id"
            )?);
            row["item_id"] = json!(item_id);
            items.push(row);
        }
    }
    imported.insert(
        "collection_items",
        upsert(
            &mut tx,
            "collection_items",
            &items,
            "collection_id,item_id",
            "(collection_id,item_id)",
            "",
        )
        .await?,
    );

    let mut recognition = bundle.recognition_cache.clone();
    for row in &mut recognition {
        remap_work(row, &work_ids)?;
    }
    imported.insert(
        "recognition_cache",
        import_recognition(&mut tx, &recognition).await?,
    );

    let snapshots = bundle
        .path_snapshots
        .iter()
        .map(|row| {
            Ok(json!({
                "cache_kind": "path_snapshot",
                "lookup_key": row.path_hash.to_string(),
                "media_type": row.media_type,
                "work_id": target_id(&work_ids, row.work_id, "work_id")?,
                "tmdb_id": row.tmdb_id,
                "metadata_source": row.metadata_source,
                "external_id": row.external_id,
                "updated_at": row.updated_at,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    imported.insert(
        "path_snapshots",
        import_recognition(&mut tx, &snapshots).await?,
    );
    if reset_sync_tables {
        sqlx::query(
            "DELETE FROM system_configs WHERE config_key IN ('sync.last_etag', 'sync.last_file_hash')",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query("TRUNCATE sync_files, sync_folders, sync_dirs")
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("SELECT repair_all_counts_and_snapshot()")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(AssetImportReport {
        imported,
        skipped_stale_collection_items: bundle.collection_items.len() - items.len(),
        sync_tables_reset: reset_sync_tables,
    })
}
