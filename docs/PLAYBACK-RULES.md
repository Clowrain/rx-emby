# RX-Emby 播放链路与开发约束

修改 `src/web/emby_api/`（路由、鉴权、参数解析、播放、字幕、会话）、`src/alist/mod.rs` 或同步路径归一化逻辑前，先核对本文档的链路契约与 6 条护栏。改动完成后执行文末对应单元测试，若路由、鉴权、缓存或路径契约发生变化，同步更新本文档。

---

## 一、端到端播放链路

```mermaid
flowchart TD
    A["客户端进入详情页 / 分集列表"] -->|"spawn_prewarm_media_dirs"| B["AList /api/fs/list 目录寻址预热<br/>回填 sync_files.file_size_bytes"]
    A --> C["GET/POST /Items/{id}/PlaybackInfo<br/>或 /Users/{uid}/Items/{id}/PlaybackInfo"]
    C --> D["resolve_valid_user_id_with_query 鉴权<br/>EmbyQuery 归一化查询参数"]
    D --> E["组装 MediaSources<br/>src_{id} + 外挂字幕 Index=offset+2"]
    E --> F["tokio::spawn resolve_playback_url 抢跑换链<br/>Soft-Await 最多 3.5s"]
    F --> G["返回 MediaSources + PlaySessionId"]
    G --> H["播放器发送 HEAD /Videos/{id}/stream<br/>或 /Videos/{id}/{file}、/d/*alist_path"]
    H --> I["HEAD 立即返回 200 + Content-Length<br/>后台异步触发 resolve_playback_url"]
    I --> J["播放器发送 GET 同一路径"]
    J --> K["resolve_playback_url<br/>精确 UA 缓存 -> 跨 UA 缓存 -> path_hash 单飞锁"]
    K --> L["AList /d/ 多跳换链 + 内网 5 分钟熔断<br/>失败回退 /api/fs/get"]
    L --> M["返回 302 Found + Cache-Control: no-store"]
    M --> N["播放器直连网盘 CDN 拉流（服务端不转发视频字节）"]
    N --> O["POST /Sessions/Playing/Progress"]
    O -->|"进度 >= 85%"| P["后台预热下一集 S{n}E{n+1}"]
    N --> Q["字幕 GET /Videos/{id}/src_{sid}/Subtitles/{index}/Stream.srt"]
    Q --> R["resolve_playback_url + 服务端代理<br/>支持 SRT 按请求转 VTT"]
```

核心路径：详情页预热目录，PlaybackInfo 软等 3.5s 抢跑换链，HEAD 探测期间继续后台预热，GET 复用路径锁后的缓存并返回 302。服务端不代理视频字节流，只代理外挂字幕。

---

## 二、核心路由与模块入口

| 路由 | 方法 | 代码入口 | 职责 |
| :--- | :--- | :--- | :--- |
| `/emby/*` 与 `/*` 双前缀 | - | `src/web/emby_api/mod.rs` `router()` | `nest("/emby", core.clone()).merge(core)`，同一套路由同时挂双前缀 |
| `/Users/:user_id/Views`、`/Users/:user_id/Items`、`/Items`（含 `lib_folders` / `bdir_<node_id>`） | GET | `views::get_user_views`、`items::list::list_browse_nodes_emby`、`items::detail` | 展示媒体库视图与 Tier 4「网盘目录」分层懒加载树（叶节点直接返回 `work_<id>`） |
| `/Users/:user_id/Configuration` | POST | `auth::post_user_configuration` | 本人或管理员按顶层字段合并用户配置 |
| `/Items/:item_id/Download`、`/Items/:item_id/File` | GET / HEAD | `playback::download_item` | 下载权限和片源归属校验，HEAD 后台预热，GET 返回 302 |
| `/Items/:item_id/PlaybackInfo`、`/Users/:user_id/Items/:item_id/PlaybackInfo` | GET / POST | `playback::get_playback_info` / `get_user_playback_info` | 组装 `MediaSources`，触发 3.5s Soft-Await 换链预热 |
| `/Videos/:item_id/stream`、`/Videos/:item_id/:file_name` | GET / HEAD | `playback::stream_video` / `stream_video_with_file` | HEAD 走快速响应并后台预热，GET 返回 302 直链 |
| `/d/*alist_path` | GET / HEAD | `playback::stream_by_d_path` | 按逻辑路径直接播放，校验索引与权限后换链 302 |
| `/Videos/:item_id/:media_source_id/Subtitles/:index/:stream_file`、`/Items/.../Subtitles/...`（含 `:start_position_ticks` 变体） | GET / HEAD | `subtitles::get_subtitle_stream` / `get_subtitle_stream_at` | 服务端代理外挂字幕，支持 SRT 转 VTT |
| `/Sessions/Playing`、`/Sessions/Playing/Progress`、`/Sessions/Playing/Stopped` | POST | `sessions::session_playing` / `session_progress` / `session_stopped` | 播放进度落库，85% 预热下一集，90% 自动标记已看 |
| 查询参数与令牌提取 | - | `query::EmbyQuery`、`auth::extract_emby_token` | 参数大小写不敏感、令牌别名去重、固定鉴权优先级 |

