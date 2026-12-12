# RX-Emby

面向小雅 / AList 网盘资源的 Emby 协议媒体服务器，基于 Rust（Axum + SQLx + PostgreSQL）和 Vue 3。直接读取 `strm.txt` 增量入库并返回 302 网盘直链，在 `deploy/docker-compose.yml` 默认配置下，服务端容器内存上限为 256 MB，PostgreSQL 为 1024 MB。

## 它做什么，以及刻意不做什么

- **做这些**：解析 `strm.txt` 增量入库、按 4 级识别漏斗匹配 TMDB 元数据、合并同片多版本片源、返回 302 网盘直链并代理外挂字幕、提供内置 Web 管理后台。
- **不做这些**：不做视频转码，不代理视频字节流，不在本地磁盘生成 `.strm` 文件。如果你的播放客户端依赖服务端硬解转码，请使用原版 Emby 或 Jellyfin。

## 核心能力

- **直接解析 `strm.txt`**：支持本地路径或远程 HTTP(S) `.txt`/`.zip`，按增量差异入库并清理失效片源，单次同步待删比例超过 15% 且超过 100 条时自动熔断中止删除。
- **4 级媒体识别漏斗**：
  1. **规则解析**：提取片名、年份、季集与画质版本分，并对目录输出解析置信度。
  2. **离线词典反向匹配**：基于 PostgreSQL 索引匹配预构建 IMDb / TMDB 标题词典包（默认自动从 GitHub Releases `catalog-latest` 拉取并按 ETag 更新，不常驻应用内存）。
  3. **可选 LLM 批量兜底**：对接 OpenAI 兼容网关（如 CPAMC），按紧凑 TSV 批量清洗长尾脏目录；结果永久缓存，仍须经 TMDB 校验后绑定。
  4. **独立「网盘目录」视图**：未匹配或非标准影视目录可归入预计算目录树，在 Emby 客户端按原目录层级浏览播放，不混入电影/剧集海报墙，并可在后台转正绑定 TMDB。
- **302 直链转发与续播预热**：直链按客户端 UA 隔离缓存，剧集播放至 85% 时预热下一集直链；支持外挂字幕服务端代理及 SRT 转 VTT。
- **智能视图与多用户**：按地区、平台、流派、评分与年份组合筛选自定义栏目；支持多账号登录、视图可见性配置与设备会话管理。

---

## Docker Compose 部署

容器镜像由 GitHub Actions 自动构建并发布至 GHCR（支持 `linux/amd64`、`linux/arm64`）：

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

| 环境变量 | 说明 |
| :--- | :--- |
| `HTTP_PORT` | 服务监听端口（默认 `23486`，避开原版 Emby 的 `8096`） |
| `POSTGRES_PORT` | PostgreSQL 绑定宿主机 `127.0.0.1` 的端口（默认 `15432`，避开 NAS 自带 `5432`） |
| `POSTGRES_PASSWORD` | **必填**。PostgreSQL 密码，Compose 自动拼装 `DATABASE_URL` |
| `XIAOYA_DIR` | 宿主机小雅数据目录（只读挂载到容器 `/xiaoya-db`） |
| `STRM_TXT_SOURCE` | `strm.txt` 路径或远程 URL（默认 `/xiaoya-db/strm.txt`） |
| `ALIST_BASE_URL` / `ALIST_USERNAME` / `ALIST_PASSWORD` | 小雅或 AList 地址（`host` 网络下填写 NAS 局域网 IP，如 `http://192.168.1.10:5678`）及凭据 |
| `ALIST_PATH_PREFIX` | 小雅挂载在 AList 子目录时填写该前缀（如 `/xiaoya`）；根目录留空 |
| `TMDB_API_KEY` | TMDB v3 API Key |
| `TMDB_PROXY_URL` | 访问 TMDB 与下载离线词典包所用的 HTTP / SOCKS5 代理（直连留空） |
| `SCRAPER_AUTO_BACKGROUND` | 默认 `false`（按需或手动刮削）；设为 `true` 时在后台持续刮削 |

