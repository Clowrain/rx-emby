# 开发约定

## 命令

| 用途 | 命令 |
| --- | --- |
| Workspace 编译检查 | `cargo check --workspace` |
| Workspace 静态检查 | `cargo clippy --workspace -- -D warnings` |
| Rust 文件长度检查 | `bash scripts/check_line_limits.sh` |
| 启动服务 | `cargo run --bin rx-emby -- serve` |
| 构建后台静态资源 | `cd frontend && npm run build` |

前端源码在 `frontend/`，构建产物在 `web_ui/`。`rx-server` 在编译时嵌入 `web_ui/`，首次编译前请先构建前端。

## 服务与存储

- `rx-server` 组装 Emby API、管理接口、小雅 Provider 和同步任务。默认二进制是 `rx-emby`，不带参数时启动服务。
- `rx-db` 使用 SQLite。应用数据写入 `data/app.db`，有 `data/catalog.db` 时以只读方式挂载离线标题库。
- `deploy/docker-compose.yml` 运行一个服务容器，内存上限 256M。`./data` 挂载到 `/app/data`，`./data/catalog.db` 可在启动前放入。
- 创建管理员时设置 `RX_EMBY_ADMIN_PASSWORD`，运行 `rx-emby create-admin <username>`。容器部署时用 `docker compose exec -e RX_EMBY_ADMIN_PASSWORD rx-emby /app/rx-emby create-admin <username>`，命令从当前环境传入密码。

## 代码门禁

- 每个新 Rust 文件最多 400 行。每个函数最多 80 行、7 个参数，认知复杂度最多 20。生产路径使用 `Result` 或 `Option` 处理失败，禁用 `.unwrap()`。
- 保留 Emby 的 `/emby/*` 和 `/*` 路由、`EmbyQuery`、非阻塞 HEAD、3.5 秒 Soft-Await、路径单飞锁、按 UA 隔离的 CDN 缓存及 `xxh3_64` 路径哈希。
- `catalog_titles` 只接收外部 IMDb 或 TMDB 数据。LLM 的匹配先经 TMDB 核实。目录树按已索引的 `parent_id` 查询。

## 参考文档

| 范围 | 文件 |
| --- | --- |
| Emby 播放路由、小雅换链、路径规范化 | [播放链路](docs/PLAYBACK-RULES.md) |
| 文件名识别、目录定性和匹配分层 | [识别规则](docs/RECOGNIZER-RULES.md) |
| Emby REST 协议，以 `crates/rx-emby-api/src/routes.rs` 为准 | [协议参考](docs/EMBY-REST-API-SPEC.md) |

文案直接交代行为、原因和条件，删掉套话和重复说明。注释解释代码无法说明的原因。
