-- 独立持久化不可自动消解的互斥外部 ID 冲突状态，防止被其他 parse_reason / conflict_reason 覆盖后经 LLM 绕过。
ALTER TABLE sync_folders
    ADD COLUMN IF NOT EXISTS external_id_conflict BOOLEAN NOT NULL DEFAULT FALSE;

-- 回填历史上 parse_reason 已记录外部 ID 冲突的目录。
UPDATE sync_folders
SET external_id_conflict = TRUE
WHERE parse_reason IN ('同目录存在多个外部 ID', '目录与文件的外部 ID 冲突')
   OR (parse_reason = '索引路径与物理路径的年份或 ID 冲突' AND parsed_tmdb_id IS NULL AND parsed_imdb_id IS NULL);

-- 修复历史上未挂入网盘目录树却被标记为 match_tier = 4 的目录。
UPDATE sync_folders
SET match_tier = 0
WHERE match_tier = 4 AND work_id IS NULL;
