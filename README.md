# RX-Emby

基于 Rust（Axum + SQLx + PostgreSQL）与 Vue 3 构建的轻量级 Emby 协议媒体服务器。面向小雅 / AList 网盘资源，提供零落盘索引入库、302 直链转发、TMDB 元数据刮削、本地图片缓存与内置 Web 管理后台。

## 核心特性

- **零落盘媒体库同步**：直接解析 `strm.txt` 索引文件增量入库，自动清理失效片源，无需在本地挂载或生成大量 `.strm` 实体文件。
- **302 网盘直链转发**：自动对接 AList / 小雅获取播放直链并内存缓存复用；单集播放至 85% 时自动预热下一集直链，减少切集等待。
- **跨目录聚合并去重**：同部影视在不同网盘目录的多版本片源自动合并展示，按画质标签优先级排序。
- **TMDB 刮削与海报墙**：支持按需刮削或后台自动刮削，提供本地海报与剧照磁盘缓存（支持容量上限与自动清理）。
- **智能视图（Smart Views）**：按地区、播出平台、流派、评分与发行年份组合筛选规则，在客户端首页生成专属分类栏目。
- **多用户权限隔离**：支持为家庭成员配置独立账号、密码及可见媒体分类（例如儿童账号仅开放「动漫」「纪录片」），并可管理已登录客户端设备。

---

## 播放链路与开发红线（AI Agent / 维护必读）

> 本章描述的是**当前代码的真实链路**（`src/web/emby_api/*`、`src/alist/mod.rs`、`src/sync/*`）。修改播放、鉴权、换链、同步/刮削相关代码前必须先读本章；绕过本章契约的改动，结果基本都是「改完又不能播」。

### 1. 端到端播放链路总览

```mermaid
flowchart TD
    A["客户端进入详情页 / 分集列表"] -->|"spawn_prewarm_media_dirs"| B["AList /api/fs/list 目录寻址预热<br/>顺带回填 file_size_bytes"]
    A --> C["GET/POST /Items/{id}/PlaybackInfo<br/>或 /Users/{uid}/Items/{id}/PlaybackInfo"]
    C --> D["鉴权 resolve_valid_user_id_with_query<br/>EmbyQuery 归一化全部参数"]
    D --> E["组装 MediaSources<br/>src_{id} + 外挂字幕 Index=offset+2"]
    E --> F["Soft-Await ≤3.5s<br/>同时 tokio::spawn resolve_playback_url 抢跑"]
    F --> G["返回 PlaybackInfo<br/>MediaSources + PlaySessionId"]
    G --> H["播放器 HEAD /Videos/{id}/stream<br/>或 /Videos/{id}/{file}、/d/*alist_path"]
    H --> I["HEAD 快速路径：立刻 200 + Content-Length<br/>后台继续 prewarm 换链"]
    I --> J["播放器紧接着发 GET 同一路径"]
    J --> K["resolve_playback_url<br/>精确 UA 缓存 → 跨 UA 缓存 → path_hash 单飞锁"]
    K --> L["AList /d/ 多跳换链 + 内网熔断<br/>失败回退 /api/fs/get"]
    L --> M["302 Found + Cache-Control: no-store"]
    M --> N["播放器直连网盘 CDN 拉流（服务端不转发视频字节）"]
    N --> O["POST /Sessions/Playing/Progress"]
    O -->|"进度 ≥ 85%"| P["后台预热下一集 S{n}E{n+1}"]
    N --> Q["字幕 GET /Videos/{id}/src_{sid}/Subtitles/{index}/Stream.srt"]
    Q --> R["resolve_playback_url + 服务端代理<br/>srt 可按请求转 vtt"]
```

一句话概括：**详情页预热目录 → PlaybackInfo 软等 3.5s 抢跑换链 → HEAD 探测期间继续预热 → GET 直接吃锁后的缓存 → 302 交给播放器**。服务端**永不代理视频字节**，只代理字幕。

### 2. 核心路由与模块入口

