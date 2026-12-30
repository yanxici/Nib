use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[cfg(not(test))]
use nib_app_core::auto_check_disabled_by_env;
use nib_app_core::{
    ASYNC_LOAD_THRESHOLD_BYTES, CheckOutcome, DISABLE_SYNTAX_HIGHLIGHT_BYTES, FileEntry,
    HexInspector, LargeMmapFile, LoadPhase, LoadProgress, LoadedFile, NameError, NibSettings,
    PreparedUpdate, ReleaseInfo, SearchHit, SessionState, StreamEvent, UnsupportedFileInfo,
    UpdateError, ViewMode, check_latest_release, create_dir_in, create_file_in,
    delete_entry_to_trash, download_and_verify, inspect_file, is_extractable_document_kind,
    launch_prepared_update, list_directory, load_file, load_file_with_progress,
    open_with_default_app, record_recent, rename_entry, reveal_in_explorer, save_file_atomic,
    search_folder, spawn_file_stream, validate_entry_name,
};
use nib_markdown::{
    block_index_for_offset, compute_stats, export_standalone_html, toggle_heading_line,
    try_replace_block, wrap_inline,
};
use nib_ui_kit::{
    i18n::{Key, Locale, fill, t},
    icons::{Ico, glyph},
    motion,
    primitives::{BadgeTone, ambient_backdrop, badge_pill, surface_card},
    shortcuts::{ActionId, Bindings, Chord, SHORTCUTS, effective},
    theme::{LINE_XS, Palette, RADIUS_MD, TEXT_XS},
    ui_kit::*,
};

use crate::{
    activity_bar::render_activity_bar,
    context_menu::{
        ContextMenuState, ContextMenuTarget, FileDialogState, MenuAction, render_context_menu,
        render_file_dialog,
    },
    doc_tab::{DocTab, TabSpecialState, TabStreamState},
    live_view::render_editor_stage,
    overlays::{
        render_settings_modal, render_toast, render_unsaved_dialog, render_update_confirm_dialog,
    },
    sample::sample_markdown,
    shortcuts_state::{SettingsUiState, commit_override, shortcut_error_text},
    sidebar::render_sidebar,
    status_bar::render_status_bar,
    title_bar::render_title_bar,
    updater_ui::{UpdateState, update_error_text},
    welcome::render_welcome,
};

/// Sentinel tab-id used to tag file-dialog input subscriptions inside `_subscriptions`.
const DIALOG_SUB_TAG: u64 = u64::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftPanel {
    Files,
    Outline,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Typography,
    Shortcuts,
    General,
}

pub struct WorkspaceView {
    pub focus_handle: FocusHandle,
    pub settings: NibSettings,
    pub session: SessionState,
    pub tabs: Vec<DocTab>,
    pub active_tab: Option<usize>,
    pub next_tab_id: u64,
    pub left_panel: Option<LeftPanel>,
    pub expanded_dirs: HashSet<PathBuf>,
    pub cached_dirs: HashMap<PathBuf, Vec<FileEntry>>,
    pub tree_revision: u64,
    pub focus_mode: bool,
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub settings_ui: SettingsUiState,
    pub find_open: bool,
    pub find_match_case: bool,
    pub pending_close_tab_id: Option<u64>,
    pub pending_close_window: bool,
    pub closing_confirmed: bool,
    pub suppress_next_escape: bool,
    pub toast: Option<(String, bool, u64)>,
    pub toast_seq: u64,
    pub file_filter_input: Entity<InputState>,
    pub folder_search_input: Entity<InputState>,
    pub folder_search_hits: Vec<SearchHit>,
    pub find_input: Entity<InputState>,
    pub replace_input: Entity<InputState>,
    pub tab_scroll: ScrollHandle,
    pub resize_drag_start: Option<(f32, f32)>,
    pub context_menu: Option<ContextMenuState>,
    pub file_dialog: Option<FileDialogState>,
    pub update_state: UpdateState,
    pub update_confirm_open: bool,
    pub pending_install_update: Option<PreparedUpdate>,
    _subscriptions: Vec<(Option<u64>, Subscription)>,
}

