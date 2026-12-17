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
| 4. 目录回溯与归属 | `src/sync/recognizer/mod.rs` | 向上跳过辅助、纯年份、年份区间、单字母与国别分类桶目录，输出 `is_special`、`is_tv`、`root_dir`、`year` 与路径冲突原因 |
| 5. 批处理上下文收敛 | `src/sync/recognizer/context.rs` | 按物理目录区分剧集、电影、附加内容和待定目录，折叠季集目录，剥离索引前缀，拆分叠集并标记碰撞 |
| 6. 打分、入库与 4 级漏斗刮削 | `src/sync/parser.rs`, `batch_db.rs`, `src/scraper/` | 画质版本打分、`dated_episode_numbers` 对齐、策略 A `updated_at` 推进、Tier 1~4 漏斗解析与校验 |

---

## 二、逐模块规则与护栏

### 1. Token 扫描（`src/sync/recognizer/tokens.rs`）

1. **入口校验与过滤**
   - `parse_with_review` 按首个 `#` 分隔索引与物理路径，无分隔符时整行作为物理路径。默认 `sync.ignore_left_path = true`，只使用右侧，左侧不提供片名、年份、外部 ID 或冲突证据。右侧去掉查询串并去除首尾空白后，拒绝以 `/` 结尾的目录或截断路径 以及无 `#`、无前导 `/`、无 `://` 且无有效扩展名的截断文本（返回 `invalid_path`）。
   - `DATE` 同时支持 `-`、`.`、`/`、`|` 日期分隔符，并在显式分隔符下支持单位数月/日（如 `2024|12|23`、`2025|2|22`），避免目录整理日期触发年份冲突。
2. **方括号噪音定点剥离（`PROMO_TAIL` 保留 `][`）**
   - `BRACKET_NOISE`（音频/编码/分辨率/原盘/字幕组/语言/完结词）、`PAREN_NOISE`、`BRACKET_EP_RANGE`（`[01-156]`、`[1-150]`）与 `LEADING_INDEX_BRACKET`（前导 `【07】`）定点剥离噪音；`LEADING_SUBGROUP` 支持剥离前导字母/符号字幕组方括号（兼容 `[DMG][Title]` 紧邻形式，排除纯数字括号并要求剩余文本含字母）；保留 `PROMO_TAIL` 对 `][` 的中立，避免切残 `[怪异家族][第001集]`、`[蜡笔小新][1063]` 等方括号集号。
   - `SERIES_HINT` 在噪音括号剥离前完成判定；方括号内含显式 `SxxExx`（如 `[过把瘾][...S01E03...AVC...]`）时保留该块交由 `PAIR` 提取。
   - `trim()` 仅剥离成对包裹整串的外层括号或孤立半边括号，保留合法配对括号。
   - `TECH` 按首字符拆分左边界：字母开头词（`HD1080P`、`BD720P`、`H265`、`mytvsuper源码`）允许紧贴数字（兼容 `倚天屠龙记1994H265` 与 `S01E01HD1080P`）；数字开头词（`10bit`、`60fps`、`1080p`、`4k`、含两侧可选空格的 `1080 X 1920` 分辨率）要求非字母数字左边界，防止把 `10bit` 拆残为 `1` 或把 `1920` 误作年份。
2. **季集替换保留边界汉字**
   - `PAIR` 支持 `S\d+E\d+` 紧贴中文（`小公主苏菲亚.S03E14神秘的图书馆`），`SEASON` 支持紧贴中文的 `S\d+`（`高分少女S2`）；`replace_all` 保留前后捕获字符。
3. **季号与集号范围护栏**
   - 扫描前将全角数字转成 ASCII 数字。`第N回` 与 `第N集` 共用阿拉伯数字和中文数字规则。`Episode` 忽略大小写，单行仅接受补零或数值至少为 10 的集号（范围 1～5000），避免把单部电影的 `Episode 1` 当成剧集。批处理可将未补零的单数字计入同级证据。
   - 仅 `scan_file` 在没有 `PAIR`、`EP` 或有效 `Episode` 时补认 `001话`、`01集`、`01期` 等前导零的 2～4 位正数。排除紧接数字、前有「全、共、第、更新至」或后接「全、完」的匹配，目录名不启用此规则。
   - `PAIR` 支持 `S(\d{1,2}|(?:19|20)\d{2})E(\d{1,4})`、`SE(\d{1,2})[._-](\d{1,3})`、4 位紧凑季集 `S(0\d|[12]\d)(0[1-9]|[1-9]\d)`、`(\d{1,2})x(\d{1,3})`。
   - 显式 `SxxExx` 季号支持 `0..=80` 与 4 位年份季号 `1900..=2099`（兼容《霹雳布袋戏》`S62E06`、`S80E19` 及《猫和老鼠》`S1950E49`），显式 `season` 前缀同步支持 `Season 1950` 季目录，`xxXyy` 季号限定 `0..=50`；集号支持 `1..=5000`（兼容《哆啦A梦》`S02E1964`、《爱·回家之开心速递》`S01E2808`），同时配合 `TECH` 拦截 `1920x1080` 等分辨率。
   - `EP` 支持 TVB `Ch002` 格式（非字母数字左边界，避开 `5.1Ch` 声道）；`TMDB` 提示 ID 同时支持 `{tmdb-123}` 与 `[tmdbid=123]`；`LEADING_NUMBER` 兼容全角点 `．`（`01．星际穿越`）。
   - `PAIR` 与 `EP` 在集号后支持修订号 `v\d+`（`S01E12v2`）与分段字母 `[a-e](?:[,&+\-]?[a-e]){0,2}`（`e15a`、`e15b,c`），字母范围限定 `a-e`。
   - `EP` 方括号纯数字 `\[(\d{1,4})\]` 排除 `1900..=2099` 并在 `replace_all` 中原样保留，防止 `[飞艇][1931]...iso` 等年份被误作集号。