| 路由 | 方法 | 位置（关键函数） | 说明 |
| :--- | :--- | :--- | :--- |
| `/emby/*` **与** `/*` 双前缀 | — | `src/web/emby_api/mod.rs` `router()` | `nest("/emby", core.clone()).merge(core)`，同一套路由挂两份 |
| `/Items/:item_id/PlaybackInfo`、`/Users/:user_id/Items/:item_id/PlaybackInfo` | GET / POST | `playback::get_playback_info` / `get_user_playback_info` | 组装 `MediaSources`，触发 3.5s Soft-Await 预热 |
| `/Videos/:item_id/stream`、`/Videos/:item_id/:file_name` | GET / HEAD | `playback::stream_video` / `stream_video_with_file` | HEAD 走快速响应，GET 走 302 |
| `/d/*alist_path` | GET / HEAD | `playback::stream_by_d_path` | 兼容 AList 逻辑路径直接播放，复算 `path_hash` 后换链 |
| `/Videos/:item_id/:media_source_id/Subtitles/:index/:stream_file`、`/Items/.../Subtitles/...`（含 `:start_position_ticks` 变体） | GET / HEAD | `subtitles::get_subtitle_stream` / `get_subtitle_stream_at` | 服务端代理字幕，支持 SRT→VTT |
| `/Sessions/Playing`、`/Sessions/Playing/Progress`、`/Sessions/Playing/Stopped` | POST | `sessions::session_playing/progress/stopped` | 进度落库、85% 预热下一集、90% 自动标记已看 |
| 参数提取 / 令牌提取 | — | `query::EmbyQuery`、`auth::extract_emby_token` | 大小写不敏感、token 别名去重、鉴权优先级 |

### 3. 开发与修改红线（改代码前逐条确认）

**红线 1｜双前缀与 URL 契约**
所有 Emby 路由只能挂进 `router()` 里的 `core`，由 `nest("/emby", core.clone()).merge(core)` 同时暴露 `/emby/...` 与 `/...`。播放/字幕的 `DeliveryUrl` 一律写相对路径 `/Videos/...`，禁止硬编码 `/emby` 前缀或绝对域名，也不要再加第二层 `nest` / `strip_prefix` 中间件。
*为什么*：Infuse/VidHub 常打 `/emby`，SenPlayer 等打根路径。*破坏后果*：只改一侧 → 一半客户端 404、播放地址 404。

**红线 2｜统一 `EmbyQuery` + 固定鉴权顺序**
Emby 侧一律用 `query::EmbyQuery<T>`（`use super::query::EmbyQuery as Query;`），不要换成 axum 原生 `Query<T>`。令牌提取顺序固定为：`x-emby-token` / `x-mediabrowser-token` → `authorization` / `x-emby-authorization`（`Token=` 字段或 `Bearer`）→ query `api_key`。播放与字幕必须走 `resolve_valid_user_id_with_query` + `ensure_media_accessible`。
*为什么*：客户端常同时带 `api_key=` 与 `X-Emby-Token=`，原生 `Query` 会 `duplicate field` 直接 400；空 `api_key` 会盖掉真实令牌。*破坏后果*：间歇性 400/401，表现为「有的客户端能播、有的不能」。

**红线 3｜`PlaybackInfo` 字段与字幕索引的对称性**
`playback::media_streams` 固定 Video `Index=0`、Audio `Index=1`，字幕从 `offset + 2` 起编号；`subtitles::subtitle_path` 必须保持 `index.checked_sub(2)` 反查。`DeliveryUrl` 必须是 `/Videos/{item_id}/src_{source_id}/Subtitles/{index}/Stream.{ext}?api_key=...`。
*为什么*：Emby 协议里字幕索引含前两条内置轨。*破坏后果*：字幕错位到别的集、字幕轨全空、切字幕 404。

