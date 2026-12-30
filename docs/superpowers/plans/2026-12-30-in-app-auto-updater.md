# In-App Auto-Updater Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Restore the native WinHTTP + SHA-256 in-app auto-updater into Nib v0.2.x (GPUI) with full i18n, portable `NibData/` detection, unsaved-document protection, and `winhttp.dll` delay-loading.

**Architecture:** Place the platform updater (`updater.rs`) and `auto_check_updates` setting in `nib-app-core` using `windows` WinHTTP + `serde_json` + pure-Rust SHA-256; expose `ActionId::CheckUpdate` and bilingual copy in `nib-ui-kit`; drive async check/download state and UI (Settings → General card, status bar pill, install confirm modal, unsaved-close handoff) in `nib-ui`; delay-load `winhttp.dll` in `nib-desktop/build.rs`.

**Tech Stack:** Rust (Edition 2024), GPUI 0.3 / gpui-component 1.0, `windows 0.62.2` (`Win32_Networking_WinHttp`), `serde_json`.

**Spec:** `docs/superpowers/specs/2026-12-30-in-app-auto-updater-design.md`

## Global Constraints

- Zero third-party HTTP/TLS crates; use `windows` `Win32_Networking_WinHttp` only.
- Delay-load `winhttp.dll` in `crates/nib-desktop/build.rs` on MSVC (`/DELAYLOAD:winhttp.dll` + `delayimp.lib`).
- Enforce GitHub HTTPS host allowlist (`github.com`, `api.github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`, `github-releases.githubusercontent.com`) on initial URLs and every redirect hop; disallow HTTPS->HTTP downgrade and userinfo (`@`).
- Portable install detection checks `NibData/` directory OR legacy `portable.ini` file next to `Nib.exe`.
- 100% key and `{placeholder}` parity between `crates/nib-ui-kit/locales/zh-CN.json` and `en-US.json`.
- Never issue real network requests under `#[cfg(test)]` or when `NIB_NO_UPDATE_CHECK` is set.
- Do not modify `dist/`, `packaging/nib.iss`, or `Cargo.toml`'s workspace version (`0.2.3`).
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` must pass.

## Review Focus

- **Redirect to untrusted host or HTTP downgrade during asset download**: `resolve_redirect_url` and `is_allowed_update_url` must reject any non-HTTPS or off-allowlist redirect hop (including protocol-relative or `@`-userinfo URLs) before connecting; pinned in Task 1 tests.
- **Release without `SHA256SUMS.txt` vs corrupted download**: Synthesized redirect releases receiving HTTP 404 for `SHA256SUMS.txt` must cleanly mark `sha256_verified = false`, while a present `SHA256SUMS.txt` with mismatching hash or missing asset entry must fail and remove the `.part` file; pinned in Task 1 tests.
- **Dirty tabs + cancelling Save/Close after clicking "Update Now"**: Cancelling the unsaved dialog (or cancelling Save As / hitting a save error) must clear `pending_install_update` so a subsequent normal window close does NOT launch the installer; pinned in Task 3 GPUI tests.
- **Portable mode with `NibData/` only (no `portable.ini`)**: v0.2 portable packages omit `portable.ini`; `is_portable_install_dir` must return `true` when `NibData/` exists and preserve `NibData/` in the generated PowerShell swap script with retry on file lock; pinned in Task 1 tests.
- **Re-triggering check/download while busy or live-switching locale during Error/Ready states**: Concurrent check/download clicks must be ignored while `Checking`/`Downloading`, and switching `zh-CN` ↔ `en-US` must immediately render localized status/error copy without stale hardcoded strings; pinned in Task 3 GPUI tests.

---

### Task 1: Core Updater Module & `auto_check_updates` Setting (`nib-app-core`)

**Files:**
- Modify: `crates/nib-app-core/Cargo.toml`
- Modify: `crates/nib-app-core/src/settings.rs`
- Create: `crates/nib-app-core/src/updater.rs`
- Modify: `crates/nib-app-core/src/lib.rs`

**Interfaces:**
- Produces:
  - `NibSettings::auto_check_updates: bool` (default `true`)
  - `nib_app_core::updater::{CURRENT_VERSION, REPO_OWNER, REPO_NAME, ReleaseAsset, ReleaseInfo, CheckOutcome, PreparedUpdate, UpdateError}`
  - `nib_app_core::updater::{is_portable_install, is_portable_install_dir, auto_check_disabled_by_env, check_latest_release, download_and_verify, launch_prepared_update}`
  - `nib_app_core::updater::{parse_semver, is_newer_version, parse_release_from_redirect, parse_release_json, select_release_asset, is_allowed_update_url, resolve_redirect_url, parse_sha256sums, sha256_file, verify_checksum_against_sums, build_portable_update_script}`

- [ ] **Step 1: Add failing `auto_check_updates` setting tests in `crates/nib-app-core/src/settings.rs`**

Add unit tests asserting `NibSettings::default().auto_check_updates == true`, legacy JSON without the field defaults to `true`, and `false` round-trips cleanly.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p nib-app-core settings::tests`
Expected: FAIL (compile error: no field `auto_check_updates` on `NibSettings`).

