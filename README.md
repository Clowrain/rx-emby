# RX-Emby

面向小雅 / AList 与 115 网盘的 Emby 协议媒体服务器，基于 Rust（Axum + SQLite）和 Vue 3。单容器运行，无需 PostgreSQL 等外部数据库，`deploy/docker-compose.yml` 默认内存上限 256 MB。

> **项目状态**：`2.0` 版本活跃维护中。已从 0.x 单体 + PostgreSQL 架构迁移至 10-crate Workspace + 内嵌 SQLite，新增 115 直挂/无限空间、PanSou 聚合搜索、追剧订阅与 Telegram Bot 入库。

## 定位与取舍

- **适合的场景**：在 NAS 或轻量小主机上，把小雅 `strm.txt`、115 分享/磁力/ED2K 资源聚合成一个 Emby 服务端，给 Infuse、VidHub、SenPlayer 等客户端直链播放。
- **对比常见方案**：
  - 相对原版 Emby / Jellyfin + `.strm` 扫库：不在宿主机生成海量 `.strm` 文件，不常驻外部数据库，单容器即可在 256 MB 内存下运行。
  - 相对纯网盘挂载工具：内置分层片名识别、TMDB 元数据与外挂字幕代理，同片多版本自动归并，客户端直接按海报墙和自定义栏目浏览。
- **刻意不做的事**：不做视频转码，不代理视频字节流（仅返回 302 网盘直链并代理外挂字幕）。如果客户端依赖服务端硬解转码，请使用原版 Emby 或 Jellyfin。

---

## 快速开始（Docker Compose）

镜像由 GitHub Actions 自动构建并发布至 GHCR，支持 `linux/amd64` 与 `linux/arm64`：

```text
ghcr.io/clowrain/rx-emby:latest
```

### 1. 下载编排文件与环境变量模板

```bash
mkdir -p rx-emby && cd rx-emby
curl -fsSL https://raw.githubusercontent.com/Clowrain/rx-emby/main/deploy/docker-compose.yml -o docker-compose.yml
curl -fsSL https://raw.githubusercontent.com/Clowrain/rx-emby/main/deploy/.env.example -o .env
```

### 2. 编辑 `.env`

按你实际使用的片源填写对应分组，未使用的能力留空即可：

| 分组 | 环境变量 | 说明 |
| :--- | :--- | :--- |
| 基础服务 | `HTTP_PORT` | 监听端口，默认 `23486`（避开原版 Emby 的 `8096`） |
| 小雅 / AList | `XIAOYA_DIR` / `STRM_TXT_SOURCE` | 宿主机小雅目录（只读挂载到 `/xiaoya-db`）及 `strm.txt` 路径或 URL；`SYNC_INTERVAL_SEC=0` 可关闭定时同步 |
| 小雅 / AList | `ALIST_BASE_URL` / `ALIST_USERNAME` / `ALIST_PASSWORD` / `ALIST_OTP_SECRET` | 小雅或 AList 地址（`host` 网络下填宿主机局域网 IP，如 `http://192.168.1.10:5678`）及凭据；子目录挂载填 `ALIST_PATH_PREFIX` |
| 115 网盘（可选） | `P115_ENABLED` / `P115_COOKIE` / `P115_INBOX_CID` / `P115_TEMP_PLAY_CID` | 启用 115 导入与直链播放；`P115_INBOX_CID`（收件目录）与 `P115_TEMP_PLAY_CID`（播放周转目录）须为不同的目录 ID；可选 `P115_BROWSE_COOKIE` 单独用于浏览分享 |
| 发现与订阅（可选） | `PANSOU_BASE_URL` / `INGEST_PLUGIN_SEARCH_URLS` | 聚合搜索后端地址（如自建 PanSou）及逗号分隔的插件搜索 URL |
| Telegram（可选） | `TG_BOT_TOKEN` / `TG_ALLOWED_CHAT_IDS` / `TG_PROXY_URL` | Telegram Bot 长轮询入库凭据、允许发起入库的会话 ID 及代理地址，留空即关闭 |
| 海报与缓存 | `TMDB_PROXY_URL` / `IMAGE_CACHE_MAX_SIZE_MB` | 访问 TMDB 的 HTTP/SOCKS5 代理（直连留空）及本地图片缓存上限（默认 `20480` MB） |