4. **`PART`（上/中/下）优先保留已有集号**
   - 仅当 `episode.is_none() && loose(&s).is_none()` 时将 `（上）/（中）/（下）` 兜底为集号 `1/2`，保留 `41. 消失的雨林（下）` 等前导集号。
5. **特别篇 `SPECIAL` 与 `OP_ED_SPECIAL` 护栏**
   - 判定前先由 `DISC_EXTRA_DESC` 剥离蓝光原盘正片花絮描述（`全花絮中字`、`附赠花絮` 等），并剥离 `+OVA` / `+SP` / `+特别篇` / `+番外` 等合集增量后缀（`BUNDLE_PLUS_EXTRA`），避免整部正片被目录合集后缀传染为 `S00` 且跳过作品目录。
   - `explicit_season_ep == true`（`My.Special.Girl.S01E01`、`神秘博士幕后揭秘 - S08E01`）保留原季集号；位于 `电影` 路径、无任何季集与剧集提示、且上级与文件名均不含显式特别篇目录/编号（`Specials`/`SP01`/`OVA`/`OP`/`ED`）而带独立片名（《特殊身份 Special ID》、`特别篇：X进化`、`银河护卫队：圣诞特别篇`）时不强转为 `S00` 剧集。
   - `SERIES_HINT` 同步识别 `S1-3` / `S01-S02` 等季区间标记，避免残留 `-3` 进入片名。
   - 独立 `OP / ED / NCOP / NCED`（无正片集号）归入 `S00`；带编号特别篇（`SP31`、`OVA05`、`OAD 2`）由 `SPECIAL_NUM` 提取为 `S00E{N}`。
6. **`loose()` 与 `bare_episode()` 过滤护栏**
   - `loose()` 过滤 `DATE`、`SERIES_HINT`、`TECH`（含 `960x720`、`1432x1068`）、4 位 `YEAR` 与前导 4 位 `MMDD` 综艺月日（`0925第01期`、`1124-第1期`）。
   - `bare_episode()` 仅匹配纯数字及画质/语言尾缀（`01_4K`、`02.1080p.H265`），若剥离后仍有片名文字（`01.千与千寻.1080p`）返回 `None`。
7. **年份与标题尾缀护栏**
   - 发行年份有效区间为 `1895..=2028`，保留 `2041 / 2049 / 2099` 未来片名年份与 `1900` 系列片名；年份匹配采用非吞分隔符边界，避免连续相邻年份（如 `Death.Race.2000.1975`）漏配真实发行年；中文内嵌 `YYYY年` 后紧跟汉字（《致1999年的自己》）保留在片名中且不提取为发行年份；年份区间的结束年（如 `1800-1959`、`2013-2021`）不提取为单部发行年份。
   - `RELEASE_GROUP_TAIL` 仅在连字符前有空格，或剩余片名为多词且连字符前词长 `> 1` 且连字符后组名长度 `> 1` 时剥离压制组，保留 `X-Men`、`The X-Files`、`T-34`、`U-571`、`D-Day`、`K-PAX`、`G-Force` 与 `游戏王ARC-V`。
   - `LANG_VERSION_TAIL` 剥离末尾 `珍藏版 / 典藏版 / 收藏版 / 电视剧 / 已?完结` 与语言字幕尾缀（`韩语中字 / 繁中字幕 / 简中字幕 / 繁体字幕`）。
   - `title_key` 按内置字符表归一常见繁简字（如「愛、劇、臺」），用于片名比较和分组。中英文拆分时若左段以 ASCII 字母结尾，放弃此次拆分，保留混合片名中的 `High Kick` 等完整短语。
   - `TITLES` 支持英文侧包含全角冒号 `：`（`猫和老鼠：魔法戒指 Tom and Jerry：The Magic Ring`）。

### 2. 目录回溯与归属（`src/sync/recognizer/mod.rs`, `src/sync/parser.rs`）

