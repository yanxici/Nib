# Nib

Nib is a lightweight Windows text editor written in Rust. The shipping runtime
is native Win32 with Direct2D (software DC by default), DirectWrite, and TSF;
the document/search/editor core remains portable.

The Slint shell and winit/Direct2D spikes are retained as M0 evidence, not as
the shipping runtime. See `docs/m0-spike.md` and
`docs/spikes/win32-d2d/report.md`.

## Features

- Open, save, save as; UTF-8, UTF-8 BOM, UTF-16 LE/BE; CRLF/LF preservation.
- Cursor, selection, clipboard, undo/redo, literal find, go to line.
- Tabs, recent files, session restore, drag-and-drop, external-change detection.
- Literal/regex find and replace with case, whole-word, and capture groups.
- Multi-cursor, column selection, bracket matching, and auto-indent.
- Background tree-sitter highlighting for Rust, JavaScript, TypeScript, TSX,
  Python, JSON, TOML, Markdown, C, and C++.
- Light/dark themes, font presets, line-width guide, command palette, settings,
  and configurable shortcuts persisted to local TOML.
- Portable zip and Inno Setup installer with a code-signing interface.

Editable documents up to 50 MB keep TSF/IME enabled through a cursor-local
window instead of copying the whole document into the TSF store. Files larger
than 50 MB open read-only through a memory-mapped backend; the 100 MB path
uses Plain Text highlighting and leaves TSF off. The sidebar can be dragged
between 160 and 420 px and persists the width to settings.

## Build and run

```powershell
cargo build -p nib-app --release
target\release\nib-app.exe
target\release\nib-app.exe --theme=dark
$env:NIB_OPEN_PATH = "D:\path\to\file.txt"
target\release\nib-app.exe
```

Default shortcuts include `Ctrl+Shift+P` for the command palette and
`Ctrl+Comma` for settings. Shortcuts and appearance can be changed in the
settings page; changes are written immediately.

## Package

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke_install.ps1
```

`scripts\package.ps1` builds release, creates
`dist\Nib-0.1.0-portable.zip` and `dist\Nib-Setup-0.1.0.exe`, runs the portable
smoke, and writes `docs/metrics/m4-package.json`. If `NIB_SIGNTOOL` plus a
certificate source are configured, the same script signs the PE files; without
a certificate the output remains unsigned.

Portable builds keep settings and session data in the adjacent `NibData`
directory. Installed builds use `%APPDATA%\Nib`.

## Verification

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ci.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ci.ps1 -SkipBench
```

The full CI script runs `cargo fmt --check`, clippy with `-D warnings`, tests,
and the benchmark gate. The gate uses three Criterion runs, 60 samples,
high priority, an explicit affinity mask, per-run medians, and the best run
across three rounds. Raw runs are archived; a benchmark more than 10% slower
than the baseline fails the gate.

Focused real-window checks:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke_m1_edit.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke_m2.ps1 -Theme light
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke_m3.ps1 -Theme both
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke_m4.ps1
```

Three-DPI evidence is generated with `scripts\capture.ps1` and checked with:

```powershell
python scripts\ui_check.py --prefix m4-dpi --report docs\ui\ui-check.json
```

## Reports

- `docs/m0-spike.md`: renderer, IME, startup, and visual baseline decisions.
- `docs/m1-report.md`: file I/O, editing, 100 MB read-only, 30-minute soak.
- `docs/m2-report.md`: tabs, session, replace/regex, multi-cursor, brackets.
- `docs/m3-report.md`: ten grammars, themes, 100k-line performance.
- `docs/m4-report.md`: settings, command palette, packaging, hard metrics.
- `docs/ui-review.md`: final visual checklist and screenshot evidence.
- `docs/known-gaps.md`: current failures and unverified scope.

## Repository

```text
crates/nib-core/      rope buffer, positions, search/replace
crates/nib-syntax/    tree-sitter worker and visible-line style spans
crates/nib-ui/        M0 Slint reference, theme parsing, viewport tests
crates/nib-app/       Win32 + Direct2D/DirectWrite + TSF editor
ui/tokens.slint       visual token source
scripts/              smoke, soak, benchmark, capture, packaging helpers
docs/                 reports, metrics, screenshots, known gaps
```

Design tokens remain centralized in `ui/tokens.slint`; the native renderer
parses that file instead of embedding a second palette.
