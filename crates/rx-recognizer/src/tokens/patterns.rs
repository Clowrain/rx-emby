use once_cell::sync::Lazy;
use regex::Regex;

macro_rules! pattern {
    ($name:ident, $expr:literal) => {
        pub(super) static $name: Lazy<Regex> =
            Lazy::new(|| Regex::new($expr).expect("固定识别表达式"));
    };
}

pattern!(
    TECH,
    r"(?i)(^|[^a-z])(?:(?:uhd|fhd|hd|bd)\d{3,4}[pi]|[xh][ .]?26[45]|hevc|avc|av1|vp9|hdr10plus|hdr10\+?|hdr|sdr|dovi|dv|dolby[ ._-]?vision|(?:ddpa?|ddp?|aac|eac3|ac3|lpcm|dts(?:[ ._-]?hd)?|flac|truehd|atmos)(?:[ ._-]?\d\.\d)?|web[ ._-]?(?:dl|rip)|blu[ ._-]?ray|bdremux|bdrip|dvdrip|remux|linetv|stan|mytvsuper(?:源码)?)($|[^a-z0-9])|(?i)(^|[^a-z0-9])(?:\d{3,4}\s*[xX×]\s*\d{3,4}|\d{3,4}[pi]|[248]k|\d{1,2}[ .]?bit|\d{2,3}fps)($|[^a-z0-9])|(?i:\[[\da-f]{8}\])"
);
pattern!(
    PROMO_TAIL,
    r"(?i)@by@.*|(?:線上看|在线看|高清帝国|52hdking).*"
);
pattern!(PIPE_INDEX_PREFIX, r"^[A-Z]\s*[｜|]\s*");
pattern!(PIPE_TAIL, r"\s*[｜|]\s*.+");
pattern!(
    BRACKET_NOISE,
    r"(?i)[\[【][^\]】]*(?:原盘|修复|diy|国语|粤语|韩语|日语|双语|字幕组?|中字|简繁|繁简|简日|中日|繁中|简中|内嵌|外挂|超清|高清|音轨|菜单|花絮|官译|国配|dts|truehd|atmos|lpcm|ac3|aac|hevc|avc|uhd|bluray|bdremux|bdrip|dvdrip|webrip|remux|1080p|2160p|720p|480p|60fps|4k|mp4|mkv|gb|jp|chs|cht|big5|\d+(?:\.\d+)?\s*[mgt]b|共\d+[集期话周季]|全\d+[集期话季]|\d+[集期话季]全|chdbits|hdsky|frds|tgnb|ttg|cmct|ourbits|hdhome|audies|ubits|pter|wiki|hdchina|beitai|mteam)[^\]】]*[\]】]"
);
pattern!(
    PAREN_NOISE,
    r"(?i)[(（][^()（）]*(?:原盘|蓝光|字幕|中字|国语|粤语|双语|国配|音轨|完结?|全\d+[集期话季]|\d+完结|\d+(?:\.\d+)?\s*[mgt]b)[^()（）]*[)）]"
);
pattern!(LEADING_INDEX_BRACKET, r"^【\s*\d{1,3}\s*】\s*(.+)$");
pattern!(
    BRACKET_EP_RANGE,
    r"[\[【]\s*\d{1,4}\s*[-~～–]\s*\d{1,4}\s*[\]】]"
);
pattern!(EMPTY_BRACKETS, r"\[\s*\]|【\s*】|\(\s*\)|（\s*）");
pattern!(LEADING_SUBGROUP, r"^\[([A-Za-z0-9._\-& ]{2,24})\]\s*(.+)$");
pattern!(CJK_BRACKET_EN, r"^(.+?\p{Han}.*?)\s*\[([A-Za-z][^\]]+)\]$");
pattern!(
    DISC_EXTRA_DESC,
    r"(?:全|部分|精彩|附赠)?花絮(?:中字|字幕|简繁|双语|繁简|国语|粤语|删减片段)?"
);
pattern!(
    RELEASE_GROUP_TAIL,
    r"(?i)(?:\s+(?:nf|atvp|amzn|dsnp|max|hmax|hulu|pmtp|kktv|bglobal))?\s*-[a-z0-9@._\[\]]+$"
);
pattern!(
    LANG_VERSION_TAIL,
    r"(?:[\s._\-\(\[（【]+(?:国粤双语|国粤|国语版?|粤语版?|台配|韩语中字|日语中字|英语中字|繁中字幕|简中字幕|繁体字幕|简体字幕|中字|简繁中字|中日双语|中英双语|双语|原声|无字幕|未删减版?|导演剪辑版?|加长版?|修复版?|珍藏版|典藏版|收藏版|电视剧|已?完结|台版|港版|日版|高清版?|蓝光版?)[\)\]）】]*)+$"
);
pattern!(
    DATE,
    r"(?-u:\b)((?:19|20)\d{2})(?:[-./]?(0[1-9]|1[0-2])[-./]?(0[1-9]|[12]\d|3[01])|[-./|](0?[1-9]|1[0-2])[-./|](0?[1-9]|[12]\d|3[01]))(?-u:\b)"
);
pattern!(
    BUNDLE_PLUS_EXTRA,
    r"(?i)(?:(?:\+|＋|&)\s*(?:ova|oad|sp(?:x\d+)?|specials?|特别篇|特别版|番外篇?|剧场版|大电影|漫画|特典|最终章|回忆篇|总集篇|前传|外传))+"
);
pattern!(
    SERIES_HINT,
    r"[\[【]\s*(?:(?:香港|台湾|国产|大陆)?(?:连续剧|系列剧)\s*)?\d{1,4}\s*全集\s*[\]】]|(?:全|共|更新至|至第?)\s*\d{1,4}\s*[集话期]|\d{1,4}\s*(?:[集话期]全|全集)|(?:^|[\s._\-\(\[（【])\d{1,4}\s*[-~～–]\s*\d{1,4}\s*[集季全](?:$|[\s._\-\)\]）】])|(?:^|[\s._\-\(\[（【])[一二两三四五六七八九十]+季全(?:$|[\s._\-\)\]）】])|(?:^|[\s._\-\(\[（【])\d{2,4}\s*[集话期](?:$|[\s._\-\)\]）】])|(?i)(?-u:\b)s\d{1,2}\s*[-~～–]\s*s?\d{1,2}(?-u:\b)"
);
pattern!(HAN_TRAILING_EP, r"\p{Han}(\d{1,3})(?:$|[\s._\-－—《【（(])");
pattern!(
    PAIR,
    r"(?i)(?:(?-u:\b)|(\p{Han}))S(\d{1,2}|(?:19|20)\d{2})E(\d{1,4})(?:[ ._-]*E\d{1,4}|v\d+|[a-e](?:[,&+\-]?[a-e]){0,2})*(?:$|([^\dA-Za-z]))|(?i)(?-u:\b)SE(\d{1,2})[._-](\d{1,3})(?:$|([^\dA-Za-z]))|(?i)(?-u:\b)S(0\d|[12]\d)(0[1-9]|[1-9]\d)(?:$|([^\dA-Za-z]))|(?i)(?:^|([^\dA-Za-z]))(\d{1,2})x(\d{1,3})(?:$|([^\dA-Za-z]))"
);
pattern!(
    EP,
    r"(?i)(?-u:\b)EP?(\d{1,4})(?:[ ._-]*E\d{1,4}|v\d+|[a-e](?:[,&+\-]?[a-e]){0,2})?(?:$|([^\dA-Za-z]))|\[(\d{1,4})(?:v\d+)?\]|(?:^|([\s.]))-\s*(\d{1,3})(?:v\d+)?(?:$|([^\dA-Za-z]))|第\s*(\d{1,4}|[零〇一二两三四五六七八九十百]+)\s*[集话期回]|(?i)(?:^|([^\dA-Za-z]))Ch(\d{1,4})(?:$|([^\dA-Za-z]))"
);
pattern!(EPISODE, r"(?i)\bEpisode[ ._-]*(0*\d{1,4})\b");
pattern!(PADDED_EP, r"(0[0-9]{1,3})[ ._-]*[集话期]");
pattern!(NUMBERED_EP, r"第\s*(\d{1,4})\s*[集话期回]");
pattern!(DISC_PART_EP, r"(?i)\b(?:part|pt|cd|disc)[ ._-]*(\d{1,3})\b");
pattern!(PART, r"(?:(上|中|下)[集部篇]|[（(\[](上|中|下)[）)\]])");
pattern!(
    SEASON,
    r"(?i)(?:(?-u:\b)|(\p{Han}))(?:season[ ._-]*|s)(\d{1,2})(?:$|([^\dA-Za-z]))|第\s*(\d{1,2}|[零〇一二两三四五六七八九十百]+)\s*季|(?i)(?-u:\b)season[ ._-]*((?:19|20)\d{2})(?:$|([^\dA-Za-z]))"
);
pattern!(YEAR, r"((?:19|20)\d{2})");
pattern!(TMDB, r"(?i)\{tmdb-(\d+)\}|\[tmdbid[=:\-](\d+)\]");
pattern!(IMDB, r"(?i)\btt\d{7,9}\b");
pattern!(
    SPECIAL,
    r"直拍|纯享|加更|花絮|幕后|未播|先导|彩蛋|番外|特别篇|(?i:(?:(?-u:\b)|(?:19|20)\d{2})(?:sp|ova|oad)(?:[ ._-]*\d{1,3})?(?:$|[^A-Za-z0-9])|\bspecials?\b)"
);
pattern!(
    SPECIAL_NUM,
    r"(?i)(?:(?-u:\b)|(?:19|20)\d{2})(?:sp|ova|oad)[ ._-]*(\d{1,3})(?:$|[^A-Za-z0-9])"
);
pattern!(
    YEAR_ATTACHED_SPECIAL,
    r"(?i)(?:19|20)\d{2}(?:sp|ova|oad)(?:\d{1,3})?(?:$|[^A-Za-z0-9])"
);
pattern!(
    OP_ED_SPECIAL,
    r"(?i)(?:^|[\s._\-\[\(【（]|\p{Han})(?:nc)?(?:op|ed)\d{0,2}(?:$|[\s._\-\]\)】）])"
);
pattern!(
    LEADING_MMDD,
    r"^(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])(?:$|[^\d])"
);
pattern!(
    TITLES,
    r"^(.+?\p{Han}.*?)\s+([A-Za-z][A-Za-z0-9 .’'&:：\-]+)$"
);
pattern!(
    REVERSE_TITLES,
    r"^([A-Za-z][A-Za-z0-9 .’'&:\-]+?)\s+(\p{Han}.*)$"
);
pattern!(
    LEADING_NUMBER,
    r"^(\d{1,3})(?:v\d+)?(?:\s+|[._\-．]+)([^\d].*)$"
);
pattern!(BARE, r"^\d{1,3}$");
pattern!(RANGE, r"^\d+\s*[-~～–]\s*\d+$");
pattern!(
    EPISODE_BUNDLE,
    r"(?i)(?:^|[^a-z0-9])(?:parts?|episodes?|eps?|pt|s\d{1,2}e)[ ._-]*\d{1,4}[ ._]*(?:to|[-~～–至])[ ._]*(?:e|ep)?\d{1,4}(?:$|[^a-z0-9])|(?:^|[^0-9])第?\d{1,3}\s*[-~～–至]\s*\d{1,3}\s*(?:合集|全集|[集话期])|[\[【]\s*\d{1,3}\s*[-~～–]\s*\d{1,3}\s*[\]】]"
);
pattern!(
    RELEASE_RESIDUE,
    r"(?i)(?:^|[^a-z0-9])(?:xvid|divx|[xh][ ._-]?26[45]|dvdrip|bdrip|webrip|hr[ ._-]?hdtv|hdtvrip|hevc|chdbits|hdsky|cmct|frds|chs|cht|dubbed|multi[ ._-]?audio)(?:$|[^a-z0-9])|[-_.](?:english|chinese|japanese|mandarin|cantonese)(?:$|[-_.])|(?:国粤双语|国英双语|中英双语|简繁中字|英语中字|双语中字|双语字幕|蓝光原盘|国语配音|字幕组)"
);
pattern!(
    BARE_QUALITY_TAG,
    r"(?i)(^|[\s._-])(?:uhd|fhd|hd|hq|bd|dvd|web|2160|1080|720|高码率?|高帧率?|\d{2,3}帧|杜比视界?|臻彩|菁彩)($|[\s._-])"
);
pattern!(
    LEADING_SEASON_PREFIX,
    r"(?i)^(?:第\s*(?:\d{1,2}|[零〇一二两三四五六七八九十百]+)\s*季|season\s*\d{1,2}|se?0*\d{1,2})(?:$|[\s._\-－:：(\[（【])"
);
pattern!(
    SE_SUBDIR,
    r"(?i)^se0*(\d{1,2})(?:$|[\s._\-－:：(\[（【])"
);

pub fn episode_bundle(name: &str) -> bool {
    EPISODE_BUNDLE.is_match(name)
}

pub fn release_residue(title: &str) -> bool {
    RELEASE_RESIDUE.is_match(title)
}

pub fn range(s: &str) -> bool {
    RANGE.is_match(s.trim())
}

pub fn has_leading_season_prefix(s: &str) -> bool {
    LEADING_SEASON_PREFIX.is_match(s.trim())
}

pub fn extract_se_season_subdir(s: &str) -> Option<i32> {
    SE_SUBDIR
        .captures(s.trim())
        .and_then(|c| super::number(&c[1]))
        .filter(|&n| (0..=50).contains(&n))
}

pub fn has_special_episode_code(s: &str) -> bool {
    SPECIAL_NUM.is_match(s)
        || YEAR_ATTACHED_SPECIAL.is_match(s)
        || OP_ED_SPECIAL.is_match(s)
        || s.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| {
            matches!(
                w.to_ascii_lowercase().as_str(),
                "sp" | "ova" | "oad" | "specials"
            )
        })
}
