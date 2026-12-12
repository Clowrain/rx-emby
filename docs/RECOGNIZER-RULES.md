# RX-Emby 媒体识别、入库与刮削规则规范

修改 `src/sync/recognizer/`、`src/sync/parser.rs`、`src/sync/batch_db.rs` 或 `src/scraper/` 时，按以下 4 步闭环执行：

1. 改动前核对本文档的 6 阶段解析流水线、4 级识别漏斗与逐模块护栏。
2. 将新增正例与防误伤反例补入 `src/sync/recognizer/tests.rs`（或对应 `scraper::*` 测试模块）。
3. 运行文末回归测试命令（必要时附带 `audit-parse --diff-snapshot` 离线全库对比），确认全部通过。
4. 同步更新本文档对应条目，保持代码、测试与文档一致。

---

## 一、核心解析流水线（6 阶段）

| 阶段 | 源码位置 | 职责 |
| :--- | :--- | :--- |
| 1. 过滤与乱码还原 | `src/sync/recognizer/filter.rs`, `mojibake.rs` | 排除路径前缀（`sync.path_exclude_prefixes`）、非视频后缀与样本词；还原 7 国编码乱码 |
| 2. 自定义识别词 | `src/sync/recognizer/words.rs` | 应用用户配置的替换、屏蔽与集数偏移规则 |
| 3. 单项 Token 扫描 | `src/sync/recognizer/tokens.rs` | 提取 `tmdb`、`imdb`、`date`、`season`、`episode`、`special`、`year`、`title`、`english` |
| 4. 目录回溯与归属 | `src/sync/recognizer/mod.rs` | 向上跳过辅助、纯年份、年份区间、单字母与国别分类桶目录，输出 `is_special`、`is_tv`、`root_dir`、`year`、`parse_confidence` |
| 5. 批处理上下文收敛 | `src/sync/recognizer/context.rs` | 纯数字目录升级，剧集/综艺/动漫/纪录片碎片收敛，索引前缀剥离，叠集安全拆分 |
| 6. 打分、入库与 4 级漏斗刮削 | `src/sync/parser.rs`, `batch_db.rs`, `src/scraper/` | 画质版本打分、`dated_episode_numbers` 对齐、策略 A `updated_at` 推进、Tier 1~4 漏斗解析与校验 |

---

## 二、逐模块规则与护栏

### 1. Token 扫描（`src/sync/recognizer/tokens.rs`）

1. **方括号噪音定点剥离（`PROMO_TAIL` 保留 `][`）**
   - `BRACKET_NOISE`（音频/编码/分辨率/原盘/字幕组/语言/完结词）、`PAREN_NOISE`、`BRACKET_EP_RANGE`（`[01-156]`、`[1-150]`）与 `LEADING_INDEX_BRACKET`（前导 `【07】`）定点剥离噪音；保留 `PROMO_TAIL` 对 `][` 的中立，避免切残 `[怪异家族][第001集]`、`[蜡笔小新][1063]` 等方括号集号。
   - `SERIES_HINT` 在噪音括号剥离前完成判定；方括号内含显式 `SxxExx`（如 `[过把瘾][...S01E03...AVC...]`）时保留该块交由 `PAIR` 提取。
   - `trim()` 仅剥离成对包裹整串的外层括号或孤立半边括号，保留合法配对括号。
   - `TECH` 按首字符拆分左边界：字母开头词（`HD1080P`、`BD720P`、`H265`、`mytvsuper源码`）允许紧贴数字（兼容 `倚天屠龙记1994H265` 与 `S01E01HD1080P`）；数字开头词（`10bit`、`60fps`、`1080p`、`4k`）要求非字母数字左边界，防止把 `10bit` 拆残为 `1`。
2. **季集替换保留边界汉字**
   - `PAIR` 支持 `S\d+E\d+` 紧贴中文（`小公主苏菲亚.S03E14神秘的图书馆`），`SEASON` 支持紧贴中文的 `S\d+`（`高分少女S2`）；`replace_all` 保留前后捕获字符。
