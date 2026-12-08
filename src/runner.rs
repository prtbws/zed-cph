use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::config::Config;
use crate::error::{CphError, Result};
use crate::models::{CompareMode, Language, Problem, TestCase, TestResult, TestStatus};
use crate::storage;

/// Outcome of the compilation step.
#[derive(Debug, Clone)]
pub enum CompileOutcome {
    /// No compilation needed or compilation succeeded.
    Ready {
        /// Path to compiled binary (if applicable).
        binary_path: Option<PathBuf>,
    },
    /// Compilation failed with compiler diagnostics.
    Failed { stderr: String },
}

/// Normalizes `\r\n` to `\n` for cross-platform output comparison.
fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n")
}

/// Normalizes output for whitespace-insensitive comparison:
/// trims trailing spaces on each line and strips leading/trailing blank lines.
fn normalize_whitespace_insensitive(s: &str) -> String {
    let normalized = normalize_newlines(s);
    let lines: Vec<&str> = normalized.lines().map(|line| line.trim_end()).collect();
    let start = lines.iter().position(|l| !l.is_empty()).unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map(|i| i + 1)
        .unwrap_or(start);
    lines[start..end].join("\n")
}

/// Compares actual program output against expected output using `mode`.
pub fn compare_outputs(actual: &str, expected: &str, mode: CompareMode) -> bool {
    match mode {
        CompareMode::Exact => normalize_newlines(actual) == normalize_newlines(expected),
        CompareMode::WhitespaceInsensitive => {
            normalize_whitespace_insensitive(actual) == normalize_whitespace_insensitive(expected)
        }
    }
}

/// Expands a command template into `(program, args)` while preserving paths with spaces.
fn expand_command(
    template: &str,
    src: &Path,
    bin: &Path,
    dir: &Path,
    class_name: &str,
) -> Result<(String, Vec<String>)> {
    let src_str = src.to_string_lossy();
    let bin_str = bin.to_string_lossy();
    let dir_str = dir.to_string_lossy();

    let mut tokens = Vec::new();
    for raw_tok in template.split_whitespace() {
        let expanded = raw_tok
            .replace("{src}", &src_str)
            .replace("{bin}", &bin_str)
            .replace("{dir}", &dir_str)
            .replace("{class}", class_name);
        tokens.push(expanded);
    }

    if tokens.is_empty() {
        return Err(CphError::Config("Empty toolchain command template.".to_string()));
    }

    let program = tokens.remove(0);
    Ok((program, tokens))
}

/// Returns the build artifact path for compiled languages.
fn build_binary_path(workspace: &Path, source_file: &Path) -> PathBuf {
    let stem = source_file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("solution");
    let build_dir = storage::cph_dir(workspace).join("build");
    let ext = if cfg!(windows) { ".exe" } else { "" };
    build_dir.join(format!("{}{}", stem, ext))
}

/// Compiles `source_file` if the language toolchain defines a compile command.
pub async fn compile_solution(
    workspace: &Path,
    source_file: &Path,
    language: Language,
    config: &Config,
) -> Result<CompileOutcome> {
    let toolchain = config
        .toolchains
        .get(&language)
        .ok_or_else(|| CphError::Config(format!("No toolchain configured for {}", language)))?;

    let bin_path = build_binary_path(workspace, source_file);
    if let Some(parent) = bin_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let Some(ref compile_tpl) = toolchain.compile else {
        return Ok(CompileOutcome::Ready { binary_path: None });
    };

    let src_dir = source_file.parent().unwrap_or(workspace);
    let class_name = source_file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Main");

    let (program, args) = expand_command(compile_tpl, source_file, &bin_path, src_dir, class_name)?;

    let output = Command::new(&program)
        .args(&args)
        .output()
        .await
        .map_err(|e| CphError::Execution(format!("Failed to run compiler '{}': {}", program, e)))?;

    if output.status.success() {
        Ok(CompileOutcome::Ready {
            binary_path: Some(bin_path),
        })
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let combined = if stderr.trim().is_empty() {
            stdout
        } else {
            stderr
        };
        Ok(CompileOutcome::Failed { stderr: combined })
    }
}

/// Executes a single test case asynchronously with timeout enforcement.
pub async fn run_test_case(
    workspace: &Path,
    source_file: &Path,
    language: Language,
    binary_path: Option<&Path>,
    test_case: &TestCase,
    timeout_ms: u64,
    compare_mode: CompareMode,
    config: &Config,
) -> Result<TestResult> {
    let toolchain = config
        .toolchains
        .get(&language)
        .ok_or_else(|| CphError::Config(format!("No toolchain configured for {}", language)))?;

    let fallback_bin = build_binary_path(workspace, source_file);
    let bin_ref = binary_path.unwrap_or(&fallback_bin);
    let src_dir = source_file.parent().unwrap_or(workspace);
    let class_name = source_file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Main");

    let (program, args) = expand_command(&toolchain.run, source_file, bin_ref, src_dir, class_name)?;

    let mut child = Command::new(&program)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| CphError::Execution(format!("Failed to execute '{}': {}", program, e)))?;

    if let Some(mut stdin) = child.stdin.take() {
        // Ignore broken pipe in case the child exits before reading all input.
        let _ = stdin.write_all(test_case.input.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }

    let start = Instant::now();
    let timeout_dur = Duration::from_millis(timeout_ms.max(100));

    match tokio::time::timeout(timeout_dur, child.wait_with_output()).await {
        Ok(Ok(output)) => {
            let elapsed_ms = start.elapsed().as_millis() as u64;
            let actual_output = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

            let status = if !output.status.success() {
                TestStatus::RuntimeError
            } else if let Some(ref expected) = test_case.expected_output {
                if compare_outputs(&actual_output, expected, compare_mode) {
                    TestStatus::Pass
                } else {
                    TestStatus::Fail
                }
            } else {
                TestStatus::Pass
            };

            Ok(TestResult {
                test_id: test_case.id,
                status,
                actual_output,
                stderr,
                elapsed_ms,
            })
        }
        Ok(Err(e)) => Err(CphError::Execution(format!("Process wait error: {}", e))),
        Err(_) => {
            let elapsed_ms = start.elapsed().as_millis() as u64;
            Ok(TestResult {
                test_id: test_case.id,
                status: TestStatus::TimeLimitExceeded,
                actual_output: String::new(),
                stderr: format!("Exceeded time limit of {} ms", timeout_ms),
                elapsed_ms,
            })
        }
    }
}

