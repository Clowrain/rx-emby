mod accounts;
pub(crate) mod admin;
pub(crate) mod catalog;
mod history;
mod playlists;
pub(crate) mod provider_sync;

use governor::{DefaultKeyedRateLimiter, Quota};
use rx_core::Error;
use rx_db::SqliteDatabase;
use std::{net::IpAddr, num::NonZeroU32};

pub(crate) struct Repositories {
    pub db: SqliteDatabase,
    pub server_id: String,
    login_limit: DefaultKeyedRateLimiter<IpAddr>,
}

impl Repositories {
    pub fn new(db: SqliteDatabase, server_id: String) -> Self {
        Self {
            db,
            server_id,
            login_limit: governor::RateLimiter::keyed(Quota::per_minute(
                NonZeroU32::new(10).unwrap_or(NonZeroU32::MIN),
            )),
        }
    }

    pub fn prune_login_limits(&self) {
        self.login_limit.retain_recent();
    }
}

pub(crate) fn storage(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::Repository(Box::new(error))
}

pub(crate) async fn open_db(
    config: &rx_core::config::ServerSection,
) -> anyhow::Result<SqliteDatabase> {
    if let Some(dir) = config
        .db_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
    {
        tokio::fs::create_dir_all(dir).await?;
    }
    let catalog = tokio::fs::try_exists(&config.catalog_db_path).await?;
    SqliteDatabase::open(
        &config.db_path,
        catalog.then_some(config.catalog_db_path.as_path()),
    )
    .await
    .map_err(Into::into)
}