3. **季号与集号范围护栏**
   - `PAIR` 支持 `S(\d{1,2})E(\d{1,4})`、`SE(\d{1,2})[._-](\d{1,3})`、4 位紧凑季集 `S(0\d|[12]\d)(0[1-9]|[1-9]\d)`、`(\d{1,2})x(\d{1,3})`。
   - 显式 `SxxExx` 季号支持 `0..=80`（兼容《霹雳布袋戏》`S62E06`、`S80E19`），`xxXyy` 季号限定 `0..=50`；集号支持 `1..=5000`（兼容《哆啦A梦》`S02E1964`、《爱·回家之开心速递》`S01E2808`），同时配合 `TECH` 拦截 `1920x1080` 等分辨率。
   - `EP` 支持 TVB `Ch002` 格式（非字母数字左边界，避开 `5.1Ch` 声道）；`TMDB` 提示 ID 同时支持 `{tmdb-123}` 与 `[tmdbid=123]`；`LEADING_NUMBER` 兼容全角点 `．`（`01．星际穿越`）。
   - `PAIR` 与 `EP` 在集号后支持修订号 `v\d+`（`S01E12v2`）与分段字母 `[a-e](?:[,&+\-]?[a-e]){0,2}`（`e15a`、`e15b,c`），字母范围限定 `a-e`。
   - `EP` 方括号纯数字 `\[(\d{1,4})\]` 排除 `1900..=2099` 并在 `replace_all` 中原样保留，防止 `[飞艇][1931]...iso` 等年份被误作集号。
4. **`PART`（上/中/下）优先保留已有集号**
   - 仅当 `episode.is_none() && loose(&s).is_none()` 时将 `（上）/（中）/（下）` 兜底为集号 `1/2`，保留 `41. 消失的雨林（下）` 等前导集号。
5. **特别篇 `SPECIAL` 与 `OP_ED_SPECIAL` 护栏**
   - 判定前先由 `DISC_EXTRA_DESC` 剥离蓝光原盘正片花絮描述（`全花絮中字`、`附赠花絮` 等），避免正片被判为 `S00`。
   - `explicit_season_ep == true`（`My.Special.Girl.S01E01`、`神秘博士幕后揭秘 - S08E01`）保留原季集号；位于 `电影` 路径且仅由英文词 `Special` 触发（《特殊身份 Special ID》）时不判为特别篇。
   - 独立 `OP / ED / NCOP / NCED`（无正片集号）归入 `S00`；带编号特别篇（`SP31`、`OVA05`、`OAD 2`）由 `SPECIAL_NUM` 提取为 `S00E{N}`。
6. **`loose()` 与 `bare_episode()` 过滤护栏**
   - `loose()` 过滤 `DATE`、`SERIES_HINT`、`TECH`（含 `960x720`、`1432x1068`）、4 位 `YEAR` 与前导 4 位 `MMDD` 综艺月日（`0925第01期`、`1124-第1期`）。
   - `bare_episode()` 仅匹配纯数字及画质/语言尾缀（`01_4K`、`02.1080p.H265`），若剥离后仍有片名文字（`01.千与千寻.1080p`）返回 `None`。
7. **年份与标题尾缀护栏**
   - 发行年份有效区间为 `1895..=2028`，保留 `2041 / 2049 / 2099` 未来片名年份与 `1900` 系列片名；中文内嵌 `YYYY年` 后紧跟汉字（《致1999年的自己》）属于片名正文，保留在片名中且不提取为发行年份。
   - `RELEASE_GROUP_TAIL` 仅在连字符前有空格，或剩余片名为多词且连字符前词长 `> 1` 时剥离压制组，保留 `X-Men`、`The X-Files`、`T-34`、`U-571`、`D-Day`、`K-PAX`、`G-Force`。
   - `LANG_VERSION_TAIL` 剥离末尾 `珍藏版 / 典藏版 / 收藏版 / 电视剧 / 已?完结` 与语言字幕尾缀（`韩语中字 / 繁中字幕 / 简中字幕 / 繁体字幕`）。
   - `TITLES` 支持英文侧包含全角冒号 `：`（`猫和老鼠：魔法戒指 Tom and Jerry：The Magic Ring`）。

