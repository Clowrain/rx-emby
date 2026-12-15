-- =============================================================================
-- RX-Emby 刮削准确性全场景只读巡检脚本（10 大场景）
-- 用法：docker exec -i rx-emby-pg psql -U media_admin -d xiaoya_media < docs/sql/scrape_audit.sql
-- =============================================================================

\echo '================ 场景 1: 疑似张冠李戴 / 串片（片名与绑定作品名相似度极低，Top 25） ================'
SELECT
    f.id AS folder_id,
    f.clean_title AS "解析中文名",
    COALESCE(f.en_title, '') AS "解析英文名",
    f.year AS "解析年",
    w.title AS "绑定作品名",
    COALESCE(w.original_title, '') AS "作品原名",
    w.year AS "作品年",
    w.tmdb_id,
    ROUND(GREATEST(
        similarity(f.clean_title, w.title),
        similarity(f.clean_title, COALESCE(w.original_title, '')),
        similarity(COALESCE(f.en_title, ''), COALESCE(w.original_title, '')),
        similarity(COALESCE(f.en_title, ''), w.title)
    )::numeric, 3) AS sim,
    LEFT(f.root_dir, 65) AS root_dir
FROM sync_folders f
JOIN media_works w ON w.id = f.work_id
WHERE f.is_ignored = FALSE
  AND f.is_locked = FALSE
  AND f.parsed_tmdb_id IS NULL
  AND length(f.clean_title) >= 2
  AND GREATEST(
        similarity(f.clean_title, w.title),
        similarity(f.clean_title, COALESCE(w.original_title, '')),
        similarity(COALESCE(f.en_title, ''), COALESCE(w.original_title, '')),
        similarity(COALESCE(f.en_title, ''), w.title)
      ) < 0.15
ORDER BY sim ASC, f.id DESC
LIMIT 25;

\echo '================ 场景 2: 同名跨年代翻拍错绑（年份相差 >= 2 年，Top 25） ================'
SELECT
    f.id AS folder_id,
    f.clean_title AS "解析名",
    f.year AS "解析年",
    w.title AS "绑定作品",
    w.year AS "作品年",
    ABS(f.year - w.year) AS "年差",
    w.tmdb_id,
    LEFT(f.root_dir, 65) AS root_dir
FROM sync_folders f
JOIN media_works w ON w.id = f.work_id
WHERE f.is_ignored = FALSE
  AND f.year IS NOT NULL
  AND w.year IS NOT NULL
  AND ABS(f.year - w.year) >= 2
ORDER BY ABS(f.year - w.year) DESC, f.id DESC
LIMIT 25;

\echo '================ 场景 3: 电影 / 剧集类型错配 ================'
SELECT
    '多集目录误绑movie' AS kind,
    f.id AS folder_id,
    f.clean_title,
    w.title AS work_title,
    w.media_type AS work_type,
    COUNT(DISTINCT (sf.season_number, sf.episode_number)) AS ep_cnt,
    LEFT(f.root_dir, 65) AS root_dir
FROM sync_folders f
JOIN media_works w ON w.id = f.work_id
JOIN sync_files sf ON sf.folder_id = f.id
WHERE f.is_ignored = FALSE AND w.media_type = 'movie'
GROUP BY f.id, f.clean_title, w.title, w.media_type, f.root_dir
HAVING COUNT(DISTINCT (sf.season_number, sf.episode_number)) >= 2
ORDER BY ep_cnt DESC
LIMIT 15;

\echo '================ 场景 4: 疑似黑洞归并（单作品绑定 >= 5 个不同片名的目录，Top 20） ================'
SELECT
    w.id AS work_id,
    w.title AS "作品名",
    w.media_type,
    w.tmdb_id,
    COUNT(DISTINCT f.clean_title) AS "不同解析片名数",
    COUNT(f.id) AS "绑定目录数",
    STRING_AGG(DISTINCT f.clean_title, ' | ') FILTER (WHERE f.clean_title <> w.title) AS "其他目录片名抽样"
FROM sync_folders f
JOIN media_works w ON w.id = f.work_id
WHERE f.is_ignored = FALSE
GROUP BY w.id, w.title, w.media_type, w.tmdb_id
HAVING COUNT(DISTINCT f.clean_title) >= 5
ORDER BY COUNT(DISTINCT f.clean_title) DESC
LIMIT 20;