**红线 4｜HEAD 快速路径 / `Content-Length` / Soft-Await / 单飞锁 / 跨 UA 缓存边界**
HEAD 必须**立即**返回 200 且（`file_size_bytes` 存在时）带 `Content-Length`，换链只能 `tokio::spawn` 到后台，绝不能在 HEAD 里同步 `await`。PlaybackInfo 的 `timeout(3500ms)` 软等待不得改成同步阻塞、也不得删掉后台 task。`resolve_playback_url` 的「精确 UA 缓存 → 跨 UA 缓存 → `alist_path_locks` 路径锁 → 锁后二次查缓存 → singleflight」顺序不可省略；精确缓存 key 必须是 `{path_hash}:{effective_ua}`，只有非 UA 绑定的 CDN 才允许写入 `alist_ua_agnostic_urls`（115 / 百度系强校验 UA，`is_ua_bound_cdn_url` 已排除）。
*为什么*：播放器内核普遍 10s 打不开就放弃；小雅冷资源首次转存要 8~15s。*破坏后果*：HEAD 阻塞导致流打开超时、115 直链跨 UA 播放 403、PlaybackInfo 与 stream 两个 UA 并发转存撞锁卡死。

**红线 5｜AList `/d/` 多跳熔断与 UA 透传**
`call_alist_d_redirect` 最多 5 跳；首试 10s、超时后服务端自动二次重试 12s；首跳 401/403 才降级为 HMAC 签名 `/d/`（`build_signed_d_url`，`expire=14400`）；`/d/` 内网跳建连失败必须写入 `alist_unreachable_hosts`（5 分钟熔断）并快速回退 `/api/fs/get`。所有 AList 请求都要透传播放器真实 `User-Agent`（并带 `Range: bytes=0-0`），`/api/fs/get` 同理。
*为什么*：小雅内网 `302` 会跳到 Docker 私有网段，跨网桥必然不可达；网盘 CDN 认 UA。*破坏后果*：每次播放死等 35s、CDN 403、跨网桥场景反复重试拖死播放器。

**红线 6｜数据面契约：`work_id` / 默认本地分类 / 截断禁删 / 物理路径一致性**
可播记录的唯一条件是 `f.work_id IS NOT NULL AND f.is_ignored = FALSE`；`/d/` 路由的 `canonicalize_alist_path` 必须与同步侧 `extract_clean_alist_path` 保持同一套归一化（`lossy_url_decode` → 剥离 `/d/` `/p/` → 逐段 `repair_if_mojibake` → 拒绝 `.`/`..`），并用同一个 `xxh3_64(alist_path)` 得到 `path_hash`。`SYNC_MAX_LINES_LIMIT` 触发截断时，`apply_sync_diff_mode` 必须跳过失效片源删除对账（`to_delete` 为空）。`scraper.auto_local_categories` 默认 `纪录片,综艺`，勿随意改默认值。
*为什么*：`path_hash` 是缓存与锁的唯一键，同步侧与播放侧算法不一致会永久 miss；截断后的索引不完整。*破坏后果*：换链 404 / 缓存永不命中、截断同步误删全库、纪录片与综艺刮削整体落空。

### 4. 播放故障快速排查对照表

