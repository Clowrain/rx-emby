use std::borrow::Cow;
use encoding_rs::{Encoding, GBK, SHIFT_JIS, WINDOWS_1251, WINDOWS_1252};
use once_cell::sync::Lazy;
use std::collections::HashMap;

const PTCP154_HIGH: [char; 128] = [
    '\u{0496}', '\u{0492}', '\u{04EE}', '\u{0493}', '\u{201E}', '\u{2026}', '\u{04B6}', '\u{04AE}',
    '\u{04B2}', '\u{04AF}', '\u{04A0}', '\u{04E2}', '\u{04A2}', '\u{049A}', '\u{04BA}', '\u{04B8}',
    '\u{0497}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{04B3}', '\u{04B7}', '\u{04A1}', '\u{04E3}', '\u{04A3}', '\u{049B}', '\u{04BB}', '\u{04B9}',
    '\u{00A0}', '\u{040E}', '\u{045E}', '\u{0408}', '\u{04E8}', '\u{0498}', '\u{04B0}', '\u{00A7}',
    '\u{0401}', '\u{00A9}', '\u{04D8}', '\u{00AB}', '\u{00AC}', '\u{04EF}', '\u{00AE}', '\u{049C}',
    '\u{00B0}', '\u{04B1}', '\u{0406}', '\u{0456}', '\u{0499}', '\u{04E9}', '\u{00B6}', '\u{00B7}',
    '\u{0451}', '\u{2116}', '\u{04D9}', '\u{00BB}', '\u{0458}', '\u{04AA}', '\u{04AB}', '\u{049D}',
    '\u{0410}', '\u{0411}', '\u{0412}', '\u{0413}', '\u{0414}', '\u{0415}', '\u{0416}', '\u{0417}',
    '\u{0418}', '\u{0419}', '\u{041A}', '\u{041B}', '\u{041C}', '\u{041D}', '\u{041E}', '\u{041F}',
    '\u{0420}', '\u{0421}', '\u{0422}', '\u{0423}', '\u{0424}', '\u{0425}', '\u{0426}', '\u{0427}',
    '\u{0428}', '\u{0429}', '\u{042A}', '\u{042B}', '\u{042C}', '\u{042D}', '\u{042E}', '\u{042F}',
    '\u{0430}', '\u{0431}', '\u{0432}', '\u{0433}', '\u{0434}', '\u{0435}', '\u{0436}', '\u{0437}',
    '\u{0438}', '\u{0439}', '\u{043A}', '\u{043B}', '\u{043C}', '\u{043D}', '\u{043E}', '\u{043F}',
    '\u{0440}', '\u{0441}', '\u{0442}', '\u{0443}', '\u{0444}', '\u{0445}', '\u{0446}', '\u{0447}',
    '\u{0448}', '\u{0449}', '\u{044A}', '\u{044B}', '\u{044C}', '\u{044D}', '\u{044E}', '\u{044F}',
];

const CP855_HIGH: [char; 128] = [
    '\u{0452}', '\u{0402}', '\u{0453}', '\u{0403}', '\u{0451}', '\u{0401}', '\u{0454}', '\u{0404}',
    '\u{0455}', '\u{0405}', '\u{0456}', '\u{0406}', '\u{0457}', '\u{0407}', '\u{0458}', '\u{0408}',
    '\u{0459}', '\u{0409}', '\u{045A}', '\u{040A}', '\u{045B}', '\u{040B}', '\u{045C}', '\u{040C}',
    '\u{045E}', '\u{040E}', '\u{045F}', '\u{040F}', '\u{044E}', '\u{042E}', '\u{044A}', '\u{042A}',
    '\u{0430}', '\u{0410}', '\u{0431}', '\u{0411}', '\u{0446}', '\u{0426}', '\u{0434}', '\u{0414}',
    '\u{0435}', '\u{0415}', '\u{0444}', '\u{0424}', '\u{0433}', '\u{0413}', '\u{00AB}', '\u{00BB}',
    '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{0445}', '\u{0425}', '\u{0438}',
    '\u{0418}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255D}', '\u{0439}', '\u{0419}', '\u{2510}',
    '\u{2514}', '\u{2534}', '\u{252C}', '\u{251C}', '\u{2500}', '\u{253C}', '\u{043A}', '\u{041A}',
    '\u{255A}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256C}', '\u{00A4}',
    '\u{043B}', '\u{041B}', '\u{043C}', '\u{041C}', '\u{043D}', '\u{041D}', '\u{043E}', '\u{041E}',
    '\u{043F}', '\u{2518}', '\u{250C}', '\u{2588}', '\u{2584}', '\u{041F}', '\u{044F}', '\u{2580}',
    '\u{042F}', '\u{0440}', '\u{0420}', '\u{0441}', '\u{0421}', '\u{0442}', '\u{0422}', '\u{0443}',
    '\u{0423}', '\u{0436}', '\u{0416}', '\u{0432}', '\u{0412}', '\u{044C}', '\u{042C}', '\u{2116}',
    '\u{00AD}', '\u{044B}', '\u{042B}', '\u{0437}', '\u{0417}', '\u{0448}', '\u{0428}', '\u{044D}',
    '\u{042D}', '\u{0449}', '\u{0429}', '\u{0447}', '\u{0427}', '\u{00A7}', '\u{25A0}', '\u{00A0}',
];

