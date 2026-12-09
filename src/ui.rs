use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap,
};
use ratatui::{Frame, Terminal};
use tokio::sync::mpsc;

use crate::config::Config;
use crate::error::{CphError, Result};
use crate::models::{CompareMode, Language, Problem, TestCaseKind, TestResult, TestStatus};
use crate::{generator, runner, server, storage};

/// Tracks which input field is currently focused inside the custom test editor modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorField {
    Input,
    Expected,
    SaveButton,
}

/// Active popup modal state (or `None` when viewing the main dashboard).
#[derive(Debug, Clone)]
enum ModalState {
    None,
    LanguagePicker {
        problem: Problem,
    },
    FileExistsPrompt {
        problem: Problem,
        language: Language,
        existing_path: PathBuf,
    },
    ProblemSwitcher {
        problems: Vec<Problem>,
        selected: usize,
    },
    TestEditor {
        editing_test_id: Option<usize>,
        input: String,
        expected: String,
        focus: EditorField,
    },
    Help,
}

/// Messages sent from background test-runner tasks back to the TUI event loop.
enum WorkerEvent {
    RunFinished {
        problem_id: String,
        compile_error: Option<String>,
        results: Vec<TestResult>,
    },
    RunError {
        message: String,
    },
}

/// Holds all runtime state for the interactive terminal UI.
struct AppState {
    workspace: PathBuf,
    config: Config,
    problems: Vec<Problem>,
    active_problem: Option<Problem>,
    selected_test_idx: usize,
    results: HashMap<usize, TestResult>,
    running: bool,
    compare_mode: CompareMode,
    status_message: String,
    listening_info: String,
    modal: ModalState,
}

impl AppState {
    /// Initializes TUI state by loading saved problems and user preferences.
    fn new(workspace: PathBuf, config: Config, listening_info: String) -> Result<Self> {
        let problems = storage::list_problems(&workspace)?;
        let active_problem = problems.first().cloned();
        let compare_mode = config.compare_mode;

        Ok(Self {
            workspace,
            config,
            problems,
            active_problem,
            selected_test_idx: 0,
            results: HashMap::new(),
            running: false,
            compare_mode,
            status_message: "Ready. Waiting for Competitive Companion or select a problem (p)."
                .to_string(),
            listening_info,
            modal: ModalState::None,
        })
    }

    /// Refreshes the problem list from `.cph/` and optionally selects a specific problem ID.
    fn reload_problems(&mut self, select_id: Option<&str>) {
        if let Ok(list) = storage::list_problems(&self.workspace) {
            self.problems = list;
            if let Some(id) = select_id {
                if let Some(found) = self.problems.iter().find(|p| p.id == id) {
                    self.active_problem = Some(found.clone());
                    self.selected_test_idx = 0;
                    self.results.clear();
                }
            } else if let Some(ref active) = self.active_problem {
                if let Some(updated) = self.problems.iter().find(|p| p.id == active.id) {
                    self.active_problem = Some(updated.clone());
                }
            }
        }
    }

    /// Returns the ID of the currently highlighted test case, if any.
    fn selected_test_id(&self) -> Option<usize> {
        self.active_problem
            .as_ref()
            .and_then(|p| p.tests.get(self.selected_test_idx))
            .map(|t| t.id)
    }
}

/// Starts the Competitive Companion HTTP listener and launches the full-screen Ratatui TUI.
pub async fn run_tui(workspace: PathBuf, config: Config) -> Result<()> {
    let (bound_addrs, mut companion_rx) = match server::start_listeners(&config.ports).await {
        Ok((addrs, rx)) => (addrs, Some(rx)),
        Err(_e) => (Vec::new(), None),
    };

    let listening_info = if bound_addrs.is_empty() {
        format!(
            "Listener unavailable (ports {:?} may be in use)",
            config.ports
        )
    } else {
        let ports: Vec<String> = bound_addrs.iter().map(|a| a.to_string()).collect();
        format!("Listening: {}", ports.join(", "))
    };

    let mut app = AppState::new(workspace, config, listening_info)?;
    let (worker_tx, mut worker_rx) = mpsc::channel::<WorkerEvent>(16);

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let run_result = run_event_loop(
        &mut terminal,
        &mut app,
        &mut companion_rx,
        &worker_tx,
        &mut worker_rx,
    )
    .await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    run_result
}

