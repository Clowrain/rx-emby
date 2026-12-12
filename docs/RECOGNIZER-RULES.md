# RX-Emby 媒体识别、入库与刮削规则规范

修改 `src/sync/recognizer/`、`src/sync/parser.rs`、`src/sync/batch_db.rs` 或 `src/scraper/` 中的识别、季集解析、版本打分或刮削匹配逻辑时，按以下 4 步闭环执行：

1. 改动前核对本文档的 6 阶段流水线与逐模块护栏；
2. 将新覆盖的正例与防误伤反例同步补入 `src/sync/recognizer/tests.rs`；
3. 运行 `cargo test --bin rx-emby sync::recognizer::tests`，确认全部历史与新增用例通过；
4. 同步更新本文档对应条目，保持代码、测试与文档一致。

---

## 一、核心识别流水线（6 阶段）

| 阶段 | 源码位置 | 职责 |
| :--- | :--- | :--- |
| 1. 过滤与乱码还原 | `src/sync/recognizer/filter.rs`, `mojibake.rs` | 排除路径前缀（`sync.path_exclude_prefixes`）、非视频后缀与样本词；还原 7 国编码乱码 |
| 2. 自定义识别词 | `src/sync/recognizer/words.rs` | 应用用户配置的替换、屏蔽与集数偏移规则 |
| 3. 单项 Token 扫描 | `src/sync/recognizer/tokens.rs` | 提取 `tmdb`、`imdb`、`date`、`season`、`episode`、`special`、`year`、`title`、`english` |
| 4. 目录回溯与归属 | `src/sync/recognizer/mod.rs` | 向上跳过辅助、纯年份、年份区间与单字母目录，判定 `is_special`、`is_tv`、`root_dir`、`year` |
| 5. 批处理上下文收敛 | `src/sync/recognizer/context.rs` | 纯数字目录升级，剧集/综艺/动漫/纪录片碎片收敛，索引前缀剥离，叠集安全拆分 |
| 6. 打分、入库与刮削 | `src/sync/parser.rs`, `batch_db.rs`, `src/scraper/` | 画质版本打分、`dated_episode_numbers` 对齐、策略 A `updated_at` 推进、TMDB/豆瓣/Bangumi 校验 |

---

## 二、逐模块规则与护栏

### 1. Token 扫描（`src/sync/recognizer/tokens.rs`）

1. **方括号噪音由 `BRACKET_NOISE` 定点剥离，`PROMO_TAIL` 不包含 `\]\[.*`**
   - 原因：若在 `PROMO_TAIL` 中截断 `][`，会破坏 `[怪异家族][第001集]`、`[铠甲勇士][01]`、`[相信爱][01]`、`[蜡笔小新][1063]` 等方括号集号，并留下残缺 `[`。
   - 规则：原盘与字幕组方括号噪音由 `BRACKET_NOISE`（含 `ac3/aac/dts/truehd/atmos/avc/720p/60fps/gb/jp/chs/cht/mp4/mkv/原盘/diy/字幕组/韩语/日语/简日/中日/繁中/简中/内嵌/外挂/超清/高清/共N集周季/全N集季/dvdrip/webrip` 等关键词）、`PAREN_NOISE`（圆括号原盘/字幕/语言/完结噪音）、`BRACKET_EP_RANGE`（`[01-156]`、`[1-150]`）与 `LEADING_INDEX_BRACKET`（前导 `【07】` 编号）定点剥离；`SERIES_HINT` 判定须在噪音括号剥离前完成；当方括号块内含显式 `SxxExx`（如 `[过把瘾][...S01E03...AVC...]`）时保留该块交由 `PAIR` 提取；`trim()` 仅剥离成对包裹整串的外层括号或孤立半边括号，避免切残配对括号。
   - `TECH` 按字母开头与数字开头拆分左边界：字母开头词（含 `HD1080P`/`BD720P`/`H265`/`mytvsuper源码`）允许紧贴数字（既支持 `倚天屠龙记1994H265` 不吃年份末位，也支持 `S01E01HD1080P` 剥离后被 `PAIR` 识别）；数字开头词（`10bit`/`60fps`/`1080p`/`4k`）要求非字母数字边界，避免把 `10bit` 拆残为 `1`。
2. **`PAIR` / `EP` / `SEASON` 替换时保留前后边界汉字**
   - `PAIR` 支持 `S\d+E\d+` 紧贴中文（如 `小公主苏菲亚.S03E14神秘的图书馆`），`SEASON` 支持紧贴中文的 `S\d+`（如 `高分少女S2`）；`replace_all` 必须保留前后捕获字符，防止吞掉片名汉字（如把 `高分少女S2` 截成 `高分少`）。
