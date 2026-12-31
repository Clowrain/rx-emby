# 开发约定

## 命令

| 用途 | 命令 |
| --- | --- |
| Workspace 编译检查 | `cargo check --workspace` |
| Workspace 静态检查 | `cargo clippy --workspace -- -D warnings` |
| Rust 文件长度检查 | `bash scripts/check_line_limits.sh` |
| 运行单元测试 | `cargo test --workspace` |
| 启动服务 | `cargo run --bin rx-emby -- serve` |
| 构建后台静态资源 | `cd frontend && npm run build` |

前端源码在 `frontend/`，构建产物在 `web_ui/`。`rx-server` 在编译时嵌入 `web_ui/`，首次编译前先构建前端。

## 架构与存储

- 10-crate Workspace：`rx-emby-api` 与 `rx-admin-api` 为纯 HTTP/WS 协议层，只依赖 `rx-core` 与 Web 协议库，禁止引入 `sqlx`、`rx-db`、网盘驱动或 `rx-ingest`。
- `crates/rx-server/src/adapters/` 负责将 `rx-db`、小雅/115 Provider 和 `rx-ingest` 适配到两个 API 端口；默认二进制 `rx-emby` 不带参数时启动服务。
- `rx-db` 使用 SQLite：应用数据写入 `data/app.db`，存在 `data/catalog.db` 时以只读方式挂载离线标题库。
- `deploy/docker-compose.yml` 是唯一编排文件，单容器内存上限 256M，`./data` 挂载到 `/app/data`。
- 创建管理员：`RX_EMBY_ADMIN_PASSWORD='<密码>' rx-emby create-admin <username>`（容器内加 `docker compose exec -e RX_EMBY_ADMIN_PASSWORD rx-emby /app/rx-emby create-admin <username>`）。
- 管理后台采用 6 工作台结构（`frontend/src/components/workspaces/`）：数据总览、片库与栏目、片源接入、目录与识别、用户与会话、系统与维护。

## 代码门禁

- 每个新 Rust 文件最多 400 行。每个函数最多 80 行、7 个参数，认知复杂度最多 20。生产路径用 `Result` 或 `Option` 处理失败，禁用 `.unwrap()`。
- 保留 Emby `/emby/*` 与 `/*` 双前缀路由、`EmbyQuery`、非阻塞 HEAD、3.5 秒 Soft-Await、路径单飞锁、按 UA 隔离的 CDN 缓存及 `xxh3_64` 路径哈希。
- 115 分享临时周转须持 `receive_lock` 串行操作，`P115_INBOX_CID` 与 `P115_TEMP_PLAY_CID` 不得相同；115 直链禁止写入跨 UA 缓存。
- `catalog_titles` 只接收外部 IMDb 或 TMDB 数据。LLM 匹配须经 TMDB 核实。目录树按已索引的 `parent_id` 查询。

## 参考文档

| 范围 | 文件 |
| --- | --- |
| Emby 播放路由、小雅与 115 换链、路径规范化 | [播放链路](docs/PLAYBACK-RULES.md) |
| 文件名识别、目录定性与分层匹配 | [识别规则](docs/RECOGNIZER-RULES.md) |
| Emby REST 协议与实现对照（以 `crates/rx-emby-api/src/routes.rs` 为准） | [协议参考](docs/EMBY-REST-API-SPEC.md) |

文案直接交代行为、原因和条件，删掉套话和重复说明。注释解释代码无法说明的原因。
