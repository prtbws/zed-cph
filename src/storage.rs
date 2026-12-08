use serde::Deserialize;
use std::path::{Path, PathBuf};

use crate::error::{CphError, Result};
use crate::models::{Problem, TestCase, TestCaseKind};

/// Directory name inside a workspace where CPH stores problem & test case JSON files.
pub const CPH_DIR: &str = ".cph";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompanionTest {
    input: String,
    output: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompanionPayload {
    name: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    url: String,
    #[serde(default = "default_memory_limit")]
    memory_limit: u64,
    #[serde(default = "default_time_limit")]
    time_limit: u64,
    #[serde(default)]
    tests: Vec<CompanionTest>,
}

fn default_memory_limit() -> u64 {
    256
}

fn default_time_limit() -> u64 {
    2000
}

/// Converts a problem name into a clean, cross-platform, filesystem-safe slug.
pub fn slugify_problem_name(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut prev_underscore = false;

    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !slug.is_empty() {
            slug.push('_');
            prev_underscore = true;
        }
    }

    let trimmed = slug.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "problem".to_string()
    } else {
        trimmed
    }
}

/// Extracts a concise platform name from Competitive Companion's `group` or `url`.
pub fn extract_platform(group: &str, url: &str) -> String {
    let trimmed = group.trim();
    if !trimmed.is_empty() {
        if let Some((platform, _)) = trimmed.split_once(" - ") {
            let p = platform.trim();
            if !p.is_empty() {
                return p.to_string();
            }
        }
        return trimmed.to_string();
    }

    // Fallback to host from URL
    if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    {
        if let Some(host) = rest.split('/').next() {
            let clean = host.strip_prefix("www.").unwrap_or(host);
            if !clean.is_empty() {
                return clean.to_string();
            }
        }
    }

    "Unknown".to_string()
}

/// Parses a raw Competitive Companion JSON string into a `Problem`.
pub fn parse_companion_json(json_str: &str) -> Result<Problem> {
    let payload: CompanionPayload = serde_json::from_str(json_str)?;
    let id = slugify_problem_name(&payload.name);
    let platform = extract_platform(&payload.group, &payload.url);

    let tests = payload
        .tests
        .into_iter()
        .enumerate()
        .map(|(idx, t)| TestCase {
            id: idx + 1,
            kind: TestCaseKind::Sample,
            input: t.input,
            expected_output: Some(t.output),
        })
        .collect();

    Ok(Problem {
        id,
        name: payload.name,
        platform,
        url: payload.url,
        time_limit_ms: payload.time_limit,
        memory_limit_mb: payload.memory_limit,
        tests,
        language: None,
        source_file: None,
    })
}

/// Returns the `.cph` directory path for a workspace.
pub fn cph_dir(workspace: &Path) -> PathBuf {
    workspace.join(CPH_DIR)
}

/// Returns the JSON file path for a given problem ID.
pub fn problem_file_path(workspace: &Path, problem_id: &str) -> PathBuf {
    cph_dir(workspace).join(format!("{}.json", problem_id))
}

/// Saves a problem directly to `<workspace>/.cph/<id>.json`.
pub fn save_problem(workspace: &Path, problem: Problem) -> Result<PathBuf> {
    let dir = cph_dir(workspace);
    std::fs::create_dir_all(&dir)?;

    let path = problem_file_path(workspace, &problem.id);
    let json = serde_json::to_string_pretty(&problem)?;
    std::fs::write(&path, json)?;
    Ok(path)
}

/// Saves a newly imported problem from Competitive Companion to `<workspace>/.cph/<id>.json`.
///
/// If a file for the same problem ID already exists, existing custom test cases
/// and `language`/`source_file` associations are preserved.
pub fn upsert_imported_problem(workspace: &Path, mut problem: Problem) -> Result<PathBuf> {
    let path = problem_file_path(workspace, &problem.id);
    if path.exists() {
        if let Ok(existing) = load_problem(workspace, &problem.id) {
            if problem.language.is_none() {
                problem.language = existing.language;
            }
            if problem.source_file.is_none() {
                problem.source_file = existing.source_file;
            }
            let mut next_id = problem.tests.iter().map(|t| t.id).max().unwrap_or(0) + 1;
            for mut custom in existing
                .tests
                .into_iter()
                .filter(|t| t.kind == TestCaseKind::Custom)
            {
                custom.id = next_id;
                next_id += 1;
                problem.tests.push(custom);
            }
        }
    }

    save_problem(workspace, problem)
}

