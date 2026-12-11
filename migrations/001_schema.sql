-- sync_files.flags: bit0=1 (is_special), bit1=2 (manual_override).
-- sync_files.version_flags / media_works.version_flags:
-- bit0=4K, bit1=1080p, bit2=720p, bit3=REMUX, bit4=BluRay, bit5=WEB-DL,
-- bit6=120FPS, bit7=60FPS, bit8=杜比视界, bit9=HDR10+, bit10=HDR, bit11=SDR,
-- bit12=IMAX, bit13=Atmos, bit14=TrueHD, bit15=DTS-HD, bit16=FLAC,
-- bit17=DDP5.1, bit18=DDP, bit19=国粤双语, bit20=国语, bit21=粤语,
-- bit22=泰语中字, bit23=特效字幕, bit24=中字. Bits 25–31 are reserved.
-- Free-form labels (release groups, source, container, etc.) stay in version_tag.
-- sync_folders.conflict_kind: 0=none, 1=type_conflict, 2=title_conflict, 3=year_conflict.

CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE TABLE system_configs (
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    config_key TEXT PRIMARY KEY,
    config_value TEXT NOT NULL,
    value_type TEXT NOT NULL DEFAULT 'string',
    description TEXT
);

CREATE TABLE users (
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    is_admin BOOLEAN NOT NULL DEFAULT FALSE,
    id TEXT PRIMARY KEY,
    username TEXT UNIQUE NOT NULL,
    password_hash TEXT NOT NULL,
    allowed_categories TEXT[] NOT NULL DEFAULT ARRAY['*']::TEXT[]
);

CREATE TABLE access_tokens (
    last_used_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    token TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    device_name TEXT NOT NULL,
    client_name TEXT NOT NULL
);
CREATE INDEX idx_access_tokens_user ON access_tokens(user_id);
CREATE INDEX idx_access_tokens_user_device ON access_tokens(user_id, device_id);
CREATE INDEX idx_access_tokens_user_client ON access_tokens(user_id, client_name);

CREATE TABLE media_works (
    id BIGSERIAL PRIMARY KEY,
    metadata_fetched_at TIMESTAMPTZ,
    metadata_retry_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    popularity DOUBLE PRECISION,
    tmdb_id INTEGER,
    year INTEGER,
    rating REAL NOT NULL DEFAULT 0,
    vote_count INTEGER,
    number_of_seasons INTEGER,
    number_of_episodes INTEGER,
    collection_id INTEGER,
    active_folder_count INT NOT NULL DEFAULT 0,
    active_file_count INT NOT NULL DEFAULT 0,
    version_flags INT NOT NULL DEFAULT 0,
    metadata_version SMALLINT NOT NULL DEFAULT 0,
    metadata_retry_count SMALLINT NOT NULL DEFAULT 0,
    metadata_refresh_requested BOOLEAN NOT NULL DEFAULT FALSE,
    is_locked BOOLEAN NOT NULL DEFAULT FALSE,
    media_type TEXT NOT NULL,
    title TEXT NOT NULL,
    original_title TEXT,
    sort_title TEXT,
    premiered_at TEXT,
    poster_path TEXT,
    backdrop_path TEXT,
    countries TEXT[] NOT NULL DEFAULT '{}',
    networks TEXT[] NOT NULL DEFAULT '{}',
    genres TEXT[] NOT NULL DEFAULT '{}',
    tags TEXT[] NOT NULL DEFAULT '{}',
    category TEXT NOT NULL DEFAULT '电影',
    metadata_source TEXT NOT NULL DEFAULT 'tmdb',
    external_id TEXT,
    original_language TEXT,
    tmdb_status TEXT,
    tv_type TEXT,
    last_air_date TEXT,
    next_air_date TEXT,
    genre_ids INTEGER[] NOT NULL DEFAULT '{}',
    network_ids INTEGER[] NOT NULL DEFAULT '{}',
    company_ids INTEGER[] NOT NULL DEFAULT '{}',
    runtimes INTEGER[] NOT NULL DEFAULT '{}',
    spoken_languages TEXT[] NOT NULL DEFAULT '{}',
    keyword_ids INTEGER[] NOT NULL DEFAULT '{}',
    director_ids INTEGER[] NOT NULL DEFAULT '{}',
    person_ids INTEGER[] NOT NULL DEFAULT '{}',
    watch_provider_ids INTEGER[] NOT NULL DEFAULT '{}',
    certification_ratings TEXT[] NOT NULL DEFAULT '{}',
    latest_digital_release TEXT,
    digital_release_dates TEXT[] NOT NULL DEFAULT '{}'
) WITH (fillfactor = 85);
CREATE UNIQUE INDEX idx_media_works_tmdb_unique
    ON media_works(tmdb_id, media_type)
    WHERE tmdb_id IS NOT NULL;
