-- 4 级媒体识别漏斗增量结构（兼容既有数据库与删库重建）

-- 1. sync_folders 增加识别置信度与命中层级标记
ALTER TABLE sync_folders
    ADD COLUMN IF NOT EXISTS parse_confidence SMALLINT NOT NULL DEFAULT 2,
    ADD COLUMN IF NOT EXISTS match_tier SMALLINT NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_sync_folders_tier_state
    ON sync_folders (scrape_state, parse_confidence, match_tier)
    WHERE NOT is_ignored;

-- 2. recognition_cache 扩展 llm_parse 永久缓存与结构化 JSONB 载荷
ALTER TABLE recognition_cache
    DROP CONSTRAINT IF EXISTS recognition_cache_cache_kind_check,
    ADD CONSTRAINT recognition_cache_cache_kind_check
        CHECK (cache_kind IN ('title_match', 'no_match', 'manual_override', 'path_snapshot', 'llm_parse'));

ALTER TABLE recognition_cache
    ADD COLUMN IF NOT EXISTS payload JSONB;

-- 3. Tier 2 外部离线标准片名词典表（IMDb / TMDB 官方每日导出，零应用内存占用）
CREATE TABLE IF NOT EXISTS catalog_titles (
    id BIGSERIAL PRIMARY KEY,
    source TEXT NOT NULL,
    tmdb_id INTEGER,
    imdb_id TEXT,
    media_type TEXT NOT NULL,
    title TEXT NOT NULL,
    norm_title TEXT NOT NULL,
    char_len SMALLINT NOT NULL,
    year SMALLINT,
    popularity REAL NOT NULL DEFAULT 0,
    UNIQUE(source, media_type, norm_title, year)
);

CREATE INDEX IF NOT EXISTS idx_catalog_titles_exact
    ON catalog_titles (media_type, norm_title);
CREATE INDEX IF NOT EXISTS idx_catalog_titles_norm_trgm
    ON catalog_titles USING GIN (norm_title gin_trgm_ops);
CREATE INDEX IF NOT EXISTS idx_catalog_titles_len_pop
    ON catalog_titles (media_type, char_len DESC, popularity DESC);

-- 4. Tier 4 方案 4B 预计算物理目录树表（O(1) 分层查询，0 全盘扫描）
CREATE TABLE IF NOT EXISTS browse_nodes (
    node_id BIGINT PRIMARY KEY,
    parent_id BIGINT NOT NULL DEFAULT 0,
    node_kind SMALLINT NOT NULL, -- 0 = 虚拟物理子目录, 1 = 可播叶目录(关联 folder_id/work_id)
    name TEXT NOT NULL,
    full_path TEXT NOT NULL UNIQUE,
    folder_id BIGINT REFERENCES sync_folders(id) ON DELETE CASCADE,
    work_id BIGINT REFERENCES media_works(id) ON DELETE SET NULL,
    child_dir_count INT NOT NULL DEFAULT 0,
    file_count INT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_browse_nodes_parent
    ON browse_nodes (parent_id, node_kind ASC, name ASC);
CREATE INDEX IF NOT EXISTS idx_browse_nodes_folder
    ON browse_nodes (folder_id)
    WHERE folder_id IS NOT NULL;
