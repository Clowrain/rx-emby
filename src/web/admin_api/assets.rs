use crate::{
    state::AppState,
    sync::asset_bundle::{
        apply_import_asset_bundle, export_asset_bundle, preview_import_asset_bundle, AssetBundle,
    },
};
use axum::{
    body::{Body, Bytes},
    extract::{Query, State},
    http::{header, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// 导出资产包（含用户密码哈希，仅管理员可下载）
pub(super) async fn export_assets(
    State(state): State<Arc<AppState>>,
) -> Result<Response, (StatusCode, String)> {
    let bundle = export_asset_bundle(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    let body = serde_json::to_vec(&bundle)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"rx-emby-assets.json\"",
        )
        .body(Body::from(body))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn parse_bundle(body: Bytes) -> Result<AssetBundle, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || serde_json::from_slice::<AssetBundle>(&body))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                format!("资产包 JSON 解析失败：{e}"),
            )
        })
}

/// 资产包导入预览：只统计，不写库
pub(super) async fn preview_import_assets(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> Result<Json<Value>, (StatusCode, String)> {
    let bundle = parse_bundle(body).await?;
    let preview = preview_import_asset_bundle(&state.db, &bundle)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    Ok(Json(json!({ "status": "ok", "preview": preview })))
}

#[derive(Deserialize, Default)]
pub(super) struct ApplyAssetImportQuery {
    #[serde(default)]
    reset_sync_tables: bool,
}

struct SyncResetGuard<'a>(&'a AtomicBool);

impl Drop for SyncResetGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// 资产包导入执行：body 为原始 JSON（避免前端重编码丢失 64 位 path_hash 精度）
pub(super) async fn apply_import_assets(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ApplyAssetImportQuery>,
    body: Bytes,
) -> Result<Json<Value>, (StatusCode, String)> {
    let bundle = parse_bundle(body).await?;
    let _sync_reset = if query.reset_sync_tables {
        let flag = &state.sync_ctrl.is_syncing;
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| {
                (
                    StatusCode::CONFLICT,
                    "同步任务正在运行，无法重置同步表".into(),
                )
            })?;
        Some(SyncResetGuard(flag))
    } else {
        None
    };
    // 在提交前拿到内存游标的写锁，提交后直接清理，不留下可取消的等待点。
    let mut memory_hash = if query.reset_sync_tables {
        Some(state.sync_ctrl.last_file_hash.write().await)
    } else {
        None
    };
    let report = apply_import_asset_bundle(&state.db, &bundle, query.reset_sync_tables)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;

    if let Some(hash) = memory_hash.as_mut() {
        **hash = None;
    }
    drop(memory_hash);
    state.caches.enabled_vlibs_cache.invalidate_all();
    state.caches.vlib_list_cache.invalidate_all();
    state.caches.vlib_count_cache.invalidate_all();
    state.caches.smart_view_options_cache.invalidate_all();
    state.caches.user_hidden_views_cache.invalidate_all();
    state.caches.user_prefs_cache.invalidate_all();

    state
        .caches
        .admin_stats_cache
        .invalidate(&"overview".to_string())
        .await;

    Ok(Json(json!({ "status": "ok", "report": report })))
}
