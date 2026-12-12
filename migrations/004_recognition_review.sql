-- 保留路径解析阶段的冲突证据，供 LLM 复核。刮削状态变化会清空 conflict_reason。
ALTER TABLE sync_folders ADD COLUMN parse_reason TEXT;

-- 同名同年的不同作品须同时保留，避免导入时丢失消歧证据。
ALTER TABLE catalog_titles DROP CONSTRAINT catalog_titles_source_media_type_norm_title_year_key;
-- 旧约束允许重复导入无年份的同一词条，仅保留该作品热度最高的一条。
WITH copies AS (
    SELECT id, row_number() OVER (
        PARTITION BY source, media_type, norm_title, tmdb_id, imdb_id
        ORDER BY popularity DESC, id
    ) AS n
    FROM catalog_titles WHERE year IS NULL
)
DELETE FROM catalog_titles c USING copies WHERE c.id = copies.id AND copies.n > 1;

ALTER TABLE catalog_titles ADD CONSTRAINT catalog_titles_identity
    UNIQUE NULLS NOT DISTINCT (source, media_type, norm_title, year, tmdb_id, imdb_id);

-- 旧版会在读取 LLM 结果前重复拦截泛词目录，允许这些目录重新消费已有结果。
UPDATE sync_folders SET scrape_state = 'pending'
WHERE scrape_state = 'conflict' AND conflict_kind = 2 AND work_id IS NULL
  AND NOT is_locked AND NOT is_ignored;
