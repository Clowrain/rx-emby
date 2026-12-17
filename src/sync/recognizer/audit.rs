use super::{Recognizer, RecognizerOptions};
use crate::sync::batch_db::deduplicate_records;
use crate::sync::parser::ParsedStrmRecord;
use anyhow::{anyhow, Context, Result};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::time::Instant;

fn skeletonize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if ('\u{4e00}'..='\u{9fff}').contains(&c) {
            while i < chars.len() && ('\u{4e00}'..='\u{9fff}').contains(&chars[i]) {
                i += 1;
            }
            out.push('中');
        } else if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            let lower = token.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "s" | "e" | "ep" | "season" | "sp" | "ova" | "p" | "k" | "mp" | "mkv" | "hd"
            ) {
                out.push_str(&token);
            } else {
                out.push_str("En");
            }
        } else if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let len = i - start;
            if len == 4
                && ((chars[start] == '1' && chars[start + 1] == '9')
                    || (chars[start] == '2' && chars[start + 1] == '0'))
            {
                out.push_str("YYYY");
            } else {
                out.push('N');
            }
        } else if c.is_whitespace() {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            out.push(' ');
        } else {
            out.push(c);
            i += 1;
        }
    }
    out.trim().to_owned()
}

#[derive(Clone)]
struct SnapshotRow {
    media_type: String,
    clean_title: String,
    en_title: String,
    year: String,
    season: i32,
    episode: i32,
    root_dir: String,
    version_tag: String,
}

fn save_snapshot(path: &str, records: &[ParsedStrmRecord]) -> Result<()> {
    let file = File::create(path).with_context(|| format!("创建快照文件失败: {path}"))?;
    let mut w = BufWriter::new(file);
    for r in records {
        writeln!(
            w,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            r.path_hash,
            r.inferred_media_type,
            r.inferred_category,
            r.clean_title.replace(['\t', '\n'], " "),
            r.en_title.as_deref().unwrap_or("").replace(['\t', '\n'], " "),
            r.year.map_or(String::new(), |y| y.to_string()),
            r.season_number,
            r.episode_number,
            r.root_dir.replace(['\t', '\n'], " "),
            r.version_tag.replace(['\t', '\n'], " "),
            r.file_name.replace(['\t', '\n'], " "),
        )?;
    }
    w.flush()?;
    Ok(())
}

fn load_snapshot(path: &str) -> Result<HashMap<i64, SnapshotRow>> {
    let file = File::open(path).with_context(|| format!("读取旧快照文件失败: {path}"))?;
    let reader = BufReader::new(file);
    let mut map = HashMap::new();
    for line in reader.lines() {
        let line = line?;
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 11 {
            continue;
        }
        let Ok(hash) = cols[0].parse::<i64>() else {
            continue;
        };
        map.insert(
            hash,
            SnapshotRow {
                media_type: cols[1].to_owned(),
                clean_title: cols[3].to_owned(),
                en_title: cols[4].to_owned(),
                year: cols[5].to_owned(),
                season: cols[6].parse().unwrap_or(0),
                episode: cols[7].parse().unwrap_or(1),
                root_dir: cols[8].to_owned(),
                version_tag: cols[9].to_owned(),
            },
        );
    }
    Ok(map)
}

