mod helpers;
mod patterns;
mod scan_ep;
mod scan_title;

pub use helpers::{bare, bare_episode, episode_label, loose, trim};
pub use patterns::{
    episode_bundle, extract_se_season_subdir, has_leading_season_prefix, has_special_episode_code,
    range, release_residue,
};

use helpers::padded_episode;
use patterns::{EP, PAIR};
use scan_ep::{extract_date_and_strip_noise, extract_ids, extract_season_episode};
use scan_title::{extract_special, extract_year_and_title};

pub struct Tokens {
    pub title: String,
    pub english: Option<String>,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub part_only_episode: bool,
    pub explicit_season_ep: bool,
    pub explicit_episode: bool,
    pub date: Option<String>,
    pub special: Option<String>,
    pub special_is_en_word_only: bool,
    pub tmdb: Option<i32>,
    pub imdb: Option<String>,
    pub tmdb_conflict: bool,
    pub imdb_conflict: bool,
    pub series_hint: bool,
}

/// 判断视频文件名（含扩展名）是否包含显式季集或分集编号，保护带日期文件不被播出日期改写集号。
pub fn has_explicit_episode_token(file_name: &str) -> bool {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(head, _)| head);
    scan_file(stem).explicit_episode
}

pub fn normalize_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '０'..='９' => (b'0' + (c as u32 - '０' as u32) as u8) as char,
            _ => c,
        })
        .collect()
}

pub(crate) fn number(value: &str) -> Option<i32> {
    if let Ok(n) = value.parse() {
        return Some(n);
    }
    let mut total = 0;
    let mut digit = 0;
    for c in value.chars() {
        match c {
            '十' => {
                total += digit.max(1) * 10;
                digit = 0;
            }
            '百' => {
                total += digit.max(1) * 100;
                digit = 0;
            }
            '两' => digit = 2,
            '〇' => digit = 0,
            _ => digit = "零一二三四五六七八九".chars().position(|n| n == c)? as i32,
        }
    }
    Some(total + digit)
}

pub fn scan(s: &str) -> Tokens {
    scan_segment(s, false)
}

pub fn scan_file(s: &str) -> Tokens {
    scan_segment(s, true)
}

fn scan_segment(s: &str, file: bool) -> Tokens {
    let mut normalized = normalize_digits(s).replace('_', " ");
    let extra_episode = episode_label(&normalized, false)
        .or_else(|| {
            if file && !PAIR.is_match(&normalized) && !EP.is_match(&normalized) {
                padded_episode(&normalized)
            } else {
                None
            }
        })
        .map(|(range, n)| {
            normalized.replace_range(range, " ");
            n
        });

    let ids = extract_ids(&normalized);
    let (date, series_hint, numbered_ep, stripped) = extract_date_and_strip_noise(&ids.cleaned);
    let se = extract_season_episode(&stripped, numbered_ep, extra_episode);
    let sp = extract_special(
        &se.cleaned,
        se.explicit_season_ep,
        se.explicit_episode,
        se.episode.is_some(),
    );
    let episode = se.episode.or(sp.special_episode);
    let (title, english, year) = extract_year_and_title(&se.cleaned);

    Tokens {
        title,
        english,
        year,
        season: se.season,
        episode,
        part_only_episode: se.part_only_episode,
        explicit_season_ep: se.explicit_season_ep,
        explicit_episode: se.explicit_episode,
        date,
        special: sp.special,
        special_is_en_word_only: sp.special_is_en_word_only,
        tmdb: ids.tmdb,
        imdb: ids.imdb,
        tmdb_conflict: ids.tmdb_conflict,
        imdb_conflict: ids.imdb_conflict,
        series_hint,
    }
}

pub fn has_chinese(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

pub fn title_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .map(simplify_traditional_char)
        .flat_map(char::to_lowercase)
        .collect()
}

fn simplify_traditional_char(c: char) -> char {
    match c {
        '愛' => '爱',
        '烏' => '乌',
        '龍' => '龙',
        '國' => '国',
        '戲' => '戏',
        '劇' => '剧',
        '電' => '电',
        '戰' => '战',
        '歸' => '归',
        '夢' => '梦',
        '萬' => '万',
        '與' => '与',
        '為' => '为',
        '點' => '点',
        '時' => '时',
        '間' => '间',
        '門' => '门',
        '開' => '开',
        '關' => '关',
        '來' => '来',
        '還' => '还',
        '對' => '对',
        '會' => '会',
        '說' => '说',
        '話' => '话',
        '語' => '语',
        '書' => '书',
        '畫' => '画',
        '樂' => '乐',
        '車' => '车',
        '馬' => '马',
        '魚' => '鱼',
        '鳥' => '鸟',
        '風' => '风',
        '雲' => '云',
        '飛' => '飞',
        '鳳' => '凤',
        '無' => '无',
        '見' => '见',
        '長' => '长',
        '東' => '东',
        '廣' => '广',
        '漢' => '汉',
        '華' => '华',
        '臺' => '台',
        '灣' => '湾',
        '麗' => '丽',
        '寶' => '宝',
        '實' => '实',
        '師' => '师',
        '當' => '当',
        '錄' => '录',
        '鐵' => '铁',
        '銀' => '银',
        '鏡' => '镜',
        '離' => '离',
        '雙' => '双',
        '雜' => '杂',
        '難' => '难',
        '響' => '响',
        '頭' => '头',
        '題' => '题',
        '類' => '类',
        '體' => '体',
        '齊' => '齐',
        '殺' => '杀',
        '紅' => '红',
        '藍' => '蓝',
        '黃' => '黄',
        '綠' => '绿',
        '這' => '这',
        '個' => '个',
        '們' => '们',
        _ => c,
    }
}
