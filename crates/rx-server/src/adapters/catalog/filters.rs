use rx_core::models::User;
use rx_emby_api::CatalogQuery;
use serde_json::Value;
use sqlx::{types::Json, QueryBuilder, Sqlite};

pub(super) const ACTIVE: &str =
    "EXISTS (SELECT 1 FROM sync_folders f JOIN sync_files s ON s.folder_id = f.id
             WHERE f.work_id = w.id AND NOT f.is_ignored)";

pub(crate) fn work_id(raw: &str) -> Option<i64> {
    raw.strip_prefix("work_")
        .or_else(|| raw.strip_prefix("media_"))
        .unwrap_or(raw)
        .parse()
        .ok()
}

pub(super) fn values(input: Option<&str>) -> impl Iterator<Item = &str> {
    input
        .into_iter()
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(super) fn category_allowed(user: &User, category: &str) -> bool {
    user.is_admin
        || user
            .allowed_categories
            .iter()
            .any(|value| value == "*" || value == category)
}

pub(super) fn categories(sql: &mut QueryBuilder<'_, Sqlite>, user: &User, column: &str) {
    if !category_allowed(user, "*") {
        sql.push(" AND ")
            .push(column)
            .push(" IN (SELECT value FROM json_each(")
            .push_bind(Json(user.allowed_categories.clone()))
            .push("))");
    }
}

pub(super) fn scalar_filter<T>(sql: &mut QueryBuilder<'_, Sqlite>, column: &str, entries: Vec<T>)
where
    T: serde::Serialize + Send + 'static,
{
    if !entries.is_empty() {
        sql.push(" AND ")
            .push(column)
            .push(" IN (SELECT value FROM json_each(")
            .push_bind(Json(entries))
            .push("))");
    }
}

fn text_filter(sql: &mut QueryBuilder<'_, Sqlite>, column: &str, entries: Vec<&str>) {
    scalar_filter(
        sql,
        column,
        entries.into_iter().map(str::to_lowercase).collect(),
    );
}

fn array_filter(sql: &mut QueryBuilder<'_, Sqlite>, column: &str, entries: Vec<&str>) {
    if !entries.is_empty() {
        sql.push(" AND EXISTS (SELECT 1 FROM json_each(")
            .push(column)
            .push(") j WHERE lower(CAST(j.value AS TEXT)) IN (SELECT value FROM json_each(")
            .push_bind(Json(
                entries
                    .into_iter()
                    .map(str::to_lowercase)
                    .collect::<Vec<_>>(),
            ))
            .push(")))");
    }
}

pub(super) fn query_filters(sql: &mut QueryBuilder<'_, Sqlite>, query: &CatalogQuery) {
    identity_filters(sql, query);
    for (column, input) in [
        ("w.genres", &query.genres),
        ("w.genre_ids", &query.genre_ids),
        ("w.tags", &query.tags),
        ("w.company_ids", &query.studio_ids),
        ("w.person_ids", &query.person_ids),
        ("w.certification_ratings", &query.official_ratings),
    ] {
        array_filter(sql, column, values(input.as_deref()).collect());
    }
    for (path, field, input) in [
        ("$.production_companies", "$.name", &query.studios),
        ("$.credits.cast", "$.name", &query.persons),
    ] {
        let entries = values(input.as_deref())
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        if !entries.is_empty() {
            sql.push(
                " AND EXISTS (SELECT 1 FROM media_work_details d, json_each(d.tmdb_metadata, ",
            )
            .push_bind(path)
            .push(") j WHERE d.work_id = w.id AND lower(json_extract(j.value, ")
            .push_bind(field)
            .push(")) IN (SELECT value FROM json_each(")
            .push_bind(Json(entries))
            .push(")))");
        }
    }
    if query.artists.is_some() || query.artist_ids.is_some() {
        sql.push(" AND 0");
    }
}

fn identity_filters(sql: &mut QueryBuilder<'_, Sqlite>, query: &CatalogQuery) {
    if query.ids.is_some() {
        let ids = values(query.ids.as_deref())
            .filter_map(work_id)
            .collect::<Vec<_>>();
        sql.push(" AND w.id IN (SELECT value FROM json_each(")
            .push_bind(Json(ids))
            .push("))");
    }
    if let Some(series) = query.series_id.as_deref() {
        sql.push(" AND w.id = ").push_bind(work_id(series));
    }
    if let Some(term) = query
        .search_term
        .as_deref()
        .map(str::trim)
        .filter(|term| !term.is_empty())
    {
        title_filter(sql, term);
    }
    text_filter(
        sql,
        "CAST(w.year AS TEXT)",
        values(query.years.as_deref()).collect(),
    );
    let included = values(query.include_item_types.as_deref()).collect::<Vec<_>>();
    let excluded = values(query.exclude_item_types.as_deref()).collect::<Vec<_>>();
    for (kind, media_type) in [("Movie", "movie"), ("Series", "tv")] {
        if (!included.is_empty()
            && !included
                .iter()
                .any(|value| value.eq_ignore_ascii_case(kind)))
            || excluded
                .iter()
                .any(|value| value.eq_ignore_ascii_case(kind))
        {
            sql.push(" AND w.media_type <> ").push_bind(media_type);
        }
    }
    if query.media_types.is_some()
        && !values(query.media_types.as_deref()).any(|kind| kind.eq_ignore_ascii_case("Video"))
    {
        sql.push(" AND 0");
    }
}

pub(super) fn title_filter(sql: &mut QueryBuilder<'_, Sqlite>, term: &str) {
    let term = term.to_owned();
    sql.push(" AND (instr(lower(w.title), lower(")
        .push_bind(term.clone())
        .push(")) > 0 OR instr(lower(w.original_title), lower(")
        .push_bind(term.clone())
        .push(
            ")) > 0 OR EXISTS (SELECT 1 FROM sync_folders f WHERE f.work_id = w.id
           AND NOT f.is_ignored AND instr(lower(f.raw_folder_name), lower(",
        )
        .push_bind(term.clone())
        .push(")) > 0) OR w.tmdb_id = ")
        .push_bind(term.parse::<i32>().ok())
        .push(")");
}

pub(super) fn user_filters(sql: &mut QueryBuilder<'_, Sqlite>, query: &CatalogQuery) {
    if let Some(favorite) = query.is_favorite {
        sql.push(" AND favorite = ").push_bind(favorite);
    }
    for filter in values(query.filters.as_deref()) {
        let clause = match filter.to_ascii_lowercase().as_str() {
            "isfavorite" | "isfavoriteorlikes" => "favorite",
            "isnotfavorite" => "NOT favorite",
            "isplayed" => "played",
            "isunplayed" => "NOT played",
            "isresumable" => "position > 0 AND NOT played AND NOT hidden",
            "isfolder" => "media_type = 'tv'",
            "isnotfolder" => "media_type <> 'tv'",
            _ => continue,
        };
        sql.push(" AND (").push(clause).push(")");
    }
}

pub(super) fn virtual_filters(sql: &mut QueryBuilder<'_, Sqlite>, rule: &Value, depth: u8) {
    let Some(fields) = rule.as_object() else {
        sql.push(" AND 0");
        return;
    };
    for (key, value) in fields {
        if scalar_rule(sql, key, value) || array_rule(sql, key, value) {
            continue;
        }
        match key.as_str() {
            "sort_by" | "sort_order" => {}
            "all" | "any" if depth < 8 => nested_rules(sql, key, value, depth),
            "has_collection" if value.is_boolean() => {
                sql.push(" AND (w.collection_id IS NOT NULL) = ")
                    .push_bind(value.as_bool());
            }
            "updated_within_days" | "digital_within_days" if value.is_u64() => {
                let column = if key == "updated_within_days" {
                    "w.updated_at"
                } else {
                    "w.latest_digital_release"
                };
                sql.push(" AND date(")
                    .push(column)
                    .push(") >= date('now', ")
                    .push_bind(format!("-{} days", value))
                    .push(")");
            }
            _ => {
                sql.push(" AND 0");
            }
        }
    }
}

fn scalar_rule(sql: &mut QueryBuilder<'_, Sqlite>, key: &str, value: &Value) -> bool {
    let clause = match key {
        "media_type" => "w.media_type = ",
        "year_min" => "w.year >= ",
        "year_max" => "w.year <= ",
        "min_rating" => "w.rating >= ",
        "min_votes" => "w.vote_count >= ",
        "min_popularity" => "w.popularity >= ",
        "episodes_min" => "w.number_of_episodes >= ",
        "episodes_max" => "w.number_of_episodes <= ",
        "seasons_min" => "w.number_of_seasons >= ",
        "seasons_max" => "w.number_of_seasons <= ",
        "runtime_min" => "CAST(json_extract(w.runtimes, '$[0]') AS INTEGER) >= ",
        "runtime_max" => "CAST(json_extract(w.runtimes, '$[0]') AS INTEGER) <= ",
        _ => return false,
    };
    sql.push(" AND ")
        .push(clause)
        .push("json_extract(")
        .push_bind(Json(value.clone()))
        .push(", '$')");
    true
}

fn array_rule(sql: &mut QueryBuilder<'_, Sqlite>, key: &str, value: &Value) -> bool {
    let entries = value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    match key {
        "genres" => array_filter(sql, "w.genres", entries),
        "countries" => array_filter(sql, "w.countries", entries),
        "networks" => array_filter(sql, "w.networks", entries),
        "tags" => array_filter(sql, "w.tags", entries),
        "languages" => text_filter(sql, "lower(w.original_language)", entries),
        "statuses" => text_filter(sql, "lower(w.tmdb_status)", entries),
        "categories" => text_filter(sql, "lower(w.category)", entries),
        "tv_types" => text_filter(sql, "lower(w.tv_type)", entries),
        _ => return false,
    }
    true
}

fn nested_rules(sql: &mut QueryBuilder<'_, Sqlite>, key: &str, value: &Value, depth: u8) {
    let Some(children) = value.as_array() else {
        sql.push(" AND 0");
        return;
    };
    if key == "all" {
        for child in children {
            virtual_filters(sql, child, depth + 1);
        }
    } else {
        sql.push(" AND (0");
        for child in children {
            sql.push(" OR (1");
            virtual_filters(sql, child, depth + 1);
            sql.push(")");
        }
        sql.push(")");
    }
}