> **可选离线片名库**：服务启动时自动创建 `./data/app.db`。如需加速离线片名匹配，可从 [catalog-latest Release](https://github.com/Clowrain/rx-emby/releases/tag/catalog-latest) 下载 `catalog.db.gz`，解压为 `./data/catalog.db` 后启动服务，程序会以只读方式自动挂载。

### 3. 启动容器并创建管理员

```bash
docker compose up -d

# 通过环境变量传入密码，创建首个管理员账号
RX_EMBY_ADMIN_PASSWORD='你的强密码' \
  docker compose exec -e RX_EMBY_ADMIN_PASSWORD rx-emby /app/rx-emby create-admin admin
```

### 4. 打开后台与连接客户端

- **Web 管理后台**：浏览器访问 `http://<你的IP>:23486`，使用刚才创建的管理员账号登录。界面收拢为 6 个工作台：
  1. **数据总览**：查看片库规模、实时播放与常用接入入口。
  2. **片库与栏目**：海报墙、自定义栏目与基础库封面设置。
  3. **片源接入**：`115 导入`、`发现与订阅`（PanSou 聚合搜索 / 追剧订阅 / TG 频道监听）与 `小雅同步`。
  4. **目录与识别**：来源目录过滤、自定义识别词、未归类目录浏览与识别规则测试。
  5. **用户与会话**：家庭成员账号权限、已登录设备与实时播放会话。
  6. **系统与维护**：系统设置、进程资源与 SQLite 存储监控、图片缓存清理。
- **Emby 客户端**：在 Infuse、VidHub、SenPlayer 等客户端填写 `http://<你的IP>:23486` 与账号密码即可播放。

### 对接小雅的网络说明

- `deploy/docker-compose.yml` 默认使用 `network_mode: host`。小雅响应 `/d/...` 时常 302 到 Docker 默认网桥的私有地址（如 `http://172.17.0.2:45678/d/...`），使用 `host` 网络可直接访问。
- `host` 模式下不使用容器名 DNS：`ALIST_BASE_URL`、`PANSOU_BASE_URL` 填宿主机局域网 IP，`TMDB_PROXY_URL` / `TG_PROXY_URL` 填宿主机或代理容器可达地址。
- 在 macOS / Windows Docker Desktop 等非 Linux 环境使用端口映射时，遇到跨网桥不可达的内网 302 跳转，服务端会在 3 秒建连超时后熔断该地址 5 分钟，并自动回退 `/api/fs/get`。

---

## 核心能力

- **多源片库接入**：
  - **小雅 / AList**：直接解析本地或远程 `strm.txt`，增量同步并清理失效片源；单次待删比例超过 15% 且超过 100 条时触发熔断，避免上游索引残缺导致误删。
  - **115 分享与无限空间**：支持直接挂 115 分享（零网盘空间占用，播放时按需临时周转并在过期后自动回收），也支持转存生成永久分享并在观察期复检无违规后自动删源。支持 115 分享、磁力与 ED2K 提交。
- **发现与自动入库**：内置聚合搜索（对接 PanSou 与搜索插件，30 秒超时并逐源返回错误状态）、定时追剧订阅，以及 Telegram Bot 私聊提交与频道自动入库。
- **分层媒体识别**：按文件名自动识别 → 只读离线片名库（`data/catalog.db`）反查 → 可选 OpenAI 兼容 LLM 辅助纠偏（所有外部匹配须经 TMDB 核验）→ 未归类目录树（Emby 客户端按原目录层级浏览播放，支持在后台手动绑定或转正）。
- **302 直链转发与续播预热**：支持 `/emby/*` 与 `/*` 双前缀路由、HEAD 非阻塞响应、PlaybackInfo 3.5 秒 Soft-Await 抢跑换链、路径单飞锁与按 UA 隔离的直链缓存；剧集播至 85% 时预热下一集直链，并代理外挂字幕（支持 SRT 转 VTT）。

---

## 仓库架构

项目采用 10-crate Rust Workspace，Emby 协议层与管理后台协议层均与数据库和网盘驱动解耦：

| Crate / 目录 | 职责 |
| :--- | :--- |
| `crates/rx-core` | 领域模型、配置加载、缓存原语与仓储 Trait 定义 |
| `crates/rx-provider` | 网盘播放与存储能力 Trait、注册表 |
| `crates/rx-provider-xiaoya` | 小雅 / AList `/d/` 多跳换链、签名回退、TOTP 与外挂字幕拉取 |
| `crates/rx-provider-p115` | 115 分享解析、直链播放周转、离线下载与观察期自动删源 |
| `crates/rx-db` | SQLite（`app.db` + 只读 `catalog.db`）迁移与仓储实现 |
| `crates/rx-recognizer` | 6 阶段文件名识别、乱码修复、目录定性与画质打分 |
| `crates/rx-emby-api` | 纯 Emby REST + WebSocket 协议层（零 `sqlx` / 驱动依赖） |
| `crates/rx-admin-api` | 纯管理后台 `/api/admin/*` 协议层（零 `sqlx` / 驱动依赖） |
| `crates/rx-ingest` | PanSou / 插件聚合搜索、追剧订阅与 Telegram Bot |
| `crates/rx-server` | 二进制入口 `rx-emby`，负责端口适配与后台任务装配 |
| `frontend/` | Vue 3 + Vite 管理后台源码，构建输出至 `web_ui/` 并编译期嵌入二进制 |

---

## 本地构建与开发

前置依赖：Rust 工具链（`1.94.1`）、Node.js 22+（或 Bun）。无需启动 PostgreSQL。

```bash
# 1. 构建前端静态资源（rx-server 编译期嵌入 web_ui/）
cd frontend && npm ci && npm run build && cd ..

# 2. 复制并按需修改本地配置（可选，环境变量优先级高于 config.toml）
cp deploy/config.example.toml config.toml

# 3. 启动服务（默认读取 ./data/app.db）
cargo run --bin rx-emby -- serve
```

也可直接运行 `./run.sh` 一键编译前端并启动后端（仅编译：`./run.sh --build-only`）。本地构建 Docker 镜像：

```bash
docker build -t rx-emby:local .
```

代码检查命令：

```bash
bash scripts/check_line_limits.sh
cargo check --workspace
cargo clippy --workspace -- -D warnings
```

---

## 维护文档

- [播放链路与开发约束](docs/PLAYBACK-RULES.md)：Emby 双前缀路由、小雅与 115 换链机制、路径规范化与故障排查表。
- [媒体识别与匹配规则](docs/RECOGNIZER-RULES.md)：6 阶段解析流水线、目录定性、分层匹配护栏与测试命令。
- [Emby REST 协议参考](docs/EMBY-REST-API-SPEC.md)：Emby 协议规范与 `crates/rx-emby-api` 路由实现对照。
- [开发约定（AGENTS.md）](AGENTS.md)：常用检查命令、代码门禁与仓库约定。

---

## 开源协议

本项目基于 [Apache-2.0](LICENSE) 协议开源。
