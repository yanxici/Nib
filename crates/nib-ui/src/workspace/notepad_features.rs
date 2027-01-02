use super::*;
use gpui_base::input::Position;
use nib_app_core::{
    Encoding, LineEnding,
    editor_text::parse_go_to_target,
    shell_integration::{
        install_shell_integration, is_shell_integration_installed, local_timestamp_now,
        uninstall_shell_integration,
    },
    text_chunks_are_representable_in,
};

impl WorkspaceView {
    pub fn refresh_shell_integration_state(&mut self) {
        if let Ok(exe) = std::env::current_exe() {
            let installed = is_shell_integration_installed(&exe);
            self.shell_integration_on = installed;
        }
    }

    pub fn shell_integration_enabled(&self) -> bool {
        self.shell_integration_on
    }

    pub fn toggle_shell_integration(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let result = std::env::current_exe()
            .map_err(|e| anyhow::anyhow!(e))
            .and_then(|exe| {
                let r = if enabled {
                    install_shell_integration(&exe)
                } else {
                    uninstall_shell_integration()
                };
                if r.is_ok() {
                    notify_shell_assoc_changed();
                }
                r
            });
        match result {
            Ok(()) => {
                let exe = std::env::current_exe().unwrap_or_default();
                let actual = is_shell_integration_installed(&exe);
                self.shell_integration_on = actual;
                if actual != enabled {
                    let msg = fill(
                        t(self.locale(), Key::SettingsShellError),
                        &[("detail", "registry state mismatch")],
                    );
                    self.show_toast(msg, true, cx);
                } else {
                    self.show_toast(
                        t(
                            self.locale(),
                            if actual {
                                Key::SettingsShellStatusOn
                            } else {
                                Key::SettingsShellStatusOff
                            },
                        )
                        .to_owned(),
                        false,
                        cx,
                    );
                }
            }
            Err(err) => {
                let msg = fill(
                    t(self.locale(), Key::SettingsShellError),
                    &[("detail", &err.to_string())],
                );
                self.show_toast(msg, true, cx);
            }
        }
        cx.notify();
    }

    /// Switch the active document's target encoding. Refuses to switch if the
    /// text contains characters the target encoding cannot represent.
    pub fn set_active_encoding(
        &mut self,
        encoding: Encoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status_picker = None;
        let Some(idx) = self.active_tab else { return };
        if self.tabs[idx].is_read_only_surface() || self.tabs[idx].is_streaming() {
            cx.notify();
            return;
        }
        self.tabs[idx].commit_active_block(window, cx);
        self.tabs[idx].pull_from_editor(cx);
        let representable = {
            let text = self.tabs[idx].editor_state.read(cx).text();
            text_chunks_are_representable_in(text.chunks(), encoding)
        };
        if !representable {
            let msg = fill(
                t(self.locale(), Key::EncodingUnrepresentableSwitch),
                &[("encoding", encoding.label())],
            );
            self.show_toast(msg, true, cx);
            return;
        }
        let tab = &mut self.tabs[idx];
        if tab.encoding != encoding {
            tab.encoding = encoding;
            tab.dirty = true;
            tab.revision = tab.revision.wrapping_add(1);
            let msg = fill(
                t(self.locale(), Key::EncodingSwitchDirtyHint),
                &[("encoding", encoding.label())],
            );
            self.show_toast(msg, false, cx);
        }
        cx.notify();
    }

    pub fn set_active_line_ending(&mut self, ending: LineEnding, cx: &mut Context<Self>) {
        self.status_picker = None;
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.is_read_only_surface() || tab.is_streaming() {
            cx.notify();
            return;
        }
        if tab.line_ending != ending {
            tab.line_ending = ending;
            tab.dirty = true;
            tab.revision = tab.revision.wrapping_add(1);
            let msg = fill(
                t(self.locale(), Key::LineEndingSwitchDirtyHint),
                &[("ending", ending.label())],
            );
            self.show_toast(msg, false, cx);
        }
        cx.notify();
    }

