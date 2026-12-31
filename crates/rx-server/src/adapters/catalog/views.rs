use super::{
    filters::{categories, category_allowed, virtual_filters},
    pagination, Repositories,
};
use crate::adapters::storage;
use rx_core::{models::User, Result};
use rx_emby_api::{CatalogPage, CatalogQuery};
use serde_json::{json, Value};
use sqlx::{types::Json, FromRow, QueryBuilder, Sqlite};

const VIRTUAL_PREFIX: &str = "lib_vlib_";
const ROOT: &str = "lib_folders";
const BASE_VIEWS: [(&str, &str, &str); 5] = [
    ("lib_movie", "电影", "movies"),
    ("lib_tv", "电视剧", "tvshows"),
    ("lib_anime", "动漫", "tvshows"),
    ("lib_doc", "纪录片", "movies"),
    ("lib_variety", "综艺", "tvshows"),
];

#[derive(FromRow)]
struct VirtualView {
    id: i64,
    name: String,
    icon_type: String,
    filter_rules: Json<Value>,
    cover_image: Option<String>,
}

impl Repositories {
    async fn virtual_views(&self, user: &User) -> Result<Vec<VirtualView>> {
        sqlx::query_as(
            "SELECT id, name, icon_type, filter_rules, cover_image FROM virtual_libraries v
             WHERE is_enabled AND EXISTS (SELECT 1 FROM json_each(v.audience) a WHERE a.value IN ('*', ?))
             ORDER BY sort_order, id",
        )
        .bind(&user.id).fetch_all(self.db.read_pool()).await.map_err(storage)
    }

    pub(super) async fn view_items(&self, user: &User) -> Result<Vec<Value>> {
        let hidden: Vec<String> =
            sqlx::query_scalar("SELECT view_id FROM user_hidden_views WHERE user_id = ?")
                .bind(&user.id)
                .fetch_all(self.db.read_pool())
                .await
                .map_err(storage)?;
        let mut views = BASE_VIEWS
            .into_iter()
            .filter(|(_, category, _)| category_allowed(user, category))
            .map(|(id, name, kind)| {
                self.view_item(id, name, kind, Some(&format!("covers/{id}.jpg")))
            })
            .collect::<Vec<_>>();
        for view in self.virtual_views(user).await? {
            let kind = if matches!(view.icon_type.as_str(), "movie" | "movies") {
                "movies"
            } else {
                "tvshows"
            };
            views.push(self.view_item(
                &format!("{VIRTUAL_PREFIX}{}", view.id),
                &view.name,
                kind,
                view.cover_image.as_deref(),
            ));
        }
        if self.has_browse_root(user).await? {
            views.push(self.view_item(ROOT, "网盘目录", "folders", None));
        }
        views.retain(|view| !hidden.iter().any(|id| view["Id"] == *id));
        Ok(views)
    }

    pub(super) async fn parent_filter(
        &self,
        sql: &mut QueryBuilder<'_, Sqlite>,
        user: &User,
        parent: Option<&str>,
    ) -> Result<()> {
        let Some(parent) = parent.filter(|parent| !matches!(*parent, "" | "0" | "root")) else {
            return Ok(());
        };
        if let Some((_, category, _)) = BASE_VIEWS.iter().find(|(id, _, _)| *id == parent) {
            sql.push(" AND w.category = ").push_bind(*category);
        } else if let Some(id) = prefixed_id(parent, VIRTUAL_PREFIX) {
            if let Some(view) = self
                .virtual_views(user)
                .await?
                .into_iter()
                .find(|view| view.id == id)
            {
                virtual_filters(sql, &view.filter_rules.0, 0);
            } else {
                sql.push(" AND 0");
            }
        } else {
            sql.push(" AND 0");
        }
        Ok(())
    }

    fn view_item(&self, id: &str, name: &str, kind: &str, cover: Option<&str>) -> Value {
        json!({"Id": id, "Name": name, "Type": "CollectionFolder", "CollectionType": kind,
               "ServerId": self.server_id, "IsFolder": true,
               "ImageTags": cover.map_or_else(|| json!({}), |path| json!({"Primary": path}))})
    }

    async fn has_browse_root(&self, user: &User) -> Result<bool> {
        let mut sql = browse_query(
            user,
            "SELECT EXISTS (SELECT 1 FROM browse_nodes b WHERE b.parent_id = 0",
        );
        sql.push(")");
        sql.build_query_scalar()
            .fetch_one(self.db.read_pool())
            .await
            .map_err(storage)
    }