### 2. 目录回溯与归属（`src/sync/recognizer/mod.rs`, `src/sync/parser.rs`）

1. **分类与辅助目录跳过**
   - `is_collection_or_category_folder` 跳过单个英文字母索引目录（`A~Z`）与精确匹配的国别/分类桶（`日本`、`欧美`、`国漫`、`日漫`、`港台`、`外语`、`纪录片`、`动画片`、`宇宙`、`宇宙太空` 等，仅整段相等触发，保护《日本沉没》《数码宝贝07宇宙：应用怪兽》《关口知宏中国铁道大纪行》等真实片名）；子串合集词仅保留明确合集/电影宇宙词（`合集`/`系列`/`全集`/`电影宇宙`/`漫威宇宙` 等），不包含 `宇宙`/`bdrip`/`纪录片`/`动画片`。
   - `mod.rs` 回溯时跳过纯 4 位年份子目录、年份区间、数字区间合集子目录（如 `1-12合集`、`01-20全集`）、特别篇目录，以及原始名或剥季号后命中 `is_auxiliary_subdir` 的子目录（含中英文纯语种/音轨标签 `English`/`Chinese`/`国语`/`粤语`、`S04(繁体字幕)`、`TV动画版 1080 h265 10bit`）；当文件名本身为纯语种/结构词且落于合集目录时继续向上回溯至真实作品目录（如 `大块头玛泽 Big Muzzy/1-12合集/English.avi` 归属 `大块头玛泽`，保护《The English Patient》等真实片名）。
   - 文件无独立年份且文件名片名为纯 4 位年份（`1900..=2028`，如 `吞噬星空剧场版 决战原始星/2026.2160p.WEB-DL.mp4`），且父目录为不同名的真实片名时，转作 `year` 并回溯取父目录片名（保护 `1917 (2019)`、`2012 (2009)` 及 `韩国原盘/1987.iso`）。
2. **电影分段单文件保持 `movie`**
   - 位于 `电影` 分类下且仅由 `Part 1/2`、`Disc 01/02`、`CD 1/2`、`（上）/（下）` 触发 `part_only_episode` 时，保持 `is_tv = false`。
3. **非第 1 季丢弃季播年份**
   - `is_tv && season > 1` 时不将季播年份写入整剧 `year` 与 `root_dir` 键；电影与第 1 季保留年份。

### 3. 批处理上下文收敛（`src/sync/recognizer/context.rs`）

1. **碎片收敛与护栏**
   - `电视剧 / 综艺 / 动漫` 非合集父目录下，满足 `split_dir_counts >= 3` 或 `tv_dir_counts >= 2` 且文件名不含 `剧场版`/`大电影` 时，将漏网 `::` 碎片收编回原剧集。
   - `matched_prefixed` 排除 `电影` 分类、`bd/cd/dvd/disc/uhd/hd/pt/part` 介质前缀及含 `剧场版`/`大电影` 的条目（防止将 `BD02000..BD02800` 原盘或剧场版系列误合并为剧集）。
   - `纪录片` 非合集父目录（排除 `TED / 演讲 / 百家讲坛 / 合集 / 精选`）出现 `>= 3` 个不同前导集号时收敛为剧集。
2. **`INDEX` 索引前缀剥离护栏**
   - 同级存在 `>= 2` 个索引目录时触发；汉字片名支持 `A-Z` 索引（`Z 中国好声音`），非汉字片名要求索引字符与片名首字符一致（`O Offer尽调局`、`1 100万个约定`），保护 `A Quiet Place`、`I Robot`。
3. **`resolve_stacked_episodes` 双护栏**
   - `episode_number == 1` 走常规展开；`episode_number != 1`（如续集名数字误当集号）须同时满足：占整季文件数 `>= 80%`，且能从文件名差异段提取出有效且不重复的真实集号，不走顺序编号。

