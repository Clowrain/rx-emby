use async_trait::async_trait;
use rx_admin_api::ports::recognizer::{
    AdminRecognizerPort, DirectoryQuery, DryRun, ExcludePrefix, Sandbox,
};
mod directories;

use super::{bad_request, decode_rows, internal, AdminAdapter, AdminResult};
use rx_recognizer::{
    recognizer::compute_parse_confidence, test_recognize_lines, ParsedStrmRecord, RecognizerOptions,
};
use serde_json::{json, Value};
use sqlx::{types::Json as DbJson, Row};

#[async_trait]
impl AdminRecognizerPort for AdminAdapter {
    async fn sandbox(&self, body: Sandbox) -> AdminResult<Value> {
        if body.lines.len() > 5000 {
            return Err(bad_request("单次最多测试 5000 行"));
        }
        let settings = options(self, body.overrides).await?;
        let results =
            tokio::task::spawn_blocking(move || test_recognize_lines(&body.lines, &settings))
                .await
                .map_err(internal)?;
        let matches = local_matches(self, results.iter().map(|row| row.record.as_ref())).await?;
        let items: Vec<_> = results
            .into_iter()
            .zip(matches)
            .map(|(row, matched)| {
                let confidence = row.record.as_ref().map(confidence);
                let action = row
                    .record
                    .as_ref()
                    .map(|record| next_action(record, &matched));
                let mut payload = json!(row);
                if let Some(record) = row.record {
                    payload["record"]["is_non_film"] = json!(record.is_non_film);
                    payload["record"]["needs_dir_classify"] = json!(record.needs_dir_classify);
                    payload["record"]["episodes_unresolved"] = json!(record.episodes_unresolved);
                }
                payload["action"] = json!(action);
                payload["local_match"] = matched;
                payload["parse_confidence"] = json!(confidence);
                payload
            })
            .collect();
        Ok(json!({"status": "ok", "items": items}))
    }

    async fn dry_run(&self, body: DryRun) -> AdminResult<Value> {
        let settings = options(self, body.overrides).await?;
        let mut report = Report::default();
        let mut cursor = 0_i64;
        loop {
            let rows = sqlx::query(
                "SELECT s.id, s.path, s.season_number, s.episode_number, f.clean_title, f.work_id
             FROM sync_files s JOIN sync_folders f ON f.id = s.folder_id
             WHERE s.id > ? AND s.source_provider = 'xiaoya_strm' ORDER BY s.id LIMIT 500",
            )
            .bind(cursor)
            .fetch_all(self.repos.db.read_pool())
            .await
            .map_err(internal)?;
            let Some(last) = rows.last() else {
                break;
            };
            cursor = last.try_get("id").map_err(internal)?;
            let lines = rows
                .iter()
                .map(|row| row.try_get("path"))
                .collect::<Result<Vec<String>, _>>()
                .map_err(internal)?;
            let settings = settings.clone();
            let results =
                tokio::task::spawn_blocking(move || test_recognize_lines(&lines, &settings))
                    .await
                    .map_err(internal)?;
            let matches =
                local_matches(self, results.iter().map(|row| row.record.as_ref())).await?;
            for ((row, sample), matched) in rows.iter().zip(results).zip(matches) {
                report.total_lines += 1;
                if let Some(record) = sample.record {
                    assess_change(&mut report, row, record, matched["work_id"].as_i64())?;
                } else {
                    report.excluded += 1;
                }
            }
        }
        Ok(json!({"status": "ok", "report": report}))
    }

    async fn list_directories(&self, query: DirectoryQuery) -> AdminResult<Value> {
        directories::list(self, query).await
    }

    async fn exclude_prefix(&self, body: ExcludePrefix) -> AdminResult<Value> {
        directories::exclude(self, body).await
    }
}

async fn options(
    state: &AdminAdapter,
    overrides: Option<serde_json::Map<String, Value>>,
) -> AdminResult<RecognizerOptions> {
    let settings = RecognizerOptions::from(&state.config.sync);
    let mut options = serde_json::to_value(settings).map_err(internal)?;
    let stored: Vec<(String, String)> = sqlx::query_as(
        "SELECT substr(config_key, 6), config_value FROM system_configs WHERE config_key IN (
            'sync.path_include_prefixes', 'sync.path_exclude_prefixes', 'sync.filename_exclude_patterns',
            'sync.ignore_left_path', 'sync.custom_recognition_words', 'sync.special_mode')",
    ).fetch_all(state.repos.db.read_pool()).await.map_err(internal)?;
    for (key, value) in stored {
        options[&key] = if key == "ignore_left_path" {
            Value::Bool(value.parse().map_err(internal)?)
        } else {
            Value::String(value)
        };
    }
    if let Some(overrides) = overrides {
        for (key, value) in overrides {
            if !value.is_null() && options.get(&key).is_some() {
                options[&key] = value;
            }
        }
    }
    serde_json::from_value(options).map_err(|error| bad_request(error.to_string()))
}