> **配置优先级**：首次启动将 `.env` 运行参数写入数据库；之后在 Web 后台修改并保存的配置持久化在 `system_configs` 表中，优先于 `.env`。

### 3. 启动服务

```bash
docker compose up -d
```

#### 对接小雅的网络说明

- **`network_mode: host`**：小雅响应 `/d/...` 时常返回指向其默认 `bridge` 私有端口（如 `http://172.17.0.2:45678/d/...`）的 302。使用 `host` 网络可直接访问该内网地址。
- **地址写法**：`host` 模式下不能使用容器名 DNS，`ALIST_BASE_URL` 填 NAS 局域网 IP，`TMDB_PROXY_URL` 填宿主机 `127.0.0.1:<端口>` 或代理容器固定 IP。
- **非 Linux 环境（如 macOS / Windows Docker Desktop）**：改为端口映射并将 `DATABASE_URL` 主机改为 `postgres`；遇到跨网桥不可达的内网跳转时，服务端 3 秒建连超时并熔断 5 分钟，自动回退 `/api/fs/get`。

### 4. 初始化账号与连接客户端

- **Web 管理后台**：访问 `http://<你的IP>:23486`。首次打开时输入自定义用户名与非空密码即可创建管理员账号。
  - 侧边栏包含：**媒体库**（数据总览、海报墙、智能视图、库封面）、**入库与识别**（任务中心、识别与过滤）、**用户与播放**（实时会话、用户与设备）、**系统运维**（图片缓存、资源监控、系统设置）。
  - 在「识别与过滤 → 漏斗与网盘目录」可查看 4 级漏斗统计、手动同步离线词典包、对 LLM 做 10 条只读试跑，以及浏览「网盘目录」并将单个目录转正入海报墙。
- **Emby 客户端**：在 Infuse、VidHub、SenPlayer 等客户端填入 `http://<你的IP>:23486` 及账号密码。

---

## 历史库元数据复用与离线词典维护

- **删库重建复用历史 TMDB 元数据**：运行 `bash docs/sql/export_reusable_seed.sh reusable_seed.sql` 导出旧库非 `local` 作品、人工纠偏与用户配置；重建空库启动迁移后再导入 `reusable_seed.sql`，避免重复请求 TMDB API。
- **预构建离线词典包**：仓库工作流 `.github/workflows/build-catalog.yml` 每月自动构建 `catalog_titles.tsv.gz` 并发布到 `catalog-latest` Release（支持手动触发）。服务端默认自动下载并按 30 天周期检查更新；如需本地手工导入，可使用 `rx-emby import-catalog (--tmdb-movie | --tmdb-tv | --tsv) <path|->`。

---

## 本地构建与开发

### 构建 Docker 镜像

```bash
docker build -t rx-emby:local .
```

或取消 `deploy/docker-compose.yml` 中的 `build:` 注释后运行 `docker compose -f deploy/docker-compose.yml up -d --build`。

### 本地源码运行

前置依赖：Docker Compose（PostgreSQL）、Rust 工具链（`cargo`）、Node.js 或 Bun（构建 `frontend/`）。

1. 启动本地 PostgreSQL：`docker compose up -d`
2. 复制 `cp deploy/config.example.toml config.toml` 并将 `database_url` 改为 `127.0.0.1:5432`（或直接通过环境变量覆盖）。
3. 构建前端并启动后端：`./run.sh`（仅构建不启动：`./run.sh --build-only`）。

---

## 维护文档

- [播放链路与开发约束](docs/PLAYBACK-RULES.md)：播放路由、6 条链路契约、故障排查对照表与回归测试。
- [媒体识别、入库与刮削规则规范](docs/RECOGNIZER-RULES.md)：6 阶段解析流水线、4 级识别漏斗、逐模块护栏与回归测试。
- [AI Agent 开发指令](AGENTS.md)：仓库常用检查命令、文档索引与改动门禁。
