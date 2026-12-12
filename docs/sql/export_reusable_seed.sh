#!/usr/bin/env bash
# ==============================================================================
# RX-Emby 删库重装前：无损导出「可复用权威元数据 + 用户配置 + 播放进度」
#
# 设计目标：
#   1. 保留所有非 local 的 media_works / media_work_details / work_seasons / work_episodes，
#      重装后无需重复调用数万次 TMDB 详情与分集 API；
#   2. 仅保留 recognition_cache 中的 manual_override（人工纠错），丢弃历史 no_match / path_snapshot；
#      使用显式列名 COPY，确保 001 旧库与 002 新库（新增 payload 列）100% 兼容；
#   3. 保留 users / play_histories / user_favorites / user_hidden_views / virtual_libraries /
#      user_display_preferences / playlists / playlist_items / collections / collection_items /
#      system_configs / image_cache_index；
#   4. 彻底丢弃旧 sync_folders / sync_dirs / sync_files 及 sync.last_file_hash / sync.last_etag，
#      确保新库启动后按新版规则重新全量同步 strm.txt 并直接复用历史 TMDB 元数据；
#   5. 导入后自动清零活跃计数、刷新统计快照并重置全部自增序列。
#
# 用法：
#   导出：bash docs/sql/export_reusable_seed.sh [output.sql]
#   导入（先重建空库、启动新版 rx-emby 完成自动迁移、停掉 rx-emby 后执行）：
#         docker exec -i rx-emby-pg psql -U media_admin -d xiaoya_media -v ON_ERROR_STOP=1 < rx_emby_seed.sql
# ==============================================================================
set -euo pipefail

CONTAINER="${PG_CONTAINER:-rx-emby-pg}"
PG_USER="${PG_USER:-media_admin}"
PG_DB="${PG_DB:-xiaoya_media}"
OUT_FILE="${1:-rx_emby_seed.sql}"

echo "[1/3] 正在从容器 ${CONTAINER} (${PG_DB}) 导出可复用元数据与用户状态 -> ${OUT_FILE} ..."

{
  echo "-- RX-Emby reusable metadata & user state seed"
  echo "-- Generated at: $(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  echo "BEGIN;"
  echo "SET session_replication_role = 'replica';"
  echo ""
  echo "-- 清理新库首次启动生成的默认 system_configs，确保旧配置完整恢复（新增配置键会在重启后自动补齐）"
  echo "DELETE FROM system_configs;"
  echo ""

  # 1. 导出基础配置、账号、智能视图、片单/合集与图片缓存索引
  docker exec -i "${CONTAINER}" pg_dump -U "${PG_USER}" -d "${PG_DB}" \
    --data-only --inserts --on-conflict-do-nothing --no-owner --no-privileges \
    -t system_configs \
    -t users \
    -t virtual_libraries \
    -t user_hidden_views \
    -t user_display_preferences \
    -t image_cache_index \
    -t playlists \
    -t playlist_items \
    -t collections \
    -t collection_items

  echo ""
  echo "-- 恢复被 pg_dump 清空的 search_path（pg_dump 会执行 set_config('search_path', '', false)）"
  echo "SET search_path TO public;"
  echo ""
  echo "-- 清除旧同步游标，确保重建空库后立刻按新规则全量同步一次 strm.txt"
  echo "DELETE FROM system_configs WHERE config_key IN ('sync.last_file_hash', 'sync.last_etag');"
  echo ""
  echo "-- 2. 导出非 local 权威 media_works（跳过历史 local 占位项）及关联详情/季/分集"
} > "${OUT_FILE}"

# 过滤表使用临时表 + \copy 导出，体积小、导入快且保留原始 ID
docker exec -i "${CONTAINER}" psql -U "${PG_USER}" -d "${PG_DB}" -v ON_ERROR_STOP=1 -q <<'SQL' >> "${OUT_FILE}"
CREATE TEMP TABLE _seed_works AS
SELECT * FROM media_works WHERE metadata_source <> 'local';
UPDATE _seed_works SET active_folder_count = 0, active_file_count = 0;

CREATE TEMP TABLE _seed_work_details AS
SELECT d.* FROM media_work_details d JOIN _seed_works w ON w.id = d.work_id;

CREATE TEMP TABLE _seed_work_seasons AS
SELECT s.* FROM work_seasons s JOIN _seed_works w ON w.id = s.work_id;

