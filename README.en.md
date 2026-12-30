# Nib

**A minimal, restrained Markdown and large-text workbench**

`v0.2.4` · `Rust` · `GPUI` · `Windows 11` · `MIT / Apache-2.0`

[简体中文](README.md) · English

Nib is a Windows desktop workbench written in pure Rust and rendered natively on the GPU with GPUI, focused on Markdown writing and large-text reading. No Electron, no WebView: the window, typography, scrolling, and motion are driven directly on the GPU from Rust, with low-level Windows optimizations for Chinese text and code rendering.

v0.2.0 rebuilds around a quiet writing experience: four Markdown views (Live, Split, Read, Source), four light/dark colour themes with an optional Liquid Glass shell, and automatic zero-copy memory-mapped read-only mode for files over 50 MB.

## Why Nib

- **Native GPU rendering, not a wrapper.** Pure Rust + GPUI (`gpui 0.3` / `gpui-component 1.0`) on Direct3D 11. No Electron, no WebView.
- **Markdown-first and quiet.** Typora-inspired block-level live preview, split preview, centered reading paper, and a Tree-sitter-highlighted source editor. Write in one view, proofread in another.
- **Serious about large files.** Files between 512 KB and 32 MB stream in 256 KB chunks straight into the editable editor with viewport-scoped dual-axis scrollbars; files above 32 MB open read-only via zero-copy memory mapping with a sparse line index and dual-axis `uniform_list` virtual scrolling.
- **WPS & Office plain-text reading.** Pure-Rust extraction opens `.wps/.et/.dps/.ofd/.doc/.docx/.xls/.xlsx/.ppt/.pptx/.odt/.rtf` directly as clean Notepad-style plain text (Save exports as `.txt` without touching the original binary), while PDF and binary files open cleanly on a guard card with system-app launch and virtualized Hex inspection.
- **Polished Windows CJK typography.** Minimal `vendor/` patches add DirectWrite 2D symmetric antialiasing, ClearType contrast clamping, a modern CJK fallback chain, and preserved 500/600 font weights.

## Features

| Area | What you get |
| --- | --- |
| **Markdown writing** | Four views (Live / Split / Read / Source); YAML Frontmatter cards; local relative-path images; clickable task-list checkboxes that write back to the source file; live outline; word count and reading-time stats |
| **Workspace** | Multi-tab editing (status dots, horizontal tab scrolling, middle-click close, and full tab-bar context menu: close left/right/others/saved/all); left activity bar and draggable sidebar; spacious file tree with indent guides and full context menu (create, rename, move to Recycle Bin, reveal, open with default app); live document outline navigation; folder-wide full-text search |
| **Large files & formats** | 512 KB–32 MB 256 KB streaming editor with viewport-scoped dual-axis scrollbars; >32 MB zero-copy mmap (`CreateFileMappingW` + sparse line index + dual-axis `uniform_list`); pure-Rust WPS / Office / ODF / OFD / RTF plain-text reader; PDF/binary guard card & virtualized Hex viewer; UTF-8 / UTF-8 BOM / UTF-16 LE/BE / GB18030; CRLF/LF preserved |
| **Appearance and themes** | 4×2 light/dark palettes (Emerald, Mono, Solarized, Dracula); optional Liquid Glass shell; live `zh-CN` / `en-US` switching |
| **Editing and tools** | In-document find and replace, focus mode, standalone HTML export, customizable shortcuts, drag-and-drop file opening, built-in writing guide (`--sample`), in-app auto-updater (native WinHTTP + SHA-256 verification for installer & portable builds) |
| **Rendering and performance** | GPUI + Direct3D 11; Tree-sitter syntax highlighting; DirectWrite 2D symmetric antialiasing and CJK font fallback; DXGI GPU memory trim on minimize |

## Markdown view modes

