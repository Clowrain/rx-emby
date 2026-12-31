use super::super::{bad_request, begin_write, internal, AdminResult, AdminState};
use super::{delete_views, read_views, validate_view, write_view, View};
use axum::{
    body::Bytes,
    extract::{Query, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Cursor, Read, Write},
};

const MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Manifest {
    views: Vec<View>,
}

pub(super) async fn export(State(state): State<AdminState>) -> AdminResult<Response> {
    let mut conn = state
        .repos
        .db
        .read_pool()
        .acquire()
        .await
        .map_err(internal)?;
    let views = read_views(&mut conn)
        .await?
        .into_iter()
        .map(|row| {
            let mut view: View = serde_json::from_value(row).map_err(internal)?;
            view.id = None;
            Ok(view)
        })
        .collect::<AdminResult<Vec<_>>>()?;
    let archive = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("views.json", zip::write::SimpleFileOptions::default())?;
        zip.write_all(&serde_json::to_vec_pretty(&Manifest { views })?)?;
        Ok(zip.finish()?.into_inner())
    })
    .await
    .map_err(internal)?
    .map_err(internal)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=rx-emby-smart-views.zip",
            ),
        ],
        archive,
    )
        .into_response())
}

async fn parse(bytes: Bytes) -> AdminResult<Manifest> {
    tokio::task::spawn_blocking(move || {
        let data = if bytes.starts_with(b"PK") {
            let mut zip = zip::ZipArchive::new(Cursor::new(&bytes))
                .map_err(|error| bad_request(error.to_string()))?;
            let file = zip
                .by_name("views.json")
                .map_err(|_| bad_request("ZIP 中缺少 views.json"))?;
            let mut data = Vec::new();
            file.take(MANIFEST_BYTES + 1)
                .read_to_end(&mut data)
                .map_err(|error| bad_request(error.to_string()))?;
            data
        } else {
            bytes.to_vec()
        };
        if data.len() as u64 > MANIFEST_BYTES {
            return Err(bad_request("views.json 超过 1 MiB"));
        }
        let mut bundle: Manifest =
            serde_json::from_slice(&data).map_err(|error| bad_request(error.to_string()))?;
        let mut names = HashSet::new();
        for view in &mut bundle.views {
            validate_view(view)?;
            view.name = view.name.trim().to_owned();
            if !names.insert(view.name.clone()) {
                return Err(bad_request("导入包包含重名视图"));
            }
        }
        if bundle.views.is_empty() || bundle.views.len() > 100 {
            return Err(bad_request("导入包须包含 1～100 个视图"));
        }
        Ok(bundle)
    })
    .await
    .map_err(internal)?
}

pub(super) async fn preview(
    State(state): State<AdminState>,
    bytes: Bytes,
) -> AdminResult<Json<Value>> {
    let bundle = parse(bytes).await?;
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM virtual_libraries")
        .fetch_all(state.repos.db.read_pool())
        .await
        .map_err(internal)?;
    let existing: HashSet<_> = names.iter().map(String::as_str).collect();
    let mut updates = 0;
    let items: Vec<_> = bundle
        .views
        .iter()
        .map(|view| {
            let update = existing.contains(view.name.as_str());
            updates += usize::from(update);
            let mut item = json!(view);
            item["action"] = json!(if update { "update" } else { "create" });
            item["cover_label"] = json!(view
                .cover_image
                .as_deref()
                .map(super::cover_key)
                .unwrap_or("默认封面"));
            item
        })
        .collect();
    Ok(Json(
        json!({"total_count": items.len(), "create_count": items.len() - updates, "update_count": updates,
        "custom_cover_count": 0, "unmatched_existing_count": existing.len() - updates, "items": items}),
    ))
}

#[derive(Deserialize)]
pub(super) struct ImportQuery {
    #[serde(default)]
    prune_missing: bool,
}

pub(super) async fn apply(
    State(state): State<AdminState>,
    Query(query): Query<ImportQuery>,
    bytes: Bytes,
) -> AdminResult<Json<Value>> {
    let bundle = parse(bytes).await?;
    let mut tx = begin_write(&state).await?;
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT name, id FROM virtual_libraries ORDER BY id DESC")
            .fetch_all(&mut *tx)
            .await
            .map_err(internal)?;
    let ids: BTreeMap<_, _> = rows.into_iter().collect();
    let mut retained = HashSet::new();
    let mut updated = 0;
    for mut view in bundle.views {
        view.id = ids.get(&view.name).copied();
        updated += usize::from(view.id.is_some());
        retained.insert(write_view(&mut tx, &view).await?);
    }
    let deleted = if query.prune_missing {
        delete_views(
            &mut tx,
            ids.into_values()
                .filter(|id| !retained.contains(id))
                .collect(),
        )
        .await?
    } else {
        0
    };
    tx.commit().await.map_err(internal)?;
    for id in &retained {
        state
            .emby
            .images
            .invalidate_item(&format!("lib_vlib_{id}"))
            .await;
    }
    state
        .emby
        .session_hub
        .broadcast(None, "LibraryChanged", json!({}));
    Ok(Json(
        json!({"status": "ok", "created": retained.len() - updated, "updated": updated,
        "deleted": deleted, "message": "智能视图已导入"}),
    ))
}
