use super::{test_recognize_lines, RecognizerOptions};
use crate::sync::parser::{extract_version_tag_and_score, ParsedStrmRecord};

fn recognize(paths: &[&str]) -> Vec<ParsedStrmRecord> {
    let lines: Vec<String> = paths.iter().map(|s| (*s).to_string()).collect();
    test_recognize_lines(&lines, &RecognizerOptions::default())
        .into_iter()
        .map(|r| {
            r.record.unwrap_or_else(|| {
                panic!(
                    "第 {} 行未识别，reason={:?}",
                    r.line_number, r.excluded_reason
                )
            })
        })
        .collect()
}

#[test]
fn bracket_episode_not_truncated_by_promo_tail() {
    let recs = recognize(&[
        "/🏷️我的115分享/电视剧/韩剧/相信爱/[相信爱][01].rmvb",
        "/🏷️我的115分享/电视剧/韩剧/相信爱/[相信爱][02].rmvb",
        "/🏷️我的115分享/电视剧/韩剧/怪异家族/[怪异家族][第001集].mkv",
        "/🏷️我的115分享/电视剧/韩剧/怪异家族/[怪异家族][第002集].mkv",
    ]);
    assert_eq!(recs[0].inferred_media_type, "tv");
    assert_eq!((recs[0].season_number, recs[0].episode_number), (1, 1));
    assert_eq!((recs[1].season_number, recs[1].episode_number), (1, 2));
    assert_eq!((recs[2].season_number, recs[2].episode_number), (1, 1));
    assert_eq!((recs[3].season_number, recs[3].episode_number), (1, 2));
}

#[test]
fn compact_4digit_season_episode_and_se_dot_format() {
    let recs = recognize(&[
        "/每日更新/动漫/日本/2023/总之就是非常可爱 (2020)/S0212.mkv",
        "/🏷️我的115分享/电视剧/国产剧更新4/Brave to Love S0140.mp4",
        "/美剧/童话镇/once.upon.a.time.s0519.hdtv_x264.mp4",
        "/电视剧/美剧/老爸老妈的浪漫史/老爸老妈的浪漫史.H265.1080P.SE09.24.mkv",
    ]);
    assert_eq!((recs[0].season_number, recs[0].episode_number), (2, 12));
    assert_eq!((recs[1].season_number, recs[1].episode_number), (1, 40));
    assert_eq!((recs[2].season_number, recs[2].episode_number), (5, 19));
    assert_eq!((recs[3].season_number, recs[3].episode_number), (9, 24));
}

#[test]
fn cjk_adjacent_season_and_episode_preserve_title_chars() {
    let recs = recognize(&[
        "/动漫/高分少女S2/1.mp4",
        "/动漫/高分少女S2/2.mp4",
        "/动漫/小公主苏菲亚/小公主苏菲亚.S03E14神秘的图书馆：雪宝帮帮忙.mkv",
    ]);
    assert_eq!(recs[0].clean_title, "高分少女");
    assert_eq!((recs[0].season_number, recs[0].episode_number), (2, 1));
    assert_eq!((recs[1].season_number, recs[1].episode_number), (2, 2));
    assert_eq!((recs[2].season_number, recs[2].episode_number), (3, 14));
}

#[test]
fn resolution_not_parsed_as_season_episode_and_long_anime_supported() {
    let recs = recognize(&[
        "/动漫/文豪野犬/文豪野犬.1920x1080.S01E01.mkv",
        "/动漫/七大罪/七大罪.3840x2160.S01E02.mkv",
        "/动漫/机动战士高达0079/[YYDM-11FANS][Mobile Suits Gundam 0079][01][BDRIP][960x720][X264_AAC].mp4",
        "/动漫/哆啦A梦/哆啦A梦 - S02E1964 - 第1964集.mkv",
    ]);
    assert_eq!((recs[0].season_number, recs[0].episode_number), (1, 1));
    assert_eq!((recs[1].season_number, recs[1].episode_number), (1, 2));
    assert_eq!((recs[2].season_number, recs[2].episode_number), (1, 1));
    assert_eq!((recs[3].season_number, recs[3].episode_number), (2, 1964));
}

#[test]
fn bracket_movie_years_and_ac3_code_not_parsed_as_episodes() {
    let recs = recognize(&[
        "/🏷️我的115分享/电影/原盘合集/原盘精选17/[飞艇][1931][4K 美版原盘 DiY简繁+双语字幕][DTS-HD MA 2.0][HDSky].iso",
        "/🏷️我的115分享/电影/原盘合集/原盘精选17/[太极拳][1974][美Shout Factory版原盘 原生国语 DiY简繁字幕][DTS-HD MA 2.0][HDHome].iso",
        "/🏷️我的115分享/合集2/波兰影史百佳/2004 婚礼 Wesele/Wesele (2004) [720P] [HD.TV] [H264] [AC3-E1973] [FILM POLSKI].mkv",
    ]);
    assert_eq!(recs[0].inferred_media_type, "movie");
    assert_eq!(recs[0].clean_title, "飞艇");
    assert_eq!(recs[0].year, Some(1931));
    assert_eq!(recs[1].inferred_media_type, "movie");
    assert_eq!(recs[1].clean_title, "太极拳");
    assert_eq!(recs[1].year, Some(1974));
    assert_eq!(recs[2].inferred_media_type, "movie");
}

#[test]
fn special_guardrails_protect_main_episodes_and_disc_extras() {
    let recs = recognize(&[
        "/🏷️我的115分享/电视剧/高码合集/独一有二的她 (2024)/My.Special.Girl.S01E01.2024.2160p.WEB-DL.mkv",
        "/🏷️我的115分享/电视剧/高码合集/特战荣耀/特战荣耀.Glory.of.Special.Forces.S01E45.2022.mp4",
        "/电视剧/欧美/神秘博士幕后揭秘/神秘博士幕后揭秘 - S08E01 - 第1集.mp4",
        "/🏷️我的115分享/电影/原盘/A/[太极张三丰][88FILM英版4K正片 花絮中字].Tai.Chi.Master.1993.UHD.BluRay.2160p.iso",
        "/动漫/洛洛历险记/03 雷霆半月斩_高清 1080P.mp4",
        "/动漫/洛洛历险记/04 极地沙尘暴_高清 1080P.mp4",
        "/动漫/洛洛历险记/05 泰山陨石坠_高清 1080P.mp4",
        "/动漫/洛洛历险记/ED_高清 1080P.mp4",
    ]);
    assert_eq!((recs[0].season_number, recs[0].episode_number), (1, 1));
    assert_eq!((recs[1].season_number, recs[1].episode_number), (1, 45));
    assert_eq!((recs[2].season_number, recs[2].episode_number), (8, 1));
    assert_eq!(recs[3].inferred_media_type, "movie");
    assert!(!recs[3].is_special);
    assert_eq!(recs[4].season_number, 1);
    assert!(recs[7].is_special);
    assert_eq!(recs[7].season_number, 0);
}

#[test]
fn segmented_episodes_and_part_priority_guardrail() {
    let recs = recognize(&[
        "/动漫/儿童/猫和老鼠/Tom and Jerry comedy show/e15a.mkv",
        "/动漫/儿童/猫和老鼠/Tom and Jerry comedy show/e15b,c.mkv",
        "/动漫/进击的巨人/S01E12v2.mkv",
        "/电视剧/港台/爱回家/41. 消失的雨林（下）.mp4",
        "/动漫/某国漫/60 五宗选拔（下）.mp4",
    ]);
    assert_eq!(recs[0].inferred_media_type, "tv");
    assert_eq!(recs[0].episode_number, 15);
    assert_eq!(recs[1].inferred_media_type, "tv");
    assert_eq!(recs[1].episode_number, 15);
    assert_eq!((recs[2].season_number, recs[2].episode_number), (1, 12));
    assert_eq!(recs[3].episode_number, 41);
    assert_eq!(recs[4].episode_number, 60);
}