3. **季号与集号范围护栏**
   - `PAIR` 支持 4 种形态：`S(\d{1,2})E(\d{1,4})`、`SE(\d{1,2})[._-](\d{1,3})`（如 `SE01.01`）、4 位紧凑季集 `S(0\d|[12]\d)(0[1-9]|[1-9]\d)`（如 `S0212`、`S0140`、`s0519`）、`(\d{1,2})x(\d{1,3})`；
- `PAIR` 季号限定 `0..=80`（`xxXyy` 仍保持 `<= 50`），集号支持 `1..=5000`（兼容《哆啦A梦》`S02E1964`、《爱·回家之开心速递》`S01E2808`、《小猪佩奇》`S62E16` 等超长篇，同时通过 `TECH` 与季号上限拦截 `1920x1080`、`3840x2160` 等分辨率）；
- `LEADING_NUMBER` 兼容全角点 `．`（如 `01．星际穿越`）；
- 中文内嵌年份护栏：`YYYY年` 后紧跟汉字（如《致1999年的自己》）属于片名正文，不提取为发行年份也不从片名中剥离；
- 电影路径英文单数 `Special` 护栏：在 `电影` 分类下仅由英文词 `Special` 触发时（如《特殊身份 Special ID》）不误判为特别篇；
   - `EP` 兼容 TVB `Ch002` 格式（左边界要求非字母数字，避免误伤 `5.1Ch` 声道）；`TMDB` 提示 ID 同时支持 `{tmdb-123}` 与 `[tmdbid=123]`；
   - `PAIR` 与 `EP` 在集号后兼容修订号 `v\d+`（如 `S01E12v2`）与分段字母 `[a-e](?:[,&+\-]?[a-e]){0,2}`（如 `e15a`、`e15b,c`、`e15ab`），范围限定在 `a-e`，不放宽到 `p/k/m/x/h`；
   - `EP` 方括号纯数字 `\[(\d{1,4})\]` 排除 `1900..=2099` 并在 `replace_all` 中原样保留，防止 `[飞艇][1931]...iso`、`[太极拳][1974]...iso` 等电影年份被误作集号收编进原盘合集目录。
4. **`PART`（上/中/下）优先保留已有集号**
   - 仅当 `episode.is_none() && loose(&s).is_none()` 时才将 `（上）/（中）/（下）` 兜底为集号 `1/2`，保留前导集号（如 `41. 消失的雨林（下）`、`60 五宗选拔（下）`）。
5. **特别篇 `SPECIAL` 与 `OP_ED_SPECIAL` 护栏**
   - 判定前先用 `DISC_EXTRA_DESC` 剥离蓝光原盘正片描述（`全花絮中字`、`花絮中字`、`附赠花絮`、`精彩花絮` 等），避免蓝光原盘正片被误判为 `S00`；
   - 已明确标注正片季集号（`explicit_season_ep == true`，如 `My.Special.Girl.S01E01`、`Glory.of.Special.Forces.S01E45`、`神秘博士幕后揭秘 - S08E01`）保留原季集号，不被 `Special`/`特别`/`幕后` 覆写为 `S00`；
   - 独立 `OP / ED / NCOP / NCED`（无正片集号）归入 `S00`，避免混入 `S01` 与正片叠集；特别篇带编号（`SP31`、`OVA05`、`OAD 2`）由 `SPECIAL_NUM` 提取为 `S00E{N}`，避免全部塌缩到 `S00E01`。
6. **`loose()` 与 `bare_episode()` 过滤护栏**
   - `loose()` 过滤 `DATE`、`SERIES_HINT`、`TECH`（含 `960x720`、`1432x1068`）、4 位 `YEAR` 以及前导 4 位 `MMDD` 综艺月日（如 `0925第01期`、`1124-第1期`、`0816第1期上`）；
   - `bare_episode()` 支持纯数字加画质或语言尾缀（如 `01_4K`、`02.1080p.H265`、`02 1080`），剥离后若仍残留片名文字（如 `01.千与千寻.1080p`）则返回 `None`。
7. **年份与标题尾缀护栏**
   - 发行年份有效区间限定 `1895..=2028`，保留 `2041 / 2045 / 2049 / 2099` 等未来片名年份，并保护 `The Legend of 1900`、`唐探1900`、`巴黎警局1900`；
   - `RELEASE_GROUP_TAIL` 仅在连字符前有空格或剩余片名为多词标题且连字符前词长 `> 1` 时剥离压制组，保留 `X-Men`、`The X-Files`、`T-34`、`U-571`、`D-Day`、`K-PAX`、`G-Force` 等连字符片名；
   - `LANG_VERSION_TAIL` 剥离末尾 `珍藏版 / 典藏版 / 收藏版 / 电视剧 / 已?完结` 及语言字幕尾缀（含 `韩语中字 / 繁中字幕 / 简中字幕 / 繁体字幕`）；
   - `TITLES` 支持英文侧包含全角冒号 `：`（正确拆分 `猫和老鼠：魔法戒指 Tom and Jerry：The Magic Ring`）。