| 症状 | 日志关键字 | 首要检查项 | 代码定位 |
| :--- | :--- | :--- | :--- |
| 详情页能打开，点播放一直转圈 | `[PlaybackInfo] item_id=... 返回 N 个源`、`[EMBY RESP] ... 耗时=` | PlaybackInfo 是否 200、耗时是否远超 3.5s | `playback.rs` `get_playback_info_inner` |
| 播放器报「无法连接 / 流打开超时」 | `[EMBY REQ] HEAD`、响应头是否有 `Content-Length` | HEAD 是否 200 且带长度；`sync_files.file_size_bytes` 是否为 NULL | `playback.rs` `head_stream_response_with_size` |
| 302 之后 CDN 返回 403/401 | `[DirectURL FETCH] source=`、`target_host=` | `source` 是 `d_302` 还是 `fs_get_raw_url`；UA 是否透传 | `alist/mod.rs` `resolve_playback_url` |
| 每次播放都重新换链、明显变慢 | `[DirectURL HIT]` / `[DirectURL UA-Agnostic HIT]` / `[DirectURL Post-Lock HIT]` 全部缺失 | 缓存 TTL（默认 600s）、每次请求 UA 是否都不同 | `alist/mod.rs` 缓存查找段 |
| 首次拉起卡死 10s 以上 | `[AList /d/ 冷启动首次 10s 超时]`、`[AList /d/ 超过最大跳转次数]` | `/d/` 跳数、转存耗时、熔断是否已写入 | `alist/mod.rs` `call_alist_d_redirect` |
| 局域网可播，外网/远程不行；直链是 192.168.x | `[DirectURL Internal]` | 最终直链 host 是否内网地址 | `alist/mod.rs` 内网直链检测 |
| `/d/` 链路整体失败 | `[AList /d/ 内网跳建连失败]`、`[AList /d/ 熔断跳过]`、`[AList /d/ 失败]` | Docker 是否 `network_mode: host`；是否已回退 `/api/fs/get` | `alist/mod.rs` 熔断段 |
| 字幕不显示 / 串到别的集 | 字幕路由 404、`[EMBY RESP] .../Subtitles/...` | `Index` 与 `offset+2` 是否对称、`stream_file` 扩展名是否匹配 | `playback.rs` `media_streams`、`subtitles.rs` `subtitle_path` |
| 全部接口 401 | 请求有 `[EMBY REQ]` 但响应 401 | 令牌头/参数、`EmbyQuery` 去重是否生效 | `auth.rs` `extract_emby_token`、`query.rs` `parse_emby_query` |
| 切下一集仍需重新等待 | 无 `[NextEpPrewarm]` | 进度是否真的 ≥85%、`RunTimeTicks` 是否为 0 | `sessions.rs` `session_progress` |
| 同步后片源大面积消失 | `安全熔断`、`SYNC_MAX_LINES_LIMIT` | 是否截断、待删比例是否 >15% | `sync/batch_db.rs` `apply_sync_diff_mode` |
| 片名/目录乱码导致匹配与换链失败 | `repair_if_mojibake` 相关路径 | 上游 `strm.txt` 编码是否为已知乱码族 | `sync/parser.rs` `extract_clean_alist_path`、`sync/recognizer/mojibake.rs` |

---

## Docker Compose 一键部署（推荐）

镜像由 GitHub Actions 自动构建并发布至 GHCR（支持 `linux/amd64` 与 `linux/arm64`）：

```text
ghcr.io/clowrain/rx-emby:latest
```

新版采用 **`.env` 单源配置**，无需再手动挂载 `config.toml`。

### 1. 准备目录与配置文件

```bash
mkdir -p rx-emby && cd rx-emby

# 下载编排文件与环境变量模板
curl -fsSL https://raw.githubusercontent.com/Clowrain/rx-emby/main/deploy/docker-compose.yml -o docker-compose.yml
curl -fsSL https://raw.githubusercontent.com/Clowrain/rx-emby/main/deploy/.env.example -o .env
```

### 2. 修改 `.env` 配置

编辑 `.env`，重点检查以下参数（其余参数保持默认即可）：

| 环境变量 | 说明 |
| :--- | :--- |
| `HTTP_PORT` | 服务监听端口（默认 `23486`，自动避开原版 Emby 的 `8096`） |
| `POSTGRES_PORT` | PostgreSQL 映射至宿主机 `127.0.0.1` 的端口（默认 `15432`，避开 NAS 系统自带的 `5432`） |
| `POSTGRES_PASSWORD` | **必填**。PostgreSQL 数据库密码，Compose 会自动将其拼装为 `DATABASE_URL` |
| `XIAOYA_DIR` | 宿主机小雅数据目录（只读挂载到容器 `/xiaoya-db`），用于直接读取本地 `strm.txt` |
| `STRM_TXT_SOURCE` | `strm.txt` 路径或远程 URL（配合 `XIAOYA_DIR` 挂载时默认 `/xiaoya-db/strm.txt`） |
| `ALIST_BASE_URL` / `ALIST_USERNAME` / `ALIST_PASSWORD` | 小雅或 AList 服务地址（如 `http://<NAS内网IP>:5678`，**勿填 Docker 容器名**）及登录凭据 |
| `ALIST_PATH_PREFIX` | 若小雅挂载在 AList 子目录下（如 `/xiaoya`），填写该前缀；根目录留空 |
| `TMDB_API_KEY` | TMDB v3 API Key（用于获取海报、简介、评分与分集信息） |
| `TMDB_PROXY_URL` | 访问 TMDB 所需的 HTTP / SOCKS5 代理地址（如 `http://127.0.0.1:7890` 或代理容器静态 IP，**勿填容器名**；直连留空） |
| `SCRAPER_AUTO_BACKGROUND` | 默认 `false`（打开详情或手动触发时按需刮削）；设为 `true` 则在后台持续刮削全库 |