#[test]
fn variety_mmdd_not_episode_and_bare_quality_suffix_episodes() {
    let recs = recognize(&[
        "/综艺/国内综艺/我们的歌/0925第01期.mp4",
        "/综艺/国内综艺/妻子的浪漫旅行/1124-第1期.mp4",
        "/每日更新/电视剧/国产剧/显微镜下的大明之丝绢案/01_4K.mp4",
        "/每日更新/电视剧/国产剧/显微镜下的大明之丝绢案/02_4K.mp4",
        "/电视剧/韩国/D | 打架吧鬼神/01 1080.mp4",
        "/电视剧/韩国/D | 打架吧鬼神/02 1080.mp4",
    ]);
    assert_eq!(recs[0].episode_number, 1);
    assert_eq!(recs[1].episode_number, 1);
    assert_eq!((recs[2].season_number, recs[2].episode_number), (1, 1));
    assert_eq!((recs[3].season_number, recs[3].episode_number), (1, 2));
    assert_eq!((recs[4].season_number, recs[4].episode_number), (1, 1));
    assert_eq!((recs[5].season_number, recs[5].episode_number), (1, 2));
}

#[test]
fn future_year_and_1900_title_and_hyphen_titles_protected() {
    let recs = recognize(&[
        "/动漫/攻壳机动队 S.A.C. 2045/S01E01.mkv",
        "/每日更新/电视剧/美剧/银翼杀手2099/S01E01.mkv",
        "/电影/唐探1900 (2025)/Detective.Chinatown.1900.2025.2160p.mkv",
        "/电影/4K REMUX/X战警1 4K REMUX（2000）/X-Men.2000.2160p.BluRay.REMUX.mkv",
        "/电影/4K REMUX/猎杀T34/T-34.2018.RUS.1080p.Bluray.REMUX.mkv",
        "/电影/4K REMUX/猎杀U-571/U-571.2000.UHD.2160p.BluRay.REMUX.mkv",
        "/电影/欧美/D-Day (2013)/D-Day.2013.1080p.BluRay.mkv",
    ]);
    assert_eq!(recs[0].clean_title, "攻壳机动队");
    assert!(recs[0].en_title.as_deref().unwrap_or("").contains("2045"));
    assert_eq!(recs[0].year, None);
    assert!(recs[1].clean_title.contains("2099"));
    assert_eq!(recs[1].year, None);
    assert_eq!(recs[2].year, Some(2025));
    assert_eq!(recs[3].clean_title, "X-Men");
    assert_eq!(recs[4].clean_title, "T-34");
    assert_eq!(recs[5].clean_title, "U-571");
    assert_eq!(recs[6].clean_title, "D-Day");
}

#[test]
fn single_letter_index_dir_and_movie_part_stay_movie() {
    let recs = recognize(&[
        "/🏷️我的115分享/电影/原盘/合集/12 新排重蓝光原盘/【分类】/C/从零开始的异世界生活 雪之回忆 Re.Zero.Memory.Snow.OVA.Blu-ray.1080p.iso",
        "/电影/系列电影（115）/华语/赤壁（系列）/赤壁（下） (2009) {tmdb-15384}/赤壁（下）.Red Cliff II (2009) - 1080p.mkv",
        "/🏷️我的115分享/电影/原盘合集/原盘精选8/[甘地传 1982][4K 美版原盘]/Gandhi.1982.Disc.02.2160p.USA.UHD.Blu-ray.iso",
        "/🏷️我的115分享/合集1/4K电影合集/暮光之城4：破晓（上）1080P REMUX/The.Twilight.Saga：Breaking.Dawn.Part1.2011.Blu-ray.REMUX.1080P.mkv",
    ]);
    assert_ne!(recs[0].clean_title, "C");
    assert!(recs[0].clean_title.contains("从零开始的异世界生活"));
    assert_eq!(recs[1].inferred_media_type, "movie");
    assert_eq!(recs[2].inferred_media_type, "movie");
    assert_eq!(recs[3].inferred_media_type, "movie");
}

#[test]
fn non_s1_season_year_dropped_and_pure_year_subdir_skipped() {
    let recs = recognize(&[
        "/综艺/国内综艺/Z 中国好声音/中国好声音 第12季（2023）/20230728第01期.mp4",
        "/综艺/国内综艺/Q 奇葩说1-7季/奇葩说第6季2020/1.mp4",
        "/综艺/国内综艺/M 毛雪汪 2021-2023/2021/20211101第1期.mp4",
    ]);
    assert_eq!(recs[0].clean_title, "中国好声音");
    assert_eq!(recs[0].year, None);
    assert_eq!(recs[0].season_number, 12);
    assert_eq!(recs[1].clean_title, "奇葩说");
    assert_eq!(recs[1].year, None);
    assert_eq!(recs[1].season_number, 6);
    assert_eq!(recs[2].clean_title, "毛雪汪");
}

#[test]
fn documentary_leading_eps_and_tv_stray_file_and_index_guardrails() {
    let recs = recognize(&[
        // 纪录片连续 3 集前导集号收敛，断号不强并
        "/纪录片/军事战争/大抗战/018 夜袭阳明堡机场.mp4",
        "/纪录片/军事战争/大抗战/019 台儿庄大捷.mp4",
        "/纪录片/军事战争/大抗战/020 淞沪会战.mp4",
        "/纪录片/军事战争/大抗战/105 上高战役.mp4",
        // TED 演讲不收敛
        "/纪录片/TED演讲合集/2016年TED演讲/01 ShondaRhimes.mp4",
        "/纪录片/TED演讲合集/2016年TED演讲/02 JodyWilliams.mp4",
        "/纪录片/TED演讲合集/2016年TED演讲/03 LeeCronin.mp4",
        // 孤立漏网带日期花絮不再盲目收编，需靠连续前导集号或 LLM 复核
        "/综艺/国内综艺/1 100万个约定/第01期.mp4",
        "/综艺/国内综艺/1 100万个约定/第02期.mp4",
        "/综艺/国内综艺/1 100万个约定/0821杨超越喂丁禹兮吃炸竹虫.mp4",
        "/综艺/国内综艺/O Offer尽调局/第01期.mp4",
        // 英文电影目录不误剥 A / I
        "/电影/欧美/A Quiet Place/A.Quiet.Place.2018.1080p.mkv",
        "/电影/欧美/I Robot/I.Robot.2004.1080p.mkv",
    ]);
    assert_eq!(recs[0].inferred_media_type, "tv");
    assert_eq!(recs[0].clean_title, "大抗战");
    assert_eq!(recs[0].episode_number, 18);
    assert_eq!(recs[3].inferred_media_type, "movie");
    assert_eq!(recs[4].inferred_media_type, "movie");
    assert_eq!(recs[9].inferred_media_type, "movie");
    assert_eq!(recs[10].clean_title, "Offer尽调局");
    assert_eq!(recs[11].clean_title, "A Quiet Place");
    assert_eq!(recs[12].clean_title, "I Robot");
}

