//! The photo-reading models: which files they are, where they are kept and
//! how they get there. Corg does not ship them, so the Owner downloads them.

use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::{fs, io::AsyncWriteExt};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub type SourceError = Box<dyn std::error::Error + Send + Sync>;

/// Where the model files are downloaded from, so that tests can replace it.
pub trait ModelSource: Send + Sync {
    fn open<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Box<dyn Download>, SourceError>>;
}

/// A file on its way from a [`ModelSource`].
pub trait Download: Send {
    /// The next piece of the file, or `None` at its end.
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, SourceError>>;
}

/// Downloads over HTTPS.
pub struct HttpSource(reqwest::Client);

impl HttpSource {
    pub fn new() -> Result<Self, reqwest::Error> {
        // The database driver already brings ring, so a second cryptography
        // library is not worth what ring lacks. Installing fails only when a
        // provider is already installed, which is as good.
        #[expect(deprecated, reason = "ring has no post-quantum key exchange")]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::builder()
            .user_agent(concat!("corg/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self(client))
    }
}

impl ModelSource for HttpSource {
    fn open<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Box<dyn Download>, SourceError>> {
        Box::pin(async move {
            let response = self.0.get(url).send().await?.error_for_status()?;
            Ok(Box::new(response) as Box<dyn Download>)
        })
    }
}

impl Download for reqwest::Response {
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, SourceError>> {
        Box::pin(async move { Ok(self.chunk().await?.map(Vec::from)) })
    }
}

/// One file of a [`ModelSet`].
pub struct ModelFile {
    /// What the file is called in the installation's data.
    pub name: String,
    pub url: String,
    pub size: u64,
    /// In hexadecimal.
    pub sha256: String,
}

/// A fixed version of the photo-reading models.
pub struct ModelSet {
    /// Names the folder the files are kept in, so a later version never
    /// mixes with this one.
    pub version: String,
    pub files: Vec<ModelFile>,
}

impl ModelSet {
    /// The PP-OCRv6 Small detection and recognition models that PaddlePaddle
    /// publishes on Hugging Face, each with the configuration file that holds
    /// its settings and character list. The addresses name exact revisions,
    /// so what they serve does not change.
    pub fn pp_ocrv6_small() -> Self {
        const DETECTION: &str = "https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx/resolve/28fe5895c24fd108c19eb3e8479f4ab385fbfc62";
        const RECOGNITION: &str = "https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx/resolve/b8f84f0b80c529de40b4fbb3544b84fa7233a513";
        let file = |name: &str, url: String, size, sha256: &str| ModelFile {
            name: name.to_owned(),
            url,
            size,
            sha256: sha256.to_owned(),
        };
        Self {
            version: "pp-ocrv6-small-2026-06-18".to_owned(),
            files: vec![
                file(
                    "detection.onnx",
                    format!("{DETECTION}/inference.onnx"),
                    9_880_512,
                    "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
                ),
                file(
                    "detection.yml",
                    format!("{DETECTION}/inference.yml"),
                    885,
                    "193f435274bf9f0b5f71a929bbfbcf148282df7e633b34e7c373e8f44741b516",
                ),
                file(
                    "recognition.onnx",
                    format!("{RECOGNITION}/inference.onnx"),
                    21_159_378,
                    "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
                ),
                file(
                    "recognition.yml",
                    format!("{RECOGNITION}/inference.yml"),
                    150_579,
                    "ab078671bb49f06228eadccd34f1bb501e157f7a047095ffb943ba81512c77d1",
                ),
            ],
        }
    }

    pub fn size(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    /// Where an installation keeps these models in `data`, the folder for
    /// its data.
    pub fn folder(&self, data: &Path) -> PathBuf {
        data.join("photo-models").join(&self.version)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    NotInstalled,
    Downloading,
    /// The last download did not finish. It can be started again.
    Failed,
    Installed,
}

/// What the Owner is shown about the models.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub state: State,
    pub version: String,
    /// The size of the whole download.
    pub size_bytes: u64,
    pub downloaded_bytes: u64,
    /// Why the last download failed.
    pub error: Option<String>,
}

enum Progress {
    NotInstalled,
    Downloading { downloaded: u64 },
    Failed { reason: String },
    Installed,
}

#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error("could not be downloaded: {0}")]
    Source(#[from] SourceError),
    #[error("does not match its checksum, so it was not kept")]
    WrongChecksum,
    #[error("could not be saved: {0}")]
    Save(#[from] io::Error),
}

/// The models of one installation.
#[derive(Clone)]
pub struct PhotoModels(Arc<Inner>);

struct Inner {
    folder: PathBuf,
    set: ModelSet,
    source: Arc<dyn ModelSource>,
    progress: Mutex<Progress>,
}

impl PhotoModels {
    /// Finds the models kept in `data`, the folder for the installation's
    /// data.
    pub fn open(data: &Path, set: ModelSet, source: Arc<dyn ModelSource>) -> io::Result<Self> {
        let folder = set.folder(data);
        std::fs::create_dir_all(&folder)?;
        let mut progress = Progress::Installed;
        for file in &set.files {
            let path = folder.join(&file.name);
            if !path.try_exists()? {
                progress = Progress::NotInstalled;
            } else if !is_whole(&path, file)? {
                tracing::warn!(
                    "removing {}: it does not match its checksum",
                    path.display()
                );
                std::fs::remove_file(&path)?;
                progress = Progress::NotInstalled;
            }
        }
        Ok(Self(Arc::new(Inner {
            folder,
            set,
            source,
            progress: Mutex::new(progress),
        })))
    }

    /// The folder the models are kept in.
    pub fn folder(&self) -> &Path {
        &self.0.folder
    }

    /// Whether every model is in its place, so that photos can be read.
    pub fn are_installed(&self) -> bool {
        matches!(*self.0.progress.lock().unwrap(), Progress::Installed)
    }

    pub fn status(&self) -> Status {
        let size = self.0.set.size();
        let (state, downloaded_bytes, error) = match &*self.0.progress.lock().unwrap() {
            Progress::NotInstalled => (State::NotInstalled, 0, None),
            Progress::Downloading { downloaded } => (State::Downloading, *downloaded, None),
            Progress::Failed { reason } => (State::Failed, 0, Some(reason.clone())),
            Progress::Installed => (State::Installed, size, None),
        };
        Status {
            state,
            version: self.0.set.version.clone(),
            size_bytes: size,
            downloaded_bytes,
            error,
        }
    }

    /// Starts downloading the models in the background, unless they are
    /// installed or already on their way.
    pub fn start_download(&self) -> Status {
        {
            let mut progress = self.0.progress.lock().unwrap();
            if let Progress::NotInstalled | Progress::Failed { .. } = *progress {
                *progress = Progress::Downloading { downloaded: 0 };
                let models = self.clone();
                tokio::spawn(async move {
                    let outcome = models.download().await;
                    if let Progress::Failed { reason } = &outcome {
                        tracing::warn!("the photo-reading models were not installed: {reason}");
                    }
                    *models.0.progress.lock().unwrap() = outcome;
                });
            }
        }
        self.status()
    }

    async fn download(&self) -> Progress {
        let mut downloaded = 0;
        for file in &self.0.set.files {
            if let Err(failure) = self.fetch(file, downloaded).await {
                let reason = format!("{} {failure}.", file.name);
                return Progress::Failed { reason };
            }
            downloaded += file.size;
            self.show(downloaded);
        }
        Progress::Installed
    }

    fn show(&self, downloaded: u64) {
        *self.0.progress.lock().unwrap() = Progress::Downloading { downloaded };
    }

    /// Downloads `file` beside its place, and moves it there once it is
    /// whole. `before` is how much was downloaded before this file.
    async fn fetch(&self, file: &ModelFile, before: u64) -> Result<(), Failure> {
        // Only a file that matched its checksum is ever in its place, so one
        // kept from an earlier download need not be fetched again.
        let place = self.0.folder.join(&file.name);
        if fs::try_exists(&place).await? {
            return Ok(());
        }
        let part = self.0.folder.join(format!("{}.part", file.name));
        let fetched = self.fetch_part(file, &part, before).await;
        if fetched.is_err() {
            let _ = fs::remove_file(&part).await;
        }
        fetched?;
        Ok(fs::rename(part, place).await?)
    }

    async fn fetch_part(&self, file: &ModelFile, part: &Path, before: u64) -> Result<(), Failure> {
        let mut download = self.0.source.open(&file.url).await?;
        let mut saved = fs::File::create(part).await?;
        let mut checksum = Sha256::new();
        let mut received = 0;
        while let Some(piece) = download.next().await? {
            received += piece.len() as u64;
            if received > file.size {
                return Err(Failure::WrongChecksum);
            }
            checksum.update(&piece);
            saved.write_all(&piece).await?;
            self.show(before + received);
        }
        saved.sync_all().await?;
        if received != file.size || hex::encode(checksum.finalize()) != file.sha256 {
            return Err(Failure::WrongChecksum);
        }
        Ok(())
    }
}

/// Whether the file at `path` is exactly the one Corg expects.
fn is_whole(path: &Path, file: &ModelFile) -> io::Result<bool> {
    let mut saved = std::fs::File::open(path)?;
    if saved.metadata()?.len() != file.size {
        return Ok(false);
    }
    let mut checksum = Sha256::new();
    let mut piece = vec![0; 64 * 1024];
    loop {
        let read = saved.read(&mut piece)?;
        if read == 0 {
            break;
        }
        checksum.update(&piece[..read]);
    }
    Ok(hex::encode(checksum.finalize()) == file.sha256)
}
