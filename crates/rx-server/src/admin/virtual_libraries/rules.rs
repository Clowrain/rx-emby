use super::super::{bad_request, decode_rows, internal, missing_record, AdminResult, AdminState};
use axum::{
    extract::{Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{types::Json as DbJson, QueryBuilder, Sqlite, SqliteConnection};

pub(super) fn validate(rule: &Value, depth: u8) -> AdminResult<()> {
    let fields = rule
        .as_object()
        .ok_or_else(|| bad_request("筛选规则必须为 JSON 对象"))?;
    if depth > 2 {
        return Err(bad_request("条件分组最多 3 层"));
    }
    for key in ["all", "any"] {
        if let Some(children) = fields.get(key) {
            let children = children
                .as_array()
                .filter(|children| children.len() <= 8)
                .ok_or_else(|| bad_request("每层最多 8 个条件组"))?;
            for child in children {
                validate(child, depth + 1)?;
            }
        }
    }
    Ok(())
}

pub(super) fn clean(rule: &Value) -> Value {
    let Some(fields) = rule.as_object() else {
        return rule.clone();
    };
    Value::Object(
        fields
            .iter()
            .filter_map(|(name, value)| {
                if value.is_null()
                    || value.as_str() == Some("")
                    || value.as_array().is_some_and(Vec::is_empty)
                {
                    return None;
                }
                let value = if matches!(name.as_str(), "all" | "any") {
                    value.as_array().map_or_else(
                        || value.clone(),
                        |children| Value::Array(children.iter().map(clean).collect()),
                    )
                } else {
                    value.clone()
                };
                Some((name.clone(), value))
            })
            .collect(),
    )
}

pub(in super::super) async fn filter_media(
    state: &AdminState,
    id: i64,
    sql: &mut QueryBuilder<'_, Sqlite>,
) -> AdminResult<()> {
    let rules: DbJson<Value> =
        sqlx::query_scalar("SELECT filter_rules FROM virtual_libraries WHERE id = ?")
            .bind(id)
            .fetch_optional(state.repos.db.read_pool())
            .await
            .map_err(internal)?
            .ok_or_else(|| missing_record("智能视图不存在"))?;
    validate(&rules.0, 0)?;
    push_rule(sql, &clean(&rules.0));
    Ok(())
}

pub(super) async fn count(conn: &mut SqliteConnection, rule: &Value) -> AdminResult<i64> {
    validate(rule, 0)?;
    let mut sql = QueryBuilder::new(
        "SELECT count(*) FROM media_works w WHERE EXISTS (SELECT 1 FROM sync_folders f
         JOIN sync_files s ON s.folder_id = f.id WHERE f.work_id = w.id AND NOT f.is_ignored)",
    );
    push_rule(&mut sql, &clean(rule));
    sql.build_query_scalar()
        .fetch_one(conn)
        .await
        .map_err(internal)
}

pub(super) async fn preview(
    State(state): State<AdminState>,
    Json(rule): Json<Value>,
) -> AdminResult<Json<Value>> {
    let mut conn = state
        .repos
        .db
        .read_pool()
        .acquire()
        .await
        .map_err(internal)?;
    Ok(Json(
        json!({"matched_count": count(&mut conn, &rule).await?}),
    ))
}

fn push_rule(sql: &mut QueryBuilder<'_, Sqlite>, rule: &Value) {
    let Some(fields) = rule.as_object() else {
        return;
    };
    for (key, value) in fields {
        if scalar(sql, key, value) || array(sql, rule, key, value) {
            continue;
        }
        match key.as_str() {
            "has_collection" => {
                sql.push(" AND (w.collection_id IS NOT NULL) = ")
                    .push_bind(value.as_bool());
            }
            "all" => {
                for child in value.as_array().into_iter().flatten() {
                    push_rule(sql, child);
                }
            }
            "any" => {
                sql.push(" AND (0");
                for child in value.as_array().into_iter().flatten() {
                    sql.push(" OR (1");
                    push_rule(sql, child);
                    sql.push(")");
                }
                sql.push(")");
            }
            "keyword" => push_keyword(sql, value, rule["search_overview"] == true),
            "version_tags" => {
                sql.push(" AND EXISTS (SELECT 1 FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id
                 WHERE f.work_id = w.id AND NOT f.is_ignored AND NOT EXISTS (SELECT 1 FROM json_each(")
                    .push_bind(DbJson(value.clone())).push(") j WHERE instr(lower(s.version_tag), lower(j.value)) = 0))");
            }
            "local_complete" => push_completion(sql, value),
            _ => {
                push_date(sql, key, value);
            }
        }
    }
}

fn scalar(sql: &mut QueryBuilder<'_, Sqlite>, key: &str, value: &Value) -> bool {
    let comparison = match key {
        "media_type" => "w.media_type = ",
        "year_min" => "w.year >= ",
        "year_max" => "w.year <= ",
        "min_rating" => "w.rating >= ",
        "max_rating" => "w.rating <= ",
        "min_votes" => "w.vote_count >= ",
        "min_popularity" => "w.popularity >= ",
        "episodes_min" => "w.number_of_episodes >= ",
        "episodes_max" => "w.number_of_episodes <= ",
        "seasons_min" => "w.number_of_seasons >= ",
        "seasons_max" => "w.number_of_seasons <= ",
        "runtime_min" => "CAST(json_extract(w.runtimes, '$[0]') AS INTEGER) >= ",
        "runtime_max" => "CAST(json_extract(w.runtimes, '$[0]') AS INTEGER) <= ",
        "premiered_after" => "date(w.premiered_at) >= ",
        "premiered_before" => "date(w.premiered_at) <= ",
        _ => return false,
    };
    sql.push(" AND ")
        .push(comparison)
        .push("json_extract(")
        .push_bind(DbJson(value.clone()))
        .push(", '$')");
    true
}

fn array(sql: &mut QueryBuilder<'_, Sqlite>, rule: &Value, key: &str, value: &Value) -> bool {
    let (column, multiple, all) = match key.trim_start_matches("exclude_") {
        "genres" => ("w.genres", true, rule["genres_all"] == true),
        "genre_ids" => ("w.genre_ids", true, rule["genres_all"] == true),
        "countries" => ("w.countries", true, false),
        "networks" => ("w.networks", true, false),
        "tags" => ("w.tags", true, false),
        "languages" => ("w.original_language", false, false),
        "statuses" => ("w.tmdb_status", false, false),
        "categories" => ("w.category", false, false),
        "tv_types" => ("w.tv_type", false, false),
        "network_ids" => ("w.network_ids", true, false),
        "company_ids" => ("w.company_ids", true, false),
        "collection_ids" => ("w.collection_id", false, false),
        "spoken_languages" => ("w.spoken_languages", true, false),
        "keyword_ids" => (
            "w.keyword_ids",
            true,
            rule["keywords_all"] == true && key == "keyword_ids",
        ),
        "director_ids" => ("w.director_ids", true, false),
        "person_ids" => ("w.person_ids", true, false),
        "watch_provider_ids" => ("w.watch_provider_ids", true, false),
        "certifications" => ("w.certification_ratings", true, false),
        _ => return false,
    };
    let exclude = key.starts_with("exclude_");
    if !multiple {
        sql.push(if exclude {
            " AND NOT EXISTS "
        } else {
            " AND EXISTS "
        })
        .push("(SELECT 1 FROM json_each(")
        .push_bind(DbJson(value.clone()))
        .push(") wanted WHERE lower(wanted.value) = lower(")
        .push(column)
        .push("))");
    } else {
        sql.push(if all || exclude {
            " AND NOT EXISTS "
        } else {
            " AND EXISTS "
        })
        .push("(SELECT 1 FROM json_each(")
        .push_bind(DbJson(value.clone()))
        .push(") wanted WHERE ")
        .push(if all { "NOT " } else { "" })
        .push("EXISTS (SELECT 1 FROM json_each(")
        .push(column)
        .push(") actual WHERE lower(actual.value) = lower(wanted.value)))");
    }
    true
}

fn push_keyword(sql: &mut QueryBuilder<'_, Sqlite>, value: &Value, overview: bool) {
    let text = value.as_str().unwrap_or_default().to_owned();
    sql.push(" AND (instr(lower(w.title), lower(").push_bind(text.clone())
        .push(")) > 0 OR instr(lower(w.original_title), lower(").push_bind(text.clone())
        .push(")) > 0 OR EXISTS (SELECT 1 FROM sync_folders f WHERE f.work_id = w.id AND NOT f.is_ignored
         AND instr(lower(f.root_dir), lower(").push_bind(text.clone()).push(")) > 0)");
    if overview {
        sql.push(
            " OR EXISTS (SELECT 1 FROM media_work_details d WHERE d.work_id = w.id
         AND instr(lower(d.overview), lower(",
        )
        .push_bind(text)
        .push(")) > 0)");
    }
    sql.push(")");
}

fn push_completion(sql: &mut QueryBuilder<'_, Sqlite>, value: &Value) {
    sql.push(" AND w.media_type = 'tv' AND EXISTS (SELECT 1 FROM work_episodes e WHERE e.work_id = w.id AND e.season_number > 0)
         AND NOT EXISTS (SELECT 1 FROM work_episodes e WHERE e.work_id = w.id AND e.season_number > 0");
    if value == "all" {
        sql.push(" AND w.tmdb_status IN ('Ended', 'Canceled')");
    } else {
        sql.push(" AND date(e.air_date) <= date('now')");
    }
    sql.push(
        " AND NOT EXISTS (SELECT 1 FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id
         WHERE f.work_id = w.id AND NOT f.is_ignored AND s.season_number = e.season_number
         AND s.episode_number = e.episode_number))",
    );
    if value == "all" {
        sql.push(" AND w.tmdb_status IN ('Ended', 'Canceled')");
    }
}

fn push_date(sql: &mut QueryBuilder<'_, Sqlite>, key: &str, value: &Value) {
    let column = match key {
        "added_within_days" => "w.created_at",
        "updated_within_days" => "w.updated_at",
        "premiered_within_days" => "w.premiered_at",
        "digital_within_days" => "w.latest_digital_release",
        "aired_within_days" => "w.last_air_date",
        "airing_within_days" => "w.next_air_date",
        _ => return,
    };
    if let Some(days) = value.as_u64() {
        let future = key == "airing_within_days";
        let (start, end) = if future {
            ("0 days".into(), format!("+{days} days"))
        } else {
            (format!("-{days} days"), "0 days".into())
        };
        sql.push(" AND date(")
            .push(column)
            .push(") BETWEEN date('now', ")
            .push_bind(start)
            .push(") AND date('now', ")
            .push_bind(end)
            .push(")");
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Facet {
    Networks,
    Companies,
    Collections,
    Keywords,
    Directors,
    Cast,
    WatchProviders,
}

impl Facet {
    fn metadata(self) -> (&'static str, &'static str) {
        match self {
            Self::Networks => ("networks", "$.networks"),
            Self::Companies => ("companies", "$.production_companies"),
            Self::Collections => ("collections", "$.collection"),
            Self::Keywords => ("keywords", "$.keyword_items"),
            Self::Directors => ("directors", "$.directors"),
            Self::Cast => ("cast", "$.cast"),
            Self::WatchProviders => ("watch_providers", "$.watch_providers"),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct FacetQuery {
    kind: Facet,
    q: Option<String>,
    ids: Option<String>,
    limit: Option<i64>,
}

pub(super) async fn search_facets(
    State(state): State<AdminState>,
    Query(q): Query<FacetQuery>,
) -> AdminResult<Json<Value>> {
    let ids = q
        .ids
        .as_deref()
        .filter(|ids| !ids.is_empty())
        .map(|ids| {
            ids.split(',')
                .map(|id| id.trim().parse::<i64>())
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()
        .map_err(|_| bad_request("分面 ID 必须为整数"))?;
    Ok(Json(
        json!({"items": facet_items(&state, q.kind, q.q.as_deref(), ids, q.limit.unwrap_or(30).clamp(1, 200)).await?}),
    ))
}

async fn facet_items(
    state: &AdminState,
    kind: Facet,
    search: Option<&str>,
    ids: Option<Vec<i64>>,
    limit: i64,
) -> AdminResult<Vec<Value>> {
    let (_, path) = kind.metadata();
    let rows = sqlx::query_scalar(
        "WITH entries AS (
          SELECT json_extract(j.value, '$.id') AS id, coalesce(json_extract(j.value, '$.name'),
              json_extract(j.value, '$.provider_name')) AS name
          FROM media_work_details d, json_each(CASE WHEN json_type(d.tmdb_metadata, ?1) = 'object'
            THEN json_array(json_extract(d.tmdb_metadata, ?1)) ELSE json_extract(d.tmdb_metadata, ?1) END) j
          WHERE j.type = 'object'
        ) SELECT json_object('id', id, 'name', max(name), 'count', count(*)) FROM entries
          WHERE id IS NOT NULL AND name IS NOT NULL AND (?2 IS NULL OR instr(lower(name), lower(?2)) > 0)
          AND (?3 IS NULL OR id IN (SELECT value FROM json_each(?3))) GROUP BY id ORDER BY count(*) DESC, max(name) LIMIT ?4",
    ).bind(path).bind(search).bind(ids.map(DbJson)).bind(limit).fetch_all(state.repos.db.read_pool())
        .await.map_err(internal)?;
    decode_rows(rows)
}

pub(super) async fn options(State(state): State<AdminState>) -> AdminResult<Json<Value>> {
    let mut options = json!({});
    for kind in [
        Facet::Networks,
        Facet::Companies,
        Facet::Collections,
        Facet::Keywords,
        Facet::Directors,
        Facet::Cast,
        Facet::WatchProviders,
    ] {
        options[kind.metadata().0] = json!(facet_items(&state, kind, None, None, 100).await?);
    }
    let metadata = sqlx::query_scalar::<_, DbJson<Value>>(
        "SELECT json_object('total', count(*), 'enriched', count(*) FILTER (WHERE metadata_version >= 2),
         'queued', count(*) FILTER (WHERE metadata_refresh_requested), 'failed', count(*) FILTER (WHERE metadata_retry_count >= 3),
         'keywords', count(*) FILTER (WHERE json_array_length(keyword_ids) > 0),
         'watch_providers', count(*) FILTER (WHERE json_array_length(watch_provider_ids) > 0),
         'certifications', count(*) FILTER (WHERE json_array_length(certification_ratings) > 0),
         'release_stages', count(*) FILTER (WHERE latest_digital_release IS NOT NULL))
         FROM media_works WHERE active_folder_count > 0",
    ).fetch_one(state.repos.db.read_pool()).await.map_err(internal)?;
    options["metadata"] = metadata.0;
    Ok(Json(options))
}