#[test]
fn version_tails_fullwidth_colon_and_version_score_guardrails() {
    let recs = recognize(&[
        "/动漫/儿童/猫和老鼠/猫和老鼠 电视剧/S01E01.mkv",
        "/动漫/儿童/猫和老鼠/猫和老鼠 珍藏版/S01E01.mkv",
        "/动漫/儿童/猫和老鼠/猫和老鼠 大电影/2002猫和老鼠：魔法戒指/猫和老鼠：魔法戒指 Tom and Jerry：The Magic Ring (2002).mkv",
        "/综艺/国内综艺/W 我的小尾巴 第二季 （完结）/第01期.mp4",
    ]);
    assert_eq!(recs[0].clean_title, "猫和老鼠");
    assert_eq!(recs[1].clean_title, "猫和老鼠");
    assert_eq!(recs[2].clean_title, "猫和老鼠：魔法戒指");
    assert_eq!(
        recs[2].en_title.as_deref(),
        Some("Tom and Jerry：The Magic Ring")
    );
    assert!(recs[3].clean_title.contains("我的小尾巴"));
    assert!(!recs[3].clean_title.contains("完结"));

    // UHD 原盘拿 4K + BluRay 高分；4kyu.cc 720p 不误打 4K；中文括号不产出 `【`
    let (uhd_tag, uhd_score) = extract_version_tag_and_score(
        "/🏷️我的115分享/电影/[蓝甲虫 2023][UHD原盘DIY简繁字幕].iso",
        "[蓝甲虫 2023][UHD原盘DIY简繁字幕].iso",
        "蓝甲虫",
        "iso",
    );
    assert!(uhd_tag.contains("4K"));
    assert!(uhd_score >= 450);

    let (site_tag, site_score) = extract_version_tag_and_score(
        "/电影/[一只鱼4kyu.cc豆瓣7.4分]咒怨.2002.BD720P.日语中字.mp4",
        "[一只鱼4kyu.cc豆瓣7.4分]咒怨.2002.BD720P.日语中字.mp4",
        "咒怨",
        "mp4",
    );
    assert!(!site_tag.contains("4K"));
    assert!(site_score < 200);

    let (bracket_tag, _) = extract_version_tag_and_score(
        "/电视剧/【测试剧】/S01E01.mp4",
        "S01E01.mp4",
        "测试剧",
        "mp4",
    );
    assert_ne!(bracket_tag, "【");
}

#[test]
fn empty_brackets_subgroup_prefix_and_cjk_bracket_en_title() {
    let conflicts = test_recognize_lines(
        &[
            "/🏷️我的115分享/综艺/真人秀/贾斯汀的魔术恶作剧[全6集][简繁英字幕].1080p.NF.WEB-DL/THE.MAGIC.PRANK.SHOW.S01E01.mkv".into(),
            "/电视剧/欧美/煤气灯 (2022)/Gaslit.S01E01.Will.2160p.STAN.WEB-DL.mkv".into(),
        ],
        &RecognizerOptions::default(),
    );
    assert_eq!(
        conflicts[0].record.as_ref().unwrap().clean_title,
        "THE MAGIC PRANK SHOW"
    );
    assert_eq!(conflicts[0].parse_reason, Some("目录与文件的片名冲突"));
    assert_eq!(
        conflicts[1].record.as_ref().unwrap().clean_title,
        "Gaslit Will"
    );
    assert_eq!(conflicts[1].parse_reason, Some("目录与文件的片名冲突"));

    let recs = recognize(&[
        "/电影/日漫剧场版/[VCB-Studio] Gekijouban KanColle [Ma10p_1080p].mkv",
        "/每日更新/动漫/国漫/2011-2019/2018.四海鲸骑.1-2季/四海鲸骑Ⅰ[Beyoud the Ocean Ⅰ][2018][01-12][60FPS][AVC][AAC&DDP][GB][1080P]/[GM-Team][国漫][四海鲸骑 第1季][Beyoud the Ocean Ⅰ][2018][01][60FPS][AVC][AAC&DDP][GB][1080P].mkv",
    ]);
    assert_eq!(recs[0].clean_title, "Gekijouban KanColle");
    assert_eq!(recs[1].clean_title, "四海鲸骑Ⅰ");
    assert_eq!(recs[1].en_title.as_deref(), Some("Beyoud the Ocean Ⅰ"));
}

#[test]
fn pure_numeric_movie_titles_vs_pure_year_filename_fallback() {
    let recs = recognize(&[
        "/电影/4K REMUX/1917 4K REMUX（2019）/1917 (2019) 2160p Atmos.mkv",
        "/🏷️我的115分享/电影/原盘/合集/15 115客户端可播电影 37.76T 1736/2012 (2009) - 2160p.mkv",
        "/每日更新/动漫/动漫剧场版/吞噬星空剧场版 决战原始星/2026.2160p.WEB-DL.H265.AAC.mp4",
        "/🏷️我的115分享/电影/韩国原盘/1987.iso",
    ]);
    assert_eq!(recs[0].inferred_media_type, "movie");
    assert_eq!(recs[0].clean_title, "1917");
    assert_eq!(recs[0].year, Some(2019));
    assert_eq!(recs[1].inferred_media_type, "movie");
    assert_eq!(recs[1].clean_title, "2012");
    assert_eq!(recs[1].year, Some(2009));
    assert_eq!(recs[2].inferred_media_type, "movie");
    assert_eq!(recs[2].clean_title, "吞噬星空剧场版 决战原始星");
    assert_eq!(recs[2].year, Some(2026));
    assert_eq!(recs[3].inferred_media_type, "movie");
    assert_eq!(recs[3].clean_title, "1987");
    assert_eq!(recs[3].year, None);
}

#[test]
fn ultra_long_tv_episodes_compact_hd_suffix_and_tvb_ch_prefix() {
    let recs = recognize(&[
        "/每日更新/电视剧/TVB Viu/爱·回家之开心速递/2801-2900/S01E2808.mp4",
        "/纪录片/谍战/终极谍报内幕/终极谍报内幕.S01E01HD1080P.官方中字.霸王龙压制组T-Rex.mp4",
        "/电视剧/港台/TVB/A/A 爱·回家/爱·回家/愛·回家.Ch002.执到宝.rmvb",
        // 声道 5.1Ch 不得误判为 Ch 集号
        "/电影/欧美/盗梦空间 (2010)/Inception.2010.1080p.5.1Ch.BluRay.mkv",
    ]);
    assert_eq!(recs[0].inferred_media_type, "tv");
    assert_eq!((recs[0].season_number, recs[0].episode_number), (1, 2808));
    assert_eq!(recs[1].inferred_media_type, "tv");
    assert_eq!((recs[1].season_number, recs[1].episode_number), (1, 1));
    assert_eq!(recs[2].inferred_media_type, "tv");
    assert_eq!((recs[2].season_number, recs[2].episode_number), (1, 2));
    assert_eq!(recs[3].inferred_media_type, "movie");
}

#[test]
fn auxiliary_season_and_version_subdirs_skipped_and_10bit_not_split() {
    let recs = recognize(&[
        "/纪录片/工程/流言终结者/S04(繁体字幕)/流言终结者S04E27.avi",
        "/动漫/儿童/【合集】爷青回/银魂(2006) [全367集+剧场版]/TV动画版 1080 h265 10bit/001.mkv",
        "/动漫/儿童/【合集】爷青回/银魂(2006) [全367集+剧场版]/TV动画版 1080 h265 10bit/003.mkv",
        // 紧邻年份的字母技术词仍保留年份末位数字
        "/电视剧/港台/倚天屠龙记1994H265/S01E01.mp4",
    ]);
    assert_eq!(recs[0].clean_title, "流言终结者");
    assert_eq!((recs[0].season_number, recs[0].episode_number), (4, 27));
    assert_eq!(recs[1].clean_title, "银魂");
    assert_eq!(recs[1].year, Some(2006));
    assert_eq!(recs[2].clean_title, "银魂");
    assert_eq!(recs[3].clean_title, "倚天屠龙记");
    assert_eq!(recs[3].year, Some(1994));
}

