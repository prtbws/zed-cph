use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::Config;
use crate::error::{CphError, Result};
use crate::models::{Language, Problem};
use crate::storage;

/// Returns the built-in starter template for a given language with placeholder tags.
pub fn default_template(language: Language) -> &'static str {
    match language {
        Language::Cpp => {
            r#"#include <bits/stdc++.h>
using namespace std;

using ll = long long;
using vi = vector<int>;
using vll = vector<ll>;

const int INF = 1e9;
const ll LINF = 1e18*2;
const int MOD = 1e9 + 7;
#define pb push_back
#define all(x) (x).begin(), (x).end()


/*
* Problem: {{PROBLEM_NAME}}
* Platform: {{PLATFORM}}
* URL: {{URL}}
* Time Limit: {{TIME_LIMIT}} ms | Memory Limit: {{MEMORY_LIMIT}} MB
*/

void solve() {

    //int n;
    //cin >> n;

    //vector<int> a(n);
    //for (int i = 0; i < n; i++) {
    //    cin >> a[i];
    //}

}

signed main() {
    ios::sync_with_stdio(false);
    cin.tie(nullptr);

    int t = 1;
    cin >> t;

    while (t--)
        solve();

    return 0;
}


/*
* Hey, I am using zed-cph!
* https://github.com/prtbws/zed-cph
*/
"#
        }
        Language::Python => {
            r#"# Problem: {{PROBLEM_NAME}}
# Platform: {{PLATFORM}}
# URL: {{URL}}
# Time Limit: {{TIME_LIMIT}} ms | Memory Limit: {{MEMORY_LIMIT}} MB

import sys
input = sys.stdin.readline

def solve() -> None:
    # n = int(input())
    # a = list(map(int, input().split()))


if __name__ == "__main__":
    t = int(input())
    for _ in range(t):
        solve()

# Hey, I am using zed-cph!
# https://github.com/prtbws/zed-cph
"#
        }
        Language::Java => {
            r#"
import java.util.*;
import java.io.*;

public class Main {

    /*
        * Problem: {{PROBLEM_NAME}}
        * Platform: {{PLATFORM}}
        * URL: {{URL}}
        * Time Limit: {{TIME_LIMIT}} ms | Memory Limit: {{MEMORY_LIMIT}} MB
        */

    static void solve(Scanner sc) {

        //int n = sc.nextInt();

        //int[] a = new int[n];
        //for (int i = 0; i < n; i++) {
        //    a[i] = sc.nextInt();
        //}

    }

    public static void main(String[] args) {
        Scanner sc = new Scanner(System.in);

        int t = 1;
        t = sc.nextInt();

        while (t-- > 0) {
            solve(sc);
        }

        sc.close();
    }
}

/*
* Hey, I am using zed-cph!
* https://github.com/prtbws/zed-cph
*/
"#
        }
        Language::Rust => {
            r#"
use std::io::{self, Read};

/*
* Problem: {{PROBLEM_NAME}}
* Platform: {{PLATFORM}}
* URL: {{URL}}
* Time Limit: {{TIME_LIMIT}} ms | Memory Limit: {{MEMORY_LIMIT}} MB
*/

fn solve() {

    //let n: usize = 0;

    //let mut a: Vec<i64> = Vec::new();

}

fn main() {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();

    let mut iter = input.split_whitespace();

    let t: usize = iter.next().unwrap().parse().unwrap();

    for _ in 0..t {
        solve();
    }
}

/*
* Hey, I am using zed-cph!
* https://github.com/prtbws/zed-cph
*/
"#
        }
    }
}

/// Converts a snake_case problem slug into a valid PascalCase Java class name.
pub fn to_java_class_name(slug: &str) -> String {
    let mut class_name = String::new();
    for part in slug.split('_').filter(|p| !p.is_empty()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            class_name.push(first.to_ascii_uppercase());
            for ch in chars {
                class_name.push(ch);
            }
        }
    }
    if class_name.is_empty() || !class_name.chars().next().unwrap().is_ascii_alphabetic() {
        format!("Solution{}", class_name)
    } else {
        class_name
    }
}