fn confidence(record: &ParsedStrmRecord) -> i16 {
    if record.needs_dir_classify || record.is_non_film {
        1
    } else if record.tmdb_id.is_some() || record.imdb_id.is_some() {
        3
    } else {
        compute_parse_confidence(&record.clean_title, record.year, record.en_title.as_deref())
    }
}

fn next_action(record: &ParsedStrmRecord, matched: &Value) -> &'static str {
    if !matched.is_null() {
        "reuse"
    } else if record.is_non_film {
        "browse"
    } else if record.needs_dir_classify {
        "classify"
    } else {
        match confidence(record) {
            3 => "verify",
            2 => "exact",
            _ => "archive",
        }
    }
}

async fn local_matches<'a>(
    state: &AdminAdapter,
    records: impl Iterator<Item = Option<&'a ParsedStrmRecord>>,
) -> AdminResult<Vec<Value>> {
    let records: Vec<_> = records.map(|record| record.map(|r| {
        json!({"title": r.clean_title, "media_type": r.inferred_media_type, "year": r.year, "tmdb_id": r.tmdb_id})
    })).collect();
    let matches = sqlx::query_scalar(
        "WITH matches AS (
           SELECT CAST(j.key AS INTEGER) AS idx, w.id, w.title, w.metadata_source,
           count(*) OVER (PARTITION BY j.key) AS candidates FROM json_each(?) j JOIN media_works w
           ON w.media_type = json_extract(j.value, '$.media_type') AND (
              w.tmdb_id = json_extract(j.value, '$.tmdb_id') OR
              (json_extract(j.value, '$.tmdb_id') IS NULL AND w.year IS json_extract(j.value, '$.year')
               AND (lower(w.title) = lower(json_extract(j.value, '$.title'))
                    OR lower(w.original_title) = lower(json_extract(j.value, '$.title'))))
           )
         ) SELECT json_object('index', idx, 'work_id', id, 'title', title, 'metadata_source', metadata_source)
         FROM matches WHERE candidates = 1",
    ).bind(DbJson(&records)).fetch_all(state.repos.db.read_pool()).await.map_err(internal)?;
    let mut ordered = vec![Value::Null; records.len()];
    for row in decode_rows(matches)? {
        if let Some(slot) = row["index"]
            .as_u64()
            .and_then(|id| ordered.get_mut(id as usize))
        {
            *slot = row;
        }
    }
    Ok(ordered)
}

#[derive(Default, serde::Serialize)]
struct Report {
    total_lines: usize,
    excluded: usize,
    corrected: usize,
    local_relinks: usize,
    needs_scrape: usize,
    samples: Vec<Value>,
}

fn assess_change(
    report: &mut Report,
    row: &sqlx::sqlite::SqliteRow,
    record: ParsedStrmRecord,
    matched: Option<i64>,
) -> AdminResult<()> {
    let season: i32 = row.try_get("season_number").map_err(internal)?;
    let episode: i32 = row.try_get("episode_number").map_err(internal)?;
    let title: String = row.try_get("clean_title").map_err(internal)?;
    let old_work: Option<i64> = row.try_get("work_id").map_err(internal)?;
    let work = matched.or_else(|| (title == record.clean_title).then_some(old_work).flatten());
    let corrected = season != record.season_number || episode != record.episode_number;
    report.corrected += usize::from(corrected);
    report.local_relinks += usize::from(work.is_some() && work != old_work);
    report.needs_scrape += usize::from(work.is_none());
    if report.samples.len() < 30 && (corrected || work != old_work || title != record.clean_title) {
        report.samples.push(json!({"path_hash": record.path_hash.to_string(), "alist_path": record.alist_path,
            "previous_title": title, "clean_title": record.clean_title, "previous_work_id": old_work, "work_id": work,
            "previous_season_number": season, "previous_episode_number": episode,
            "season_number": record.season_number, "episode_number": record.episode_number}));
    }
    Ok(())
}