#[test]
fn bracket_ep_ranges_subgroup_noise_and_lang_tails_cleaned() {
    let conflict = test_recognize_lines(
        &["/每日更新/电视剧/日韩剧（115）/G/搞笑一家人.全167集韩语中字/不可阻挡地HighKick.E001.rmvb".into()],
        &RecognizerOptions::default(),
    );
    assert_eq!(
        conflict[0].record.as_ref().unwrap().clean_title,
        "不可阻挡地HighKick"
    );
    assert_eq!(conflict[0].parse_reason, Some("目录与文件的片名冲突"));

    let recs = recognize(&[
        "/电视剧/日本/合集/晨间／大河剧/晨间剧/花子与安妮[01-156][中日双语字幕][720P][MP4]/E001.mp4",
        "/电视剧/日本/合集/晨间／大河剧/晨间剧/多谢款待 [1-150][720P][MP4][诸神字幕组]/[诸神字幕组][多谢款待][Gochisousan][01][中日双语字幕][720P].mp4",
        "/电视剧/日本/合集/晨间／大河剧/晨间剧/阿政[1-150][共25周][720P][MP4][中日双语]/[001].mp4",
        "/电视剧/日本/合集/晨间／大河剧/晨间剧/小希 [mare][全156集][中日双语字幕][720P]/[诸神&三角][小希][mare][01v2][中日双语字幕][720P].mp4",
        "/每日更新/动漫/日本/2020/2020.甜梦猫.48集全.1080p/[星空字幕组][甜梦猫  Mewkledreamy][简日内嵌][1080p][MP4]/[XKSub][Mewkledreamy][01][CHS_JAP][1080p].mp4",
        "/电视剧/日本/合集/晨间／大河剧/晨间剧/小梅医生.繁中字幕/E001.rmvb",
        "/🏷️我的115分享/电视剧/TVB港剧/金装四大才子mytvsuper源码/四大才子 (1).mkv",
        "/🏷️我的115分享/电视剧/TVB港剧/金装四大才子mytvsuper源码/四大才子 (2).mkv",
        "/🏷️我的115分享/电视剧/TVB港剧/金装四大才子mytvsuper源码/四大才子 (3).mkv",
    ]);
    assert_eq!(recs[0].clean_title, "花子与安妮");
    assert_eq!(recs[1].clean_title, "多谢款待");
    assert_eq!(recs[2].clean_title, "阿政");
    assert_eq!(recs[3].clean_title, "小希");
    assert_eq!(recs[3].en_title.as_deref(), Some("mare"));
    assert_eq!(recs[4].clean_title, "甜梦猫");
    assert_eq!(recs[4].en_title.as_deref(), Some("Mewkledreamy"));
    assert_eq!(recs[5].clean_title, "小梅医生");
    assert_eq!(recs[6].inferred_media_type, "tv");
    assert_eq!(recs[6].clean_title, "金装四大才子");
}

#[test]
fn x_files_hyphen_en_title_tmdb_bracket_id_and_fallback_version_tag() {
    let recs = recognize(&[
        "/电视剧/欧美/美剧（已刮削）/X档案 (1993)/X档案.S02.The.X-Files.1994.1080p.Blu-ray.x265.AC3￡cXcY@FRDS/The.X-Files.S02E25.1994.1080p.Blu-ray.x265.10bit.AC3￡cXcY@FRDS.mkv",
        "/🏷️我的115分享/电影/Remux合集/更新合集13/龙珠Z剧场版8：燃烧吧!!热战·烈战·超激战 (1993) [tmdbid=34433][德版日语][简繁字幕]/龙珠Z剧场版8：燃烧吧!!热战·烈战·超激战 (1993).BluRay.GER.1080p.REMUX.AVC.DD.2.0-UBits.mkv",
        "/动漫/合集（115）/W/无能力者娜娜 (2020) {tmdb-101571}/Season 0/无能力者娜娜 - S00E01 - 第1集.mkv",
        "/综艺/国内综艺/L 令人心动的offer/令人心动的offer S07/20251022_第7期上纯享.mp4",
    ]);
    assert_eq!(recs[0].clean_title, "X档案");
    assert_eq!(recs[0].en_title.as_deref(), Some("The X-Files"));
    assert_eq!((recs[0].season_number, recs[0].episode_number), (2, 25));
    assert_eq!(recs[1].inferred_media_type, "movie");
    assert_eq!(recs[1].tmdb_id, Some(34433));
    assert_eq!(recs[1].year, Some(1993));
    assert_eq!(recs[2].tmdb_id, Some(101571));
    assert!(!recs[2].version_tag.contains("tmdb-"));
    assert!(!recs[2].version_tag.contains("2020)"));
    assert_ne!(recs[3].version_tag, "L");
}

#[test]
fn theatrical_movie_series_not_merged_as_tv_and_stray_movie_protected() {
    let recs = recognize(&[
        "/🏷️我的115分享/电影/原盘合集/名侦探柯南（剧场版）/名侦探柯南剧场版24：绯色的子弹.iso",
        "/🏷️我的115分享/电影/原盘合集/名侦探柯南（剧场版）/名侦探柯南剧场版25：万圣节的新娘.iso",
        "/🏷️我的115分享/电影/原盘合集/名侦探柯南（剧场版）/名侦探柯南剧场版26：黑铁的鱼影（台版蓝光原盘）.iso",
        // 同目录正片 >= 2 集时，混放的剧场版不被收编进剧集
        "/动漫/鬼灭之刃/鬼灭之刃 S01E01.mkv",
        "/动漫/鬼灭之刃/鬼灭之刃 S01E02.mkv",
        "/动漫/鬼灭之刃/鬼灭之刃 剧场版 无限列车篇 (2020).mkv",
    ]);
    assert_eq!(recs[0].inferred_media_type, "movie");
    assert_eq!(recs[1].inferred_media_type, "movie");
    assert_eq!(recs[2].inferred_media_type, "movie");
    assert_eq!(recs[3].inferred_media_type, "tv");
    assert_eq!(recs[5].inferred_media_type, "movie");
}

#[test]
fn golden_chinese_numerals_dated_episodes_specials_and_multi_season() {
    let recs = recognize(&[
        "/🏷️我的115分享/电视剧/美剧/美眉校探/第一季/【美眉校探.Veronica.Mars】【第一季】.EP18_S-Files.rmvb",
        "/综艺/国内综艺/Z 最强大脑 1-10季/最强大脑 S02/江苏卫视《最强大脑·第二季》（全十二集）.2015.第07集.HD720P.国语中字.mkv",
        "/综艺/国内综艺/X 喜人奇妙夜/S02/20251207_第11期不好笑惩罚室.mp4",
        "/综艺/国内综艺/Y 亚洲新声/20250523_先导片.mp4",
        "/电视剧/欧美/欧美剧（115）/法律与秩序：特殊受害者 (1999)/Season 12/法律与秩序：特殊受害者 - S12E23 - 第23集.mkv",
        "/每日更新/动漫/日本/2022/2022.莎木 Shenmue the Animation.13集全.1080p/[DMG][Shenmue_the_Animation][12][1080P][GB].mp4",
        "/纪录片/人物传记/中国古代人物/千古风流人物/千古风流人物 第3季/第08集 李清照：寻寻觅觅.mp4",
        "/电影/系列电影（115）/外语/小屁孩日记（系列）/小屁孩日记3 (2012) {tmdb-82650}/小屁孩日记3.Diary of a Wimpy Kid Dog Days (2012) - 2160p.ts",
    ]);
    assert_eq!((recs[0].season_number, recs[0].episode_number), (1, 18));
    assert_eq!((recs[1].season_number, recs[1].episode_number), (2, 7));
    assert_eq!((recs[2].season_number, recs[2].episode_number), (2, 11));
    assert_eq!(recs[2].air_date.as_deref(), Some("2025-12-07"));
    assert!(recs[3].is_special);
    assert_eq!(recs[3].season_number, 0);
    assert_eq!((recs[4].season_number, recs[4].episode_number), (12, 23));
    assert_eq!(recs[5].clean_title, "莎木");
    assert_eq!((recs[5].season_number, recs[5].episode_number), (1, 12));
    assert_eq!(recs[6].clean_title, "千古风流人物");
    assert_eq!((recs[6].season_number, recs[6].episode_number), (3, 8));
    assert_eq!(recs[7].inferred_media_type, "movie");
    assert_eq!(recs[7].tmdb_id, Some(82650));
}