/// Computes the target source filename for a problem and language.
pub fn solution_filename(problem: &Problem, language: Language) -> String {
    match language {
        Language::Java => format!("{}.java", to_java_class_name(&problem.id)),
        _ => format!("{}.{}", problem.id, language.extension()),
    }
}

/// Fills in problem metadata placeholders in either a custom user template or the default template.
pub fn render_template(problem: &Problem, language: Language, config: &Config) -> String {
    let template = config
        .templates
        .get(&language)
        .map(String::as_str)
        .unwrap_or_else(|| default_template(language));

    let class_name = to_java_class_name(&problem.id);
    template
        .replace("{{PROBLEM_NAME}}", &problem.name)
        .replace("{{PLATFORM}}", &problem.platform)
        .replace("{{URL}}", &problem.url)
        .replace("{{TIME_LIMIT}}", &problem.time_limit_ms.to_string())
        .replace("{{MEMORY_LIMIT}}", &problem.memory_limit_mb.to_string())
        .replace("{{CLASS_NAME}}", &class_name)
}

/// Creates a new solution file from a template and links it to the problem in storage.
/// Refuses to overwrite an existing file unless `overwrite` is true.
pub fn generate_solution_file(
    workspace: &Path,
    problem: &mut Problem,
    language: Language,
    config: &Config,
    overwrite: bool,
) -> Result<PathBuf> {
    let filename = solution_filename(problem, language);
    let target_path = workspace.join(&filename);

    if target_path.exists() && !overwrite {
        return Err(CphError::FileExists(target_path));
    }

    if let Some(parent) = target_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let content = render_template(problem, language, config);
    std::fs::write(&target_path, content)?;

    problem.language = Some(language);
    problem.source_file = Some(filename);
    storage::save_problem(workspace, problem.clone())?;

    Ok(target_path)
}

/// Links an already-existing solution file on disk to the problem without modifying its contents.
pub fn link_existing_solution_file(
    workspace: &Path,
    problem: &mut Problem,
    language: Language,
) -> Result<PathBuf> {
    let filename = solution_filename(problem, language);
    let target_path = workspace.join(&filename);
    problem.language = Some(language);
    problem.source_file = Some(filename);
    storage::save_problem(workspace, problem.clone())?;
    Ok(target_path)
}

/// Spawns the configured editor (e.g. Zed) to open the given source file.
pub fn open_in_editor(editor_command: &str, file_path: &Path) -> Result<()> {
    Command::new(editor_command)
        .arg(file_path)
        .spawn()
        .map(|_| ())
        .map_err(|e| CphError::Execution(format!("Failed to launch '{}': {}", editor_command, e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_problem() -> Problem {
        Problem {
            id: "a_watermelon".to_string(),
            name: "A. Watermelon".to_string(),
            platform: "Codeforces".to_string(),
            url: "https://codeforces.com/problemset/problem/4/A".to_string(),
            time_limit_ms: 1000,
            memory_limit_mb: 64,
            tests: vec![],
            language: None,
            source_file: None,
        }
    }

    #[test]
    fn generates_cpp_file_and_prevents_accidental_overwrite() {
        let dir = tempdir().unwrap();
        let cfg = Config::default();
        let mut prob = sample_problem();

        let path =
            generate_solution_file(dir.path(), &mut prob, Language::Cpp, &cfg, false).unwrap();
        assert!(path.exists());
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            "a_watermelon.cpp"
        );

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("// Problem: A. Watermelon"));
        assert!(content.contains("#include <bits/stdc++.h>"));

        let err =
            generate_solution_file(dir.path(), &mut prob, Language::Cpp, &cfg, false).unwrap_err();
        assert!(matches!(err, CphError::FileExists(_)));
    }

    #[test]
    fn java_filename_matches_public_class_name() {
        let dir = tempdir().unwrap();
        let cfg = Config::default();
        let mut prob = sample_problem();

        let path =
            generate_solution_file(dir.path(), &mut prob, Language::Java, &cfg, false).unwrap();
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            "AWatermelon.java"
        );

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("public class AWatermelon"));
    }
}