CREATE INDEX idx_media_works_category_year ON media_works(category, year DESC);
CREATE INDEX idx_media_works_countries_gin ON media_works USING GIN (countries);
CREATE INDEX idx_media_works_networks_gin ON media_works USING GIN (networks);
CREATE INDEX idx_media_works_genres_gin ON media_works USING GIN (genres);
CREATE INDEX idx_media_works_title_trgm ON media_works USING GIN (title gin_trgm_ops);
CREATE INDEX idx_media_works_orig_title_trgm ON media_works USING GIN (original_title gin_trgm_ops);
CREATE INDEX idx_media_works_metadata_refresh
    ON media_works(metadata_version, id)
    WHERE NOT is_locked AND tmdb_id IS NOT NULL
      AND metadata_refresh_requested AND metadata_retry_count < 3;
CREATE INDEX idx_media_works_year_id
    ON media_works(year DESC NULLS LAST, id DESC);
CREATE INDEX idx_media_works_rating_year_id
    ON media_works(rating DESC, year DESC NULLS LAST, id DESC);
CREATE INDEX idx_media_works_updated_id
    ON media_works(updated_at DESC, id DESC);
CREATE INDEX idx_media_works_sort_title_trgm
    ON media_works USING GIN (sort_title gin_trgm_ops);
CREATE INDEX idx_media_works_premiered_id
    ON media_works(premiered_at DESC NULLS LAST, id DESC);
CREATE INDEX idx_media_works_rating_id
    ON media_works(rating DESC, id DESC);
CREATE INDEX idx_media_works_created_id
    ON media_works(created_at DESC, id DESC);
CREATE INDEX idx_media_works_title_id
    ON media_works(title ASC, id ASC);
CREATE INDEX idx_media_works_premiere_fallback_id
    ON media_works (
        (COALESCE(
            NULLIF(premiered_at, ''),
            CASE WHEN year IS NOT NULL THEN year::text || '-01-01' ELSE NULL END
        )) DESC NULLS LAST,
        id DESC
    );
CREATE INDEX idx_media_works_tags_gin ON media_works USING GIN(tags);
CREATE INDEX idx_media_works_year ON media_works(year) WHERE year IS NOT NULL;
CREATE UNIQUE INDEX idx_media_works_external_unique
    ON media_works(metadata_source, external_id) WHERE external_id IS NOT NULL;
CREATE INDEX idx_media_works_type_year_lower_title
    ON media_works (media_type, year, lower(title));
CREATE INDEX idx_media_works_type_year_lower_orig_title
    ON media_works (media_type, year, lower(original_title))
    WHERE original_title IS NOT NULL;
CREATE INDEX idx_media_works_popularity_id
    ON media_works (popularity DESC NULLS LAST, id DESC);
CREATE INDEX idx_media_works_orig_lang
    ON media_works (original_language)
    WHERE original_language IS NOT NULL;
CREATE INDEX idx_media_works_collection_id
    ON media_works (collection_id)
    WHERE collection_id IS NOT NULL;
CREATE INDEX idx_media_works_genre_ids_gin
    ON media_works USING GIN (genre_ids);
CREATE INDEX idx_media_works_network_ids_gin
    ON media_works USING GIN (network_ids);
CREATE INDEX idx_media_works_company_ids_gin
    ON media_works USING GIN (company_ids);
CREATE INDEX idx_media_works_keyword_ids_gin
    ON media_works USING GIN (keyword_ids);
CREATE INDEX idx_media_works_person_ids_gin
    ON media_works USING GIN (person_ids);
CREATE INDEX idx_media_works_watch_provider_ids_gin
    ON media_works USING GIN (watch_provider_ids);
CREATE INDEX idx_media_works_cert_ratings_gin
    ON media_works USING GIN (certification_ratings);
CREATE INDEX idx_media_works_latest_digital_release
    ON media_works (latest_digital_release DESC)
    WHERE media_type = 'movie' AND latest_digital_release IS NOT NULL;
