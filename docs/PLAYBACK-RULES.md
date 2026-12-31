# RX-Emby 播放链路与开发约束

修改 `crates/rx-emby-api/src/`（路由、鉴权、参数解析、播放、字幕、会话）、`crates/rx-provider-xiaoya/src/`、`crates/rx-provider-p115/src/playback.rs` 或 `crates/rx-recognizer/src/path.rs` 前，先核对本文档的链路契约与 6 条护栏。改动完成后执行文末对应测试命令，若路由、鉴权、缓存或路径契约发生变化，同步更新本文档。

---

## 一、端到端播放链路

```mermaid
flowchart TD
    A["客户端进入详情页 / 分集列表"] -->|"PlaybackInfo / 详情预热"| C["GET/POST /Items/{id}/PlaybackInfo<br/>或 /Users/{uid}/Items/{id}/PlaybackInfo"]
    C --> D["auth 鉴权 + EmbyQuery 归一化查询参数"]
    D --> E["组装 MediaSources<br/>src_{id} + 外挂字幕 Index=offset+2"]
    E --> F["tokio::spawn ProviderRegistry 抢跑换链<br/>Soft-Await 最多 3.5s"]
    F --> G["返回 MediaSources + PlaySessionId"]
    G --> H["播放器发送 HEAD /Videos/{id}/stream<br/>或 /Videos/{id}/{file}、/d/*alist_path"]
    H --> I["HEAD 立即返回 200 + Content-Length<br/>后台异步触发换链预热"]
    I --> J["播放器发送 GET 同一路径"]
    J --> K{"按 source_provider 分发"}
    K -->|"XiaoyaStrm"| L1["XiaoyaPlaybackResolver<br/>精确 UA -> 跨 UA -> path_locks 单飞<br/>/d/ 多跳换链 + 5 分钟熔断 -> 回退 /api/fs/get"]
    K -->|"P115Drive / P115Share"| L2["P115Provider<br/>60s UA 隔离缓存 + path_locks 单飞<br/>分享片源持 receive_lock 转存 temp_play_cid 后取直链"]
    L1 --> M["返回 302 Found + Cache-Control: no-store"]
    L2 --> M
    M --> N["播放器直连网盘 CDN 拉流（服务端不转发视频字节）"]
    N --> O["POST /Sessions/Playing/Progress"]
    O -->|"进度 >= 85%"| P["后台预热下一集 S{n}E{n+1}"]
    N --> Q["字幕 GET /Videos/{id}/src_{sid}/Subtitles/{index}/Stream.srt"]
    Q --> R["换链 + 服务端代理（支持 SRT 转 VTT）"]
```

核心路径：PlaybackInfo 软等 3.5 秒抢跑换链，HEAD 探测立即返回 200 并在后台预热，GET 复用路径单飞锁后的缓存并返回 302。服务端不代理视频字节流，只代理外挂字幕。

---

## 二、核心路由与模块入口

| 路由 | 方法 | 代码入口 | 职责 |
| :--- | :--- | :--- | :--- |
| `/emby/*` 与 `/*` 双前缀 | - | `crates/rx-emby-api/src/routes.rs` `router()` | `nest("/emby", core.clone()).merge(core)`，同一套路由同时挂双前缀 |
| `/Users/:user_id/Views`、`/Users/:user_id/Items`、`/Items`（含 `lib_folders` / `bdir_<node_id>`） | GET | `crates/rx-emby-api/src/views.rs`、`items/{list,catalog,detail}.rs` | 展示媒体库视图与未归类「网盘目录」分层懒加载树（叶节点直接返回 `work_<id>`） |
| `/Users/:user_id/Configuration` | POST | `crates/rx-emby-api/src/auth/configuration.rs` | 本人或管理员按顶层字段合并用户配置 |
| `/Items/:item_id/Download`、`/Items/:item_id/File` | GET / HEAD | `crates/rx-emby-api/src/playback/stream.rs` `download_item` | 下载权限和片源归属校验，HEAD 后台预热，GET 返回 302 |
| `/Items/:item_id/PlaybackInfo`、`/Users/:user_id/Items/:item_id/PlaybackInfo` | GET / POST | `crates/rx-emby-api/src/playback/info.rs` | 组装 `MediaSources`，触发 3.5s Soft-Await 换链预热 |
| `/Videos/:item_id/stream`、`/Videos/:item_id/:file_name` | GET / HEAD | `crates/rx-emby-api/src/playback/stream.rs` | HEAD 走快速响应并后台预热，GET 返回 302 直链 |
| `/d/*alist_path` | GET / HEAD | `crates/rx-emby-api/src/playback/stream.rs` `stream_by_d_path` | 按逻辑路径直接播放，校验索引与权限后换链 302 |
| `/Videos/:item_id/:media_source_id/Subtitles/:index/:stream_file`、`/Items/.../Subtitles/...`（含 `:start_position_ticks` 变体） | GET / HEAD | `crates/rx-emby-api/src/subtitles/proxy.rs` | 服务端代理外挂字幕，支持 SRT 转 VTT |
| `/Sessions/Playing`、`/Sessions/Playing/Progress`、`/Sessions/Playing/Stopped` | POST | `crates/rx-emby-api/src/sessions/progress.rs` | 播放进度落库，85% 预热下一集，90% 自动标记已看 |
| 查询参数与令牌提取 | - | `crates/rx-emby-api/src/query.rs`、`auth/mod.rs` | 参数大小写不敏感、令牌别名去重、固定鉴权优先级 |
| 小雅换链与缓存 | - | `crates/rx-provider-xiaoya/src/{resolver,redirect,client,sign}.rs` | UA 隔离/跨 UA 缓存、路径单飞锁、`/d/` 多跳换链、内网熔断与回退 |
| 115 播放与临时周转 | - | `crates/rx-provider-p115/src/{playback,download,share,vault}.rs` | 60s UA 隔离直链缓存、分享片源临时转存 `temp_play_cid` 与过期回收 |

