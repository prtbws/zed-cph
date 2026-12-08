use clap::{Parser, Subcommand};
use std::io::{self, Write};
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

use zed_cph::config::Config;
use zed_cph::error::{CphError, Result};
use zed_cph::models::{CompareMode, Language, Problem, TestStatus};
use zed_cph::{generator, runner, server, storage, ui};

#[derive(Debug, Parser)]
#[command(
    name = "zed-cph",
    version,
    about = "Open-source Competitive Programming Helper (CPH) for Zed Editor"
)]
struct Cli {
    /// Path to workspace directory (defaults to current working directory).
    #[arg(long, global = true)]
    workspace: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Start the Competitive Companion HTTP listener in the background/terminal.
    Serve {
        /// Override listening port (defaults to config ports, e.g. 27121).
        #[arg(short, long)]
        port: Option<u16>,
    },
    /// Open the interactive CPH test case manager TUI (designed for Zed's dock panel).
    Ui,
    /// Generate `.zed/tasks.json` and global Zed keybindings (`Alt+C`, `Alt+R`).
    InitZed {
        /// Skip adding `Alt+C` / `Alt+R` shortcuts to Zed's global `keymap.json`.
        #[arg(long)]
        no_keymap: bool,
    },
    /// Run test cases for a specific solution file.
    Run {
        /// Path to the solution source file.
        file: PathBuf,
        /// Optional 1-based test case ID to run (runs all if omitted).
        #[arg(short, long)]
        test: Option<usize>,
        /// Optional problem ID if not automatically linked to `file`.
        #[arg(short, long)]
        problem: Option<String>,
        /// Output comparison mode (`exact` or `whitespace`).
        #[arg(short, long)]
        compare: Option<String>,
    },
    /// Generate and open a solution file for an already-imported problem.
    New {
        /// Problem ID (slug) saved in `.cph/`.
        problem_id: String,
        /// Programming language (cpp, python, java, rust).
        #[arg(short, long)]
        lang: Option<Language>,
        /// Overwrite existing file if it already exists.
        #[arg(long)]
        overwrite: bool,
    },
    /// List all imported problems in the workspace.
    Problems,
    /// Manage sample and custom test cases for a problem.
    Tests {
        #[command(subcommand)]
        action: TestAction,
    },
    /// View or update configuration (default language, ports, comparison mode).
    Config {
        /// Set default language (cpp, python, java, rust).
        #[arg(long)]
        default_language: Option<Language>,
    },
}