/// Main UI loop: redraws the screen, processes background test results, imports incoming problems, and handles keyboard input.
async fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut AppState,
    companion_rx: &mut Option<mpsc::Receiver<server::IncomingPayload>>,
    worker_tx: &mpsc::Sender<WorkerEvent>,
    worker_rx: &mut mpsc::Receiver<WorkerEvent>,
) -> Result<()> {
    loop {
        terminal.draw(|f| draw_ui(f, app))?;

        while let Ok(ev) = worker_rx.try_recv() {
            app.running = false;
            match ev {
                WorkerEvent::RunFinished {
                    problem_id,
                    compile_error,
                    results,
                } => {
                    if app.active_problem.as_ref().map(|p| p.id.as_str()) == Some(&problem_id) {
                        for r in results {
                            app.results.insert(r.test_id, r);
                        }
                        if compile_error.is_some() {
                            app.status_message = "Compilation failed.".to_string();
                        } else {
                            let passed = app
                                .results
                                .values()
                                .filter(|r| r.status == TestStatus::Pass)
                                .count();
                            let total = app.results.len();
                            app.status_message =
                                format!("Run complete: {}/{} passed.", passed, total);
                        }
                    }
                }
                WorkerEvent::RunError { message } => {
                    app.status_message = format!("Run error: {}", message);
                }
            }
        }

        if let Some(ref mut rx) = companion_rx {
            while let Ok(payload) = rx.try_recv() {
                match storage::parse_companion_json(&payload.body) {
                    Ok(mut problem) => {
                        if let Err(e) =
                            storage::upsert_imported_problem(&app.workspace, problem.clone())
                        {
                            app.status_message = format!("Failed to save problem: {}", e);
                            continue;
                        }
                        app.reload_problems(Some(&problem.id));
                        if let Some(lang) = app.config.default_language {
                            create_or_prompt_existing(app, &mut problem, lang, false);
                        } else {
                            app.status_message = format!(
                                "New problem arrived: {}. Select a language.",
                                problem.name
                            );
                            app.modal = ModalState::LanguagePicker { problem };
                        }
                    }
                    Err(e) => {
                        app.status_message =
                            format!("Invalid Competitive Companion payload: {}", e);
                    }
                }
            }
        }

        if event::poll(Duration::from_millis(50))? {
            if let Event::Key(key) = event::read()? {
                if handle_key_event(app, key, worker_tx)? {
                    break;
                }
            }
        }
    }

    Ok(())
}

/// Creates a solution file and opens it in the editor, or opens a prompt if the file already exists.
fn create_or_prompt_existing(
    app: &mut AppState,
    problem: &mut Problem,
    lang: Language,
    overwrite: bool,
) {
    match generator::generate_solution_file(&app.workspace, problem, lang, &app.config, overwrite) {
        Ok(path) => {
            app.reload_problems(Some(&problem.id));
            app.status_message = format!("Created {} and opening in Zed...", path.display());
            let _ = generator::open_in_editor(&app.config.editor_command, &path);
        }
        Err(CphError::FileExists(existing_path)) => {
            app.modal = ModalState::FileExistsPrompt {
                problem: problem.clone(),
                language: lang,
                existing_path,
            };
        }
        Err(e) => {
            app.status_message = format!("File generation error: {}", e);
        }
    }
}

