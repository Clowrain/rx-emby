-- 015: 将 media_works.tmdb_metadata 中的高频筛选/排序字段抽平为主表轻量标量与数组列，
-- 避免智能视图与列表页查询反复解压 PG TOAST 大 JSONB，并用紧凑的数组 GIN / B-Tree 索引替代无用的全量 JSONB GIN 索引。

ALTER TABLE media_works
    ADD COLUMN IF NOT EXISTS original_language VARCHAR(16),
    ADD COLUMN IF NOT EXISTS tmdb_status VARCHAR(32),
    ADD COLUMN IF NOT EXISTS tv_type VARCHAR(32),
    ADD COLUMN IF NOT EXISTS vote_count INTEGER,
    ADD COLUMN IF NOT EXISTS popularity DOUBLE PRECISION,
    ADD COLUMN IF NOT EXISTS number_of_seasons INTEGER,
    ADD COLUMN IF NOT EXISTS number_of_episodes INTEGER,
    ADD COLUMN IF NOT EXISTS collection_id INTEGER,
    ADD COLUMN IF NOT EXISTS last_air_date VARCHAR(32),
    ADD COLUMN IF NOT EXISTS next_air_date VARCHAR(32),
    ADD COLUMN IF NOT EXISTS genre_ids INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS network_ids INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS company_ids INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS runtimes INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS spoken_languages TEXT[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS keyword_ids INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS director_ids INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS person_ids INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS watch_provider_ids INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS certification_ratings TEXT[] NOT NULL DEFAULT '{}';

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

    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS trg_media_works_sync_flat_metadata ON media_works;
CREATE TRIGGER trg_media_works_sync_flat_metadata
    BEFORE INSERT OR UPDATE OF tmdb_metadata, media_type ON media_works
    FOR EACH ROW
    EXECUTE FUNCTION sync_media_work_flat_metadata();

-- 一次性回填历史已刮削作品的扁平列（不改写 TOAST 指针，仅更新主表行）
UPDATE media_works
SET tmdb_metadata = tmdb_metadata
WHERE tmdb_metadata <> '{}'::jsonb;

-- 释放无用的全量 JSONB GIN 索引（当前无任何查询使用 tmdb_metadata @>），换用紧凑的扁平列索引
DROP INDEX IF EXISTS idx_media_works_tmdb_metadata_gin;

CREATE INDEX IF NOT EXISTS idx_media_works_popularity_id
    ON media_works (popularity DESC NULLS LAST, id DESC);
CREATE INDEX IF NOT EXISTS idx_media_works_orig_lang
    ON media_works (original_language)
    WHERE original_language IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_media_works_collection_id
    ON media_works (collection_id)
    WHERE collection_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_media_works_genre_ids_gin
    ON media_works USING GIN (genre_ids);
CREATE INDEX IF NOT EXISTS idx_media_works_network_ids_gin
    ON media_works USING GIN (network_ids);
CREATE INDEX IF NOT EXISTS idx_media_works_company_ids_gin
    ON media_works USING GIN (company_ids);
CREATE INDEX IF NOT EXISTS idx_media_works_keyword_ids_gin
    ON media_works USING GIN (keyword_ids);
CREATE INDEX IF NOT EXISTS idx_media_works_person_ids_gin
    ON media_works USING GIN (person_ids);
CREATE INDEX IF NOT EXISTS idx_media_works_watch_provider_ids_gin
    ON media_works USING GIN (watch_provider_ids);
CREATE INDEX IF NOT EXISTS idx_media_works_cert_ratings_gin
    ON media_works USING GIN (certification_ratings);