fn print_diff(old: &HashMap<i64, SnapshotRow>, records: &[ParsedStrmRecord]) {
    let mut new_hashes = HashSet::with_capacity(records.len());
    let mut added = 0usize;
    let mut changed_total = 0usize;
    let mut ch_type = 0usize;
    let mut ch_title = 0usize;
    let mut ch_en = 0usize;
    let mut ch_year = 0usize;
    let mut ch_se = 0usize;
    let mut ch_root = 0usize;
    let mut ch_tag = 0usize;

    // 聚合标题/类型变动：(old_type, old_title, new_type, new_title) -> (count, sample_file)
    let mut title_diffs: HashMap<(String, String, String, String), (usize, String)> = HashMap::new();
    let mut se_diffs: HashMap<(String, String), (usize, String)> = HashMap::new();

    for r in records {
        new_hashes.insert(r.path_hash);
        let Some(prev) = old.get(&r.path_hash) else {
            added += 1;
            continue;
        };
        let year_s = r.year.map_or(String::new(), |y| y.to_string());
        let en_s = r.en_title.as_deref().unwrap_or("");
        let dt = prev.media_type != r.inferred_media_type;
        let dn = prev.clean_title != r.clean_title;
        let de = prev.en_title != en_s;
        let dy = prev.year != year_s;
        let dse = prev.season != r.season_number || prev.episode != r.episode_number;
        let dr = prev.root_dir != r.root_dir;
        let dv = prev.version_tag != r.version_tag;
        if dt || dn || de || dy || dse || dr || dv {
            changed_total += 1;
            if dt {
                ch_type += 1;
            }
            if dn {
                ch_title += 1;
            }
            if de {
                ch_en += 1;
            }
            if dy {
                ch_year += 1;
            }
            if dse {
                ch_se += 1;
                let key = (
                    r.clean_title.clone(),
                    format!("S{}E{}->S{}E{}", prev.season, prev.episode, r.season_number, r.episode_number),
                );
                let entry = se_diffs.entry(key).or_insert((0, r.file_name.clone()));
                entry.0 += 1;
            }
            if dr {
                ch_root += 1;
            }
            if dv {
                ch_tag += 1;
            }
            if dt || dn {
                let key = (
                    prev.media_type.clone(),
                    prev.clean_title.clone(),
                    r.inferred_media_type.clone(),
                    r.clean_title.clone(),
                );
                let entry = title_diffs.entry(key).or_insert((0, r.file_name.clone()));
                entry.0 += 1;
            }
        }
    }
    let removed = old.keys().filter(|k| !new_hashes.contains(*k)).count();
    println!("\n==================== 全量快照 Diff ====================");
    println!(
        "旧快照: {} | 新结果: {} | 新增: {} | 移除: {} | 变更总计: {}",
        old.len(),
        records.len(),
        added,
        removed,
        changed_total
    );
    println!(
        "按字段: type={} | clean_title={} | en_title={} | year={} | season/ep={} | root_dir={} | version_tag={}",
        ch_type, ch_title, ch_en, ch_year, ch_se, ch_root, ch_tag
    );

    let mut top_titles: Vec<_> = title_diffs.into_iter().collect();
    top_titles.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    println!("\n--- Top 25 标题/类型变更 ---");
    for ((ot, on, nt, nn), (cnt, sample)) in top_titles.into_iter().take(25) {
        println!(
            "  [{cnt:4} 文件] ({ot}) {on}  ==>  ({nt}) {nn}  | 样本: {}",
            sample.chars().take(48).collect::<String>()
        );
    }

    let mut top_se: Vec<_> = se_diffs.into_iter().collect();
    top_se.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    println!("\n--- Top 15 季集号变更 ---");
    for ((title, delta), (cnt, sample)) in top_se.into_iter().take(15) {
        println!(
            "  [{cnt:4} 文件] {title}: {delta}  | 样本: {}",
            sample.chars().take(48).collect::<String>()
        );
    }
}

