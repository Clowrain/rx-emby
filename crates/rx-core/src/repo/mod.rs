mod ingest;
mod media;
mod recognition;
mod user;
mod vault;

pub use ingest::IngestRepo;
pub use media::*;
pub use recognition::*;
pub use user::*;
pub use vault::*;

#[derive(Debug, Clone, Copy)]
pub struct Page {
    pub offset: u32,
    pub limit: u32,
}
