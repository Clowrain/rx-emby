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
   - 规则：原盘与字幕组方括号噪音由 `BRACKET_NOISE`（含 `ac3/aac/dts/truehd/atmos/avc/720p/60fps/gb/jp/chs/cht/mp4/mkv/原盘/diy/字幕` 等关键词）定点剥离；剥离后清理残留空括号（`\[\s*\]` / `【\s*】`），在后接真实片名时剥离纯英文/符号字幕组前缀 `[VCB-Studio]`，并将 `中文[英文]`（如 `四海鲸骑Ⅰ[Beyoud the Ocean Ⅰ]`）自动拆分为 `clean_title` 与 `en_title`。
2. **`PAIR` / `EP` / `SEASON` 替换时保留前后边界汉字**
   - `PAIR` 支持 `S\d+E\d+` 紧贴中文（如 `小公主苏菲亚.S03E14神秘的图书馆`），`SEASON` 支持紧贴中文的 `S\d+`（如 `高分少女S2`）；`replace_all` 必须保留前后捕获字符，防止吞掉片名汉字（如把 `高分少女S2` 截成 `高分少`）。
3. **季号与集号范围护栏**
   - `PAIR` 支持 4 种形态：`S(\d{1,2})E(\d{1,4})`、`SE(\d{1,2})[._-](\d{1,3})`（如 `SE01.01`）、4 位紧凑季集 `S(0\d|[12]\d)(0[1-9]|[1-9]\d)`（如 `S0212`、`S0140`、`s0519`）、`(\d{1,2})x(\d{1,3})`；
   - `PAIR` 季号限定 `0..=50`，集号支持 `1..=2000`（兼容《哆啦A梦》`S02E1964` 等超长篇，同时通过 `TECH` 与 `sn <= 50` 拦截 `1920x1080`、`3840x2160` 等分辨率）；
   - `PAIR` 与 `EP` 在集号后兼容修订号 `v\d+`（如 `S01E12v2`）与分段字母 `[a-e](?:[,&+\-]?[a-e]){0,2}`（如 `e15a`、`e15b,c`、`e15ab`），范围限定在 `a-e`，不放宽到 `p/k/m/x/h`；
   - `EP` 方括号纯数字 `\[(\d{1,4})\]` 排除 `1900..=2099` 并在 `replace_all` 中原样保留，防止 `[飞艇][1931]...iso`、`[太极拳][1974]...iso` 等电影年份被误作集号收编进原盘合集目录。
4. **`PART`（上/中/下）优先保留已有集号**
   - 仅当 `episode.is_none() && loose(&s).is_none()` 时才将 `（上）/（中）/（下）` 兜底为集号 `1/2`，保留前导集号（如 `41. 消失的雨林（下）`、`60 五宗选拔（下）`）。
5. **特别篇 `SPECIAL` 与 `OP_ED_SPECIAL` 护栏**
   - 判定前先用 `DISC_EXTRA_DESC` 剥离蓝光原盘正片描述（`全花絮中字`、`花絮中字`、`附赠花絮`、`精彩花絮` 等），避免蓝光原盘正片被误判为 `S00`；
   - 已明确标注正片季集号（`explicit_season_ep == true`，如 `My.Special.Girl.S01E01`、`Glory.of.Special.Forces.S01E45`、`神秘博士幕后揭秘 - S08E01`）保留原季集号，不被 `Special`/`特别`/`幕后` 覆写为 `S00`；
   - 独立 `OP / ED / NCOP / NCED`（无正片集号）归入 `S00`，避免混入 `S01` 与正片叠集。
6. **`loose()` 与 `bare_episode()` 过滤护栏**
   - `loose()` 过滤 `DATE`、`SERIES_HINT`、`TECH`（含 `960x720`、`1432x1068`）、4 位 `YEAR` 以及前导 4 位 `MMDD` 综艺月日（如 `0925第01期`、`1124-第1期`、`0816第1期上`）；
   - `bare_episode()` 支持纯数字加画质或语言尾缀（如 `01_4K`、`02.1080p.H265`、`02 1080`），剥离后若仍残留片名文字（如 `01.千与千寻.1080p`）则返回 `None`。
7. **年份与标题尾缀护栏**
   - 发行年份有效区间限定 `1895..=2028`，保留 `2041 / 2045 / 2049 / 2099` 等未来片名年份，并保护 `The Legend of 1900`、`唐探1900`、`巴黎警局1900`；
   - `RELEASE_GROUP_TAIL` 仅在连字符前有空格或剩余片名为多词标题时剥离压制组，保留 `X-Men`、`T-34`、`U-571`、`D-Day`、`K-PAX`、`G-Force` 等连字符片名；
   - `LANG_VERSION_TAIL` 剥离末尾 `珍藏版 / 典藏版 / 收藏版 / 电视剧 / 已?完结` 及语言版本词；
   - `TITLES` 支持英文侧包含全角冒号 `：`（正确拆分 `猫和老鼠：魔法戒指 Tom and Jerry：The Magic Ring`）。

