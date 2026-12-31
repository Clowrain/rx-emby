use std::{path::Path, time::Duration};

use rx_core::{Error, Result};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqlitePool,
};
use url::Url;

use crate::{migrate, repository_error};

#[derive(Clone)]
pub struct SqliteDatabase {
    read: SqlitePool,
    write: SqlitePool,
    pub(crate) has_catalog: bool,
}

impl SqliteDatabase {
    /// Migrate the application database and open the optional prebuilt catalog read-only.
    pub async fn open(app_path: &Path, catalog_path: Option<&Path>) -> Result<Self> {
        let catalog_uri = catalog_path.map(read_only_uri).transpose()?;
        let write = connect_writer(app_path).await?;
        migrate::migrate_app(&write)
            .await
            .map_err(repository_error)?;

        let read = SqlitePoolOptions::new()
            .max_connections(4)
            .after_connect(move |conn, _| {
                let catalog_uri = catalog_uri.clone();
                Box::pin(async move {
                    if let Some(uri) = catalog_uri {
                        sqlx::query("ATTACH DATABASE ? AS catalog")
                            .bind(uri)
                            .execute(&mut *conn)
                            .await?;
                        sqlx::query("PRAGMA catalog.cache_size = -16000")
                            .execute(&mut *conn)
                            .await?;
                    }
                    Ok(())
                })
            })
            .connect_with(connect_options(app_path).read_only(true))
            .await
            .map_err(repository_error)?;

        Ok(Self {
            read,
            write,
            has_catalog: catalog_path.is_some(),
        })
    }

    /// Open and migrate a standalone catalog for offline import.
    pub async fn open_catalog_for_import(path: &Path) -> Result<SqlitePool> {
        migrate::create_catalog(path).await
    }

    pub fn read_pool(&self) -> &SqlitePool {
        &self.read
    }

    pub fn write_pool(&self) -> &SqlitePool {
        &self.write
    }
}

pub(crate) async fn connect_writer(path: &Path) -> Result<SqlitePool> {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            connect_options(path)
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal),
        )
        .await
        .map_err(repository_error)
}

fn connect_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10))
        .pragma("cache_size", "-16000")
        .pragma("temp_store", "MEMORY")
}

fn read_only_uri(path: &Path) -> Result<String> {
    let absolute = std::path::absolute(path).map_err(repository_error)?;
    let mut url = Url::from_file_path(&absolute)
        .map_err(|()| Error::InvalidInput(format!("无效的词典路径 {path:?}")))?;
    url.query_pairs_mut().append_pair("mode", "ro");
    Ok(url.into())
}