/// Loads a problem by ID from `<workspace>/.cph/<id>.json`.
pub fn load_problem(workspace: &Path, problem_id: &str) -> Result<Problem> {
    let path = problem_file_path(workspace, problem_id);
    if !path.exists() {
        return Err(CphError::ProblemNotFound(problem_id.to_string()));
    }
    let content = std::fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&content)?)
}

/// Lists all saved problems in `<workspace>/.cph/`, sorted by problem ID.
pub fn list_problems(workspace: &Path) -> Result<Vec<Problem>> {
    let dir = cph_dir(workspace);
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut problems = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            let content = std::fs::read_to_string(&path)?;
            if let Ok(problem) = serde_json::from_str::<Problem>(&content) {
                problems.push(problem);
            }
        }
    }
    problems.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(problems)
}

/// Finds a saved problem whose `source_file` matches the given path.
pub fn find_problem_by_source(workspace: &Path, source_path: &Path) -> Result<Option<Problem>> {
    let target_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string());
    let target_canon = std::fs::canonicalize(source_path).ok();

    for problem in list_problems(workspace)? {
        if let Some(ref saved_src) = problem.source_file {
            let saved_path = Path::new(saved_src);
            if saved_path == source_path {
                return Ok(Some(problem));
            }
            if let (Some(ref tc), Ok(sc)) = (&target_canon, std::fs::canonicalize(workspace.join(saved_path))) {
                if tc == &sc {
                    return Ok(Some(problem));
                }
            }
            if target_name.as_deref() == saved_path.file_name().and_then(|n| n.to_str()) {
                return Ok(Some(problem));
            }
        }
    }
    Ok(None)
}

/// Returns all test cases of the specified kind (`Sample` or `Custom`).
pub fn tests_by_kind(problem: &Problem, kind: TestCaseKind) -> Vec<&TestCase> {
    problem.tests.iter().filter(|t| t.kind == kind).collect()
}

/// Adds a new custom test case to a saved problem and persists it.
pub fn add_custom_test(
    workspace: &Path,
    problem_id: &str,
    input: String,
    expected_output: Option<String>,
) -> Result<TestCase> {
    let mut problem = load_problem(workspace, problem_id)?;
    let next_id = problem.tests.iter().map(|t| t.id).max().unwrap_or(0) + 1;
    let test = TestCase {
        id: next_id,
        kind: TestCaseKind::Custom,
        input,
        expected_output,
    };
    problem.tests.push(test.clone());
    save_problem(workspace, problem)?;
    Ok(test)
}

/// Edits an existing test case's input and/or expected output and persists it.
pub fn edit_test_case(
    workspace: &Path,
    problem_id: &str,
    test_id: usize,
    input: Option<String>,
    expected_output: Option<Option<String>>,
) -> Result<TestCase> {
    let mut problem = load_problem(workspace, problem_id)?;
    let test = problem
        .tests
        .iter_mut()
        .find(|t| t.id == test_id)
        .ok_or_else(|| {
            CphError::ProblemNotFound(format!("test #{} in problem {}", test_id, problem_id))
        })?;

    if let Some(new_input) = input {
        test.input = new_input;
    }
    if let Some(new_expected) = expected_output {
        test.expected_output = new_expected;
    }

    let updated = test.clone();
    save_problem(workspace, problem)?;
    Ok(updated)
}

