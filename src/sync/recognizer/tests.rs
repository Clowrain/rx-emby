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
        // 纪录片 >= 3 前导集号收敛
        "/纪录片/军事战争/大抗战/018 夜袭阳明堡机场.mp4",
        "/纪录片/军事战争/大抗战/020 淞沪会战.mp4",
        "/纪录片/军事战争/大抗战/105 上高战役.mp4",
        // TED 演讲不收敛
        "/纪录片/TED演讲合集/2016年TED演讲/01 ShondaRhimes.mp4",
        "/纪录片/TED演讲合集/2016年TED演讲/02 JodyWilliams.mp4",
        "/纪录片/TED演讲合集/2016年TED演讲/03 LeeCronin.mp4",
        // 同目录 >=2 tv 文件收编漏网单期，但排除剧场版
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
    assert_eq!(recs[8].inferred_media_type, "tv");
    assert_eq!(recs[8].clean_title, "100万个约定");
    assert_eq!(recs[9].clean_title, "Offer尽调局");
    assert_eq!(recs[10].clean_title, "A Quiet Place");
    assert_eq!(recs[11].clean_title, "I Robot");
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
    let recs = recognize(&[
        "/🏷️我的115分享/综艺/真人秀/贾斯汀的魔术恶作剧[全6集][简繁英字幕].1080p.NF.WEB-DL/THE.MAGIC.PRANK.SHOW.S01E01.mkv",
        "/电影/日漫剧场版/[VCB-Studio] Gekijouban KanColle [Ma10p_1080p].mkv",
        "/每日更新/动漫/国漫/2011-2019/2018.四海鲸骑.1-2季/四海鲸骑Ⅰ[Beyoud the Ocean Ⅰ][2018][01-12][60FPS][AVC][AAC&DDP][GB][1080P]/[GM-Team][国漫][四海鲸骑 第1季][Beyoud the Ocean Ⅰ][2018][01][60FPS][AVC][AAC&DDP][GB][1080P].mkv",
        "/电视剧/欧美/煤气灯 (2022)/Gaslit.S01E01.Will.2160p.STAN.WEB-DL.mkv",
    ]);
    assert_eq!(recs[0].clean_title, "贾斯汀的魔术恶作剧");
    assert!(!recs[0].clean_title.contains('['));
    assert_eq!(recs[1].clean_title, "Gekijouban KanColle");
    assert_eq!(recs[2].clean_title, "四海鲸骑Ⅰ");
    assert_eq!(recs[2].en_title.as_deref(), Some("Beyoud the Ocean Ⅰ"));
    assert_eq!(recs[3].clean_title, "煤气灯");
}