1. **分类与辅助目录跳过**
   - 单字母索引与国别、分类目录按整段匹配。合集标记须为独立目录、括号标签或明确后缀（如「【合集】爷青回」「1-12合集」「系列电影」）。保留片名内部的「宇宙」「系列」等字样，例如《数码宝贝07宇宙：应用怪兽》。
   - `mod.rs` 回溯时跳过纯 4 位年份子目录、年份区间、数字区间合集子目录（如 `1-12合集`、`01-20全集`）、特别篇目录、前导季号+副标题/分季子目录（如 `第2季：特工世界`、`S02 炎炎消防队 贰之章`、`SE05（15集）1080P`，且要求上级存在非分类/非合集目录），以及原始名或剥季号后命中 `is_auxiliary_subdir` 的子目录（含中英文纯语种/音轨标签 `English`/`Chinese`/`国语`/`粤语`、`S04(繁体字幕)`、`TV动画版 1080 h265 10bit`）；单字母索引前缀统一交由第 5 阶段批处理上下文（`>= 2` 同级目录共识）安全剥离，不在单行扫描阶段硬猜；当文件名本身为纯语种/结构词且落于合集目录时继续向上回溯至真实作品目录（如 `大块头玛泽 Big Muzzy/1-12合集/English.avi` 归属 `大块头玛泽`，保护《The English Patient》等真实片名）。
   - 文件无独立年份且文件名片名为纯 4 位年份（`1900..=2028`，如 `吞噬星空剧场版 决战原始星/2026.2160p.WEB-DL.mp4`），且父目录为不同名的真实片名时，转作 `year` 并回溯取父目录片名（保护 `1917 (2019)`、`2012 (2009)` 及 `韩国原盘/1987.iso`）。
2. **电影分段单文件保持 `movie`**
   - 位于 `电影` 分类下且仅由 `Part 1/2`、`Disc 01/02`、`CD 1/2`、`（上）/（下）` 触发 `part_only_episode` 时，保持 `is_tv = false`。
3. **非第 1 季丢弃季播年份**
   - `is_tv && season > 1` 时不将季播年份写入整剧 `year` 与 `root_dir` 键；电影与第 1 季保留年份。当分季目录与父目录同名（如 `沉默的天使.S01-S02.../沉默的天使.S01...`）时，分季 `root_dir` 键不附带季播年份，避免 S01 与 S02 分裂。
4. **归属不明的文件**
   - 无年份、无外部 ID 的电影候选若与作品目录不同名，或位于集数范围目录下且缺少明确季集信息，交给 LLM 复核。文件名中的多集范围（如 `Parts1to6`、`第1-6集`）也触发复核。单集文件不会仅因上级目录标有集数范围而降级。
   - 位于 `电视剧`、`动漫`、`纪录片`、`综艺` 分类下且缺少季集线索的纯数字文件名（1~3 位，如单行样本测试中的 `01.mkv`、`37.mp4`）先标记为缺少季集或同级上下文并降级复核；批量扫描若同目录存在相邻集号并升级为 `tv`，则自动清除该复核原因。同一类剧集分类下无季集却自带年份且与有效作品目录不同名的文件也触发 `目录与文件的片名冲突`，避免误按高置信度电影放行。
   - 同级文件按物理目录检查。有效作品目录下混有多个片名时，无年份、无 ID 的电影候选保留各自路径，禁止直接绑定。按连续集号归并后的分集副标题不再视为独立电影片名。清洗后仍含编码、压制组或语言标签（如 `HR-HDTV`、`蓝光原盘`、`双语中字`、`双语字幕`、`国英双语` 等）的片名需要复核。

5. **物理路径与索引 ID**
   - 右侧物理路径决定目录归属和季集；确定首个有效作品目录后仍继续向上扫描剩余父级目录以防漏检跨层互斥外部 ID。仅当 `sync.ignore_left_path = false` 时才读取左侧路径，将全部路径段的外部 ID 收集与互斥冲突检测和片名/年份采纳解耦：先全段检出同类外部 ID 互斥冲突，再按同段片名与年份一致性（相差至多 1 年）决定是否采纳。独立 ID 段不得借用父目录证据。左右同类 ID 不一致时保留物理路径 ID 并标记复核与独立冲突标记。
   - `is_bare_or_tech_filename` 区分剧集集号前缀（`S01E01`/`EP01`/`第08集`，允许后接分集副标题）与电影分段/光盘前缀（`CD1`/`DISC 1`/`PART 1`）；后者剥离后若仍有独立有效片名（如 `CD1.星际穿越.mkv`），不得吞掉片名并误归并父目录，应保留片名冲突证据交由 LLM 裁决。
   - 纯 `{tmdb-xxx}` / `tt...` 目录配合纯技术/裸文件名（如 `/电影/{tmdb-27205}/1080p.mkv`）在具备唯一合法外部 ID 且无冲突时不得返回 `unrecognized_title` 丢弃，而是保留占位片名并记为低置信度复核，确保安全进入后续链路或 Tier 4。历史占位片名通过同一套 Token 规则补提，已有年份优先，年份冲突不覆盖，补名不提升置信度或清除冲突。

