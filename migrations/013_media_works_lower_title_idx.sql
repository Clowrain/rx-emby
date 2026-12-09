-- 013: 加速同步 local_links() 中按 (media_type, year, lower(title)/lower(original_title)) 的精确标题回链查询，
-- 避免每批未绑定文件反复按年份扫表回表导致 PG 高 CPU 与大盘读。

CREATE INDEX IF NOT EXISTS idx_media_works_type_year_lower_title
    ON media_works (media_type, year, lower(title));

CREATE INDEX IF NOT EXISTS idx_media_works_type_year_lower_orig_title
    ON media_works (media_type, year, lower(original_title))
    WHERE original_title IS NOT NULL;
