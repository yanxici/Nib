use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use nib_app_core::{
    FileEntry, NibSettings, SearchHit, SessionState, ViewMode, list_directory, load_file,
    record_recent, save_file_atomic, search_folder,
};
use nib_markdown::{
    block_index_for_offset, export_standalone_html, toggle_heading_line, try_replace_block,
    wrap_inline,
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
    doc_tab::DocTab,
    live_view::render_editor_stage,
    overlays::{render_settings_modal, render_toast, render_unsaved_dialog},
    sample::sample_markdown,
    shortcuts_state::{SettingsUiState, commit_override, shortcut_error_text},
    sidebar::render_sidebar,
    status_bar::render_status_bar,
    title_bar::render_title_bar,
    welcome::render_welcome,
};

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
        apply_editor_prefs(&self.settings, &tab.editor_state, window, cx);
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
        apply_editor_prefs(&self.settings, &tab.editor_state, window, cx);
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
        match load_file(&path) {
            Ok(loaded) => {
                let id = self.alloc_tab_id();
                let tab = DocTab::from_loaded(
                    id,
                    path.clone(),
                    loaded,
                    self.settings.default_md_mode,
                    window,
                    cx,
                );
                apply_editor_prefs(&self.settings, &tab.editor_state, window, cx);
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
                self.pending_close_window = false;
                self.pending_close_tab_id = Some(tab.id);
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
        let removed = self.tabs.remove(idx);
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
            self.closing_confirmed = true;
            window.remove_window();
        }
    }

    pub fn cancel_pending_close(&mut self, cx: &mut Context<Self>) {
        self.pending_close_tab_id = None;
        self.pending_close_window = false;
        cx.notify();
    }

    pub fn discard_pending_close(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_close_tab_id = None;
        self.force_close_tab_by_id(tab_id, window, cx);
        self.continue_window_close(window, cx);
    }

    pub fn save_pending_close(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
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
            apply_editor_prefs(settings, &tab.editor_state, window, cx);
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
        if let Some(tab) = self.tabs.get_mut(idx) {
            if tab.is_large_read_only() {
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
                self.pending_close_window = false;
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
                    self.pending_close_window = false;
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
        let suggested = self.tabs[idx].title.clone();
        let picker = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(path))) = picker.await else {
                if continue_window {
                    let _ = weak.update(cx, |this, cx| {
                        this.pending_close_window = false;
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
                        this.pending_close_window = false;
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
        self.active_tab().is_some_and(|t| {
            t.editor_state.read(cx).is_composing()
                || t.block_editor
                    .as_ref()
                    .is_some_and(|ta| ta.read(cx).is_composing())
        }) || self.find_input.read(cx).is_composing()
            || self.replace_input.read(cx).is_composing()
            || self.file_filter_input.read(cx).is_composing()
            || self.folder_search_input.read(cx).is_composing()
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
            if self.settings_open {
                self.settings_open = false;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if self.pending_close_tab_id.is_some() {
                self.cancel_pending_close(cx);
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

        // Never steal shortcuts while a modal (settings, unsaved dialog) is open,
        // or when Windows AltGr / character input should win.
        if self.settings_open || self.pending_close_tab_id.is_some() || ev.prefer_character_input {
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
            render_editor_stage(self, idx, p, lang, cx).into_any_element()
        } else {
            render_welcome(self, p, lang, cx).into_any_element()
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
                                .child(render_sidebar(self, panel, p, lang, cx)),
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
                        d.child(render_status_bar(self, p, lang))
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
            .when(self.settings_open, |d| {
                d.child(render_settings_modal(self, p, lang, cx))
            })
            .when_some(self.pending_close_tab_id, |d, tab_id| {
                d.child(render_unsaved_dialog(self, tab_id, p, lang, cx))
            })
            .when_some(self.toast.as_ref(), |d, (msg, is_err, _)| {
                d.child(render_toast(msg, *is_err, p))
            })
    }
}

fn apply_editor_prefs(
    settings: &NibSettings,
    editor: &Entity<EditorState>,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) {
    editor.update(cx, |ed, cx| {
        ed.set_soft_wrap(settings.word_wrap, window, cx);
        ed.set_line_number(settings.show_line_numbers, window, cx);
    });
}
