-- 014: 为 play_histories 补齐 (user_id, tmdb_id) 部分索引，
-- 避免 Emby 列表页按 (work_id = ANY(...) OR tmdb_id = ANY(...)) 批量加载播放历史时退化为全表顺序扫描。

CREATE INDEX IF NOT EXISTS idx_play_histories_user_tmdb
    ON play_histories (user_id, tmdb_id)
    WHERE tmdb_id IS NOT NULL;
