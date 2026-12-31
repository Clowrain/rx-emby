mod error;
pub mod ports;
mod routes;

pub use error::{AdminError, AdminErrorKind, AdminResult};
pub use routes::router;

use ports::{
    assets::AdminAssetsPort, auth::AdminAuthPort, funnel::AdminFunnelPort, ingest::AdminIngestPort,
    media::AdminMediaPort, p115::AdminP115Port, recognizer::AdminRecognizerPort,
    staging::AdminStagingPort, system::AdminSystemPort, users::AdminUsersPort,
    virtual_libraries::AdminVirtualLibrariesPort,
};
use std::sync::Arc;

#[derive(Clone)]
pub struct AdminApiState {
    pub auth: Arc<dyn AdminAuthPort>,
    pub system: Arc<dyn AdminSystemPort>,
    pub users: Arc<dyn AdminUsersPort>,
    pub media: Arc<dyn AdminMediaPort>,
    pub staging: Arc<dyn AdminStagingPort>,
    pub virtual_libraries: Arc<dyn AdminVirtualLibrariesPort>,
    pub funnel: Arc<dyn AdminFunnelPort>,
    pub recognizer: Arc<dyn AdminRecognizerPort>,
    pub p115: Arc<dyn AdminP115Port>,
    pub ingest: Arc<dyn AdminIngestPort>,
    pub assets: Arc<dyn AdminAssetsPort>,
}