- [ ] **Step 3: Add `auto_check_updates: bool` to `NibSettings` and verify green**

Add `pub auto_check_updates: bool` (default `true`) in `crates/nib-app-core/src/settings.rs`.
Run: `cargo test -p nib-app-core settings::tests`
Expected: PASS.

- [ ] **Step 4: Enable `Win32_Networking_WinHttp` and create `crates/nib-app-core/src/updater.rs` with failing tests first (stubbed functions -> RED -> full implementation -> GREEN)**

Enable `"Win32_Networking_WinHttp"` in `crates/nib-app-core/Cargo.toml` under Windows dependencies. Create `crates/nib-app-core/src/updater.rs` with unit tests covering:
- FIPS 180-4 SHA-256 test vectors + `sha256_file`
- `parse_semver` & `is_newer_version` (v-prefix, prerelease strip, multi-digit patch)
- `parse_release_json` (via `serde_json`, invalid tag rejection) & `select_release_asset`
- `parse_release_from_redirect` (valid tag, `/releases` no-release, `synthesized_from_redirect == true`)
- `is_allowed_update_url` & `resolve_redirect_url` (valid allowlist hosts, relative redirect, rejects `http://`, `@` userinfo, off-allowlist host)
- `parse_sha256sums` & `verify_checksum_against_sums` (valid match, mismatch deletes/errors, missing entry errors, 404 on synthesized returns `Ok(false)`, 404 on explicit API asset returns `Err`)
- `is_portable_install_dir` (`NibData/` dir -> true, `portable.ini` -> true, empty dir -> false)
- `build_portable_update_script` (preserves `NibData` and `portable.ini`, includes retry loop, escapes single quotes in paths)

Verify RED with stubbed bodies, then implement full WinHTTP (manual redirect loop up to 5 hops with per-hop allowlist check, no API headers forwarded to CDN) + pure-Rust SHA-256 + installer/portable launcher, and export from `crates/nib-app-core/src/lib.rs`.

- [ ] **Step 5: Run `nib-app-core` tests and commit**

Run: `cargo test -p nib-app-core`
Expected: PASS (all existing + new updater & settings tests green).

```bash
git add crates/nib-app-core/Cargo.toml crates/nib-app-core/src/lib.rs crates/nib-app-core/src/settings.rs crates/nib-app-core/src/updater.rs
git commit -m "Feat: restore native WinHTTP auto-updater and auto_check_updates setting in nib-app-core"
```

---

### Task 2: Shortcuts, Bilingual i18n, and WinHTTP Delay-Load (`nib-ui-kit` & `nib-desktop`)

**Files:**
- Modify: `crates/nib-ui-kit/locales/zh-CN.json`
- Modify: `crates/nib-ui-kit/locales/en-US.json`
- Modify: `crates/nib-ui-kit/src/shortcuts.rs`
- Modify: `crates/nib-desktop/build.rs`

**Interfaces:**
- Produces:
  - `ActionId::CheckUpdate` (`code: "checkUpdate"`, `default: "Ctrl+Shift+U"`, `label: Key::ShortcutCheckUpdate`)
  - All `SettingsUpdate*`, `UpdateStatus*`, `UpdateAction*`, `UpdateBadge*`, `UpdateDialog*`, `UpdateToast*`, `UpdateErr*`, `ShortcutCheckUpdate` i18n keys in `Key`
  - `/DELAYLOAD:winhttp.dll` + `delayimp.lib` linker flags for Windows MSVC binaries

