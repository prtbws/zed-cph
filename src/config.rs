use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::models::{CompareMode, Language};

/// Toolchain command configuration for a language.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanguageToolchain {
    /// Optional compile command template (e.g., `g++ -std=c++17 -O2 {src} -o {bin}`).
    pub compile: Option<String>,
    /// Execution command template (e.g., `{bin}` or `python {src}`).
    pub run: String,
}

/// Global/workspace configuration for `zed-cph`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Default programming language used when creating solutions.
    pub default_language: Option<Language>,
    /// Ports to listen on for Competitive Companion HTTP POST requests.
    pub ports: Vec<u16>,
    /// Default output comparison mode.
    pub compare_mode: CompareMode,
    /// Editor command used to open generated solution files.
    pub editor_command: String,
    /// Per-language toolchain commands.
    pub toolchains: HashMap<Language, LanguageToolchain>,
    /// Optional custom starter templates per language.
    #[serde(default)]
    pub templates: HashMap<Language, String>,
}

impl Default for Config {
    fn default() -> Self {
        let mut toolchains = HashMap::new();
        toolchains.insert(
            Language::Cpp,
            LanguageToolchain {
                compile: Some("g++ -std=c++20 -O2 -Wall -Wextra {src} -o {bin}".to_string()),
                run: "{bin}".to_string(),
            },
        );
        toolchains.insert(
            Language::Python,
            LanguageToolchain {
                compile: None,
                run: if cfg!(windows) {
                    "python {src}".to_string()
                } else {
                    "python3 {src}".to_string()
                },
            },
        );
        toolchains.insert(
            Language::Java,
            LanguageToolchain {
                compile: Some("javac {src}".to_string()),
                run: "java -cp {dir} {class}".to_string(),
            },
        );
        toolchains.insert(
            Language::Rust,
            LanguageToolchain {
                compile: Some("rustc -O {src} -o {bin}".to_string()),
                run: "{bin}".to_string(),
            },
        );

        Self {
            default_language: None,
            ports: vec![27121],
            compare_mode: CompareMode::WhitespaceInsensitive,
            editor_command: "zed".to_string(),
            toolchains,
            templates: HashMap::new(),
        }
    }
}

impl Config {
    /// Returns the default global config file path (`~/.config/zed-cph/config.toml` or OS equivalent).
    pub fn global_config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("zed-cph").join("config.toml"))
    }

    /// Loads config from `path` if it exists, otherwise returns `Config::default()`.
    pub fn load_or_default(path: &Path) -> Result<Self> {
        if path.exists() {
            let content = std::fs::read_to_string(path)?;
            Ok(toml::from_str(&content)?)
        } else {
            Ok(Self::default())
        }
    }

    /// Saves config to `path`, creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        std::fs::write(path, content)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn config_roundtrip_save_and_load() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");

        let mut cfg = Config::default();
        cfg.default_language = Some(Language::Rust);
        cfg.ports = vec![27121, 10043];
        cfg.save(&path).unwrap();

        let loaded = Config::load_or_default(&path).unwrap();
        assert_eq!(loaded.default_language, Some(Language::Rust));
        assert_eq!(loaded.ports, vec![27121, 10043]);
    }
}