### 2. 目录回溯与归属（`src/sync/recognizer/mod.rs`, `src/sync/parser.rs`）

1. **分类与辅助目录跳过**
   - `is_collection_or_category_folder` 跳过单个英文字母索引目录（`A~Z`）以及精确匹配的国别/分类大桶目录（如 `日本`/`欧美`/`国漫`/`日漫`/`港台`/`外语`/`纪录片` 等，严格整段相等不做子串匹配，避免吞掉《日本沉没》等真实片名），避免把分类桶误当作片名黑洞归并；
   - `mod.rs` 回溯时跳过纯 4 位年份子目录（如 `M 毛雪汪 2021-2023/2021`）、年份区间、特别篇目录以及原始名或剥季号后命中 `is_auxiliary_subdir` 的子目录（如 `S04(繁体字幕)`、`TV动画版 1080 h265 10bit`）；
   - 当文件无独立年份且文件名提取出的片名为纯 4 位年份（`1900..=2028`，如 `吞噬星空剧场版 决战原始星/2026.2160p.WEB-DL.mp4`）且父目录为不同名的真实片名时，将该 4 位数字转为 `year` 并回溯取父目录片名（同时保护 `1917 (2019)`、`2012 (2009)` 等本身带独立年份的数字片名电影）。
2. **电影分段单文件保持 `movie`**
   - 位于 `电影` 分类路径下且仅由 `Part 1/2`、`Disc 01/02`、`CD 1/2`、`（上）/（下）` 触发 `part_only_episode` 时，保持 `is_tv = false`（保护《暮光之城4：破晓（上）》《赤壁（下）》《甘地传 Disc 02》）。
3. **非第 1 季丢弃季播年份**
   - 当 `is_tv && season > 1`（如 `中国好声音 第12季（2023）`、`奇葩说第6季2020`）时，目录或文件携带的年份属于该季播出年而非 TMDB 第 1 季首播年，不写入整剧 `year` 与 `root_dir` 键；电影与第 1 季保留年份。

### 3. 批处理上下文收敛（`src/sync/recognizer/context.rs`）

1. **碎片收敛与护栏**
   - `电视剧 / 综艺 / 动漫`（不含电影、剧场版）的非合集父目录下，若 `split_dir_counts >= 3` 或 `tv_dir_counts >= 2` 且当前文件名不含 `剧场版`/`大电影`，将漏网 `::` 碎片收编回原剧集；`matched_prefixed` 排除 `电影` 分类、`bd/cd/dvd/disc/uhd/hd/pt/part` 介质前缀以及文件名或父目录含 `剧场版`/`大电影` 的条目（避免将 `BD02000..BD02800` 蓝光原盘或《名侦探柯南（剧场版）》误合并为剧集）；
   - `纪录片` 非合集父目录（排除 `TED / 演讲 / 百家讲坛 / 合集 / 精选`）出现 `>= 3` 个不同前导集号（`018 xxx`、`06 yyy`）时收敛为剧集。
2. **`INDEX` 索引前缀剥离护栏**
   - 仅在同级存在 `>= 2` 个索引目录时触发；汉字开头支持 `A-Z` 索引（`Z 中国好声音`），非汉字开头要求索引字符与片名首字符一致（`O Offer尽调局`、`1 100万个约定`），避免误伤 `A Quiet Place`、`I Robot`。
3. **`resolve_stacked_episodes` 双护栏**
   - `episode_number == 1` 维持原有展开逻辑；
   - `episode_number != 1`（续集名数字误当集号，如 `僵尸道长2` 全叠 `E02`）必须同时满足：① 占整季文件数 `>= 80%`；② 能从文件名差异段抽出有效且不重复的真实集号，不走 `1, 2, 3...` 顺序编号，避免误伤单集多版本。

### 4. 版本打分、入库与刮削（`src/sync/parser.rs`, `src/sync/batch_db.rs`, `src/scraper/`）

1. **画质打分与标签（`src/sync/parser.rs`）**
   - `4K` 识别 `2160P`、`UHD`、`ULTRAHD` 及后接非英文字母的 `4K`（支持 `UHD原盘` 拿 400 分，排除 `4kyu.cc` 等域名误判）；介质来源识别 `原盘`；
   - 兜底 `version_tag` 剥离 `{tmdb-...}` / `[tmdbid=...]` 并清理中英文括号，过滤纯数字、季号目录、单 ASCII 字符（如 `L`）及未闭合括号，避免产出 `【`、`L`、`2020) {tmdb-101571}` 等脏标签。