### 4. 版本打分与入库契约（`src/sync/parser.rs`, `src/sync/batch_db.rs`）

1. **画质打分与标签**
   - `4K` 识别 `2160P`、`UHD`、`ULTRAHD` 及后接非英文字母的 `4K`（支持 `UHD原盘` 拿 400 分，排除 `4kyu.cc`）；介质来源识别 `原盘`。
   - 兜底 `version_tag` 剥离 `{tmdb-...}` / `[tmdbid=...]` 并清理括号，过滤纯数字、季号目录、单 ASCII 字符与未闭合括号。
2. **带日期集号保护与策略 A**
   - `dated_episode_numbers` 的 `EXPLICIT` 覆盖 `(?i)(?:(?-u:\b)EP?\d+|第\s*\d+\s*[集期话話回])`，保护带重播日期的剧集集号不被整体顺延。
   - 策略 A：仅当同步或刮削归并带来此前不存在的 `(season_number, episode_number)` 时推进 `media_works.updated_at`，洗版与多源归并不置顶首页。
   - 重解析防粘连：`local_links` 检测到未锁定文件的 `root_dir` 或 `clean_title` 因规则升级发生变化（`identity_changed`）时，跳过旧 `old_work_id` 与 `path_snapshot` 继承，避免历史错绑粘回新目录；同时 `mt`/`t`/`c` 复用查询过滤 `category <> '网盘目录'`。

---

## 三、4 级媒体识别漏斗（`migrations/002_recognition_funnel.sql`, `src/scraper/`）

| 层级 | 模块 | 触发条件 | 落库状态与 `match_tier` |
| :--- | :--- | :--- | :--- |
| **Tier 1 · 极简规则** | `sync/recognizer/`, `scraper/mod.rs` | 全量目录先走规则清洗与 `compute_parse_confidence` 评分 | 高置信直查库内复用与 TMDB；命中记 `match_tier = 1` |
| **Tier 2 · 离线词典** | `scraper/catalog_matcher.rs` | 低置信目录（`parse_confidence <= 1`）前置反查；高置信主搜未命中后置兜底 | PostgreSQL 查 `catalog_titles` 后再经 TMDB 校验；命中记 `match_tier = 2` |
| **Tier 3 · LLM 批量** | `scraper/llm.rs` | `scraper.llm_enabled = true` 且 Tier 1/2 仍未命中 | 结果永久写入 `recognition_cache('llm_parse')`；`eligible=true` 经 TMDB 校验记 `match_tier = 3` |
| **Tier 4 · 网盘目录树** | `scraper/browse_tree.rs`, `resolver.rs` | `scraper.no_match_policy = 'browse_folder'` 且前 3 级未命中或 LLM 判定 `eligible=false` | 挂入 `category = '网盘目录'` 的 `local` 作品并写入 `browse_nodes`，记 `match_tier = 4` |

### 逐层关键护栏

1. **Tier 1 刮削校验（`src/scraper/mod.rs`, `douban.rs`）**
   - `parsed_tmdb_id` 复用本地 `media_works` 时校验标题相关性与年份差（`<= 2`）；单文件目录（`ep_count <= 1 && max_season <= 1`）直查 `tv` 失败时回退 `movie`。
   - 没有明确 ID 时，置信度 `<= 1` 的目录跳过 Tier 1 按片名复用和外部搜索，交给 Tier 2 词典。同步入库仅对高置信且带年份的目录复用片名匹配结果。
   - 无年份时，归一化后不足 6 个字符的 ASCII 片名、至多 2 个汉字的中文片名跳过关键词查询。其余片名须与候选的译名或原名完全相同。合并中英文查询返回的同类型候选，仅有一个作品 ID 时才绑定；TMDB 出现多个同名 ID 时转入 LLM 或按未命中策略处理。
   - 带年份的 TMDB 搜索要求片名或原名的归一化相似度至少 75%。年份与类型吻合仍须通过片名校验。带年份剧集可对末尾单数字 `2..=9` 去尾重试（如 `家政夫三田园4`）。
   - 豆瓣 `/j/subject_suggest` 过滤 `celebrity` 影人条目，JSON-LD 解析前清理未转义 ASCII 控制字符。