### 3. 批处理上下文收敛（`src/sync/recognizer/context.rs`）

1. **目录树与三类确定结果**
   - `refine` 按物理父目录聚合直接文件，另建子目录集合。子树文件不计入父目录的文件数。判定依据是结构和同级证据，无需写死片库路径或作品名。下列大写名称表示规则类别，实际返回值见括号。
   - **CERTAIN_EXTRAS**（`non_film`）优先。任一祖先整段匹配 `Extras`、`Featurettes`、`Bonus`、`Behind the Scenes`、`Deleted Scenes`、花絮、特典或幕后（英文忽略大小写），整棵子树按附加内容处理。
   - **单集目录**须为仅含一个文件的叶目录。同级至少有 3 个这样的叶目录，且可提取纯集号的单文件叶目录占全部子目录至少 70%，才将命中项折叠到父目录。带片名、季号或仅有分段标记的目录不算纯集号。
   - **年份与分季**。纯四位年份（1900～2099）叶目录仅在独生或另有年份兄弟，且有剧集、裸集号或文件与父目录同名证据时向上折叠。前导季号和可识别的 SE 季目录可直接上折。其余带剧名的分季须与父目录同名，或至少两个同级子目录全部带季号且剧名键一致，否则按父路径和剧名生成独立逻辑键。
   - **单文件**有季集目录结构或日期时按剧集处理。否则文件自带年份且无显式集号和季号时按 `single_movie` 处理，其余保留单行结果。下列比例均以同目录直接文件数为分母，年份只统计文件自身的 `file_year`。
   - **CERTAIN_TV**（`tv_folder`）优先于电影。季集目录结构、任一完整日期、至少两个且覆盖半数的显式集号或季号（含单数字 `Episode`），或覆盖半数且至少两个不同值的裸集号，任一即可判剧。另有以下同级序列规则。
     - 合法 `YYMMDD` 覆盖至少 70% 且有至少 3 个不同日期时，补齐缺失的 `air_date`，清除命中文件的年份证据。
     - 至少 4 个文件且最多一种年份时，开头的字母加集号须覆盖至少 70%，字母至少两种且连续，按 A=1、B=2、C=3 分季（如 `A01` 至 `C16`）。至少 4 个文件全部含数字加上或下且两者均出现时，取该数字作集号。
     - 最多一种年份时，`infer_sequence` 固定数字前后的文本，只允许一个数字位置形成序列。副标题不同时，所有文件须在相同非空前缀后紧接唯一有效数字。候选组覆盖至少半数文件，至少两个不同集号连续无缺口，且有至少 10 个不同集号或组内至少 30% 补零。排除年份、常见分辨率和纯分段标记，多个序列同时成立时放弃推断。
     - 已判剧后，非显式的三位前导数字可按季集拆分，要求首位覆盖至少两季、后两位均在 01～35。非季集结构目录保留混装电影。无显式集号和日期的文件若含「剧场版」「大电影」或自带与共同年份不同的年份，单独按电影分组。共同年份优先取作品目录年份，其次取超过半数文件共有的年份。
   - **CERTAIN_MOVIE**（`movie_bucket`）按物理目录、片名键和文件年份分组。同名多版本可共用一组。以下任一条件成立即可，片名数按非空键去重。
     - 至少 3 种年份且片名数占比至少 65%，或至少 4 个文件且带年份比例至少 70%、片名数占比至少 75%。两种情况均排除全部片名共享相同前 6 个字符的目录。
     - 至多 3 个文件且至少两种年份、两个片名，或至多 4 个文件且片名全部非空、归一后只有一个片名。
   - **AMBIGUOUS**（`pending_classify`）保留未能定性的多文件物理目录，按下节两阶段流程处理。
2. **`INDEX` 索引前缀剥离护栏**
   - 同级存在 `>= 2` 个索引目录时触发；汉字片名支持 `A-Z` 索引（`Z 中国好声音`），非汉字片名要求索引字符与片名首字符一致（`O Offer尽调局`、`1 100万个约定`），保护 `A Quiet Place`、`I Robot`。
3. **`resolve_stacked_episodes` 双护栏**
   - 同季至少 3 个不同文件名挤在同一集时，只有去除最长公共前缀和后缀（LCP/LCS，边界回退至完整数字）后的差异段能为每个文件提供互不重复的集号才拆分。显式季集号保持原样，缺少数字证据时不按文件名排序编号。非 E01 还要求该组占整季文件数至少 80%。

