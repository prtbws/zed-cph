# Contributing to zed-cph

Thank you for your interest in contributing to `zed-cph`!

## Project Structure

- `src/main.rs` — CLI entrypoint and subcommand routing
- `src/lib.rs` — Public library exports
- `src/models.rs` — Core domain types (`Problem`, `TestCase`, `Language`, `TestResult`)
- `src/config.rs` — Cross-platform configuration and language toolchain defaults
- `src/error.rs` — Structured error definitions
- `src/server.rs` — Competitive Companion HTTP listener
- `src/storage.rs` — Persistent `.cph/` problem and test case storage
- `src/generator.rs` — Source file and starter template generation
- `src/runner.rs` — Compilation and execution engine
- `src/ui.rs` — Ratatui terminal interface for Zed's dock panel

## Development Workflow

1. Format code with `cargo fmt`
2. Check lints with `cargo clippy`
3. Run the test suite with `cargo test`
4. Keep changes modular, cross-platform (Windows, Linux, macOS), and documented.
