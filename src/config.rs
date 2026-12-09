use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::models::{CompareMode, Language};

/// Compile and run command templates for a single programming language.
/// Placeholders like `{src}`, `{bin}`, `{dir}`, and `{class}` are expanded at runtime.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanguageToolchain {
    pub compile: Option<String>,
    pub run: String,
}

/// Global user configuration stored in `config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub default_language: Option<Language>,
    pub ports: Vec<u16>,
    pub compare_mode: CompareMode,
    pub editor_command: String,
    pub toolchains: HashMap<Language, LanguageToolchain>,
    #[serde(default)]
    pub templates: HashMap<Language, String>,
}

impl Default for Config {
    /// Builds default toolchains (C++, Python, Java, Rust) and listener/editor settings.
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
    /// Returns the OS-specific path to `zed-cph/config.toml`.
    pub fn global_config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("zed-cph").join("config.toml"))
    }

    /// Loads config from disk if it exists, otherwise falls back to defaults.
    pub fn load_or_default(path: &Path) -> Result<Self> {
        if path.exists() {
            let content = std::fs::read_to_string(path)?;
            Ok(toml::from_str(&content)?)
        } else {
            Ok(Self::default())
        }
    }

    /// Serializes and writes the config to disk, creating parent directories if needed.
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
