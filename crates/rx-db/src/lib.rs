mod migrate;
mod pool;
mod repo_episode;
mod repo_ingest;
mod repo_media;
mod repo_recognition;
mod repo_source;
mod repo_sync;
mod repo_user;
mod repo_vault;

pub use pool::SqliteDatabase;
pub use repo_source::provider_name;

use rx_core::Error;

fn repository_error(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::Repository(Box::new(error))
}

fn trigram_phrase(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}
