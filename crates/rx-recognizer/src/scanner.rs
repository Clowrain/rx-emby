use crate::{model::ParsedStrmRecord, path::extract_clean_alist_path};
use std::collections::HashMap;

#[derive(Default)]
pub struct SubtitleIndex {
    folders: HashMap<String, Vec<String>>,
}

impl SubtitleIndex {
    pub fn add_line(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return;
        }
        let raw = line
            .split_once('#')
            .map(|(_, url)| url.trim())
            .unwrap_or(line);
        let Some(path) = extract_clean_alist_path(raw) else {
            return;
        };
        let Some((folder, file)) = path.rsplit_once('/') else {
            return;
        };
        let Some((_, extension)) = file.rsplit_once('.') else {
            return;
        };
        if matches!(
            extension.to_ascii_lowercase().as_str(),
            "srt" | "ass" | "ssa" | "vtt"
        ) {
            self.folders
                .entry(folder.to_string())
                .or_default()
                .push(path);
        }
    }

    pub fn attach(&mut self, records: &mut [ParsedStrmRecord]) {
        for paths in self.folders.values_mut() {
            paths.sort();
            paths.dedup();
        }
        for record in records {
            let Some((folder, file)) = record.alist_path.rsplit_once('/') else {
                continue;
            };
            let stem = file.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(file);
            let prefix = format!("{folder}/{stem}.");
            record.subtitles = self
                .folders
                .get(folder)
                .into_iter()
                .flat_map(|paths| {
                    let start = paths.partition_point(|path| path.as_str() < prefix.as_str());
                    paths[start..]
                        .iter()
                        .take_while(|path| path.starts_with(&prefix))
                })
                .cloned()
                .collect();
        }
    }
}