### 下载、用户配置与媒体库视图

- 下载与配置路由同时支持 `/emby` 前缀和根路径。下载 GET、HEAD 均使用 `EmbyQuery` 鉴权，无有效凭证返回 401，账号未开启 `can_download` 返回 403。片源必须关联作品且目录未被忽略，下载前必须通过 `ensure_media_accessible`。
- `work_<id>`、`media_<id>` 按作品寻址，`ep_<wid>_<s>_<e>` 限定作品和季集号，`src_<id>` 与纯数字按单文件寻址。`MediaSourceId` 可用 `src_<id>` 或数字，必须属于目标条目。电影和分集默认按播放优先级选源，电视剧整部未指定片源返回 400。默认优先选择已解析目录，集号冲突目录仍可通过历史分集或指定片源下载。
- HEAD 立即返回 200 和 `Accept-Ranges: bytes`，已知正数文件大小时返回 `Content-Length`，后台预热直链。GET 透传真实 UA 调用 `resolve_playback_url`，返回 302、`Location` 和 `Cache-Control: no-store`，服务端不转发视频字节。两者均返回文件 MIME 和 RFC 5987 `Content-Disposition`，文件名清除控制字符、引号和路径分隔符，提供 ASCII 文件名及 UTF-8 百分号编码的 `filename*`。
- `Policy.EnableContentDownloading` 与电影、分集、网盘单文件的 `CanDownload` 取自账号的 `can_download`，剧集合集、季和文件夹返回 false。配置接口只合并 `emby_config`，不能授予下载权限。`user_prefs_cache` 按用户缓存权限与配置 60 秒，配置提交、管理员修改或删除用户后失效对应用户的缓存，批量恢复时清空缓存。
- `POST /Users/:user_id/Configuration` 将值为 `null` 的视图列表清空为 `[]`。已知布尔字段只接受布尔值，字幕模式和音频、字幕语言偏好接受 `null` 或最多 128 个字符的字符串，类型或长度不符返回 400。
- `GET /Users/:user_id/Views` 按 `OrderedViews` 排列已指定视图，其他视图保持原有相对顺序。账号访问范围和 `user_hidden_views` 始终生效；`IncludeHidden=true` 或 `1` 仅取消个人 `MyMediaExcludes` 过滤。
- `LatestItemsExcludes` 可保存任意视图 ID。全局 `Items/Latest` 在 `ParentId` 为空时将 `LatestItemsExcludes` 中的基础库 ID 映射为分类，作品与分集查询均在排序、分页和计数前排除这些分类。指定父级的最近添加和普通 Items 查询不套用该偏好。

---

## 三、开发护栏（6 条契约）

### 1. 双前缀路由与相对路径 URL
- **正确做法**：所有 Emby 路由统一注册在 `src/web/emby_api/mod.rs` 的 `core` 路由器内，由 `nest("/emby", core.clone()).merge(core)` 暴露 `/emby/...` 与 `/...`。`MediaSources` 的视频 `DirectStreamUrl` 与字幕 `DeliveryUrl` 均输出相对路径 `/Videos/...`。
- **护栏**：保持无 `/emby` 前缀、无绝对域名，避免叠加第二层 `nest` 或 `strip_prefix` 中间件。Infuse/VidHub 多访问 `/emby`，SenPlayer 等客户端访问根路径；单侧修改会导致部分客户端 404。

### 2. 统一 `EmbyQuery` 与固定鉴权顺序
- **正确做法**：Emby 处理器统一引入 `use super::query::EmbyQuery as Query;` 替代 axum 原生 `Query<T>`。令牌提取顺序固定为 `x-emby-token` / `x-mediabrowser-token` -> `authorization` / `x-emby-authorization`（`Token=` 字段或 `Bearer`）-> query `api_key`。播放与字幕接口必须经过 `resolve_valid_user_id_with_query` 与 `ensure_media_accessible`。
- **护栏**：客户端常同时发送 `api_key=` 与 `X-Emby-Token=`（或空值占位）；换回原生 `Query<T>` 会触发 `duplicate field` 400 或被空 `api_key` 覆盖，导致不同客户端间歇性 400/401。