CREATE INDEX idx_media_works_active_updated_id
    ON media_works(updated_at DESC, id DESC)
    WHERE active_folder_count > 0;

CREATE TABLE media_work_details (
    work_id BIGINT PRIMARY KEY REFERENCES media_works(id) ON DELETE CASCADE,
    overview TEXT,
    tmdb_metadata JSONB NOT NULL DEFAULT '{}'
);

CREATE TABLE work_seasons (
    id BIGSERIAL PRIMARY KEY,
    work_id BIGINT NOT NULL REFERENCES media_works(id) ON DELETE CASCADE,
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
    id BIGSERIAL PRIMARY KEY,
    work_id BIGINT NOT NULL REFERENCES media_works(id) ON DELETE CASCADE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    season_number SMALLINT NOT NULL DEFAULT 0,
    episode_number SMALLINT NOT NULL DEFAULT 1,
    runtime SMALLINT NOT NULL DEFAULT 0,
    meta_incomplete BOOLEAN NOT NULL DEFAULT FALSE,
    title TEXT,
    overview TEXT,
    still_path TEXT,
    air_date TEXT,
    UNIQUE(work_id, season_number, episode_number)
);
CREATE INDEX idx_work_episodes_incomplete
    ON work_episodes(work_id, season_number, updated_at)
    WHERE meta_incomplete = TRUE;

CREATE TABLE sync_folders (
    id BIGSERIAL PRIMARY KEY,
    work_id BIGINT REFERENCES media_works(id) ON DELETE SET NULL,
    next_retry_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    dir_key BIGINT UNIQUE NOT NULL,
    content_hash BIGINT NOT NULL DEFAULT 0,
    parsed_tmdb_id INTEGER,
    priority_boost INTEGER NOT NULL DEFAULT 0,
    file_count INT NOT NULL DEFAULT 0,
    year SMALLINT,
    scrape_priority SMALLINT NOT NULL DEFAULT 3,
    retry_count SMALLINT NOT NULL DEFAULT 0,
    parse_version SMALLINT NOT NULL DEFAULT 0,
    conflict_kind SMALLINT NOT NULL DEFAULT 0,
    is_locked BOOLEAN NOT NULL DEFAULT FALSE,
    is_ignored BOOLEAN NOT NULL DEFAULT FALSE,
    root_dir TEXT NOT NULL,
    raw_folder_name TEXT NOT NULL,
    clean_title TEXT NOT NULL,
    inferred_media_type TEXT NOT NULL,
    category TEXT NOT NULL,
    scrape_state TEXT NOT NULL DEFAULT 'pending',
    conflict_reason TEXT,
    en_title TEXT,
    parsed_imdb_id TEXT
) WITH (fillfactor = 85);
CREATE INDEX idx_sync_folders_parsed_tmdb
    ON sync_folders(parsed_tmdb_id)
    WHERE parsed_tmdb_id IS NOT NULL;
CREATE INDEX idx_sync_folders_clean_title_trgm
    ON sync_folders USING GIN (clean_title gin_trgm_ops);
CREATE INDEX idx_sync_folders_updated_id
    ON sync_folders (updated_at DESC, id DESC);
CREATE INDEX idx_sync_folders_pending_poll
    ON sync_folders (scrape_priority ASC, id DESC)
    WHERE scrape_state = 'pending' AND is_ignored = FALSE AND is_locked = FALSE;
CREATE INDEX idx_sync_folders_failed_poll
    ON sync_folders (scrape_priority ASC, id DESC)
    WHERE scrape_state = 'failed' AND is_ignored = FALSE;
CREATE INDEX idx_sync_folders_work_not_ignored
    ON sync_folders (work_id, id)
    WHERE work_id IS NOT NULL AND is_ignored = FALSE;
CREATE INDEX idx_sync_folders_root_dir_prefix
    ON sync_folders(root_dir text_pattern_ops);

CREATE TABLE sync_dirs (
    folder_id BIGINT NOT NULL REFERENCES sync_folders(id) ON DELETE CASCADE,
    id INT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    file_count INT NOT NULL DEFAULT 0,
    depth SMALLINT NOT NULL DEFAULT 0,
    sub_dir TEXT NOT NULL DEFAULT '',
    UNIQUE(folder_id, sub_dir)
);
CREATE INDEX idx_sync_dirs_folder_depth ON sync_dirs(folder_id, depth);