/// Dispatches key presses to either the active modal dialog or the main dashboard shortcuts.
/// Returns `true` when the user requests to quit.
fn handle_key_event(
    app: &mut AppState,
    key: KeyEvent,
    worker_tx: &mpsc::Sender<WorkerEvent>,
) -> Result<bool> {
    if key.kind != KeyEventKind::Press {
        return Ok(false);
    }

    match &mut app.modal {
        ModalState::LanguagePicker { .. } => {
            let lang = match key.code {
                KeyCode::Char('1') => Some(Language::Cpp),
                KeyCode::Char('2') => Some(Language::Python),
                KeyCode::Char('3') => Some(Language::Java),
                KeyCode::Char('4') => Some(Language::Rust),
                KeyCode::Esc => {
                    app.modal = ModalState::None;
                    return Ok(false);
                }
                _ => None,
            };
            if let Some(l) = lang {
                if let ModalState::LanguagePicker { mut problem } =
                    std::mem::replace(&mut app.modal, ModalState::None)
                {
                    create_or_prompt_existing(app, &mut problem, l, false);
                }
            }
            return Ok(false);
        }
        ModalState::FileExistsPrompt { .. } => {
            match key.code {
                KeyCode::Char('o') | KeyCode::Enter => {
                    if let ModalState::FileExistsPrompt {
                        mut problem,
                        language,
                        existing_path,
                    } = std::mem::replace(&mut app.modal, ModalState::None)
                    {
                        let _ = generator::link_existing_solution_file(
                            &app.workspace,
                            &mut problem,
                            language,
                        );
                        app.reload_problems(Some(&problem.id));
                        let _ =
                            generator::open_in_editor(&app.config.editor_command, &existing_path);
                        app.status_message = format!("Opened existing {}", existing_path.display());
                    }
                }
                KeyCode::Char('r') => {
                    if let ModalState::FileExistsPrompt {
                        mut problem,
                        language,
                        ..
                    } = std::mem::replace(&mut app.modal, ModalState::None)
                    {
                        create_or_prompt_existing(app, &mut problem, language, true);
                    }
                }
                KeyCode::Char('s') | KeyCode::Esc => {
                    app.modal = ModalState::None;
                    app.status_message = "Skipped file creation.".to_string();
                }
                _ => {}
            }
            return Ok(false);
        }
        ModalState::ProblemSwitcher { problems, selected } => {
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    if *selected > 0 {
                        *selected -= 1;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if *selected + 1 < problems.len() {
                        *selected += 1;
                    }
                }
                KeyCode::Enter => {
                    if let Some(chosen) = problems.get(*selected).cloned() {
                        app.active_problem = Some(chosen);
                        app.selected_test_idx = 0;
                        app.results.clear();
                    }
                    app.modal = ModalState::None;
                }
                KeyCode::Esc => {
                    app.modal = ModalState::None;
                }
                _ => {}
            }
            return Ok(false);
        }
        ModalState::TestEditor {
            editing_test_id,
            input,
            expected,
            focus,
        } => {
            if key.code == KeyCode::Esc {
                app.modal = ModalState::None;
                return Ok(false);
            }
            if key.code == KeyCode::Tab {
                *focus = match *focus {
                    EditorField::Input => EditorField::Expected,
                    EditorField::Expected => EditorField::SaveButton,
                    EditorField::SaveButton => EditorField::Input,
                };
                return Ok(false);
            }
            if key.code == KeyCode::BackTab {
                *focus = match *focus {
                    EditorField::Input => EditorField::SaveButton,
                    EditorField::Expected => EditorField::Input,
                    EditorField::SaveButton => EditorField::Expected,
                };
                return Ok(false);
            }
            let is_save = (*focus == EditorField::SaveButton
                && matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')))
                || key.code == KeyCode::F(2)
                || (key.code == KeyCode::Char('s')
                    && (key.modifiers.contains(KeyModifiers::CONTROL)
                        || key.modifiers.contains(KeyModifiers::ALT)))
                || (key.code == KeyCode::Enter && key.modifiers.contains(KeyModifiers::CONTROL));
            if is_save {
                let edit_id = *editing_test_id;
                let inp = input.clone();
                let exp = if expected.trim().is_empty() {
                    None
                } else {
                    Some(expected.clone())
                };
                app.modal = ModalState::None;
                if let Some(ref prob) = app.active_problem {
                    let pid = prob.id.clone();
                    match edit_id {
                        Some(tid) => {
                            let _ = storage::edit_test_case(
                                &app.workspace,
                                &pid,
                                tid,
                                Some(inp),
                                Some(exp),
                            );
                            app.reload_problems(None);
                            app.status_message = format!("Updated test #{}.", tid);
                        }
                        None => {
                            if let Ok(added) =
                                storage::add_custom_test(&app.workspace, &pid, inp, exp)
                            {
                                app.reload_problems(None);
                                if let Some(ref updated) = app.active_problem {
                                    if let Some(idx) =
                                        updated.tests.iter().position(|t| t.id == added.id)
                                    {
                                        app.selected_test_idx = idx;
                                    }
                                }
                                app.status_message = format!("Added custom test #{}.", added.id);
                            }
                        }
                    }
                }
                return Ok(false);
            }

            let target = match *focus {
                EditorField::Input => Some(input),
                EditorField::Expected => Some(expected),
                EditorField::SaveButton => None,
            };
            if let Some(buf) = target {
                if key.code == KeyCode::Char('u') && key.modifiers.contains(KeyModifiers::CONTROL) {
                    buf.clear();
                } else {
                    match key.code {
                        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                            buf.push(c);
                        }
                        KeyCode::Enter => buf.push('\n'),
                        KeyCode::Backspace => {
                            buf.pop();
                        }
                        _ => {}
                    }
                }
            }
            return Ok(false);
        }
        ModalState::Help => {
            if matches!(
                key.code,
                KeyCode::Esc
                    | KeyCode::Enter
                    | KeyCode::Char('?')
                    | KeyCode::Char('h')
                    | KeyCode::Char('q')
            ) {
                app.modal = ModalState::None;
            }
            return Ok(false);
        }
        ModalState::None => {}
    }

    match key.code {
        KeyCode::Char('?') | KeyCode::Char('h') => {
            app.modal = ModalState::Help;
        }
        KeyCode::Char('q') => return Ok(true),
        KeyCode::Up | KeyCode::Char('k') => {
            if app.selected_test_idx > 0 {
                app.selected_test_idx -= 1;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if let Some(ref prob) = app.active_problem {
                if app.selected_test_idx + 1 < prob.tests.len() {
                    app.selected_test_idx += 1;
                }
            }
        }
        KeyCode::Char('m') => {
            app.compare_mode = match app.compare_mode {
                CompareMode::Exact => CompareMode::WhitespaceInsensitive,
                CompareMode::WhitespaceInsensitive => CompareMode::Exact,
            };
            app.status_message = format!("Compare mode: {:?}", app.compare_mode);
        }
        KeyCode::Char('p') => {
            app.reload_problems(None);
            if app.problems.is_empty() {
                app.status_message = "No problems saved in .cph/ yet.".to_string();
            } else {
                app.modal = ModalState::ProblemSwitcher {
                    problems: app.problems.clone(),
                    selected: 0,
                };
            }
        }
        KeyCode::Char('n') => {
            if app.active_problem.is_some() {
                app.modal = ModalState::TestEditor {
                    editing_test_id: None,
                    input: String::new(),
                    expected: String::new(),
                    focus: EditorField::Input,
                };
            }
        }
        KeyCode::Char('e') => {
            if let Some(ref prob) = app.active_problem {
                if let Some(tc) = prob.tests.get(app.selected_test_idx) {
                    app.modal = ModalState::TestEditor {
                        editing_test_id: Some(tc.id),
                        input: tc.input.clone(),
                        expected: tc.expected_output.clone().unwrap_or_default(),
                        focus: EditorField::Input,
                    };
                }
            }
        }
        KeyCode::Char('d') => {
            if let Some(ref prob) = app.active_problem {
                if let Some(tc) = prob.tests.get(app.selected_test_idx).cloned() {
                    if tc.kind == TestCaseKind::Custom {
                        let pid = prob.id.clone();
                        let _ = storage::delete_test_case(&app.workspace, &pid, tc.id);
                        app.results.remove(&tc.id);
                        if app.selected_test_idx > 0 {
                            app.selected_test_idx -= 1;
                        }
                        app.reload_problems(None);
                        app.status_message = format!("Deleted custom test #{}.", tc.id);
                    } else {
                        app.status_message = "Only custom test cases can be deleted.".to_string();
                    }
                }
            }
        }
        KeyCode::Char('o') => {
            if let Some(ref prob) = app.active_problem {
                if let Some(ref src) = prob.source_file {
                    let path = app.workspace.join(src);
                    let _ = generator::open_in_editor(&app.config.editor_command, &path);
                    app.status_message = format!("Opening {} in Zed...", src);
                } else {
                    app.modal = ModalState::LanguagePicker {
                        problem: prob.clone(),
                    };
                }
            }
        }
        KeyCode::Char('r') => {
            if let Some(tid) = app.selected_test_id() {
                spawn_run(app, Some(vec![tid]), worker_tx);
            }
        }
        KeyCode::Char('a') | KeyCode::Char('R') => {
            spawn_run(app, None, worker_tx);
        }
        KeyCode::Char('s') => {
            if let Some(ref prob) = app.active_problem {
                let ids: Vec<usize> = prob
                    .tests
                    .iter()
                    .filter(|t| t.kind == TestCaseKind::Sample)
                    .map(|t| t.id)
                    .collect();
                spawn_run(app, Some(ids), worker_tx);
            }
        }
        KeyCode::Char('c') => {
            if let Some(ref prob) = app.active_problem {
                let ids: Vec<usize> = prob
                    .tests
                    .iter()
                    .filter(|t| t.kind == TestCaseKind::Custom)
                    .map(|t| t.id)
                    .collect();
                spawn_run(app, Some(ids), worker_tx);
            }
        }
        _ => {}
    }

    Ok(false)
}