4. **同集碰撞**
   - `mark_collisions` 只统计已定性剧集中无日期、无显式集号、无裸集号且落在 S00E01 或 S01E01 的文件。同物理目录、同季至少有 3 个不同非空片名键时，标记该物理目录的剧集记录，按逻辑目录汇总写入 `sync_folders.episodes_unresolved`。刮削入口对该标记或「非影视合集目录」直接调用 `route_tier4`，跳过片名清洗和正式作品匹配。默认挂网盘目录，`archive` 按归档策略处理。

### 4. 目录定性与入库契约（`src/sync/batch_db.rs`, `src/scraper/llm.rs`）

1. **同步定性**。按去除空路径段的物理目录生成 `dir_shape:<xxh3_64 十六进制>`，查询 `recognition_cache.cache_kind = 'dir_shape'`，仅复用 `content_hash` 一致的三种合法结果。未命中时用目录名查剧集，按路径排序取首、中、末文件名查电影。`catalog_titles` 须类型和规范片名完全相同，双方有年份时最多相差 1 年。命中至少两部电影且至少两个不同片名时拆电影，仅命中一部剧且无电影时判剧。同步缓存判定结果，未定性且未绑定的目录写入 `pending_classify`。
2. **后台定性**。普通队列排空后，优先于 Tier 3 片名清洗，共用 LLM 配额。按小写扩展名和数字替换为 `#` 的小写文件名主干分层，轮流分配最多 10 个名额，层间和层内等距取样。输入目录编号、路径、文件数和样本，只接受以下三种结果。缺失结果延迟 1 小时重试。事务锁行复核目录、状态、绑定、锁定、忽略标记及实时指纹，缓存和目录变更原子提交。
   - `tv_folder` 重算季集和日期，更新碰撞标记并转入 `pending`。
   - `movie_bucket` 按电影键拆分并迁移文件，移除旧网盘叶子，仅在原目录无剩余文件时删除原目录。
   - `non_film` 标记「非影视合集目录」并直接调用 `route_tier4`。

### 5. 版本打分与入库契约（`src/sync/parser.rs`, `src/sync/batch_db.rs`）

1. **画质打分与标签**
   - `4K` 识别 `2160P`、`UHD`、`ULTRAHD` 及后接非英文字母的 `4K`（支持 `UHD原盘` 拿 400 分，排除 `4kyu.cc`）；介质来源识别 `原盘`。
   - 兜底 `version_tag` 剥离 `{tmdb-...}` / `[tmdbid=...]` 并清理括号，过滤纯数字、季号目录、单 ASCII 字符与未闭合括号。
2. **带日期集号保护与策略 A**
   - 同步的 `dated_episode_numbers` 与刮削的 `align_dated_episodes` 共用 `tokens::has_explicit_episode_token`。含 `S01E07`、`S1E7`、`S0107`、`SE01-07`、`01x07`、`EP07`、`[07]`、`Ch07` 与中文数字集号（如 `第07集`、`第七集`）的记录不按日期改号，`1920x1080` 等分辨率与 `[2024]` 年份不算集号。
   - 同段、物理父子、左右、同目录或同 `path_hash`/同逻辑文件去重聚合出现多个不同 TMDB/IMDb ID 时，清空冲突 ID 并按目录逻辑或持久化独立字段 `sync_folders.external_id_conflict`（不被 `index_conflict` 或其他 `parse_reason`/`conflict_reason` 覆盖）。增量同步直接写入本次解析的外部 ID（含显式置空）与冲突标记，并在未锁定目录的识别证据变化时对 `no_match`、`conflict`、`failed` 重新置为 `pending` 并清空重试次数和时间。
   - 并发防错绑闭环：选批与刮削入口均计算实时有效指纹（`content_hash <> 0` 用原值，`content_hash = 0` 时基于 `sync_files` 的 `path_hash`/`season_number`/`episode_number`/`file_name`/`COUNT(*)` 计算确定性指纹）；LLM 写缓存、正式绑定、网盘归档、`no_match` 与 `failed` 回写均在锁定 `sync_folders` 行后重算并复核有效指纹，变更即回滚退出。
   - 同步发生目录迁移并清理空物理目录时，同步移除关联 `browse_nodes` 叶节点并标记 `browse_changed`，触发空祖先裁剪与目录缓存失效。
   - 策略 A：删除失效旧文件前先快照受影响作品原有的 `(season_number, episode_number)` 集合，仅当同步或刮削归并带来此前不存在的新分集时推进 `media_works.updated_at`，洗版与多源归并不置顶首页。
   - 人工锁定和人工映射优先。未锁定文件的归属或片名变化时，跳过旧绑定与路径快照。所有非人工自动复用分支（同步 `local_links`/`group_links` 与刮削 `ReusableWorks`）统一要求 `metadata_source = 'tmdb' AND tmdb_id IS NOT NULL AND category <> '网盘目录'`，并核对类型、ID、年份和片名；仅凭路径快照或历史绑定不能复用无年份作品。
   - `match_tier` 一致性：`pending`、未建网盘叶子的 `no_match`（如 `archive` 策略）、退回待处理与人工绑定统一置 `match_tier = 0`，仅真实挂入 `browse_nodes` 叶子时置 `4`。

