use crate::adapters::storage;
use futures_util::TryStreamExt;
use rx_core::{Error, Result};
use rx_db::SqliteDatabase;
use rx_recognizer::{
    extract_clean_alist_path, sync::deduplicate_records_with_reviews, ParsedStrmRecord, Recognizer,
    SubtitleIndex,
};
use sqlx::{Connection, SqliteConnection};
use std::{
    collections::HashMap,
    io::{self, Read},
};
use tokio::{
    fs::File,
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
};
use tokio_util::io::StreamReader;

const MAX_ZIP_TXT_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ZIP_BYTES: u64 = 512 * 1024 * 1024;
const MAX_LINE_BYTES: u64 = 64 * 1024;
const MAX_BUCKET_BYTES: i64 = 4 * 1024 * 1024;
const MAX_BUCKET_LINES: i64 = 16_384;

type SourceReader = Box<dyn AsyncRead + Unpin + Send>;
type Bucket = (Vec<ParsedStrmRecord>, HashMap<i64, &'static str>);

pub(super) async fn open_source(http: &reqwest::Client, source: &str) -> Result<SourceReader> {
    let reader: SourceReader = if source.starts_with("http://") || source.starts_with("https://") {
        let response = http
            .get(source)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| Error::Provider(Box::new(error.without_url())))?;
        Box::new(StreamReader::new(
            response.bytes_stream().map_err(io::Error::other),
        ))
    } else {
        Box::new(File::open(source).await.map_err(storage)?)
    };
    let mut prefix = Vec::with_capacity(4);
    let mut reader = reader.take(4);
    reader.read_to_end(&mut prefix).await.map_err(storage)?;
    let zip = prefix == b"PK\x03\x04"
        || source
            .split(['?', '#'])
            .next()
            .is_some_and(|path| path.to_ascii_lowercase().ends_with(".zip"));
    let reader = AsyncReadExt::chain(std::io::Cursor::new(prefix), reader.into_inner());
    if zip {
        return extract_zip(reader).await;
    }
    Ok(Box::new(reader))
}

async fn extract_zip(reader: impl AsyncRead + Unpin) -> Result<SourceReader> {
    let (archive, output) = tokio::task::spawn_blocking(|| {
        Ok::<_, io::Error>((tempfile::tempfile()?, tempfile::tempfile()?))
    })
    .await
    .map_err(storage)?
    .map_err(storage)?;
    let mut archive = File::from_std(archive);
    let copied = tokio::io::copy(&mut reader.take(MAX_ZIP_BYTES + 1), &mut archive)
        .await
        .map_err(storage)?;
    if copied > MAX_ZIP_BYTES {
        return Err(Error::InvalidInput("ZIP 索引超过 512 MiB".into()));
    }
    archive.flush().await.map_err(storage)?;
    let archive = archive.into_std().await;
    let txt = tokio::task::spawn_blocking(move || unpack_txt(archive, output))
        .await
        .map_err(storage)??;
    Ok(Box::new(File::from_std(txt)))
}

fn unpack_txt(archive: std::fs::File, mut output: std::fs::File) -> Result<std::fs::File> {
    let mut archive = zip::ZipArchive::new(archive).map_err(storage)?;
    let mut first_txt = None;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(storage)?;
        let name = entry.name().rsplit('/').next().unwrap_or_default();
        if !entry.is_file() || !name.to_ascii_lowercase().ends_with(".txt") {
            continue;
        }
        first_txt.get_or_insert(index);
        if name.eq_ignore_ascii_case("strm.txt") {
            first_txt = Some(index);
            break;
        }
    }
    let index = first_txt.ok_or_else(|| Error::InvalidInput("ZIP 内未找到 TXT 索引".into()))?;
    let entry = archive.by_index(index).map_err(storage)?;
    if entry.size() > MAX_ZIP_TXT_BYTES
        || io::copy(&mut entry.take(MAX_ZIP_TXT_BYTES + 1), &mut output).map_err(storage)?
            > MAX_ZIP_TXT_BYTES
    {
        return Err(Error::InvalidInput("ZIP 内 TXT 索引超过 256 MiB".into()));
    }
    io::Seek::rewind(&mut output).map_err(storage)?;
    Ok(output)
}

pub(super) struct Index {
    pub connection: SqliteConnection,
    pub lines: i32,
    pub truncated: bool,
    last_bucket: Option<String>,
}

