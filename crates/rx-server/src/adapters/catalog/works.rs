use super::{filters::*, pagination, Repositories};
use crate::adapters::storage;
use rx_core::{models::User, Result};
use rx_emby_api::{CatalogPage, CatalogQuery, CatalogRead, MetadataKind};
use serde_json::{json, Value};
use sqlx::{types::Json, QueryBuilder, Sqlite};

impl Repositories {
    pub(super) async fn work_page(
        &self,
        user: &User,
        read: CatalogRead<'_>,
        query: &CatalogQuery,
    ) -> Result<CatalogPage> {
        if !needs_user_state_before_page(query) {
            return self.work_page_fast(user, read, query).await;
        }
        let mut sql = self.filtered_works(user, read, query).await?;
        sql.push(" SELECT COUNT(*) FROM filtered WHERE 1");
        user_filters(&mut sql, query);
        let total: i64 = sql
            .build_query_scalar()
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;
        let mut sql = self.filtered_works(user, read, query).await?;
        sql.push(" SELECT ")
            .push(WORK_JSON)
            .push(" FROM filtered WHERE 1");
        user_filters(&mut sql, query);
        order_works(&mut sql, read, query);
        pagination(&mut sql, query);
        let items = sql
            .build_query_scalar::<Json<Value>>()
            .fetch_all(self.db.read_pool())
            .await
            .map_err(storage)?;
        Ok(CatalogPage {
            items: items.into_iter().map(|item| item.0).collect(),
            total: total as u64,
        })
    }

    /// 无个人状态筛选/排序时，先按索引分页取当前页作品，再只为该页行计算播放进度与收藏状态。
    async fn work_page_fast(
        &self,
        user: &User,
        read: CatalogRead<'_>,
        query: &CatalogQuery,
    ) -> Result<CatalogPage> {
        let mut count_sql = QueryBuilder::new("SELECT COUNT(*) FROM media_works w WHERE ");
        self.push_work_predicates(&mut count_sql, user, read, query)
            .await?;
        let total: i64 = count_sql
            .build_query_scalar()
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)?;

