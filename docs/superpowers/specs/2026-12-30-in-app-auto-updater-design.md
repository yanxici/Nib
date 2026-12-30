# In-App Auto-Updater Design (v0.2.x GPUI)

**Date:** 2026-12-30
**Status:** Approved

## Intent & Why

Nib v0.1.x shipped a zero-dependency in-app self-updater (`crates/nib-app/src/updater.rs`, 1,183 lines) backed by native WinHTTP and pure-Rust SHA-256. When Nib migrated to the GPUI architecture in v0.2.0 and removed legacy v0.1.x in v0.2.1 (`588eda9`), the updater was dropped. Users want in-app update checking, downloading, checksum verification, and one-click installation restored in the v0.2.x GPUI workbench.

## Goals

- Restore full in-app check -> download -> SHA-256 verify -> install flow for both Installer (`Nib-Setup-{ver}.exe`) and Portable (`Nib-{ver}-portable.zip`) Windows distributions.
- Align portable detection with v0.2.x (`NibData/` directory next to `Nib.exe`) while remaining backward-compatible with legacy `portable.ini`.
- Protect unsaved documents before quitting to launch an update by routing through `WorkspaceView`'s existing sequential unsaved-tab prompt.
- Preserve zero third-party HTTP/TLS dependencies and zero cold-start penalty (`/DELAYLOAD:winhttp.dll`).
- Provide full `zh-CN` / `en-US` localization, customizable shortcut (`Ctrl+Shift+U`), Settings → General UI, non-intrusive status bar pill, and in-app confirmation modal.
- Keep `dist/` and the `v0.2.3` tag untouched (changes build cleanly on top of `v0.2.3`).

## Non-Goals / Anti-Goals

- No third-party HTTP/TLS crates (`reqwest`, `ureq`, `rustls`, etc.).
- No telemetry or background analytics; network requests only contact trusted GitHub HTTPS hosts for `yanxici/Nib` when checking or downloading updates.
- No real network requests during automated tests (`#[cfg(test)]`) or when `NIB_NO_UPDATE_CHECK` is set.
- Do not modify `packaging/nib.iss` or break `scripts/smoke_install.ps1` silent install semantics.
- Do not bump `Cargo.toml` version or overwrite `dist/` artifacts.

## Constraints

- Rust Edition 2024, `windows = "0.62.2"` with `Win32_Networking_WinHttp` enabled in `nib-app-core`.
- `crates/nib-desktop/build.rs` adds `/DELAYLOAD:winhttp.dll` and `delayimp.lib` on MSVC targets.
- `nib-ui-kit/build.rs` enforces 100% key and `{placeholder}` parity between `zh-CN.json` and `en-US.json`.
- Every HTTP request and every manual redirect hop must satisfy the GitHub HTTPS host allowlist (`github.com`, `api.github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`, `github-releases.githubusercontent.com`), with no HTTPS->HTTP downgrade and no GitHub API header leakage to CDN hosts.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` must all pass cleanly.

## Approaches Considered

1. **Port native WinHTTP + pure-Rust SHA-256 updater into `nib-app-core` (Selected)**: Reuses the proven v0.1.x design, replaces the hand-rolled JSON parser with `serde_json` (already in `nib-app-core`), enforces per-hop redirect host validation, returns structured `UpdateError` variants for live i18n, and integrates cleanly into GPUI via async background tasks.
2. **Add `reqwest` / `self_update` crate (Rejected)**: Adds dozens of transitive dependencies and bloats binary size, conflicting with Nib's minimal native-Windows architecture.
3. **Check-only + open browser release page (Rejected)**: Loses the one-click download, SHA-256 verification, and installer/portable upgrade UX that v0.1.x provided.

## Component Design

- **`crates/nib-app-core/src/updater.rs`**:
  - Constants: `CURRENT_VERSION`, `REPO_OWNER = "yanxici"`, `REPO_NAME = "Nib"`.
  - Types: `ReleaseAsset`, `ReleaseInfo`, `CheckOutcome`, `PreparedUpdate`, `UpdateError`.
  - Pure/testable functions: `is_portable_install_dir`, `is_portable_install`, `parse_semver`, `is_newer_version`, `parse_release_from_redirect`, `parse_release_json` (via `serde_json`), `select_release_asset`, `is_allowed_update_url`, `resolve_redirect_url`, `parse_sha256sums`, `sha256_file`, `build_portable_update_script`, `auto_check_disabled_by_env`.
  - Network/install entrypoints: `check_latest_release()`, `download_and_verify(&ReleaseInfo, on_progress)`, `launch_prepared_update(&PreparedUpdate)`.
  - Redirect-synthesized `SHA256SUMS.txt` treats HTTP 404 as unverified (`sha256_verified = false`) while any hash mismatch or missing entry in a present `SHA256SUMS.txt` aborts and removes the partial file.
- **`crates/nib-app-core/src/settings.rs`**:
  - Add `pub auto_check_updates: bool` to `NibSettings` defaulting to `true`.
- **`crates/nib-desktop/build.rs`**:
  - On MSVC, pass `/DELAYLOAD:winhttp.dll` and `delayimp.lib`.
- **`crates/nib-ui-kit`**:
  - Add `ActionId::CheckUpdate` (`code: "checkUpdate"`, `default: "Ctrl+Shift+U"`, `label: Key::ShortcutCheckUpdate`).
  - Add localized keys for updater status, actions, badges, confirmation dialog, toasts, and `UpdateError` messages in both `zh-CN.json` and `en-US.json`.
- **`crates/nib-ui`**:
  - New `crates/nib-ui/src/updater_ui.rs`: `UpdateState`, localized status/action/badge/error formatting helpers.
  - `WorkspaceView`: manages `update_state`, `update_confirm_open`, `pending_install_update`; spawns 3s delayed silent startup check (skipped under `#[cfg(test)]` or `NIB_NO_UPDATE_CHECK`); runs blocking WinHTTP check/download on background threads with progress updates streamed back to GPUI; integrates `confirm_install_update` with `pending_close_window` / `continue_window_close` so dirty tabs are always saved or explicitly discarded before launching the updater and closing the window; aborts `pending_install_update` on any close cancellation or save error.
  - `overlays.rs`: adds "App Updates" card to `SettingsTab::General` and `render_update_confirm_dialog`.
  - `status_bar.rs`: displays clickable update pill on the right when `Available`, `Downloading`, or `ReadyToInstall`.
- **Docs**: Update `README.md` and `README.en.md` to document in-app auto-update and the `Ctrl+Shift+U` shortcut.
