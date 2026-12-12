-- Tier 4「网盘目录」与海报墙统计严格隔离：总览作品数与分类分布不计入 category = '网盘目录' 的占位记录

CREATE OR REPLACE FUNCTION refresh_stats_snapshot() RETURNS void LANGUAGE plpgsql AS $$
BEGIN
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
