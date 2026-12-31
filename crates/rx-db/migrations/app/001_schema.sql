CREATE TABLE system_configs (
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    config_key TEXT NOT NULL PRIMARY KEY,
    config_value TEXT NOT NULL,
    value_type TEXT NOT NULL DEFAULT 'string',
    description TEXT
);

CREATE TABLE users (
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    is_admin INTEGER NOT NULL DEFAULT 0,
    id TEXT NOT NULL PRIMARY KEY,
    username TEXT UNIQUE NOT NULL,
    password_hash TEXT NOT NULL,
    allowed_categories TEXT NOT NULL DEFAULT '["*"]',
    can_download INTEGER NOT NULL DEFAULT 1,
    emby_config TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE access_tokens (
    last_used_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    token TEXT NOT NULL PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    device_name TEXT NOT NULL,
    client_name TEXT NOT NULL
);
CREATE INDEX idx_access_tokens_user ON access_tokens(user_id);
CREATE INDEX idx_access_tokens_user_device ON access_tokens(user_id, device_id);
CREATE INDEX idx_access_tokens_user_client ON access_tokens(user_id, client_name);

CREATE TABLE media_works (
    id INTEGER PRIMARY KEY,
    metadata_fetched_at TEXT,
    metadata_retry_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    popularity REAL,
    tmdb_id INTEGER,
    year INTEGER,
    rating REAL NOT NULL DEFAULT 0,
    vote_count INTEGER,
    number_of_seasons INTEGER,
    number_of_episodes INTEGER,
    collection_id INTEGER,
    active_folder_count INTEGER NOT NULL DEFAULT 0,
    active_file_count INTEGER NOT NULL DEFAULT 0,
    version_flags INTEGER NOT NULL DEFAULT 0,
    metadata_version INTEGER NOT NULL DEFAULT 0,
    metadata_retry_count INTEGER NOT NULL DEFAULT 0,
    metadata_refresh_requested INTEGER NOT NULL DEFAULT 0,
    is_locked INTEGER NOT NULL DEFAULT 0,
    media_type TEXT NOT NULL,
    title TEXT NOT NULL,
    original_title TEXT,
    sort_title TEXT,
    premiered_at TEXT,
    poster_path TEXT,
    backdrop_path TEXT,
    countries TEXT NOT NULL DEFAULT '[]',
    networks TEXT NOT NULL DEFAULT '[]',
    genres TEXT NOT NULL DEFAULT '[]',
    tags TEXT NOT NULL DEFAULT '[]',
    category TEXT NOT NULL DEFAULT '电影',
    metadata_source TEXT NOT NULL DEFAULT 'tmdb',
    external_id TEXT,
    original_language TEXT,
    tmdb_status TEXT,
    tv_type TEXT,
    last_air_date TEXT,
    next_air_date TEXT,
    genre_ids TEXT NOT NULL DEFAULT '[]',
    network_ids TEXT NOT NULL DEFAULT '[]',
    company_ids TEXT NOT NULL DEFAULT '[]',
    runtimes TEXT NOT NULL DEFAULT '[]',
    spoken_languages TEXT NOT NULL DEFAULT '[]',
    keyword_ids TEXT NOT NULL DEFAULT '[]',
    director_ids TEXT NOT NULL DEFAULT '[]',
    person_ids TEXT NOT NULL DEFAULT '[]',
    watch_provider_ids TEXT NOT NULL DEFAULT '[]',
    certification_ratings TEXT NOT NULL DEFAULT '[]',
    latest_digital_release TEXT,
    digital_release_dates TEXT NOT NULL DEFAULT '[]'
);
CREATE UNIQUE INDEX idx_media_works_tmdb_unique
    ON media_works(tmdb_id, media_type)
    WHERE tmdb_id IS NOT NULL;
CREATE INDEX idx_media_works_category_year ON media_works(category, year DESC);
CREATE INDEX idx_media_works_metadata_refresh
    ON media_works(metadata_version, id)
    WHERE NOT is_locked AND tmdb_id IS NOT NULL
      AND metadata_refresh_requested AND metadata_retry_count < 3;
CREATE INDEX idx_media_works_year_id
    ON media_works(year DESC, id DESC);
CREATE INDEX idx_media_works_rating_year_id
    ON media_works(rating DESC, year DESC, id DESC);
CREATE INDEX idx_media_works_updated_id
    ON media_works(updated_at DESC, id DESC);
CREATE INDEX idx_media_works_premiered_id
    ON media_works(premiered_at DESC, id DESC);
CREATE INDEX idx_media_works_rating_id
    ON media_works(rating DESC, id DESC);
CREATE INDEX idx_media_works_created_id
    ON media_works(created_at DESC, id DESC);
CREATE INDEX idx_media_works_title_id
    ON media_works(title ASC, id ASC);
CREATE INDEX idx_media_works_year ON media_works(year) WHERE year IS NOT NULL;
CREATE UNIQUE INDEX idx_media_works_external_unique
    ON media_works(metadata_source, external_id) WHERE external_id IS NOT NULL;
CREATE INDEX idx_media_works_type_year_lower_title
    ON media_works (media_type, year, lower(title));
CREATE INDEX idx_media_works_type_year_lower_orig_title
    ON media_works (media_type, year, lower(original_title))
    WHERE original_title IS NOT NULL;
CREATE INDEX idx_media_works_popularity_id
    ON media_works (popularity DESC, id DESC);
CREATE INDEX idx_media_works_orig_lang
    ON media_works (original_language)
    WHERE original_language IS NOT NULL;
CREATE INDEX idx_media_works_collection_id
    ON media_works (collection_id)
    WHERE collection_id IS NOT NULL;
CREATE INDEX idx_media_works_latest_digital_release
    ON media_works (latest_digital_release DESC)
    WHERE media_type = 'movie' AND latest_digital_release IS NOT NULL;
CREATE INDEX idx_media_works_active_updated_id
    ON media_works(updated_at DESC, id DESC)
    WHERE active_folder_count > 0;

CREATE TABLE media_work_details (
    work_id INTEGER PRIMARY KEY REFERENCES media_works(id) ON DELETE CASCADE,
    overview TEXT,
    tmdb_metadata TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE work_seasons (
    id INTEGER PRIMARY KEY,
    work_id INTEGER NOT NULL REFERENCES media_works(id) ON DELETE CASCADE,
    season_number INTEGER NOT NULL,
    episode_count INTEGER NOT NULL DEFAULT 0,
    scrape_attempts INTEGER NOT NULL DEFAULT 0,
    name TEXT,
    overview TEXT,
    poster_path TEXT,
    air_date TEXT,
    UNIQUE(work_id, season_number)
);
CREATE INDEX idx_work_seasons_attempts ON work_seasons(work_id, scrape_attempts);
CREATE INDEX idx_work_seasons_pending ON work_seasons(work_id) WHERE scrape_attempts = 0;

CREATE TABLE work_episodes (
    id INTEGER PRIMARY KEY,
    work_id INTEGER NOT NULL REFERENCES media_works(id) ON DELETE CASCADE,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    season_number INTEGER NOT NULL DEFAULT 0,
    episode_number INTEGER NOT NULL DEFAULT 1,
    runtime INTEGER NOT NULL DEFAULT 0,
    meta_incomplete INTEGER NOT NULL DEFAULT 0,
    title TEXT,
    overview TEXT,
    still_path TEXT,
    air_date TEXT,
    UNIQUE(work_id, season_number, episode_number)
);
CREATE INDEX idx_work_episodes_incomplete
    ON work_episodes(work_id, season_number, updated_at)
    WHERE meta_incomplete = 1;

CREATE TABLE sync_folders (
    id INTEGER PRIMARY KEY,
    work_id INTEGER REFERENCES media_works(id) ON DELETE SET NULL,
    next_retry_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    dir_key INTEGER NOT NULL,
    content_hash INTEGER NOT NULL DEFAULT 0,
    parsed_tmdb_id INTEGER,
    priority_boost INTEGER NOT NULL DEFAULT 0,
    file_count INTEGER NOT NULL DEFAULT 0,
    year INTEGER,
    scrape_priority INTEGER NOT NULL DEFAULT 3,
    retry_count INTEGER NOT NULL DEFAULT 0,
    parse_version INTEGER NOT NULL DEFAULT 0,
    conflict_kind INTEGER NOT NULL DEFAULT 0,
    is_locked INTEGER NOT NULL DEFAULT 0,
    is_ignored INTEGER NOT NULL DEFAULT 0,
    root_dir TEXT NOT NULL,
    raw_folder_name TEXT NOT NULL,
    clean_title TEXT NOT NULL,
    inferred_media_type TEXT NOT NULL,
    category TEXT NOT NULL,
    scrape_state TEXT NOT NULL DEFAULT 'pending',
    conflict_reason TEXT,
    en_title TEXT,
    parsed_imdb_id TEXT,
    parse_reason TEXT,
    parse_confidence INTEGER NOT NULL DEFAULT 2,
    match_tier INTEGER NOT NULL DEFAULT 0,
    external_id_conflict INTEGER NOT NULL DEFAULT 0,
    episodes_unresolved INTEGER NOT NULL DEFAULT 0,
    source_provider TEXT NOT NULL DEFAULT 'xiaoya_strm',
    provider_meta_json TEXT NOT NULL DEFAULT 'null',
    UNIQUE(source_provider, dir_key)
);
CREATE INDEX idx_sync_folders_parsed_tmdb
    ON sync_folders(parsed_tmdb_id)
    WHERE parsed_tmdb_id IS NOT NULL;
CREATE INDEX idx_sync_folders_updated_id
    ON sync_folders (updated_at DESC, id DESC);
CREATE INDEX idx_sync_folders_pending_poll
    ON sync_folders (scrape_priority ASC, id DESC)
    WHERE scrape_state = 'pending' AND is_ignored = 0 AND is_locked = 0;
CREATE INDEX idx_sync_folders_failed_poll
    ON sync_folders (scrape_priority ASC, id DESC)
    WHERE scrape_state = 'failed' AND is_ignored = 0;
CREATE INDEX idx_sync_folders_tier_state ON sync_folders(scrape_state, parse_confidence, match_tier)
    WHERE is_ignored = 0;
CREATE INDEX idx_sync_folders_pending_classify ON sync_folders(scrape_priority, id DESC)
    WHERE scrape_state = 'pending_classify' AND is_ignored = 0 AND is_locked = 0;
CREATE INDEX idx_sync_folders_work ON sync_folders(work_id);
CREATE INDEX idx_sync_folders_root_dir ON sync_folders(root_dir);
CREATE INDEX idx_sync_folders_work_not_ignored
    ON sync_folders (work_id, id)
    WHERE work_id IS NOT NULL AND is_ignored = 0;

CREATE TABLE sync_dirs (
    folder_id INTEGER NOT NULL REFERENCES sync_folders(id) ON DELETE CASCADE,
    id INTEGER PRIMARY KEY,
    file_count INTEGER NOT NULL DEFAULT 0,
    depth INTEGER NOT NULL DEFAULT 0,
    sub_dir TEXT NOT NULL DEFAULT '',
    UNIQUE(folder_id, sub_dir)
);
CREATE INDEX idx_sync_dirs_folder_depth ON sync_dirs(folder_id, depth);

CREATE TABLE sync_files (
    id INTEGER PRIMARY KEY,
    folder_id INTEGER NOT NULL REFERENCES sync_folders(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    path_hash INTEGER NOT NULL,
    file_size_bytes INTEGER,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    version_flags INTEGER NOT NULL DEFAULT 0,
    season_number INTEGER NOT NULL DEFAULT 0,
    episode_number INTEGER NOT NULL DEFAULT 1,
    priority_score INTEGER NOT NULL DEFAULT 0,
    priority_override INTEGER,
    flags INTEGER NOT NULL DEFAULT 0,
    file_name TEXT NOT NULL,
    container TEXT NOT NULL,
    version_tag TEXT NOT NULL DEFAULT '默认版本',
    subtitles TEXT NOT NULL DEFAULT '[]',
    air_date TEXT,
    sub_title TEXT,
    sub_dir TEXT NOT NULL DEFAULT '',
    source_provider TEXT NOT NULL DEFAULT 'xiaoya_strm',
    provider_meta_json TEXT NOT NULL DEFAULT 'null',
    UNIQUE(source_provider, path_hash),
    UNIQUE(folder_id, sub_dir, file_name)
);
CREATE INDEX idx_sync_files_folder_ep
    ON sync_files(folder_id, season_number, episode_number, priority_score DESC);

CREATE TABLE recognition_cache (
    id INTEGER PRIMARY KEY,
    work_id INTEGER REFERENCES media_works(id) ON DELETE SET NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    year INTEGER,
    tmdb_id INTEGER,
    season_override INTEGER,
    episode_offset INTEGER,
    cache_kind TEXT NOT NULL CHECK (cache_kind IN ('title_match', 'no_match', 'manual_override', 'path_snapshot', 'llm_parse', 'dir_shape')),
    lookup_key TEXT NOT NULL,
    media_type TEXT NOT NULL DEFAULT '',
    metadata_source TEXT,
    external_id TEXT,
    payload TEXT,
    UNIQUE(cache_kind, lookup_key, media_type)
);
CREATE INDEX idx_recognition_cache_work ON recognition_cache(work_id);

CREATE TABLE image_cache_index (
    size_bytes INTEGER NOT NULL,
    last_accessed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    cache_key TEXT NOT NULL PRIMARY KEY,
    local_rel_path TEXT NOT NULL
);
CREATE INDEX idx_image_cache_lru_key
    ON image_cache_index(last_accessed_at ASC, cache_key ASC);

CREATE TABLE virtual_libraries (
    cover_revision INTEGER NOT NULL DEFAULT 1,
    id INTEGER PRIMARY KEY,
    sort_order INTEGER NOT NULL DEFAULT 0,
    is_enabled INTEGER NOT NULL DEFAULT 1,
    name TEXT NOT NULL,
    icon_type TEXT NOT NULL,
    filter_rules TEXT NOT NULL,
    cover_image TEXT,
    audience TEXT NOT NULL DEFAULT '["*"]'
);
CREATE INDEX idx_virtual_libraries_sort_id
    ON virtual_libraries(sort_order ASC, id ASC);

CREATE TABLE user_hidden_views (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    view_id TEXT NOT NULL,
    PRIMARY KEY (user_id, view_id)
);
CREATE INDEX idx_user_hidden_views_view ON user_hidden_views(view_id);

CREATE TABLE play_histories (
    id INTEGER PRIMARY KEY,
    work_id INTEGER REFERENCES media_works(id) ON DELETE SET NULL,
    position_ticks INTEGER NOT NULL DEFAULT 0,
    duration_ticks INTEGER NOT NULL DEFAULT 0,
    last_played_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    tmdb_id INTEGER,
    season_number INTEGER NOT NULL DEFAULT 0,
    episode_number INTEGER NOT NULL DEFAULT 1,
    play_count INTEGER NOT NULL DEFAULT 0,
    is_played INTEGER NOT NULL DEFAULT 0,
    hidden_from_resume INTEGER NOT NULL DEFAULT 0,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_type TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_history_user_tmdb
    ON play_histories(user_id, tmdb_id, media_type, season_number, episode_number)
    WHERE tmdb_id IS NOT NULL;
CREATE UNIQUE INDEX idx_history_user_work_notmdb
    ON play_histories(user_id, work_id, season_number, episode_number)
    WHERE tmdb_id IS NULL AND work_id IS NOT NULL;
CREATE INDEX idx_history_user_recent ON play_histories(user_id, last_played_at DESC, id DESC);
CREATE INDEX idx_history_user_continue ON play_histories(user_id, is_played, last_played_at DESC);
CREATE INDEX idx_history_user_type_played
    ON play_histories(user_id, media_type, last_played_at DESC);
CREATE INDEX idx_history_user_work
    ON play_histories(user_id, work_id);
CREATE INDEX idx_history_user_work_id
    ON play_histories (user_id, work_id)
    WHERE work_id IS NOT NULL;
CREATE INDEX idx_play_histories_user_tmdb
    ON play_histories (user_id, tmdb_id)
    WHERE tmdb_id IS NOT NULL;

CREATE TABLE user_favorites (
    id INTEGER PRIMARY KEY,
    work_id INTEGER REFERENCES media_works(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    tmdb_id INTEGER,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_type TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_fav_user_tmdb
    ON user_favorites(user_id, tmdb_id, media_type)
    WHERE tmdb_id IS NOT NULL;
CREATE UNIQUE INDEX idx_fav_user_work_notmdb
    ON user_favorites(user_id, work_id)
    WHERE tmdb_id IS NULL AND work_id IS NOT NULL;
CREATE INDEX idx_fav_user_work_id
    ON user_favorites (user_id, work_id)
    WHERE work_id IS NOT NULL;

CREATE TABLE sync_logs (
    id INTEGER PRIMARY KEY,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    duration_ms INTEGER,
    total_lines INTEGER NOT NULL DEFAULT 0,
    added_episodes INTEGER NOT NULL DEFAULT 0,
    deleted_episodes INTEGER NOT NULL DEFAULT 0,
    new_media_items INTEGER NOT NULL DEFAULT 0,
    repeat_count INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL,
    error_message TEXT
);

CREATE TABLE resource_daily_stats (
    app_cpu_avg REAL NOT NULL DEFAULT 0,
    app_cpu_max REAL NOT NULL DEFAULT 0,
    app_mem_avg_mb REAL NOT NULL DEFAULT 0,
    app_mem_max_mb REAL NOT NULL DEFAULT 0,
    db_cpu_avg REAL NOT NULL DEFAULT 0,
    db_cpu_max REAL NOT NULL DEFAULT 0,
    db_mem_avg_mb REAL NOT NULL DEFAULT 0,
    db_mem_max_mb REAL NOT NULL DEFAULT 0,
    db_size_max_mb REAL NOT NULL DEFAULT 0,
    db_conn_avg REAL NOT NULL DEFAULT 0,
    disk_used_max_gb REAL NOT NULL DEFAULT 0,
    disk_usage_max_pct REAL NOT NULL DEFAULT 0,
    peak_cpu_at TEXT,
    peak_mem_at TEXT,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    stat_date TEXT NOT NULL PRIMARY KEY,
    sample_count INTEGER NOT NULL DEFAULT 0,
    db_conn_max INTEGER NOT NULL DEFAULT 0,
    peak_cpu_scenario TEXT,
    peak_mem_scenario TEXT
);

CREATE TABLE user_display_preferences (
    id INTEGER PRIMARY KEY,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    client TEXT NOT NULL DEFAULT 'emby',
    display_prefs_id TEXT NOT NULL,
    prefs_json TEXT NOT NULL DEFAULT '{}',
    UNIQUE(user_id, client, display_prefs_id)
);

CREATE TABLE playlists (
    id INTEGER PRIMARY KEY,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    media_type TEXT NOT NULL DEFAULT 'Video'
);
CREATE INDEX idx_playlists_user ON playlists(user_id);

CREATE TABLE playlist_items (
    id INTEGER PRIMARY KEY,
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    item_id TEXT NOT NULL
);
CREATE INDEX idx_playlist_items_pl ON playlist_items(playlist_id, sort_order, id);
CREATE INDEX idx_playlist_items_pl_item ON playlist_items(playlist_id, item_id);

CREATE TABLE collections (
    id INTEGER PRIMARY KEY,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    is_locked INTEGER NOT NULL DEFAULT 0,
    user_id TEXT REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    parent_id TEXT
);
CREATE INDEX idx_collections_user ON collections(user_id);

CREATE TABLE collection_items (
    id INTEGER PRIMARY KEY,
    collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    item_id TEXT NOT NULL,
    UNIQUE(collection_id, item_id)
);

CREATE TABLE stats_snapshot (
    total_works INTEGER NOT NULL DEFAULT 0,
    total_files INTEGER NOT NULL DEFAULT 0,
    verified_folders INTEGER NOT NULL DEFAULT 0,
    local_verified_folders INTEGER NOT NULL DEFAULT 0,
    pending_folders INTEGER NOT NULL DEFAULT 0,
    conflict_folders INTEGER NOT NULL DEFAULT 0,
    failed_folders INTEGER NOT NULL DEFAULT 0,
    no_match_folders INTEGER NOT NULL DEFAULT 0,
    ignored_folders INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    id INTEGER PRIMARY KEY CHECK (id = 1),
    category_counts TEXT NOT NULL DEFAULT '{}'
);

INSERT INTO stats_snapshot (id) VALUES (1);

CREATE TABLE browse_nodes (
    node_id INTEGER PRIMARY KEY,
    parent_id INTEGER NOT NULL DEFAULT 0,
    node_kind INTEGER NOT NULL, -- 0 = 虚拟物理子目录, 1 = 可播叶目录(关联 folder_id/work_id)
    name TEXT NOT NULL,
    full_path TEXT NOT NULL UNIQUE,
    folder_id INTEGER REFERENCES sync_folders(id) ON DELETE CASCADE,
    work_id INTEGER REFERENCES media_works(id) ON DELETE SET NULL,
    child_dir_count INTEGER NOT NULL DEFAULT 0,
    file_count INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX idx_browse_nodes_parent
    ON browse_nodes (parent_id, node_kind ASC, name ASC);
CREATE INDEX idx_browse_nodes_folder
    ON browse_nodes (folder_id)
    WHERE folder_id IS NOT NULL;
CREATE INDEX idx_browse_nodes_work ON browse_nodes(work_id) WHERE work_id IS NOT NULL;

CREATE VIRTUAL TABLE media_works_fts USING fts5(
    title, original_title, sort_title, content='media_works', content_rowid='id', tokenize='trigram'
);
CREATE TRIGGER media_works_fts_insert AFTER INSERT ON media_works BEGIN
    INSERT INTO media_works_fts(rowid, title, original_title, sort_title) VALUES (new.id, new.title, new.original_title, new.sort_title);
END;
CREATE TRIGGER media_works_fts_delete AFTER DELETE ON media_works BEGIN
    INSERT INTO media_works_fts(media_works_fts, rowid, title, original_title, sort_title) VALUES ('delete', old.id, old.title, old.original_title, old.sort_title);
END;
CREATE TRIGGER media_works_fts_update AFTER UPDATE OF id, title, original_title, sort_title ON media_works BEGIN
    INSERT INTO media_works_fts(media_works_fts, rowid, title, original_title, sort_title) VALUES ('delete', old.id, old.title, old.original_title, old.sort_title);
    INSERT INTO media_works_fts(rowid, title, original_title, sort_title) VALUES (new.id, new.title, new.original_title, new.sort_title);
END;

CREATE VIRTUAL TABLE sync_folders_fts USING fts5(
    clean_title, content='sync_folders', content_rowid='id', tokenize='trigram'
);
CREATE TRIGGER sync_folders_fts_insert AFTER INSERT ON sync_folders BEGIN
    INSERT INTO sync_folders_fts(rowid, clean_title) VALUES (new.id, new.clean_title);
END;
CREATE TRIGGER sync_folders_fts_delete AFTER DELETE ON sync_folders BEGIN
    INSERT INTO sync_folders_fts(sync_folders_fts, rowid, clean_title) VALUES ('delete', old.id, old.clean_title);
END;
CREATE TRIGGER sync_folders_fts_update AFTER UPDATE OF id, clean_title ON sync_folders BEGIN
    INSERT INTO sync_folders_fts(sync_folders_fts, rowid, clean_title) VALUES ('delete', old.id, old.clean_title);
    INSERT INTO sync_folders_fts(rowid, clean_title) VALUES (new.id, new.clean_title);
END;
