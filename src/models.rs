use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

use crate::error::CphError;

/// Supported programming languages for problem templates and test execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Cpp,
    Python,
    Java,
    Rust,
}

impl Language {
    /// Returns all supported languages in display order.
    pub fn all() -> &'static [Language] {
        &[
            Language::Cpp,
            Language::Python,
            Language::Java,
            Language::Rust,
        ]
    }

    /// Returns the file extension (without dot) for this language.
    pub fn extension(&self) -> &'static str {
        match self {
            Language::Cpp => "cpp",
            Language::Python => "py",
            Language::Java => "java",
            Language::Rust => "rs",
        }
    }

    /// Returns the human-readable name for UI menus.
    pub fn display_name(&self) -> &'static str {
        match self {
            Language::Cpp => "C++",
            Language::Python => "Python",
            Language::Java => "Java",
            Language::Rust => "Rust",
        }
    }

    /// Infers a language from a file extension (e.g. ".cpp" or "py").
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "cpp" | "cc" | "cxx" | "c++" => Some(Language::Cpp),
            "py" => Some(Language::Python),
            "java" => Some(Language::Java),
            "rs" => Some(Language::Rust),
            _ => None,
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

impl FromStr for Language {
    type Err = CphError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cpp" | "c++" => Ok(Language::Cpp),
            "py" | "python" | "python3" => Ok(Language::Python),
            "java" => Ok(Language::Java),
            "rs" | "rust" => Ok(Language::Rust),
            _ => Err(CphError::UnsupportedLanguage(s.to_string())),
        }
    }
}

/// Controls how actual program output is compared against expected output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompareMode {
    /// Byte-for-byte match (normalized only for `\r\n`).
    Exact,
    /// Ignores differences in whitespace tokens and trailing blank lines.
    #[default]
    WhitespaceInsensitive,
}

/// Distinguishes parsed sample tests from user-added custom tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestCaseKind {
    Sample,
    Custom,
}

/// A single test case belonging to a problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestCase {
    pub id: usize,
    pub kind: TestCaseKind,
    pub input: String,
    #[serde(default)]
    pub expected_output: Option<String>,
}

/// Outcome of running a single test case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TestStatus {
    Pass,
    Fail,
    CompilationError,
    RuntimeError,
    TimeLimitExceeded,
    #[default]
    NotRun,
}

impl fmt::Display for TestStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            TestStatus::Pass => "PASS",
            TestStatus::Fail => "FAIL",
            TestStatus::CompilationError => "COMPILATION ERROR",
            TestStatus::RuntimeError => "RUNTIME ERROR",
            TestStatus::TimeLimitExceeded => "TIME LIMIT EXCEEDED",
            TestStatus::NotRun => "NOT RUN",
        };
        f.write_str(label)
    }
}

/// Captured result and timing for a single test execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestResult {
    pub test_id: usize,
    pub status: TestStatus,
    pub actual_output: String,
    pub stderr: String,
    pub elapsed_ms: u64,
}

/// Full metadata, test cases, and source file link for a competitive programming problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub url: String,
    pub time_limit_ms: u64,
    pub memory_limit_mb: u64,
    pub tests: Vec<TestCase>,
    #[serde(default)]
    pub language: Option<Language>,
    #[serde(default)]
    pub source_file: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_parsing_and_extensions() {
        assert_eq!("cpp".parse::<Language>().unwrap(), Language::Cpp);
        assert_eq!("c++".parse::<Language>().unwrap(), Language::Cpp);
        assert_eq!("python3".parse::<Language>().unwrap(), Language::Python);
        assert_eq!("java".parse::<Language>().unwrap(), Language::Java);
        assert_eq!("rust".parse::<Language>().unwrap(), Language::Rust);
        assert!("brainfuck".parse::<Language>().is_err());

        assert_eq!(Language::from_extension(".cpp"), Some(Language::Cpp));
        assert_eq!(Language::from_extension("py"), Some(Language::Python));
        assert_eq!(Language::from_extension("java"), Some(Language::Java));
        assert_eq!(Language::from_extension("rs"), Some(Language::Rust));
        assert_eq!(Language::from_extension("txt"), None);
    }
}