/// Spawns an async background task to compile and run either selected or all test cases.
fn spawn_run(
    app: &mut AppState,
    filter_ids: Option<Vec<usize>>,
    worker_tx: &mpsc::Sender<WorkerEvent>,
) {
    if app.running {
        app.status_message = "Already running tests...".to_string();
        return;
    }

    let Some(ref prob) = app.active_problem else {
        app.status_message = "No active problem selected.".to_string();
        return;
    };

    let Some(ref src_rel) = prob.source_file else {
        app.status_message = "No solution file linked. Press 'o' to create one.".to_string();
        return;
    };

    let src_path = app.workspace.join(src_rel);
    let lang = prob.language.or_else(|| {
        src_path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(Language::from_extension)
    });

    let Some(language) = lang else {
        app.status_message = "Could not detect language for solution file.".to_string();
        return;
    };

    let mut filtered_prob = prob.clone();
    if let Some(ids) = filter_ids {
        filtered_prob.tests.retain(|t| ids.contains(&t.id));
    }
    if filtered_prob.tests.is_empty() {
        app.status_message = "No matching test cases to run.".to_string();
        return;
    }

    app.running = true;
    app.status_message = format!("Compiling & running {}...", prob.name);

    let workspace = app.workspace.clone();
    let config = app.config.clone();
    let compare_mode = app.compare_mode;
    let tx = worker_tx.clone();
    let pid = prob.id.clone();

    tokio::spawn(async move {
        match runner::run_problem_tests(
            &workspace,
            &filtered_prob,
            &src_path,
            language,
            None,
            compare_mode,
            &config,
        )
        .await
        {
            Ok((compile_error, results)) => {
                let _ = tx
                    .send(WorkerEvent::RunFinished {
                        problem_id: pid,
                        compile_error,
                        results,
                    })
                    .await;
            }
            Err(e) => {
                let _ = tx
                    .send(WorkerEvent::RunError {
                        message: e.to_string(),
                    })
                    .await;
            }
        }
    });
}

