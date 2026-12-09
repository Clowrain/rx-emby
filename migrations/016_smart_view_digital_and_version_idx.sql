-- 016: 抽平电影数字上线日期（release_stages type=4）并为 sync_files.version_tag 建标签 GIN 索引，
-- 消除「近期数字上线电影」的 TOAST 解压和「4K/HDR/REMUX」智能视图的全表正则切分。

ALTER TABLE media_works
    ADD COLUMN IF NOT EXISTS latest_digital_release VARCHAR(32),
    ADD COLUMN IF NOT EXISTS digital_release_dates TEXT[] NOT NULL DEFAULT '{}';

CREATE OR REPLACE FUNCTION sync_media_work_flat_metadata() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE
    meta JSONB := CASE
        WHEN jsonb_typeof(NEW.tmdb_metadata) = 'object' THEN NEW.tmdb_metadata
        ELSE '{}'::jsonb
    END;
BEGIN
    NEW.original_language := NULLIF(btrim(meta->>'original_language'), '');
    NEW.tmdb_status := NULLIF(btrim(meta->>'status'), '');
    NEW.tv_type := NULLIF(btrim(meta->>'tv_type'), '');
    NEW.vote_count := CASE
        WHEN (meta->>'vote_count') ~ '^-?[0-9]+$' THEN (meta->>'vote_count')::int
        ELSE NULL
    END;
    NEW.popularity := CASE
        WHEN (meta->>'popularity') ~ '^-?[0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?$' THEN (meta->>'popularity')::float8
        ELSE NULL
    END;
    NEW.number_of_seasons := CASE
        WHEN (meta->>'number_of_seasons') ~ '^-?[0-9]+$' THEN (meta->>'number_of_seasons')::int
        ELSE NULL
    END;
    NEW.number_of_episodes := CASE
        WHEN (meta->>'number_of_episodes') ~ '^-?[0-9]+$' THEN (meta->>'number_of_episodes')::int
        ELSE NULL
    END;
    NEW.collection_id := CASE
        WHEN jsonb_typeof(meta->'collection') = 'object' AND (meta->'collection'->>'id') ~ '^-?[0-9]+$'
            THEN (meta->'collection'->>'id')::int
        ELSE NULL
    END;
    NEW.last_air_date := NULLIF(btrim(meta->>'last_air_date'), '');
    NEW.next_air_date := CASE
        WHEN jsonb_typeof(meta->'next_episode_to_air') = 'object'
            THEN NULLIF(btrim(meta->'next_episode_to_air'->>'air_date'), '')
        ELSE NULL
    END;

    NEW.genre_ids := smart_ints(meta->'genre_ids');
    NEW.network_ids := smart_obj_int_ids(meta->'networks');
    NEW.company_ids := smart_obj_int_ids(meta->'production_companies');
    NEW.runtimes := CASE
        WHEN NEW.media_type = 'movie' THEN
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
    END;
    NEW.spoken_languages := COALESCE(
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
    );
    NEW.keyword_ids := smart_obj_int_ids(meta->'keyword_items');
    NEW.director_ids := smart_obj_int_ids(meta->'directors');
    NEW.person_ids := smart_obj_int_ids(
        (CASE WHEN jsonb_typeof(meta->'directors') = 'array' THEN meta->'directors' ELSE '[]'::jsonb END)
        ||
        (CASE WHEN jsonb_typeof(meta->'cast') = 'array' THEN meta->'cast' ELSE '[]'::jsonb END)
    );
    NEW.watch_provider_ids := smart_obj_int_ids(meta->'watch_providers');
    NEW.certification_ratings := COALESCE(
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
    );
    NEW.digital_release_dates := COALESCE(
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
    );
    NEW.latest_digital_release := (
        SELECT MAX(d) FROM unnest(NEW.digital_release_dates) d
    );

    RETURN NEW;
END;
$$;

-- 仅回填存在 release_stages 数组的电影行，缩小写放大与迁移耗时
UPDATE media_works
SET tmdb_metadata = tmdb_metadata
WHERE media_type = 'movie'
  AND jsonb_typeof(tmdb_metadata->'release_stages') = 'array'
  AND jsonb_array_length(tmdb_metadata->'release_stages') > 0;

CREATE INDEX IF NOT EXISTS idx_media_works_latest_digital_release
    ON media_works (latest_digital_release DESC)
    WHERE media_type = 'movie' AND latest_digital_release IS NOT NULL;

CREATE OR REPLACE FUNCTION smart_version_tags(raw TEXT) RETURNS TEXT[] LANGUAGE SQL IMMUTABLE AS $$
    SELECT CASE
        WHEN raw IS NULL OR btrim(raw) = '' THEN '{}'::text[]
        ELSE regexp_split_to_array(btrim(raw), '\s*·\s*')
    END
$$;

CREATE INDEX IF NOT EXISTS idx_sync_files_version_tags_gin
    ON sync_files USING GIN (smart_version_tags(version_tag));