impl Index {
    pub async fn stage(db: &SqliteDatabase, reader: SourceReader, limit: usize) -> Result<Self> {
        // 使用独立连接，避免暂存索引期间占住单连接写入池。
        let options = db
            .write_pool()
            .connect_options()
            .as_ref()
            .clone()
            .pragma("temp_store", "FILE")
            .pragma("temp.cache_size", "-2048");
        let mut connection = SqliteConnection::connect_with(&options)
            .await
            .map_err(storage)?;
        let mut tx = connection.begin().await.map_err(storage)?;
        for ddl in [
            "CREATE TEMP TABLE index_lines (bucket TEXT NOT NULL, line TEXT NOT NULL)",
            "CREATE INDEX index_lines_bucket ON index_lines(bucket)",
            "CREATE TEMP TABLE stale_sources (path_hash INTEGER PRIMARY KEY, folder_id INTEGER NOT NULL)",
            "CREATE INDEX stale_sources_folder ON stale_sources(folder_id)",
            "CREATE TEMP TABLE updated_folders (id INTEGER PRIMARY KEY)",
        ] {
            sqlx::query(ddl)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
        }
        let (lines, truncated) = stage_lines(&mut tx, reader, limit).await?;
        let oversized: Option<String> = sqlx::query_scalar(
            "SELECT bucket FROM index_lines GROUP BY bucket
             HAVING COUNT(*) > ? OR SUM(length(CAST(line AS BLOB))) > ? LIMIT 1",
        )
        .bind(MAX_BUCKET_LINES)
        .bind(MAX_BUCKET_BYTES)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?;
        if let Some(bucket) = oversized {
            return Err(Error::InvalidInput(format!(
                "索引目录桶超过处理上限：{bucket}"
            )));
        }
        tx.commit().await.map_err(storage)?;
        Ok(Self {
            connection,
            lines,
            truncated,
            last_bucket: None,
        })
    }

    pub async fn next_bucket(&mut self, recognizer: &Recognizer) -> Result<Option<Bucket>> {
        let bucket: Option<String> = match self.last_bucket.as_ref() {
            Some(last) => {
                sqlx::query_scalar(
                    "SELECT bucket FROM index_lines WHERE bucket > ? ORDER BY bucket LIMIT 1",
                )
                .bind(last)
                .fetch_optional(&mut self.connection)
                .await
            }
            None => {
                sqlx::query_scalar("SELECT bucket FROM index_lines ORDER BY bucket LIMIT 1")
                    .fetch_optional(&mut self.connection)
                    .await
            }
        }
        .map_err(storage)?;
        let Some(bucket) = bucket else {
            return Ok(None);
        };
        let lines = sqlx::query_scalar::<_, String>(
            "SELECT line FROM index_lines WHERE bucket = ? ORDER BY rowid",
        )
        .bind(&bucket)
        .fetch_all(&mut self.connection)
        .await
        .map_err(storage)?;
        let mut records = Vec::new();
        let mut reviews = HashMap::new();
        let mut subtitles = SubtitleIndex::default();
        let mut hits = Vec::new();
        for line in lines {
            hits.clear();
            if let Ok((record, review)) = recognizer.parse_with_review(&line, &mut hits) {
                if let Some(reason) = review {
                    reviews.insert(record.path_hash, reason);
                }
                records.push(record);
            } else {
                subtitles.add_line(&line);
            }
        }
        recognizer.refine_with_reviews(&mut records, &mut reviews);
        let mut records = deduplicate_records_with_reviews(records, Some(&mut reviews));
        subtitles.attach(&mut records);
        self.last_bucket = Some(bucket);
        Ok(Some((records, reviews)))
    }
}

async fn stage_lines(
    conn: &mut SqliteConnection,
    reader: SourceReader,
    limit: usize,
) -> Result<(i32, bool)> {
    let mut reader = BufReader::new(reader);
    let mut bytes = Vec::new();
    let mut count = 0_usize;
    loop {
        bytes.clear();
        let size = (&mut reader)
            .take(MAX_LINE_BYTES + 1)
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(storage)?;
        if size == 0 || (limit != 0 && count == limit) {
            return Ok((i32::try_from(count).unwrap_or(i32::MAX), size != 0));
        }
        if size as u64 > MAX_LINE_BYTES {
            return Err(Error::InvalidInput("索引单行超过 64 KiB".into()));
        }
        count += 1;
        let line = std::str::from_utf8(&bytes).map_err(storage)?;
        if let Some(bucket) = bucket_key(line) {
            sqlx::query("INSERT INTO index_lines (bucket, line) VALUES (?, ?)")
                .bind(bucket)
                .bind(line)
                .execute(&mut *conn)
                .await
                .map_err(storage)?;
        }
    }
}

fn bucket_key(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let raw = line.split_once('#').map_or(line, |(_, url)| url.trim());
    let path = extract_clean_alist_path(raw)?;
    // 同级季度目录和字幕共享识别上下文，分桶时保留共同的顶级目录。
    Some(
        path.trim_start_matches('/')
            .split_once('/')
            .map_or("", |(top, _)| top)
            .to_owned(),
    )
}