### 下载、用户配置与媒体库视图

- 下载与配置路由同时支持 `/emby` 前缀和根路径。下载 GET、HEAD 均使用 `EmbyQuery` 鉴权，无有效凭证返回 401，账号未开启 `can_download` 返回 403。片源必须关联作品且目录未被忽略，下载前须通过访问权限校验。
- `work_<id>`、`media_<id>` 按作品寻址，`ep_<wid>_<s>_<e>` 限定作品和季集号，`src_<id>` 与纯数字按单文件寻址。`MediaSourceId` 可用 `src_<id>` 或数字，必须属于目标条目。电影和分集默认按播放优先级选源，电视剧整部未指定片源返回 400。
- HEAD 立即返回 200 和 `Accept-Ranges: bytes`，已知正数文件大小时返回 `Content-Length`，后台预热直链。GET 透传真实 UA 解析直链，返回 302、`Location` 和 `Cache-Control: no-store`。两者均返回文件 MIME 和 RFC 5987 `Content-Disposition`。
- `Policy.EnableContentDownloading` 与电影、分集、网盘单文件的 `CanDownload` 取自账号的 `can_download`，剧集合集、季和文件夹返回 `false`。配置接口只合并 `emby_config`，不能授予下载权限。
- `POST /Users/:user_id/Configuration` 将值为 `null` 的视图列表清空为 `[]`。已知布尔字段只接受布尔值，字幕模式和音频/字幕语言偏好接受 `null` 或最多 128 个字符的字符串，类型或长度不符返回 400。
- `GET /Users/:user_id/Views` 按 `OrderedViews` 排列已指定视图，其他视图保持原有相对顺序。账号访问范围和 `user_hidden_views` 始终生效；`IncludeHidden=true` 或 `1` 仅取消个人 `MyMediaExcludes` 过滤。
- 全局 `Items/Latest` 在 `ParentId` 为空时，将 `LatestItemsExcludes` 中的基础库 ID 映射为分类并在排序、分页和计数前排除；指定父级的最近添加和普通 Items 查询不套用该偏好。

---

## 三、开发护栏（6 条契约）

### 1. 双前缀路由与相对路径 URL
- **正确做法**：所有 Emby 路由统一注册在 `crates/rx-emby-api/src/routes.rs` 的 `core` 路由器内，由 `nest("/emby", core.clone()).merge(core)` 暴露 `/emby/...` 与 `/...`。`MediaSources` 的视频 `DirectStreamUrl` 与字幕 `DeliveryUrl` 均输出相对路径 `/Videos/...`。
- **护栏**：保持无 `/emby` 前缀、无绝对域名，避免叠加第二层 `nest` 或 `strip_prefix` 中间件。Infuse/VidHub 多访问 `/emby`，SenPlayer 等客户端访问根路径；单侧修改会导致部分客户端 404。

