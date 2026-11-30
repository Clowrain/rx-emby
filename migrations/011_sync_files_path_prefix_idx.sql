-- 为 sync_files.alist_path 建立 text_pattern_ops 前缀索引，加速资源目录透视 LIKE '/prefix/%' 范围扫描
CREATE INDEX IF NOT EXISTS idx_sync_files_alist_path_prefix
    ON sync_files (alist_path text_pattern_ops);