### 3. `PlaybackInfo` 轨道编号与字幕反查对称
- **正确做法**：`playback::media_streams` 固定 Video `Index=0`、Audio `Index=1`，外挂字幕从 `offset + 2` 编号；`subtitles::subtitle_path` 保持 `index.checked_sub(2)` 反查。字幕 `DeliveryUrl` 保持 `/Videos/{item_id}/src_{source_id}/Subtitles/{index}/Stream.{ext}?api_key=...`。
- **护栏**：Emby 协议将内置音视频轨计入索引；两侧偏移不一致会导致字幕错位、字幕轨消失或切字幕 404。

### 4. HEAD 快速响应、Soft-Await、路径单飞锁与跨 UA 缓存边界
- **正确做法**：
  - `HEAD` 请求立即返回 `200 OK`（`file_size_bytes > 0` 时附带 `Content-Length`），通过 `tokio::spawn` 在后台触发 `resolve_playback_url`。
  - `PlaybackInfo` 保持后台 `prewarm_task` 加 `timeout(3500ms)` 软等待，超时后立刻返回响应，后台任务继续执行。
  - `resolve_playback_url` 维持「精确 UA 缓存（`{path_hash}:{effective_ua}`）-> 跨 UA 缓存（`alist_ua_agnostic_urls`）-> `alist_path_locks` 路径锁 -> 锁后二次查缓存 -> `try_get_with` Singleflight」顺序。
  - 仅对非 UA 绑定 CDN（通过 `!is_ua_bound_cdn_url` 排除 115 与百度网盘域名）写入 `alist_ua_agnostic_urls`。
- **护栏**：播放器内核普遍在 10s 内超时放弃，而冷资源转存常需 8~15s。在 HEAD 中同步 `await` 或把 Soft-Await 改为阻塞等待会触发流打开超时；去掉 `alist_path_locks` 会让 PlaybackInfo 与 stream 的不同 UA 并发触发小雅转存冲突；将 115/百度直链写入跨 UA 缓存会导致播放器 403。

### 5. AList `/d/` 多跳换链、熔断与 UA 透传
- **正确做法**：`call_alist_d_redirect` 保持最多 5 跳、首试 10s、非建连超时后服务端二次重试 12s；`build_alist_client` 保持 3s `connect_timeout`；首跳返回 401/403 时降级 HMAC-SHA256 签名 `/d/`（`build_signed_d_url`，`expire_sec=14400`）；非首跳建连失败时将 `host:port` 写入 `alist_unreachable_hosts`（TTL 300s）并回退 `/api/fs/get`。`/d/` 与 `/api/fs/get` 均透传播放器真实 `User-Agent`（`/d/` 同时携带 `Range: bytes=0-0`）。
- **护栏**：小雅内网 302 可能指向跨 Docker 网桥不可达的私有 IP，网盘 CDN 也会校验请求 UA；缺少熔断或透传会导致每次起播卡死超时或 CDN 403。

### 6. 数据面契约、路径规范化与截断保护
- **正确做法**：
  - 可播源筛选条件统一为 `f.work_id IS NOT NULL AND f.is_ignored = FALSE`。Tier 4「网盘目录」视图（`lib_folders` / `bdir_<node_id>`）的叶子节点复用 `category = '网盘目录'` 的 `local` 作品与 `work_<id>`，播放、字幕与换链均走同一主链。
  - 网盘目录的多文件叶子，以及挂在正式海报墙作品下但标记了 `episodes_unresolved = TRUE`（同集号碰撞）的目录文件，均可展开且不按碰撞季集号合并：分集列表按原文件名、文件 ID 排序，每个文件以 `src_<id>` 独立展示（混合作品中正常目录仍按季集号合并多版本，未解目录独立附列互不污染）。详情与 PlaybackInfo 针对 `category = '网盘目录'` 或 `episodes_unresolved = TRUE` 的 `src_<id>` 均仅返回该单文件的播放源。
  - 同步入库侧 `src/sync/parser.rs::extract_clean_alist_path` 执行 `percent_decode -> 剥离 /d/ /p/ -> 逐段 mojibake::repair_segment -> 拒绝 ./..`，生成以 `/` 开头的规范路径并以 `xxh3_64` 计算 `path_hash`。
  - 播放侧 `/d/*alist_path` 的 `playback::canonicalize_alist_path` 接收 Axum 已单次解码的 `Path` 捕获值，直接去除多余 `/`、拒绝 `.`/`..` 并补齐前导 `/`，再用同一 `xxh3_64` 匹配库内 `path_hash`（不二次 percent-decode，防止 `%2e%2e` 绕过路径穿越校验）。
  - `SYNC_MAX_LINES_LIMIT` 触发截断时，`SyncDiffSession::finish`（由 `apply_sync_diff_mode` 调用）跳过失效片源删除对账（`to_delete` 为空）；自动同步待删占比超过 15% 且大于 100 条时触发安全熔断中止删除。
  - `scraper.auto_local_categories` 默认为 `纪录片,综艺`；`scraper.no_match_policy` 支持 `archive`、`auto_local`、`browse_folder`。
