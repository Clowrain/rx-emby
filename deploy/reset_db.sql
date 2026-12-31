-- rx-emby SQLite 应用库重置脚本（不可回滚，执行前先备份 data/app.db）
--
-- 推荐做法：停止服务后直接删除应用库文件，重启后由迁移自动重建。
--   docker compose stop rx-emby
--   rm -f data/app.db data/app.db-wal data/app.db-shm
--   docker compose up -d
-- data/catalog.db 为只读离线标题库，无需删除。
--
-- 如需保留原文件仅清空表结构，停服后执行：
--   sqlite3 data/app.db < deploy/reset_db.sql

PRAGMA foreign_keys = OFF;

DROP TABLE IF EXISTS browse_nodes;
DROP TABLE IF EXISTS stats_snapshot;
DROP TABLE IF EXISTS collection_items;
DROP TABLE IF EXISTS collections;
DROP TABLE IF EXISTS playlist_items;
DROP TABLE IF EXISTS playlists;
DROP TABLE IF EXISTS user_display_preferences;
DROP TABLE IF EXISTS resource_daily_stats;
DROP TABLE IF EXISTS sync_logs;
DROP TABLE IF EXISTS user_favorites;
DROP TABLE IF EXISTS play_histories;
DROP TABLE IF EXISTS user_hidden_views;
DROP TABLE IF EXISTS virtual_libraries;
DROP TABLE IF EXISTS image_cache_index;
DROP TABLE IF EXISTS recognition_cache;
DROP TABLE IF EXISTS sync_files;
DROP TABLE IF EXISTS sync_dirs;
DROP TABLE IF EXISTS sync_folders;
DROP TABLE IF EXISTS work_episodes;
DROP TABLE IF EXISTS work_seasons;
DROP TABLE IF EXISTS media_work_details;
DROP TABLE IF EXISTS media_works;
DROP TABLE IF EXISTS access_tokens;
DROP TABLE IF EXISTS users;
DROP TABLE IF EXISTS system_configs;
DROP TABLE IF EXISTS _sqlx_migrations;

PRAGMA foreign_keys = ON;
VACUUM;