---

## 三、4 级媒体识别漏斗（`migrations/002_recognition_funnel.sql`, `src/scraper/`）

| 层级 | 模块 | 触发条件 | 落库状态与 `match_tier` |
| :--- | :--- | :--- | :--- |
| **Tier 1 · 极简规则** | `sync/recognizer/`, `scraper/mod.rs` | 高置信度可复用或搜索，中置信度仅精确搜索 | 命中记 `match_tier = 1` |
| **Tier 2 · 离线词典** | `scraper/catalog_matcher.rs` | 中、高置信度的 TMDB 片名搜索无结果且没有歧义 | PostgreSQL 查 `catalog_titles` 后再经 TMDB 校验；命中记 `match_tier = 2` |
| **Tier 3 · LLM 批量** | `scraper/llm.rs` | `scraper.llm_enabled = true` 且目录置信度低、存在歧义或常规搜索未命中 | 结果按内容指纹和格式版本写入 `recognition_cache('llm_parse')`；`eligible=true` 经 TMDB 校验记 `match_tier = 3` |
| **Tier 4 · 网盘目录树** | `scraper/browse_tree.rs`, `resolver.rs` | `scraper.no_match_policy = 'browse_folder'` 且前 3 级未命中或 LLM 判定 `eligible=false` | 挂入 `category = '网盘目录'` 的 `local` 作品并写入 `browse_nodes`，记 `match_tier = 4` |

### 逐层关键护栏

1. **Tier 1 刮削校验（`src/scraper/mod.rs`, `douban.rs`）**
   - 高置信度（3）要求目录证据一致，并具备外部 ID 或可用片名和年份。ID 直查仍校验年份及可用片名。仅单集且最多第 1 季的目录允许尝试电影类型。目录内出现 IMDb ID 时，自动复用须经 TMDB 同类型唯一反查。若同时有 TMDB ID，两者必须一致。
   - 路径 `{tmdb-xxx}` 直查须核对 ID、类型、年份及有效片名。本地译名和原名不能通过时，远端详情还核对 `alternative_titles` 的电影 `titles` 或剧集 `results`。详情不符或 404 时，若片名有效且无 IMDb 约束，本轮清除候选 TMDB ID，按原有搜索权限降级，后续 LLM 也不沿用错 ID。泛名或另有 IMDb 约束时返回 `NoMatch`，其他请求错误向上传递。
   - 按年分目录的日播节目可能跨季。允许片名搜索且有年份的剧集先取最早 10 个不同 `air_date`，至少 3 个有效日期且其中一个落在目录年份时，按剧名不限年份查 TMDB。仅处理单页完整结果，候选和详情的译名或原名均须精确匹配。每个日期取不晚于当天的最近开季日对应的所有正季，核对分集 `air_date`。至少命中两个不同日期且作品唯一才绑定，多部通过视为歧义，无命中继续常规搜索。
   - 中置信度（2）包括无年份、无 ID 但能提取明确片名的目录。仅接受译名或原名归一化后完全一致且唯一的候选。无年份时不按库内同名作品直接绑定。
   - 低置信度（1）包括缺少 ID 的泛词、噪音片名、无年份且无有效别名的短片名，以及片名、年份、季号、类型或外部 ID 冲突。独立剧名与目录不一致时按文件片名分组。冲突原因写入 `parse_reason`，跳过自动复用和词典，交给 LLM 或按未命中策略处理。
   - 「识别与过滤 → 沙盒与预演」按输入样本和本地库预判处理方式，使用与同步相同的目录评分和复用条件。「已解析」表示提取到了文件信息。低置信度显示复核原因，人工绑定优先。建议同时粘贴同级文件，沙盒不会调用 LLM 或外部刮削接口。
   - 自动搜索时，本地有年份则候选也须有年份且相差至多 1 年。高置信度长片名相似度至少 90%，短片名须完全相同。无年份时跳过纯数字、少于 6 个字符的 ASCII 片名及不足 3 个字符的非 ASCII 片名。保留片名末尾数字，合并中英文查询后同分的不同作品留待复核。TMDB 搜索保留 `total_pages`/`total_results` 并在多页时继续检查后续页（上限 3 页），无法证明全局唯一时保守返回 `Ambiguous`；有年份查询完整遍历 `y / y-1 / y+1` 不提前中断。豆瓣与 Bangumi 搜索沿用同样的条件，且自动刮削链中仅作为桥接 TMDB 的线索：若通过 IMDb 与别名仍无法命中可校验的 TMDB 作品，则返回 `NoMatch` 交给 LLM 或 Tier 4（人工绑定仍可直接指定豆瓣/Bangumi）。
   - 豆瓣 `/j/subject_suggest` 过滤 `celebrity` 影人条目，JSON-LD 解析前清理未转义 ASCII 控制字符。
