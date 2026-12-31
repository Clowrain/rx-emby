mod media;
mod recognition;
mod user;

pub use media::*;
pub use recognition::*;
pub use user::*;

#[derive(Debug, Clone, Copy)]
pub struct Page {
    pub offset: u32,
    pub limit: u32,
}
