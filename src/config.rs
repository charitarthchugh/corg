use std::{env, net::SocketAddr, path::PathBuf};

/// Settings read from the environment when Corg starts.
#[derive(Debug)]
pub struct Config {
    pub database_url: String,
    /// The folder for the installation's data that is not in the database.
    pub data_dir: PathBuf,
    pub listen: SocketAddr,
    /// Mark cookies as HTTPS-only.
    pub secure_cookies: bool,
    /// A folder of photo-reading models for `corg read-photo` to use in
    /// place of the installation's.
    pub photo_models: Option<PathBuf>,
    /// The largest backup that is restored, in megabytes.
    pub max_restore_megabytes: u64,
}

#[derive(Debug, thiserror::Error)]
#[error("{name} is not valid: {reason}")]
pub struct ConfigError {
    name: &'static str,
    reason: String,
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Ok(Self {
            database_url: read("CORG_DATABASE_URL", "sqlite://corg.db?mode=rwc")?,
            data_dir: read("CORG_DATA_DIR", "data")?,
            listen: read("CORG_LISTEN", "127.0.0.1:3000")?,
            secure_cookies: read("CORG_SECURE_COOKIES", "false")?,
            photo_models: env::var_os("CORG_PHOTO_MODELS").map(PathBuf::from),
            max_restore_megabytes: read("CORG_MAX_RESTORE_MB", "4096")?,
        })
    }
}

fn read<T>(name: &'static str, default: &str) -> Result<T, ConfigError>
where
    T: std::str::FromStr<Err: std::fmt::Display>,
{
    let value = match env::var(name) {
        Ok(value) => value,
        Err(env::VarError::NotPresent) => default.to_owned(),
        Err(error) => {
            return Err(ConfigError {
                name,
                reason: error.to_string(),
            });
        }
    };
    value.parse().map_err(|error: T::Err| ConfigError {
        name,
        reason: error.to_string(),
    })
}