- [ ] **Step 1: Add failing test for `ActionId::CheckUpdate` in `crates/nib-ui-kit/src/shortcuts.rs`**

Update `defaults_are_unique_and_dispatch_every_action` to assert `SHORTCUTS.len() == 18` and `effective(&overrides, ActionId::CheckUpdate) == "Ctrl+Shift+U"`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p nib-ui-kit shortcuts::tests`
Expected: FAIL (`ActionId::CheckUpdate` missing).

- [ ] **Step 3: Add `zh-CN.json` & `en-US.json` updater keys, add `ActionId::CheckUpdate` to `shortcuts.rs`, and add `/DELAYLOAD:winhttp.dll` in `crates/nib-desktop/build.rs`**

Add all localized strings symmetrically to both locale JSON files (build script validates exact key & placeholder parity). Add `ActionId::CheckUpdate` to `ActionId` and `SHORTCUTS` (and handle exhaustive match if needed in `nib-ui` in Task 3 — note: verify `nib-ui-kit` passes immediately, and defer workspace build until Task 3 wires the `ActionId::CheckUpdate` arm in `workspace.rs`, OR add a placeholder/wire together cleanly).
Note: Since `workspace.rs` matches exhaustively on `ActionId`, `cargo test -p nib-ui-kit` compiles independently without `nib-ui`.

- [ ] **Step 4: Run `nib-ui-kit` tests**

Run: `cargo test -p nib-ui-kit`
Expected: PASS (i18n build checks + all shortcut tests green).

- [ ] **Step 5: Commit**

```bash
git add crates/nib-ui-kit/locales/zh-CN.json crates/nib-ui-kit/locales/en-US.json crates/nib-ui-kit/src/shortcuts.rs crates/nib-desktop/build.rs
git commit -m "Feat: add CheckUpdate shortcut, bilingual updater copy, and WinHTTP delay-load"
```

---

### Task 3: GPUI Updater State, Settings Card, Status Bar Pill, Confirm Dialog & Tests (`nib-ui`)

**Files:**
- Create: `crates/nib-ui/src/updater_ui.rs`
- Modify: `crates/nib-ui/src/lib.rs`
- Modify: `crates/nib-ui/src/workspace.rs`
- Modify: `crates/nib-ui/src/overlays.rs`
- Modify: `crates/nib-ui/src/status_bar.rs`
- Modify: `crates/nib-ui/src/tests.rs`

**Interfaces:**
- Consumes: Task 1 (`nib_app_core::updater::*`, `NibSettings::auto_check_updates`), Task 2 (`ActionId::CheckUpdate`, updater i18n `Key`s).
- Produces:
  - `nib_ui::updater_ui::{UpdateState, UpdateSettingsPresentation, update_badge_text, update_error_text, update_settings_presentation}`
  - `WorkspaceView` methods: `trigger_update_action`, `start_update_check`, `start_update_download`, `apply_check_outcome`, `apply_download_progress`, `apply_download_result`, `open_update_confirm`, `dismiss_update_confirm`, `confirm_install_update`, `toggle_auto_check_updates`
  - `overlays::render_update_confirm_dialog` and Settings → General "App Updates" card
  - Clickable status bar pill in `status_bar::render_status_bar`

- [ ] **Step 1: Write failing unit tests in `crates/nib-ui/src/updater_ui.rs` and failing GPUI tests in `crates/nib-ui/src/tests.rs`**

Tests to add:
1. `updater_ui::tests`: status/action/badge/error formatting for every `UpdateState` and `UpdateError` variant in both `Locale::ZhCn` and `Locale::EnUs` (no unfilled `{...}` placeholders; badge is `None` for Idle/Checking/UpToDate/NoRelease/Error and `Some(...)` for Available/Downloading/ReadyToInstall).
2. `tests.rs` GPUI tests:
   - `updater_check_download_and_confirm_flow_with_locale_switch`: verifies `Available` -> `Downloading` -> `ReadyToInstall` opens confirm modal, switching `zh-CN` ↔ `en-US` re-renders localized text, `Esc` dismisses confirm modal, and busy states ignore duplicate check triggers.
   - `updater_install_prompts_unsaved_tabs_and_clears_pending_on_cancel`: verifies clicking confirm with a dirty tab activates `pending_close_window` + `pending_close_tab_id` + `pending_install_update`, and calling `cancel_pending_close` clears `pending_install_update` so a later close does not launch an update.
   - `updater_settings_toggle_and_render_smoke`: verifies Settings → General and status bar pill render cleanly with `draw(vcx)` across `Idle`, `Available`, `Downloading`, `ReadyToInstall`, and `Error` states, and toggling `auto_check_updates` persists on `settings`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p nib-ui updater`