/// Deletes a test case by ID from a saved problem and persists the change.
pub fn delete_test_case(workspace: &Path, problem_id: &str, test_id: usize) -> Result<()> {
    let mut problem = load_problem(workspace, problem_id)?;
    let before = problem.tests.len();
    problem.tests.retain(|t| t.id != test_id);
    if problem.tests.len() == before {
        return Err(CphError::ProblemNotFound(format!(
            "test #{} in problem {}",
            test_id, problem_id
        )));
    }
    save_problem(workspace, problem)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_competitive_companion_payload() {
        let raw = r#"{
            "name": "G. Greed",
            "group": "Codeforces - Codeforces Round #479 (Div. 3)",
            "url": "https://codeforces.com/contest/977/problem/G",
            "memoryLimit": 256,
            "timeLimit": 2000,
            "tests": [
                { "input": "4 3\n1 2 3 4\n", "output": "YES\n" },
                { "input": "3 1\n2 3 5\n", "output": "NO\n" }
            ]
        }"#;

        let problem = parse_companion_json(raw).unwrap();
        assert_eq!(problem.id, "g_greed");
        assert_eq!(problem.name, "G. Greed");
        assert_eq!(problem.platform, "Codeforces");
        assert_eq!(problem.time_limit_ms, 2000);
        assert_eq!(problem.memory_limit_mb, 256);
        assert_eq!(problem.tests.len(), 2);
        assert_eq!(problem.tests[0].id, 1);
        assert_eq!(problem.tests[0].kind, TestCaseKind::Sample);
        assert_eq!(problem.tests[1].expected_output.as_deref(), Some("NO\n"));
    }

    #[test]
    fn saves_loads_and_preserves_custom_tests_on_refetch() {
        let dir = tempdir().unwrap();
        let raw = r#"{
            "name": "A. Watermelon",
            "group": "Codeforces - Beta Round 4",
            "url": "https://codeforces.com/problemset/problem/4/A",
            "memoryLimit": 64,
            "timeLimit": 1000,
            "tests": [{ "input": "8\n", "output": "YES\n" }]
        }"#;

        let mut p1 = parse_companion_json(raw).unwrap();
        p1.tests.push(TestCase {
            id: 2,
            kind: TestCaseKind::Custom,
            input: "2\n".to_string(),
            expected_output: Some("NO\n".to_string()),
        });
        save_problem(dir.path(), p1).unwrap();

        // Re-fetch from browser (only sample test in payload)
        let p2 = parse_companion_json(raw).unwrap();
        upsert_imported_problem(dir.path(), p2).unwrap();

        let loaded = load_problem(dir.path(), "a_watermelon").unwrap();
        assert_eq!(loaded.tests.len(), 2);
        assert_eq!(loaded.tests[0].kind, TestCaseKind::Sample);
        assert_eq!(loaded.tests[1].kind, TestCaseKind::Custom);
        assert_eq!(loaded.tests[1].input, "2\n");
    }

    #[test]
    fn custom_test_crud_persists() {
        let dir = tempdir().unwrap();
        let raw = r#"{
            "name": "B. Drinks",
            "group": "Codeforces",
            "url": "https://codeforces.com/problemset/problem/200/B",
            "tests": [{ "input": "3\n50 50 100\n", "output": "66.666667\n" }]
        }"#;
        let prob = parse_companion_json(raw).unwrap();
        save_problem(dir.path(), prob).unwrap();

        let added = add_custom_test(dir.path(), "b_drinks", "1\n100\n".into(), Some("100\n".into())).unwrap();
        assert_eq!(added.id, 2);
        assert_eq!(added.kind, TestCaseKind::Custom);

        let edited = edit_test_case(
            dir.path(),
            "b_drinks",
            2,
            Some("1\n0\n".into()),
            Some(None),
        )
        .unwrap();
        assert_eq!(edited.input, "1\n0\n");
        assert_eq!(edited.expected_output, None);

        delete_test_case(dir.path(), "b_drinks", 2).unwrap();
        let reloaded = load_problem(dir.path(), "b_drinks").unwrap();
        assert_eq!(tests_by_kind(&reloaded, TestCaseKind::Sample).len(), 1);
        assert_eq!(tests_by_kind(&reloaded, TestCaseKind::Custom).len(), 0);
    }
}
