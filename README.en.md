<div align="center">
  <img src="docs/ui/nib-logo.png" width="96" height="96" alt="Nib logo">
  <h1>Nib</h1>
  <p><strong>A lightweight, focused native text editor for Windows</strong></p>
  <p><code>Rust</code> · <code>Win32</code> · <code>Direct2D</code> · <code>DirectWrite</code> · <code>TSF</code> · <code>tree-sitter</code></p>
  <p><a href="README.md">简体中文</a> · <strong>English</strong></p>
  <p>
    <a href="https://github.com/yanxici/Nib/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/yanxici/Nib?style=flat-square&color=34d399&label=release"></a>
    <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2011-0078D4?style=flat-square">
    <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-000000?style=flat-square&logo=rust&logoColor=white">
    <img alt="License" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square">
  </p>
</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/ui/nib-dark-100.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/ui/nib-light-100.png">
    <img src="docs/ui/nib-light-100.png" alt="Nib editor" width="900">
  </picture>
</p>

Nib is a native Windows text editor written from scratch in Rust. No Electron, no WebView: the window, text, caret, and overlays are drawn directly with Win32 / Direct2D / DirectWrite, while text input goes through TSF. It is not trying to be an IDE. It just tries to make opening, editing, and saving files feel fast and quiet.

v0.1.7 ships as a **3.4 MB** portable zip or a **4.1 MB** installer. It includes tabs, a file tree, regex and cross-file search/replace, soft wrap, code folding, 20 built-in languages, split panes, multi-window support, multi-cursor editing, a command palette, light/dark themes, and in-app updates. Documents up to 50 MB stay editable with IME support; larger files open read-only.

<p align="center">
  <a href="#why-nib">Why Nib</a> ·
  <a href="#features">Features</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#download">Download</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#performance">Performance</a> ·
  <a href="#project-layout">Layout</a> ·
  <a href="#known-limitations">Limitations</a>
</p>

## Why Nib

- **Native, not a wrapper.** The shipping runtime is Win32 + Direct2D + DirectWrite + TSF. The early Slint and winit spikes are retained only as M0 design evidence. Colors, type sizes, spacing, and radii live in `ui/tokens.slint` and are compiled for the native renderer.
- **Small but complete.** The 3.4 MB portable build runs from a single `Nib.exe` and still includes 20 built-in tree-sitter grammars, tabs, a file tree, cross-file regex find/replace, soft wrap, code folding, split panes, multi-window support, multi-cursor, column selection, a command palette, settings, light/dark themes, and self-updates.
- **Friendly to Chinese input.** Documents up to 50 MB keep Microsoft Pinyin and other IMEs working through a cursor-local TSF window. Inline composition, candidates, commit, backspace, and commit-on-blur are covered by real-window tests.
- **Serious about large files.** Files above 50 MB open read-only; the UTF-8 path uses `CreateFileMappingW` plus a sparse line index. A 100 MB file idles at roughly 19–21 MB private memory and loads in about 7–10 ms.

## Features