Expected: FAIL (missing `updater_ui` module and `WorkspaceView` updater methods).

- [ ] **Step 3: Implement `updater_ui.rs`, `workspace.rs`, `overlays.rs`, `status_bar.rs`**

- Create `crates/nib-ui/src/updater_ui.rs` with `UpdateState`, `UpdateSettingsPresentation`, `update_badge_text`, `update_error_text`, `update_settings_presentation`.
- Wire `WorkspaceView`:
  - Add `update_state`, `update_confirm_open`, `pending_install_update`.
  - In `WorkspaceView::new`: schedule 3s delayed silent startup check ONLY when `#[cfg(not(test))]`, `settings.auto_check_updates`, and `!auto_check_disabled_by_env()`.
  - Spawn blocking WinHTTP check/download via `std::thread::Builder` sending progress/results through an `mpsc` / async channel back to a `cx.spawn` task so GPUI UI stays 100% responsive and updates smoothly.
  - Handle `ActionId::CheckUpdate` in `handle_key_down`, `Esc` dismissal for `update_confirm_open`, and modal guard `|| self.update_confirm_open`.
  - Introduce `abort_pending_window_close(&mut self)` to clear both `pending_close_window` and `pending_install_update` across all cancel/error sites, and launch `pending_install_update` inside `continue_window_close` (only closing if `launch_prepared_update` returns `Ok(())`).
- Update `overlays.rs`:
  - In `SettingsTab::General`, render both the Language card and the new "App Updates" card (version + status + primary/ghost action button, plus `auto_check_updates` segmented toggle).
  - Add `render_update_confirm_dialog` using `surface_card(p, RADIUS_XL)` and `motion::presence_fade("nib-update-confirm-fade", ...)` in `workspace.rs::render`.
- Update `status_bar.rs`:
  - Pass `cx: &mut Context<WorkspaceView>` into `render_status_bar` and render a clickable accent pill on the right when `update_badge_text` is `Some(...)` (calls `this.trigger_update_action(window, cx)` on click).
- Ensure `overlays.rs` & `tests.rs` assertions stay green (update any `SHORTCUTS.len() == 17` checks if present).

- [ ] **Step 4: Run `nib-ui` tests and commit**

Run: `cargo test -p nib-ui`
Expected: PASS (all existing + new updater tests green).

```bash
git add crates/nib-ui/src/lib.rs crates/nib-ui/src/updater_ui.rs crates/nib-ui/src/workspace.rs crates/nib-ui/src/overlays.rs crates/nib-ui/src/status_bar.rs crates/nib-ui/src/tests.rs
git commit -m "Feat: integrate in-app auto-updater UI, status bar pill, shortcut, and install confirmation"
```

---

### Task 4: Documentation & Full Workspace Verification

**Files:**
- Modify: `README.md`
- Modify: `README.en.md`

- [ ] **Step 1: Update `README.md` and `README.en.md`**

Document in-app auto-update (startup auto-check toggle in Settings → General, `Ctrl+Shift+U` shortcut, GitHub Releases check, SHA-256 verification, installer/portable upgrade preserving `NibData/`, and 18 customizable shortcuts).

- [ ] **Step 2: Run full CI verification suite**

Run:
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo build -p nib-desktop`
Expected: All exit 0 with zero warnings and zero failures. Verify `winhttp.dll` is in the delay-load import table if `dumpbin` is available (or inspect build output cleanly).

- [ ] **Step 3: Commit docs**

```bash
git add README.md README.en.md
git commit -m "Docs: document restored in-app auto-update feature and Ctrl+Shift+U shortcut"
```
