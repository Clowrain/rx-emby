ALTER TABLE recognition_cache
    DROP CONSTRAINT IF EXISTS recognition_cache_cache_kind_check,
    ADD CONSTRAINT recognition_cache_cache_kind_check
        CHECK (cache_kind IN ('title_match', 'no_match', 'manual_override', 'path_snapshot', 'llm_parse', 'dir_shape'));

ALTER TABLE sync_folders
    ADD COLUMN IF NOT EXISTS episodes_unresolved BOOLEAN NOT NULL DEFAULT FALSE;

CREATE INDEX IF NOT EXISTS idx_sync_folders_pending_classify
    ON sync_folders (scrape_priority ASC, id DESC)
    WHERE scrape_state = 'pending_classify' AND is_ignored = FALSE AND is_locked = FALSE;

CREATE OR REPLACE FUNCTION refresh_stats_snapshot() RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO stats_snapshot (id) VALUES (1) ON CONFLICT (id) DO NOTHING;
    PERFORM id FROM stats_snapshot WHERE id = 1 FOR UPDATE;

    WITH folder_stats AS (
        SELECT COALESCE(SUM(file_count) FILTER (WHERE NOT is_ignored), 0) AS total_files,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'verified') AS verified,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'local_verified') AS local_verified,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state IN ('pending', 'pending_classify')) AS pending,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'conflict') AS conflict,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'failed') AS failed,
               COUNT(*) FILTER (WHERE NOT is_ignored AND scrape_state = 'no_match') AS no_match,
               COUNT(*) FILTER (WHERE is_ignored) AS ignored
        FROM sync_folders
    ), categories AS (
        SELECT category, COUNT(*) AS work_count
        FROM media_works
        WHERE active_folder_count > 0
          AND category <> '网盘目录'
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

SELECT refresh_stats_snapshot();