CREATE TEMP TABLE _seed_work_episodes AS
SELECT e.* FROM work_episodes e JOIN _seed_works w ON w.id = e.work_id;

-- 显式列清单，兼容 001 旧库与 002 新库（002 新增 payload JSONB 列）
CREATE TEMP TABLE _seed_manual_cache AS
SELECT
    rc.id, rc.work_id, rc.updated_at, rc.year, rc.tmdb_id,
    rc.season_override, rc.episode_offset, rc.cache_kind,
    rc.lookup_key, rc.media_type, rc.metadata_source, rc.external_id
FROM recognition_cache rc
WHERE rc.cache_kind = 'manual_override'
  AND (rc.work_id IS NULL OR EXISTS (SELECT 1 FROM _seed_works w WHERE w.id = rc.work_id));

CREATE TEMP TABLE _seed_play_histories AS
SELECT h.* FROM play_histories h
WHERE h.work_id IS NULL OR EXISTS (SELECT 1 FROM _seed_works w WHERE w.id = h.work_id);

CREATE TEMP TABLE _seed_user_favorites AS
SELECT f.* FROM user_favorites f
WHERE f.work_id IS NULL OR EXISTS (SELECT 1 FROM _seed_works w WHERE w.id = f.work_id);

\echo 'COPY media_works FROM stdin;'
\copy _seed_works TO stdout
\echo '\\.'

\echo 'COPY media_work_details FROM stdin;'
\copy _seed_work_details TO stdout
\echo '\\.'

\echo 'COPY work_seasons FROM stdin;'
\copy _seed_work_seasons TO stdout
\echo '\\.'

\echo 'COPY work_episodes FROM stdin;'
\copy _seed_work_episodes TO stdout
\echo '\\.'

\echo 'COPY recognition_cache (id, work_id, updated_at, year, tmdb_id, season_override, episode_offset, cache_kind, lookup_key, media_type, metadata_source, external_id) FROM stdin;'
\copy _seed_manual_cache TO stdout
\echo '\\.'

\echo 'COPY play_histories FROM stdin;'
\copy _seed_play_histories TO stdout
\echo '\\.'

\echo 'COPY user_favorites FROM stdin;'
\copy _seed_user_favorites TO stdout
\echo '\\.'
SQL

cat <<'SQL' >> "${OUT_FILE}"

-- 3. 恢复外键触发器并同步全部自增序列
SET session_replication_role = 'origin';

SELECT setval('media_works_id_seq', COALESCE((SELECT MAX(id) FROM media_works), 1), true);
SELECT setval('work_seasons_id_seq', COALESCE((SELECT MAX(id) FROM work_seasons), 1), true);
SELECT setval('work_episodes_id_seq', COALESCE((SELECT MAX(id) FROM work_episodes), 1), true);
SELECT setval('recognition_cache_id_seq', COALESCE((SELECT MAX(id) FROM recognition_cache), 1), true);
SELECT setval('virtual_libraries_id_seq', COALESCE((SELECT MAX(id) FROM virtual_libraries), 1), true);
SELECT setval('user_display_preferences_id_seq', COALESCE((SELECT MAX(id) FROM user_display_preferences), 1), true);
SELECT setval('play_histories_id_seq', COALESCE((SELECT MAX(id) FROM play_histories), 1), true);
SELECT setval('user_favorites_id_seq', COALESCE((SELECT MAX(id) FROM user_favorites), 1), true);
SELECT setval('playlists_id_seq', COALESCE((SELECT MAX(id) FROM playlists), 1), true);
SELECT setval('playlist_items_id_seq', COALESCE((SELECT MAX(id) FROM playlist_items), 1), true);
SELECT setval('collections_id_seq', COALESCE((SELECT MAX(id) FROM collections), 1), true);
SELECT setval('collection_items_id_seq', COALESCE((SELECT MAX(id) FROM collection_items), 1), true);

SELECT refresh_stats_snapshot();

COMMIT;
ANALYZE media_works, media_work_details, work_seasons, work_episodes, recognition_cache;
SQL

echo "[2/3] 导出完成：$(ls -lh "${OUT_FILE}" | awk '{print $5, $9}')"
echo "[3/3] 删库重建并完成新版迁移后，停掉 rx-emby 执行以下命令导入："
echo "      docker exec -i ${CONTAINER} psql -U ${PG_USER} -d ${PG_DB} -v ON_ERROR_STOP=1 < ${OUT_FILE}"