- **护栏**：同步侧与播放侧的规范路径或哈希不一致会导致 `/d/` 路由 404 与缓存未命中；绕过截断保护会在上游索引残缺时误删全库片源。

---

## 四、播放故障排查对照表

| 症状 | 日志关键字 | 首要检查项 | 代码定位 |
| :--- | :--- | :--- | :--- |
| 详情页可打开，点播一直转圈 | `[PlaybackInfo] item_id=... 返回 N 个源`、`[EMBY RESP] ... 耗时=` | PlaybackInfo 是否 200、耗时是否远超 3.5s | `src/web/emby_api/playback.rs` `get_playback_info_inner` |
| 播放器提示无法连接或流打开超时 | `[EMBY REQ] HEAD`、响应头 `Content-Length` | HEAD 是否立即返回 200 且带长度；`sync_files.file_size_bytes` 是否为空 | `src/web/emby_api/playback.rs` `head_stream_response_with_size` |
| 302 后网盘 CDN 返回 403/401 | `[DirectURL FETCH] source=`、`target_host=` | `source` 为 `d_302` 还是 `fs_get_raw_url`；UA 是否透传或误入跨 UA 缓存 | `src/alist/mod.rs` `resolve_playback_url` |
| 每次播放都重新换链、起播偏慢 | 缺少 `[DirectURL HIT]` / `[DirectURL UA-Agnostic HIT]` / `[DirectURL Post-Lock HIT]` | 缓存 TTL（默认 600s）、客户端 UA 是否每次变化 | `src/alist/mod.rs` `resolve_playback_url` |
| 首次起播卡住 10s 以上 | `[AList /d/ 冷启动首次 10s 超时]`、`[AList /d/ 超过最大跳转次数]` | `/d/` 跳数、小雅转存耗时、熔断是否生效 | `src/alist/mod.rs` `call_alist_d_redirect` |
| 局域网可播、公网不可播（直链为内网 IP） | `[DirectURL Internal]` | 最终直链 `target_host` 是否为私有地址 | `src/alist/mod.rs` `resolve_playback_url` |
| `/d/` 链路整体不可用 | `[AList /d/ 内网跳建连失败]`、`[AList /d/ 熔断跳过]`、`[AList /d/ 失败]` | Docker 是否启用 `network_mode: host`；是否已回退 `/api/fs/get` | `src/alist/mod.rs` `call_alist_d_redirect` |
| 外挂字幕不显示或串集 | 字幕路由 404、`[EMBY RESP] .../Subtitles/...` | `Index` 与 `offset+2` 是否对称、`Stream.{ext}` 扩展名是否匹配 | `src/web/emby_api/playback.rs` `media_streams`、`subtitles.rs` `subtitle_path` |
| 全部接口返回 401 | 有 `[EMBY REQ]` 但返回 401 | 请求头令牌、`EmbyQuery` 别名去重与令牌缓存是否正常 | `src/web/emby_api/auth.rs` `extract_emby_token`、`query.rs` `parse_emby_query` |
| 自动切下一集仍需重新等待 | 缺少 `[NextEpPrewarm]` | 进度是否达到 85%、`RunTimeTicks` 是否大于 0 | `src/web/emby_api/sessions.rs` `session_progress` |
| 同步后片源大面积减少 | `安全熔断`、`SYNC_MAX_LINES_LIMIT` | 索引是否触发截断、待删比例是否超过 15% | `src/sync/batch_db.rs` `SyncDiffSession::finish` |
| 路径乱码导致匹配与换链失败 | `repair_segment` / `repair_if_mojibake` | 上游 `strm.txt` 编码是否落在已支持乱码族 | `src/sync/parser.rs` `extract_clean_alist_path`、`src/sync/recognizer/mojibake.rs` |

---

## 五、回归验证命令

```bash
cargo test --bin rx-emby web::emby_api::playback
cargo test --bin rx-emby web::emby_api::subtitles
cargo test --bin rx-emby web::emby_api::query
cargo test --bin rx-emby web::emby_api::auth
cargo test --bin rx-emby web::emby_api::compat_tests
cargo test --bin rx-emby alist::tests
```
