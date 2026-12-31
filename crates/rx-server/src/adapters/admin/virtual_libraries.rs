use async_trait::async_trait;
use bytes::Bytes;
use rx_admin_api::ports::virtual_libraries::{
    AdminVirtualLibrariesPort, BaseCover, FacetQuery, ImportQuery, Reorder, View,
};
mod bundle;
mod rules;

use super::{
    bad_request, begin_write, decode_rows, internal, missing_record, ok, unavailable, AdminAdapter,
    AdminResult,
};

use serde_json::{json, Value};
use sqlx::{types::Json as DbJson, SqliteConnection};

pub(super) use rules::filter_media;

#[async_trait]
impl AdminVirtualLibrariesPort for AdminAdapter {
    async fn list(&self) -> AdminResult<Value> {
        let mut conn = self
            .repos
            .db
            .read_pool()
            .acquire()
            .await
            .map_err(internal)?;
        let mut views = read_views(&mut conn).await?;
        for view in &mut views {
            let cover = view["cover_image"]
                .as_str()
                .map(cover_key)
                .map(str::to_owned);
            let default = if view["icon_type"] == "movies" {
                "vlib_default_movies"
            } else {
                "vlib_default_tv"
            };
            view["resolved_cover"] = json!(cover.as_deref().unwrap_or(default));
            view["cover_image"] = json!(cover);
            view["matched_count"] = json!(rules::count(&mut conn, &view["filter_rules"]).await?);
        }
        Ok(json!({"libraries": views}))
    }

    async fn save(&self, body: View) -> AdminResult<Value> {
        validate_view(&body)?;
        let mut tx = begin_write(self).await?;
        let id = write_view(&mut tx, &body).await?;
        tx.commit().await.map_err(internal)?;
        self.emby
            .images
            .invalidate_item(&format!("lib_vlib_{id}"))
            .await;
        self.emby
            .session_hub
            .broadcast(None, "LibraryChanged", json!({}));
        Ok(json!({"status": "ok", "id": id, "message": "智能视图已保存"}))
    }

    async fn remove(&self, id: i64) -> AdminResult<Value> {
        let mut tx = begin_write(self).await?;
        delete_views(&mut tx, vec![id]).await?;
        tx.commit().await.map_err(internal)?;
        self.emby
            .images
            .invalidate_item(&format!("lib_vlib_{id}"))
            .await;
        self.emby
            .session_hub
            .broadcast(None, "LibraryChanged", json!({}));
        Ok(ok())
    }

    async fn options(&self) -> AdminResult<Value> {
        rules::options(self).await
    }

    async fn search_facets(&self, q: FacetQuery) -> AdminResult<Value> {
        rules::search_facets(self, q).await
    }

    async fn preview_rules(&self, rule: Value) -> AdminResult<Value> {
        rules::preview(self, rule).await
    }

    async fn reorder(&self, body: Reorder) -> AdminResult<Value> {
        let mut tx = begin_write(self).await?;
        let existing: Vec<i64> =
            sqlx::query_scalar("SELECT id FROM virtual_libraries ORDER BY sort_order, id")
                .fetch_all(&mut *tx)
                .await
                .map_err(internal)?;
        let mut order = body.ids;
        let supplied: std::collections::HashSet<_> = order.iter().copied().collect();
        if supplied.len() != order.len() || order.iter().any(|id| !existing.contains(id)) {
            return Err(bad_request("排序列表包含无效或重复的视图 ID"));
        }
        order.extend(existing.into_iter().filter(|id| !supplied.contains(id)));
        sqlx::query(
        "UPDATE virtual_libraries SET sort_order = (SELECT key FROM json_each(?) WHERE value = virtual_libraries.id)",
    ).bind(DbJson(order)).execute(&mut *tx).await.map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(ok())
    }

    async fn export(&self) -> AdminResult<Vec<u8>> {
        bundle::export(self).await
    }

    async fn preview_import(&self, bytes: Bytes) -> AdminResult<Value> {
        bundle::preview(self, bytes).await
    }

    async fn apply_import(&self, query: ImportQuery, bytes: Bytes) -> AdminResult<Value> {
        bundle::apply(self, query, bytes).await
    }

    async fn base_covers(&self) -> AdminResult<Value> {
        let rows: std::collections::BTreeMap<String, String> = sqlx::query_as(
        "SELECT substr(config_key, 16), config_value FROM system_configs WHERE config_key LIKE 'base_lib_cover:%'",
    ).fetch_all(self.repos.db.read_pool()).await.map_err(internal)?.into_iter().collect();
        let libraries = BASE_VIEWS.map(|(id, name)| {
            json!({
                "id":id, "name":name, "cover_image": rows.get(id).map(|value| cover_key(value))
            })
        });
        Ok(json!({"libraries": libraries}))
    }

