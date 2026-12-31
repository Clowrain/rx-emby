use crate::{
    auth, display_prefs, images, items, metadata_lists, playback, playlists, search, sessions,
    subtitles, system_ops, views, ws, EmbyApiState,
};
use axum::{
    extract::Request,
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post},
    Router,
};
use std::{sync::Arc, time::Instant};
use tower_http::cors::{Any, CorsLayer};

type EmbyRouter = Router<Arc<EmbyApiState>>;

pub fn router() -> Router<Arc<EmbyApiState>> {
    let core = Router::new()
        .merge(authentication_routes())
        .merge(item_routes())
        .merge(playback_routes())
        .merge(session_routes())
        .merge(catalog_routes())
        .merge(list_routes())
        .merge(auxiliary_routes());

    Router::new()
        .nest("/emby", core.clone())
        .merge(core)
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .layer(middleware::from_fn(trace_request))
}

fn authentication_routes() -> EmbyRouter {
    Router::new()
        .route(
            "/System/Ping",
            get(auth::system_ping).post(auth::system_ping),
        )
        .route("/System/Info/Public", get(auth::system_info_public))
        .route("/System/Info", get(auth::system_info))
        .route("/Users/Public", get(auth::get_public_users))
        .route(
            "/Users/AuthenticateByName",
            post(auth::authenticate_by_name),
        )
        .route("/Users/:user_id", get(auth::get_user_info))
        .route(
            "/Users/:user_id/Configuration",
            post(auth::post_user_configuration),
        )
}

fn item_routes() -> EmbyRouter {
    Router::new()
        .route("/Users/:user_id/Views", get(views::get_user_views))
        .route("/Users/:user_id/Items", get(items::get_user_items))
        .route("/Users/:user_id/Items/Resume", get(items::get_resume_items))
        .route("/Users/:user_id/Items/Latest", get(items::get_latest_items))
        .route("/Users/:user_id/Items/Root", get(items::get_root_folder))
        .route(
            "/Users/:user_id/Items/:item_id",
            get(items::get_item_detail),
        )
        .route("/Items", get(items::get_items_unscoped))
        .route(
            "/Items/:item_id",
            get(items::get_item_detail_unscoped).delete(playlists::delete_list),
        )
        .route("/Shows/NextUp", get(items::get_next_up_items))
        .route("/Shows/:series_id/Seasons", get(items::get_show_seasons))
        .route("/Shows/:series_id/Episodes", get(items::get_show_episodes))
}

fn playback_routes() -> EmbyRouter {
    Router::new()
        .route(
            "/Items/:item_id/Download",
            get(playback::download_item).head(playback::download_item),
        )
        .route(
            "/Items/:item_id/File",
            get(playback::download_item).head(playback::download_item),
        )
        .route(
            "/Items/:item_id/PlaybackInfo",
            post(playback::get_playback_info).get(playback::get_playback_info),
        )
        .route(
            "/Users/:user_id/Items/:item_id/PlaybackInfo",
            post(playback::get_user_playback_info).get(playback::get_user_playback_info),
        )
        .route("/Playback/BitrateTest", get(playback::bitrate_test))
        .route("/MediaSegments/:item_id", get(playback::get_media_segments))
        .route(
            "/Videos/:item_id/stream",
            get(playback::stream_video).head(playback::stream_video),
        )
        .route(
            "/Videos/:item_id/:file_name",
            get(playback::stream_video_with_file).head(playback::stream_video_with_file),
        )
        .route(
            "/Videos/:item_id/:media_source_id/Subtitles/:index/:stream_file",
            get(subtitles::get_subtitle_stream).head(subtitles::get_subtitle_stream),
        )
        .route(
            "/Items/:item_id/:media_source_id/Subtitles/:index/:stream_file",
            get(subtitles::get_subtitle_stream).head(subtitles::get_subtitle_stream),
        )
        .route(
            "/Videos/:item_id/:media_source_id/Subtitles/:index/:start_position_ticks/:stream_file",
            get(subtitles::get_subtitle_stream_at).head(subtitles::get_subtitle_stream_at),
        )
        .route(
            "/Items/:item_id/:media_source_id/Subtitles/:index/:start_position_ticks/:stream_file",
            get(subtitles::get_subtitle_stream_at).head(subtitles::get_subtitle_stream_at),
        )
        .route(
            "/d/*alist_path",
            get(playback::stream_by_d_path).head(playback::stream_by_d_path),
        )
}

fn session_routes() -> EmbyRouter {
    Router::new()
        .route(
            "/Users/:user_id/PlayedItems/:item_id",
            post(sessions::mark_item_played).delete(sessions::unmark_item_played),
        )
        .route(
            "/Users/:user_id/FavoriteItems/:item_id",
            post(sessions::mark_item_favorite).delete(sessions::unmark_item_favorite),
        )
        .route(
            "/Users/:user_id/Items/:item_id/UserData",
            post(sessions::post_user_item_data),
        )
        .route(
            "/Users/:user_id/Items/:item_id/HideFromResume",
            post(sessions::post_hide_from_resume),
        )
        .route("/Sessions", get(sessions::get_sessions))
        .route("/Sessions/Capabilities", post(sessions::post_capabilities))
        .route(
            "/Sessions/Capabilities/Full",
            post(sessions::post_capabilities),
        )
        .route("/Sessions/Logout", post(sessions::post_logout))
        .route("/Sessions/Playing", post(sessions::session_playing))
        .route(
            "/Sessions/Playing/Progress",
            post(sessions::session_progress),
        )
        .route("/Sessions/Playing/Stopped", post(sessions::session_stopped))
        .route("/embywebsocket", get(ws::emby_websocket))
        .route("/socket", get(ws::emby_websocket))
}