#[test]
fn stacked_episodes_split_and_multi_version_and_filter_guardrails() {
    // 1. 续集名数字全叠 E02 且差异段可抽出真实集号 -> 安全拆集
    let stacked = recognize(&[
        "/电视剧/港台/僵尸道长2 (全40集)/僵尸道长2_A01.mkv",
        "/电视剧/港台/僵尸道长2 (全40集)/僵尸道长2_A02.mkv",
        "/电视剧/港台/僵尸道长2 (全40集)/僵尸道长2_A03.mkv",
        "/电视剧/港台/僵尸道长2 (全40集)/僵尸道长2_A04.mkv",
    ]);
    let eps: Vec<i32> = stacked.iter().map(|r| r.episode_number).collect();
    assert_eq!(eps, vec![1, 2, 3, 4]);

    // 2. 同集多版本（差异段仅画质标签，无不同集号）不得误拆
    let multi_ver = recognize(&[
        "/电视剧/美剧/绝命毒师/Breaking.Bad.S01E05.720p.mkv",
        "/电视剧/美剧/绝命毒师/Breaking.Bad.S01E05.1080p.mkv",
        "/电视剧/美剧/绝命毒师/Breaking.Bad.S01E05.2160p.REMUX.mkv",
    ]);
    assert!(multi_ver.iter().all(|r| r.episode_number == 5));

    // 3. 过滤护栏：样本视频与非视频文件必须被排除
    let filtered = test_recognize_lines(
        &[
            "/电影/测试片 (2024)/test-sample.mkv".into(),
            "/电影/测试片 (2024)/poster.jpg".into(),
            "/电影/测试片 (2024)/test.2024.1080p.mkv".into(),
        ],
        &RecognizerOptions::default(),
    );
    assert!(filtered[0].record.is_none());
    assert!(filtered[1].record.is_none());
    assert!(filtered[2].record.is_some());
}

#[test]
fn paired_trim_bd_iso_guardrail_bracket_pair_and_special_ep_number() {
    let recs = recognize(&[
        // 1. BD02800 蓝光原盘合集不得被 matched_prefixed 合并成假剧集
        "/🏷️我的115分享/电影/原盘/蓝光原盘/BD02800/BD02801.[电影甲 2010][原盘中字].iso",
        "/🏷️我的115分享/电影/原盘/蓝光原盘/BD02800/BD02802.[电影乙 2011][原盘中字].iso",
        "/🏷️我的115分享/电影/原盘/蓝光原盘/BD02800/BD02803.[电影丙 2012][原盘中字].iso",
        // 2. 括号内含 SxxExx + AVC 不得被 BRACKET_NOISE 整块吞掉
        "/电视剧/国产剧/过把瘾/[过把瘾][A.Sentimental.Story.1994.S01E03.1080i.HDTV.AVC.DD5.1-QHstudIo].ts",
        // 3. 成对括号 trim 护栏 + 圆括号原盘噪音 + 前导【07】编号 + [全10季]
        "/🏷️我的115分享/电影/原盘合集/名侦探柯南（剧场版）/名侦探柯南剧场版26：黑铁的鱼影（台版蓝光原盘）.iso",
        "/动漫/分级阅读/【07】Red Magic.Rocket Girl/01.mp4",
        "/动漫/分级阅读/【07】Red Magic.Rocket Girl/02.mp4",
        "/电视剧/美剧/[老友记][全10季][4K UHD原盘REMUX 官方简繁 双语字幕].Friends.S01-S10.1994/S01E01.mkv",
        // 4. SP31 特别篇提取集号 31，不再全部塌缩到 S00E01
        "/动漫/蜡笔小新/蜡笔小新 SP31（2002.04.20） 特别版_高清.mp4",
    ]);
    assert_eq!(recs[0].inferred_media_type, "movie");
    assert_eq!(recs[1].inferred_media_type, "movie");
    assert_eq!(recs[2].inferred_media_type, "movie");
    assert_eq!(recs[3].inferred_media_type, "tv");
    assert_eq!((recs[3].season_number, recs[3].episode_number), (1, 3));
    assert_eq!(recs[4].clean_title, "名侦探柯南剧场版26：黑铁的鱼影");
    assert_eq!(recs[5].clean_title, "Red Magic Rocket Girl");
    assert_eq!(recs[7].clean_title, "老友记");
    assert!(recs[8].is_special);
    assert_eq!((recs[8].season_number, recs[8].episode_number), (0, 31));
}

#[test]
fn category_bucket_blackhole_cn_embedded_year_movie_special_and_confidence() {
    use super::compute_parse_confidence;

    let recs = recognize(&[
        // 1. 国家/地区分类桶不吞并不同作品，同时保护《日本沉没》不被误跳过
        "/每日更新/动漫/日本/OVA/[Snow-Raws] 翠星のガルガンティア 第12話.mkv",
        "/电视剧/日本/日本沉没 (2021)/S01E01.mkv",
        // 2. 片名内嵌 YYYY年+汉字 不被截断
        "/每日更新/电视剧/国产剧（115）/致1999年的自己/致1999年的自己 - S01E09 - 第 9 集.mp4",
        // 3. 电影路径下英文单数 Special 不误判为 S00 剧集，但剧集 Specials 仍保留
        "/🏷️我的115分享/电影/原盘/蓝光原盘/BD13200/BD13287.[特殊身份_Special_ID_2013][美版_DIY中字].iso",
        "/电视剧/欧美/神秘博士/Specials/Doctor.Who.Christmas.Special.mkv",
        // 4. 全角点前导集号 + 超长季号 S62E16
        "/每日更新/动漫/国漫/某国漫/23．“我”成为了流量的粉头.mp4",
        "/动漫/合集（115）/P/霹雳布袋戏 (1988) {tmdb-19530}/霹雳布袋戏 - S62E16 - 第16集.mp4",
    ]);
    assert_ne!(recs[0].clean_title, "日本");
    assert_eq!(recs[1].clean_title, "日本沉没");
    assert_eq!(recs[2].clean_title, "致1999年的自己");
    assert_eq!((recs[2].season_number, recs[2].episode_number), (1, 9));
    assert_eq!(recs[3].inferred_media_type, "movie");
    assert!(!recs[3].is_special);
    assert!(recs[4].is_special);
    assert_eq!(recs[4].season_number, 0);
    assert_eq!((recs[6].season_number, recs[6].episode_number), (62, 16));

    // Tier 1 置信度分层
    assert_eq!(compute_parse_confidence("战金岭", Some(2016), None), 2);
    assert_eq!(compute_parse_confidence("心", Some(2003), None), 2);
    assert_eq!(compute_parse_confidence("人鱼小姐 [张瑞希 金成珉]", None, None), 1);
    assert_eq!(compute_parse_confidence("BD18502 [星河战队3]", Some(2008), None), 1);
    assert_eq!(compute_parse_confidence("致", None, None), 1);
}

#[test]
fn generic_language_filename_under_range_collection_walks_up_to_show_folder() {
    use crate::sync::parser;

    let recs = recognize(&[
        // 正例：1-12合集/English.avi 不得把纯语言词 English 识别为独立电影送往 TMDB
        "刮削失败/动漫/儿童/大块头玛泽 Big Muzzy/1-12合集/English.strm#http://xiaoya.host:5678/d/动漫/儿童/大块头玛泽%20Big%20Muzzy/1-12合集/English.avi?sign=SIGN_STR",
        // 护栏 1：含 English 的真实电影片名不受影响
        "/电影/欧美/The English Patient (1996)/The.English.Patient.1996.1080p.mkv",
        // 护栏 2：普通合集目录下的真实电影保持独立电影
        "/电影/经典合集/霸王别姬 (1993).mkv",
    ]);
    assert_eq!(recs[0].clean_title, "大块头玛泽");
    assert_eq!(recs[0].en_title.as_deref(), Some("Big Muzzy"));
    assert_eq!(recs[0].root_dir, "动漫/儿童/大块头玛泽 Big Muzzy");

    assert_eq!(recs[1].clean_title, "The English Patient");
    assert_eq!(recs[1].year, Some(1996));
    assert!(!parser::is_generic_non_title("Johnny English"));
    assert!(parser::is_generic_non_title("English"));
    assert!(parser::is_generic_non_title("Chinese"));

    assert_eq!(recs[2].clean_title, "霸王别姬");
    assert_eq!(recs[2].year, Some(1993));
    assert_eq!(recs[2].inferred_media_type, "movie");
}