CREATE TABLE sync_files (
    id BIGSERIAL PRIMARY KEY,
    folder_id BIGINT NOT NULL REFERENCES sync_folders(id) ON DELETE CASCADE,
    path_hash BIGINT UNIQUE NOT NULL,
    file_size_bytes BIGINT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version_flags INT NOT NULL DEFAULT 0,
    season_number SMALLINT NOT NULL DEFAULT 0,
    episode_number SMALLINT NOT NULL DEFAULT 1,
    priority_score SMALLINT NOT NULL DEFAULT 0,
    priority_override SMALLINT,
    flags SMALLINT NOT NULL DEFAULT 0,
    file_name TEXT NOT NULL,
    container TEXT NOT NULL,
    version_tag TEXT NOT NULL DEFAULT '默认版本',
    subtitles TEXT[] NOT NULL DEFAULT '{}',
    air_date TEXT,
    sub_title TEXT,
    sub_dir TEXT NOT NULL DEFAULT '',
    UNIQUE(folder_id, sub_dir, file_name)
);
CREATE INDEX idx_sync_files_folder_ep
    ON sync_files(folder_id, season_number, episode_number, priority_score DESC);

CREATE TABLE recognition_cache (
    id BIGSERIAL PRIMARY KEY,
    work_id BIGINT REFERENCES media_works(id) ON DELETE SET NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    year INTEGER,
    tmdb_id INTEGER,
    season_override INTEGER,
    episode_offset INTEGER,
    cache_kind TEXT NOT NULL CHECK (cache_kind IN ('title_match', 'no_match', 'manual_override', 'path_snapshot')),
    lookup_key TEXT NOT NULL,
    media_type TEXT NOT NULL DEFAULT '',
    metadata_source TEXT,
    external_id TEXT,
    UNIQUE(cache_kind, lookup_key, media_type)
);
CREATE INDEX idx_recognition_cache_work ON recognition_cache(work_id);

CREATE TABLE image_cache_index (
    size_bytes BIGINT NOT NULL,
    last_accessed_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    cache_key TEXT PRIMARY KEY,
    local_rel_path TEXT NOT NULL
);
CREATE INDEX idx_image_cache_lru_key
    ON image_cache_index(last_accessed_at ASC, cache_key ASC);