const CP437_HIGH: [char; 128] = [
    '\u{00C7}', '\u{00FC}', '\u{00E9}', '\u{00E2}', '\u{00E4}', '\u{00E0}', '\u{00E5}', '\u{00E7}',
    '\u{00EA}', '\u{00EB}', '\u{00E8}', '\u{00EF}', '\u{00EE}', '\u{00EC}', '\u{00C4}', '\u{00C5}',
    '\u{00C9}', '\u{00E6}', '\u{00C6}', '\u{00F4}', '\u{00F6}', '\u{00F2}', '\u{00FB}', '\u{00F9}',
    '\u{00FF}', '\u{00D6}', '\u{00DC}', '\u{00A2}', '\u{00A3}', '\u{00A5}', '\u{20A7}', '\u{0192}',
    '\u{00E1}', '\u{00ED}', '\u{00F3}', '\u{00FA}', '\u{00F1}', '\u{00D1}', '\u{00AA}', '\u{00BA}',
    '\u{00BF}', '\u{2310}', '\u{00AC}', '\u{00BD}', '\u{00BC}', '\u{00A1}', '\u{00AB}', '\u{00BB}',
    '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}',
    '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255D}', '\u{255C}', '\u{255B}', '\u{2510}',
    '\u{2514}', '\u{2534}', '\u{252C}', '\u{251C}', '\u{2500}', '\u{253C}', '\u{255E}', '\u{255F}',
    '\u{255A}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256C}', '\u{2567}',
    '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256B}',
    '\u{256A}', '\u{2518}', '\u{250C}', '\u{2588}', '\u{2584}', '\u{258C}', '\u{2590}', '\u{2580}',
    '\u{03B1}', '\u{00DF}', '\u{0393}', '\u{03C0}', '\u{03A3}', '\u{03C3}', '\u{00B5}', '\u{03C4}',
    '\u{03A6}', '\u{0398}', '\u{03A9}', '\u{03B4}', '\u{221E}', '\u{03C6}', '\u{03B5}', '\u{2229}',
    '\u{2261}', '\u{00B1}', '\u{2265}', '\u{2264}', '\u{2320}', '\u{2321}', '\u{00F7}', '\u{2248}',
    '\u{00B0}', '\u{2219}', '\u{00B7}', '\u{221A}', '\u{207F}', '\u{00B2}', '\u{25A0}', '\u{00A0}',
];

static CP855_REV: Lazy<HashMap<char, u8>> = Lazy::new(|| {
    CP855_HIGH
        .iter()
        .enumerate()
        .map(|(i, &c)| (c, (0x80 + i) as u8))
        .collect()
});

static CP437_REV: Lazy<HashMap<char, u8>> = Lazy::new(|| {
    CP437_HIGH
        .iter()
        .enumerate()
        .map(|(i, &c)| (c, (0x80 + i) as u8))
        .collect()
});

static PTCP154_REV: Lazy<HashMap<char, u8>> = Lazy::new(|| {
    PTCP154_HIGH
        .iter()
        .enumerate()
        .map(|(i, &c)| (c, (0x80 + i) as u8))
        .collect()
});

/// 针对上游网盘路径中常见的 Shift-JIS / CP855 / CP437 / Windows-1252 / GBK 错解码乱码
/// （如 `郤ｪ蠖慕援` -> `纪录片`、`ућхУДєтЅД` -> `电视剧`、`ТИ»тЈ░` -> `港台`、`蜉ｨ貍ｫ` -> `动漫`）
/// 执行高置信度只读还原。
///
/// 同步解析也会用此函数逐段还原上游乱码路径；仅在候选通过严格校验时还原，否则保留原段。
pub fn repair_if_mojibake(input: &str) -> String {
    repair_segment(input).into_owned()
}

pub(crate) fn repair_segment(input: &str) -> Cow<'_, str> {
    if input.is_ascii() || input.is_empty() {
        return Cow::Borrowed(input);
    }

    if let Some(repaired) = try_repair_segment(input) {
        return Cow::Owned(repaired);
    }

    let mut out = String::with_capacity(input.len());
    let mut non_ascii_start: Option<usize> = None;
    let mut changed = false;

    for (idx, ch) in input.char_indices() {
        if ch.is_ascii() {
            if let Some(start) = non_ascii_start.take() {
                let chunk = &input[start..idx];
                if let Some(repaired) = try_repair_segment(chunk) {
                    out.push_str(&repaired);
                    changed = true;
                } else {
                    out.push_str(chunk);
                }
            }
            out.push(ch);
        } else if non_ascii_start.is_none() {
            non_ascii_start = Some(idx);
        }
    }

    if let Some(start) = non_ascii_start {
        let chunk = &input[start..];
        if let Some(repaired) = try_repair_segment(chunk) {
            out.push_str(&repaired);
            changed = true;
        } else {
            out.push_str(chunk);
        }
    }

    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(input)
    }
}