#[derive(Debug, Subcommand)]
enum TestAction {
    /// List all sample and custom test cases for a problem.
    List { problem_id: String },
    /// Add a custom test case to a problem.
    Add {
        problem_id: String,
        #[arg(short, long)]
        input: String,
        #[arg(short, long)]
        expected: Option<String>,
    },
    /// Delete a test case by ID.
    Delete {
        problem_id: String,
        test_id: usize,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    let workspace = cli
        .workspace
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let config_path = Config::global_config_path()
        .unwrap_or_else(|| workspace.join(".cph").join("config.toml"));
    let mut config = Config::load_or_default(&config_path)?;

    match cli.command {
        Commands::Serve { port } => {
            let ports = port.map(|p| vec![p]).unwrap_or(config.ports.clone());
            let (addrs, mut rx) = server::start_listeners(&ports).await?;
            println!("Listening for Competitive Companion (workspace: {}):", workspace.display());
            for addr in addrs {
                println!("  -> http://{}", addr);
            }
            println!("Press Ctrl+C to stop.");

            loop {
                tokio::select! {
                    Some(payload) = rx.recv() => {
                        match storage::parse_companion_json(&payload.body) {
                            Ok(mut problem) => {
                                println!(
                                    "\n[port {}] New problem arrived: {} ({})",
                                    payload.port, problem.name, problem.platform
                                );
                                println!(
                                    "  Limits: {} ms | {} MB | Samples: {}",
                                    problem.time_limit_ms,
                                    problem.memory_limit_mb,
                                    problem.tests.len()
                                );

                                if let Err(err) = storage::upsert_imported_problem(&workspace, problem.clone()) {
                                    eprintln!("Failed to save problem: {}", err);
                                    continue;
                                }

                                let lang = match config.default_language {
                                    Some(l) => l,
                                    None => match prompt_language_selection() {
                                        Ok(l) => l,
                                        Err(e) => {
                                            eprintln!("Skipping file creation: {}", e);
                                            continue;
                                        }
                                    },
                                };

                                handle_create_and_open(&workspace, &mut problem, lang, &config, false);
                            }
                            Err(err) => {
                                eprintln!("[port {}] Failed to parse payload: {}", payload.port, err);
                            }
                        }
                    }
                    _ = tokio::signal::ctrl_c() => {
                        println!("\nShutting down zed-cph listener.");
                        break;
                    }
                }
            }
        }
        Commands::Ui => {
            ui::run_tui(workspace, config).await?;
        }
        Commands::InitZed { no_keymap } => {
            let path = ui::write_zed_tasks(&workspace)?;
            println!("Created Zed tasks configuration at {}", path.display());
            if !no_keymap {
                if let Some(km_path) = ui::zed_keymap_path() {
                    match ui::install_zed_keymap(&km_path)? {
                        ui::KeymapInstallOutcome::Created(p)
                        | ui::KeymapInstallOutcome::Updated(p) => {
                            println!(
                                "Added Zed shortcuts (Alt+C: Open CPH Panel, Alt+R: Run Active File) to {}",
                                p.display()
                            );
                        }
                        ui::KeymapInstallOutcome::AlreadyConfigured(p) => {
                            println!("Zed shortcuts already configured in {}", p.display());
                        }
                        ui::KeymapInstallOutcome::SkippedManual(p) => {
                            println!(
                                "Could not auto-merge {} (custom JSONC formatting). Add Alt+C / Alt+R manually from README.",
                                p.display()
                            );
                        }
                    }
                }
            }
        }
        Commands::Run {
            file,
            test,
            problem,
            compare,
        } => {
            let abs_file = if file.is_absolute() {
                file.clone()
            } else {
                workspace.join(&file)
            };

            let ext = abs_file
                .extension()
                .and_then(|e| e.to_str())
                .ok_or_else(|| CphError::UnsupportedLanguage("missing extension".to_string()))?;
            let language = Language::from_extension(ext)
                .ok_or_else(|| CphError::UnsupportedLanguage(ext.to_string()))?;

            let prob = if let Some(pid) = problem {
                storage::load_problem(&workspace, &pid)?
            } else {
                storage::find_problem_by_source(&workspace, &abs_file)?.ok_or_else(|| {
                    CphError::ProblemNotFound(format!(
                        "No problem linked to '{}'. Pass --problem <id> or import via Competitive Companion.",
                        abs_file.display()
                    ))
                })?
            };

            let mode = match compare.as_deref() {
                Some("exact") => CompareMode::Exact,
                Some("whitespace") => CompareMode::WhitespaceInsensitive,
                Some(other) => {
                    return Err(CphError::Config(format!(
                        "Unknown compare mode '{}'. Use 'exact' or 'whitespace'.",
                        other
                    )))
                }
                None => config.compare_mode,
            };

            println!("Running {} ({}) [{}]...", prob.name, language, prob.platform);
            let (compile_err, results) = runner::run_problem_tests(
                &workspace,
                &prob,
                &abs_file,
                language,
                test,
                mode,
                &config,
            )
            .await?;

            if let Some(ce) = compile_err {
                eprintln!("\n=== COMPILATION ERROR ===\n{}", ce.trim_end());
                std::process::exit(1);
            }

            let mut all_passed = true;
            for res in &results {
                let tc = prob.tests.iter().find(|t| t.id == res.test_id);
                println!(
                    "\nTest #{} — {} ({} ms)",
                    res.test_id, res.status, res.elapsed_ms
                );
                if res.status != TestStatus::Pass {
                    all_passed = false;
                    if let Some(t) = tc {
                        println!("  Input:\n{}", t.input.trim_end());
                        if let Some(ref exp) = t.expected_output {
                            println!("  Expected:\n{}", exp.trim_end());
                        }
                    }
                    if !res.actual_output.is_empty() {
                        println!("  Actual:\n{}", res.actual_output.trim_end());
                    }
                    if !res.stderr.trim().is_empty() {
                        println!("  Stderr:\n{}", res.stderr.trim_end());
                    }
                }
            }

            if !all_passed {
                std::process::exit(1);
            }
        }
        Commands::New {
            problem_id,
            lang,
            overwrite,
        } => {
            let mut problem = storage::load_problem(&workspace, &problem_id)?;
            let selected = match lang.or(config.default_language) {
                Some(l) => l,
                None => prompt_language_selection()?,
            };
            handle_create_and_open(&workspace, &mut problem, selected, &config, overwrite);
        }
        Commands::Problems => {
            let problems = storage::list_problems(&workspace)?;
            if problems.is_empty() {
                println!("No problems saved in {}.", storage::cph_dir(&workspace).display());
            } else {
                for p in problems {
                    println!(
                        "{:<24} | {:<12} | {} tests | {}",
                        p.id,
                        p.platform,
                        p.tests.len(),
                        p.name
                    );
                }
            }
        }
        Commands::Tests { action } => match action {
            TestAction::List { problem_id } => {
                let p = storage::load_problem(&workspace, &problem_id)?;
                println!("{} ({}) — {} ms | {} MB", p.name, p.platform, p.time_limit_ms, p.memory_limit_mb);
                for t in &p.tests {
                    println!("--- Test #{} ({:?}) ---", t.id, t.kind);
                    println!("Input:\n{}", t.input.trim_end());
                    if let Some(ref exp) = t.expected_output {
                        println!("Expected:\n{}", exp.trim_end());
                    }
                }
            }
            TestAction::Add {
                problem_id,
                input,
                expected,
            } => {
                let added = storage::add_custom_test(&workspace, &problem_id, input, expected)?;
                println!("Added custom test #{} to {}.", added.id, problem_id);
            }
            TestAction::Delete {
                problem_id,
                test_id,
            } => {
                storage::delete_test_case(&workspace, &problem_id, test_id)?;
                println!("Deleted test #{} from {}.", test_id, problem_id);
            }
        },
        Commands::Config { default_language } => {
            if let Some(lang) = default_language {
                config.default_language = Some(lang);
                config.save(&config_path)?;
                println!("Saved default language: {} ({})", lang, config_path.display());
            } else {
                println!("Config path: {}", config_path.display());
                println!("Default language: {:?}", config.default_language);
                println!("Listening ports: {:?}", config.ports);
                println!("Compare mode: {:?}", config.compare_mode);
                println!("Editor command: {}", config.editor_command);
            }
        }
    }

    Ok(())
}

fn prompt_language_selection() -> Result<Language> {
    println!("Select language:");
    println!("  1) C++");
    println!("  2) Python");
    println!("  3) Java");
    println!("  4) Rust");
    print!("Choice [1-4 or name]: ");
    io::stdout().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    match input.trim() {
        "1" => Ok(Language::Cpp),
        "2" => Ok(Language::Python),
        "3" => Ok(Language::Java),
        "4" => Ok(Language::Rust),
        other => other.parse::<Language>(),
    }
}

fn handle_create_and_open(
    workspace: &std::path::Path,
    problem: &mut Problem,
    lang: Language,
    config: &Config,
    overwrite: bool,
) {
    match generator::generate_solution_file(workspace, problem, lang, config, overwrite) {
        Ok(path) => {
            println!("Created {} ({})", path.display(), lang);
            if let Err(e) = generator::open_in_editor(&config.editor_command, &path) {
                eprintln!("Note: could not auto-open in Zed: {}", e);
            }
        }
        Err(CphError::FileExists(existing_path)) => {
            println!("File already exists: {}", existing_path.display());
            print!("Choose action: [o]pen existing, [r]eplace, [s]kip (default: o): ");
            let _ = io::stdout().flush();
            let mut ans = String::new();
            let _ = io::stdin().read_line(&mut ans);
            match ans.trim().to_ascii_lowercase().as_str() {
                "r" | "replace" => {
                    match generator::generate_solution_file(workspace, problem, lang, config, true)
                    {
                        Ok(path) => {
                            println!("Replaced {}", path.display());
                            let _ = generator::open_in_editor(&config.editor_command, &path);
                        }
                        Err(e) => eprintln!("Failed to replace file: {}", e),
                    }
                }
                "s" | "skip" => println!("Skipped."),
                _ => {
                    let _ = generator::link_existing_solution_file(workspace, problem, lang);
                    if let Err(e) =
                        generator::open_in_editor(&config.editor_command, &existing_path)
                    {
                        eprintln!("Note: could not auto-open in Zed: {}", e);
                    }
                }
            }
        }
        Err(e) => eprintln!("Failed to generate solution file: {}", e),
    }
}