    pub fn insert_timestamp_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ts = local_timestamp_now();
        self.insert_plain_text_at_cursor(&ts, window, cx);
    }

    fn insert_plain_text_at_cursor(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if tab.is_read_only_surface() || tab.is_streaming() {
            self.show_toast(
                t(self.locale(), Key::InsertTimestampReadOnly).to_owned(),
                true,
                cx,
            );
            return;
        }
        if tab.is_markdown() && tab.view_mode == ViewMode::Read {
            return;
        }
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.view_mode == ViewMode::Live && tab.is_markdown() {
            if let Some(ta) = tab.block_editor.clone() {
                ta.update(cx, |st, cx| {
                    st.replace(text.to_owned(), window, cx);
                    st.focus(window, cx);
                });
            } else {
                tab.append_new_block(text, window, cx);
            }
        } else {
            tab.editor_state.update(cx, |ed, cx| {
                ed.replace(text.to_owned(), window, cx);
                ed.focus(window, cx);
            });
        }
        let changed = tab.pull_from_editor(cx);
        if changed {
            crate::wrap_job::on_edit(tab, cx);
        }
        tab.ensure_derived_synced(cx);
        if changed && self.find_open {
            self.refresh_find_matches(cx);
        }
        cx.notify();
    }

    pub fn open_go_to_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab() {
            if tab.is_unsupported() || tab.is_hex_inspect() || tab.is_loading() {
                return;
            }
        } else {
            return;
        }
        self.context_menu = None;
        self.status_picker = None;
        self.find_open = false;
        self.find_debounce_task = None;
        self.go_to_open = true;
        self.go_to_error = None;
        let current_line = self
            .active_tab()
            .map(|tab| {
                let ed = tab.editor_state.read(cx);
                let pos = ed.cursor_position();
                pos.line.saturating_add(1)
            })
            .unwrap_or(1);
        self.go_to_input.update(cx, |st, cx| {
            st.set_value(current_line.to_string(), window, cx);
            st.focus(window, cx);
        });
        let len = current_line.to_string().len();
        self.go_to_input.update(cx, |st, cx| {
            st.set_selected_range(0..len, cx);
        });
        cx.notify();
    }

    pub fn close_go_to_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.go_to_open {
            return;
        }
        self.go_to_open = false;
        self.go_to_error = None;
        if let Some(tab) = self.active_tab() {
            if tab.is_read_only_surface() || (tab.is_markdown() && tab.view_mode == ViewMode::Read)
            {
                self.focus_handle.focus(window, cx);
            } else if tab.is_markdown() && tab.view_mode == ViewMode::Live {
                if let Some(ta) = tab.block_editor.clone() {
                    ta.update(cx, |st, cx| st.focus(window, cx));
                } else {
                    self.focus_handle.focus(window, cx);
                }
            } else {
                tab.editor_state.update(cx, |ed, cx| ed.focus(window, cx));
            }
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub fn submit_go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.go_to_input.read(cx).value().to_string();
        let Some((line_1, col_1)) = parse_go_to_target(&raw) else {
            self.go_to_error = Some(t(self.locale(), Key::GoToInvalid).to_owned());
            cx.notify();
            return;
        };
        self.jump_active_to_line(line_1, col_1, window, cx);
        self.close_go_to_bar(window, cx);
    }

    fn jump_active_to_line(
        &mut self,
        line_1: u64,
        col_1: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.active_tab else { return };
        let tab = &mut self.tabs[idx];
        if let Some(mmap) = tab.large_file.as_ref() {
            let last = mmap.line_count().max(1) as u64;
            let target = line_1.clamp(1, last).saturating_sub(1) as usize;
            tab.large_scroll.scroll_to_item(target, ScrollStrategy::Top);
            cx.notify();
            return;
        }

        tab.commit_active_block(window, cx);
        tab.pull_from_editor(cx);
        tab.ensure_derived_synced(cx);
        let (byte_offset, row, character) = {
            let ed = tab.editor_state.read(cx);
            let text = ed.text();
            let lines_len = text.lines_len().max(1);
            let row = (line_1.min(lines_len as u64).saturating_sub(1)) as usize;
            let line_start = text.line_start_offset(row);
            let col0 = col_1.unwrap_or(1).saturating_sub(1);
            let mut char_count = 0u32;
            let mut byte_off = line_start;
            for ch in text.slice_lines(row..row + 1).chars() {
                if ch == '\r' || ch == '\n' || char_count as u64 >= col0 {
                    break;
                }
                byte_off += ch.len_utf8();
                char_count = char_count.saturating_add(1);
            }
            (byte_off.min(text.len()), row, char_count)
        };

        match tab.view_mode {
            ViewMode::Live if tab.is_markdown() => {
                if let Some(blk_idx) = block_index_for_offset(&tab.blocks, byte_offset) {
                    tab.activate_block(blk_idx, window, cx);
                    tab.live_scroll.scroll_to(ListOffset {
                        item_ix: blk_idx,
                        offset_in_item: px(0.),
                    });
                }
            }
            ViewMode::Read if tab.is_markdown() => {
                super::reveal_preview_source_line(tab, byte_offset, cx);
            }
            _ => {
                tab.editor_state.update(cx, |ed, cx| {
                    ed.set_cursor_position(Position::new(row as u32, character), window, cx);
                    ed.focus(window, cx);
                });
                if tab.view_mode == ViewMode::Split && tab.is_markdown() {
                    super::reveal_preview_source_line(tab, byte_offset, cx);
                }
            }
        }
        cx.notify();
    }

    /// Open paths forwarded from another Nib process (e.g. Explorer "Open with Nib")
    /// and bring this window to the front.
    pub fn open_forwarded_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut last_file_idx = None;
        let mut opened_dir = false;
        for p in paths {
            if p.is_dir() {
                self.session.workspace_folder = Some(p);
                self.expanded_dirs.clear();
                self.left_panel = Some(LeftPanel::Files);
                self.settings.sidebar_open = true;
                opened_dir = true;
            } else {
                self.open_file_path(p, window, cx);
                last_file_idx = self.active_tab;
            }
        }
        if opened_dir {
            self.refresh_dir_cache_silent(cx);
        }
        if let Some(idx) = last_file_idx {
            self.active_tab = Some(idx);
            self.tab_scroll.scroll_to_item(idx);
        }
        self.persist_session(cx);
        activate_main_window(window, cx);
        cx.notify();
    }

    /// Wait on an IPC channel in a background task so incoming "Open with Nib"
    /// requests from Explorer reuse tabs in this window with zero idle polling.
    pub fn attach_ipc_receiver(
        &mut self,
        rx: std::sync::mpsc::Receiver<Vec<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, win_cx| {
            let mut rx = rx;
            loop {
                let (rx_back, merged, disconnected) = win_cx
                    .background_spawn(async move {
                        let mut merged: Vec<PathBuf> = Vec::new();
                        let mut disconnected = false;
                        match rx.recv() {
                            Ok(mut paths) => {
                                merged.append(&mut paths);
                                loop {
                                    match rx.try_recv() {
                                        Ok(mut more) => merged.append(&mut more),
                                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                            disconnected = true;
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(std::sync::mpsc::RecvError) => {
                                disconnected = true;
                            }
                        }
                        (rx, merged, disconnected)
                    })
                    .await;
                rx = rx_back;
                if !merged.is_empty()
                    && this
                        .update_in(win_cx, |this, window, cx| {
                            this.open_forwarded_paths(merged, window, cx);
                        })
                        .is_err()
                {
                    break;
                }
                if disconnected {
                    break;
                }
            }
        })
        .detach();
    }
}

/// Bring this process's main window to the foreground, restoring it if minimized.
pub(crate) fn activate_main_window(_window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::{HWND, LPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE,
            SetForegroundWindow, ShowWindow,
        };
        use windows::core::BOOL;

        struct WinEnum {
            pid: u32,
            hwnd: isize,
        }
        unsafe extern "system" fn enum_cb(h: HWND, lp: LPARAM) -> BOOL {
            unsafe {
                let state = &mut *(lp.0 as *mut WinEnum);
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid == state.pid && IsWindowVisible(h).as_bool() {
                    state.hwnd = h.0 as isize;
                    return BOOL(0);
                }
                BOOL(1)
            }
        }

        let mut state = WinEnum {
            pid: std::process::id(),
            hwnd: 0,
        };
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut state as *mut WinEnum as isize));
        if state.hwnd != 0 {
            let hwnd = HWND(state.hwnd as *mut _);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
    cx.activate(true);
}

fn notify_shell_assoc_changed() {
    #[cfg(target_os = "windows")]
    unsafe {
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn SHChangeNotify(
                wEventId: i32,
                uFlags: u32,
                dwItem1: *const std::ffi::c_void,
                dwItem2: *const std::ffi::c_void,
            );
        }
        SHChangeNotify(0x08000000, 0, std::ptr::null(), std::ptr::null());
    }
}