        let mut sql = QueryBuilder::new("WITH page_works AS (SELECT w.* FROM media_works w WHERE ");
        self.push_work_predicates(&mut sql, user, read, query)
            .await?;
        order_works(&mut sql, read, query);
        pagination(&mut sql, query);
        sql.push("), filtered AS (SELECT w.*, ");
        project_user_fields(&mut sql, user);
        sql.push(", ")
            .push_bind(self.server_id.clone())
            .push(" AS server_id FROM page_works w) SELECT ")
            .push(WORK_JSON)
            .push(" FROM filtered");
        let items = sql
            .build_query_scalar::<Json<Value>>()
            .fetch_all(self.db.read_pool())
            .await
            .map_err(storage)?;
        Ok(CatalogPage {
            items: items.into_iter().map(|item| item.0).collect(),
            total: total as u64,
        })
    }

    async fn push_work_predicates(
        &self,
        sql: &mut QueryBuilder<'static, Sqlite>,
        user: &User,
        read: CatalogRead<'_>,
        query: &CatalogQuery,
    ) -> Result<()> {
        sql.push(ACTIVE);
        categories(sql, user, "w.category");
        query_filters(sql, query);
        self.parent_filter(sql, user, query.parent_id.as_deref())
            .await?;
        match read {
            CatalogRead::Latest {
                excluded_categories,
            } => {
                sql.push(" AND w.category NOT IN (SELECT value FROM json_each(")
                    .push_bind(Json(excluded_categories.to_vec()))
                    .push("))");
            }
            CatalogRead::Similar { item_id } => {
                let id = work_id(item_id);
                sql.push(" AND w.id <> ")
                    .push_bind(id)
                    .push(
                        " AND EXISTS (SELECT 1 FROM media_works other, json_each(other.genres) g
                           WHERE other.id = ",
                    )
                    .push_bind(id)
                    .push(" AND g.value IN (SELECT value FROM json_each(w.genres)))");
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) async fn filtered_works(
        &self,
        user: &User,
        read: CatalogRead<'_>,
        query: &CatalogQuery,
    ) -> Result<QueryBuilder<'static, Sqlite>> {
        let mut sql = QueryBuilder::new("WITH filtered AS (SELECT w.*, ");
        project_user_fields(&mut sql, user);
        sql.push(", ")
            .push_bind(self.server_id.clone())
            .push(" AS server_id FROM media_works w WHERE ");
        self.push_work_predicates(&mut sql, user, read, query)
            .await?;
        sql.push(")");
        Ok(sql)
    }

    pub(super) async fn metadata_page(
        &self,
        user: &User,
        kind: MetadataKind,
        query: &CatalogQuery,
    ) -> Result<CatalogPage> {
        let expression = metadata_source(kind);
        let mut sql = self.filtered_works(user, CatalogRead::Items, query).await?;
        sql.push(", names AS (SELECT DISTINCT ").push(expression)
            .push(") SELECT name, COUNT(*) OVER () FROM names WHERE name IS NOT NULL ORDER BY name COLLATE NOCASE");
        pagination(&mut sql, query);
        let rows: Vec<(String, i64)> = sql
            .build_query_as()
            .fetch_all(self.db.read_pool())
            .await
            .map_err(storage)?;
        let total = rows.first().map_or(0, |row| row.1 as u64);
        Ok(CatalogPage {
            total,
            items: rows
                .into_iter()
                .map(|(name, _)| self.metadata_item(kind, &name))
                .collect(),
        })
    }

    pub(super) fn metadata_item(&self, kind: MetadataKind, name: &str) -> Value {
        let label = match kind {
            MetadataKind::Genre => "Genre",
            MetadataKind::Studio => "Studio",
            MetadataKind::Person => "Person",
            MetadataKind::Artist => "MusicArtist",
            MetadataKind::Tag => "Tag",
            MetadataKind::Year => "Year",
            MetadataKind::OfficialRating => "OfficialRating",
        };
        json!({"Id": name, "Name": name, "Type": label, "ServerId": self.server_id})
    }
}

pub(super) fn metadata_source(kind: MetadataKind) -> &'static str {
    match kind {
        MetadataKind::Genre => "CAST(j.value AS TEXT) AS name FROM filtered, json_each(genres) j",
        MetadataKind::Tag => "CAST(j.value AS TEXT) AS name FROM filtered, json_each(tags) j",
        MetadataKind::Year => "CAST(year AS TEXT) AS name FROM filtered",
        MetadataKind::OfficialRating => "CAST(j.value AS TEXT) AS name FROM filtered, json_each(certification_ratings) j",
        MetadataKind::Studio => "json_extract(j.value, '$.name') AS name FROM filtered w JOIN media_work_details d ON d.work_id = w.id, json_each(d.tmdb_metadata, '$.production_companies') j",
        MetadataKind::Person => "json_extract(j.value, '$.name') AS name FROM filtered w JOIN media_work_details d ON d.work_id = w.id, json_each(d.tmdb_metadata, '$.credits.cast') j",
        MetadataKind::Artist => "NULL AS name FROM filtered WHERE 0",
    }
}