#[test]
fn titles_containing_universe_or_bdrip_not_treated_as_collection_folders() {
    let recs = recognize(&[
        // 正例 1：片名含「宇宙」的剧集目录必须被当作真实作品目录，保留片名与年份 2016
        "/动漫/儿童/【合集】爷青回/数码宝贝(1999) [七季全]/数码宝贝07宇宙：应用怪兽(2016) [国语]/S01E01.mkv",
        // 正例 2：片名含 BDRip 的番剧目录不能被当作合集跳过
        "/动漫/日漫/[LoliHouse] Danganronpa 3 [BDRip 1080p HEVC-10bit FLAC]/01.mkv",
        "/动漫/日漫/[LoliHouse] Danganronpa 3 [BDRip 1080p HEVC-10bit FLAC]/02.mkv",
        // 正例 3：片名含「纪录片」的作品目录不能被当作合集跳过
        "/纪录片/历史/[道兰][NHK纪录片]关口知宏中国铁道大纪行/01.mp4",
        "/纪录片/历史/[道兰][NHK纪录片]关口知宏中国铁道大纪行/02.mp4",
        "/纪录片/历史/[道兰][NHK纪录片]关口知宏中国铁道大纪行/03.mp4",
        // 护栏：真正的电影宇宙合集目录仍按合集拆分为独立电影
        "/电影/漫威电影宇宙/钢铁侠 (2008).mkv",
    ]);
    assert_eq!(recs[0].clean_title, "数码宝贝07宇宙：应用怪兽");
    assert_eq!(recs[0].year, Some(2016));
    assert_eq!(recs[0].inferred_media_type, "tv");
    assert_eq!((recs[0].season_number, recs[0].episode_number), (1, 1));
    assert!(!recs[0].root_dir.contains("::"));

    assert_eq!(recs[1].clean_title, "Danganronpa 3");
    assert_eq!(recs[1].inferred_media_type, "tv");

    assert!(recs[3].clean_title.contains("关口知宏中国铁道大纪行"));
    assert_eq!(recs[3].inferred_media_type, "tv");

    assert_eq!(recs[6].clean_title, "钢铁侠");
    assert_eq!(recs[6].year, Some(2008));
    assert_eq!(recs[6].inferred_media_type, "movie");
}

#[test]
fn tightened_bundle_specials_season_prefix_index_bare_and_trailing_slash_guardrails() {
    use super::RecognizerOptions;

    let opts = RecognizerOptions::default();

    // 1. 断行无扩展名片段与尾斜杠目录 URL 被拦截为 invalid_path
    let bad = test_recognize_lines(
        &[
            "115/动漫/剧场版/数码宝贝02：前篇・数码宝贝飓风登陆!! (2000)/{tmdb-98299}/数码宝贝02：前篇・数码宝贝".into(),
            "115/动漫/x.strm#http://xiaoya.host:5678/d/🏷️我的115分享/".into(),
        ],
        &opts,
    );
    assert_eq!(bad[0].excluded_reason, Some("invalid_path"));
    assert_eq!(bad[1].excluded_reason, Some("invalid_path"));

    // 2. +OVA / +SP 合集目录不传染 S00；电影路径中文「特别篇：X进化」保持 movie 并触发复核；带副标题季目录跳过；相邻年份 2000.1975 正确取 1975
    let res = test_recognize_lines(
        &[
            "/每日更新/动漫/日本/2018/2018.妖精森林的小不点.12集全+OVA.1080p/妖精森林的小不点11.mkv".into(),
            "/🏷️我的115分享/电影/Remux合集/更新合集9/数码宝贝 剧场版/特别篇：X进化.mkv".into(),
            "/每日更新/动漫/国漫/2011-2019/2017.枪神记.36集全/第2季：特工世界/05.mp4".into(),
            "/🏷️我的115分享/合集3/个人 集团合集/史泰龙电影合集/影视帝国(bbs.cnxp.com).死亡飞车2000.Death.Race.2000.1975.720p.BluRay.rmvb".into(),
            "/🏷️我的115分享/电影/原盘/合集/12 新排重蓝光原盘/意大利 4k蓝光原盘 文件120 8.22T 2024|12|23/鳄鱼河历险记(1979).iso".into(),
            "/🏷️我的115分享/合集1/电影合集包/沉默的天使.S01-S02.2018-2020/沉默的天使.S01.The.Alienist.2018/The.Alienist.S01E01.mkv".into(),
            "/🏷️我的115分享/合集1/电影合集包/沉默的天使.S01-S02.2018-2020/沉默的天使.S02.The.Alienist.2020/The.Alienist.S02E06.mkv".into(),
            "/电影/欧美/V 字仇杀队/V 字仇杀队 (2005).mkv".into(),
        ],
        &opts,
    );
    let r0 = res[0].record.as_ref().unwrap();
    assert_eq!(r0.clean_title, "妖精森林的小不点");
    assert!(!r0.is_special);
    assert_eq!((r0.season_number, r0.episode_number), (1, 11));

    let r1 = res[1].record.as_ref().unwrap();
    assert_eq!(r1.inferred_media_type, "movie");
    assert!(!r1.is_special);
    assert_eq!(res[1].parse_reason, Some("无年份文件的片名与作品目录不一致"));

    let r2 = res[2].record.as_ref().unwrap();
    assert_eq!(r2.clean_title, "枪神记");
    assert_eq!(r2.year, Some(2017));
    assert_eq!((r2.season_number, r2.episode_number), (2, 5));

    let r3 = res[3].record.as_ref().unwrap();
    assert_eq!(r3.year, Some(1975));

    let r4 = res[4].record.as_ref().unwrap();
    assert_eq!(r4.clean_title, "鳄鱼河历险记");
    assert_eq!(r4.year, Some(1979));
    assert_eq!(res[4].parse_reason, None);

    let r5 = res[5].record.as_ref().unwrap();
    let r6 = res[6].record.as_ref().unwrap();
    assert_eq!(r5.root_dir, r6.root_dir);

    let r7 = res[7].record.as_ref().unwrap();
    assert_eq!(r7.clean_title, "V 字仇杀队");

    // 3. 批量同级 >=2 索引目录可安全剥离单字母；纯数字孤集标记缺少上下文；成对相邻纯数字则正常收敛为 tv
    let batch_idx = test_recognize_lines(
        &[
            "/电视剧/国产剧/A 大侠霍元甲/S01E01.mkv".into(),
            "/电视剧/国产剧/G 国家宝藏/S01E01.mkv".into(),
        ],
        &opts,
    );
    assert_eq!(batch_idx[0].record.as_ref().unwrap().clean_title, "大侠霍元甲");
    assert_eq!(batch_idx[1].record.as_ref().unwrap().clean_title, "国家宝藏");

    let single_bare = test_recognize_lines(
        &["/每日更新/动漫/115合集-4/X/星球大战：幻境/01.mkv".into()],
        &opts,
    );
    assert_eq!(
        single_bare[0].parse_reason,
        Some("纯数字文件名缺少季集目录或同级分集上下文")
    );

    let batch_bare = test_recognize_lines(
        &[
            "/每日更新/动漫/115合集-4/X/星球大战：幻境/01.mkv".into(),
            "/每日更新/动漫/115合集-4/X/星球大战：幻境/02.mkv".into(),
        ],
        &opts,
    );
    assert_eq!(batch_bare[0].record.as_ref().unwrap().inferred_media_type, "tv");
    assert_eq!(batch_bare[0].parse_reason, None);

    // 4. SE05 季目录跳过、单位数整理日期 2025|2|22、1800-1959 年份区间排除、S1-3 区间与电影双端同名特别篇
    let p1 = test_recognize_lines(
        &[
            "/整理中/美剧迷/《都市侠盗》1-6季/SE05（15集）1080P/S05E09.mkv".into(),
            "/🏷️我的115分享/电影/原盘/合集/12 新排重蓝光原盘/美国 1800-1959 4k蓝光原盘文件121 8.29T 2025|2|22/铁臂煞星(1954).2160p.iso".into(),
            "/每日更新/电影/欧美/银河护卫队：圣诞特别篇/银河护卫队：圣诞特别篇 The Guardians of the Galaxy Holiday Special.2022.HD1080P.mp4".into(),
            "/🏷️我的115分享/电视剧/日剧2/緊急取調室 S1-3+SP Amzn 1080p/緊急取調室 SP 2015/ドラマスペシャル 緊急取調室〜.mp4".into(),
        ],
        &opts,
    );
    let p1_0 = p1[0].record.as_ref().unwrap();
    assert_eq!(p1_0.clean_title, "《都市侠盗》1-6季");
    assert_eq!((p1_0.season_number, p1_0.episode_number), (5, 9));

    let p1_1 = p1[1].record.as_ref().unwrap();
    assert_eq!(p1_1.clean_title, "铁臂煞星");
    assert_eq!(p1_1.year, Some(1954));
    assert_eq!(p1[1].parse_reason, None);

    let p1_2 = p1[2].record.as_ref().unwrap();
    assert_eq!(p1_2.inferred_media_type, "movie");
    assert!(!p1_2.is_special);
    assert_eq!(p1_2.clean_title, "银河护卫队：圣诞特别篇");

    let p1_3 = p1[3].record.as_ref().unwrap();
    assert!(p1_3.is_special);
    assert!(!p1_3.clean_title.contains("-3"));

    // 5. 第 4 轮核查补漏：带空格分辨率 ( 1080 X 1920 )、-V 片名后缀、S1950E49 年份季号与剧集目录下有年份冲突文件
    let v4 = test_recognize_lines(
        &[
            "/🏷️我的115分享/合集2/电影合集各种类型/高清彩色修复 老电影合集/1080P高清上色修复《斩断魔爪》1954年 中国反特谍战老电影 ( 1080 X 1920 ).mp4".into(),
            "/动漫/儿童/【合集】爷青回/游戏王(1998) [系列大合集]/06.游戏王ARC-V.2014.148集/67.mp4".into(),
            "/动漫/儿童/猫和老鼠 (1940)/Season 1950/Tom and Jerry (1940) - S1950E49 - Smarty Cat (1080p HMAX WEB-DL x265).mkv".into(),
            "/动漫/儿童/猫和老鼠 Tom and Jerry (1940)/Season 1950/Tom and Jerry (1940) - S1950E49 - Smarty Cat (1080p HMAX WEB-DL x265).mkv".into(),
            "/电视剧/港台/TVB/G/G 国际刑警/國際刑警1997-09罌之訟04.1997.WEBRip.2AC3.HKFACT-NO.7.mkv".into(),
        ],
        &opts,
    );
    let v4_0 = v4[0].record.as_ref().unwrap();
    assert_eq!(v4_0.year, Some(1954));

    let v4_1 = v4[1].record.as_ref().unwrap();
    assert!(v4_1.clean_title.contains("ARC-V"));

    let v4_2 = v4[2].record.as_ref().unwrap();
    assert_eq!(v4_2.inferred_media_type, "tv");
    assert_eq!(v4_2.clean_title, "Tom and Jerry");
    assert_eq!((v4_2.season_number, v4_2.episode_number), (1950, 49));
    assert_eq!(v4[2].parse_reason, Some("目录与文件的片名冲突"));

    let v4_3 = v4[3].record.as_ref().unwrap();
    assert_eq!(v4_3.inferred_media_type, "tv");
    assert_eq!(v4_3.clean_title, "猫和老鼠");
    assert_eq!((v4_3.season_number, v4_3.episode_number), (1950, 49));
    assert_eq!(v4[3].parse_reason, None);

    assert_eq!(v4[4].parse_reason, Some("目录与文件的片名冲突"));

    // 6. 第 5 轮补漏：含蓝光原盘 / 国英双语中字 / 双语字幕 / HR-HDTV 残留标签的文件名降级复核
    let v5 = test_recognize_lines(
        &[
            "/🏷️我的115分享/合集2/原盘合集整理中/李连杰/狼犬丹尼 剧场版+未分级版 美版蓝光原盘DIY国英双语中字 Unleashed.2005.2in1.UNRATED.BluRay.1080p.VC-1.DTS-HD.MA.5.1-ABCD@TTG.iso".into(),
            "/电影/人人影视电影合集/Back.to.the.Future.回到未来.双语字幕.HR-HDTV.AC3.1024x576x264-人人影视制作.mkv".into(),
        ],
        &opts,
    );
    assert_eq!(v5[0].parse_reason, Some("清洗后的片名仍含编码、压制组或语言标签"));
    assert_eq!(v5[1].parse_reason, Some("清洗后的片名仍含编码、压制组或语言标签"));
}


