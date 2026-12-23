use std::env;
use std::path::PathBuf;
use thiserror::Error;

/// Runtime configuration loaded from environment variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub database_path: PathBuf,
    /// Only files under this folder can be ingested (protects the rest of the server's disk).
    pub ingest_root: PathBuf,
    pub max_file_size_bytes: usize,
    pub chunk_size: usize,
    pub chunk_overlap: usize,
    pub default_top_k: usize,
    pub max_top_k: usize,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("invalid value for {key}: {value:?} ({reason})")]
    InvalidValue {
        key: &'static str,
        value: String,
        reason: String,
    },
    #[error("invalid configuration: {0}")]
    Validation(String),
}

impl Default for Config {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 8080,
            database_path: PathBuf::from("./docsearch.db"),
            ingest_root: PathBuf::from("./sample_docs"),
            max_file_size_bytes: 1_048_576, // 1 MiB
            chunk_size: 500,
            chunk_overlap: 100,
            default_top_k: 5,
            max_top_k: 50,
        }
    }
}

impl Config {
    /// Load configuration from process environment variables.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| env::var(key).ok())
    }

    /// Load configuration using a custom lookup function.
    /// Keeping lookup injectable lets unit tests verify config parsing in parallel
    /// without mutating process-global environment variables.
    pub fn from_lookup<F>(lookup: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let defaults = Self::default();

        let host = lookup("HOST")
            .filter(|v| !v.trim().is_empty())
            .unwrap_or(defaults.host);
        let port = parse_or_default(&lookup, "PORT", defaults.port)?;
        let database_path = lookup("DATABASE_PATH")
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or(defaults.database_path);
        let ingest_root = lookup("INGEST_ROOT")
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or(defaults.ingest_root);
        let max_file_size_bytes =
            parse_or_default(&lookup, "MAX_FILE_SIZE_BYTES", defaults.max_file_size_bytes)?;
        let chunk_size = parse_or_default(&lookup, "CHUNK_SIZE", defaults.chunk_size)?;
        let chunk_overlap = parse_or_default(&lookup, "CHUNK_OVERLAP", defaults.chunk_overlap)?;
        let default_top_k = parse_or_default(&lookup, "DEFAULT_TOP_K", defaults.default_top_k)?;
        let max_top_k = parse_or_default(&lookup, "MAX_TOP_K", defaults.max_top_k)?;

        let config = Self {
            host,
            port,
            database_path,
            ingest_root,
            max_file_size_bytes,
            chunk_size,
            chunk_overlap,
            default_top_k,
            max_top_k,
        };

        config.validate()?;
        Ok(config)
    }

    pub fn bind_address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.max_file_size_bytes == 0 {
            return Err(ConfigError::Validation(
                "MAX_FILE_SIZE_BYTES must be greater than 0".to_string(),
            ));
        }
        if self.chunk_size == 0 {
            return Err(ConfigError::Validation(
                "CHUNK_SIZE must be greater than 0".to_string(),
            ));
        }
        if self.chunk_overlap >= self.chunk_size {
            return Err(ConfigError::Validation(
                "CHUNK_OVERLAP must be strictly smaller than CHUNK_SIZE".to_string(),
            ));
        }
        if self.default_top_k == 0 || self.max_top_k == 0 {
            return Err(ConfigError::Validation(
                "DEFAULT_TOP_K and MAX_TOP_K must be greater than 0".to_string(),
            ));
        }
        if self.default_top_k > self.max_top_k {
            return Err(ConfigError::Validation(
                "DEFAULT_TOP_K must not exceed MAX_TOP_K".to_string(),
            ));
        }
        Ok(())
    }
}

fn parse_or_default<T, F>(lookup: &F, key: &'static str, default: T) -> Result<T, ConfigError>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
    F: Fn(&str) -> Option<String>,
{
    match lookup(key) {
        None => Ok(default),
        Some(raw) if raw.trim().is_empty() => Ok(default),
        Some(raw) => raw.trim().parse::<T>().map_err(|err| ConfigError::InvalidValue {
            key,
            value: raw,
            reason: err.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn loads_defaults_when_env_is_empty() {
        let cfg = Config::from_lookup(|_| None).expect("default config should be valid");
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.bind_address(), "127.0.0.1:8080");
    }

    #[test]
    fn parses_custom_values() {
        let lookup = lookup_from(&[
            ("HOST", "0.0.0.0"),
            ("PORT", "9090"),
            ("DATABASE_PATH", "/tmp/test.db"),
            ("CHUNK_SIZE", "400"),
            ("CHUNK_OVERLAP", "50"),
        ]);

        let cfg = Config::from_lookup(lookup).expect("custom config should parse");
        assert_eq!(cfg.bind_address(), "0.0.0.0:9090");
        assert_eq!(cfg.database_path, PathBuf::from("/tmp/test.db"));
        assert_eq!(cfg.chunk_size, 400);
        assert_eq!(cfg.chunk_overlap, 50);
    }

    #[test]
    fn rejects_invalid_port() {
        let err = Config::from_lookup(lookup_from(&[("PORT", "not_a_number")])).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidValue { key: "PORT", .. }));
    }

    #[test]
    fn rejects_overlap_equal_to_or_larger_than_chunk_size() {
        let err = Config::from_lookup(lookup_from(&[
            ("CHUNK_SIZE", "200"),
            ("CHUNK_OVERLAP", "200"),
        ]))
        .unwrap_err();
        assert!(matches!(err, ConfigError::Validation(_)));
    }
}