\echo '================ 场景 5: 剧集集号越界（物理最大集号超出 TMDB 该季集数 >= 5，疑分季错位/绝对集数未偏移，Top 20） ================'
SELECT
    w.id AS work_id,
    w.title AS "剧名",
    sf.season_number AS "季",
    MAX(sf.episode_number) AS "物理最大集号",
    ws.episode_count AS "TMDB该季集数",
    COUNT(DISTINCT sf.episode_number) AS "物理总集数",
    w.tmdb_id
FROM sync_files sf
JOIN sync_folders f ON f.id = sf.folder_id
JOIN media_works w ON w.id = f.work_id
JOIN work_seasons ws ON ws.work_id = w.id AND ws.season_number = sf.season_number
WHERE f.is_ignored = FALSE
  AND w.media_type = 'tv'
  AND sf.season_number > 0
  AND ws.episode_count > 0
GROUP BY w.id, w.title, sf.season_number, ws.episode_count, w.tmdb_id
HAVING MAX(sf.episode_number) >= ws.episode_count + 5
ORDER BY (MAX(sf.episode_number) - ws.episode_count) DESC
LIMIT 20;

\echo '================ 场景 6: 同季同集叠入 >= 4 个不同文件名（疑集号漏提，Top 20） ================'
SELECT
    f.id AS folder_id,
    f.clean_title AS "剧名",
    sf.season_number AS "季",
    sf.episode_number AS "集",
    COUNT(DISTINCT sf.file_name) AS "不同文件数",
    LEFT(f.root_dir, 65) AS root_dir
FROM sync_files sf
JOIN sync_folders f ON f.id = sf.folder_id
WHERE f.is_ignored = FALSE
  AND f.inferred_media_type = 'tv'
GROUP BY f.id, f.clean_title, sf.season_number, sf.episode_number, f.root_dir
HAVING COUNT(DISTINCT sf.file_name) >= 4
ORDER BY COUNT(DISTINCT sf.file_name) DESC
LIMIT 20;

\echo '================ 场景 7: 特别篇 (Season 0) 对齐质量抽检（Top 15） ================'
SELECT
    w.id AS work_id,
    w.title AS "剧名",
    COUNT(sf.id) AS "S0文件数",
    COUNT(sf.id) FILTER (WHERE we.id IS NOT NULL) AS "已对齐分集元数据数",
    COUNT(DISTINCT sf.episode_number) AS "S0不同集号数"
FROM sync_files sf
JOIN sync_folders f ON f.id = sf.folder_id
JOIN media_works w ON w.id = f.work_id
LEFT JOIN work_episodes we
    ON we.work_id = w.id
   AND we.season_number = 0
   AND we.episode_number = sf.episode_number
WHERE f.is_ignored = FALSE AND sf.season_number = 0 AND w.media_type = 'tv'
GROUP BY w.id, w.title
ORDER BY COUNT(sf.id) DESC
LIMIT 15;

\echo '================ 场景 8: 豆瓣 & Bangumi 多源兜底刮削抽检（各前 15 条） ================'
(SELECT
    w.metadata_source AS "来源",
    w.external_id,
    w.title AS "刮削片名",
    w.year AS "年份",
    w.category AS "分类",
    f.clean_title AS "目录解析名"
 FROM media_works w
 JOIN sync_folders f ON f.work_id = w.id
 WHERE w.metadata_source = 'douban'
 LIMIT 15)
UNION ALL
(SELECT
    w.metadata_source AS "来源",
    w.external_id,
    w.title AS "刮削片名",
    w.year AS "年份",
    w.category AS "分类",
    f.clean_title AS "目录解析名"
 FROM media_works w
 JOIN sync_folders f ON f.work_id = w.id
 WHERE w.metadata_source = 'bangumi'
 LIMIT 15);

\echo '================ 场景 9: 残余疑似乱码路径/片名抽检（Top 20） ================'
SELECT
    id AS folder_id,
    scrape_state,
    clean_title,
    LEFT(root_dir, 80) AS root_dir
FROM sync_folders
WHERE clean_title ~ '[\u0400-\u04FF\uFF61-\uFF9F]'
   OR root_dir ~ '[\u0400-\u04FF\uFF61-\uFF9F]'
LIMIT 20;

\echo '================ 场景 10: 全部剩余 failed / conflict 目录明细 ================'
SELECT
    id AS folder_id,
    scrape_state,
    category,
    clean_title,
    year,
    LEFT(COALESCE(conflict_reason, parse_reason, ''), 60) AS reason,
    external_id_conflict,
    LEFT(root_dir, 70) AS root_dir
FROM sync_folders
WHERE scrape_state IN ('failed', 'conflict')
ORDER BY scrape_state, id DESC;