    async fn save_base_cover(&self, body: BaseCover) -> AdminResult<Value> {
        if !BASE_VIEWS.iter().any(|(id, _)| *id == body.id) {
            return Err(bad_request("基础媒体库 ID 无效"));
        }
        let cover = normalize_cover(body.cover_image.as_deref())?;
        let key = format!("base_lib_cover:{}", body.id);
        let pool = self.repos.db.write_pool();
        if let Some(cover) = cover {
            sqlx::query(
                "INSERT INTO system_configs (config_key, config_value) VALUES (?, ?)
             ON CONFLICT(config_key) DO UPDATE SET config_value = excluded.config_value",
            )
            .bind(key)
            .bind(cover)
            .execute(pool)
            .await
            .map_err(internal)?;
        } else {
            sqlx::query("DELETE FROM system_configs WHERE config_key = ?")
                .bind(key)
                .execute(pool)
                .await
                .map_err(internal)?;
        }
        self.emby.images.invalidate_item(&body.id).await;
        Ok(json!({"status": "ok", "message": "基础库封面已保存"}))
    }
}

const BASE_VIEWS: [(&str, &str); 5] = [
    ("lib_movie", "电影"),
    ("lib_tv", "电视剧"),
    ("lib_anime", "动漫"),
    ("lib_doc", "纪录片"),
    ("lib_variety", "综艺"),
];

fn cover_key(path: &str) -> &str {
    path.strip_prefix("covers/")
        .and_then(|value| value.strip_suffix(".jpg"))
        .unwrap_or(path)
}

fn normalize_cover(value: Option<&str>) -> AdminResult<Option<String>> {
    let Some(key) = value
        .map(cover_key)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    if key == "auto" || key.starts_with("collage_") {
        return Err(unavailable("当前版本尚未接入动态封面生成"));
    }
    if !key
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        || crate::assets::cover(&format!("{key}.jpg")).is_none()
    {
        return Err(bad_request("封面不存在"));
    }
    Ok(Some(format!("covers/{key}.jpg")))
}

fn validate_view(view: &View) -> AdminResult<()> {
    if !(1..=64).contains(&view.name.trim().chars().count())
        || !matches!(view.icon_type.as_str(), "movies" | "tvshows")
    {
        return Err(bad_request("请输入 1～64 字符的视图名称并选择展示样式"));
    }
    rules::validate(&view.filter_rules, 0)?;
    normalize_cover(view.cover_image.as_deref())?;
    Ok(())
}

async fn read_views(conn: &mut SqliteConnection) -> AdminResult<Vec<Value>> {
    let rows = sqlx::query_scalar(
        "SELECT json_object('id', v.id, 'view_id', 'lib_vlib_' || v.id, 'name', v.name, 'icon_type', v.icon_type,
         'sort_order', v.sort_order, 'filter_rules', json(v.filter_rules), 'audience', json(v.audience),
         'is_enabled', json(iif(v.is_enabled, 'true', 'false')), 'cover_image', v.cover_image,
         'cover_revision', v.cover_revision, 'hidden_user_ids', json((
           SELECT json_group_array(user_id) FROM user_hidden_views WHERE view_id = 'lib_vlib_' || v.id
         ))) FROM virtual_libraries v ORDER BY v.sort_order, v.id",
    ).fetch_all(conn).await.map_err(internal)?;
    decode_rows(rows)
}

async fn write_view(conn: &mut SqliteConnection, view: &View) -> AdminResult<i64> {
    let cover = normalize_cover(view.cover_image.as_deref())?;
    let audience = DbJson(&view.audience);
    let rules = DbJson(rules::clean(&view.filter_rules));
    if let Some(id) = view.id {
        let changed = sqlx::query(
            "UPDATE virtual_libraries SET name = ?, icon_type = ?, sort_order = ?, filter_rules = ?,
             audience = ?, is_enabled = ?, cover_image = ?, cover_revision = cover_revision + 1 WHERE id = ?",
        ).bind(view.name.trim()).bind(&view.icon_type).bind(view.sort_order).bind(rules)
            .bind(audience).bind(view.is_enabled).bind(cover).bind(id)
            .execute(conn).await.map_err(internal)?;
        if changed.rows_affected() == 0 {
            return Err(missing_record("智能视图不存在"));
        }
        return Ok(id);
    }
    sqlx::query_scalar(
        "INSERT INTO virtual_libraries (name, icon_type, sort_order, filter_rules, audience, is_enabled, cover_image)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    ).bind(view.name.trim()).bind(&view.icon_type).bind(view.sort_order).bind(rules)
        .bind(audience).bind(view.is_enabled).bind(cover).fetch_one(conn).await.map_err(internal)
}

async fn delete_views(conn: &mut SqliteConnection, ids: Vec<i64>) -> AdminResult<u64> {
    let ids = DbJson(ids);
    sqlx::query("DELETE FROM user_hidden_views WHERE view_id IN (SELECT 'lib_vlib_' || value FROM json_each(?))")
        .bind(&ids).execute(&mut *conn).await.map_err(internal)?;
    let deleted =
        sqlx::query("DELETE FROM virtual_libraries WHERE id IN (SELECT value FROM json_each(?))")
            .bind(&ids)
            .execute(conn)
            .await
            .map_err(internal)?;
    Ok(deleted.rows_affected())
}