CREATE TABLE virtual_libraries (
    cover_revision BIGINT NOT NULL DEFAULT 1,
    id SERIAL PRIMARY KEY,
    sort_order INTEGER NOT NULL DEFAULT 0,
    is_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    name TEXT NOT NULL,
    icon_type TEXT NOT NULL,
    filter_rules JSONB NOT NULL,
    cover_image TEXT,
    audience TEXT[] NOT NULL DEFAULT ARRAY['*']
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
    id BIGSERIAL PRIMARY KEY,
    work_id BIGINT REFERENCES media_works(id) ON DELETE SET NULL,
    position_ticks BIGINT NOT NULL DEFAULT 0,
    duration_ticks BIGINT NOT NULL DEFAULT 0,
    last_played_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    tmdb_id INTEGER,
    season_number INTEGER NOT NULL DEFAULT 0,
    episode_number INTEGER NOT NULL DEFAULT 1,
    play_count INTEGER NOT NULL DEFAULT 0,
    is_played BOOLEAN NOT NULL DEFAULT FALSE,
    hidden_from_resume BOOLEAN NOT NULL DEFAULT FALSE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_type TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_history_user_tmdb
    ON play_histories(user_id, tmdb_id, media_type, season_number, episode_number)
    WHERE tmdb_id IS NOT NULL;
CREATE UNIQUE INDEX idx_history_user_work_notmdb
    ON play_histories(user_id, work_id, season_number, episode_number)
    WHERE tmdb_id IS NULL AND work_id IS NOT NULL;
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
    id BIGSERIAL PRIMARY KEY,
    work_id BIGINT REFERENCES media_works(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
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
    id BIGSERIAL PRIMARY KEY,
    started_at TIMESTAMPTZ NOT NULL,
    finished_at TIMESTAMPTZ,
    duration_ms BIGINT,
    total_lines INTEGER NOT NULL DEFAULT 0,
    added_episodes INTEGER NOT NULL DEFAULT 0,
    deleted_episodes INTEGER NOT NULL DEFAULT 0,
    new_media_items INTEGER NOT NULL DEFAULT 0,
    repeat_count INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL,
    error_message TEXT
);

CREATE TABLE resource_daily_stats (
    app_cpu_avg DOUBLE PRECISION NOT NULL DEFAULT 0,
    app_cpu_max DOUBLE PRECISION NOT NULL DEFAULT 0,
    app_mem_avg_mb DOUBLE PRECISION NOT NULL DEFAULT 0,
    app_mem_max_mb DOUBLE PRECISION NOT NULL DEFAULT 0,
    db_cpu_avg DOUBLE PRECISION NOT NULL DEFAULT 0,
    db_cpu_max DOUBLE PRECISION NOT NULL DEFAULT 0,
    db_mem_avg_mb DOUBLE PRECISION NOT NULL DEFAULT 0,
    db_mem_max_mb DOUBLE PRECISION NOT NULL DEFAULT 0,
    db_size_max_mb DOUBLE PRECISION NOT NULL DEFAULT 0,
    db_conn_avg DOUBLE PRECISION NOT NULL DEFAULT 0,
    disk_used_max_gb DOUBLE PRECISION NOT NULL DEFAULT 0,
    disk_usage_max_pct DOUBLE PRECISION NOT NULL DEFAULT 0,
    peak_cpu_at TIMESTAMPTZ,
    peak_mem_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    stat_date DATE PRIMARY KEY,
    sample_count INTEGER NOT NULL DEFAULT 0,
    db_conn_max INTEGER NOT NULL DEFAULT 0,
    peak_cpu_scenario TEXT,
    peak_mem_scenario TEXT
);

CREATE TABLE user_display_preferences (
    id BIGSERIAL PRIMARY KEY,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    client TEXT NOT NULL DEFAULT 'emby',
    display_prefs_id TEXT NOT NULL,
    prefs_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    UNIQUE(user_id, client, display_prefs_id)
);

CREATE TABLE playlists (
    id BIGSERIAL PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    media_type TEXT NOT NULL DEFAULT 'Video'
);
CREATE INDEX idx_playlists_user ON playlists(user_id);

CREATE TABLE playlist_items (
    id BIGSERIAL PRIMARY KEY,
    playlist_id BIGINT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    item_id TEXT NOT NULL
);
CREATE INDEX idx_playlist_items_pl ON playlist_items(playlist_id, sort_order, id);
CREATE INDEX idx_playlist_items_pl_item ON playlist_items(playlist_id, item_id);

CREATE TABLE collections (
    id BIGSERIAL PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    is_locked BOOLEAN NOT NULL DEFAULT FALSE,
    user_id TEXT REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    parent_id TEXT
);
CREATE INDEX idx_collections_user ON collections(user_id);

CREATE TABLE collection_items (
    id BIGSERIAL PRIMARY KEY,
    collection_id BIGINT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    item_id TEXT NOT NULL,
    UNIQUE(collection_id, item_id)
);

CREATE TABLE stats_snapshot (
    total_works BIGINT NOT NULL DEFAULT 0,
    total_files BIGINT NOT NULL DEFAULT 0,
    verified_folders BIGINT NOT NULL DEFAULT 0,
    local_verified_folders BIGINT NOT NULL DEFAULT 0,
    pending_folders BIGINT NOT NULL DEFAULT 0,
    conflict_folders BIGINT NOT NULL DEFAULT 0,
    failed_folders BIGINT NOT NULL DEFAULT 0,
    no_match_folders BIGINT NOT NULL DEFAULT 0,
    ignored_folders BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    id SMALLINT PRIMARY KEY CHECK (id = 1),
    category_counts JSONB NOT NULL DEFAULT '{}'
);

INSERT INTO stats_snapshot (id) VALUES (1);

CREATE OR REPLACE FUNCTION smart_texts(value JSONB) RETURNS TEXT[] LANGUAGE SQL IMMUTABLE AS $$
    SELECT COALESCE(array_agg(v), '{}'::text[])
    FROM jsonb_array_elements_text(COALESCE(NULLIF(value, 'null'::jsonb), '[]'::jsonb)) v
$$;

CREATE OR REPLACE FUNCTION smart_country_code(value TEXT) RETURNS TEXT LANGUAGE SQL IMMUTABLE AS $$
    SELECT CASE trim(value)
      WHEN '中国大陆' THEN 'CN' WHEN '中国' THEN 'CN' WHEN '中国香港' THEN 'HK' WHEN '香港' THEN 'HK'
      WHEN '中国台湾' THEN 'TW' WHEN '台湾' THEN 'TW' WHEN '美国' THEN 'US' WHEN '日本' THEN 'JP'
      WHEN '韩国' THEN 'KR' WHEN '英国' THEN 'GB' WHEN '法国' THEN 'FR' WHEN '德国' THEN 'DE'
      WHEN '泰国' THEN 'TH' WHEN '印度' THEN 'IN' WHEN '加拿大' THEN 'CA' WHEN '澳大利亚' THEN 'AU'
      WHEN '西班牙' THEN 'ES' WHEN '意大利' THEN 'IT' WHEN '俄罗斯' THEN 'RU'
      ELSE CASE upper(trim(value)) WHEN 'UK' THEN 'GB' ELSE upper(trim(value)) END END
$$;

CREATE OR REPLACE FUNCTION smart_network_name(value TEXT) RETURNS TEXT LANGUAGE SQL IMMUTABLE AS $$
    SELECT CASE lower(trim(value)) WHEN 'apple tv+' THEN 'apple tv' ELSE lower(trim(value)) END
$$;

CREATE OR REPLACE FUNCTION smart_country_values(value JSONB) RETURNS TEXT[] LANGUAGE SQL IMMUTABLE AS $$
    WITH codes AS (SELECT smart_country_code(v) AS code FROM unnest(smart_texts(value)) v),
    labels(code,name) AS (VALUES ('CN','中国大陆'),('CN','中国'),('HK','中国香港'),('HK','香港'),
      ('TW','中国台湾'),('TW','台湾'),('US','美国'),('JP','日本'),('KR','韩国'),('GB','英国'),
      ('FR','法国'),('DE','德国'),('TH','泰国'),('IN','印度'),('CA','加拿大'),('AU','澳大利亚'),
      ('ES','西班牙'),('IT','意大利'),('RU','俄罗斯'))
    SELECT COALESCE(array_agg(DISTINCT v),'{}'::text[]) FROM (
      SELECT code AS v FROM codes UNION SELECT name FROM labels JOIN codes USING(code)
    ) all_values
$$;

CREATE OR REPLACE FUNCTION smart_network_values(value JSONB) RETURNS TEXT[] LANGUAGE SQL IMMUTABLE AS $$
    SELECT COALESCE(array_agg(DISTINCT v),'{}'::text[]) FROM (
      SELECT unnest(smart_texts(value)) AS v
      UNION SELECT unnest(ARRAY['Apple TV','Apple TV+']) WHERE EXISTS (
        SELECT 1 FROM unnest(smart_texts(value)) n WHERE smart_network_name(n)='apple tv'
      )
    ) all_values
$$;

CREATE OR REPLACE FUNCTION smart_ints(value JSONB) RETURNS INTEGER[] LANGUAGE SQL IMMUTABLE AS $$
    SELECT COALESCE(array_agg(DISTINCT v::int), '{}'::int[])
    FROM jsonb_array_elements_text(
        CASE WHEN jsonb_typeof(value) = 'array' THEN value ELSE '[]'::jsonb END
    ) v
    WHERE v ~ '^-?[0-9]+$'
$$;

CREATE OR REPLACE FUNCTION smart_obj_int_ids(value JSONB) RETURNS INTEGER[] LANGUAGE SQL IMMUTABLE AS $$
    SELECT COALESCE(array_agg(DISTINCT (v->>'id')::int), '{}'::int[])
    FROM jsonb_array_elements(
        CASE WHEN jsonb_typeof(value) = 'array' THEN value ELSE '[]'::jsonb END
    ) v
    WHERE jsonb_typeof(v) = 'object' AND (v->>'id') ~ '^-?[0-9]+$'
$$;

CREATE OR REPLACE FUNCTION sync_media_work_flat_metadata() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE
    meta JSONB := CASE
        WHEN jsonb_typeof(NEW.tmdb_metadata) = 'object' THEN NEW.tmdb_metadata
        ELSE '{}'::jsonb
    END;
BEGIN
    WITH digital AS (
        SELECT COALESCE(
            (
                SELECT array_agg(DISTINCT btrim(s->>'date'))
                FROM jsonb_array_elements(
                    CASE
                        WHEN jsonb_typeof(meta->'release_stages') = 'array' THEN meta->'release_stages'
                        ELSE '[]'::jsonb
                    END
                ) s
                WHERE jsonb_typeof(s) = 'object'
                  AND (s->>'type') ~ '^-?[0-9]+$'
                  AND (s->>'type')::int = 4
                  AND NULLIF(btrim(s->>'date'), '') IS NOT NULL
            ),
            '{}'::text[]
        ) AS dates
    )
    UPDATE media_works w
    SET
        original_language = NULLIF(btrim(meta->>'original_language'), ''),
        tmdb_status = NULLIF(btrim(meta->>'status'), ''),
        tv_type = NULLIF(btrim(meta->>'tv_type'), ''),
        vote_count = CASE
            WHEN (meta->>'vote_count') ~ '^-?[0-9]+$' THEN (meta->>'vote_count')::int
            ELSE NULL
        END,
        popularity = CASE
            WHEN (meta->>'popularity') ~ '^-?[0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?$' THEN (meta->>'popularity')::float8
            ELSE NULL
        END,
        number_of_seasons = CASE
            WHEN (meta->>'number_of_seasons') ~ '^-?[0-9]+$' THEN (meta->>'number_of_seasons')::int
            ELSE NULL
        END,
        number_of_episodes = CASE
            WHEN (meta->>'number_of_episodes') ~ '^-?[0-9]+$' THEN (meta->>'number_of_episodes')::int
            ELSE NULL
        END,
        collection_id = CASE
            WHEN jsonb_typeof(meta->'collection') = 'object' AND (meta->'collection'->>'id') ~ '^-?[0-9]+$'
                THEN (meta->'collection'->>'id')::int
            ELSE NULL
        END,
        last_air_date = NULLIF(btrim(meta->>'last_air_date'), ''),
        next_air_date = CASE
            WHEN jsonb_typeof(meta->'next_episode_to_air') = 'object'
                THEN NULLIF(btrim(meta->'next_episode_to_air'->>'air_date'), '')
            ELSE NULL
        END,
        genre_ids = smart_ints(meta->'genre_ids'),
        network_ids = smart_obj_int_ids(meta->'networks'),
        company_ids = smart_obj_int_ids(meta->'production_companies'),
        runtimes = CASE
            WHEN w.media_type = 'movie' THEN
                CASE
                    WHEN (meta->>'runtime') ~ '^[0-9]+$' AND (meta->>'runtime')::int > 0
                        THEN ARRAY[(meta->>'runtime')::int]
                    ELSE '{}'::int[]
                END
            ELSE
                COALESCE(
                    (
                        SELECT array_agg(DISTINCT v::int)
                        FROM jsonb_array_elements_text(
                            CASE
                                WHEN jsonb_typeof(meta->'episode_run_time') = 'array' THEN meta->'episode_run_time'
                                ELSE '[]'::jsonb
                            END
                        ) v
                        WHERE v ~ '^[0-9]+$' AND v::int > 0
                    ),
                    '{}'::int[]
                )
        END,
        spoken_languages = COALESCE(
            (
                SELECT array_agg(DISTINCT v)
                FROM jsonb_array_elements_text(
                    CASE
                        WHEN jsonb_typeof(meta->'spoken_language_codes') = 'array' THEN meta->'spoken_language_codes'
                        ELSE '[]'::jsonb
                    END
                ) v
                WHERE btrim(v) <> ''
            ),
            '{}'::text[]
        ),
        keyword_ids = smart_obj_int_ids(meta->'keyword_items'),
        director_ids = smart_obj_int_ids(meta->'directors'),
        person_ids = smart_obj_int_ids(
            (CASE WHEN jsonb_typeof(meta->'directors') = 'array' THEN meta->'directors' ELSE '[]'::jsonb END)
            ||
            (CASE WHEN jsonb_typeof(meta->'cast') = 'array' THEN meta->'cast' ELSE '[]'::jsonb END)
        ),
        watch_provider_ids = smart_obj_int_ids(meta->'watch_providers'),
        certification_ratings = COALESCE(
            (
                SELECT array_agg(DISTINCT c->>'rating')
                FROM jsonb_array_elements(
                    CASE
                        WHEN jsonb_typeof(meta->'certifications') = 'array' THEN meta->'certifications'
                        ELSE '[]'::jsonb
                    END
                ) c
                WHERE jsonb_typeof(c) = 'object' AND NULLIF(btrim(c->>'rating'), '') IS NOT NULL
            ),
            '{}'::text[]
        ),
        digital_release_dates = digital.dates,
        latest_digital_release = (SELECT MAX(d) FROM unnest(digital.dates) d)
    FROM digital
    WHERE w.id = NEW.work_id;

    RETURN NULL;
END;
$$;

CREATE TRIGGER trg_media_work_details_sync_flat_metadata
    AFTER INSERT OR UPDATE OF tmdb_metadata ON media_work_details
    FOR EACH ROW
    EXECUTE FUNCTION sync_media_work_flat_metadata();

CREATE OR REPLACE FUNCTION smart_version_tags(raw TEXT) RETURNS TEXT[] LANGUAGE SQL IMMUTABLE AS $$
    SELECT CASE
        WHEN raw IS NULL OR btrim(raw) = '' THEN '{}'::text[]
        ELSE regexp_split_to_array(btrim(raw), '\s*·\s*')
    END
$$;

-- 目录文件数包含被忽略的目录，作品和全局统计只计入未忽略的目录。
CREATE FUNCTION refresh_stats_snapshot() RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    -- 先锁定快照行，再读取聚合值，确保等待锁的事务读取最新统计。
    PERFORM id FROM stats_snapshot WHERE id = 1 FOR UPDATE;

    WITH folder_stats AS (
        SELECT COALESCE(SUM(file_count) FILTER (WHERE NOT is_ignored), 0) AS total_files,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'verified') AS verified,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'local_verified') AS local_verified,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'pending') AS pending,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'conflict') AS conflict,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'failed') AS failed,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'no_match') AS no_match,
               COUNT(*) FILTER (WHERE is_ignored) AS ignored
        FROM sync_folders
    ), categories AS (
        SELECT category, COUNT(*) AS work_count
        FROM media_works
        WHERE active_folder_count > 0
        GROUP BY category
    ), work_stats AS (
        SELECT COALESCE(SUM(work_count), 0)::bigint AS total_works,
               COALESCE(jsonb_object_agg(category, work_count), '{}') AS category_counts
        FROM categories
    )
    UPDATE stats_snapshot
    SET total_works = w.total_works,
        total_files = f.total_files,
        verified_folders = f.verified,
        local_verified_folders = f.local_verified,
        pending_folders = f.pending,
        conflict_folders = f.conflict,
        failed_folders = f.failed,
        no_match_folders = f.no_match,
        ignored_folders = f.ignored,
        category_counts = w.category_counts,
        updated_at = clock_timestamp()
    FROM folder_stats f CROSS JOIN work_stats w
    WHERE id = 1;
