use std::{error::Error, sync::Arc};

use corg::{
    app::Corg,
    clock::SystemClock,
    config::Config,
    db, http,
    photo_models::{HttpSource, ModelSet, PhotoModels},
};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env()?;
    let db = db::connect(&config.database_url).await?;
    let photo_models = PhotoModels::open(
        &config.data_dir,
        ModelSet::pp_ocrv6_small(),
        Arc::new(HttpSource::new()?),
    )?;
    let documents = config.data_dir.join("documents");
    let corg = Corg::new(db, Arc::new(SystemClock), photo_models, &documents);
    let router = http::router(corg, config.secure_cookies);

    // Docker stops a container with SIGTERM.
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let listener = TcpListener::bind(config.listen).await?;
    tracing::info!("Corg is listening on http://{}", listener.local_addr()?);
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
        })
        .await?;
    Ok(())
}