fn catalog_routes() -> EmbyRouter {
    Router::new()
        .route("/Items/Counts", get(metadata_lists::get_item_counts))
        .route(
            "/Items/:item_id/Similar",
            get(metadata_lists::get_similar_items),
        )
        .route(
            "/Movies/:item_id/Similar",
            get(metadata_lists::get_similar_items),
        )
        .route(
            "/Shows/:item_id/Similar",
            get(metadata_lists::get_similar_items),
        )
        .route("/Genres", get(metadata_lists::get_genres))
        .route("/Genres/:name", get(metadata_lists::get_genre_by_name))
        .route("/Studios", get(metadata_lists::get_studios))
        .route("/Studios/:name", get(metadata_lists::get_studio_by_name))
        .route("/Persons/:name", get(metadata_lists::get_person_by_name))
        .route("/Artists/:name", get(metadata_lists::get_artist_by_name))
        .route("/Tags", get(metadata_lists::get_tags))
        .route("/Years", get(metadata_lists::get_years))
        .merge(recommendation_and_search_routes())
}

fn recommendation_and_search_routes() -> EmbyRouter {
    Router::new()
        .route("/Persons", get(metadata_lists::get_persons))
        .route("/Artists", get(metadata_lists::get_artists))
        .route(
            "/Artists/AlbumArtists",
            get(metadata_lists::get_album_artists),
        )
        .route(
            "/OfficialRatings",
            get(metadata_lists::get_official_ratings),
        )
        .route(
            "/Localization/ParentalRatings",
            get(metadata_lists::get_parental_ratings),
        )
        .route("/Search/Hints", get(search::get_search_hints))
        .route(
            "/Users/:user_id/Suggestions",
            get(metadata_lists::get_user_suggestions),
        )
        .route(
            "/Movies/Recommendations",
            get(metadata_lists::get_movie_recommendations),
        )
}

fn list_routes() -> EmbyRouter {
    Router::new()
        .route("/Playlists/:id", delete(playlists::delete_list))
        .route("/Collections/:id", delete(playlists::delete_list))
        .route("/Playlists", post(playlists::create_playlist))
        .route(
            "/Playlists/:id/Items",
            get(playlists::get_playlist_items)
                .post(playlists::add_playlist_items)
                .delete(playlists::remove_playlist_items),
        )
        .route(
            "/Playlists/:id/Items/:item_id/Move/:new_index",
            post(playlists::move_playlist_item),
        )
        .route(
            "/Playlists/:id/Items/Delete",
            post(playlists::remove_playlist_items),
        )
        .route(
            "/Collections/:id/Items/Delete",
            post(playlists::remove_collection_items),
        )
        .route("/Collections", post(playlists::create_collection))
        .route(
            "/Collections/:id/Items",
            get(playlists::get_collection_items)
                .post(playlists::add_collection_items)
                .delete(playlists::remove_collection_items),
        )
}

fn auxiliary_routes() -> EmbyRouter {
    Router::new()
        .route(
            "/Users/:user_id/Images/:image_type",
            get(images::get_user_image).head(images::get_user_image),
        )
        .route(
            "/Users/:user_id/Images/:image_type/:image_index",
            get(images::get_user_image).head(images::get_user_image),
        )
        .route(
            "/Items/:item_id/Images/:image_type",
            get(images::get_item_image).head(images::get_item_image),
        )
        .route(
            "/Items/:item_id/Images/:image_type/:image_index",
            get(images::get_item_image_indexed).head(images::get_item_image_indexed),
        )
        .route(
            "/DisplayPreferences/:display_preferences_id",
            get(display_prefs::get_display_preferences)
                .post(display_prefs::post_display_preferences),
        )
        .route("/Library/Refresh", post(system_ops::post_library_refresh))
        .route("/ScheduledTasks", get(system_ops::get_scheduled_tasks))
        .route(
            "/ScheduledTasks/Running/:id",
            post(system_ops::post_run_scheduled_task),
        )
        .route(
            "/System/ActivityLog/Entries",
            get(system_ops::get_activity_log_entries),
        )
        .route("/System/Endpoint", get(system_ops::get_system_endpoint))
        .route(
            "/Branding/Configuration",
            get(system_ops::get_branding_configuration),
        )
        .route("/LiveTv/Info", get(system_ops::get_livetv_info))
        .route(
            "/Videos/ActiveEncodings",
            delete(system_ops::delete_active_encodings),
        )
        .route(
            "/Videos/ActiveEncodings/Delete",
            post(system_ops::delete_active_encodings),
        )
}

async fn trace_request(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let started = Instant::now();
    let response = next.run(request).await;
    let status = response.status().as_u16();
    let elapsed = started.elapsed().as_millis();
    tracing::debug!(%method, %path, %status, elapsed_ms = elapsed, "Emby request");
    response
}
