ALTER TABLE media_works
    ADD COLUMN metadata_source VARCHAR(16) NOT NULL DEFAULT 'tmdb',
    ADD COLUMN external_id VARCHAR(64);

CREATE UNIQUE INDEX idx_media_works_external_unique
    ON media_works(metadata_source, external_id) WHERE external_id IS NOT NULL;

ALTER TABLE sync_folders
    ADD COLUMN en_title VARCHAR(255),
    ADD COLUMN parsed_imdb_id VARCHAR(32),
    ADD COLUMN parse_version SMALLINT NOT NULL DEFAULT 0;

ALTER TABLE sync_files
    ADD COLUMN air_date VARCHAR(16),
    ADD COLUMN sub_title VARCHAR(255),
    ADD COLUMN is_special BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN manual_override BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE recognition_cache (
    id BIGSERIAL PRIMARY KEY,
    cache_kind VARCHAR(24) NOT NULL CHECK (cache_kind IN
        ('title_match', 'no_match', 'manual_override', 'path_snapshot')),
    lookup_key TEXT NOT NULL,
    media_type VARCHAR(16) NOT NULL DEFAULT '',
    year INTEGER,
    work_id BIGINT REFERENCES media_works(id) ON DELETE SET NULL,
    tmdb_id INTEGER,
    metadata_source VARCHAR(16),
    external_id VARCHAR(64),
    season_override INTEGER,
    episode_offset INTEGER,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE(cache_kind, lookup_key, media_type)
);
CREATE INDEX idx_recognition_cache_work ON recognition_cache(work_id);

DELETE FROM system_configs WHERE config_key IN ('sync.include_prefixes', 'sync.exclude_keywords');
