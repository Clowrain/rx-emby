use super::{storage, Repositories};
use async_trait::async_trait;
use rx_core::{models::User, Result};
use rx_emby_api::{
    CatalogPage, CatalogQuery, CatalogRepo, CreateList, ListAccess, ListChange, ListKind,
    ListTarget, PlaylistRepo,
};
use sqlx::{types::Json, SqliteConnection};

struct ListTables {
    lists: &'static str,
    entries: &'static str,
    foreign_key: &'static str,
}

impl From<ListKind> for ListTables {
    fn from(kind: ListKind) -> Self {
        match kind {
            ListKind::Playlist => Self {
                lists: "playlists",
                entries: "playlist_items",
                foreign_key: "playlist_id",
            },
            ListKind::Collection => Self {
                lists: "collections",
                entries: "collection_items",
                foreign_key: "collection_id",
            },
        }
    }
}

#[async_trait]
impl PlaylistRepo for Repositories {
    async fn create(&self, owner: &User, list: CreateList<'_>) -> Result<i64> {
        let mut tx = self.db.write_pool().begin().await.map_err(storage)?;
        let id = match list.kind {
            ListKind::Playlist => sqlx::query_scalar(
                "INSERT INTO playlists (user_id, name, media_type) VALUES (?, ?, ?) RETURNING id",
            ).bind(&owner.id).bind(list.name).bind(list.media_type).fetch_one(&mut *tx).await,
            ListKind::Collection => sqlx::query_scalar(
                "INSERT INTO collections (user_id, name, parent_id, is_locked) VALUES (?, ?, ?, ?) RETURNING id",
            ).bind(&owner.id).bind(list.name).bind(list.parent_id).bind(list.locked).fetch_one(&mut *tx).await,
        }.map_err(storage)?;
        add_entries(
            &mut tx,
            ListTarget {
                kind: list.kind,
                id,
            },
            list.item_ids,
        )
        .await
        .map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        Ok(id)
    }

    async fn entries(
        &self,
        user: &User,
        list: ListTarget,
        offset: usize,
        limit: Option<usize>,
    ) -> Result<ListAccess<CatalogPage>> {
        let mut conn = self.db.read_pool().acquire().await.map_err(storage)?;
        match list_owner(&mut conn, user, list).await.map_err(storage)? {
            ListAccess::Missing => return Ok(ListAccess::Missing),
            ListAccess::Forbidden => return Ok(ListAccess::Forbidden),
            ListAccess::Allowed(_) => {}
        }
        let tables = ListTables::from(list.kind);
        let order = if list.kind == ListKind::Playlist {
            "sort_order, id"
        } else {
            "id"
        };
        let sql = format!(
            "SELECT id, item_id FROM {} WHERE {} = ? ORDER BY {order}",
            tables.entries, tables.foreign_key
        );
        let entries: Vec<(i64, String)> = sqlx::query_as(&sql)
            .bind(list.id)
            .fetch_all(&mut *conn)
            .await
            .map_err(storage)?;
        drop(conn);
        let mut total = 0;
        let mut items = Vec::new();
        let query = CatalogQuery::default();
        for (entry_id, item_id) in entries {
            if let Some(mut item) = self.detail(user, &item_id, &query).await? {
                if total >= offset && limit.is_none_or(|limit| items.len() < limit) {
                    item["PlaylistItemId"] = entry_id.to_string().into();
                    items.push(item);
                }
                total += 1;
            }
        }
        Ok(ListAccess::Allowed(CatalogPage {
            items,
            total: total as u64,
        }))
    }

    async fn change(
        &self,
        user: &User,
        list: ListTarget,
        change: ListChange<'_>,
    ) -> Result<ListAccess<Option<String>>> {
        let mut tx = self
            .db
            .write_pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(storage)?;
        let owner = match list_owner(&mut tx, user, list).await.map_err(storage)? {
            ListAccess::Missing => return Ok(ListAccess::Missing),
            ListAccess::Forbidden => return Ok(ListAccess::Forbidden),
            ListAccess::Allowed(owner) => owner,
        };
        change_list(&mut tx, list, change).await.map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        Ok(ListAccess::Allowed(owner))
    }
}