#[test]
fn index_ids_require_their_own_matching_title_and_year() {
    let parse = |line: &str| {
        super::Recognizer::new(&RecognizerOptions::default())
            .parse_with_review(line, &mut vec![]).unwrap()
    };
    let (matched, review) = parse("同名作品 (2020) {tmdb-123} tt1234567/01.strm#/电影/同名作品 (2020)/同名作品.mkv");
    assert_eq!(review, None);
    assert_eq!(matched.tmdb_id, Some(123));
    assert_eq!(matched.imdb_id.as_deref(), Some("tt1234567"));
    for segment in ["另一作品 (2020) {tmdb-123} tt1234567", "{tmdb-123}", "同名作品 {tmdb-123}"] {
        let (record, _) = parse(&format!("同名作品 (2020)/{segment}/01.strm#/电影/同名作品 (2020)/同名作品.mkv"));
        assert_eq!((record.tmdb_id, record.imdb_id), (None, None), "{segment}");
    }
    let (split, review) = parse("目录作品 (2020) {tmdb-123}/01.strm#/电视剧/目录作品 (2020)/独立作品.S01E01.mkv");
    assert_eq!(split.clean_title, "独立作品");
    assert_eq!(split.tmdb_id, None);
    assert_eq!(review, Some("目录与文件的片名冲突"));
    for index in ["别名 {tmdb-456}", "同名作品 (2020) tt7654321", "同名作品 (2010) {tmdb-123}",
                  "同名作品 (2020) {tmdb-456}/甲/乙/丙/丁"] {
        let (record, review) = parse(&format!("{index}/01.strm#/电影/同名作品 (2020) {{tmdb-123}} tt1234567/同名作品.mkv"));
        assert_eq!(record.tmdb_id, Some(123));
        assert_eq!(record.imdb_id.as_deref(), Some("tt1234567"));
        assert_eq!(review, Some("索引路径与物理路径的年份或 ID 冲突"));
    }
}

