use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

mod ingest;
mod p115;

pub use ingest::IngestSection;
pub use p115::P115Section;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct BootstrapFileConfig {
    pub server: ServerSection,
    pub sync: SyncSection,
    pub alist: AlistSection,
    pub tmdb: TmdbSection,
    pub scraper: ScraperSection,
    pub image_cache: ImageCacheSection,
    pub p115: P115Section,
    pub ingest: IngestSection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSection {
    pub bind_addr: String,
    pub server_id: String,
    pub server_name: String,
    pub db_path: PathBuf,
    pub catalog_db_path: PathBuf,
}

impl Default for ServerSection {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0:8096".to_string(),
            server_id: "rx-emby-nas-01".to_string(),
            server_name: "RX-Emby Media Server".to_string(),
            db_path: PathBuf::from("rx-emby.sqlite3"),
            catalog_db_path: PathBuf::from("catalog.sqlite3"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncSection {
    pub strm_txt_source: String,
    pub sync_interval_sec: u64,
    pub parse_concurrency: usize,
    pub db_batch_size: usize,
    pub path_exclude_prefixes: String,
    pub path_include_prefixes: String,
    pub filename_exclude_patterns: String,
    pub ignore_left_path: bool,
    pub custom_recognition_words: String,
    pub special_mode: String,
    pub max_lines_limit: usize,
}

impl Default for SyncSection {
    fn default() -> Self {
        Self {
            strm_txt_source: "http://192.168.1.10:5244/d/strm.txt".to_string(),
            sync_interval_sec: 21600,
            parse_concurrency: 16,
            db_batch_size: 5000,
            path_exclude_prefixes: String::new(),
            path_include_prefixes: String::new(),
            filename_exclude_patterns: "sample,trailer,preview,ncop,nced,menu".to_string(),
            ignore_left_path: true,
            custom_recognition_words: String::new(),
            special_mode: "season0".to_string(),
            max_lines_limit: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScraperSection {
    pub auto_background: bool,
    pub enable_bangumi_fallback: bool,
    pub enable_douban_fallback: bool,
    pub douban_cookie: String,
    pub douban_min_interval_ms: u64,
    pub no_match_policy: String,
    pub auto_local_categories: String,
    pub enable_catalog_reverse_match: bool,
    pub catalog_auto_sync: bool,
    pub catalog_download_url: String,
    pub llm_enabled: bool,
    pub llm_api_base_url: String,
    pub llm_api_key: String,
    pub llm_model: String,
    pub llm_reasoning_effort: String,
    pub llm_batch_size: usize,
    pub llm_min_interval_sec: u64,
    pub llm_daily_limit: u32,
}

impl Default for ScraperSection {
    fn default() -> Self {
        Self {
            auto_background: false,
            enable_bangumi_fallback: true,
            enable_douban_fallback: false,
            douban_cookie: String::new(),
            douban_min_interval_ms: 2000,
            no_match_policy: "browse_folder".to_string(),
            auto_local_categories: String::new(),
            enable_catalog_reverse_match: true,
            catalog_auto_sync: true,
            catalog_download_url: "https://github.com/Clowrain/rx-emby/releases/download/catalog-latest/catalog_titles.tsv.gz".to_string(),
            llm_enabled: false,
            llm_api_base_url: String::new(),
            llm_api_key: String::new(),
            llm_model: String::new(),
            llm_reasoning_effort: String::new(),
            llm_batch_size: 60,
            llm_min_interval_sec: 30,
            llm_daily_limit: 800,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AlistSection {
    pub base_url: String,
    pub username: String,
    pub password: String,
    pub otp_secret: String,
    pub path_prefix: String,
    pub direct_url_ttl_sec: u64,
}

impl Default for AlistSection {
    fn default() -> Self {
        Self {
            base_url: "http://192.168.1.10:5244".to_string(),
            username: "admin".to_string(),
            password: String::new(),
            otp_secret: String::new(),
            path_prefix: String::new(),
            direct_url_ttl_sec: 600,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TmdbSection {
    pub api_key: String,
    pub proxy_url: String,
    pub api_base_url: String,
    pub image_base_url: String,
    pub rate_limit_per_sec: u32,
}

impl Default for TmdbSection {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            proxy_url: String::new(),
            api_base_url: "https://api.themoviedb.org/3".to_string(),
            image_base_url: "https://image.tmdb.org/t/p".to_string(),
            rate_limit_per_sec: 8,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageCacheSection {
    pub disk_cache_enabled: bool,
    pub cache_dir: PathBuf,
    pub max_size_mb: u64,
    pub evict_high_watermark: f64,
    pub evict_low_watermark: f64,
}

impl Default for ImageCacheSection {
    fn default() -> Self {
        Self {
            disk_cache_enabled: true,
            cache_dir: PathBuf::from("./cache/images"),
            max_size_mb: 20480,
            evict_high_watermark: 0.90,
            evict_low_watermark: 0.75,
        }
    }
}

impl BootstrapFileConfig {
    pub fn load_with_env(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut config: Self = match fs::read_to_string(path) {
            Ok(content) => toml::from_str(&content).map_err(|source| Error::ParseConfig {
                path: path.to_owned(),
                source,
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(source) => {
                return Err(Error::ReadConfig {
                    path: path.to_owned(),
                    source,
                })
            }
        };
        config.apply_server_env();
        config.apply_sync_env();
        config.apply_scraper_env();
        config.apply_alist_env();
        config.apply_tmdb_env();
        config.apply_image_cache_env();
        config.p115.apply_env();
        config.ingest.apply_env();
        Ok(config)
    }

    fn apply_server_env(&mut self) {
        env_str("BIND_ADDR", &mut self.server.bind_addr);
        env_str("SERVER_ID", &mut self.server.server_id);
        env_str("SERVER_NAME", &mut self.server.server_name);
        if let Some(path) = env::var_os("DB_PATH") {
            self.server.db_path = path.into();
        }
        if let Some(path) = env::var_os("CATALOG_DB_PATH") {
            self.server.catalog_db_path = path.into();
        }
    }

    fn apply_sync_env(&mut self) {
        env_str("STRM_TXT_SOURCE", &mut self.sync.strm_txt_source);
        env_parse("SYNC_INTERVAL_SEC", &mut self.sync.sync_interval_sec);
        env_parse("PARSE_CONCURRENCY", &mut self.sync.parse_concurrency);
        env_parse("DB_BATCH_SIZE", &mut self.sync.db_batch_size);
        env_str(
            "SYNC_PATH_EXCLUDE_PREFIXES",
            &mut self.sync.path_exclude_prefixes,
        );
        env_str(
            "SYNC_PATH_INCLUDE_PREFIXES",
            &mut self.sync.path_include_prefixes,
        );
        env_str(
            "SYNC_FILENAME_EXCLUDE_PATTERNS",
            &mut self.sync.filename_exclude_patterns,
        );
        env_parse("SYNC_IGNORE_LEFT_PATH", &mut self.sync.ignore_left_path);
        env_str(
            "SYNC_CUSTOM_RECOGNITION_WORDS",
            &mut self.sync.custom_recognition_words,
        );
        env_str("SYNC_SPECIAL_MODE", &mut self.sync.special_mode);
        env_parse("SYNC_MAX_LINES_LIMIT", &mut self.sync.max_lines_limit);
    }

    fn apply_scraper_env(&mut self) {
        if let Ok(v) = env::var("SCRAPER_AUTO_BACKGROUND") {
            match v.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => self.scraper.auto_background = true,
                "false" | "0" | "no" => self.scraper.auto_background = false,
                _ => {}
            }
        }

        env_parse(
            "SCRAPER_ENABLE_BANGUMI_FALLBACK",
            &mut self.scraper.enable_bangumi_fallback,
        );
        env_parse(
            "SCRAPER_ENABLE_DOUBAN_FALLBACK",
            &mut self.scraper.enable_douban_fallback,
        );
        env_str("SCRAPER_DOUBAN_COOKIE", &mut self.scraper.douban_cookie);
        env_parse(
            "SCRAPER_DOUBAN_MIN_INTERVAL_MS",
            &mut self.scraper.douban_min_interval_ms,
        );
        env_str("SCRAPER_NO_MATCH_POLICY", &mut self.scraper.no_match_policy);
        env_str(
            "SCRAPER_AUTO_LOCAL_CATEGORIES",
            &mut self.scraper.auto_local_categories,
        );
        env_parse(
            "SCRAPER_ENABLE_CATALOG_REVERSE_MATCH",
            &mut self.scraper.enable_catalog_reverse_match,
        );
        env_parse(
            "SCRAPER_CATALOG_AUTO_SYNC",
            &mut self.scraper.catalog_auto_sync,
        );
        env_str(
            "SCRAPER_CATALOG_DOWNLOAD_URL",
            &mut self.scraper.catalog_download_url,
        );
        env_parse("SCRAPER_LLM_ENABLED", &mut self.scraper.llm_enabled);
        env_str(
            "SCRAPER_LLM_API_BASE_URL",
            &mut self.scraper.llm_api_base_url,
        );
        env_str("SCRAPER_LLM_API_KEY", &mut self.scraper.llm_api_key);
        env_str("SCRAPER_LLM_MODEL", &mut self.scraper.llm_model);
        env_str(
            "SCRAPER_LLM_REASONING_EFFORT",
            &mut self.scraper.llm_reasoning_effort,
        );
        env_parse("SCRAPER_LLM_BATCH_SIZE", &mut self.scraper.llm_batch_size);
        env_parse(
            "SCRAPER_LLM_MIN_INTERVAL_SEC",
            &mut self.scraper.llm_min_interval_sec,
        );
        env_parse("SCRAPER_LLM_DAILY_LIMIT", &mut self.scraper.llm_daily_limit);
    }

    fn apply_alist_env(&mut self) {
        env_str("ALIST_BASE_URL", &mut self.alist.base_url);
        env_str("ALIST_USERNAME", &mut self.alist.username);
        env_str("ALIST_PASSWORD", &mut self.alist.password);
        env_str("ALIST_OTP_SECRET", &mut self.alist.otp_secret);
        env_str("ALIST_PATH_PREFIX", &mut self.alist.path_prefix);
        env_parse(
            "ALIST_DIRECT_URL_TTL_SEC",
            &mut self.alist.direct_url_ttl_sec,
        );
    }

    fn apply_tmdb_env(&mut self) {
        env_str("TMDB_API_KEY", &mut self.tmdb.api_key);
        env_str("TMDB_PROXY", &mut self.tmdb.proxy_url);
        env_str("TMDB_PROXY_URL", &mut self.tmdb.proxy_url);
        env_str("TMDB_API_BASE_URL", &mut self.tmdb.api_base_url);
        env_str("TMDB_IMAGE_BASE_URL", &mut self.tmdb.image_base_url);
        env_parse("TMDB_RATE_LIMIT_PER_SEC", &mut self.tmdb.rate_limit_per_sec);
    }

    fn apply_image_cache_env(&mut self) {
        env_parse(
            "IMAGE_CACHE_DISK_ENABLED",
            &mut self.image_cache.disk_cache_enabled,
        );
        if let Some(path) = env::var_os("IMAGE_CACHE_DIR") {
            self.image_cache.cache_dir = path.into();
        }
        env_parse("IMAGE_CACHE_MAX_SIZE_MB", &mut self.image_cache.max_size_mb);
        env_parse(
            "IMAGE_CACHE_EVICT_HIGH_WATERMARK",
            &mut self.image_cache.evict_high_watermark,
        );
        env_parse(
            "IMAGE_CACHE_EVICT_LOW_WATERMARK",
            &mut self.image_cache.evict_low_watermark,
        );
    }
}

fn env_str(key: &str, target: &mut String) {
    if let Ok(value) = env::var(key) {
        *target = value;
    }
}

fn env_parse<T: std::str::FromStr>(key: &str, target: &mut T) {
    if let Some(value) = env::var(key).ok().and_then(|value| value.parse().ok()) {
        *target = value;
    }
}
