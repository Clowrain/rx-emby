mod adapters;
mod assets;
mod image_service;
mod ingest;
mod p115;
mod sync_runner;

use adapters::{open_db, Repositories};
use anyhow::{bail, Context, Result};
use image_service::ImageService;
use rx_core::{
    cache::Cache, config::BootstrapFileConfig, models::ProviderKind, session_hub::SessionHub,
};
use rx_emby_api::{EmbyApiState, SessionStore};
use rx_provider::ProviderRegistry;
use rx_provider_xiaoya::{XiaoyaClient, XiaoyaPlaybackResolver};
use std::{env, net::SocketAddr, path::Path, sync::Arc, time::Duration};
use sync_runner::SyncRunner;
use tokio::{net::TcpListener, signal};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        None | Some("serve") if args.next().is_none() => serve(load_config()?).await,
        Some("create-admin") => {
            let username = args
                .next()
                .context("用法 rx-emby create-admin <username>")?;
            let password =
                env::var("RX_EMBY_ADMIN_PASSWORD").context("请设置 RX_EMBY_ADMIN_PASSWORD")?;
            let config = load_config()?;
            let db = open_db(&config.server).await?;
            Repositories::new(db, config.server.server_id)
                .create_admin(&username, password)
                .await?;
            Ok(())
        }
        Some("audit-parse" | "import-catalog") => bail!("该 CLI 子命令尚未接入 Workspace"),
        Some("-h" | "--help") => {
            println!("rx-emby [serve | create-admin <username> | audit-parse | import-catalog]");
            Ok(())
        }
        _ => bail!("未知命令，可运行 rx-emby --help"),
    }
}

fn load_config() -> Result<BootstrapFileConfig> {
    let path = env::var_os("RX_EMBY_CONFIG").unwrap_or_else(|| "config.toml".into());
    let mut config = BootstrapFileConfig::load_with_env(path)?;
    p115::apply_env(&mut config.p115)?;
    if config.server.db_path == Path::new("rx-emby.sqlite3") && env::var_os("DB_PATH").is_none() {
        config.server.db_path = "data/app.db".into();
    }
    if config.server.catalog_db_path == Path::new("catalog.sqlite3")
        && env::var_os("CATALOG_DB_PATH").is_none()
    {
        config.server.catalog_db_path = "data/catalog.db".into();
    }
    Ok(config)
}

async fn serve(config: BootstrapFileConfig) -> Result<()> {
    let db = open_db(&config.server).await?;
    let listener = TcpListener::bind(&config.server.bind_addr).await?;
    let repos = Arc::new(Repositories::new(
        db.clone(),
        config.server.server_id.clone(),
    ));
    let session_hub = Arc::new(SessionHub::default());
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(60))
        .build()?;
    let sync = Arc::new(SyncRunner::new(
        db.clone(),
        config.sync.clone(),
        http,
        Arc::clone(&session_hub),
    ));
    let shutdown = CancellationToken::new();
    let mut providers = providers(&config)?;
    let vault = p115::VaultWorker::new(db.clone(), &config, &mut providers, session_hub.clone())?;
    let ingest = Arc::new(ingest::IngestService::new(&config.ingest, db.clone())?);
    let state = Arc::new(EmbyApiState {
        media: Arc::new(db.clone()),
        folders: Arc::new(db.clone()),
        users: Arc::new(db),
        accounts: repos.clone(),
        catalog: repos.clone(),
        user_data: repos.clone(),
        playlists: repos.clone(),
        providers: Arc::new(providers),
        indexed_path_provider: ProviderKind::XiaoyaStrm,
        session_hub,
        sessions: SessionStore::default(),
        client_capabilities: Cache::builder()
            .max_capacity(4096)
            .time_to_idle(Duration::from_secs(3600))
            .build(),
        config: config.server.clone(),
        images: Arc::new(ImageService::new(
            repos.clone(),
            config.image_cache.clone(),
            &config.tmdb,
        )?),
        system: sync.clone(),
        shutdown: shutdown.clone(),
    });
    let admin = adapters::admin::state(
        repos.clone(),
        sync.clone(),
        state.clone(),
        config,
        ingest.clone(),
    );
    let app = rx_emby_api::router()
        .with_state(state)
        .merge(rx_admin_api::router(admin))
        .fallback(assets::serve);
    let vault = vault.map(|worker| worker.spawn(shutdown.clone()));
    let ingest = ingest.spawn(shutdown.clone());
    let schedule = sync.schedule(shutdown.clone());
    let maintenance = maintain_accounts(repos, shutdown.clone());
    tracing::info!(address = %listener.local_addr()?, "RX-Emby 已开始监听");
    let service = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(shutdown.clone()))
    .await;
    shutdown.cancel();
    ingest.await?;
    schedule.await?;
    maintenance.await?;
    if let Some(vault) = vault {
        vault.await?;
    }
    sync.wait().await;
    service?;
    Ok(())
}

fn providers(config: &BootstrapFileConfig) -> Result<ProviderRegistry> {
    let client = Arc::new(XiaoyaClient::new(config.alist.clone())?);
    let mut registry = ProviderRegistry::new(
        20_000,
        Duration::from_secs(config.alist.direct_url_ttl_sec.max(1)),
    );
    registry.register_playback(
        ProviderKind::XiaoyaStrm,
        Arc::new(XiaoyaPlaybackResolver::new(client)),
    );
    Ok(registry)
}

fn maintain_accounts(
    repos: Arc<Repositories>,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(300));
        loop {
            tokio::select! {
                () = shutdown.cancelled() => break,
                _ = ticker.tick() => repos.prune_login_limits(),
            }
        }
    })
}

async fn shutdown_signal(shutdown: CancellationToken) {
    #[cfg(unix)]
    {
        if let Ok(mut terminate) = signal::unix::signal(signal::unix::SignalKind::terminate()) {
            tokio::select! { _ = signal::ctrl_c() => {}, _ = terminate.recv() => {} }
            shutdown.cancel();
            return;
        }
    }
    if let Err(error) = signal::ctrl_c().await {
        tracing::error!(%error, "无法监听退出信号");
    }
    shutdown.cancel();
}
