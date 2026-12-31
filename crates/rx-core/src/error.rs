use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("读取配置文件失败 {path:?}")]
    ReadConfig {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("解析配置文件失败 {path:?}")]
    ParseConfig {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("参数无效 {0}")]
    InvalidInput(String),
    #[error("找不到资源 {0}")]
    NotFound(String),
    #[error("资源冲突 {0}")]
    Conflict(String),
    #[error("仓储操作失败")]
    Repository(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("来源 {provider:?} 不支持 {capability}")]
    UnsupportedCapability {
        provider: crate::models::ProviderKind,
        capability: &'static str,
    },
    #[error("来源请求失败")]
    Provider(#[source] Box<dyn std::error::Error + Send + Sync>),
}

pub type Result<T> = std::result::Result<T, Error>;