> **配置优先级说明**：服务首次启动时会将环境变量中的运行参数写入数据库；之后在 Web 后台「系统设置」修改的内容会持久化在数据库中，优先于 `.env` 生效。

### 3. 启动服务

```bash
docker compose up -d
```

#### 网络说明（对接小雅必读）

- **为何默认使用 `network_mode: host`**：小雅容器在响应 `/d/...` 时，内部 Nginx 会返回 `302` 跳转到其默认 `bridge` 网卡的私有端口（例如 `http://172.17.0.2:45678/d/...`）。若 `rx-emby` 运行在独立的 Compose 自定义网桥中，会被 Docker 防火墙隔离导致建连超时。使用 `host` 网络（与小雅生态内的官方 Emby 容器一致）可直接毫秒级打通该链路，也无需额外配置外部代理网络。
- **端口防冲突**：`rx-emby` 默认监听 `HTTP_PORT=23486`（避免与原版 Emby `8096` 冲突），PostgreSQL 默认仅绑定 `127.0.0.1:15432`（不对外暴露，同时避免与飞牛等 NAS 系统自带的 `5432` 冲突）。
- **地址填写原则**：在 `host` 模式下无法使用 Docker 容器名 DNS，因此 `ALIST_BASE_URL` 请填写 NAS 静态局域网 IP（如 `http://192.168.1.10:5678`），`TMDB_PROXY_URL` 请填写宿主机代理端口（如 `http://127.0.0.1:7890`）或代理容器的固定 IP（如 `http://172.30.81.2:7899`）。
- **非 Linux / 无法使用 `host` 网络的环境**（如 macOS / Windows Docker Desktop）：可将 `rx-emby` 改回普通端口映射模式并将 `DATABASE_URL` 主机改为 `postgres`；若遇到跨网桥不可达的小雅内网跳转，服务端已内置 3 秒建连超时与 5 分钟自动熔断，会快速回退 `/api/fs/get`。

### 4. 访问后台与连接客户端

- **Web 管理后台**：浏览器访问 `http://<你的IP>:23486`（或你自定义的 `HTTP_PORT`），可使用「数据总览」「媒体库海报墙」「智能视图」「用户与活跃会话」「媒体同步与图片缓存」「系统设置」全部功能。
- **Emby 客户端连接**：在 **Infuse**、**VidHub**、**SenPlayer** 等客户端中添加 Emby 服务器：
  - 服务器地址：`http://<你的IP>:23486`
  - 默认管理员账号：`admin`（初始密码为空，留空即可登录；建议随后在 Web 后台「用户与活跃会话」中设置密码或创建家庭成员账号）

---

## 本地构建 Docker 镜像

如需基于本地源码自行构建镜像：

```bash
docker build -t rx-emby:local .
```

或使用 `deploy/docker-compose.yml` 时取消 `build:` 注释并运行：

```bash
docker compose -f deploy/docker-compose.yml up -d --build
```

---

## 本地开发运行

### 前置依赖

- Docker & Docker Compose（用于运行本地 PostgreSQL）
- Rust 工具链（`cargo`）
- Node.js 或 Bun（用于编译 `frontend/` 前端工程）

### 启动步骤

1. 启动本地 PostgreSQL：
   ```bash
   docker compose up -d
   ```
2. 准备本地配置（二选一）：
   - 复制配置模板到根目录：`cp deploy/config.example.toml config.toml`，并将 `database_url` 中的主机名改为 `127.0.0.1:5432`；
   - 或直接通过环境变量传入配置（缺失 `config.toml` 时会自动回退到内置默认值并读取环境变量覆盖）。
3. 编译前端并将静态产物内嵌至 Rust 服务端启动：
   ```bash
   ./run.sh
   ```
   若仅需编译不启动，可执行 `./run.sh --build-only`。
