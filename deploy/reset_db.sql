-- ============================================================
-- rx-emby 一键删库重建脚本（仅清空 public schema，保留数据库与用户）
-- ============================================================
-- NAS 上执行顺序：
--   1) 停止应用容器（避免重建期间有连接/写入）：
--        docker compose stop rx-emby
--   2) 对目标库执行本脚本（会清空 pg_data 中所有业务表数据）：
--        docker compose exec -T postgres \
--          psql -U "${POSTGRES_USER:-media_admin}" -d "${POSTGRES_DB:-xiaoya_media}" \
--          -f /dev/stdin < deploy/reset_db.sql
--   3) 启动容器，应用启动时由 sqlx::migrate 自动执行全新 001_schema.sql：
--        docker compose up -d
-- 注意：本脚本不可回滚，执行前请确认已备份重要数据。
-- ============================================================

DROP SCHEMA public CASCADE;
CREATE SCHEMA public;
GRANT ALL ON SCHEMA public TO CURRENT_USER;