2. **Tier 2 离线词典（`src/scraper/catalog_matcher.rs`, `.github/workflows/build-catalog.yml`）**
   - 词典仅来自外部数据源：GitHub Actions 每月由 `docs/sql/build_imdb_catalog.py` 合并 IMDb（`basics + akas + ratings`）与 TMDB 每日导出生成 `catalog_titles.tsv.gz` 发布到 `catalog-latest` Release；服务端启动 15 秒后及每 24 小时检查一次，空库或满 30 天时流式下载（支持 ETag `304`、`tmdb.proxy_url`、`.tsv.gz`/`.zip`/`.tsv` 魔数识别，批大小 3000 行）。亦可通过 `rx-emby import-catalog` 命令行导入。
   - 查询在 PostgreSQL 内使用 `idx_catalog_titles_exact` 与 `idx_catalog_titles_norm_trgm` 执行，不常驻应用内存。
   - 无年份仅用完整清洗片名精确匹配。有年份才允许片段或子串反查，候选年份须在前后 1 年内。无年份且带 TMDB ID 的导出词条可参与候选选择，正式作品仍须通过本地年份校验。子串边界重试按 UTF-8 字符推进。不同作品同等匹配或单次查询超过 12 条候选时停止自动绑定。热度不能消除歧义。词典生成和导入均按外部 ID 区分同名作品。
3. **Tier 3 LLM 片名清洗（`src/scraper/llm.rs`）**
   - 以紧凑 TSV（默认每批 60 目录）调用 OpenAI 兼容接口（兼容 CPAMC、`gpt-6-luna` / `gpt-5-mini`、SSE 与非流式响应、`reasoning_effort` 留空时不传字段）。
   - 按文件数和目录 ID 分页。路径由物理根目录和首条正片的子目录还原，去掉下载地址、签名和逻辑分组后缀。常规路径保留全部层级，超过 6 级保留前 2 级和末 4 级。单段超过 48 字符或路径超过 240 字符时保留各段首尾。竖线、制表符和换行替换为空格。
   - 正片排在 S00 前，按季、集、文件名和 ID 排序。最多发送 10 条含子目录的样本，优先覆盖不同子目录，剩余位置按全组顺序等距抽取。样本合计最多 600 字符，每条超长样本保留首尾。只读试跑 `POST /api/admin/llm/dry-run` 展示相同的路径和样本。
   - 模型从样本和最深作品目录向上判断单一作品，上层合集、导演、专题、容量、年份区间和重播日期不能充当片名或发行年。路径排除由 `sync.path_exclude_prefixes` 控制。响应为 `{"r":[[id,eligible,type,zh,en,alt,year,why]]}`，类型为电影 `m` 或剧集 `t`，片名依次为简体主标题、已知官方英文或罗马音原名、常见中文译名。年份只填上映年或第一季首播年，不确定填 `null`。
   - 可识别行用 `1/ok`，其余为 `0` 配 `mix`（混放）、`extra`（附加片段）、`non`（非影视）、`unk`（无法辨识）。兼容旧六列、字符串行号及 `movie`、`tv`、`series`。未知类型跳过，同一行号只取首个有效结果。缺行延迟 1 小时重试，不写识别缓存。
   - `llm_parse` 仅在目录键、推断类型、实时有效指纹和 `schema_version=3` 一致时命中。旧结果仍可反序列化，缺少指纹或版本时重新入批。回写事务锁行复核有效指纹和绑定状态，同时更新缓存与队列（并重置 `match_tier = 0`）。后台回写通过 `add_batch_items_if_epoch` 在同一锁临界区内校验 `control_epoch`、暂停与取消状态。正式批次按当日剩余额度裁剪，后台按剩余冷却时间等待，HTTP 429、503、529 触发 15 分钟熔断。
   - 模型不能指定作品 ID。若目录存在未消解的 `external_id_conflict`，`eligible=true` 坚决返回 `NoMatch` 禁止整包自动绑定（`eligible=false` 如 `mix` 正常路由 Tier 4）。候选须符合目录的 TMDB 和 IMDb ID。优先使用本地年份，任何置信度下本地与模型年份相差超过 1 年均拒绝。仅单集且最高季号不超过 1 时可改判电影。未通过校验时按网盘目录或归档策略处理。
   - `SCHEMA_VERSION = 3` 的清洗结果按以下三条通道核验。
     1. 有已核定的目标 TMDB ID，或归一化片名完整出现在物理根路径、原目录名、按季集和文件名排序的前 10 条子路径样本之一，才可直接复用库内作品或精确搜索 TMDB。歧义即停止，指定 ID 未命中时不放宽约束。
     2. 无目标 ID 时，用第一通道片名和非泛词的中文清洗名按分类及配置精确查豆瓣或 Bangumi，经 IMDb 或别名回查 TMDB。外部库条目不能直接绑定。
     3. 路径外的 `title_en`、`title_alt` 仅供精确检索。候选须唯一，译名或原名还须与本地清洗名、原目录名或有本地依据的中文清洗名强匹配。双方归一后均至少两个字符，且一个包含另一个或共享连续两个汉字。零交集的英文译名不能单独绑定。