    pub(super) async fn browse_page(
        &self,
        user: &User,
        parent: i64,
        query: &CatalogQuery,
    ) -> Result<CatalogPage> {
        let mut sql = browse_query(
            user,
            "SELECT folder_id FROM browse_nodes b WHERE b.node_id = ",
        );
        sql.push_bind(parent);
        let folder_id = sql
            .build_query_scalar::<Option<i64>>()
            .fetch_optional(self.db.read_pool())
            .await
            .map_err(storage)?;
        if let Some(Some(folder_id)) = folder_id {
            return self.file_page(folder_id, query).await;
        }
        let mut sql = browse_query(
            user,
            "SELECT name, node_id, file_count, COUNT(*) OVER ()
                                         FROM browse_nodes b WHERE b.parent_id = ",
        );
        sql.push_bind(parent);
        if let Some(term) = query.search_term.as_ref() {
            sql.push(" AND instr(lower(b.name), lower(")
                .push_bind(term.clone())
                .push(")) > 0");
        }
        sql.push(" ORDER BY b.node_kind, b.name, b.node_id");
        pagination(&mut sql, query);
        let rows: Vec<(String, i64, i64, i64)> = sql
            .build_query_as()
            .fetch_all(self.db.read_pool())
            .await
            .map_err(storage)?;
        let total = rows.first().map_or(0, |row| row.3 as u64);
        Ok(CatalogPage {
            total,
            items: rows
                .into_iter()
                .map(|(name, id, count, _)| self.browse_item(id, &name, count))
                .collect(),
        })
    }

    pub(super) async fn browse_detail(&self, user: &User, id: i64) -> Result<Option<Value>> {
        let mut sql = browse_query(
            user,
            "SELECT name, file_count FROM browse_nodes b WHERE b.node_id = ",
        );
        sql.push_bind(id);
        let row: Option<(String, i64)> = sql
            .build_query_as()
            .fetch_optional(self.db.read_pool())
            .await
            .map_err(storage)?;
        Ok(row.map(|(name, count)| self.browse_item(id, &name, count)))
    }

    fn browse_item(&self, id: i64, name: &str, count: i64) -> Value {
        json!({"Id": format!("bdir_{id}"), "Name": name, "Type": "Folder", "IsFolder": true,
               "ServerId": self.server_id, "ChildCount": count})
    }

    async fn file_page(&self, folder_id: i64, query: &CatalogQuery) -> Result<CatalogPage> {
        let mut sql = QueryBuilder::new(
            "SELECT id, file_name, COUNT(*) OVER () FROM sync_files WHERE folder_id = ",
        );
        sql.push_bind(folder_id);
        if let Some(term) = query.search_term.as_ref() {
            sql.push(" AND instr(lower(file_name), lower(")
                .push_bind(term.clone())
                .push(")) > 0");
        }
        sql.push(" ORDER BY sub_dir, file_name, id");
        pagination(&mut sql, query);
        let rows: Vec<(i64, String, i64)> = sql
            .build_query_as()
            .fetch_all(self.db.read_pool())
            .await
            .map_err(storage)?;
        let total = rows.first().map_or(0, |row| row.2 as u64);
        Ok(CatalogPage {
            total,
            items: rows
                .into_iter()
                .map(|(id, name, _)| self.file_item(id, &name))
                .collect(),
        })
    }

    pub(super) fn file_item(&self, id: i64, name: &str) -> Value {
        json!({"Id": format!("src_{id}"), "Name": name, "Type": "Video",
               "MediaType": "Video", "IsFolder": false, "ServerId": self.server_id})
    }
}

fn browse_query(user: &User, select: &'static str) -> QueryBuilder<'static, Sqlite> {
    let (statement, predicate) = select.split_once(" WHERE ").unwrap_or((select, "1"));
    let mut sql = QueryBuilder::new(statement);
    sql.push(" WHERE ");
    if !category_allowed(user, "*") {
        sql.push("EXISTS (WITH RECURSIVE descendants(id, folder_id) AS (
            SELECT b.node_id, b.folder_id UNION ALL
            SELECT n.node_id, n.folder_id FROM browse_nodes n JOIN descendants d ON n.parent_id = d.id
            ) SELECT 1 FROM descendants d JOIN sync_folders f ON f.id = d.folder_id WHERE NOT f.is_ignored");
        categories(&mut sql, user, "f.category");
        sql.push(") AND ");
    }
    sql.push(predicate);
    sql
}

pub(super) fn prefixed_id(raw: &str, prefix: &str) -> Option<i64> {
    raw.strip_prefix(prefix)?.parse().ok()
}

pub(super) fn browse_parent(raw: &str) -> Option<i64> {
    if raw == ROOT {
        Some(0)
    } else {
        prefixed_id(raw, "bdir_")
    }
}
