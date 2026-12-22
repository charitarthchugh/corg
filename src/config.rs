use std::{env, net::SocketAddr, path::PathBuf};

/// Settings read from the environment when Corg starts.
#[derive(Debug)]
pub struct Config {
    pub database_url: String,
    pub listen: SocketAddr,
    /// Mark cookies as HTTPS-only.
    pub secure_cookies: bool,
    /// The folder holding the photo-reading models.
    pub photo_models: PathBuf,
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
            listen: read("CORG_LISTEN", "127.0.0.1:3000")?,
            secure_cookies: read("CORG_SECURE_COOKIES", "false")?,
            photo_models: read("CORG_PHOTO_MODELS", "photo-models")?,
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