/// Renders the entire TUI layout: header, test list, horizontal I/O panes, status box,
/// key-hint box, borderless credit line, and modals.
fn draw_ui(f: &mut Frame, app: &AppState) {
    let outer_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(48), Constraint::Length(26)])
        .split(f.area());

    let left_vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(outer_chunks[0]);

    let header_line = if let Some(ref prob) = app.active_problem {
        let lang_str = prob
            .language
            .map(|l| l.display_name())
            .unwrap_or("Unassigned");
        let src_str = prob.source_file.as_deref().unwrap_or("(none)");
        Line::from(vec![
            Span::styled(
                format!(" {} ", prob.name),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                "| {} | {}ms/{}MB | {} ({}) | {:?}",
                prob.platform,
                prob.time_limit_ms,
                prob.memory_limit_mb,
                src_str,
                lang_str,
                app.compare_mode
            )),
        ])
    } else {
        Line::from(vec![
            Span::styled(
                " zed-cph ",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                "| {} | Press 'p' to load a problem",
                app.listening_info
            )),
        ])
    };

    let header = Paragraph::new(header_line).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Problem Info "),
    );
    f.render_widget(header, left_vertical[0]);

    let body_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(20), Constraint::Min(28)])
        .split(left_vertical[1]);

    let items: Vec<ListItem> = if let Some(ref prob) = app.active_problem {
        prob.tests
            .iter()
            .map(|tc| {
                let kind_tag = match tc.kind {
                    TestCaseKind::Sample => "S",
                    TestCaseKind::Custom => "C",
                };
                let (status_str, color) = match app.results.get(&tc.id) {
                    Some(res) => match res.status {
                        TestStatus::Pass => (format!("PASS {}ms", res.elapsed_ms), Color::Green),
                        TestStatus::Fail => (format!("FAIL {}ms", res.elapsed_ms), Color::Red),
                        TestStatus::CompilationError => ("CE".to_string(), Color::Magenta),
                        TestStatus::RuntimeError => ("RE".to_string(), Color::Yellow),
                        TestStatus::TimeLimitExceeded => ("TLE".to_string(), Color::LightRed),
                        TestStatus::NotRun => ("-".to_string(), Color::DarkGray),
                    },
                    None => ("-".to_string(), Color::DarkGray),
                };

                ListItem::new(Line::from(vec![
                    Span::raw(format!("#{}[{}] ", tc.id, kind_tag)),
                    Span::styled(
                        status_str,
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                ]))
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut list_state = ListState::default();
    if !items.is_empty() {
        list_state.select(Some(app.selected_test_idx.min(items.len() - 1)));
    }

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(" Tests "))
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        );
    f.render_stateful_widget(list, body_chunks[0], &mut list_state);

    let detail_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(33),
            Constraint::Percentage(33),
            Constraint::Percentage(34),
        ])
        .split(body_chunks[1]);

    let (input_text, expected_text, actual_title, actual_text) =
        if let Some(ref prob) = app.active_problem {
            if let Some(tc) = prob.tests.get(app.selected_test_idx) {
                let inp = tc.input.trim_end().to_string();
                let exp = tc
                    .expected_output
                    .as_deref()
                    .unwrap_or("(none)")
                    .trim_end()
                    .to_string();
                let (act_title, act) = if let Some(res) = app.results.get(&tc.id) {
                    let title = format!(" Actual ({} {}ms) ", res.status, res.elapsed_ms);
                    let mut out = res.actual_output.trim_end().to_string();
                    if !res.stderr.trim().is_empty() {
                        if !out.is_empty() {
                            out.push_str("\n--- Stderr ---\n");
                        } else {
                            out.push_str("--- Stderr ---\n");
                        }
                        out.push_str(res.stderr.trim_end());
                    }
                    if out.is_empty() {
                        out = "(empty)".to_string();
                    }
                    (title, out)
                } else {
                    (" Actual Output ".to_string(), "(not run)".to_string())
                };
                (inp, exp, act_title, act)
            } else {
                (
                    "No test cases.\nPress 'n' to add one.".to_string(),
                    String::new(),
                    " Actual Output ".to_string(),
                    String::new(),
                )
            }
        } else {
            (
                "No problem selected.".to_string(),
                String::new(),
                " Actual Output ".to_string(),
                String::new(),
            )
        };

    f.render_widget(
        Paragraph::new(input_text)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title(" Input ")),
        detail_chunks[0],
    );
    f.render_widget(
        Paragraph::new(expected_text)
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Expected Output "),
            ),
        detail_chunks[1],
    );
    f.render_widget(
        Paragraph::new(actual_text)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title(actual_title)),
        detail_chunks[2],
    );

    let right_col = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(6), Constraint::Length(3)])
        .split(outer_chunks[1]);

    let next_hint = next_step_hint(app);
    let status_lines = vec![
        Line::from(Span::styled(
            "Status:",
            Style::default()
                .fg(Color::LightBlue)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(app.status_message.as_str()),
        Line::from(""),
        Line::from(Span::styled(
            "Next:",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(next_hint),
    ];
    let status_panel = Paragraph::new(status_lines)
        .wrap(Wrap { trim: false })
        .block(Block::default().borders(Borders::ALL).title(" Status "));
    f.render_widget(status_panel, right_col[0]);

    let keys_hint_panel = Paragraph::new(Line::from(Span::styled(
        "?: all keys  q: quit",
        Style::default().fg(Color::Cyan),
    )))
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::DarkGray)),
    );
    f.render_widget(keys_hint_panel, right_col[1]);

    match &app.modal {
        ModalState::LanguagePicker { problem } => {
            let area = centered_rect(58, 22, f.area());
            f.render_widget(Clear, area);
            let text = vec![
                Line::from(format!("Problem: {}", problem.name)),
                Line::from(""),
                Line::from("Press 1-4 to create & open in Zed, or Esc to cancel."),
            ];
            let popup = Paragraph::new(text)
                .wrap(Wrap { trim: false })
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Select Language ")
                        .title_bottom(
                            Line::from(Span::styled(
                                " [1] cpp   [2] py   [3] java   [4] rs ",
                                Style::default().fg(Color::Cyan),
                            ))
                            .centered(),
                        ),
                );
            f.render_widget(popup, area);
        }
        ModalState::FileExistsPrompt { existing_path, .. } => {
            let area = centered_rect(60, 30, f.area());
            f.render_widget(Clear, area);
            let text = vec![
                Line::from(format!("File exists: {}", existing_path.display())),
                Line::from(""),
                Line::from("  [o] Open existing file"),
                Line::from("  [r] Replace with template"),
                Line::from("  [s] Skip"),
            ];
            let popup = Paragraph::new(text).block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" File Already Exists "),
            );
            f.render_widget(popup, area);
        }
        ModalState::ProblemSwitcher { problems, selected } => {
            let area = centered_rect(60, 50, f.area());
            f.render_widget(Clear, area);
            let items: Vec<ListItem> = problems
                .iter()
                .map(|p| ListItem::new(format!("{} ({})", p.name, p.platform)))
                .collect();
            let mut state = ListState::default();
            state.select(Some(*selected));
            let list = List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Switch Problem (Enter / Esc) "),
                )
                .highlight_style(Style::default().bg(Color::DarkGray));
            f.render_stateful_widget(list, area, &mut state);
        }
        ModalState::TestEditor {
            editing_test_id,
            input,
            expected,
            focus,
        } => {
            let area = centered_rect(92, 90, f.area());
            f.render_widget(Clear, area);
            let title = match editing_test_id {
                Some(id) => format!(" Edit Test #{} ", id),
                None => " New Custom Test ".to_string(),
            };
            let outer = Block::default().borders(Borders::ALL).title(title);
            let inner = outer.inner(area);
            f.render_widget(outer, area);

            let editor_chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Percentage(46),
                    Constraint::Percentage(46),
                    Constraint::Length(1),
                ])
                .split(inner);

            let inp_style = if *focus == EditorField::Input {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default()
            };
            let exp_style = if *focus == EditorField::Expected {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default()
            };

            let inp_display = if *focus == EditorField::Input {
                format!("{}█", input)
            } else {
                input.clone()
            };
            let exp_display = if *focus == EditorField::Expected {
                format!("{}█", expected)
            } else {
                expected.clone()
            };

            f.render_widget(
                Paragraph::new(inp_display)
                    .wrap(Wrap { trim: false })
                    .block(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(inp_style)
                            .title(if *focus == EditorField::Input {
                                " Input (ACTIVE) "
                            } else {
                                " Input "
                            }),
                    ),
                editor_chunks[0],
            );
            f.render_widget(
                Paragraph::new(exp_display)
                    .wrap(Wrap { trim: false })
                    .block(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(exp_style)
                            .title(if *focus == EditorField::Expected {
                                " Expected Output (ACTIVE) "
                            } else {
                                " Expected Output (optional) "
                            }),
                    ),
                editor_chunks[1],
            );

            let save_style = if *focus == EditorField::SaveButton {
                Style::default()
                    .bg(Color::Green)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Green)
            };
            f.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(" [ Save (Enter) ] ", save_style),
                    Span::styled(
                        "  Tab:Next Field | Ctrl+U:Clear | Esc:Cancel",
                        Style::default().fg(Color::Cyan),
                    ),
                ])),
                editor_chunks[2],
            );
        }
        ModalState::Help => {
            let area = centered_rect(90, 60, f.area());
            f.render_widget(Clear, area);
            let outer = Block::default()
                .borders(Borders::ALL)
                .title(" zed-cph Key Guide ")
                .title_bottom(
                    Line::from(Span::styled(
                        " made by PRTBWS ",
                        Style::default().fg(Color::DarkGray),
                    ))
                    .right_aligned(),
                );
            let inner = outer.inner(area);
            f.render_widget(outer, area);

            let help_rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(5), Constraint::Length(1)])
                .split(inner);

            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(33),
                    Constraint::Percentage(33),
                    Constraint::Percentage(34),
                ])
                .split(help_rows[0]);

            let col1 = vec![
                Line::from(Span::styled(
                    "Navigation & Problems",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from("↑/↓, j/k : Select test"),
                Line::from("p        : Switch problem"),
                Line::from("o        : Open in Zed"),
                Line::from(Span::styled(
                    "q        : Quit",
                    Style::default()
                        .fg(Color::Rgb(255, 49, 49))
                        .add_modifier(Modifier::BOLD),
                )),
            ];
            let col2 = vec![
                Line::from(Span::styled(
                    "Running Tests",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from("r     : Run selected"),
                Line::from("a / R : Run all tests"),
                Line::from("s     : Run samples only"),
                Line::from("c     : Run custom only"),
                Line::from("m     : Toggle compare"),
            ];
            let col3 = vec![
                Line::from(Span::styled(
                    "Custom Test Cases",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from("n : Add custom test"),
                Line::from("e : Edit selected"),
                Line::from("d : Delete custom"),
                Line::from("? : Key guide"),
            ];

            f.render_widget(Paragraph::new(col1).wrap(Wrap { trim: false }), cols[0]);
            f.render_widget(Paragraph::new(col2).wrap(Wrap { trim: false }), cols[1]);
            f.render_widget(Paragraph::new(col3).wrap(Wrap { trim: false }), cols[2]);

            let footer = Paragraph::new(Line::from(Span::styled(
                "Press Esc, Enter, or ? to close.",
                Style::default().fg(Color::Cyan),
            )))
            .alignment(Alignment::Center);
            f.render_widget(footer, help_rows[1]);
        }
        ModalState::None => {}
    }
}

/// Returns a context-aware hint telling the user what action makes sense next.
fn next_step_hint(app: &AppState) -> &'static str {
    if app.running {
        return "Running tests... please wait.";
    }
    let Some(ref prob) = app.active_problem else {
        return "Click Competitive Companion (+) in browser, or press [p] to load a problem.";
    };
    if prob.source_file.is_none() {
        return "Press [o] to create/open your solution file in Zed.";
    }
    if prob.tests.is_empty() {
        return "Press [n] to add a custom test case.";
    }
    if app.results.is_empty() {
        return "Write & save code in Zed, then press [a] Run All or [r] Run Selected.";
    }
    let any_failed = app
        .results
        .values()
        .any(|r| r.status != TestStatus::Pass && r.status != TestStatus::NotRun);
    if any_failed {
        return "Fix code in Zed, save, then press [a] Re-run All (or [m] Toggle Compare Mode).";
    }
    "All run tests passed! Press [n] Add Custom Test, [p] Switch Problem, or submit."
}

/// Computes a centered rectangle of `(percent_x, percent_y)` within `r` for modal popups.
fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

/// Writes `.zed/tasks.json` in the workspace so Zed can launch CPH commands directly.
pub fn write_zed_tasks(workspace: &Path) -> Result<PathBuf> {
    let zed_dir = workspace.join(".zed");
    std::fs::create_dir_all(&zed_dir)?;
    let tasks_path = zed_dir.join("tasks.json");

    let tasks_json = serde_json::json!([
        {
            "label": "CPH: Open Test Panel",
            "command": "zed-cph",
            "args": ["ui"],
            "use_new_terminal": false,
            "allow_concurrent_runs": false,
            "reveal": "always"
        },
        {
            "label": "CPH: Run Active File",
            "command": "zed-cph",
            "args": ["run", "$ZED_FILE"],
            "use_new_terminal": false,
            "allow_concurrent_runs": false,
            "reveal": "always"
        },
        {
            "label": "CPH: Start Listener",
            "command": "zed-cph",
            "args": ["serve"],
            "use_new_terminal": true,
            "allow_concurrent_runs": false,
            "reveal": "always"
        }
    ]);

    std::fs::write(&tasks_path, serde_json::to_string_pretty(&tasks_json)?)?;
    Ok(tasks_path)
}

/// Result of attempting to add `Alt+C` / `Alt+R` shortcuts to Zed's `keymap.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeymapInstallOutcome {
    Created(PathBuf),
    Updated(PathBuf),
    AlreadyConfigured(PathBuf),
    SkippedManual(PathBuf),
}

/// Returns the OS-specific path to Zed's user `keymap.json`.
pub fn zed_keymap_path() -> Option<PathBuf> {
    if cfg!(windows) {
        dirs::config_dir().map(|d| d.join("Zed").join("keymap.json"))
    } else {
        dirs::home_dir().map(|h| h.join(".config").join("zed").join("keymap.json"))
    }
}

/// Strips `//` line comments from JSONC files while preserving `//` inside string literals.
fn strip_json_line_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.lines() {
        let mut in_str = false;
        let mut escaped = false;
        let mut chars = line.char_indices().peekable();
        let mut cut = line.len();
        while let Some((idx, ch)) = chars.next() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' && in_str {
                escaped = true;
                continue;
            }
            if ch == '"' {
                in_str = !in_str;
                continue;
            }
            if !in_str && ch == '/' {
                if let Some(&(_, '/')) = chars.peek() {
                    cut = idx;
                    break;
                }
            }
        }
        out.push_str(&line[..cut]);
        out.push('\n');
    }
    out
}