fn try_repair_segment(segment: &str) -> Option<String> {
    if segment.is_ascii() || segment.chars().filter(|c| !c.is_ascii()).count() < 2 {
        return None;
    }
    try_decode_shift_jis_ext(segment)
        .or_else(|| try_decode_via_encoding(segment, WINDOWS_1251))
        .or_else(|| try_decode_via_table(segment, &PTCP154_REV))
        .or_else(|| try_decode_via_table(segment, &CP855_REV))
        .or_else(|| try_decode_via_table(segment, &CP437_REV))
        .or_else(|| try_decode_via_encoding(segment, WINDOWS_1252))
        .or_else(|| try_decode_via_encoding(segment, GBK))
}

/// Shift_JIS + JIS X 0213 (Shift_JIS-2004) 圆圈片假名扩展区（如 `逕ｵ隗㋜鴬` -> `电视剧`）
fn try_decode_shift_jis_ext(segment: &str) -> Option<String> {
    if let Some(repaired) = try_decode_via_encoding(segment, SHIFT_JIS) {
        return Some(repaired);
    }
    if !segment
        .chars()
        .any(|c| matches!(c as u32, 0x32D0..=0x32FE))
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(segment.len() * 2);
    let mut buf = [0u8; 4];
    for ch in segment.chars() {
        if let 0x32D0..=0x32F2 = ch as u32 {
            // JIS X 0213: ㋐(U+32D0)..㋲(U+32F2) -> 0x86D9..0x86FB（跳过 0x7F 无涉及）
            let offset = (ch as u32 - 0x32D0) as u8;
            bytes.push(0x86);
            bytes.push(0xD9 + offset);
        } else {
            let s = ch.encode_utf8(&mut buf);
            let (enc, _, had_err) = SHIFT_JIS.encode(s);
            if had_err {
                return None;
            }
            bytes.extend_from_slice(enc.as_ref());
        }
    }
    validate_utf8_candidate(segment, &bytes, false)
}

fn try_decode_via_encoding(segment: &str, enc: &'static Encoding) -> Option<String> {
    let (encoded, _, had_errors) = enc.encode(segment);
    if had_errors {
        return None;
    }
    validate_utf8_candidate(segment, encoded.as_ref(), enc == GBK)
}

fn try_decode_via_table(segment: &str, rev: &HashMap<char, u8>) -> Option<String> {
    let mut bytes = Vec::with_capacity(segment.len());
    for ch in segment.chars() {
        if ch.is_ascii() {
            bytes.push(ch as u8);
        } else if let Some(&b) = rev.get(&ch) {
            bytes.push(b);
        } else {
            return None;
        }
    }
    validate_utf8_candidate(segment, &bytes, false)
}

fn validate_utf8_candidate(segment: &str, bytes: &[u8], strict_gbk: bool) -> Option<String> {
    let candidate = std::str::from_utf8(bytes).ok()?;
    if candidate == segment
        || candidate.contains('\u{FFFD}')
        || candidate.chars().any(|c| c.is_control())
    {
        return None;
    }

    let orig_non_ascii = segment.chars().filter(|c| !c.is_ascii()).count();
    let cand_non_ascii = candidate.chars().filter(|c| !c.is_ascii()).count();
    let cand_cjk = candidate.chars().filter(|c| is_cjk(*c)).count();
    let cand_valid_cjk_or_punct = candidate
        .chars()
        .filter(|c| !c.is_ascii())
        .filter(|c| is_cjk(*c) || is_cjk_punct(*c))
        .count();

    // 允许还原出汉字，或由典型乱码特征（如 CP1251 `пїЎ` -> 全角 `￡`）还原出的全角标点符号
    if (cand_cjk == 0 && (cand_valid_cjk_or_punct == 0 || !has_mojibake_signal(segment)))
        || cand_non_ascii >= orig_non_ascii
    {
        return None;
    }

    if cand_valid_cjk_or_punct * 10 < cand_non_ascii * 8 {
        return None;
    }

    if strict_gbk && !has_mojibake_signal(segment) && orig_non_ascii < 3 {
        return None;
    }

    Some(candidate.to_owned())
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

fn is_cjk_punct(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F | 0xFF00..=0xFFEF | 0x2010..=0x2027 | 0x00B7
    )
}

fn has_mojibake_signal(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c as u32,
            0xFF61..=0xFF9F // 半角片假名
                | 0x00A0..=0x024F // 拉丁扩展符号
                | 0x0400..=0x04FF // 西里尔字母
                | 0x2500..=0x259F // 制表符/块元素
                | 0x30A0..=0x30FF // 片假名
        )
    })
}