fn project_user_fields(sql: &mut QueryBuilder<'_, Sqlite>, user: &User) {
    sql.push("EXISTS (SELECT 1 FROM user_favorites u WHERE u.user_id = ").push_bind(user.id.clone())
        .push(" AND (u.work_id = w.id OR (u.tmdb_id = w.tmdb_id AND u.media_type = w.media_type))) AS favorite");
    for (expression, alias) in [
        ("COALESCE(MAX(h.is_played), 0)", "played"),
        ("COALESCE(MAX(h.position_ticks), 0)", "position"),
        ("COALESCE(MAX(h.play_count), 0)", "play_count"),
        ("COALESCE(MAX(h.hidden_from_resume), 0)", "hidden"),
        ("MAX(h.last_played_at)", "last_played"),
    ] {
        sql.push(", (SELECT ")
            .push(expression)
            .push(" FROM play_histories h WHERE h.user_id = ")
            .push_bind(user.id.clone())
            .push(
                " AND (h.work_id = w.id OR (h.tmdb_id = w.tmdb_id AND h.media_type = w.media_type))
              AND (w.media_type = 'tv' OR (h.season_number = 0 AND h.episode_number = 1))) AS ",
            )
            .push(alias);
    }
}

fn needs_user_state_before_page(query: &CatalogQuery) -> bool {
    if query.is_favorite.is_some() {
        return true;
    }
    if values(query.filters.as_deref()).any(|filter| {
        matches!(
            filter.to_ascii_lowercase().as_str(),
            "isfavorite" | "isfavoriteorlikes" | "isnotfavorite" | "isplayed" | "isunplayed" | "isresumable"
        )
    }) {
        return true;
    }
    values(query.sort_by.as_deref())
        .any(|sort| matches!(sort.to_ascii_lowercase().as_str(), "dateplayed" | "playcount"))
}

fn order_works(sql: &mut QueryBuilder<'_, Sqlite>, read: CatalogRead<'_>, query: &CatalogQuery) {
    let default = match read {
        CatalogRead::Latest { .. } => "DateLastContentAdded",
        CatalogRead::Suggestions | CatalogRead::Similar { .. } => "CommunityRating",
        _ => "SortName",
    };
    let descending = query
        .sort_order
        .as_deref()
        .map_or(default != "SortName", |order| {
            order.eq_ignore_ascii_case("Descending")
        });
    sql.push(" ORDER BY ");
    for sort in values(query.sort_by.as_deref().or(Some(default))) {
        let column = match sort.to_ascii_lowercase().as_str() {
            "datecreated" => "created_at",
            "datelastcontentadded" => "updated_at",
            "dateplayed" => "last_played",
            "premieredate" => "premiered_at",
            "productionyear" => "year",
            "communityrating" | "officialrating" => "rating",
            "popularity" => "popularity",
            "playcount" => "play_count",
            "random" => "random()",
            _ => "COALESCE(sort_title, title) COLLATE NOCASE",
        };
        sql.push(column)
            .push(if descending { " DESC, " } else { " ASC, " });
    }
    sql.push("id");
}

const WORK_JSON: &str =
    "json_object('Id', 'work_' || id, 'Name', title, 'OriginalTitle', original_title,
       'SortName', COALESCE(sort_title, title), 'ServerId', server_id, 'MediaType', 'Video',
       'Type', CASE media_type WHEN 'tv' THEN 'Series' ELSE 'Movie' END,
       'IsFolder', json(CASE media_type WHEN 'tv' THEN 'true' ELSE 'false' END),
       'ProductionYear', year, 'CommunityRating', rating, 'PremiereDate', premiered_at,
       'DateCreated', created_at, 'Genres', json(genres), 'Tags', json(tags),
       'ProviderIds', CASE WHEN tmdb_id IS NOT NULL THEN json_object('Tmdb', CAST(tmdb_id AS TEXT)) ELSE json('{}') END,
       'ImageTags', CASE WHEN poster_path IS NULL THEN json('{}') ELSE json_object('Primary', poster_path) END,
       'BackdropImageTags', CASE WHEN backdrop_path IS NULL THEN json('[]') ELSE json_array(backdrop_path) END,
       'UserData', json_object('IsFavorite', json(CASE favorite WHEN 1 THEN 'true' ELSE 'false' END),
         'Played', json(CASE played WHEN 1 THEN 'true' ELSE 'false' END),
         'PlayCount', play_count, 'PlaybackPositionTicks', position, 'LastPlayedDate', last_played))";