2. **带日期集号保护与策略 A（`src/sync/batch_db.rs`）**
   - `dated_episode_numbers` 的 `EXPLICIT` 覆盖 `(?i)(?:(?-u:\b)EP?\d+|第\s*\d+\s*[集期话話回])`，防止带重播日期的剧集（`Ep01.20130814`、`20250111期-第1期上`）被整体顺延顶出官方集号范围；
   - 策略 A：增量同步与刮削归并仅在新增此前不存在的 `(season_number, episode_number)` 时推进 `media_works.updated_at`，洗版或多源归并不触发首页置顶。
3. **刮削校验（`src/scraper/mod.rs`, `src/scraper/douban.rs`）**
   - `parsed_tmdb_id` 复用本地 `media_works` 时校验标题相关性；单文件目录（`ep_count <= 1 && max_season <= 1`）直查 `tv` 失败时回退 `movie`；
   - `search_tmdb_titles` 主搜（`score > 0`）无命中时，启用两类兜底：① 带精确年份（`search_year == year`）且结果 `<= 3` 条、首条年份与类型完全一致的跨语种/别名直采；② `tv` 剧集末尾单数字 `2..=9`（如 `家政夫三田园4`）去尾数字重试；
   - 豆瓣 `/j/subject_suggest` 过滤 `celebrity` 影人条目，JSON-LD 解析前清理未转义 ASCII 控制字符。

4. **4 级媒体识别漏斗（`migrations/002_recognition_funnel.sql`, `src/scraper/{catalog_matcher,llm,browse_tree}.rs`）**
   - **Tier 1（极简规则 + 置信度）**：`compute_parse_confidence` 为每个目录打分（`2=高置信`、`1=低置信脏串`）并写入 `sync_folders.parse_confidence`；长尾脏串不再堆叠脆弱正则。
   - **Tier 2（离线权威片名词典反向匹配）**：`catalog_titles` 仅导入外部权威导出（默认由 `.github/workflows/build-catalog.yml` 每月自动构建 IMDb `basics+akas+ratings` + TMDB 每日导出精简包并发布到 `catalog-latest` Release，`rx-emby` 启动空库或每 30 天通过 `scraper.catalog_download_url` 配合 ETag 304 流式自动下载/解压入库，支持 `.tsv.gz` / `.zip` / `.tsv` 与 `tmdb.proxy_url` 代理，亦支持 `rx-emby import-catalog` 命令行导入），严禁回灌库内自解析脏片名；查询走 PostgreSQL B-Tree + `pg_trgm` 索引（零应用内存占用），受最小词长、英文单词边界、年份容差 `<= 1`、最长优先与歧义退回 5 道护栏约束，命中后仍需经 TMDB 校验入库（`match_tier = 2`）。
   - **Tier 3（LLM 长尾批量兜底）**：通过 OpenAI / CPAMC 兼容网关按紧凑 TSV 批量解析（默认每批 60 目录、冷却间隔与每日配额护栏、429 15 分钟熔断、兼容 SSE/非流式与可选 `reasoning_effort`）；结果永久写入 `recognition_cache(cache_kind='llm_parse')`；**LLM 永不直接绑定 `tmdb_id`**，`eligible=true` 必须回流 TMDB 校验（`match_tier = 3`），`eligible=false` 直接路由至 Tier 4。
   - **Tier 4（方案 4B 预计算物理目录树）**：当 `scraper.no_match_policy = 'browse_folder'` 时，未命中或非标准影视目录创建 `category = '网盘目录'` 的 `local` 作品并增量维护 `browse_nodes` 预计算树（`match_tier = 4`），Emby 侧暴露独立视图 `lib_folders` / `bdir_<node_id>`（O(1) 索引 + 512 容量 Moka 缓存，零全盘扫描），100% 复用既有播放/字幕/直链契约；Web 后台支持分层浏览与一键「转正入海报墙」（自动裁剪 `browse_nodes` 并记忆 `manual_override`）。

---

## 三、回归测试命令

```bash
# 运行全部识别、打分与 4 级漏斗回归测试（每次改动后必跑）
cargo test --bin rx-emby sync::recognizer::tests
cargo test --bin rx-emby scraper::catalog_matcher::tests
cargo test --bin rx-emby scraper::llm::tests
cargo test --bin rx-emby scraper::browse_tree::tests

# 全量编译校验
cargo check
```

回归测试维护在 `src/sync/recognizer/tests.rs`；每新增或调整一条规则，同步补充至少 1 条正例与 1 条防误伤反例。