END;
$$;

CREATE FUNCTION repair_all_counts_and_snapshot() RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(728314);

    WITH file_counts AS (
        SELECT folder_id, COUNT(*)::int AS file_count
        FROM sync_files
        GROUP BY folder_id
    ), folder_counts AS (
        SELECT f.id, COALESCE(c.file_count, 0) AS file_count
        FROM sync_folders f
        LEFT JOIN file_counts c ON c.folder_id = f.id
    )
    UPDATE sync_folders f
    SET file_count = c.file_count
    FROM folder_counts c
    WHERE f.id = c.id AND f.file_count IS DISTINCT FROM c.file_count;

    WITH work_folders AS (
        SELECT work_id, COUNT(*)::int AS folder_count, SUM(file_count)::int AS file_count
        FROM sync_folders
        WHERE NOT is_ignored AND work_id IS NOT NULL
        GROUP BY work_id
    ), work_versions AS (
        SELECT f.work_id, bit_or(sf.version_flags) AS version_flags
        FROM sync_folders f
        JOIN sync_files sf ON sf.folder_id = f.id
        WHERE NOT f.is_ignored AND f.work_id IS NOT NULL
        GROUP BY f.work_id
    ), work_counts AS (
        SELECT w.id, COALESCE(f.folder_count, 0) AS folder_count,
               COALESCE(f.file_count, 0) AS file_count,
               COALESCE(v.version_flags, 0) AS version_flags
        FROM media_works w
        LEFT JOIN work_folders f ON f.work_id = w.id
        LEFT JOIN work_versions v ON v.work_id = w.id
    )
    UPDATE media_works w
    SET active_folder_count = c.folder_count,
        active_file_count = c.file_count,
        version_flags = c.version_flags
    FROM work_counts c
    WHERE w.id = c.id
      AND (w.active_folder_count, w.active_file_count, w.version_flags)
          IS DISTINCT FROM (c.folder_count, c.file_count, c.version_flags);

    PERFORM refresh_stats_snapshot();
END;
$$;
