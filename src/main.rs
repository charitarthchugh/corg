use std::{env, error::Error, fs, io::Write, path::Path, process::ExitCode, sync::Arc};

use corg::{
    app::Corg,
    clock::SystemClock,
    config::Config,
    db, http,
    photo_models::{HttpSource, ModelSet, PhotoModels},
    photo_reader::{PaddleReader, PhotoReader},
};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};
use tracing_subscriber::EnvFilter;

const USAGE: &str = "Usage:
  corg                    Serve the installation
  corg read-photo PHOTO   Print the text read from a photo of a receipt";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let config = Config::from_env()?;
    let arguments: Vec<String> = env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => serve(config),
        ["read-photo", photo] => read_photo(&config, Path::new(photo)),
        _ => Err(USAGE.into()),
    }
}

/// Prints each line of text on a photo: the corners of its position (top
/// left, top right, bottom right, bottom left, in pixels), the confidence
/// and the text, separated by tabs.
fn read_photo(config: &Config, photo: &Path) -> Result<(), Box<dyn Error>> {
    let models = match &config.photo_models {
        Some(models) => models.clone(),
        None => ModelSet::pp_ocrv6_small().folder(&config.data_dir),
    };
    let reader = PaddleReader::from_folder(&models)?;
    let photo = fs::read(photo).map_err(|error| format!("{}: {error}", photo.display()))?;
    let mut out = std::io::stdout().lock();
    for line in reader.read(&photo)? {
        let corners: Vec<String> = line
            .corners
            .iter()
            .map(|corner| format!("{:.0},{:.0}", corner.x, corner.y))
            .collect();
        writeln!(
            out,
            "{}\t{:.3}\t{}",
            corners.join(" "),
            line.confidence,
            line.text
        )?;
    }
    Ok(())
}

#[tokio::main]
async fn serve(config: Config) -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let db = db::connect(&config.database_url, &config.data_dir).await?;
    let photo_models = PhotoModels::open(
        &config.data_dir,
        ModelSet::pp_ocrv6_small(),
        Arc::new(HttpSource::new()?),
    )?;
    let corg = Corg::new(db, Arc::new(SystemClock), photo_models, &config.data_dir)
        .restoring_at_most(config.max_restore_megabytes.saturating_mul(1024 * 1024));
    // What has been in Trash for 30 days is permanently removed, also when
    // the 30 days ended while Corg was not running.
    corg.remove_expired_from_trash().await?;
    // The Owner is told where the files and the documents differ.
    corg.check_documents().await?;
    tokio::spawn(corg.clone().keep_trash_emptied());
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