impl WorkspaceView {
    pub fn new(
        initial_paths: Vec<PathBuf>,
        open_sample: bool,
        open_welcome: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut settings = NibSettings::load();
        deduplicate_shortcuts(&mut settings.shortcuts);
        let session = SessionState::load();
        Palette::apply(&settings, window, cx);
        let lang = Locale::parse(&settings.locale);

        let file_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(lang, Key::FilesFilterPlaceholder))
        });
        let folder_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t(lang, Key::SearchPlaceholder)));
        let find_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t(lang, Key::FindPlaceholder)));
        let replace_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t(lang, Key::ReplacePlaceholder)));

        let mut shortcut_inputs = BTreeMap::new();
        for def in SHORTCUTS {
            let value = effective(&settings.shortcuts, def.id);
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
            shortcut_inputs.insert(def.code, input);
        }

        let mut subs: Vec<(Option<u64>, Subscription)> = Vec::new();
        subs.push((
            None,
            cx.subscribe(&file_filter_input, |_this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ));
        subs.push((
            None,
            cx.subscribe(&folder_search_input, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                    let q = input.read(cx).value().to_string();
                    this.folder_search_hits = this
                        .session
                        .workspace_folder
                        .as_deref()
                        .map(|root| search_folder(root, &q, 120))
                        .unwrap_or_default();
                    cx.notify();
                }
            }),
        ));
        subs.push((
            None,
            cx.subscribe_in(
                &find_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => this.refresh_find_matches(cx),
                    InputEvent::PressEnter { shift, .. } => {
                        this.step_find_match(if *shift { -1 } else { 1 }, window, cx);
                    }
                    _ => {}
                },
            ),
        ));

        let left_panel = if settings.sidebar_open {
            Some(LeftPanel::Files)
        } else {
            None
        };

        let mut view = Self {
            focus_handle: cx.focus_handle(),
            settings,
            session,
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 1,
            left_panel,
            expanded_dirs: HashSet::new(),
            cached_dirs: HashMap::new(),
            tree_revision: 0,
            focus_mode: false,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            settings_ui: SettingsUiState {
                inputs: shortcut_inputs,
                error: None,
                scroll: ScrollHandle::default(),
            },
            find_open: false,
            find_match_case: false,
            pending_close_tab_id: None,
            pending_close_window: false,
            closing_confirmed: false,
            suppress_next_escape: false,
            toast: None,
            toast_seq: 0,
            file_filter_input,
            folder_search_input,
            folder_search_hits: Vec::new(),
            find_input,
            replace_input,
            tab_scroll: ScrollHandle::default(),
            resize_drag_start: None,
            context_menu: None,
            file_dialog: None,
            update_state: UpdateState::Idle,
            update_confirm_open: false,
            pending_install_update: None,
            _subscriptions: subs,
        };

        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak_close
                .update(cx, |this, cx| this.handle_window_should_close(window, cx))
                .unwrap_or(true)
        });

        let win_handle = window.window_handle();
        let weak_esc = cx.entity().downgrade();
        let esc_sub = cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() == win_handle && ev.keystroke.key == "escape" {
                let _ = weak_esc.update(cx, |this, cx| {
                    this.suppress_next_escape = this.is_any_input_composing(cx);
                });
            }
        });
        view._subscriptions.push((None, esc_sub));

        for def in SHORTCUTS {
            let Some(input) = view.settings_ui.inputs.get(def.code).cloned() else {
                continue;
            };
            let code = def.code;
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this, input, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        let value = input.read(cx).value().to_string();
                        this.commit_shortcut_text(code, &value, window, cx);
                    }
                },
            );
            view._subscriptions.push((None, sub));
        }

        let had_cli_paths = !initial_paths.is_empty();
        for p in initial_paths {
            if p.is_dir() {
                view.session.workspace_folder = Some(p);
            } else {
                view.open_file_path(p, window, cx);
            }
        }

        if open_sample {
            view.open_sample_guide(window, cx);
            view.left_panel = Some(LeftPanel::Outline);
        } else if open_welcome {
            view.active_tab = None;
        } else if !had_cli_paths {
            let restore = view.session.open_files.clone();
            let saved_active = view.session.active_index;
            for p in restore {
                if p.is_file() {
                    view.open_file_path(p, window, cx);
                }
            }
            if !view.tabs.is_empty() {
                view.active_tab = Some(saved_active.min(view.tabs.len() - 1));
            }
        }

        view.refresh_dir_cache_silent();

        #[cfg(not(test))]
        if view.settings.auto_check_updates && !auto_check_disabled_by_env() {
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let _ = weak.update(cx, |this, cx| {
                    if this.settings.auto_check_updates
                        && matches!(this.update_state, UpdateState::Idle)
                    {
                        this.start_update_check(true, cx);
                    }
                });
            })
            .detach();
        }

        view
    }

    pub fn locale(&self) -> Locale {
        Locale::parse(&self.settings.locale)
    }

    pub fn active_tab(&self) -> Option<&DocTab> {
        self.active_tab.and_then(|idx| self.tabs.get(idx))
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut DocTab> {
        self.active_tab.and_then(|idx| self.tabs.get_mut(idx))
    }

    #[cfg(test)]
    pub(crate) fn subscription_count(&self) -> usize {
        self._subscriptions.len()
    }

    fn alloc_tab_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    fn subscribe_editor(
        &mut self,
        tab_id: u64,
        editor: &Entity<EditorState>,
        cx: &mut Context<Self>,
    ) {
        let sub = cx.subscribe(editor, move |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change)
                && let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id)
                && tab.pull_from_editor(cx)
            {
                let target_rev = tab.revision;
                cx.spawn(async move |weak, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id)
                            && tab.revision == target_rev
                        {
                            tab.sync_derived_for_mode(cx);
                            cx.notify();
                        }
                    });
                })
                .detach();
                cx.notify();
            }
        });
        self._subscriptions.push((Some(tab_id), sub));
    }

    fn refresh_dir_cache_silent(&mut self) {
        self.cached_dirs.clear();
        let Some(root) = self.session.workspace_folder.clone() else {
            return;
        };
        self.cached_dirs.insert(root.clone(), list_directory(&root));
        for dir in &self.expanded_dirs {
            if !self.cached_dirs.contains_key(dir) {
                self.cached_dirs.insert(dir.clone(), list_directory(dir));
            }
        }
    }

    pub fn refresh_dir_cache(&mut self, cx: &mut Context<Self>) {
        self.refresh_dir_cache_silent();
        self.tree_revision = self.tree_revision.wrapping_add(1);
        cx.notify();
    }

    pub fn toggle_dir_expanded(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !self.expanded_dirs.remove(&dir) {
            self.expanded_dirs.insert(dir.clone());
            self.cached_dirs
                .entry(dir.clone())
                .or_insert_with(|| list_directory(&dir));
        }
        cx.notify();
    }

    fn invalidate_dir_for_path(&mut self, path: &Path) {
        if let Some(parent) = path.parent() {
            let parent_buf = parent.to_path_buf();
            if self.cached_dirs.contains_key(&parent_buf) {
                self.cached_dirs.insert(parent_buf, list_directory(parent));
            }
        }
    }

    pub fn open_context_menu(
        &mut self,
        target: ContextMenuTarget,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Ensure Esc reaches the root capture handler even if no input was focused.
        self.focus_handle.focus(window, cx);
        let seq = self
            .context_menu
            .as_ref()
            .map(|m| m.seq.wrapping_add(1))
            .unwrap_or(1);
        self.context_menu = Some(ContextMenuState {
            target,
            position,
            seq,
        });
        cx.notify();
    }

    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn run_menu_action(
        &mut self,
        action: MenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            MenuAction::OpenFile(path) => {
                self.open_file_path(path, window, cx);
            }
            MenuAction::OpenDefault(path) => self.open_path_external(&path, cx),
            MenuAction::Reveal(path) => self.reveal_path_in_explorer(&path, cx),
            MenuAction::NewFile(dir) => self.open_create_file_dialog(dir, window, cx),
            MenuAction::NewFolder(dir) => self.open_create_folder_dialog(dir, window, cx),
            MenuAction::Refresh => self.refresh_dir_cache(cx),
            MenuAction::Rename(path, is_dir) => {
                self.open_rename_dialog(path, is_dir, window, cx);
            }
            MenuAction::CopyPath(path) => self.copy_path_to_clipboard(&path, cx),
            MenuAction::CopyText(text) => self.copy_text_to_clipboard(&text, cx),
            MenuAction::Delete(path, is_dir) => self.open_delete_dialog(path, is_dir, cx),
            MenuAction::CloseTab(tab_id) => {
                if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                    self.request_close_tab(idx, window, cx);
                }
            }
            MenuAction::CloseOtherTabs(tab_id) => self.close_other_tabs(tab_id, window, cx),
            MenuAction::CloseTabsLeft(tab_id) => self.close_tabs_left(tab_id, window, cx),
            MenuAction::CloseTabsRight(tab_id) => self.close_tabs_right(tab_id, window, cx),
            MenuAction::CloseSavedTabs => self.close_saved_tabs(window, cx),
            MenuAction::CloseAllTabs => self.close_all_tabs(window, cx),
            MenuAction::NewDoc => self.new_document(window, cx),
            MenuAction::OpenFileDialog => self.prompt_open_file(window, cx),
        }
    }

    pub fn open_path_external(&mut self, path: &Path, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        match open_with_default_app(path) {
            Ok(()) => {
                let msg = fill(
                    t(self.locale(), Key::ToastOpenedExternal),
                    &[("name", &name)],
                );
                self.show_toast(msg, false, cx);
            }
            Err(err) => {
                let msg = fill(
                    t(self.locale(), Key::ToastOpError),
                    &[("err", &err.to_string())],
                );
                self.show_toast(msg, true, cx);
            }
        }
    }

    pub fn reveal_path_in_explorer(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Err(err) = reveal_in_explorer(path) {
            let msg = fill(
                t(self.locale(), Key::ToastOpError),
                &[("err", &err.to_string())],
            );
            self.show_toast(msg, true, cx);
        }
    }

    pub fn copy_path_to_clipboard(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.copy_text_to_clipboard(&path.display().to_string(), cx);
    }

    pub fn copy_text_to_clipboard(&mut self, text: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.show_toast(t(self.locale(), Key::ToastCopied).to_owned(), false, cx);
    }

    fn close_tab_ids_safely(&mut self, ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let mut first_dirty: Option<u64> = None;
        for tab_id in ids {
            let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
                continue;
            };
            self.tabs[idx].commit_active_block(window, cx);
            if self.tabs[idx].dirty {
                if first_dirty.is_none() {
                    first_dirty = Some(tab_id);
                }
                continue;
            }
            self.tabs[idx].cancel_loading();
            self.force_close_tab(idx, window, cx);
        }
        if let Some(dirty_id) = first_dirty
            && let Some(idx) = self.tabs.iter().position(|t| t.id == dirty_id)
        {
            self.abort_pending_window_close();
            self.pending_close_tab_id = Some(dirty_id);
            self.active_tab = Some(idx);
            cx.notify();
        }
    }

    pub fn close_other_tabs(&mut self, keep_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let others: Vec<u64> = self
            .tabs
            .iter()
            .filter(|t| t.id != keep_id)
            .map(|t| t.id)
            .collect();
        self.close_tab_ids_safely(others, window, cx);
    }

    pub fn close_tabs_left(&mut self, anchor_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(anchor_idx) = self.tabs.iter().position(|t| t.id == anchor_id) else {
            return;
        };
        let left: Vec<u64> = self.tabs[..anchor_idx].iter().map(|t| t.id).collect();
        self.close_tab_ids_safely(left, window, cx);
    }

    pub fn close_tabs_right(
        &mut self,
        anchor_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(anchor_idx) = self.tabs.iter().position(|t| t.id == anchor_id) else {
            return;
        };
        let right: Vec<u64> = self.tabs[anchor_idx + 1..].iter().map(|t| t.id).collect();
        self.close_tab_ids_safely(right, window, cx);
    }

    pub fn close_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
        self.close_tab_ids_safely(all, window, cx);
    }

    pub fn close_saved_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved: Vec<u64> = self
            .tabs
            .iter()
            .filter(|t| !t.dirty)
            .map(|t| t.id)
            .collect();
        for tab_id in saved {
            if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                self.tabs[idx].cancel_loading();
                self.force_close_tab(idx, window, cx);
            }
        }
    }

    fn install_dialog_input(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._subscriptions
            .retain(|(tid, _)| *tid != Some(DIALOG_SUB_TAG));
        let sub = cx.subscribe_in(
            input,
            window,
            |this, _input, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.submit_file_dialog(window, cx),
                InputEvent::Change => {
                    this.clear_dialog_error();
                    cx.notify();
                }
                _ => {}
            },
        );
        self._subscriptions.push((Some(DIALOG_SUB_TAG), sub));
    }

    fn clear_dialog_error(&mut self) {
        match &mut self.file_dialog {
            Some(FileDialogState::CreateFile { error, .. })
            | Some(FileDialogState::CreateFolder { error, .. })
            | Some(FileDialogState::Rename { error, .. }) => *error = None,
            _ => {}
        }
    }

    fn set_dialog_error(&mut self, msg: String) {
        match &mut self.file_dialog {
            Some(FileDialogState::CreateFile { error, .. })
            | Some(FileDialogState::CreateFolder { error, .. })
            | Some(FileDialogState::Rename { error, .. }) => *error = Some(msg),
            _ => {}
        }
    }

    pub fn open_create_file_dialog(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.locale();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(lang, Key::DialogNewFilePlaceholder))
        });
        self.install_dialog_input(&input, window, cx);
        input.update(cx, |st, cx| st.focus(window, cx));
        self.file_dialog = Some(FileDialogState::CreateFile {
            dir,
            input,
            error: None,
        });
        cx.notify();
    }

    pub fn open_create_folder_dialog(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.locale();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(lang, Key::DialogNewFolderPlaceholder))
        });
        self.install_dialog_input(&input, window, cx);
        input.update(cx, |st, cx| st.focus(window, cx));
        self.file_dialog = Some(FileDialogState::CreateFolder {
            dir,
            input,
            error: None,
        });
        cx.notify();
    }

    pub fn open_rename_dialog(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.locale();
        let current = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t(lang, Key::DialogRenamePlaceholder))
                .default_value_at_end(current, cx)
        });
        self.install_dialog_input(&input, window, cx);
        input.update(cx, |st, cx| st.focus(window, cx));
        self.file_dialog = Some(FileDialogState::Rename {
            path,
            is_dir,
            input,
            error: None,
        });
        cx.notify();
    }

    pub fn open_delete_dialog(&mut self, path: PathBuf, is_dir: bool, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let has_dirty_tabs = self.tabs.iter().any(|t| {
            t.dirty
                && t.path
                    .as_deref()
                    .is_some_and(|p| path_matches_or_inside(p, &path))
        });
        self.file_dialog = Some(FileDialogState::ConfirmDelete {
            path,
            name,
            is_dir,
            has_dirty_tabs,
        });
        cx.notify();
    }

    pub fn close_file_dialog(&mut self, cx: &mut Context<Self>) {
        let had = self.file_dialog.take().is_some();
        self._subscriptions
            .retain(|(tid, _)| *tid != Some(DIALOG_SUB_TAG));
        if had {
            cx.notify();
        }
    }

    fn close_file_dialog_silent(&mut self) {
        self.file_dialog = None;
        self._subscriptions
            .retain(|(tid, _)| *tid != Some(DIALOG_SUB_TAG));
    }

    pub(crate) fn submit_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        enum Pending {
            CreateFile(PathBuf, String),
            CreateFolder(PathBuf, String),
            Rename(PathBuf, String),
        }
        let pending = match &self.file_dialog {
            Some(FileDialogState::CreateFile { dir, input, .. }) => {
                Pending::CreateFile(dir.clone(), input.read(cx).value().to_string())
            }
            Some(FileDialogState::CreateFolder { dir, input, .. }) => {
                Pending::CreateFolder(dir.clone(), input.read(cx).value().to_string())
            }
            Some(FileDialogState::Rename { path, input, .. }) => {
                Pending::Rename(path.clone(), input.read(cx).value().to_string())
            }
            Some(FileDialogState::ConfirmDelete { path, .. }) => {
                let path = path.clone();
                self.confirm_delete_from_dialog(&path, window, cx);
                return;
            }
            None => return,
        };
        let lang = self.locale();
        let raw_name = match &pending {
            Pending::CreateFile(_, n) | Pending::CreateFolder(_, n) | Pending::Rename(_, n) => {
                n.clone()
            }
        };
        let name = match validate_name_text(lang, &raw_name) {
            Ok(name) => name,
            Err(msg) => {
                self.set_dialog_error(msg);
                cx.notify();
                return;
            }
        };
        match pending {
            Pending::CreateFile(dir, _) => match create_file_in(&dir, &name) {
                Ok(new_path) => {
                    self.close_file_dialog_silent();
                    self.refresh_dir_cache(cx);
                    let msg = fill(t(lang, Key::ToastCreated), &[("name", &name)]);
                    self.show_toast(msg, false, cx);
                    self.open_file_path(new_path, window, cx);
                    cx.notify();
                }
                Err(err) => {
                    let msg = fill(t(lang, Key::ToastOpError), &[("err", &err.to_string())]);
                    self.show_toast(msg, true, cx);
                }
            },
            Pending::CreateFolder(dir, _) => match create_dir_in(&dir, &name) {
                Ok(new_dir) => {
                    self.close_file_dialog_silent();
                    self.expanded_dirs.insert(dir);
                    self.expanded_dirs.insert(new_dir);
                    self.refresh_dir_cache(cx);
                    let msg = fill(t(lang, Key::ToastCreated), &[("name", &name)]);
                    self.show_toast(msg, false, cx);
                    cx.notify();
                }
                Err(err) => {
                    let msg = fill(t(lang, Key::ToastOpError), &[("err", &err.to_string())]);
                    self.show_toast(msg, true, cx);
                }
            },
            Pending::Rename(path, _) => {
                self.close_file_dialog_silent();
                self.rename_path_confirmed(&path, &name, window, cx);
            }
        }
    }

    pub(crate) fn confirm_delete_from_dialog(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_dialog.is_none() {
            return;
        }
        self.close_file_dialog_silent();
        let path = path.to_path_buf();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());

        #[derive(Clone)]
        enum ReleaseKind {
            Large,
            Hex(UnsupportedFileInfo),
            Loading(u64),
        }

        // Windows handle safety: release OS file handles (mmap / hex / in-flight load)
        // WITHOUT closing tabs yet, so a failed delete never drops dirty unsaved edits.
        let mut released: Vec<(u64, ReleaseKind)> = Vec::new();
        let mut affected: Vec<u64> = Vec::new();
        for tab in &mut self.tabs {
            let Some(p) = tab.path.as_deref() else {
                continue;
            };
            if !path_matches_or_inside(p, &path) {
                continue;
            }
            affected.push(tab.id);
            if let TabSpecialState::Loading { byte_len, .. } = &tab.special_state {
                let len = *byte_len;
                tab.cancel_loading();
                released.push((tab.id, ReleaseKind::Loading(len)));
            }
            if let TabSpecialState::HexInspect { info, .. } = &tab.special_state {
                let info = info.clone();
                tab.exit_hex_inspect();
                released.push((tab.id, ReleaseKind::Hex(info)));
            }
            if tab.large_file.is_some() {
                tab.large_file = None;
                released.push((tab.id, ReleaseKind::Large));
            }
        }

        match delete_entry_to_trash(&path) {
            Ok(()) => {
                for tab_id in affected {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.force_close_tab(idx, window, cx);
                    }
                }
                self.expanded_dirs
                    .retain(|d| !path_matches_or_inside(d, &path));
                self.session
                    .recent_files
                    .retain(|rf| !path_matches_or_inside(rf, &path));
                self.persist_session();
                self.refresh_dir_cache(cx);
                let msg = fill(t(self.locale(), Key::ToastDeleted), &[("name", &name)]);
                self.show_toast(msg, false, cx);
            }
            Err(err) => {
                // Delete failed: keep all open (including dirty) tabs and restore released handles.
                let mut restart_loads: Vec<(u64, PathBuf, Arc<LoadProgress>)> = Vec::new();
                for (tab_id, kind) in released {
                    let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
                        continue;
                    };
                    let Some(p) = tab.path.clone() else {
                        continue;
                    };
                    match kind {
                        ReleaseKind::Large => {
                            if let Ok(mmap) = LargeMmapFile::open(&p) {
                                tab.large_file = Some(Arc::new(mmap));
                            }
                        }
                        ReleaseKind::Hex(info) => {
                            if let Ok(hex) = HexInspector::open(&p) {
                                tab.special_state = TabSpecialState::HexInspect {
                                    info,
                                    hex: Arc::new(hex),
                                    scroll: UniformListScrollHandle::new(),
                                };
                            }
                        }
                        ReleaseKind::Loading(byte_len) => {
                            let progress = LoadProgress::new(byte_len);
                            tab.special_state = TabSpecialState::Loading {
                                byte_len,
                                progress: progress.clone(),
                            };
                            restart_loads.push((tab_id, p, progress));
                        }
                    }
                }
                for (tab_id, p, progress) in restart_loads {
                    self.spawn_async_load(tab_id, p, progress, window, cx);
                }
                let msg = fill(
                    t(self.locale(), Key::ToastOpError),
                    &[("err", &err.to_string())],
                );
                self.show_toast(msg, true, cx);
            }
        }
        cx.notify();
    }

    fn rename_path_confirmed(
        &mut self,
        old_path: &Path,
        new_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[derive(Clone)]
        enum Reattach {
            Large,
            Hex(UnsupportedFileInfo),
            Loading(u64),
        }

        // Release all OS handles on affected tabs before renaming.
        let mut reattach: Vec<(u64, Reattach)> = Vec::new();
        for tab in &mut self.tabs {
            let Some(p) = tab.path.as_deref() else {
                continue;
            };
            if !path_matches_or_inside(p, old_path) {
                continue;
            }
            if let TabSpecialState::Loading { byte_len, .. } = &tab.special_state {
                let len = *byte_len;
                tab.cancel_loading();
                reattach.push((tab.id, Reattach::Loading(len)));
            }
            if let TabSpecialState::HexInspect { info, .. } = &tab.special_state {
                let info = info.clone();
                tab.exit_hex_inspect();
                reattach.push((tab.id, Reattach::Hex(info)));
            }
            if tab.large_file.is_some() {
                tab.large_file = None;
                reattach.push((tab.id, Reattach::Large));
            }
        }

        match rename_entry(old_path, new_name) {
            Ok(new_path) => {
                for tab in &mut self.tabs {
                    let Some(p) = tab.path.clone() else {
                        continue;
                    };
                    if !path_matches_or_inside(&p, old_path) {
                        continue;
                    }
                    let updated = rebase_path(&p, old_path, &new_path);
                    tab.path = Some(updated.clone());
                    if let Some(name) = updated.file_name() {
                        tab.title = name.to_string_lossy().into_owned();
                    }
                }
                let mut restart_loads: Vec<(u64, PathBuf, Arc<LoadProgress>)> = Vec::new();
                for (tab_id, kind) in reattach {
                    let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
                        continue;
                    };
                    let Some(p) = tab.path.clone() else {
                        continue;
                    };
                    match kind {
                        Reattach::Large => {
                            if let Ok(mmap) = LargeMmapFile::open(&p) {
                                tab.large_file = Some(Arc::new(mmap));
                            }
                        }
                        Reattach::Hex(info) => match HexInspector::open(&p) {
                            Ok(hex) => {
                                tab.special_state = TabSpecialState::HexInspect {
                                    info,
                                    hex: Arc::new(hex),
                                    scroll: UniformListScrollHandle::new(),
                                };
                            }
                            Err(_) => tab.special_state = TabSpecialState::Unsupported(info),
                        },
                        Reattach::Loading(byte_len) => {
                            let progress = LoadProgress::new(byte_len);
                            tab.special_state = TabSpecialState::Loading {
                                byte_len,
                                progress: progress.clone(),
                            };
                            restart_loads.push((tab_id, p, progress));
                        }
                    }
                }
                for (tab_id, p, progress) in restart_loads {
                    self.spawn_async_load(tab_id, p, progress, window, cx);
                }
                let rebased_dirs: Vec<PathBuf> = self
                    .expanded_dirs
                    .iter()
                    .filter(|d| path_matches_or_inside(d, old_path))
                    .map(|d| rebase_path(d, old_path, &new_path))
                    .collect();
                self.expanded_dirs
                    .retain(|d| !path_matches_or_inside(d, old_path));
                for d in rebased_dirs {
                    self.expanded_dirs.insert(d);
                }
                for rf in &mut self.session.recent_files {
                    if path_matches_or_inside(rf, old_path) {
                        *rf = rebase_path(rf, old_path, &new_path);
                    }
                }
                self.persist_session();
                self.refresh_dir_cache(cx);
                let name = new_name.trim().to_owned();
                let msg = fill(t(self.locale(), Key::ToastRenamed), &[("name", &name)]);
                self.show_toast(msg, false, cx);
            }
            Err(err) => {
                // Rename failed; restore handles against the unchanged original path.
                let mut restart_loads: Vec<(u64, PathBuf, Arc<LoadProgress>)> = Vec::new();
                for (tab_id, kind) in reattach {
                    let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
                        continue;
                    };
                    let Some(p) = tab.path.clone() else {
                        continue;
                    };
                    match kind {
                        Reattach::Large => {
                            if let Ok(mmap) = LargeMmapFile::open(&p) {
                                tab.large_file = Some(Arc::new(mmap));
                            }
                        }
                        Reattach::Hex(info) => {
                            if let Ok(hex) = HexInspector::open(&p) {
                                tab.special_state = TabSpecialState::HexInspect {
                                    info,
                                    hex: Arc::new(hex),
                                    scroll: UniformListScrollHandle::new(),
                                };
                            }
                        }
                        Reattach::Loading(byte_len) => {
                            let progress = LoadProgress::new(byte_len);
                            tab.special_state = TabSpecialState::Loading {
                                byte_len,
                                progress: progress.clone(),
                            };
                            restart_loads.push((tab_id, p, progress));
                        }
                    }
                }
                for (tab_id, p, progress) in restart_loads {
                    self.spawn_async_load(tab_id, p, progress, window, cx);
                }
                let msg = fill(
                    t(self.locale(), Key::ToastOpError),
                    &[("err", &err.to_string())],
                );
                self.show_toast(msg, true, cx);
            }
        }
        cx.notify();
    }

    pub fn enter_hex_inspect(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let Some(path) = self.tabs[idx].path.clone() else {
            return;
        };
        match HexInspector::open(&path) {
            Ok(hex) => {
                self.tabs[idx].enter_hex_inspect(Arc::new(hex));
                cx.notify();
            }
            Err(err) => {
                let msg = fill(
                    t(self.locale(), Key::ToastOpError),
                    &[("err", &err.to_string())],
                );
                self.show_toast(msg, true, cx);
            }
        }
    }

    pub fn exit_hex_inspect(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.exit_hex_inspect();
            cx.notify();
        }
    }

    pub fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.alloc_tab_id();
        let title = t(self.locale(), Key::UntitledDoc).to_owned();
        let tab = DocTab::new_empty(
            id,
            title,
            String::from("# "),
            self.settings.default_md_mode,
            window,
            cx,
        );
        apply_editor_prefs(
            &self.settings,
            false,
            &tab.editor_state,
            &tab.soft_wrap_flag,
            window,
            cx,
        );
        self.subscribe_editor(id, &tab.editor_state, cx);
        self.tabs.push(tab);
        let idx = self.tabs.len() - 1;
        self.active_tab = Some(idx);
        self.tab_scroll.scroll_to_item(idx);
        if self.tabs[idx].view_mode == ViewMode::Live {
            self.tabs[idx].activate_block(0, window, cx);
        }
        cx.notify();
    }

    pub fn open_sample_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.alloc_tab_id();
        let lang = self.locale();
        let title = match lang {
            Locale::ZhCn => "Nib 写作指南.md".to_owned(),
            Locale::EnUs => "Nib Writing Guide.md".to_owned(),
        };
        let md = sample_markdown(lang).to_owned();
        let tab = DocTab::new_empty(id, title, md, ViewMode::Live, window, cx);
        apply_editor_prefs(
            &self.settings,
            false,
            &tab.editor_state,
            &tab.soft_wrap_flag,
            window,
            cx,
        );
        self.subscribe_editor(id, &tab.editor_state, cx);
        self.tabs.push(tab);
        let idx = self.tabs.len() - 1;
        self.active_tab = Some(idx);
        self.tab_scroll.scroll_to_item(idx);
        if self.left_panel.is_none() {
            self.left_panel = Some(LeftPanel::Outline);
        }
        cx.notify();
    }

    pub fn open_file_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = normalized_path_key(&path);
        if let Some(existing) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref().map(normalized_path_key).as_ref() == Some(&key))
        {
            self.active_tab = Some(existing);
            self.tab_scroll.scroll_to_item(existing);
            cx.notify();
            return true;
        }

        // Files above 512 KB never block the UI thread.
        let large_len = std::fs::metadata(&path)
            .ok()
            .map(|m| m.len())
            .filter(|len| *len > ASYNC_LOAD_THRESHOLD_BYTES as u64);
        if let Some(byte_len) = large_len {
            // O(1) sniff: non-extractable containers (PDF, media, archives...) resolve instantly.
            if let Ok(Some(info)) = inspect_file(&path)
                && !is_extractable_document_kind(info.kind)
            {
                return self.finish_open_loaded(path, LoadedFile::Unsupported(info), window, cx);
            }
            let progress = LoadProgress::new(byte_len);
            let id = self.alloc_tab_id();
            let tab = DocTab::new_loading(id, path.clone(), byte_len, progress.clone(), window, cx);
            apply_editor_prefs(
                &self.settings,
                false,
                &tab.editor_state,
                &tab.soft_wrap_flag,
                window,
                cx,
            );
            self.subscribe_editor(id, &tab.editor_state, cx);
            self.tabs.push(tab);
            let idx = self.tabs.len() - 1;
            self.active_tab = Some(idx);
            self.tab_scroll.scroll_to_item(idx);
            record_recent(&mut self.session.recent_files, &path);
            if self.session.workspace_folder.is_none()
                && let Some(parent) = path.parent()
            {
                self.session.workspace_folder = Some(parent.to_path_buf());
                self.refresh_dir_cache_silent();
            }
            self.persist_session();
            self.spawn_stream_load(id, path, progress, window, cx);
            cx.notify();
            return true;
        }

        match load_file(&path) {
            Ok(loaded) => self.finish_open_loaded(path, loaded, window, cx),
            Err(err) => {
                let msg = fill(
                    t(self.locale(), Key::ToastOpenError),
                    &[("err", &err.to_string())],
                );
                self.show_toast(msg, true, cx);
                false
            }
        }
    }

    fn finish_open_loaded(
        &mut self,
        path: PathBuf,
        loaded: LoadedFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = self.alloc_tab_id();
        let tab = DocTab::from_loaded(
            id,
            path.clone(),
            loaded,
            self.settings.default_md_mode,
            window,
            cx,
        );
        apply_editor_prefs(
            &self.settings,
            tab.fast_mode,
            &tab.editor_state,
            &tab.soft_wrap_flag,
            window,
            cx,
        );
        self.subscribe_editor(id, &tab.editor_state, cx);
        self.tabs.push(tab);
        let idx = self.tabs.len() - 1;
        self.active_tab = Some(idx);
        self.tab_scroll.scroll_to_item(idx);
        record_recent(&mut self.session.recent_files, &path);
        if self.session.workspace_folder.is_none()
            && let Some(parent) = path.parent()
        {
            self.session.workspace_folder = Some(parent.to_path_buf());
            self.refresh_dir_cache_silent();
        }
        self.persist_session();
        cx.notify();
        true
    }

    fn spawn_async_load(
        &mut self,
        tab_id: u64,
        path: PathBuf,
        progress: Arc<LoadProgress>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |weak, cx| {
            let load_path = path.clone();
            let load_progress = progress.clone();
            let tick_progress = progress.clone();
            let weak_tick = weak.clone();
            let ticker = cx.spawn(async move |cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                    if tick_progress.is_cancelled() || tick_progress.phase() == LoadPhase::Done {
                        break;
                    }
                    if weak_tick.update_in(cx, |_, _, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            });
            let load = cx
                .background_spawn(async move {
                    load_file_with_progress(&load_path, Some(&load_progress))
                })
                .await;
            drop(ticker);
            let _ = weak.update_in(cx, |this, window, cx| {
                this.finish_async_load(tab_id, path, progress, load, window, cx);
            });
        })
        .detach();
    }

    fn spawn_stream_load(
        &mut self,
        tab_id: u64,
        path: PathBuf,
        progress: Arc<LoadProgress>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut rx = spawn_file_stream(path, progress.clone());
        cx.spawn_in(window, async move |weak, cx| {
            // Keep the loading progress bar animating smoothly while waiting for the first
            // event (e.g. >32 MB mmap indexing or large WPS/Office text extraction).
            let tick_progress = progress.clone();
            let weak_tick = weak.clone();
            let first_arrived = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let first_arrived_tick = first_arrived.clone();
            let ticker = cx.spawn(async move |cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                    if first_arrived_tick.load(std::sync::atomic::Ordering::Relaxed)
                        || tick_progress.is_cancelled()
                        || tick_progress.phase() == LoadPhase::Done
                    {
                        break;
                    }
                    if weak_tick.update_in(cx, |_, _, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            });
            loop {
                let (rx_back, batch) = cx
                    .background_spawn(async move {
                        let mut batch = Vec::new();
                        if let Ok(first) = rx.recv() {
                            batch.push(first);
                            while let Ok(ev) = rx.try_recv() {
                                batch.push(ev);
                            }
                        }
                        (rx, batch)
                    })
                    .await;
                first_arrived.store(true, std::sync::atomic::Ordering::Relaxed);
                rx = rx_back;
                if batch.is_empty() {
                    break;
                }
                let finished = weak
                    .update_in(cx, |this, window, cx| {
                        this.apply_stream_events(tab_id, &progress, batch, window, cx)
                    })
                    .unwrap_or(true);
                if finished {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
            drop(ticker);
        })
        .detach();
    }

    fn replace_tab_with_loaded(
        &mut self,
        idx: usize,
        tab_id: u64,
        path: PathBuf,
        loaded: LoadedFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = DocTab::from_loaded(
            tab_id,
            path,
            loaded,
            self.settings.default_md_mode,
            window,
            cx,
        );
        apply_editor_prefs(
            &self.settings,
            tab.fast_mode,
            &tab.editor_state,
            &tab.soft_wrap_flag,
            window,
            cx,
        );
        self._subscriptions.retain(|(tid, _)| *tid != Some(tab_id));
        self.subscribe_editor(tab_id, &tab.editor_state, cx);
        if idx < self.tabs.len() && self.tabs[idx].id == tab_id {
            self.tabs[idx] = tab;
        }
        self.persist_session();
        cx.notify();
    }

    pub(crate) fn apply_stream_events(
        &mut self,
        tab_id: u64,
        progress: &Arc<LoadProgress>,
        events: Vec<StreamEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut finished = false;
        for ev in events {
            let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
                return true;
            };
            if !self.tabs[idx].matches_generation(progress) {
                return true;
            }
            match ev {
                StreamEvent::Start {
                    total_bytes,
                    encoding,
                    line_ending,
                    lossy,
                    text,
                    received_bytes,
                    done,
                } => {
                    let fast_mode = total_bytes > DISABLE_SYNTAX_HIGHLIGHT_BYTES as u64
                        || text.len() > DISABLE_SYNTAX_HIGHLIGHT_BYTES;
                    {
                        let tab = &mut self.tabs[idx];
                        tab.special_state = TabSpecialState::None;
                        tab.encoding = encoding;
                        tab.line_ending = line_ending;
                        tab.decode_lossy = lossy;
                        tab.fast_mode = fast_mode;
                        tab.view_mode = ViewMode::Source;
                        tab.dirty = false;
                        tab.content = text.clone();
                        tab.revision = tab.revision.wrapping_add(1);
                        tab.find_matches.clear();
                        tab.find_current = 0;
                        tab.suppressing_editor_sync = true;
                        tab.editor_state.update(cx, |ed, cx| {
                            ed.set_value(text.clone(), window, cx);
                        });
                        tab.suppressing_editor_sync = false;
                        tab.stats = compute_stats(&tab.content);
                        tab.derived_revision = tab.revision;
                        if done {
                            tab.stream = None;
                        } else {
                            tab.stream = Some(TabStreamState {
                                progress: progress.clone(),
                                received_bytes,
                                total_bytes,
                                active: true,
                                partial: false,
                                user_edited_during_stream: false,
                                pending_append: String::new(),
                            });
                        }
                    }
                    apply_editor_prefs(
                        &self.settings,
                        fast_mode,
                        &self.tabs[idx].editor_state,
                        &self.tabs[idx].soft_wrap_flag,
                        window,
                        cx,
                    );
                    if done {
                        finished = true;
                    }
                    cx.notify();
                }
                StreamEvent::Chunk {
                    text,
                    received_bytes,
                    lossy,
                    done,
                } => {
                    let user_edited = self.tabs[idx]
                        .stream
                        .as_ref()
                        .is_some_and(|s| s.user_edited_during_stream);
                    {
                        let tab = &mut self.tabs[idx];
                        if lossy {
                            tab.decode_lossy = true;
                        }
                        if !user_edited {
                            tab.append_stream_text(&text, window, cx);
                        } else if let Some(stream) = &mut tab.stream {
                            stream.pending_append.push_str(&text);
                        }
                        if let Some(stream) = &mut tab.stream {
                            stream.received_bytes = received_bytes;
                            if done {
                                stream.active = false;
                            }
                        }
                        if done {
                            if !user_edited {
                                tab.reset_editor_from_content(window, cx);
                            }
                            tab.stats = compute_stats(&tab.content);
                            tab.stream = None;
                        }
                    }
                    if done {
                        finished = true;
                    }
                    cx.notify();
                }
                StreamEvent::ExtractedText(doc) => {
                    let path = self.tabs[idx].path.clone().unwrap_or_default();
                    self.replace_tab_with_loaded(
                        idx,
                        tab_id,
                        path,
                        LoadedFile::ExtractedText(doc),
                        window,
                        cx,
                    );
                    finished = true;
                }
                StreamEvent::LargeReadOnly(mmap) => {
                    let path = self.tabs[idx].path.clone().unwrap_or_default();
                    self.replace_tab_with_loaded(
                        idx,
                        tab_id,
                        path,
                        LoadedFile::LargeReadOnly(mmap),
                        window,
                        cx,
                    );
                    finished = true;
                }
                StreamEvent::Unsupported(info) => {
                    let path = self.tabs[idx].path.clone().unwrap_or_default();
                    self.replace_tab_with_loaded(
                        idx,
                        tab_id,
                        path,
                        LoadedFile::Unsupported(info),
                        window,
                        cx,
                    );
                    finished = true;
                }
                StreamEvent::Cancelled => {
                    if self.tabs[idx].is_loading() {
                        let name = self.tabs[idx].title.clone();
                        self.force_close_tab(idx, window, cx);
                        let msg = fill(t(self.locale(), Key::LoadingCancelled), &[("name", &name)]);
                        self.show_toast(msg, false, cx);
                    } else if let Some(stream) = &mut self.tabs[idx].stream {
                        stream.active = false;
                        stream.partial = true;
                    }
                    finished = true;
                }
                StreamEvent::Error(err) => {
                    if self.tabs[idx].is_loading() {
                        self.force_close_tab(idx, window, cx);
                    } else if let Some(stream) = &mut self.tabs[idx].stream {
                        stream.active = false;
                        stream.partial = true;
                    }
                    let msg = fill(t(self.locale(), Key::ToastOpenError), &[("err", &err)]);
                    self.show_toast(msg, true, cx);
                    finished = true;
                }
            }
        }
        finished
    }

    pub fn cancel_stream(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            && let Some(stream) = &mut tab.stream
            && stream.active
        {
            stream.progress.cancel();
            stream.active = false;
            stream.partial = true;
            cx.notify();
        }
    }

    pub(crate) fn finish_async_load(
        &mut self,
        tab_id: u64,
        path: PathBuf,
        progress: Arc<LoadProgress>,
        result: anyhow::Result<LoadedFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let is_current_generation = matches!(
            &self.tabs[idx].special_state,
            TabSpecialState::Loading { progress: cur, .. } if Arc::ptr_eq(cur, &progress)
        );
        if !is_current_generation {
            return;
        }
        match result {
            Ok(LoadedFile::Cancelled) => {
                let name = self.tabs[idx].title.clone();
                self.force_close_tab(idx, window, cx);
                let msg = fill(t(self.locale(), Key::LoadingCancelled), &[("name", &name)]);
                self.show_toast(msg, false, cx);
            }
            Ok(loaded) => {
                let tab = DocTab::from_loaded(
                    tab_id,
                    path,
                    loaded,
                    self.settings.default_md_mode,
                    window,
                    cx,
                );
                apply_editor_prefs(
                    &self.settings,
                    tab.fast_mode,
                    &tab.editor_state,
                    &tab.soft_wrap_flag,
                    window,
                    cx,
                );
                self._subscriptions.retain(|(tid, _)| *tid != Some(tab_id));
                self.subscribe_editor(tab_id, &tab.editor_state, cx);
                self.tabs[idx] = tab;
                self.persist_session();
                cx.notify();
            }
            Err(err) => {
                self.force_close_tab(idx, window, cx);
                let msg = fill(
                    t(self.locale(), Key::ToastOpenError),
                    &[("err", &err.to_string())],
                );
                self.show_toast(msg, true, cx);
            }
        }
    }

    /// Cancels an in-flight background load and closes its placeholder tab.
    pub fn cancel_loading_tab(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let name = self.tabs[idx].title.clone();
        self.tabs[idx].cancel_loading();
        self.force_close_tab(idx, window, cx);
        let msg = fill(t(self.locale(), Key::LoadingCancelled), &[("name", &name)]);
        self.show_toast(msg, false, cx);
    }

    pub fn select_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        if let Some(prev) = self.active_tab_mut() {
            prev.commit_active_block(window, cx);
        }
        self.active_tab = Some(idx);
        if let Some(next) = self.active_tab_mut() {
            next.ensure_derived_synced(cx);
        }
        self.tab_scroll.scroll_to_item(idx);
        self.persist_session();
        cx.notify();
    }

    pub fn request_close_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(idx) {
            tab.commit_active_block(window, cx);
            if tab.dirty {
                let tab_id = tab.id;
                self.abort_pending_window_close();
                self.pending_close_tab_id = Some(tab_id);
                cx.notify();
                return;
            }
        }
        self.force_close_tab(idx, window, cx);
    }

    pub fn force_close_tab(&mut self, idx: usize, _window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let mut removed = self.tabs.remove(idx);
        removed.cancel_loading();
        self._subscriptions
            .retain(|(tab_id, _)| *tab_id != Some(removed.id));
        self.active_tab = match self.active_tab {
            None => None,
            Some(a) if a < idx => Some(a),
            Some(a) if a > idx => Some(a - 1),
            Some(_) => {
                if self.tabs.is_empty() {
                    None
                } else {
                    Some(idx.min(self.tabs.len() - 1))
                }
            }
        };
        self.persist_session();
        cx.notify();
    }

    pub fn force_close_tab_by_id(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
            self.force_close_tab(idx, window, cx);
        }
    }

    pub fn handle_window_should_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.closing_confirmed {
            return true;
        }
        // A direct window close cancels any pending update install or confirmation modal.
        self.pending_install_update = None;
        self.update_confirm_open = false;
        for tab in &mut self.tabs {
            tab.commit_active_block(window, cx);
        }
        if let Some((idx, tab_id)) = self
            .tabs
            .iter()
            .enumerate()
            .find(|(_, t)| t.dirty)
            .map(|(idx, t)| (idx, t.id))
        {
            self.pending_close_window = true;
            self.pending_close_tab_id = Some(tab_id);
            self.active_tab = Some(idx);
            cx.notify();
            false
        } else {
            true
        }
    }

    fn abort_pending_window_close(&mut self) {
        self.pending_close_window = false;
        self.pending_install_update = None;
    }

    fn continue_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_close_window {
            return;
        }
        if let Some((idx, tab_id)) = self
            .tabs
            .iter()
            .enumerate()
            .find(|(_, t)| t.dirty)
            .map(|(idx, t)| (idx, t.id))
        {
            self.pending_close_tab_id = Some(tab_id);
            self.active_tab = Some(idx);
            cx.notify();
        } else {
            self.pending_close_window = false;
            self.pending_close_tab_id = None;
            if let Some(prepared) = self.pending_install_update.take() {
                self.launch_update_and_close(prepared, window, cx);
            } else {
                self.closing_confirmed = true;
                window.remove_window();
            }
        }
    }

    pub fn cancel_pending_close(&mut self, cx: &mut Context<Self>) {
        self.pending_close_tab_id = None;
        self.abort_pending_window_close();
        cx.notify();
    }

    pub fn discard_pending_close(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_close_tab_id != Some(tab_id) {
            return;
        }
        self.pending_close_tab_id = None;
        self.force_close_tab_by_id(tab_id, window, cx);
        self.continue_window_close(window, cx);
    }

    pub fn save_pending_close(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_close_tab_id != Some(tab_id) {
            return;
        }
        self.pending_close_tab_id = None;
        let continue_window = self.pending_close_window;
        self.save_tab_by_id_for_close(tab_id, continue_window, window, cx);
    }

    pub fn set_active_view_mode(
        &mut self,
        mode: ViewMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.active_tab_mut() {
            if !tab.is_markdown() {
                return;
            }
            tab.commit_active_block(window, cx);
            tab.view_mode = mode;
            tab.ensure_derived_synced(cx);
            cx.notify();
        }
    }

    pub fn cycle_view_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.active_tab().map(|t| t.view_mode) {
            Some(ViewMode::Live) => ViewMode::Split,
            Some(ViewMode::Split) => ViewMode::Read,
            Some(ViewMode::Read) => ViewMode::Source,
            _ => ViewMode::Live,
        };
        self.set_active_view_mode(next, window, cx);
    }

    pub fn toggle_left_panel(
        &mut self,
        panel: LeftPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.left_panel == Some(panel) {
            self.left_panel = None;
            self.settings.sidebar_open = false;
        } else {
            self.left_panel = Some(panel);
            self.settings.sidebar_open = true;
            if panel == LeftPanel::Search {
                self.folder_search_input
                    .update(cx, |st, cx| st.focus(window, cx));
            } else if panel == LeftPanel::Outline
                && let Some(tab) = self.active_tab_mut()
            {
                tab.ensure_derived_synced(cx);
            }
        }
        let _ = self.settings.save();
        cx.notify();
    }

    pub fn toggle_dark_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.dark = !self.settings.dark;
        self.apply_and_save_settings(window, cx);
    }

    pub fn toggle_glass(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.glass_enabled = !self.settings.glass_enabled;
        self.apply_and_save_settings(window, cx);
    }

    pub fn apply_and_save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.clamp();
        Palette::apply(&self.settings, window, cx);
        let settings = &self.settings;
        for tab in &self.tabs {
            apply_editor_prefs(
                settings,
                tab.fast_mode,
                &tab.editor_state,
                &tab.soft_wrap_flag,
                window,
                cx,
            );
        }
        let lang = self.locale();
        self.file_filter_input.update(cx, |st, cx| {
            st.set_placeholder(t(lang, Key::FilesFilterPlaceholder), window, cx)
        });
        self.folder_search_input.update(cx, |st, cx| {
            st.set_placeholder(t(lang, Key::SearchPlaceholder), window, cx)
        });
        self.find_input.update(cx, |st, cx| {
            st.set_placeholder(t(lang, Key::FindPlaceholder), window, cx)
        });
        self.replace_input.update(cx, |st, cx| {
            st.set_placeholder(t(lang, Key::ReplacePlaceholder), window, cx)
        });
        let _ = self.settings.save();
        cx.notify();
    }

    pub fn prompt_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t(self.locale(), Key::TipOpenFile).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(paths))) = picker.await else {
                return;
            };
            let _ = weak.update_in(cx, |this, window, cx| {
                for p in paths {
                    this.open_file_path(p, window, cx);
                }
            });
        })
        .detach();
    }

    pub fn prompt_open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t(self.locale(), Key::TipOpenFolder).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(paths))) = picker.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                this.session.workspace_folder = Some(dir);
                this.expanded_dirs.clear();
                this.refresh_dir_cache_silent();
                this.left_panel = Some(LeftPanel::Files);
                this.settings.sidebar_open = true;
                this.persist_session();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_active_document(
        &mut self,
        force_save_as: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let tab_id = self.tabs[idx].id;
        self.save_tab_by_id(tab_id, force_save_as, false, false, window, cx);
    }

    /// Forces a Save-As (`.txt`) for Notepad-mode extracted documents.
    pub fn save_extracted_as_txt(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_tab_by_id(tab_id, true, false, false, window, cx);
    }

    fn save_tab_by_id_for_close(
        &mut self,
        tab_id: u64,
        continue_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_tab_by_id(tab_id, false, true, continue_window, window, cx);
    }

    fn save_tab_by_id(
        &mut self,
        tab_id: u64,
        force_save_as: bool,
        close_after_save: bool,
        continue_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            if continue_window {
                self.continue_window_close(window, cx);
            }
            return;
        };
        // Notepad-mode extracted documents (WPS/Office/RTF...) must never overwrite the
        // original container; saving always routes through Save-As with a `.txt` suggestion.
        let extracted_text = self.tabs[idx].is_extracted_text();
        let force_save_as = force_save_as || extracted_text;
        if let Some(tab) = self.tabs.get_mut(idx) {
            if tab.is_read_only_surface() {
                if close_after_save {
                    self.force_close_tab_by_id(tab_id, window, cx);
                }
                if continue_window {
                    self.continue_window_close(window, cx);
                }
                return;
            }
            tab.commit_active_block(window, cx);
            tab.ensure_derived_synced(cx);
        }

        let existing_path = self.tabs[idx].path.clone();
        if !force_save_as && let Some(path) = existing_path {
            if self.tabs[idx].decode_lossy {
                let name = self.tabs[idx].title.clone();
                let msg = fill(t(self.locale(), Key::LossySaveBlocked), &[("name", &name)]);
                self.abort_pending_window_close();
                self.show_toast(msg, true, cx);
                return;
            }
            let res = save_file_atomic(
                &path,
                &self.tabs[idx].content,
                self.tabs[idx].encoding,
                self.tabs[idx].line_ending,
            );
            match res {
                Ok(()) => {
                    self.tabs[idx].dirty = false;
                    let name = self.tabs[idx].title.clone();
                    self.invalidate_dir_for_path(&path);
                    let msg = fill(t(self.locale(), Key::ToastSaved), &[("name", &name)]);
                    self.show_toast(msg, false, cx);
                    if close_after_save {
                        self.force_close_tab_by_id(tab_id, window, cx);
                    }
                    if continue_window {
                        self.continue_window_close(window, cx);
                    }
                }
                Err(err) => {
                    self.abort_pending_window_close();
                    let msg = fill(
                        t(self.locale(), Key::ToastSaveError),
                        &[("err", &err.to_string())],
                    );
                    self.show_toast(msg, true, cx);
                }
            }
            return;
        }

        let dir = self
            .session
            .workspace_folder
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let suggested = if extracted_text {
            extracted_txt_suggested(&self.tabs[idx])
        } else {
            self.tabs[idx].title.clone()
        };
        let picker = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(path))) = picker.await else {
                if continue_window {
                    let _ = weak.update(cx, |this, cx| {
                        this.abort_pending_window_close();
                        cx.notify();
                    });
                }
                return;
            };
            let _ = weak.update_in(cx, |this, window, cx| {
                let Some(idx) = this.tabs.iter().position(|t| t.id == tab_id) else {
                    if continue_window {
                        this.continue_window_close(window, cx);
                    }
                    return;
                };
                let (content, encoding, line_ending) = {
                    let tab = &this.tabs[idx];
                    (tab.content.clone(), tab.encoding, tab.line_ending)
                };
                match save_file_atomic(&path, &content, encoding, line_ending) {
                    Ok(()) => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        {
                            let tab = &mut this.tabs[idx];
                            tab.title = name.clone();
                            tab.path = Some(path.clone());
                            tab.dirty = false;
                            tab.decode_lossy = false;
                            if tab.is_extracted_text() {
                                tab.special_state = TabSpecialState::None;
                            }
                        }
                        record_recent(&mut this.session.recent_files, &path);
                        this.invalidate_dir_for_path(&path);
                        this.persist_session();
                        let msg = fill(t(this.locale(), Key::ToastSaved), &[("name", &name)]);
                        this.show_toast(msg, false, cx);
                        if close_after_save {
                            this.force_close_tab_by_id(tab_id, window, cx);
                        }
                        if continue_window {
                            this.continue_window_close(window, cx);
                        }
                    }
                    Err(err) => {
                        this.abort_pending_window_close();
                        let msg = fill(
                            t(this.locale(), Key::ToastSaveError),
                            &[("err", &err.to_string())],
                        );
                        this.show_toast(msg, true, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn export_active_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = self.settings.dark;
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if !tab.is_markdown() {
            return;
        }
        tab.commit_active_block(window, cx);
        tab.ensure_derived_synced(cx);
        let title = tab.title.trim_end_matches(".md").to_owned();
        let html = export_standalone_html(&title, &tab.content, dark);
        let dir = tab
            .base_dir()
            .or_else(|| self.session.workspace_folder.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!("{title}.html");
        let picker = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(path))) = picker.await else {
                return;
            };
            let write_res = std::fs::write(&path, html.as_bytes());
            let _ = weak.update(cx, |this, cx| match write_res {
                Ok(()) => {
                    this.invalidate_dir_for_path(&path);
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    let msg = fill(t(this.locale(), Key::ToastExported), &[("name", &name)]);
                    this.show_toast(msg, false, cx);
                }
                Err(err) => {
                    let msg = fill(
                        t(this.locale(), Key::ToastSaveError),
                        &[("err", &err.to_string())],
                    );
                    this.show_toast(msg, true, cx);
                }
            });
        })
        .detach();
    }

    pub fn jump_to_heading(
        &mut self,
        byte_offset: usize,
        line_no: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.is_large_read_only() {
            tab.large_scroll
                .scroll_to_item(line_no.saturating_sub(1), ScrollStrategy::Top);
            cx.notify();
            return;
        }
        tab.ensure_derived_synced(cx);
        match tab.view_mode {
            ViewMode::Live => {
                if let Some(blk_idx) = block_index_for_offset(&tab.blocks, byte_offset) {
                    tab.activate_block(blk_idx, window, cx);
                    tab.live_scroll.scroll_to_top_of_item(blk_idx);
                }
            }
            ViewMode::Read => {
                reveal_preview_source_line(tab, byte_offset, cx);
            }
            ViewMode::Split => {
                let row = line_no.saturating_sub(1) as u32;
                tab.editor_state.update(cx, |ed, cx| {
                    ed.set_cursor_position(Position::new(row, 0), window, cx);
                    ed.focus(window, cx);
                });
                reveal_preview_source_line(tab, byte_offset, cx);
            }
            ViewMode::Source => {
                let row = line_no.saturating_sub(1) as u32;
                tab.editor_state.update(cx, |ed, cx| {
                    ed.set_cursor_position(Position::new(row, 0), window, cx);
                    ed.focus(window, cx);
                });
            }
        }
        cx.notify();
    }

    pub fn apply_markdown_heading(
        &mut self,
        level: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if !tab.is_markdown() || tab.view_mode == ViewMode::Read {
            return;
        }
        tab.ensure_derived_synced(cx);
        if tab.view_mode == ViewMode::Live {
            if let Some(ta) = tab.block_editor.clone() {
                let cur = ta.read(cx).value().to_string();
                let next = toggle_heading_line(&cur, level);
                ta.update(cx, |st, cx| {
                    st.set_value(next, window, cx);
                    st.move_cursor_to_end(cx);
                });
            } else {
                tab.append_new_block(&format!("{} ", "#".repeat(level as usize)), window, cx);
            }
            cx.notify();
            return;
        }
        let pos = tab.editor_state.read(cx).cursor_position();
        let line_idx = pos.line as usize;
        let updated = toggle_heading_at_line(&tab.content, line_idx, level);
        tab.set_content(updated, true, window, cx);
        tab.editor_state.update(cx, |ed, cx| {
            ed.set_cursor_position(Position::new(pos.line, 0), window, cx);
        });
        cx.notify();
    }

    pub fn apply_markdown_wrap(
        &mut self,
        prefix: &str,
        suffix: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.locale();
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if !tab.is_markdown() || tab.view_mode == ViewMode::Read {
            return;
        }
        tab.ensure_derived_synced(cx);
        if tab.view_mode == ViewMode::Live {
            if let Some(ta) = tab.block_editor.clone() {
                let sel_range = ta.read(cx).selected_range();
                let val = ta.read(cx).value().to_string();
                let sel = val.get(sel_range).unwrap_or("");
                let snippet = if sel.is_empty() {
                    format!("{prefix}{}{suffix}", t(lang, Key::MdWrapPlaceholder))
                } else {
                    wrap_inline(sel, prefix, suffix)
                };
                ta.update(cx, |st, cx| {
                    st.replace(snippet, window, cx);
                });
                cx.notify();
            }
            return;
        }
        let sel_range = tab.editor_state.read(cx).selected_range();
        let sel = tab.content.get(sel_range).unwrap_or("").to_owned();
        let snippet = if sel.is_empty() {
            format!("{prefix}{}{suffix}", t(lang, Key::MdWrapPlaceholder))
        } else {
            wrap_inline(&sel, prefix, suffix)
        };
        tab.editor_state.update(cx, |ed, cx| {
            ed.replace(snippet, window, cx);
        });
        tab.pull_from_editor(cx);
        tab.ensure_derived_synced(cx);
        cx.notify();
    }

    pub fn insert_markdown_snippet(
        &mut self,
        snippet: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if !tab.is_markdown() || tab.view_mode == ViewMode::Read {
            return;
        }
        tab.ensure_derived_synced(cx);
        if tab.view_mode == ViewMode::Live {
            tab.append_new_block(snippet, window, cx);
            cx.notify();
            return;
        }
        let mut updated = tab.content.clone();
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(snippet);
        tab.set_content(updated, true, window, cx);
        cx.notify();
    }

    pub fn open_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = true;
        self.find_input.update(cx, |st, cx| st.focus(window, cx));
        self.refresh_find_matches(cx);
    }

    pub fn refresh_find_matches(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).value().to_string();
        let match_case = self.find_match_case;
        if let Some(tab) = self.active_tab_mut() {
            tab.recompute_find(&query, match_case);
        }
        cx.notify();
    }

    pub fn step_find_match(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).value().to_string();
        let match_case = self.find_match_case;
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let committed = tab.commit_active_block(window, cx);
        tab.ensure_derived_synced(cx);
        if committed || (tab.find_matches.is_empty() && !query.is_empty()) {
            tab.recompute_find(&query, match_case);
        }
        if tab.find_matches.is_empty() {
            return;
        }
        let len = tab.find_matches.len() as isize;
        let next_idx = (tab.find_current as isize + delta).rem_euclid(len) as usize;
        let candidate = tab.find_matches[next_idx].clone();
        if candidate.end > tab.content.len()
            || !tab.content.is_char_boundary(candidate.start)
            || !tab.content.is_char_boundary(candidate.end)
        {
            tab.recompute_find(&query, match_case);
            if tab.find_matches.is_empty() {
                return;
            }
            tab.find_current = 0;
        } else {
            tab.find_current = next_idx;
        }
        let range = tab.find_matches[tab.find_current].clone();
        let line_no = tab.content[..range.start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count()
            + 1;
        let start = range.start;
        self.jump_to_heading(start, line_no, window, cx);
    }

    pub fn replace_current_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let replacement = self.replace_input.read(cx).value().to_string();
        let query = self.find_input.read(cx).value().to_string();
        let match_case = self.find_match_case;
        if let Some(tab) = self.active_tab_mut() {
            tab.commit_active_block(window, cx);
            tab.ensure_derived_synced(cx);
            if !query.is_empty() {
                let prev_cur = tab.find_current;
                tab.recompute_find(&query, match_case);
                if !tab.find_matches.is_empty() {
                    tab.find_current = prev_cur.min(tab.find_matches.len() - 1);
                }
            }
            if let Some(range) = tab.find_matches.get(tab.find_current).cloned()
                && let Some(updated) = try_replace_block(&tab.content, range, &replacement)
            {
                tab.set_content(updated, true, window, cx);
                tab.recompute_find(&query, match_case);
            }
        }
        cx.notify();
    }

    pub fn replace_all_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).value().to_string();
        if query.is_empty() {
            return;
        }
        let replacement = self.replace_input.read(cx).value().to_string();
        let match_case = self.find_match_case;
        if let Some(tab) = self.active_tab_mut() {
            tab.commit_active_block(window, cx);
            tab.ensure_derived_synced(cx);
            tab.recompute_find(&query, match_case);
            let mut updated = tab.content.clone();
            for range in tab.find_matches.iter().rev() {
                if let Some(next) = try_replace_block(&updated, range.clone(), &replacement) {
                    updated = next;
                }
            }
            tab.set_content(updated, true, window, cx);
            tab.recompute_find(&query, match_case);
        }
        cx.notify();
    }

    pub fn toggle_auto_check_updates(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.auto_check_updates = enabled;
        self.apply_and_save_settings(window, cx);
    }

    fn is_viewing_update_settings(&self) -> bool {
        self.settings_open && self.settings_tab == SettingsTab::General
    }

    pub fn trigger_update_action(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        match self.update_state.clone() {
            UpdateState::Checking { silent: true } => {
                self.update_state = UpdateState::Checking { silent: false };
                cx.notify();
            }
            UpdateState::Checking { silent: false } | UpdateState::Downloading { .. } => {}
            UpdateState::Available(release)
            | UpdateState::Error {
                retry_release: Some(release),
                ..
            } => self.start_update_download(release, cx),
            UpdateState::ReadyToInstall(_) => self.open_update_confirm(cx),
            UpdateState::Idle
            | UpdateState::NoRelease
            | UpdateState::UpToDate { .. }
            | UpdateState::Error {
                retry_release: None,
                ..
            } => self.start_update_check(false, cx),
        }
    }

    pub fn start_update_check(&mut self, silent: bool, cx: &mut Context<Self>) {
        if !silent && matches!(self.update_state, UpdateState::Checking { silent: true }) {
            self.update_state = UpdateState::Checking { silent: false };
            cx.notify();
            return;
        }
        if self.update_state.is_busy() {
            return;
        }
        self.update_state = UpdateState::Checking { silent };
        cx.notify();

        let (tx, rx) = std::sync::mpsc::channel::<Result<CheckOutcome, UpdateError>>();
        let spawned = std::thread::Builder::new()
            .name("nib-updater".into())
            .spawn(move || {
                let _ = tx.send(check_latest_release());
            });
        if let Err(err) = spawned {
            self.apply_check_outcome(Err(UpdateError::Io(err.to_string())), silent, cx);
            return;
        }

        cx.spawn(async move |weak, cx| {
            loop {
                match rx.try_recv() {
                    Ok(outcome) => {
                        let _ = weak.update(cx, |this, cx| {
                            this.apply_check_outcome(outcome, silent, cx);
                        });
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if weak.upgrade().is_none() {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(60))
                            .await;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let _ = weak.update(cx, |this, cx| {
                            this.apply_check_outcome(
                                Err(UpdateError::Network("updater thread exited".into())),
                                silent,
                                cx,
                            );
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub fn apply_check_outcome(
        &mut self,
        result: Result<CheckOutcome, UpdateError>,
        silent: bool,
        cx: &mut Context<Self>,
    ) {
        let effective_silent = match self.update_state {
            UpdateState::Checking { silent: current } => current,
            _ => silent,
        };
        let lang = self.locale();
        let on_update_panel = self.is_viewing_update_settings();
        match result {
            Ok(CheckOutcome::Available(release)) => {
                let ver = release.version.clone();
                self.update_state = UpdateState::Available(release);
                if !effective_silent && !on_update_panel {
                    let msg = fill(t(lang, Key::UpdateToastAvailable), &[("version", &ver)]);
                    self.show_toast(msg, false, cx);
                } else {
                    cx.notify();
                }
            }
            Ok(CheckOutcome::UpToDate { latest }) => {
                self.update_state = UpdateState::UpToDate {
                    latest: latest.clone(),
                };
                if !effective_silent && !on_update_panel {
                    let msg = fill(t(lang, Key::UpdateToastUpToDate), &[("version", &latest)]);
                    self.show_toast(msg, false, cx);
                } else {
                    cx.notify();
                }
            }
            Ok(CheckOutcome::NoRelease) => {
                self.update_state = if effective_silent {
                    UpdateState::Idle
                } else {
                    UpdateState::NoRelease
                };
                if !effective_silent && !on_update_panel {
                    self.show_toast(t(lang, Key::UpdateToastNoRelease).to_owned(), false, cx);
                } else {
                    cx.notify();
                }
            }
            Err(err) => {
                if effective_silent {
                    self.update_state = UpdateState::Idle;
                    cx.notify();
                } else {
                    let msg = update_error_text(lang, &err);
                    self.update_state = UpdateState::Error {
                        error: err,
                        retry_release: None,
                    };
                    if !on_update_panel {
                        self.show_toast(msg, true, cx);
                    } else {
                        cx.notify();
                    }
                }
            }
        }
    }

    pub fn start_update_download(&mut self, release: ReleaseInfo, cx: &mut Context<Self>) {
        if self.update_state.is_busy() {
            return;
        }
        self.update_state = UpdateState::Downloading {
            release: release.clone(),
            percent: 0,
        };
        cx.notify();

        enum DlMsg {
            Progress(u8),
            Done(Result<PreparedUpdate, UpdateError>),
        }
        let (tx, rx) = std::sync::mpsc::channel::<DlMsg>();
        let spawned = std::thread::Builder::new()
            .name("nib-updater-dl".into())
            .spawn(move || {
                let tx_prog = tx.clone();
                let res = download_and_verify(&release, move |pct| {
                    let _ = tx_prog.send(DlMsg::Progress(pct));
                });
                let _ = tx.send(DlMsg::Done(res));
            });
        if let Err(err) = spawned {
            self.apply_download_result(Err(UpdateError::Io(err.to_string())), cx);
            return;
        }

        cx.spawn(async move |weak, cx| {
            loop {
                let mut latest_pct = None;
                let mut finished = None;
                let mut disconnected = false;
                loop {
                    match rx.try_recv() {
                        Ok(DlMsg::Progress(pct)) => latest_pct = Some(pct),
                        Ok(DlMsg::Done(res)) => {
                            finished = Some(res);
                            break;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if let Some(pct) = latest_pct {
                    let _ = weak.update(cx, |this, cx| {
                        this.apply_download_progress(pct, cx);
                    });
                }
                if let Some(res) = finished {
                    let _ = weak.update(cx, |this, cx| {
                        this.apply_download_result(res, cx);
                    });
                    break;
                }
                if disconnected {
                    let _ = weak.update(cx, |this, cx| {
                        this.apply_download_result(
                            Err(UpdateError::Network("download thread exited".into())),
                            cx,
                        );
                    });
                    break;
                }
                if weak.upgrade().is_none() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
            }
        })
        .detach();
    }

    pub fn apply_download_progress(&mut self, percent: u8, cx: &mut Context<Self>) {
        if let UpdateState::Downloading { percent: cur, .. } = &mut self.update_state {
            let clamped = percent.min(100);
            if *cur != clamped {
                *cur = clamped;
                cx.notify();
            }
        }
    }

    pub fn apply_download_result(
        &mut self,
        result: Result<PreparedUpdate, UpdateError>,
        cx: &mut Context<Self>,
    ) {
        let retry_release = match &self.update_state {
            UpdateState::Downloading { release, .. } => Some(release.clone()),
            _ => None,
        };
        match result {
            Ok(prepared) => {
                self.context_menu = None;
                self.update_state = UpdateState::ReadyToInstall(prepared);
                self.update_confirm_open = true;
                cx.notify();
            }
            Err(err) => {
                let msg = update_error_text(self.locale(), &err);
                self.update_state = UpdateState::Error {
                    error: err,
                    retry_release,
                };
                if !self.is_viewing_update_settings() {
                    self.show_toast(msg, true, cx);
                } else {
                    cx.notify();
                }
            }
        }
    }

    pub fn open_update_confirm(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update_state, UpdateState::ReadyToInstall(_)) {
            self.update_confirm_open = true;
            cx.notify();
        }
    }

    pub fn dismiss_update_confirm(&mut self, cx: &mut Context<Self>) {
        self.update_confirm_open = false;
        cx.notify();
    }

    pub fn confirm_install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_confirm_open = false;
        let UpdateState::ReadyToInstall(prepared) = self.update_state.clone() else {
            cx.notify();
            return;
        };
        for tab in &mut self.tabs {
            tab.commit_active_block(window, cx);
        }
        if let Some((idx, tab_id)) = self
            .tabs
            .iter()
            .enumerate()
            .find(|(_, t)| t.dirty)
            .map(|(idx, t)| (idx, t.id))
        {
            self.pending_install_update = Some(prepared);
            self.pending_close_window = true;
            self.pending_close_tab_id = Some(tab_id);
            self.active_tab = Some(idx);
            cx.notify();
        } else {
            self.launch_update_and_close(prepared, window, cx);
        }
    }

    fn launch_update_and_close(
        &mut self,
        prepared: PreparedUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.persist_session();
        match launch_prepared_update(&prepared) {
            Ok(()) => {
                self.closing_confirmed = true;
                window.remove_window();
            }
            Err(err) => {
                let msg = update_error_text(self.locale(), &err);
                self.update_state = UpdateState::Error {
                    error: err,
                    retry_release: None,
                };
                self.show_toast(msg, true, cx);
            }
        }
    }

    pub fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        if self.settings_open {
            self.settings_ui.error = None;
            for def in SHORTCUTS {
                if let Some(input) = self.settings_ui.inputs.get(def.code).cloned() {
                    let eff = effective(&self.settings.shortcuts, def.id);
                    input.update(cx, |st, cx| st.set_value(eff, window, cx));
                }
            }
        }
        cx.notify();
    }

    /// Record a chord captured directly from the keyboard on a shortcut field.
    pub fn record_shortcut(
        &mut self,
        code: &'static str,
        recorded: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_shortcut_text(code, &recorded, window, cx);
    }

    /// Validate and apply text typed (or recorded) in a shortcut input.
    pub fn commit_shortcut_text(
        &mut self,
        code: &'static str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(def) = SHORTCUTS.iter().find(|d| d.code == code) else {
            return;
        };
        let mut overrides = self.settings.shortcuts.clone();
        match commit_override(&mut overrides, def, value) {
            Ok(canonical) => {
                self.settings.shortcuts = overrides;
                self.settings_ui.error = None;
                if let Some(input) = self.settings_ui.inputs.get(code).cloned() {
                    input.update(cx, |st, cx| st.set_value(canonical, window, cx));
                }
                self.apply_and_save_settings(window, cx);
            }
            Err(err) => {
                self.settings_ui.error = Some(shortcut_error_text(self.locale(), err));
                if let Some(input) = self.settings_ui.inputs.get(code).cloned() {
                    let current = effective(&self.settings.shortcuts, def.id);
                    input.update(cx, |st, cx| st.set_value(current, window, cx));
                }
                cx.notify();
            }
        }
    }

    pub fn reset_shortcut(
        &mut self,
        code: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(def) = SHORTCUTS.iter().find(|d| d.code == code) else {
            return;
        };
        let default = def.default;
        self.commit_shortcut_text(code, default, window, cx);
    }

    pub fn restore_default_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.shortcuts.clear();
        for def in SHORTCUTS {
            if let Some(input) = self.settings_ui.inputs.get(def.code).cloned() {
                let default = def.default;
                input.update(cx, |st, cx| st.set_value(default, window, cx));
            }
        }
        self.settings_ui.error = None;
        self.apply_and_save_settings(window, cx);
    }

    pub fn show_toast(&mut self, msg: String, is_error: bool, cx: &mut Context<Self>) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        self.toast = Some((msg, is_error, seq));
        cx.notify();
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = weak.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|t| t.2 == seq) {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn persist_session(&mut self) {
        self.session.open_files = self.tabs.iter().filter_map(|t| t.path.clone()).collect();
        self.session.active_index = self.active_tab.unwrap_or(0);
        let _ = self.session.save();
    }

    fn is_any_input_composing(&self, cx: &App) -> bool {
        let dialog_composing = matches!(
            &self.file_dialog,
            Some(
                FileDialogState::CreateFile { input, .. }
                    | FileDialogState::CreateFolder { input, .. }
                    | FileDialogState::Rename { input, .. }
            ) if input.read(cx).is_composing()
        );
        self.active_tab().is_some_and(|t| {
            t.editor_state.read(cx).is_composing()
                || t.block_editor
                    .as_ref()
                    .is_some_and(|ta| ta.read(cx).is_composing())
        }) || self.find_input.read(cx).is_composing()
            || self.replace_input.read(cx).is_composing()
            || self.file_filter_input.read(cx).is_composing()
            || self.folder_search_input.read(cx).is_composing()
            || dialog_composing
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let ctrl = mods.control || mods.platform;

        if key == "escape" {
            let was_composing = std::mem::take(&mut self.suppress_next_escape);
            if was_composing || self.is_any_input_composing(cx) {
                return;
            }
            // Dismiss overlays strictly in visual top-to-bottom z-order.
            if self.pending_close_tab_id.is_some() {
                self.cancel_pending_close(cx);
                cx.stop_propagation();
                return;
            }
            if self.update_confirm_open {
                self.dismiss_update_confirm(cx);
                cx.stop_propagation();
                return;
            }
            if self.settings_open {
                self.settings_open = false;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if self.file_dialog.is_some() {
                self.close_file_dialog(cx);
                cx.stop_propagation();
                return;
            }
            if self.context_menu.is_some() {
                self.close_context_menu(cx);
                cx.stop_propagation();
                return;
            }
            if self.find_open {
                self.find_open = false;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if let Some(tab) = self.active_tab_mut()
                && tab.active_block.is_some()
            {
                tab.commit_active_block(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if self.focus_mode {
                self.focus_mode = false;
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        // Non-input blocking modals capture all remaining keystrokes so typing/Enter
        // never leaks into hidden editors or dialogs underneath.
        if self.pending_close_tab_id.is_some() || self.update_confirm_open {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }

        // Never steal shortcuts while a modal (settings, file dialog, context menu)
        // is open, or when Windows AltGr / character input should win.
        if self.settings_open
            || self.file_dialog.is_some()
            || self.context_menu.is_some()
            || ev.prefer_character_input
        {
            return;
        }

        let chord = Chord::new(ctrl, mods.shift, mods.alt, key);
        let Some(action) = Bindings::resolve(&self.settings.shortcuts).lookup(&chord) else {
            return;
        };
        match action {
            ActionId::NewDoc => self.new_document(window, cx),
            ActionId::OpenFile => self.prompt_open_file(window, cx),
            ActionId::Save => self.save_active_document(false, window, cx),
            ActionId::SaveAs => self.save_active_document(true, window, cx),
            ActionId::CloseTab => {
                if let Some(idx) = self.active_tab {
                    self.request_close_tab(idx, window, cx);
                }
            }
            ActionId::Find => self.open_find_bar(window, cx),
            ActionId::CycleViewMode => self.cycle_view_mode(window, cx),
            ActionId::ToggleFocus => {
                self.focus_mode = !self.focus_mode;
                cx.notify();
            }
            ActionId::ToggleTheme => self.toggle_dark_mode(window, cx),
            ActionId::ToggleSidebar => {
                let target = self.left_panel.unwrap_or(LeftPanel::Files);
                self.toggle_left_panel(target, window, cx);
            }
            ActionId::OpenSettings => self.toggle_settings(window, cx),
            ActionId::CheckUpdate => self.trigger_update_action(window, cx),
            ActionId::ExportHtml => self.export_active_html(window, cx),
            ActionId::MdBold => {
                if self
                    .active_tab()
                    .is_some_and(|t| t.is_markdown() && t.view_mode != ViewMode::Read)
                {
                    self.apply_markdown_wrap("**", "**", window, cx);
                }
            }
            ActionId::MdItalic => {
                if self
                    .active_tab()
                    .is_some_and(|t| t.is_markdown() && t.view_mode != ViewMode::Read)
                {
                    self.apply_markdown_wrap("*", "*", window, cx);
                }
            }
            ActionId::MdHeading1 => self.apply_markdown_heading(1, window, cx),
            ActionId::MdHeading2 => self.apply_markdown_heading(2, window, cx),
            ActionId::MdHeading3 => self.apply_markdown_heading(3, window, cx),
        }
        cx.stop_propagation();
    }
}

fn extracted_txt_suggested(tab: &DocTab) -> String {
    let base = tab.title.clone();
    let stem = Path::new(&base)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or(base);
    format!("{stem}.txt")
}

fn deduplicate_shortcuts(overrides: &mut BTreeMap<String, String>) {
    let mut cleaned = BTreeMap::new();
    for def in SHORTCUTS {
        let eff = effective(overrides, def.id);
        if eff != def.default {
            cleaned.insert(def.code.to_owned(), eff);
        }
    }
    *overrides = cleaned;
}

fn name_error_key(err: NameError) -> Key {
    match err {
        NameError::Empty => Key::NameErrEmpty,
        NameError::ContainsSeparator => Key::NameErrSeparator,
        NameError::DotSegment => Key::NameErrDotSegment,
        NameError::InvalidChars => Key::NameErrInvalidChars,
        NameError::ReservedWindowsName => Key::NameErrReserved,
    }
}

pub(crate) fn validate_name_text(lang: Locale, name: &str) -> Result<String, String> {
    validate_entry_name(name)
        .map(|()| name.trim().to_owned())
        .map_err(|err| t(lang, name_error_key(err)).to_owned())
}

fn component_matches(a: std::path::Component<'_>, b: std::path::Component<'_>) -> bool {
    #[cfg(windows)]
    {
        a.as_os_str().to_string_lossy().to_lowercase()
            == b.as_os_str().to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        a.as_os_str() == b.as_os_str()
    }
}

/// True when `candidate` equals `target` or lives inside the `target` directory tree.
pub(crate) fn path_matches_or_inside(candidate: &Path, target: &Path) -> bool {
    let candidate_parts: Vec<_> = candidate.components().collect();
    let target_parts: Vec<_> = target.components().collect();
    if target_parts.is_empty() || candidate_parts.len() < target_parts.len() {
        return false;
    }
    target_parts
        .iter()
        .zip(&candidate_parts)
        .all(|(&t, &c)| component_matches(c, t))
}

/// Rebase `path` from the `old_root` prefix onto `new_root` using filesystem path semantics.
pub(crate) fn rebase_path(path: &Path, old_root: &Path, new_root: &Path) -> PathBuf {
    if path == old_root {
        return new_root.to_path_buf();
    }
    if let Ok(rel) = path.strip_prefix(old_root) {
        return new_root.join(rel);
    }
    let path_parts: Vec<_> = path.components().collect();
    let old_parts: Vec<_> = old_root.components().collect();
    let matches_prefix = !old_parts.is_empty()
        && old_parts.len() <= path_parts.len()
        && old_parts
            .iter()
            .zip(&path_parts)
            .all(|(&a, &b)| component_matches(a, b));
    if matches_prefix {
        let mut out = new_root.to_path_buf();
        for part in &path_parts[old_parts.len()..] {
            out.push(part.as_os_str());
        }
        return out;
    }
    path.to_path_buf()
}

fn normalized_path_key(path: &Path) -> String {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = target.to_string_lossy();
    let stripped = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.into_owned()
    };
    #[cfg(windows)]
    {
        stripped.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        stripped
    }
}

fn reveal_preview_source_line(tab: &DocTab, byte_offset: usize, cx: &mut App) {
    let start = byte_offset.min(tab.content.len());
    let source_end = tab.content[start..]
        .find('\n')
        .map(|rel| start + rel)
        .unwrap_or(tab.content.len())
        .max((start + 1).min(tab.content.len()));
    tab.preview_state.update(cx, |st, cx| {
        if let Some(target) = st.rendered_text().range_for_source(start..source_end) {
            let _ = st.reveal_range(target, cx);
        }
    });
}

fn toggle_heading_at_line(content: &str, target_line: usize, level: u8) -> String {
    let mut line_start = 0usize;
    let mut cur_line = 0usize;
    let bytes = content.as_bytes();
    while cur_line < target_line && line_start <= bytes.len() {
        if let Some(rel) = bytes[line_start..].iter().position(|&b| b == b'\n') {
            line_start += rel + 1;
            cur_line += 1;
        } else {
            return content.to_owned();
        }
    }
    if cur_line != target_line || line_start > content.len() {
        return content.to_owned();
    }
    let line_end = bytes[line_start..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(content.len(), |rel| line_start + rel);
    let raw_line = &content[line_start..line_end];
    let (body, cr) = if let Some(stripped) = raw_line.strip_suffix('\r') {
        (stripped, "\r")
    } else {
        (raw_line, "")
    };
    let toggled = toggle_heading_line(body, level);
    let mut out = String::with_capacity(content.len() + 8);
    out.push_str(&content[..line_start]);
    out.push_str(&toggled);
    out.push_str(cr);
    out.push_str(&content[line_end..]);
    out
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let lang = self.locale();

        let drawer_target = if !self.focus_mode && self.left_panel.is_some() {
            self.settings.sidebar_width
        } else {
            0.
        };
        let drawer_w: Pixels = motion::slide_px(
            "nib-drawer-w",
            drawer_target,
            motion::SPRING_DRAWER,
            self.resize_drag_start.is_none(),
            window,
            cx,
        );
        let drawer_px = f32::from(drawer_w);
        let show_drawer = drawer_px > 4.0 && self.left_panel.is_some() && !self.focus_mode;

        let main_stage: AnyElement = if let Some(idx) = self.active_tab {
            render_editor_stage(self, idx, p, lang, window, cx).into_any_element()
        } else {
            render_welcome(self, p, lang, cx).into_any_element()
        };

        // Context menu presence: animate both enter and exit while keeping the last
        // menu snapshot alive during the fade-out so the floating card stays visible.
        let ctx_menu_presence =
            motion::presence_fade("nib-ctx-menu-fade", self.context_menu.is_some(), window, cx);
        let last_ctx_menu =
            window.use_keyed_state("nib-ctx-menu-last", cx, |_, _| None::<ContextMenuState>);
        if let Some(menu) = self.context_menu.clone() {
            if last_ctx_menu.read(cx).as_ref().map(|m| m.seq) != Some(menu.seq) {
                last_ctx_menu.update(cx, |slot, _| *slot = Some(menu));
            }
        } else if !ctx_menu_presence.should_render() && last_ctx_menu.read(cx).is_some() {
            last_ctx_menu.update(cx, |slot, _| *slot = None);
        }
        let ctx_menu_for_render = if ctx_menu_presence.should_render() {
            self.context_menu
                .clone()
                .or_else(|| last_ctx_menu.read(cx).clone())
        } else {
            None
        };

        // Overlay presences are sampled here so both enter and exit animate smoothly.
        let settings_presence =
            motion::presence_fade("nib-settings-fade", self.settings_open, window, cx);
        let file_dialog_presence = motion::presence_fade(
            "nib-file-dialog-fade",
            self.file_dialog.is_some(),
            window,
            cx,
        );
        let update_confirm_active =
            self.update_confirm_open && matches!(self.update_state, UpdateState::ReadyToInstall(_));
        let update_confirm_presence =
            motion::presence_fade("nib-update-confirm-fade", update_confirm_active, window, cx);
        let unsaved_presence = motion::presence_fade(
            "nib-unsaved-fade",
            self.pending_close_tab_id.is_some(),
            window,
            cx,
        );

        // Keep the latest file dialog snapshot only while fading out, then release its entity.
        let last_file_dialog =
            window.use_keyed_state("nib-file-dialog-last", cx, |_, _| None::<FileDialogState>);
        if let Some(dialog) = self.file_dialog.clone() {
            last_file_dialog.update(cx, |slot, _| *slot = Some(dialog));
        } else if !file_dialog_presence.should_render() && last_file_dialog.read(cx).is_some() {
            last_file_dialog.update(cx, |slot, _| *slot = None);
        }
        let file_dialog_for_render = if file_dialog_presence.should_render() {
            self.file_dialog
                .clone()
                .or_else(|| last_file_dialog.read(cx).clone())
        } else {
            None
        };

        let last_update_prepared =
            window.use_keyed_state("nib-update-confirm-last", cx, |_, _| None::<PreparedUpdate>);
        if let UpdateState::ReadyToInstall(ref prepared) = self.update_state
            && self.update_confirm_open
        {
            if last_update_prepared.read(cx).as_ref() != Some(prepared) {
                last_update_prepared.update(cx, |slot, _| *slot = Some(prepared.clone()));
            }
        } else if !update_confirm_presence.should_render()
            && last_update_prepared.read(cx).is_some()
        {
            last_update_prepared.update(cx, |slot, _| *slot = None);
        }
        let update_confirm_for_render = if update_confirm_presence.should_render() {
            match &self.update_state {
                UpdateState::ReadyToInstall(prepared) if self.update_confirm_open => {
                    Some(prepared.clone())
                }
                _ => last_update_prepared.read(cx).clone(),
            }
        } else {
            None
        };

        // Remember the unsaved-dialog tab id while it fades out (if the tab still exists).
        let last_unsaved = window.use_keyed_state("nib-unsaved-last", cx, |_, _| 0u64);
        if let Some(tab_id) = self.pending_close_tab_id {
            if *last_unsaved.read(cx) != tab_id {
                last_unsaved.update(cx, |slot, _| *slot = tab_id);
            }
        } else if !unsaved_presence.should_render() && *last_unsaved.read(cx) != 0 {
            last_unsaved.update(cx, |slot, _| *slot = 0);
        }
        let unsaved_for_render = if unsaved_presence.should_render() {
            self.pending_close_tab_id.or_else(|| {
                let id = *last_unsaved.read(cx);
                (id != 0 && self.tabs.iter().any(|t| t.id == id)).then_some(id)
            })
        } else {
            None
        };

        let center_row = div()
            .flex()
            .flex_1()
            .w_full()
            .min_h_0()
            .when(!self.focus_mode, |d| {
                d.child(render_activity_bar(self, p, lang, window, cx))
            })
            .when(show_drawer, |d| {
                let panel = self.left_panel.unwrap_or(LeftPanel::Files);
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .w(drawer_w)
                        .h_full()
                        .overflow_hidden()
                        .when(p.glass, |w| w.py(px(6.)).pl(px(6.)).pr(px(2.)))
                        .child(
                            div()
                                .w(px(self.settings.sidebar_width))
                                .h_full()
                                .flex_none()
                                .child(render_sidebar(self, panel, p, lang, window, cx)),
                        ),
                )
                .child(
                    div()
                        .id("nib-sidebar-resizer")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .w(px(5.))
                        .h_full()
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, _| {
                                this.resize_drag_start =
                                    Some((f32::from(ev.position.x), this.settings.sidebar_width));
                            }),
                        )
                        .child(div().w(px(1.)).h_full().bg(transparent_black())),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(!self.focus_mode, |w| {
                        w.p(px(if p.glass && p.glass_frame { 6. } else { 4. }))
                    })
                    .child(main_stage),
            );

        div()
            .id("nib-root")
            .track_focus(&self.focus_handle)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(p.surface)
            .text_color(p.text)
            .capture_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if let Some((start_x, start_w)) = this.resize_drag_start {
                    let delta = f32::from(ev.position.x) - start_x;
                    this.settings.sidebar_width = (start_w + delta).clamp(200., 480.);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.resize_drag_start.take().is_some() {
                        let _ = this.settings.save();
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                for p in paths.paths() {
                    if p.is_file() {
                        this.open_file_path(p.clone(), window, cx);
                    }
                }
            }))
            .child(ambient_backdrop(p))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .size_full()
                    .when(!self.focus_mode, |d| {
                        d.child(render_title_bar(self, p, lang, cx))
                    })
                    .child(center_row)
                    .when(!self.focus_mode, |d| {
                        d.child(render_status_bar(self, p, lang, cx))
                    }),
            )
            .when(self.focus_mode, |d| {
                d.child(
                    div()
                        .id("nib-exit-focus")
                        .absolute()
                        .top(px(12.))
                        .right(px(16.))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.focus_mode = false;
                            cx.notify();
                        }))
                        .child(
                            surface_card(p, RADIUS_MD + 4.)
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(10.))
                                .h(px(26.))
                                .shadow(p.shadow_card())
                                .child(glyph(Ico::Minimize2, 12.5, p.accent))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(px(TEXT_XS))
                                        .line_height(px(LINE_XS))
                                        .text_color(p.text)
                                        .child(t(lang, Key::TipExitFocus))
                                        .child(badge_pill(
                                            p,
                                            BadgeTone::Kbd,
                                            effective(
                                                &self.settings.shortcuts,
                                                ActionId::ToggleFocus,
                                            ),
                                        )),
                                ),
                        ),
                )
            })
            .when_some(ctx_menu_for_render, |d, menu| {
                d.child(render_context_menu(
                    self,
                    &menu,
                    p,
                    lang,
                    ctx_menu_presence.progress,
                    self.context_menu.is_some(),
                    window,
                    cx,
                ))
            })
            .when_some(file_dialog_for_render, |d, dialog| {
                d.child(render_file_dialog(
                    self,
                    &dialog,
                    p,
                    lang,
                    file_dialog_presence.progress,
                    self.file_dialog.is_some(),
                    window,
                    cx,
                ))
            })
            .when(settings_presence.should_render(), |d| {
                d.child(render_settings_modal(
                    self,
                    p,
                    lang,
                    settings_presence.progress,
                    self.settings_open,
                    window,
                    cx,
                ))
            })
            .when_some(update_confirm_for_render, |d, prepared| {
                d.child(render_update_confirm_dialog(
                    &prepared,
                    p,
                    lang,
                    update_confirm_presence.progress,
                    update_confirm_active,
                    window,
                    cx,
                ))
            })
            .when_some(unsaved_for_render, |d, tab_id| {
                d.child(render_unsaved_dialog(
                    self,
                    tab_id,
                    p,
                    lang,
                    unsaved_presence.progress,
                    self.pending_close_tab_id == Some(tab_id),
                    window,
                    cx,
                ))
            })
            .when_some(render_toast(self, p, window, cx), |d, toast| d.child(toast))
    }
}

fn apply_editor_prefs(
    settings: &NibSettings,
    fast_mode: bool,
    editor: &Entity<EditorState>,
    soft_wrap_flag: &crate::hscroll::SoftWrapFlag,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) {
    // Large editable files (> 2 MB) force soft-wrap off to avoid layout stalls.
    let wrap = if fast_mode { false } else { settings.word_wrap };
    soft_wrap_flag.set(wrap);
    editor.update(cx, |ed, cx| {
        ed.set_soft_wrap(wrap, window, cx);
        ed.set_line_number(settings.show_line_numbers, window, cx);
    });
}
