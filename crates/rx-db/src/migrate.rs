use std::path::Path;

use sqlx::{migrate::Migrator, SqlitePool};

use crate::pool::connect_writer;

// Embed the entire directory so 002_p115_vault.sql runs after the base schema.
static APP: Migrator = sqlx::migrate!("./migrations/app");
static CATALOG: Migrator = sqlx::migrate!("./migrations/catalog");

pub(crate) async fn migrate_app(pool: &SqlitePool) -> Result<(), sqlx::migrate::MigrateError> {
    APP.run(pool).await
}

pub(crate) async fn create_catalog(path: &Path) -> rx_core::Result<SqlitePool> {
    let pool = connect_writer(path).await?;
    CATALOG.run(&pool).await.map_err(crate::repository_error)?;
    Ok(pool)
}