4. **Tier 4 网盘目录树（`src/scraper/browse_tree.rs`, `src/web/emby_api/{views,items/list,items/detail,items/episodes,search,metadata_lists}.rs`）**
   - 自动未命中通道彻底关闭绕过 TMDB 直接创建正式 `local_verified` 海报墙作品的路径：`browse_folder` 与历史 `auto_local` 均路由至 Tier 4 网盘目录，`archive` 保留待处理；仅保留人工手动转正为本地作品（`promote-local` / `convert_folder_to_local_work`）入口。
   - `browse_nodes` 预计算物理目录祖先链与叶子节点，目录节点与叶节点使用分离前缀哈希（`d:` / `f:`）防路径碰撞。
   - 严格隔离海报墙：后台「海报墙 → 全部媒体」、总览统计 `refresh_stats_snapshot()`、Emby 首页最近添加/全局列表/全局单集列表/搜索提示 `/Search/Hints`、元数据与计数发现接口及智能视图均过滤 `category <> '网盘目录'`（保留 `bdir_<node_id>` 目录树及显式 `work_id`/`item_id` 详情和播放）。
   - Emby 侧暴露独立视图 `lib_folders`（「网盘目录」）与 `bdir_<node_id>`，按 `idx_browse_nodes_parent` 分页查询并配 512 容量 Moka `browse_node_cache`。
   - 叶节点支持两种方式转正入海报墙：`POST /api/admin/browse-nodes/:id/promote`（绑定 TMDB/豆瓣/Bangumi 并记 `manual_override`）或 `POST /api/admin/browse-nodes/:id/promote-local`（无 TMDB 条目直接转为指定分类的锁定本地作品），以及 `POST /api/admin/browse-nodes/:id/ignore`；三者在最终写事务内均须锁行校验 Tier 4、网盘分类、本地来源与关联叶节点，忽略时同步重置 `scrape_state`/`match_tier` 并统一刷新 `active_*` 与 `version_flags`，取消忽略时恢复队列或重建叶子。人工转正或重绑将 `match_tier` 重置为 0。同步换绑与人工转正均移除旧叶子、裁剪空祖先并使目录缓存失效。级联删除后即使父目录仍有子项，也要按存活叶子重算各级文件数。

### 升级与旧库处理

- 启动时依次应用迁移 `004_recognition_review.sql` 与 `005_external_id_conflict.sql`（PostgreSQL 15 及以上）：为 `sync_folders` 新增 `external_id_conflict` 独立冲突列并回填历史外部 ID 冲突记录，同时修正未挂网盘叶子却残留 `match_tier = 4` 的历史行。同一来源、类型、规范片名和外部 ID 的无年份重复词条只保留热度最高的一条。未绑定、未锁定且未忽略的旧片名冲突目录重新排队。
- 后续迁移 `migrations/006_dir_shape_and_pipeline.sql` 扩展缓存类型，新增默认值为 `false` 的 `episodes_unresolved` 和待定目录部分索引。迁移重建并立即调用 `refresh_stats_snapshot()`，每次刷新补建缺失的 `id=1` 快照行并锁行重算。未忽略的 `pending_classify` 与 `pending` 合计，作品数和分类统计只计有活跃目录的非网盘作品。
- 重新生成并同步词典包，补回旧包合并掉的同名候选。对已有库执行全量重新解析，使未锁定目录按新规则重新判断。普通增量同步会跳过指纹未变的目录。
- 新配置默认使用 `scraper.no_match_policy=browse_folder`，已有配置保持原值。配置模型并同时开启 `scraper.llm_enabled` 和 `scraper.auto_background` 后，后台自动复核待处理目录。

---

## 四、回归测试命令

```bash
# 识别与 4 级漏斗单元测试（每次改动后必跑）
cargo test --bin rx-emby sync::recognizer::tests
cargo test --bin rx-emby scraper::title_search_tests
cargo test --bin rx-emby scraper::catalog_matcher::tests
cargo test --bin rx-emby scraper::llm::tests
cargo test --bin rx-emby scraper::browse_tree::tests
cargo test --bin rx-emby sync::batch_db
cargo test --bin rx-emby sync::parser

# 设置 TEST_DATABASE_URL 后用单连接临时表验证抽样、缓存与目录计数
cargo test --bin rx-emby scraper::llm::tests -- --ignored
cargo test --bin rx-emby scraper::browse_tree::tests -- --ignored

# 70 万行级离线全库解析对比审计
cargo run --release -- audit-parse <strm.txt> --diff-snapshot <baseline.tsv>

# 全量编译校验
cargo check
```

每新增或调整一条规则，在对应测试模块同步补充至少 1 条正例与 1 条防误伤反例。
