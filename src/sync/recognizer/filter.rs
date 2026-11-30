use regex::{Regex, RegexSet};

pub(super) struct Filters {
    includes: Vec<String>,
    excludes: Vec<String>,
    filenames: RegexSet,
}

impl Filters {
    pub(super) fn new(include: &str, exclude: &str, filenames: &str) -> Self {
        fn prefixes(value: &str) -> Vec<String> {
            value
                .split([',', '\n'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .filter_map(|s| super::super::parser::extract_clean_alist_path(s))
                .collect()
        }
        let patterns = filenames
            .split([',', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                if s.chars().all(char::is_alphanumeric) {
                    format!(
                        r"(?i)(?:^|[^\p{{L}}\p{{N}}]){}(?:$|[^\p{{L}}\p{{N}}])",
                        regex::escape(s)
                    )
                } else {
                    format!("(?i){s}")
                }
            })
            .filter(|s| Regex::new(s).is_ok());
        Self {
            includes: prefixes(include),
            excludes: prefixes(exclude),
            filenames: RegexSet::new(patterns).unwrap_or_else(|_| RegexSet::empty()),
        }
    }

    pub(super) fn rejects(&self, path: &str, name: &str) -> Option<&'static str> {
        let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
        let matches = |prefix: &String| {
            parent == prefix.as_str()
                || parent
                    .strip_prefix(prefix.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        if self.excludes.iter().any(matches) {
            Some("path_exclude_prefixes")
        } else if !self.includes.is_empty() && !self.includes.iter().any(matches) {
            Some("path_include_prefixes")
        } else if self.filenames.is_match(name) {
            Some("filename_exclude_patterns")
        } else {
            None
        }
    }
}