/// Adds Zed workspace keybindings (`Alt+C` and `Alt+R`) to `keymap.json` if not already present.
pub fn install_zed_keymap(keymap_path: &Path) -> Result<KeymapInstallOutcome> {
    let cph_entry = serde_json::json!({
        "context": "Workspace",
        "bindings": {
            "alt-c": ["task::Spawn", { "task_name": "CPH: Open Test Panel" }],
            "alt-r": ["task::Spawn", { "task_name": "CPH: Run Active File" }]
        }
    });

    if !keymap_path.exists() {
        if let Some(parent) = keymap_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let arr = serde_json::Value::Array(vec![cph_entry]);
        std::fs::write(keymap_path, serde_json::to_string_pretty(&arr)?)?;
        return Ok(KeymapInstallOutcome::Created(keymap_path.to_path_buf()));
    }

    let raw = std::fs::read_to_string(keymap_path)?;
    if raw.contains("CPH: Open Test Panel") && raw.contains("CPH: Run Active File") {
        return Ok(KeymapInstallOutcome::AlreadyConfigured(
            keymap_path.to_path_buf(),
        ));
    }

    let cleaned = strip_json_line_comments(&raw);
    let parsed: std::result::Result<serde_json::Value, _> = if cleaned.trim().is_empty() {
        Ok(serde_json::Value::Array(Vec::new()))
    } else {
        serde_json::from_str(&cleaned)
    };

    match parsed {
        Ok(serde_json::Value::Array(mut items)) => {
            items.push(cph_entry);
            let updated = serde_json::Value::Array(items);
            std::fs::write(keymap_path, serde_json::to_string_pretty(&updated)?)?;
            Ok(KeymapInstallOutcome::Updated(keymap_path.to_path_buf()))
        }
        _ => Ok(KeymapInstallOutcome::SkippedManual(
            keymap_path.to_path_buf(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn generates_valid_zed_tasks_json() {
        let dir = tempdir().unwrap();
        let path = write_zed_tasks(dir.path()).unwrap();
        assert!(path.exists());
        let content = std::fs::read_to_string(&path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&content).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 3);
    }

    #[test]
    fn installs_and_merges_zed_keymap_safely() {
        let dir = tempdir().unwrap();
        let km_path = dir.path().join("keymap.json");

        let res1 = install_zed_keymap(&km_path).unwrap();
        assert!(matches!(res1, KeymapInstallOutcome::Created(_)));

        let res2 = install_zed_keymap(&km_path).unwrap();
        assert!(matches!(res2, KeymapInstallOutcome::AlreadyConfigured(_)));

        std::fs::write(
            &km_path,
            "// user keymap\n[\n  { \"bindings\": { \"ctrl-k\": \"editor::DeleteLine\" } }\n]\n",
        )
        .unwrap();
        let res3 = install_zed_keymap(&km_path).unwrap();
        assert!(matches!(res3, KeymapInstallOutcome::Updated(_)));
        let content = std::fs::read_to_string(&km_path).unwrap();
        assert!(content.contains("ctrl-k"));
        assert!(content.contains("CPH: Open Test Panel"));
    }
}
