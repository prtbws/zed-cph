# zed-cph

An open-source **Competitive Programming Helper (CPH)** for the [Zed](https://zed.dev/) editor, inspired by CPH for VS Code and integrated with the [Competitive Companion](https://github.com/jmerle/competitive-companion) browser extension.

Works cross-platform on **Windows**, **Linux**, and **macOS** with zero runtime dependencies.

---

## Screenshots

### Zed Workspace with Docked CPH Panel
![Zed CPH Workspace](docs/screenshots/zed-cph-workspace.jpg)

### Test Execution & Side-by-Side Output Comparison
![Zed CPH Test Results](docs/screenshots/zed-cph-results.png)

### Adding & Editing Custom Test Cases
![Zed CPH Custom Test Editor](docs/screenshots/zed-cph-custom-test.png)

---

## Features Explained

1. **Competitive Companion Integration (`localhost:27121`)**
   - Listens in the background for `POST` payloads from the **Competitive Companion** browser extension (Codeforces, AtCoder, LeetCode, CodeChef, CSES, etc.).
   - Automatically extracts the problem name, platform, URL, time limit, memory limit, and all sample test cases.

2. **Multi-Language Support & Safe File Generation**
   - Supports **C++**, **Python**, **Java**, and **Rust** out of the box.
   - Generates clean filenames from the problem title (e.g., `e_counting_rectangles.py` or `ECountingRectangles.java` with matching `public class` name).
   - **Never overwrites existing files silently:** if a solution file already exists, you are prompted to open, replace, or skip it.
   - Automatically opens the generated file in Zed.

3. **Dedicated Test Management Panel Inside Zed (`zed-cph ui`)**
   - Designed for Zed's bottom or side terminal dock with no scrolling required:
     - **Problem Info:** Name, platform, time/memory limits, active file, and comparison mode.
     - **Tests List:** Sample (`[S]`) and custom (`[C]`) cases with color-coded status and execution time.
     - **Separate Multi-Line Boxes:** Dedicated **Input**, **Expected Output**, and **Actual Output** (plus **Stderr**) panels.
     - **Status & Keys:** Live status, contextual **Next:** guidance, and a compact 2-column keybinding reference.

4. **Persistent Sample & Custom Test Cases**
   - All problems and test cases are saved in `.cph/<problem-id>.json` inside your workspace.
   - Add, edit, or delete custom test cases (with optional expected output). Custom test cases are preserved even if you re-fetch the problem from your browser.

5. **Non-Blocking Compilation, Execution & Comparison**
   - Compiles once (for C++, Java, Rust) and executes test cases asynchronously with strict timeout enforcement.
   - Reports **`PASS`**, **`FAIL`**, **`COMPILATION ERROR`**, **`RUNTIME ERROR`**, **`TIME LIMIT EXCEEDED`**, and **`NOT RUN`**.
   - Supports **`WhitespaceInsensitive`** (default) and **`Exact`** comparison modes.

6. **One-Command Zed Integration (`zed-cph init-zed`)**
   - Creates `.zed/tasks.json` in your workspace and safely adds **`Alt+C`** (Open CPH Panel) and **`Alt+R`** (Run Active File) to your global Zed `keymap.json`.

---

## Detailed Setup Guide

### 1. Prerequisites

- **[Zed Editor](https://zed.dev/)** with the `zed` CLI available on your `PATH`.
- **[Competitive Companion](https://github.com/jmerle/competitive-companion)** browser extension (Chrome, Firefox, or Edge).
- **[Rust Toolchain](https://rustup.rs/)** (1.75+ recommended) to build/install `zed-cph`.
  - *Windows:* Rust requires the MSVC linker (`link.exe`) from Visual Studio Build Tools.
- **Language Toolchains** for the languages you use:
  - **C++:** `g++` (or configure `clang++` in `config.toml`)
  - **Python:** `python` (Windows) or `python3` (Linux/macOS)
  - **Java:** `javac` and `java`
  - **Rust:** `rustc`

### 2. Install `zed-cph`

#### Option A: Install directly from GitHub
```bash
cargo install --git https://github.com/prtbws/zed-cph.git
```

#### Option B: Clone and install locally
```bash
git clone https://github.com/prtbws/zed-cph.git
cd zed-cph
cargo install --path . --locked
```

*Windows note (if `link.exe` is not on your `PATH`):*
```powershell
cmd /c "`"C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat`" && cargo install --path . --locked"
```

Verify the installation:
```bash
zed-cph --version
```

#### Updating to a Newer Version
Stop any running `zed-cph` panel first, then re-run with `--force`:
```bash
cargo install --git https://github.com/prtbws/zed-cph.git --force
```
*(Your `config.toml` and saved `.cph/` test cases are preserved.)*

### 3. Optional: Set Your Default Language
Skip the language prompt for new problems by setting a default (`cpp`, `python`, `java`, or `rust`):
```bash
zed-cph config --default-language cpp
```

### 4. Initialize Your Questions / CP Workspace
1. Open your competitive programming / questions folder in Zed (`zed .`).
2. Run once inside that folder:
   ```bash
   zed-cph init-zed
   ```
   This automatically:
   - Creates `.zed/tasks.json` (**CPH: Open Test Panel**, **CPH: Run Active File**, **CPH: Start Listener**).
   - Adds **`Alt+C`** and **`Alt+R`** to your global Zed `keymap.json` *(pass `--no-keymap` to skip this)*.

---

## Step-by-Step Usage (Codeforces → Zed → Run Tests)

1. **Open the CPH Panel in Zed:**
   - Press **`Alt+C`** (or `Ctrl+Shift+P` / `Cmd+Shift+P` → `task: spawn` → **`CPH: Open Test Panel`**).
   - Dock Zed's terminal panel to the **Bottom** (recommended) or **Right**.
2. **Fetch a Problem from Your Browser:**
   - Open any problem on Codeforces, AtCoder, LeetCode, etc.
   - Click the **Competitive Companion (`+`)** extension icon.
3. **Select Your Language:**
   - In Zed's CPH panel, press **`1`** (C++), **`2`** (Python), **`3`** (Java), or **`4`** (Rust) if no default language is set.
   - `zed-cph` creates your solution file and opens it in Zed.
4. **Write & Save Your Solution:**
   - Write your code and save (`Ctrl+S` / `Cmd+S`).
5. **Run Test Cases:**
   - Press **`a`** in the CPH panel to run all test cases (or **`r`** for the selected one).
   - Or press **`Alt+R`** from your editor tab to run **`CPH: Run Active File`**.

---

## Keybindings

### CPH Panel (`zed-cph ui`)

| Key | Action |
| :--- | :--- |
| `↑` / `↓` or `j` / `k` | Select a test case |
| `r` | Run **selected** test case |
| `a` (or `R`) | Run **all** test cases |
| `s` | Run **sample** test cases only |
| `c` | Run **custom** test cases only |
| `n` | Add a **new custom test case** |
| `e` | **Edit** selected test case |
| `d` | **Delete** selected custom test case |
| `m` | Toggle comparison mode (**Whitespace-Insensitive** ↔ **Exact**) |
| `p` | Switch between saved problems in `.cph/` |
| `o` | Open or create the solution file in Zed |
| `?` (or `h`) | Open the in-app key guide |
| `q` | Quit the CPH panel |

### Custom Test Case Editor (`n` / `e`)

| Key | Action |
| :--- | :--- |
| Type text | Enter input or expected output |
| `Enter` | Insert a new line (or save when `[ Save (Enter) ]` is focused) |
| `Tab` / `Shift+Tab` | Cycle **Input** → **Expected Output** → **`[ Save (Enter) ]`** |
| `Ctrl+U` | Clear the active field |
| `F2` / `Alt+S` / `Ctrl+S` | Save immediately from any field |
| `Esc` | Cancel without saving |

---

## Configuration (`config.toml`)

Global configuration is stored in your OS config directory:
- **Windows:** `%APPDATA%\zed-cph\config.toml`
- **Linux / macOS:** `~/.config/zed-cph/config.toml`

You can customize `default_language`, `ports` (default `[27121]`), `compare_mode`, `editor_command`, per-language `toolchains` (`compile` and `run` commands with `{src}`, `{bin}`, `{dir}`, `{class}` placeholders), and custom starter `templates`.

---

## CLI Reference

```bash
zed-cph ui                              # Open interactive TUI + background listener
zed-cph serve [--port 27121]            # Headless Competitive Companion listener
zed-cph run <file> [-t <id>] [-c exact] # Run tests for a solution file
zed-cph new <problem-id> [--lang cpp]   # Generate & open solution for a saved problem
zed-cph problems                        # List all saved problems in .cph/
zed-cph tests list <problem-id>         # List sample & custom test cases
zed-cph tests add <problem-id> -i "..." # Add a custom test case
zed-cph tests delete <problem-id> <id>  # Delete a test case
zed-cph init-zed [--no-keymap]          # Generate .zed/tasks.json & Zed keybindings
zed-cph config [--default-language cpp] # View or update config
```

## Troubleshooting

- **`Alt+C` / `Alt+R` does nothing in Zed:** Make sure you ran `zed-cph init-zed` inside the folder currently open in Zed, and that focus is in an editor tab or workspace (not inside an interactive shell).
- **Competitive Companion not reaching `zed-cph`:** Confirm `CPH: Open Test Panel` (or `zed-cph serve`) is running and Competitive Companion is configured to send to port `27121`.
- **Windows `cargo install` fails with `link.exe not found`:** Run from **Developer PowerShell for VS** (or initialize `vcvars64.bat`).

## Running Tests & Contributing

```bash
cargo test
```

Contributions are welcome! See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines.

## License

This project is licensed under the [MIT License](LICENSE).