| Area | What you get |
| --- | --- |
| **Files and encoding** | Open, save, save as; UTF-8, UTF-8 BOM, UTF-16 LE/BE, Windows ACP/GBK, GB18030; LF/CRLF/CR detection and conversion; BOM toggle; reopen with encoding; atomic save; drag and drop; external-change detection; recent files and session restore |
| **Editing** | Undo/redo (up to 10,000 steps), clipboard, line numbers, current-line highlight, bracket matching, auto-indent, go to line, horizontal scrolling, soft wrap, code folding |
| **Editing commands** | Toggle line/block comments, duplicate/delete/move lines, sort/dedupe/trim trailing whitespace, case conversion, join/split lines, auto-pair, document word completion, configurable tab width and spaces/tabs |
| **Search and replace** | Literal or regex search/replace, case sensitivity, whole word, `$1` capture groups, up to 10,000 highlighted matches; find/replace in files with globs, streaming results, dry-run, and conflict checks |
| **Multi-cursor** | `Alt+Click` to add or remove cursors, `Alt+Drag` for column selection; insert, delete, move, and undo as a single transaction |
| **Workspace** | Open folder, drag-to-reorder tabs, horizontal tab scroll, save/close all, close others, reopen closed tab; same-process multi-window (shared settings/theme/keybindings/recents); horizontal/vertical split panes (shared document/undo/syntax/folding, independent scroll & selection); resizable sidebar (160–420 px), file tree with lazy loading, filtering, and current-file highlight |
| **Backup and recovery** | Auto-backup for dirty documents, crash recovery, external modification conflict prompts, cleanup on save/close, up to 3 snapshots or 7 days per path |
| **Syntax and themes** | Rust, JavaScript, TypeScript, TSX, Python, JSON, TOML, Markdown, C, C++, HTML, CSS, XML, YAML, Shell, Java, C#, Go, SQL, PHP; background tree-sitter parsing and folding; custom UDL languages; terminal-style keyword alerts with line tint, custom foreground/background colors, Nib TOML and Portix JSON import/export, and lookbehind/backreference regex; light/dark themes; 10/11/12/13/15 px font sizes; 60/80/100/120/160-column guides |
| **Large files** | Up to 50 MB editable with TSF/IME; above 50 MB read-only, UTF-8 via mmap and a sparse line index; 100 MB tested |
| **UI and updates** | Native title bar, unified in-app dialogs, command palette, rebindable shortcuts; in-app check/download/SHA-256 verify/install |
| **Distribution** | Portable zip, Inno Setup installer, `SHA256SUMS.txt`; self-updates for both installed and portable builds |

## Screenshots

<table>
  <tr>
    <td width="50%" align="center"><img src="docs/ui/nib-dark-tree-100.png" alt="File tree and tabs"><br><sub>File tree, filter, and tabs</sub></td>
    <td width="50%" align="center"><img src="docs/ui/nib-dark-multitab-100.png" alt="Regex find and replace"><br><sub>Literal and regex find/replace</sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="docs/ui/nib-light-welcome-100.png" alt="Welcome screen"><br><sub>Welcome screen, recent files, and shortcut hints</sub></td>
    <td width="50%" align="center"><img src="docs/ui/nib-dark-unsaved-100.png" alt="Unsaved-changes dialog"><br><sub>Unified in-app dialogs and save prompts</sub></td>
  </tr>
</table>

## Download