async fn list_owner(
    conn: &mut SqliteConnection,
    user: &User,
    list: ListTarget,
) -> sqlx::Result<ListAccess<Option<String>>> {
    let table = ListTables::from(list.kind).lists;
    let sql = format!("SELECT user_id FROM {table} WHERE id = ?");
    let owner = sqlx::query_scalar::<_, Option<String>>(&sql)
        .bind(list.id)
        .fetch_optional(conn)
        .await?;
    Ok(match owner {
        None => ListAccess::Missing,
        Some(owner) if user.is_admin || owner.as_deref() == Some(&user.id) => {
            ListAccess::Allowed(owner)
        }
        Some(_) => ListAccess::Forbidden,
    })
}

async fn add_entries(
    conn: &mut SqliteConnection,
    list: ListTarget,
    ids: &[String],
) -> sqlx::Result<()> {
    let sql = match list.kind {
        ListKind::Playlist => "INSERT INTO playlist_items (playlist_id, item_id, sort_order)
            SELECT ?1, value, CAST(key AS INTEGER) + 1 + COALESCE(
                (SELECT MAX(sort_order) FROM playlist_items WHERE playlist_id = ?1), -1)
            FROM json_each(?2) ORDER BY CAST(key AS INTEGER)",
        ListKind::Collection => "INSERT INTO collection_items (collection_id, item_id)
            SELECT ?1, value FROM json_each(?2) WHERE 1 ON CONFLICT (collection_id, item_id) DO NOTHING",
    };
    sqlx::query(sql)
        .bind(list.id)
        .bind(Json(ids))
        .execute(conn)
        .await?;
    Ok(())
}

async fn change_list(
    conn: &mut SqliteConnection,
    list: ListTarget,
    change: ListChange<'_>,
) -> sqlx::Result<()> {
    let tables = ListTables::from(list.kind);
    match change {
        ListChange::Add(items) => add_entries(conn, list, items).await?,
        ListChange::RemoveItems(items) => {
            remove_entries(conn, list, "item_id", Json(items)).await?
        }
        ListChange::RemoveEntries(entries) => {
            remove_entries(conn, list, "id", Json(entries)).await?
        }
        ListChange::Move {
            entry_or_item_id,
            index,
        } if list.kind == ListKind::Playlist => {
            move_entry(conn, list.id, entry_or_item_id, index).await?;
        }
        ListChange::Move { .. } => {}
        ListChange::Delete => {
            let sql = format!("DELETE FROM {} WHERE id = ?", tables.lists);
            sqlx::query(&sql).bind(list.id).execute(conn).await?;
        }
    }
    Ok(())
}

async fn remove_entries<T: serde::Serialize + Send>(
    conn: &mut SqliteConnection,
    list: ListTarget,
    column: &str,
    values: Json<T>,
) -> sqlx::Result<()> {
    let tables = ListTables::from(list.kind);
    let sql = format!(
        "DELETE FROM {} WHERE {} = ? AND {column} IN (SELECT value FROM json_each(?))",
        tables.entries, tables.foreign_key
    );
    sqlx::query(&sql)
        .bind(list.id)
        .bind(values)
        .execute(conn)
        .await?;
    Ok(())
}

async fn move_entry(
    conn: &mut SqliteConnection,
    list: i64,
    entry: &str,
    index: i32,
) -> sqlx::Result<()> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, item_id FROM playlist_items WHERE playlist_id = ? ORDER BY sort_order, id",
    )
    .bind(list)
    .fetch_all(&mut *conn)
    .await?;
    let entry_id = entry.parse::<i64>().ok();
    let position = rows
        .iter()
        .position(|(id, _)| Some(*id) == entry_id)
        .or_else(|| rows.iter().position(|(_, item)| item == entry));
    if let Some(position) = position {
        let mut ordered = rows.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        let id = ordered.remove(position);
        ordered.insert((index.max(0) as usize).min(ordered.len()), id);
        sqlx::query("UPDATE playlist_items SET sort_order = j.key FROM json_each(?) j WHERE playlist_items.id = j.value")
            .bind(Json(ordered)).execute(conn).await?;
    }
    Ok(())
}
