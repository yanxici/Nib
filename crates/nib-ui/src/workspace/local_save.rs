//! Local saves operate on an immutable snapshot. No transport queue or remote
//! retry: the only commit point is a same-directory atomic rename.
use super::*;
use crate::doc_tab::{FileStamp, file_stamp};
use nib_app_core::save_file_atomic_chunks_checked_stamp;

#[derive(Clone, Copy)]
struct SaveIntent {
    tab_id: u64,
    close_after_save: bool,
    continue_window: bool,
}

impl WorkspaceView {
    pub(super) fn save_tab_by_id(
        &mut self,
        tab_id: u64,
        force_save_as: bool,
        close_after_save: bool,
        continue_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            if continue_window {
                self.continue_window_close(window, cx);
            }
            return;
        };
        let intent = SaveIntent {
            tab_id,
            close_after_save,
            continue_window,
        };
        if tab.is_read_only_surface() {
            if close_after_save {
                self.force_close_tab_by_id(tab_id, window, cx);
            }
            if continue_window {
                self.continue_window_close(window, cx);
            }
            return;
        }
        if tab.saving {
            self.reject_save(Key::SavingDocument, cx);
            return;
        }
        if tab.is_streaming() || (tab.stream.is_some() && !force_save_as) {
            self.reject_save(Key::StreamSaveBlocked, cx);
            return;
        }
        if !force_save_as
            && !tab.is_extracted_text()
            && let Some(path) = tab.path.clone()
        {
            self.write_snapshot(intent, path, window, cx);
            return;
        }
        let suggested = if tab.is_extracted_text() {
            extracted_txt_suggested(tab)
        } else if tab.stream.is_some() {
            format!("{}.partial.txt", tab.title)
        } else {
            tab.title.clone()
        };
        let dir = self
            .session
            .workspace_folder
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let picker = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                if let Ok(Ok(Some(path))) = result {
                    this.write_snapshot(intent, path, window, cx);
                } else if intent.continue_window {
                    this.abort_pending_window_close();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn reject_save(&mut self, key: Key, cx: &mut Context<Self>) {
        self.abort_pending_window_close();
        self.show_toast(t(self.locale(), key).into(), true, cx);
    }

    fn write_snapshot(
        &mut self,
        intent: SaveIntent,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == intent.tab_id) else {
            if intent.continue_window {
                self.continue_window_close(window, cx);
            }
            return;
        };
        if tab.saving {
            self.reject_save(Key::SavingDocument, cx);
            return;
        }
        let same = tab
            .normalized_path_key
            .as_ref()
            .is_some_and(|orig| orig == &normalized_path_key(&path));
        // Save As cannot bypass an overwrite guard by choosing the source path.
        if tab.is_streaming()
            || tab.is_read_only_surface()
            || (tab.stream.is_some() && path.exists())
        {
            self.reject_save(Key::StreamSaveBlocked, cx);
            return;
        }
        if same && (tab.decode_lossy || tab.is_extracted_text()) {
            let name = tab.title.clone();
            let msg = fill(t(self.locale(), Key::LossySaveBlocked), &[("name", &name)]);
            self.abort_pending_window_close();
            self.show_toast(msg, true, cx);
            return;
        }
        let expected = file_stamp(&path);
        if same && (tab.disk_stamp.is_none() || tab.disk_stamp != expected) {
            self.reject_save(Key::DiskFileChanged, cx);
            return;
        }
        tab.commit_active_block(window, cx);
        tab.pull_from_editor(cx);
        let encoding = tab.encoding;
        let ending = tab.line_ending;
        let rev = tab.revision;
        let snapshot = tab.editor_state.read(cx).text().clone();
        tab.saving = true;
        let write = move || {
            save_file_atomic_chunks_checked_stamp(
                &path,
                snapshot.chunks(),
                encoding,
                ending,
                expected,
            )?;
            let stamp = file_stamp(&path);
            Ok((path, stamp))
        };
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let result = cx.background_spawn(async move { write() }).await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.finish_save(intent, rev, result, window, cx)
            });
        })
        .detach();
    }

    fn finish_save(
        &mut self,
        intent: SaveIntent,
        revision: u64,
        result: anyhow::Result<(PathBuf, Option<FileStamp>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == intent.tab_id) else {
            return;
        };
        tab.saving = false;
        let (path, stamp) = match result {
            Ok(saved) => saved,
            Err(err) => {
                self.abort_pending_window_close();
                let raw = err.to_string();
                let msg = if let Some(rest) =
                    raw.split_once(nib_app_core::ENCODING_UNREPRESENTABLE_TAG)
                {
                    let tail = rest.1.trim_start_matches('|');
                    let mut parts = tail.splitn(2, '|');
                    let enc_label = parts.next().unwrap_or("").trim();
                    let ch = parts.next().unwrap_or("").trim();
                    fill(
                        t(self.locale(), Key::EncodingUnrepresentableToast),
                        &[("encoding", enc_label), ("char", ch)],
                    )
                } else {
                    fill(t(self.locale(), Key::ToastSaveError), &[("err", &raw)])
                };
                self.show_toast(msg, true, cx);
                return;
            }
        };
        tab.disk_stamp = stamp;
        let new_key = normalized_path_key(&path);
        let duplicate_open = self.tabs.iter().any(|t| {
            t.id != intent.tab_id && t.normalized_path_key.as_deref() == Some(new_key.as_str())
        });
        let tab = self
            .tabs
            .iter_mut()
            .find(|t| t.id == intent.tab_id)
            .unwrap();
        let changed_path = tab.normalized_path_key.as_deref() != Some(new_key.as_str());
        if changed_path {
            tab.title = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            tab.set_path(Some(path.clone()));
            tab.special_state = TabSpecialState::None;
            tab.stream = None;
            tab.decode_lossy = false;
            tab.on_path_changed(window, cx);
            record_recent(&mut self.session.recent_files, &path);
        }
        // User edits are allowed while the snapshot is being encoded. Never mark
        // a newer revision clean or close it as part of the original request.
        tab.pull_from_editor(cx);
        if intent.close_after_save {
            tab.commit_active_block(window, cx);
        }
        let changed = tab.revision != revision;
        tab.dirty = changed;
        let name = tab.title.clone();
        self.invalidate_dir_for_path(&path);
        if changed_path {
            self.persist_session(cx);
        }
        if changed {
            self.reject_save(Key::SavedOlderRevision, cx);
            return;
        }
        let lang = self.locale();
        let msg = if duplicate_open {
            let warn = if lang == Locale::ZhCn {
                "该路径已在另一个标签页中打开"
            } else {
                "path is also open in another tab"
            };
            format!(
                "{} ({warn})",
                fill(t(lang, Key::ToastSaved), &[("name", &name)])
            )
        } else {
            fill(t(lang, Key::ToastSaved), &[("name", &name)])
        };
        self.show_toast(msg, duplicate_open, cx);
        if intent.close_after_save {
            self.force_close_tab_by_id(intent.tab_id, window, cx);
        }
        if intent.continue_window {
            self.continue_window_close(window, cx);
        }
    }
}