2. **Tier 2 离线词典（`src/scraper/catalog_matcher.rs`, `.github/workflows/build-catalog.yml`）**
   - 词典仅来自外部数据源：GitHub Actions 每月由 `docs/sql/build_imdb_catalog.py` 合并 IMDb（`basics + akas + ratings`）与 TMDB 每日导出生成 `catalog_titles.tsv.gz` 发布到 `catalog-latest` Release；服务端启动 15 秒后及每 24 小时检查一次，空库或满 30 天时流式下载（支持 ETag `304`、`tmdb.proxy_url`、`.tsv.gz`/`.zip`/`.tsv` 魔数识别，批大小 3000 行）。亦可通过 `rx-emby import-catalog` 命令行导入。
   - 查询在 PostgreSQL 内使用 `idx_catalog_titles_exact` 与 `idx_catalog_titles_norm_trgm` 执行，不常驻应用内存。
   - 5 道匹配护栏：纯数字与 `<= 1` 字禁止匹配、英文词条校验单词边界、年份差 `<= 1`、最长匹配优先、同强度歧义直接返回 `None` 交由下层处理。
3. **Tier 3 LLM 兜底（`src/scraper/llm.rs`）**
   - 以紧凑 TSV（默认每批 60 目录）调用 OpenAI 兼容接口（兼容 CPAMC、`gpt-6-luna` / `gpt-5-mini`、SSE 与非流式响应、`reasoning_effort` 留空时不传字段）。
   - 配额保护：支持每日目录上限（`llm_daily_limit`）、批间冷却（`llm_min_interval_sec`）、HTTP 429/503/529 自动熔断 15 分钟，并提供只读 10 条 Dry-Run 接口（`POST /api/admin/llm/dry-run`）。
   - 验证门禁：LLM 仅输出清洗后的 `(eligible, media_type, title_zh, title_en, year)`，由系统回查本地复用与 TMDB 校验后再绑定，不接受 LLM 直接指定 `tmdb_id`。
4. **Tier 4 网盘目录树（`src/scraper/browse_tree.rs`, `src/web/emby_api/{views,items/list,items/detail}.rs`）**
   - `browse_nodes` 预计算物理目录祖先链与叶子节点，目录节点与叶节点使用分离前缀哈希（`d:` / `f:`）防路径碰撞。
   - 严格隔离海报墙：后台「海报墙 → 全部媒体」、总览统计 `refresh_stats_snapshot()`、Emby 首页最近添加/全局列表与智能视图均过滤 `category <> '网盘目录'`；当 `scraper.no_match_policy = 'browse_folder'` 时不再回退 `auto_local`。
   - Emby 侧暴露独立视图 `lib_folders`（「网盘目录」）与 `bdir_<node_id>`，按 `idx_browse_nodes_parent` 分页查询并配 512 容量 Moka `browse_node_cache`。
   - 叶节点支持两种方式转正入海报墙：`POST /api/admin/browse-nodes/:id/promote`（绑定 TMDB/豆瓣/Bangumi 并记 `manual_override`）或 `POST /api/admin/browse-nodes/:id/promote-local`（无 TMDB 条目直接转为指定分类的锁定本地作品），均自动从 `browse_nodes` 移除并裁剪空祖先。

---

## 四、回归测试命令

```bash
# 识别与 4 级漏斗单元测试（每次改动后必跑）
cargo test --bin rx-emby sync::recognizer::tests
cargo test --bin rx-emby scraper::title_search_tests
cargo test --bin rx-emby scraper::catalog_matcher::tests
cargo test --bin rx-emby scraper::llm::tests
cargo test --bin rx-emby scraper::browse_tree::tests

# 70 万行级离线全库解析对比审计
cargo run --release -- audit-parse <strm.txt> --diff-snapshot <baseline.tsv>

# 全量编译校验
cargo check
```

每新增或调整一条规则，在对应测试模块同步补充至少 1 条正例与 1 条防误伤反例。