### 2. 统一 `EmbyQuery` 与固定鉴权顺序
- **正确做法**：Emby 处理器统一使用 `crate::query::EmbyQuery` 替代 axum 原生 `Query<T>`。令牌提取顺序固定为 `x-emby-token` / `x-mediabrowser-token` -> `authorization` / `x-emby-authorization`（`Token=` 字段或 `Bearer`）-> query `api_key`。
- **护栏**：客户端常同时发送 `api_key=` 与 `X-Emby-Token=`（或空值占位）；换回原生 `Query<T>` 会触发 `duplicate field` 400 或被空 `api_key` 覆盖，导致间歇性 400/401。

### 3. `PlaybackInfo` 轨道编号与字幕反查对称
- **正确做法**：`playback/info.rs` 固定 Video `Index=0`、Audio `Index=1`，外挂字幕从 `offset + 2` 编号；`subtitles/proxy.rs` 保持 `index.checked_sub(2)` 反查。字幕 `DeliveryUrl` 保持 `/Videos/{item_id}/src_{source_id}/Subtitles/{index}/Stream.{ext}?api_key=...`。
- **护栏**：Emby 协议将内置音视频轨计入索引；两侧偏移不一致会导致字幕错位、字幕轨消失或切字幕 404。

### 4. HEAD 快速响应、Soft-Await、路径单飞锁与跨 UA 缓存边界
- **正确做法**：
  - `HEAD` 请求立即返回 `200 OK`（`file_size_bytes > 0` 时附带 `Content-Length`），通过 `tokio::spawn` 在后台预热直链。
  - `PlaybackInfo` 保持后台预热加 `timeout(3500ms)` 软等待，超时后立刻返回响应，后台任务继续执行。
  - 小雅 `XiaoyaPlaybackResolver::resolve_path` 维持「精确 UA 缓存（`{path_hash}:{effective_ua}`）-> 跨 UA 缓存（`ua_agnostic_urls`）-> `path_locks` 路径单飞锁 -> 锁后二次查缓存 -> `try_get_with`」顺序；仅对非 UA 绑定 CDN（`!is_ua_bound_cdn_url`，排除 115 与百度网盘域名）写入 `ua_agnostic_urls`。
  - 115 `P115Provider::resolve_playback` 严格按 `(Resource, user_agent)` 隔离 60 秒缓存，**永不写入跨 UA 缓存**；分享片源（`ProviderKind::P115Share`）持 `receive_lock` 串行转存至 `temp_play_cid`（优先复用同 SHA-1 现有周转文件），登记 `p115_temp_files` 过期时间，到期由后台任务回收。`P115_TEMP_PLAY_CID` 必须与 `P115_INBOX_CID` 不同。
- **护栏**：播放器内核普遍在 10 秒内超时放弃，而冷资源转存常需 8~15 秒。在 HEAD 中同步 `await` 或把 Soft-Await 改为阻塞等待会触发流打开超时；去掉路径单飞锁会并发触发网盘转存冲突；将 115/百度直链写入跨 UA 缓存会导致播放器 403。

### 5. AList `/d/` 多跳换链、熔断与 UA 透传
- **正确做法**：`crates/rx-provider-xiaoya/src/redirect.rs` 保持最多 5 跳、首试 10s、非建连超时后二次重试 12s；HTTP 客户端保持 3s `connect_timeout`；首跳返回 401/403 时降级 HMAC-SHA256 签名 `/d/`（`expire_sec=14400`）；非首跳建连失败时将 `host:port` 写入不可达熔断缓存（TTL 300s）并回退 `/api/fs/get`。`/d/` 与 `/api/fs/get` 均透传播放器真实 `User-Agent`（`/d/` 同时携带 `Range: bytes=0-0`）。
- **护栏**：小雅内网 302 可能指向跨 Docker 网桥不可达的私有 IP，网盘 CDN 也会校验请求 UA；缺少熔断或透传会导致起播超时或 CDN 403。