#[test]
fn tech_prefix_and_multiple_segment_ids_preserve_conflict_review() {
    let parse = |line: &str| {
        super::Recognizer::new(&RecognizerOptions::default())
            .parse_with_review(line, &mut vec![]).unwrap()
    };

    // P1-01: 技术标签前缀后若仍有真实片名，不得吞掉片名并误归并到父目录作品。
    let (diff_movie, review) = parse("/电影/盗梦空间 (2010) {tmdb-27205}/4K.星际穿越.mkv");
    assert_eq!(diff_movie.clean_title, "星际穿越");
    assert_eq!(review, Some("目录与文件的片名冲突"));

    // 纯技术标签文件（无独立片名）仍可归属父目录。
    let (bare_tech, bare_review) = parse("/电影/盗梦空间 (2010) {tmdb-27205}/4K.BDMV.mkv");
    assert_eq!(bare_tech.clean_title, "盗梦空间");
    assert_eq!(bare_review, None);

    // P1-04: 同段出现多个不同 ID 时必须清零该冲突 ID 并标记复核；相同 ID 重复则保留。
    let (right_multi, right_review) =
        parse("/电影/同名作品 (2020) {tmdb-123} {tmdb-456}/同名作品.mkv");
    assert_eq!(right_multi.tmdb_id, None);
    assert_eq!(right_review, Some("目录与文件的外部 ID 冲突"));

    let (left_multi, left_review) =
        parse("同名作品 (2020) {tmdb-123} {tmdb-456}/01.strm#/电影/同名作品 (2020) {tmdb-123}/同名作品.mkv");
    assert_eq!(left_multi.tmdb_id, Some(123));
    assert_eq!(left_review, Some("索引路径与物理路径的年份或 ID 冲突"));

    let (same_dup, same_review) =
        parse("/电影/同名作品 (2020) {tmdb-123} [tmdbid=123] tt1234567/同名作品.mkv");
    assert_eq!(same_dup.tmdb_id, Some(123));
    assert_eq!(same_dup.imdb_id.as_deref(), Some("tt1234567"));
    assert_eq!(same_review, None);
    assert!(!same_dup.external_id_conflict);
}

#[test]
fn ancestor_and_left_multi_segment_id_conflicts_are_preserved_independently() {
    let parse = |line: &str| {
        super::Recognizer::new(&RecognizerOptions::default())
            .parse_with_review(line, &mut vec![])
            .unwrap()
    };

    // P1-02 右侧：即使命中首个有效作品目录，仍须向上扫描剩余父级目录的外部 ID 冲突。
    let (ancestor_conflict, review) =
        parse("/电视剧/同名作品 {tmdb-123}/同名作品 {tmdb-456}/S01E01.mkv");
    assert_eq!(ancestor_conflict.tmdb_id, None);
    assert!(ancestor_conflict.external_id_conflict);
    assert_eq!(review, Some("目录与文件的外部 ID 冲突"));

    // 反例：父子目录携带相同 TMDB ID 不误判冲突。
    let (ancestor_same, same_review) =
        parse("/电视剧/同名作品 {tmdb-123}/同名作品 {tmdb-123}/S01E01.mkv");
    assert_eq!(ancestor_same.tmdb_id, Some(123));
    assert!(!ancestor_same.external_id_conflict);
    assert_eq!(same_review, None);

    // P1-02 左侧：跨段互斥 ID 即使在不同段或无片名段也必须检出并保留冲突标记。
    let (left_cross_tmdb, left_tmdb_review) = parse(
        "同名作品 (2020) {tmdb-111}/{tmdb-222}/01.strm#/电影/同名作品 (2020)/同名作品.mkv",
    );
    assert_eq!(left_cross_tmdb.tmdb_id, None);
    assert!(left_cross_tmdb.external_id_conflict);
    assert_eq!(left_tmdb_review, Some("索引路径与物理路径的年份或 ID 冲突"));

    let (left_cross_imdb, left_imdb_review) = parse(
        "同名作品 (2020) tt1111111/独立段 tt2222222/01.strm#/电影/同名作品 (2020)/同名作品.mkv",
    );
    assert_eq!(left_cross_imdb.imdb_id, None);
    assert!(left_cross_imdb.external_id_conflict);
    assert_eq!(left_imdb_review, Some("索引路径与物理路径的年份或 ID 冲突"));

    // 反例：仅年份冲突但外部 ID 一致时，不置 external_id_conflict。
    let (year_only, year_review) = parse(
        "同名作品 (2010) {tmdb-123}/01.strm#/电影/同名作品 (2020) {tmdb-123}/同名作品.mkv",
    );
    assert_eq!(year_only.tmdb_id, Some(123));
    assert!(!year_only.external_id_conflict);
    assert_eq!(year_review, Some("索引路径与物理路径的年份或 ID 冲突"));

    // P0-02：物理路径外部 ID 冲突即使随后被索引冲突覆写 review 文案，独立冲突标记仍必须保持 true。
    let (overwritten, overwritten_review) = parse(
        "同名作品 (2010) {tmdb-123}/01.strm#/电影/同名作品 (2020) {tmdb-123} {tmdb-456}/同名作品.mkv",
    );
    assert_eq!(overwritten.tmdb_id, None);
    assert!(overwritten.external_id_conflict);
    assert_eq!(overwritten_review, Some("索引路径与物理路径的年份或 ID 冲突"));
}

#[test]
fn movie_disc_part_prefixes_preserve_independent_titles_and_pure_id_dirs_are_kept() {
    let rec = super::Recognizer::new(&RecognizerOptions::default());

    // P1-03 正例：CD1 / DISC 1 / PART 1 前缀后接独立电影正片名时不得吞掉片名并误绑父目录。
    for file in ["CD1.星际穿越.mkv", "DISC 1.星际穿越.mkv", "PART 1.星际穿越.mkv"] {
        let (record, review) = rec
            .parse_with_review(&format!("/电影/盗梦空间 (2010) {{tmdb-27205}}/{file}"), &mut vec![])
            .unwrap();
        assert_eq!(record.clean_title, "星际穿越", "{file}");
        assert_eq!(review, Some("目录与文件的片名冲突"), "{file}");
    }

    // P1-03 反例：纯分段/光盘技术文件名与剧集 S01E01 副标题仍保持归属父目录。
    for file in ["CD1.mkv", "CD1.1080p.mkv", "DISC 2.BluRay.mkv"] {
        let (record, review) = rec
            .parse_with_review(&format!("/电影/盗梦空间 (2010) {{tmdb-27205}}/{file}"), &mut vec![])
            .unwrap();
        assert_eq!(record.clean_title, "盗梦空间", "{file}");
        assert_eq!(review, None, "{file}");
    }
    let (tv_sub, tv_review) = rec
        .parse_with_review("/电视剧/盗梦空间/S01E01.分集副标题.mkv", &mut vec![])
        .unwrap();
    assert_eq!(tv_sub.clean_title, "盗梦空间");
    assert_eq!(tv_review, None);

    // P1-04 正例：纯 {tmdb-xxx} / tt... 目录 + 纯技术文件名不得被丢弃，保留占位片名与复核状态。
    let (pure_tmdb, pure_tmdb_review) = rec
        .parse_with_review("/电影/{tmdb-27205}/1080p.mkv", &mut vec![])
        .unwrap();
    assert_eq!(pure_tmdb.clean_title, "{tmdb-27205}");
    assert_eq!(pure_tmdb.tmdb_id, Some(27205));
    assert_eq!(pure_tmdb.root_dir, "电影/{tmdb-27205}");
    assert!(!pure_tmdb.external_id_conflict);
    assert_eq!(pure_tmdb_review, Some("路径缺少片名，仅包含外部 ID"));

    let (pure_imdb, pure_imdb_review) = rec
        .parse_with_review("/电影/tt1375666/1080p.mkv", &mut vec![])
        .unwrap();
    assert_eq!(pure_imdb.clean_title, "tt1375666");
    assert_eq!(pure_imdb.imdb_id.as_deref(), Some("tt1375666"));
    assert_eq!(pure_imdb.root_dir, "电影/tt1375666");
    assert_eq!(pure_imdb_review, Some("路径缺少片名，仅包含外部 ID"));

    // P1-04 反例：既无片名又无合法唯一外部 ID（或存在外部 ID 冲突）的裸技术文件仍返回 unrecognized_title。
    assert_eq!(
        rec.parse_with_review("/电影/合集/1080p.mkv", &mut vec![]),
        Err("unrecognized_title")
    );
    assert_eq!(
        rec.parse_with_review("/电影/{tmdb-111} {tmdb-222}/1080p.mkv", &mut vec![]),
        Err("unrecognized_title")
    );
}