/// Compiles once and runs all requested test cases for a problem.
pub async fn run_problem_tests(
    workspace: &Path,
    problem: &Problem,
    source_file: &Path,
    language: Language,
    only_test_id: Option<usize>,
    compare_mode: CompareMode,
    config: &Config,
) -> Result<(Option<String>, Vec<TestResult>)> {
    let selected_tests: Vec<&TestCase> = match only_test_id {
        Some(id) => problem.tests.iter().filter(|t| t.id == id).collect(),
        None => problem.tests.iter().collect(),
    };

    if selected_tests.is_empty() {
        return Ok((None, Vec::new()));
    }

    match compile_solution(workspace, source_file, language, config).await? {
        CompileOutcome::Failed { stderr } => {
            let results = selected_tests
                .iter()
                .map(|t| TestResult {
                    test_id: t.id,
                    status: TestStatus::CompilationError,
                    actual_output: String::new(),
                    stderr: stderr.clone(),
                    elapsed_ms: 0,
                })
                .collect();
            Ok((Some(stderr), results))
        }
        CompileOutcome::Ready { binary_path } => {
            let mut results = Vec::with_capacity(selected_tests.len());
            for tc in selected_tests {
                let res = run_test_case(
                    workspace,
                    source_file,
                    language,
                    binary_path.as_deref(),
                    tc,
                    problem.time_limit_ms,
                    compare_mode,
                    config,
                )
                .await?;
                results.push(res);
            }
            Ok((None, results))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TestCaseKind;
    use tempfile::tempdir;

    #[test]
    fn compare_modes_behave_correctly() {
        assert!(!compare_outputs("YES \n\n", "YES\n", CompareMode::Exact));
        assert!(compare_outputs("YES\r\n", "YES\n", CompareMode::Exact));
        assert!(compare_outputs(
            "YES \n\n",
            "YES\n",
            CompareMode::WhitespaceInsensitive
        ));
        assert!(!compare_outputs(
            "YES\nNO\n",
            "YES\n",
            CompareMode::WhitespaceInsensitive
        ));
    }

    #[tokio::test]
    async fn python_runner_handles_pass_fail_re_and_tle() {
        let dir = tempdir().unwrap();
        let cfg = Config::default();

        let src = dir.path().join("sol.py");
        std::fs::write(
            &src,
            r#"import sys, time
data = sys.stdin.read().strip()
if data == "ok":
    print("42 ")
elif data == "fail":
    print("99")
elif data == "err":
    raise RuntimeError("boom")
elif data == "tle":
    time.sleep(2)
"#,
        )
        .unwrap();

        let problem = Problem {
            id: "test".into(),
            name: "Test".into(),
            platform: "Local".into(),
            url: String::new(),
            time_limit_ms: 300,
            memory_limit_mb: 256,
            tests: vec![
                TestCase {
                    id: 1,
                    kind: TestCaseKind::Sample,
                    input: "ok".into(),
                    expected_output: Some("42\n".into()),
                },
                TestCase {
                    id: 2,
                    kind: TestCaseKind::Sample,
                    input: "fail".into(),
                    expected_output: Some("42\n".into()),
                },
                TestCase {
                    id: 3,
                    kind: TestCaseKind::Custom,
                    input: "err".into(),
                    expected_output: Some("42\n".into()),
                },
                TestCase {
                    id: 4,
                    kind: TestCaseKind::Custom,
                    input: "tle".into(),
                    expected_output: Some("42\n".into()),
                },
            ],
            language: Some(Language::Python),
            source_file: Some("sol.py".into()),
        };

        let (ce, results) = run_problem_tests(
            dir.path(),
            &problem,
            &src,
            Language::Python,
            None,
            CompareMode::WhitespaceInsensitive,
            &cfg,
        )
        .await
        .unwrap();

        assert!(ce.is_none());
        assert_eq!(results.len(), 4);
        assert_eq!(results[0].status, TestStatus::Pass);
        assert_eq!(results[1].status, TestStatus::Fail);
        assert_eq!(results[2].status, TestStatus::RuntimeError);
        assert!(results[2].stderr.contains("boom"));
        assert_eq!(results[3].status, TestStatus::TimeLimitExceeded);
    }
}