pub fn run_cli(args: &[String]) -> Result<()> {
    let mut strm_path: Option<String> = None;
    let mut save_path: Option<String> = None;
    let mut diff_path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--save-snapshot" => {
                i += 1;
                save_path = args.get(i).cloned();
            }
            "--diff-snapshot" => {
                i += 1;
                diff_path = args.get(i).cloned();
            }
            other if !other.starts_with("--") && strm_path.is_none() => {
                strm_path = Some(other.to_owned());
            }
            other => return Err(anyhow!("未知参数: {other}")),
        }
        i += 1;
    }
    let strm_path = strm_path.ok_or_else(|| {
        anyhow!("用法: rx-emby audit-parse <strm.txt> [--save-snapshot out.tsv] [--diff-snapshot old.tsv]")
    })?;

    let t0 = Instant::now();
    let file = File::open(&strm_path).with_context(|| format!("无法打开 {strm_path}"))?;
    let lines: Vec<String> = BufReader::new(file)
        .lines()
        .collect::<std::io::Result<Vec<_>>>()?;
    let read_ms = t0.elapsed().as_millis();

    let t1 = Instant::now();
    let options = RecognizerOptions::default();
    let recognizer = Recognizer::new(&options);
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16);
    let chunk_size = lines.len().div_ceil(threads).max(1);

    let (mut records, excluded) = std::thread::scope(|s| {
        let mut handles = Vec::new();
        for chunk in lines.chunks(chunk_size) {
            let rec_ref = &recognizer;
            handles.push(s.spawn(move || {
                let mut local_records = Vec::with_capacity(chunk.len());
                let mut local_excl: HashMap<&'static str, usize> = HashMap::new();
                let mut hits = Vec::new();
                for line in chunk {
                    hits.clear();
                    match rec_ref.parse(line, &mut hits) {
                        Ok(r) => local_records.push(r),
                        Err(reason) => *local_excl.entry(reason).or_insert(0) += 1,
                    }
                }
                (local_records, local_excl)
            }));
        }
        let mut all_records = Vec::with_capacity(lines.len());
        let mut all_excl: HashMap<&'static str, usize> = HashMap::new();
        for h in handles {
            let (recs, excl) = h.join().expect("parse worker panicked");
            all_records.extend(recs);
            for (k, v) in excl {
                *all_excl.entry(k).or_insert(0) += v;
            }
        }
        (all_records, all_excl)
    });
    let parse_ms = t1.elapsed().as_millis();

    let t2 = Instant::now();
    recognizer.refine(&mut records);
    let refine_ms = t2.elapsed().as_millis();

    let t3 = Instant::now();
    let raw_valid = records.len();
    let records = deduplicate_records(records);
    let dedup_ms = t3.elapsed().as_millis();

    // 目录级聚合
    struct FolderAgg<'a> {
        category: &'a str,
        media_type: &'a str,
        clean_title: &'a str,
        en_title: Option<&'a str>,
        year: Option<i32>,
        tmdb_id: Option<i32>,
        root_dir: &'a str,
        raw_folder_name: &'a str,
        files: usize,
        min_s: i32,
        max_s: i32,
        min_e: i32,
        max_e: i32,
        sample_tag: &'a str,
    }
    let mut folders: HashMap<&str, FolderAgg<'_>> = HashMap::new();
    let mut cat_stats: BTreeMap<(&str, &str), (usize, HashSet<&str>)> = BTreeMap::new();

    for r in &records {
        let e = cat_stats
            .entry((&r.inferred_category, &r.inferred_media_type))
            .or_insert_with(|| (0, HashSet::new()));
        e.0 += 1;
        e.1.insert(&r.root_dir);

        folders
            .entry(&r.root_dir)
            .and_modify(|f| {
                f.files += 1;
                f.min_s = f.min_s.min(r.season_number);
                f.max_s = f.max_s.max(r.season_number);
                f.min_e = f.min_e.min(r.episode_number);
                f.max_e = f.max_e.max(r.episode_number);
            })
            .or_insert(FolderAgg {
                category: &r.inferred_category,
                media_type: &r.inferred_media_type,
                clean_title: &r.clean_title,
                en_title: r.en_title.as_deref(),
                year: r.year,
                tmdb_id: r.tmdb_id,
                root_dir: &r.root_dir,
                raw_folder_name: &r.raw_folder_name,
                files: 1,
                min_s: r.season_number,
                max_s: r.season_number,
                min_e: r.episode_number,
                max_e: r.episode_number,
                sample_tag: &r.version_tag,
            });
    }

    println!("==================== [1] 全量离线解析总盘 ====================");
    println!(
        "总行数: {} | 解析成功: {} | 去重后有效文件: {} | 逻辑目录数: {}",
        lines.len(),
        raw_valid,
        records.len(),
        folders.len()
    );
    println!(
        "耗时: 读盘 {}ms + 并行解析({}线程) {}ms + 上下文收敛 {}ms + 去重 {}ms = 总计 {}ms",
        read_ms,
        threads,
        parse_ms,
        refine_ms,
        dedup_ms,
        t0.elapsed().as_millis()
    );
    let pending = records.iter().filter(|r| r.needs_dir_classify).map(|r| &r.root_dir).collect::<HashSet<_>>();
    let unresolved = records.iter().filter(|r| r.episodes_unresolved).map(|r| &r.root_dir).collect::<HashSet<_>>();
    println!("pending_classify: {} | episodes_unresolved: {}", pending.len(), unresolved.len());
    println!("排除统计: {:?}", excluded);
    println!("\n分类分布:");
    for ((cat, mt), (files, dirs)) in &cat_stats {
        println!("  {cat:<6} | {mt:<5} | 目录: {:>6} | 文件: {:>7}", dirs.len(), files);
    }

    // [2] 骨架聚类（物理目录名 + 文件名）
    let mut dir_skel: HashMap<String, (usize, usize, String, String)> = HashMap::new();
    for f in folders.values() {
        let sk = skeletonize(f.raw_folder_name);
        let entry = dir_skel.entry(sk).or_insert_with(|| {
            (
                0,
                0,
                f.raw_folder_name.chars().take(42).collect(),
                format!("({}) {}", f.media_type, f.clean_title.chars().take(24).collect::<String>()),
            )
        });
        entry.0 += 1;
        entry.1 += f.files;
    }
    let mut dir_skel_vec: Vec<_> = dir_skel.into_iter().collect();
    dir_skel_vec.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
    println!("\n==================== [2] 全库目录命名骨架 Top 25（按文件数） ====================");
    let mut cum = 0usize;
    let total_files = records.len().max(1);
    for (idx, (sk, (dirs, files, raw, parsed))) in dir_skel_vec.into_iter().take(25).enumerate() {
        cum += files;
        println!(
            "  {:>2}. {:<34} | {:>5}目录 {:>7}文件 ({:>5.1}%) | 例: {} -> {}",
            idx + 1,
            sk.chars().take(34).collect::<String>(),
            dirs,
            files,
            (cum as f64) * 100.0 / (total_files as f64),
            raw,
            parsed
        );
    }

    // [3] 9 类新规防误伤红线 + 质量扫描
    static RE_BRACKET: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\[\]【】()（）]").unwrap());
    static RE_NOISE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)(www\.|\.com|\.cc|微信|公众号|合集|全集|1080p|2160p|720p|4k|hdr|remux|bluray|web-dl|国语|粤语|中字|双语)").unwrap()
    });
    static RE_SE_YEAR: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)(S[0-9]{1,2}E?[0-9]{0,3}|第[0-9一二三四五六七八九十]+[季部集期]|(19|20)[0-9]{2}$|全[0-9]+集)").unwrap()
    });
    static RE_CH: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(^|[^A-Za-z0-9])ch[0-9]{1,4}([^A-Za-z0-9]|$)").unwrap());
    static RE_MOVIE_SE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(S[0-9]{1,2}E[0-9]{1,3}|第[0-9]{1,3}[集期话])").unwrap());
    static RE_DIRTY_TAG: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)tmdb-|^[A-Za-z]$|^[Ss][0-9]{1,2}$|[){}\[\]【]").unwrap());
    static RE_NUM_MOVIE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"^(1917|2012|2046|1942|1984)[^0-9].*(19|20)[0-9]{2}").unwrap());
    static RE_SINGLE_DASH_GROUP: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i) [A-Za-z]-(HDSWEB|FRDS|CMCT|CMCTV|OurTV|UBits|HDHome|HDSky|CHD|WiKi|MTeam)$").unwrap()
    });

    let mut ch_movie_to_tv = 0usize;
    let mut num_movie_overwritten = 0usize;
    let mut dirty_tags = 0usize;
    let mut movie_has_se = 0usize;
    let mut movie_has_se_samples = Vec::new();
    let mut theatrical_se_bug = 0usize;
    let mut ep_over_2000: HashMap<&str, (usize, i32, &str)> = HashMap::new();
    let mut ch_hits: HashMap<&str, (&str, &str, usize, i32, i32, &str)> = HashMap::new();
    let mut stacked_map: HashMap<(&str, i32, i32), HashSet<&str>> = HashMap::new();

    for r in &records {
        if r.inferred_category == "电影" && r.inferred_media_type == "tv" && RE_CH.is_match(&r.file_name) {
            ch_movie_to_tv += 1;
        }
        if r.inferred_media_type == "movie"
            && RE_NUM_MOVIE.is_match(&r.file_name)
            && !matches!(r.clean_title.as_str(), "1917" | "2012" | "2046" | "1942" | "1984")
        {
            num_movie_overwritten += 1;
        }
        if RE_DIRTY_TAG.is_match(&r.version_tag) {
            dirty_tags += 1;
        }
        if r.inferred_media_type == "movie" && RE_MOVIE_SE.is_match(&r.file_name) {
            movie_has_se += 1;
            if movie_has_se_samples.len() < 8 {
                movie_has_se_samples.push((r.clean_title.as_str(), r.file_name.as_str()));
            }
            if r.file_name.contains("剧场版") || r.file_name.contains("大电影") {
                theatrical_se_bug += 1;
            }
        }
        if r.episode_number > 2000 {
            let e = ep_over_2000
                .entry(&r.root_dir)
                .or_insert((0, 0, &r.clean_title));
            e.0 += 1;
            e.1 = e.1.max(r.episode_number);
        }
        if RE_CH.is_match(&r.file_name) {
            let e = ch_hits.entry(&r.root_dir).or_insert((
                &r.inferred_category,
                &r.inferred_media_type,
                0,
                r.episode_number,
                r.episode_number,
                &r.file_name,
            ));
            e.2 += 1;
            e.3 = e.3.min(r.episode_number);
            e.4 = e.4.max(r.episode_number);
        }
        if r.inferred_media_type == "tv" {
            stacked_map
                .entry((&r.root_dir, r.season_number, r.episode_number))
                .or_default()
                .insert(&r.file_name);
        }
    }

    let mut bracket_dirs = 0usize;
    let mut noise_dirs = 0usize;
    let mut se_year_dirs = 0usize;
    let mut short_dirs = 0usize;
    let mut single_dash_dirs = 0usize;
    let mut bracket_samples = Vec::new();
    for f in folders.values() {
        if RE_BRACKET.is_match(f.clean_title) {
            bracket_dirs += 1;
            bracket_samples.push((f.files, f.clean_title, f.raw_folder_name));
        }
        if RE_NOISE.is_match(f.clean_title) {
            noise_dirs += 1;
        }
        if RE_SE_YEAR.is_match(f.clean_title) {
            se_year_dirs += 1;
        }
        if f.clean_title.trim().chars().count() <= 1 {
            short_dirs += 1;
        }
        if f.en_title.is_some_and(|en| RE_SINGLE_DASH_GROUP.is_match(en)) {
            single_dash_dirs += 1;
        }
    }
    bracket_samples.sort_by(|a, b| b.0.cmp(&a.0));

    let mut stacked_top: Vec<_> = stacked_map
        .into_iter()
        .filter(|(_, names)| names.len() >= 6)
        .collect();
    stacked_top.sort_by(|a, b| b.1.len().cmp(&a.1.len()));

    println!("\n==================== [3] 9 类红线防误伤与全库异常扫描 ====================");
    println!("  Ch误判电影为tv             : {}", ch_movie_to_tv);
    println!("  数字片名电影被父目录误覆盖 : {}", num_movie_overwritten);
    println!("  片名被剥空或 <= 1 字       : {}", short_dirs);
    println!("  脏 version_tag 残留文件数  : {}", dirty_tags);
    println!("  单字母前缀漏剥压制组       : {}", single_dash_dirs);
    println!("  剧场版规则误伤 SxxExx      : {}", theatrical_se_bug);
    println!("  疑似剧集误判电影(含集号)   : {} 文件", movie_has_se);
    println!("  全库目录含残留括号         : {} 目录", bracket_dirs);
    println!("  全库目录含噪音词           : {} 目录", noise_dirs);
    println!("  全库目录含残留季集/尾年    : {} 目录", se_year_dirs);
    println!("  同集堆叠 >= 6 文件         : {} 组", stacked_top.len());

    println!("\n--- 集号 > 2000 全部目录 ({} 个) ---", ep_over_2000.len());
    let mut ep2k: Vec<_> = ep_over_2000.into_iter().collect();
    ep2k.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
    for (root, (cnt, max_ep, title)) in ep2k.into_iter().take(15) {
        println!("  [{cnt:>4}文件] max_ep={max_ep:<4} | {title} | {root}");
    }

    println!("\n--- Ch(\\d+) 命中目录 Top 10 (总计 {} 目录) ---", ch_hits.len());
    let mut ch_vec: Vec<_> = ch_hits.into_iter().collect();
    ch_vec.sort_by(|a, b| b.1 .2.cmp(&a.1 .2));
    for (root, (cat, mt, cnt, mine, maxe, sample)) in ch_vec.into_iter().take(10) {
        println!("  [{cnt:>4}文件] {cat}/{mt} E{mine}~{maxe} | {} | 样本: {}", root.chars().take(48).collect::<String>(), sample.chars().take(36).collect::<String>());
    }

    if !movie_has_se_samples.is_empty() {
        println!("\n--- 疑似剧集误判电影样本 ---");
        for (t, f) in &movie_has_se_samples {
            println!("  title={t} | file={f}");
        }
    }

    println!("\n--- 残留括号大目录 Top 10 ---");
    for (cnt, title, raw) in bracket_samples.into_iter().take(10) {
        println!("  [{cnt:>4}文件] clean=\"{title}\" | raw=\"{}\"", raw.chars().take(55).collect::<String>());
    }

    println!("\n--- 叠集 >= 6 文件 Top 10 ---");
    for ((root, s, e), names) in stacked_top.into_iter().take(10) {
        let sample = names.iter().next().copied().unwrap_or("");
        println!(
            "  [{:>4}文件] S{s}E{e} | {} | 样本: {}",
            names.len(),
            root.chars().take(48).collect::<String>(),
            sample.chars().take(40).collect::<String>()
        );
    }

    // [4] 18 个重点真实目录定点验收
    const WATCH_KEYS: &[&str] = &[
        "吞噬星空剧场版 决战原始星",
        "爱·回家之开心速递",
        "终极谍报内幕",
        "流言终结者",
        "银魂(2006)",
        "X档案 (1993)",
        "花子与安妮",
        "多谢款待",
        "阿政",
        "小希",
        "甜梦猫",
        "搞笑一家人",
        "小梅医生",
        "金装四大才子",
        "名侦探柯南（剧场版）",
        "龙珠Z剧场版8",
        "无能力者娜娜",
        "令人心动的offer",
    ];
    println!("\n==================== [4] 18 个重点真实目录定点验收 ====================");
    let mut watched: Vec<&FolderAgg<'_>> = folders
        .values()
        .filter(|f| WATCH_KEYS.iter().any(|k| f.root_dir.contains(k)))
        .collect();
    watched.sort_by(|a, b| a.clean_title.cmp(b.clean_title).then(b.files.cmp(&a.files)));
    for f in watched.into_iter().take(35) {
        println!(
            "  {:<4} {:<5} | title=\"{}\" | en=\"{}\" | y={:?} | tmdb={:?} | {}文件 | S{}:E{}~S{}:E{} | tag=\"{}\"",
            f.category,
            f.media_type,
            f.clean_title,
            f.en_title.unwrap_or(""),
            f.year,
            f.tmdb_id,
            f.files,
            f.min_s,
            f.min_e,
            f.max_s,
            f.max_e,
            f.sample_tag.chars().take(24).collect::<String>()
        );
    }

    if let Some(old_path) = diff_path {
        let old = load_snapshot(&old_path)?;
        print_diff(&old, &records);
    }
    if let Some(out_path) = save_path {
        save_snapshot(&out_path, &records)?;
        println!("\n✅ 快照已保存至: {out_path} ({} 条记录)", records.len());
    }
    Ok(())
}
