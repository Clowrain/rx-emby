use crate::state::AppState;
use axum::{
    http::{header, Method},
    middleware,
    routing::{delete, get, post},
    Router,
};
use std::sync::Arc;
use tower_http::cors::CorsLayer;

mod assets;
mod auth;
mod funnel;
mod media;
mod recognizer;
pub(crate) mod smart_view_bundle;
mod system;
mod users;
mod virtual_libraries;

pub fn router(state: Arc<AppState>) -> Router<Arc<AppState>> {
    let public_auth = Router::new()
        .route("/api/admin/auth/login", post(auth::admin_login))
        .route("/api/admin/auth/logout", post(auth::admin_logout));

    let protected = Router::new()
        .route("/api/admin/auth/me", get(auth::admin_me))
        .route("/api/admin/overview", get(system::get_admin_overview))
        .route("/api/admin/resources", get(system::get_resource_metrics))
        .route(
            "/api/admin/resources/sample",
            post(system::trigger_resource_sample),
        )
        .route(
            "/api/admin/configs",
            get(system::list_configs).post(system::update_configs),
        )
        .route("/api/admin/configs/reveal", post(system::reveal_config))
        .route("/api/admin/sync/trigger", post(system::trigger_sync))
        .route("/api/admin/sync/logs", get(system::list_sync_logs))
        .route("/api/admin/cache/stats", get(system::image_cache_stats))
        .route("/api/admin/cache/evict", post(system::trigger_cache_evict))
        .route("/api/admin/media", get(media::list_admin_media))
        .route("/api/admin/media/repair_counts", post(media::repair_counts))
        .route(
            "/api/admin/media/:id/detail",
            get(media::get_admin_media_detail),
        )
        .route(
            "/api/admin/media/:id/prewarm_dirs",
            post(media::prewarm_admin_media_dirs),
        )
        .route("/api/admin/media/:id/bind_tmdb", post(media::bind_tmdb_id))
        .route(
            "/api/admin/media/:id/metadata",
            axum::routing::put(media::update_media_metadata),
        )
        .route(
            "/api/admin/media/:id/unbind_tmdb",
            post(media::unbind_media_tmdb),
        )
        .route("/api/admin/media/:id/scrape", post(media::scrape_one_now))
        .route(
            "/api/admin/media/:id/ignore",
            post(media::toggle_ignore_media),
        )
        .route(
            "/api/admin/folders/:id/priority",
            post(media::update_folder_priority),
        )
        .route(
            "/api/admin/folders/:id/split",
            post(media::split_folder_to_new_work),
        )
        .route(
            "/api/admin/media/:id/split_episodes",
            post(media::split_work_group_to_episodes),
        )
        .route(
            "/api/admin/media/:id/reparse_strm/preview",
            post(media::preview_reparse_media_strm),
        )
        .route(
            "/api/admin/media/:id/reparse_strm/apply",
            post(media::apply_reparse_media_strm),
        )
        .route(
            "/api/admin/files/:id/priority",
            post(media::update_file_priority),
        )
        .route(
            "/api/admin/files/:id/episode",
            axum::routing::put(media::update_file_episode),
        )
        .route(
            "/api/admin/staging/folders",
            get(media::list_staging_folders),
        )
        .route(
            "/api/admin/staging/folders/:id/files",
            get(media::list_staging_folder_files),
        )
        .route(
            "/api/admin/staging/folders/:id/scrape",
            post(media::scrape_staging_folder),
        )
        .route(
            "/api/admin/staging/folders/:id/promote",
            post(media::promote_staging_folder),
        )
        .route(
            "/api/admin/staging/folders/:id/ignore",
            post(media::toggle_ignore_staging_folder),
        )
        .route(
            "/api/admin/staging/folders/:id/pause",
            post(media::toggle_pause_staging_folder),
        )
        .route(
            "/api/admin/staging/pause_batch",
            post(media::batch_pause_staging_folders),
        )
        .route(
            "/api/admin/staging/scrape_batch",
            post(media::batch_scrape_staging_folders),
        )
        .route(
            "/api/admin/staging/retry_failed",
            post(media::retry_failed_scrapes),
        )
        .route(
            "/api/admin/scrape/retry_failed",
            post(media::retry_failed_scrapes),
        )
        .route(
            "/api/admin/scrape/status",
            get(media::get_scrape_task_status),
        )
        .route(
            "/api/admin/scrape/pause",
            post(media::pause_scrape_task),
        )
        .route(
            "/api/admin/scrape/resume",
            post(media::resume_scrape_task),
        )
        .route(
            "/api/admin/scrape/cancel",
            post(media::cancel_scrape_task),
        )
        .route(
            "/api/admin/media/:id/batch_adjust_episodes",
            post(media::batch_adjust_work_episodes),
        )
        .route(
            "/api/admin/folders/:id/bind_external",
            post(media::bind_folder_external),
        )
        .route(
            "/api/admin/folders/:id/convert_local",
            post(media::convert_folder_local),
        )
        .route(
            "/api/admin/folders/batch_convert_local",
            post(media::batch_convert_folders_local),
        )
        .route(
            "/api/admin/scraper/search",
            get(media::search_scraper_candidates),
        )
        .route(
            "/api/admin/media/cleanup_orphan_cache",
            post(recognizer::cleanup_orphan_cache),
        )
        .route(
            "/api/admin/recognizer/test",
            post(recognizer::test_recognizer),
        )
        .route(
            "/api/admin/recognizer/dry_run",
            post(recognizer::dry_run_sync),
        )
        .route(
            "/api/admin/recognizer/directories",
            get(recognizer::list_recognizer_directories),
        )
        .route(
            "/api/admin/recognizer/exclude_prefix",
            post(recognizer::update_exclude_prefix),
        )
        .route("/api/admin/sync/reparse", post(recognizer::reparse_sync))
        .route("/api/admin/funnel/status", get(funnel::get_funnel_status))
        .route("/api/admin/catalog/sync", post(funnel::trigger_catalog_sync))
        .route("/api/admin/llm/models", get(funnel::list_llm_models))
        .route("/api/admin/llm/dry-run", post(funnel::dry_run_llm))
        .route("/api/admin/llm/run-batch", post(funnel::run_llm_batch))
        .route("/api/admin/browse-nodes", get(funnel::list_browse_nodes))
        .route(
            "/api/admin/browse-nodes/:id/promote",
            post(funnel::promote_browse_folder),
        )
        .route(
            "/api/admin/browse-nodes/:id/promote-local",
            post(funnel::promote_browse_folder_local),
        )
        .route(
            "/api/admin/browse-nodes/:id/ignore",
            post(funnel::ignore_browse_folder),
        )
        .route(
            "/api/admin/browse-nodes/archive-no-match",
            post(funnel::archive_no_match_to_browse),
        )
        .route("/api/admin/assets/export", get(assets::export_assets))
        .route(
            "/api/admin/assets/import/preview",
            post(assets::preview_import_assets)
                .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route(
            "/api/admin/assets/import/apply",
            post(assets::apply_import_assets)
                .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route(
            "/api/admin/virtual_libraries",
            get(virtual_libraries::list_virtual_libraries)
                .post(virtual_libraries::save_virtual_library),
        )
        .route(
            "/api/admin/virtual_libraries/reorder",
            post(virtual_libraries::reorder_virtual_libraries),
        )
        .route(
            "/api/admin/virtual_libraries/options",
            get(virtual_libraries::smart_view_options),
        )
        .route(
            "/api/admin/virtual_libraries/facet_search",
            get(virtual_libraries::search_smart_view_facets),
        )
        .route(
            "/api/admin/virtual_libraries/preview",
            post(virtual_libraries::preview_smart_view),
        )
        .route(
            "/api/admin/virtual_libraries/backfill",
            post(virtual_libraries::queue_metadata_backfill),
        )
        .route(
            "/api/admin/virtual_libraries/export",
            get(virtual_libraries::export_virtual_libraries),
        )
        .route(
            "/api/admin/virtual_libraries/import/preview",
            post(virtual_libraries::preview_import_virtual_libraries)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/admin/virtual_libraries/import/apply",
            post(virtual_libraries::apply_import_virtual_libraries)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/admin/virtual_libraries/:id",
            get(virtual_libraries::get_virtual_library)
                .delete(virtual_libraries::delete_virtual_library),
        )
        .route(
            "/api/admin/base_libraries/covers",
            get(virtual_libraries::list_base_library_covers)
                .post(virtual_libraries::save_base_library_cover),
        )
        .route(
            "/api/admin/covers/refresh",
            post(virtual_libraries::refresh_dynamic_covers),
        )
        .route(
            "/api/admin/users",
            get(users::list_users_and_sessions).post(users::save_user),
        )
        .route("/api/admin/users/:id", delete(users::delete_user))
        .route(
            "/api/admin/tokens/:token",
            delete(users::revoke_access_token),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            auth::require_admin_auth,
        ));

    // 管理后台与嵌入式前端及 Vite 开发代理同源部署，此处刻意保持严格同源策略（不开放跨站 origin / credentials）。
    Router::new().merge(public_auth).merge(protected).layer(
        CorsLayer::new()
            .allow_methods([Method::GET, Method::POST, Method::DELETE])
            .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
    )
}