### 6. 数据面契约、路径规范化与截断保护
- **正确做法**：
  - 可播源筛选条件统一为 `f.work_id IS NOT NULL AND f.is_ignored = 0`。未归类「网盘目录」视图（`lib_folders` / `bdir_<node_id>`）的叶子节点复用 `category = '网盘目录'` 的 `local` 作品与 `work_<id>`，播放、字幕与换链均走同一主链。
  - 网盘目录的多文件叶子，以及挂在海报墙作品下但标记了 `episodes_unresolved = 1`（同集号碰撞）的目录文件，按原文件名和文件 ID 排序，每个文件以 `src_<id>` 独立展示与播放。
  - 同步入库侧 `crates/rx-recognizer/src/path.rs::extract_clean_alist_path` 执行 `percent_decode -> 剥离 /d/ /p/ -> 逐段 mojibake::repair_segment -> 拒绝 ./..`，生成以 `/` 开头的规范路径并以 `xxh3_64` 计算 `path_hash`。
  - 播放侧 `/d/*alist_path` 接收 Axum 已单次解码的 `Path` 捕获值，去除多余 `/`、拒绝 `.`/`..` 并补齐前导 `/`，再用同一 `xxh3_64` 匹配库内 `path_hash`（不二次 percent-decode，防止 `%2e%2e` 绕过路径穿越校验）。
  - `SYNC_MAX_LINES_LIMIT` 触发截断时跳过失效片源删除对账；自动同步待删占比超过 15% 且大于 100 条时触发安全熔断中止删除。
- **护栏**：同步侧与播放侧的规范路径或哈希不一致会导致 `/d/` 路由 404 与缓存未命中；绕过截断保护会在上游索引残缺时误删全库片源。

---

## 四、播放故障排查对照表

| 症状 | 日志关键字 | 首要检查项 | 代码定位 |
| :--- | :--- | :--- | :--- |
| 详情页可打开，点播一直转圈 | `Emby request` / `PlaybackInfo` | PlaybackInfo 是否 200、耗时是否远超 3.5s | `crates/rx-emby-api/src/playback/info.rs` |
| 播放器提示无法连接或流打开超时 | `HEAD`、响应头 `Content-Length` | HEAD 是否立即返回 200 且带长度；`sync_files.file_size_bytes` 是否为空 | `crates/rx-emby-api/src/playback/stream.rs` |
| 302 后网盘 CDN 返回 403/401 | `[DirectURL FETCH] source=`、`target_host=` | 小雅检查 `source` 与 UA 是否透传；115 检查 `P115_COOKIE` 有效性及是否跨 UA 缓存 | `crates/rx-provider-xiaoya/src/resolver.rs`、`crates/rx-provider-p115/src/playback.rs` |
| 115 分享片源播放报错 | `115 播放周转目录 ID 无效` / `唯一匹配的周转文件` | `P115_TEMP_PLAY_CID` 是否已配置且与 `P115_INBOX_CID` 不同 | `crates/rx-provider-p115/src/playback.rs` |
| 每次播放都重新换链、起播偏慢 | 缺少 `[DirectURL HIT]` / `[DirectURL UA-Agnostic HIT]` / `[DirectURL Post-Lock HIT]` | 缓存 TTL（小雅默认 600s，115 固定 60s）、客户端 UA 是否每次变化 | `crates/rx-provider-xiaoya/src/resolver.rs` |
| 首次起播卡住 10s 以上 | `AList /d/` 超时或跳数日志 | `/d/` 跳数、小雅转存耗时、熔断是否生效 | `crates/rx-provider-xiaoya/src/redirect.rs` |
| 局域网可播、公网不可播 | `[DirectURL Internal]` | 最终直链 `target_host` 是否为私有地址 | `crates/rx-provider-xiaoya/src/resolver.rs` |
| `/d/` 链路整体不可用 | `[AList /d/ 失败]` | Docker 是否启用 `network_mode: host`；是否已回退 `/api/fs/get` | `crates/rx-provider-xiaoya/src/redirect.rs` |
| 外挂字幕不显示或串集 | 字幕路由 404 | `Index` 与 `offset+2` 是否对称、`Stream.{ext}` 扩展名是否匹配 | `crates/rx-emby-api/src/playback/info.rs`、`subtitles/proxy.rs` |
| 全部接口返回 401 | 401 响应 | 请求头令牌、`EmbyQuery` 别名去重与会话令牌是否有效 | `crates/rx-emby-api/src/auth/mod.rs`、`query.rs` |
| 自动切下一集仍需重新等待 | 进度上报日志 | 进度是否达到 85%、`RunTimeTicks` 是否大于 0 | `crates/rx-emby-api/src/sessions/progress.rs` |
| 路径乱码导致匹配与换链失败 | `repair_segment` / `repair_if_mojibake` | 上游 `strm.txt` 编码是否落在已支持乱码族 | `crates/rx-recognizer/src/path.rs`、`mojibake.rs` |

---

## 五、回归验证命令

```bash
cargo test -p rx-emby-api
cargo test -p rx-provider-xiaoya
cargo test -p rx-provider-p115
cargo clippy --workspace -- -D warnings
```
