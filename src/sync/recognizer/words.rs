use regex::Regex;

pub(super) struct Word {
    source: String,
    pattern: Regex,
    replacement: String,
    offset: i32,
}

pub(super) fn compile(text: &str) -> Vec<Word> {
    text.lines()
        .filter_map(|line| {
            let source = line.split('#').next()?.trim();
            if source.is_empty() {
                return None;
            }
            let (rule, offset) = match source.split_once("<>") {
                Some((rule, offset)) => (rule, offset.trim().strip_prefix("EP")?.parse().ok()?),
                None => (source, 0),
            };
            let (pattern, replacement) = rule.split_once("=>").unwrap_or((rule, ""));
            let pattern = pattern.trim();
            if pattern.is_empty() {
                return None;
            }
            let is_season = pattern
                .bytes()
                .next()
                .is_some_and(|b| matches!(b, b'S' | b's'))
                && pattern[1..].bytes().all(|b| b.is_ascii_digit())
                && (2..=5).contains(&pattern.len());
            let (regex, replacement) = if is_season {
                // The capture preserves the E and first episode digit after a season token.
                (
                    format!(r"(?i)(?-u:\b){}(E[0-9]|(?-u:\b))", regex::escape(pattern)),
                    format!("{}${{1}}", replacement.trim()),
                )
            } else {
                (format!("(?i){pattern}"), replacement.trim().to_owned())
            };
            Some(Word {
                source: source.to_owned(),
                pattern: Regex::new(&regex).ok()?,
                replacement,
                offset,
            })
        })
        .collect()
}

pub(super) fn apply(words: &[Word], text: &str, hits: &mut Vec<String>) -> (String, i32) {
    let mut value = text.to_owned();
    let mut offset = 0i32;
    for word in words {
        if word.pattern.is_match(&value) {
            value = word
                .pattern
                .replace_all(&value, word.replacement.as_str())
                .into_owned();
            offset = offset.saturating_add(word.offset);
            if !hits.contains(&word.source) {
                hits.push(word.source.clone());
            }
        }
    }
    (value, offset)
}