[**Download the latest v0.1.7 →**](https://github.com/yanxici/Nib/releases/latest)

| Option | File | Notes |
| --- | --- | --- |
| Portable | `Nib-0.1.7-portable.zip` | Unzip and run. Settings, session, and data live in `NibData\` next to the executable |
| Installer | `Nib-Setup-0.1.7.exe` | Installs to `%LOCALAPPDATA%\Programs\Nib`; settings live in `%APPDATA%\Nib` |
| Checksums | `SHA256SUMS.txt` | Verify with `Get-FileHash -Algorithm SHA256` |

> [!WARNING]
> Current releases are not code-signed. Windows SmartScreen may report an unknown publisher; choose "More info → Run anyway".

Nib checks for updates at startup. You can disable that in Settings or check manually with `Ctrl+Shift+U`. Installed builds download and verify `Nib-Setup-*.exe`, then launch the installer; portable builds download the zip and replace files in place after exit.

## Keyboard shortcuts

| Action | Default shortcut |
| --- | --- |
| New / open / save / save as | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| Find / replace / go to line | `Ctrl+F` / `Ctrl+H` / `Ctrl+G` |
| Command palette / settings | `Ctrl+Shift+P` / `Ctrl+,` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Close tab | `Ctrl+W` |
| Toggle light/dark theme | `Ctrl+Shift+D` |
| Check for updates | `Ctrl+Shift+U` |
| Add cursor / column select | `Alt+Click` / `Alt+Drag` |
| Indent / outdent | `Tab` / `Shift+Tab` |

Every configurable action can be rebound in Settings; changes are written to `settings.toml` immediately.

## Build from source

### Requirements

- Windows 11 x64 (current releases are verified on Windows 11 26200; Windows 10 is untested)
- Rust stable (pinned by `rust-toolchain.toml`)
- Visual Studio 2022 Build Tools with "Desktop development with C++" and the Windows SDK

### Build and run

```powershell
cargo build -p nib-app --release
target\release\nib-app.exe

# Start with the dark theme
target\release\nib-app.exe --theme=dark

# Open a file at startup
$env:NIB_OPEN_PATH = "D:\path\to\file.txt"
target\release\nib-app.exe
```

### Package

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke_install.ps1
```

`scripts\package.ps1` produces `dist\Nib-0.1.7-portable.zip`, `dist\Nib-Setup-0.1.7.exe`, and `dist\SHA256SUMS.txt`, then runs the portable smoke test. Building the installer requires Inno Setup 6; if `ISCC.exe` is missing, the script only builds the portable zip and prints a warning.

### Checks

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

You can also run `scripts\ci.ps1 -SkipBench` for formatting, Clippy, and tests in one pass. The full `scripts\ci.ps1` also runs the Criterion benchmark gate, which is sensitive to load on shared desktops; raw data is archived under `docs/metrics/`.

## Performance

| Scenario | Measured | Notes |
| --- | ---: | --- |
| Portable zip / installer | 3.4 MB / 4.1 MB | v0.1.7 release (with 20 built-in grammars) |
| 100 MB read-only document load | 6.9–10.2 ms | mmap plus sparse line index; excludes first frame |
| 100 MB read-only idle private | 19.2–20.8 MB | In-app sampling |
| 100k-line continuous typing | render p95 5.3–7.8 ms; key p95 8.7–13.2 ms | Range across three reruns |
| 100k-line scrolling | render p95 9.2–9.5 ms; key p95 9.0–10.2 ms | Same runs |

Measured on an i5-1340P, Windows 11 26200, 150% scaling, shared desktop. Raw data lives in `docs/metrics/`; see `docs/m4-report.md` for the full milestone report. Cold start still needs work: p50 is about 314 ms against a 200 ms target.

## Project layout

| Path | Contents |
| --- | --- |
| `crates/nib-core/` | Rope buffer, text positions, line index, search/replace |
| `crates/nib-syntax/` | tree-sitter worker and visible-line style spans |
| `crates/nib-app/` | Win32 + Direct2D/DirectWrite + TSF editor, dialogs, settings, updater |
| `crates/nib-ui/` | M0 design reference, theme parsing, and viewport tests (not the shipping runtime) |
| `ui/tokens.slint` | Single source of truth for colors, type, spacing, and radii |
| `scripts/` | Build, packaging, smoke, benchmark, capture, and UI-check scripts |
| `docs/` | M0–M4 reports, metrics, screenshots, and known gaps |

## Documentation

- [M0: renderer runtime decisions](docs/m0-spike.md)
- [M1: editing and large files](docs/m1-report.md)
- [M2: multi-document editing](docs/m2-report.md)
- [M3: syntax and themes](docs/m3-report.md)
- [M4: polish and release](docs/m4-report.md)
- [Keyword highlight rules](docs/keyword-highlights.md)
- [UI review and screenshot evidence](docs/ui-review.md)
- [Known gaps](docs/known-gaps.md)

## Known limitations

- Full on-device verification covers only Windows 11 26200; Windows 10 and clean-machine installs are untested.
- Release files are not Authenticode-signed, so SmartScreen may warn about an unknown publisher.
- Files above 50 MB open read-only; there is no manual way to make them editable yet.
- Syntax highlighting is disabled above 16 MB; files above 32 MB support find but not replace.
- Cold-start p50 is about 314 ms against a 200 ms target; 100 MB scroll frame-interval p95 is not consistently below 16.7 ms.
- There is no plugin system, multi-window mode, split editing, or complete accessibility tree yet.

## Contributing

Issues and pull requests are welcome. Before submitting:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

UI changes should include screenshots when possible, and should keep the DPI pixel checks in `scripts\ui_check.py` passing.

## License

Released under either the [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) license, at your option.

<p align="center"><sub>Nib — a small pen for Windows, written in Rust.</sub></p>