| Mode | Description |
| --- | --- |
| **Live** | Typora-style block-level live preview. Click any paragraph, heading, table, or code block to edit in place and press `Esc` to return to rendered mode; supports YAML Frontmatter cards, local relative-path images, and clickable task-list checkboxes that write back to the source file. |
| **Split** | Syntax-highlighted Markdown source on the left and synchronized live preview on the right. |
| **Read** | Centered reading paper with selection copy and interactive task checkboxes. |
| **Source** | Plain text / code editor with Tree-sitter syntax highlighting. |

## Appearance, themes, and settings

- **4×2 light/dark palettes**: Emerald, Mono, Solarized, and Dracula, each with light and dark variants.
- **Liquid Glass Shell**: toggle it in Settings → Appearance. When enabled, the title bar and sidebar use translucent glass with dual-corner ambient glow while the content canvas stays opaque and crisp.
- **Text rendering and motion**: soft grayscale or sharp subpixel text rendering; motion follows the system, uses fluid springs, or reduces motion.
- **Typography and editing parameters**: reading font size, source font size, reading max width, default Markdown mode, word wrap, and line numbers in Source mode.
- **Custom shortcuts**: in Settings → Shortcuts, click a shortcut field and press a new key combination to record and rebind any of the 18 core shortcuts. Conflicts and reserved system editing keys are validated in real time, with per-item reset and one-click Restore Defaults; valid changes are saved automatically to `settings.json`.
- **In-app auto-update**: checks GitHub Releases silently 3s after launch by default (notifying via a status-bar pill only when a newer version is available), toggleable in Settings → General or triggered manually with `Ctrl+Shift+U`. Built on delay-loaded native WinHTTP with zero third-party HTTP crates, SHA-256 verification against `SHA256SUMS.txt`, and unsaved-document protection before exit; installer editions run the updated setup silently while portable editions replace binaries in place and preserve `NibData/`. Set `NIB_NO_UPDATE_CHECK=1` to skip startup checks.
- **Language and persistence**: live switching between Simplified Chinese (`zh-CN`) and English (`en-US`); settings and session state are written atomically as JSON. Portable mode stores them in `NibData/` next to the executable; otherwise they live in `%APPDATA%\Nib-v2`, falling back to `~/.config/nib-v2` when `APPDATA` is unavailable.

## Workspace and large files

- Tabs show unsaved / read-only / saved status dots. The title-bar tab strip has a thin bottom horizontal scrollbar and supports horizontal mouse-wheel scrolling; middle-click closes a tab, and when tabs overflow the right-side action buttons and window controls stay pinned and are never pushed out.
- The left activity bar hosts the file tree, document outline, and folder search; the sidebar is drag-resizable and the file tree supports live filtering.
- The document outline updates as you edit and jumps to headings on click; folder-wide full-text search locates hits directly.
- Files above 50 MB open automatically in read-only mode: on Windows via `CreateFileMappingW` zero-copy memory mapping, combined with a sparse line index and `uniform_list` virtual scrolling for instant opening and smooth scrolling.
- Full encoding detection for UTF-8, UTF-8 BOM, UTF-16 LE/BE, and GB18030, with CRLF/LF line endings preserved.
- Focus mode (`Ctrl+Shift+Z`), in-document find and replace (`Ctrl+F`), standalone HTML export, drag-and-drop file opening, and a built-in writing guide via `--sample`.

## Architecture and tech stack

- **Language and runtime**: Rust (Edition 2024) + GPUI (`gpui 0.3` / `gpui-component 1.0`), native Direct3D 11 GPU rendering, no Electron, no WebView.
- **Syntax highlighting**: Tree-sitter for Markdown, Rust, JavaScript, TypeScript, TSX, Python, TOML, YAML, C, C++, Bash, HTML, CSS, SQL, Go, and Diff.
- **Windows low-level patches**:
  - `vendor/gpui_platform_windows`: DirectWrite 2D symmetric antialiasing, ClearType contrast clamping, modern CJK font fallback chain, and preserved 500/600 font weights.
  - `vendor/gpui_renderer_d3d11`: DXGI GPU memory trim on minimize.

## Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| New / open / save / save as | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| Close current tab | `Ctrl+W` |
| In-document find and replace | `Ctrl+F` |
| Cycle Live / Split / Read / Source mode | `Ctrl+/` |
| Toggle focus mode | `Ctrl+Shift+Z` |
| Toggle light / dark theme | `Ctrl+Shift+D` |
| Expand / collapse left sidebar | `Ctrl+Shift+B` |
| Open settings | `Ctrl+,` |
| Check for updates | `Ctrl+Shift+U` |
| Export standalone HTML | `Ctrl+Shift+E` |
| Markdown bold / italic | `Ctrl+B` / `Ctrl+I` |
| Toggle heading level 1 / 2 / 3 | `Ctrl+1` / `Ctrl+2` / `Ctrl+3` |
| Close modal / close find / commit current editing block / exit focus mode | `Esc` |

> All 18 key combinations above can be customized in Settings → Shortcuts; `Esc` is a fixed behavior key.

## Build from source

### Requirements

- Windows 11 x64
- Rust (Edition 2024; see `rust-version` in `Cargo.toml` for the minimum)
- Visual Studio 2022 Build Tools with "Desktop development with C++" and the Windows SDK

### Run in development

```powershell
cargo run -p nib-desktop

# Open the built-in writing guide
cargo run -p nib-desktop -- --sample

# Open the welcome screen
cargo run -p nib-desktop -- --welcome

# Open a file or folder directly
cargo run -p nib-desktop -- D:\path\to\notes.md
cargo run -p nib-desktop -- D:\path\to\notes
```

### Release build

```powershell
cargo build -p nib-desktop --release
cargo build -p nib-desktop --profile dist
```

The output binaries are `target\release\Nib.exe` (`release`) and `target\dist\Nib.exe` (`dist`).

### Checks and tests

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Project layout

| Path | Contents |
| --- | --- |
| `crates/nib-core/` | Core text buffer, positions, line index, and other low-level structures |
| `crates/nib-app-core/` | Document loading and encoding detection, >32 MB mmap read-only engine, atomic saving, directory tree and folder search, settings and session persistence, native WinHTTP in-app updater |
| `crates/nib-markdown/` | Markdown block splitting, outline extraction, word count / reading-time stats, task-checkbox write-back, standalone HTML export |
| `crates/nib-ui-kit/` | Design tokens, 4×2 themes and Liquid Glass palette, brand mark, icons, motion, Chinese/English i18n |
| `crates/nib-ui/` | GPUI main workbench (title bar, activity bar, sidebar, welcome screen, Live/Split/Read/Source and large-file views, settings modal, status bar) |
| `crates/nib-desktop/` | Desktop executable entry point, bundled fonts (JetBrains Mono), and icon asset packaging |
| `vendor/` | Minimal Windows platform and D3D11 renderer patches (`gpui_platform_windows`, `gpui_renderer_d3d11`) |

## Documentation

### Historical documentation (v0.1.x Win32/Direct2D archive)

> The documents below record the design decisions, milestone reports, and measurements of Nib v0.1.x (Win32 + Direct2D + DirectWrite + TSF runtime). They are kept as a historical archive only and do not represent the v0.2.0 GPUI architecture or current capabilities.

- [M0: renderer runtime decisions](docs/m0-spike.md)
- [M1: editing and large files](docs/m1-report.md)
- [M2: multi-document editing](docs/m2-report.md)
- [M3: syntax and themes](docs/m3-report.md)
- [M4: polish and release](docs/m4-report.md)
- [UI review and screenshot evidence](docs/ui-review.md)
- [Known gaps and measurement archive](docs/known-gaps.md)

## Known limitations

- Primarily targets Windows 11; Windows 10 and clean-machine installs have not yet been fully verified.
- Files above 50 MB open automatically in read-only mmap mode, with no manual way to unlock editing yet.
- No plugin system, multi-window mode, split editing, or complete accessibility tree yet.
- The Liquid Glass shell only affects chrome such as the title bar and sidebar; the content canvas always remains opaque.

## Contributing

Issues and pull requests are welcome. Before submitting:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

Released under either the [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) license, at your option.

*Nib — a small pen for Windows, written in Rust.*