### 2. 目录回溯与归属（`src/sync/recognizer/mod.rs`, `src/sync/parser.rs`）

1. **分类与辅助目录跳过**
   - `is_collection_or_category_folder` 跳过单个英文字母索引目录（`A~Z`），避免将 `.../C/从零开始的异世界生活...OVA.iso` 误绑为动画《金钱掌控》（原名 `C`）；
   - `mod.rs` 回溯时跳过纯 4 位年份子目录（如 `M 毛雪汪 2021-2023/2021`）、年份区间、辅助子目录与特别篇目录。
2. **电影分段单文件保持 `movie`**
   - 位于 `电影` 分类路径下且仅由 `Part 1/2`、`Disc 01/02`、`CD 1/2`、`（上）/（下）` 触发 `part_only_episode` 时，保持 `is_tv = false`（保护《暮光之城4：破晓（上）》《赤壁（下）》《甘地传 Disc 02》）。
3. **非第 1 季丢弃季播年份**
   - 当 `is_tv && season > 1`（如 `中国好声音 第12季（2023）`、`奇葩说第6季2020`）时，目录或文件携带的年份属于该季播出年而非 TMDB 第 1 季首播年，不写入整剧 `year` 与 `root_dir` 键；电影与第 1 季保留年份。

### 3. 批处理上下文收敛（`src/sync/recognizer/context.rs`）

1. **碎片收敛与护栏**
   - `电视剧 / 综艺 / 动漫`（不含电影、剧场版）的非合集父目录下，若 `split_dir_counts >= 3` 或 `tv_dir_counts >= 2` 且当前文件名不含 `剧场版`/`大电影`，将漏网 `::` 碎片收编回原剧集；
   - `纪录片` 非合集父目录（排除 `TED / 演讲 / 百家讲坛 / 合集 / 精选`）出现 `>= 3` 个不同前导集号（`018 xxx`、`06 yyy`）时收敛为剧集。
2. **`INDEX` 索引前缀剥离护栏**
   - 仅在同级存在 `>= 2` 个索引目录时触发；汉字开头支持 `A-Z` 索引（`Z 中国好声音`），非汉字开头要求索引字符与片名首字符一致（`O Offer尽调局`、`1 100万个约定`），避免误伤 `A Quiet Place`、`I Robot`。
3. **`resolve_stacked_episodes` 双护栏**
   - `episode_number == 1` 维持原有展开逻辑；
   - `episode_number != 1`（续集名数字误当集号，如 `僵尸道长2` 全叠 `E02`）必须同时满足：① 占整季文件数 `>= 80%`；② 能从文件名差异段抽出有效且不重复的真实集号，不走 `1, 2, 3...` 顺序编号，避免误伤单集多版本。

### 4. 版本打分、入库与刮削（`src/sync/parser.rs`, `src/sync/batch_db.rs`, `src/scraper/`）

1. **画质打分与标签（`src/sync/parser.rs`）**
   - `4K` 识别 `2160P`、`UHD`、`ULTRAHD` 及后接非英文字母的 `4K`（支持 `UHD原盘` 拿 400 分，排除 `4kyu.cc` 等域名误判）；介质来源识别 `原盘`；
   - 兜底 `version_tag` 清理中英文括号 `【】（）《》` 且要求含有效字母或汉字，避免产出 `version_tag = "【"`。
2. **带日期集号保护与策略 A（`src/sync/batch_db.rs`）**
   - `dated_episode_numbers` 的 `EXPLICIT` 覆盖 `(?i)(?:(?-u:\b)EP?\d+|第\s*\d+\s*[集期话話回])`，防止带重播日期的剧集（`Ep01.20130814`、`20250111期-第1期上`）被整体顺延顶出官方集号范围；
   - 策略 A：增量同步与刮削归并仅在新增此前不存在的 `(season_number, episode_number)` 时推进 `media_works.updated_at`，洗版或多源归并不触发首页置顶。
3. **刮削校验（`src/scraper/mod.rs`, `src/scraper/douban.rs`）**
   - `parsed_tmdb_id` 复用本地 `media_works` 时校验标题相关性；单文件目录（`ep_count <= 1 && max_season <= 1`）直查 `tv` 失败时回退 `movie`；
   - `search_tmdb_titles` 主搜（`score > 0`）无命中时，启用两类兜底：① 带精确年份（`search_year == year`）且结果 `<= 3` 条、首条年份与类型完全一致的跨语种/别名直采；② `tv` 剧集末尾单数字 `2..=9`（如 `家政夫三田园4`）去尾数字重试；
   - 豆瓣 `/j/subject_suggest` 过滤 `celebrity` 影人条目，JSON-LD 解析前清理未转义 ASCII 控制字符。

---

## 三、回归测试命令

```bash
# 运行全部识别与打分回归测试（每次改动后必跑）
cargo test --bin rx-emby sync::recognizer::tests

# 全量编译校验
cargo check
```

回归测试维护在 `src/sync/recognizer/tests.rs`；每新增或调整一条规则，同步补充至少 1 条正例与 1 条防误伤反例。
