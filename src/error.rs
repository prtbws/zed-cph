use std::path::PathBuf;
use thiserror::Error;

/// Unified error type used across all modules in zed-cph.
#[derive(Debug, Error)]
pub enum CphError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TOML deserialization error: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("TOML serialization error: {0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("File already exists and will not be overwritten without permission: {0}")]
    FileExists(PathBuf),

    #[error("Unsupported language: {0}")]
    UnsupportedLanguage(String),

    #[error("Problem not found: {0}")]
    ProblemNotFound(String),

    #[error("Execution error: {0}")]
    Execution(String),
}

/// Convenience Result alias using `CphError`.
pub type Result<T> = std::result::Result<T, CphError>;
