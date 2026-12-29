use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nib_app_core::{
    Encoding, LargeMmapFile, LineEnding, LoadedFile, ViewMode, detect_language, is_markdown_path,
};
use nib_markdown::{
    DocStats, HeadingItem, MdBlock, apply_task_toggle, compute_stats, extract_outline,
    replace_block, split_blocks,
};
use nib_ui_kit::ui_kit::*;

pub struct DocTab {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub dirty: bool,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub view_mode: ViewMode,
    pub content: String,
    pub large_file: Option<Arc<LargeMmapFile>>,
    pub editor_state: Entity<EditorState>,
    pub preview_state: Entity<TextViewState>,
    pub blocks: Vec<MdBlock>,
    pub outline: Vec<HeadingItem>,
    pub stats: DocStats,
    pub active_block: Option<usize>,
    pub block_editor: Option<Entity<TextareaState>>,
    pub live_scroll: ScrollHandle,
    pub large_scroll: UniformListScrollHandle,
    pub find_matches: Vec<Range<usize>>,
    pub find_current: usize,
    pub revision: u64,
    pub suppressing_editor_sync: bool,
}

impl DocTab {
    pub fn new_empty(
        id: u64,
        title: String,
        initial_content: String,
        view_mode: ViewMode,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let editor_state = cx.new(|cx| {
            let mut st = EditorState::new(window, cx).language("markdown");
            st.set_value(initial_content.clone(), window, cx);
            st
        });
        let preview_state = cx.new(|cx| {
            TextViewState::markdown(&initial_content, cx)
                .selectable(true)
                .hit_testable(true)
        });
        let blocks = split_blocks(&initial_content);
        let outline = extract_outline(&initial_content);
        let stats = compute_stats(&initial_content);
        Self {
            id,
            path: None,
            title,
            dirty: false,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
            view_mode,
            content: initial_content,
            large_file: None,
            editor_state,
            preview_state,
            blocks,
            outline,
            stats,
            active_block: None,
            block_editor: None,
            live_scroll: ScrollHandle::new(),
            large_scroll: UniformListScrollHandle::new(),
            find_matches: Vec::new(),
            find_current: 0,
            revision: 0,
            suppressing_editor_sync: false,
        }
    }

    pub fn from_loaded(
        id: u64,
        path: PathBuf,
        loaded: LoadedFile,
        default_md_mode: ViewMode,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let is_md = is_markdown_path(Some(&path));
        let lang = detect_language(&path);

        match loaded {
            LoadedFile::Editable {
                text,
                encoding,
                line_ending,
                ..
            } => {
                let view_mode = if is_md {
                    default_md_mode
                } else {
                    ViewMode::Source
                };
                let editor_state = cx.new(|cx| {
                    let mut st = EditorState::new(window, cx).language(lang);
                    st.set_value(text.clone(), window, cx);
                    st
                });
                let preview_state = cx.new(|cx| {
                    TextViewState::markdown(&text, cx)
                        .selectable(true)
                        .hit_testable(true)
                });
                let blocks = if is_md {
                    split_blocks(&text)
                } else {
                    Vec::new()
                };
                let outline = if is_md {
                    extract_outline(&text)
                } else {
                    Vec::new()
                };
                let stats = compute_stats(&text);
                Self {
                    id,
                    path: Some(path),
                    title,
                    dirty: false,
                    encoding,
                    line_ending,
                    view_mode,
                    content: text,
                    large_file: None,
                    editor_state,
                    preview_state,
                    blocks,
                    outline,
                    stats,
                    active_block: None,
                    block_editor: None,
                    live_scroll: ScrollHandle::new(),
                    large_scroll: UniformListScrollHandle::new(),
                    find_matches: Vec::new(),
                    find_current: 0,
                    revision: 0,
                    suppressing_editor_sync: false,
                }
            }
            LoadedFile::LargeReadOnly(mmap) => {
                let encoding = mmap.encoding();
                let total_lines = mmap.line_count();
                let editor_state = cx.new(|cx| EditorState::new(window, cx));
                let preview_state = cx.new(|cx| TextViewState::markdown("", cx));
                Self {
                    id,
                    path: Some(path),
                    title,
                    dirty: false,
                    encoding,
                    line_ending: LineEnding::Lf,
                    view_mode: ViewMode::Source,
                    content: String::new(),
                    large_file: Some(Arc::new(mmap)),
                    editor_state,
                    preview_state,
                    blocks: Vec::new(),
                    outline: Vec::new(),
                    stats: DocStats {
                        lines: total_lines,
                        ..Default::default()
                    },
                    active_block: None,
                    block_editor: None,
                    live_scroll: ScrollHandle::new(),
                    large_scroll: UniformListScrollHandle::new(),
                    find_matches: Vec::new(),
                    find_current: 0,
                    revision: 0,
                    suppressing_editor_sync: false,
                }
            }
        }
    }

    pub fn is_large_read_only(&self) -> bool {
        self.large_file.is_some()
    }

    pub fn is_markdown(&self) -> bool {
        !self.is_large_read_only() && is_markdown_path(self.path.as_deref())
    }

    pub fn base_dir(&self) -> Option<PathBuf> {
        self.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf))
    }

    /// Recomputes parsed blocks, outline, stats, and preview `TextViewState` from `self.content`.
    pub fn sync_derived_from_content(&mut self, cx: &mut App) {
        self.stats = compute_stats(&self.content);
        if self.is_markdown() {
            self.blocks = split_blocks(&self.content);
            self.outline = extract_outline(&self.content);
            let snapshot = self.content.clone();
            self.preview_state.update(cx, |st, cx| {
                st.set_text(&snapshot, cx);
            });
        }
    }

    /// Replaces `self.content` programmatically and keeps EditorState + Preview + Outline in sync.
    pub fn set_content(&mut self, new_content: String, mark_dirty: bool, window: &mut Window, cx: &mut App) {
        if self.content == new_content {
            return;
        }
        self.content = new_content.clone();
        if mark_dirty {
            self.dirty = true;
        }
        self.revision = self.revision.wrapping_add(1);
        self.suppressing_editor_sync = true;
        self.editor_state.update(cx, |ed, cx| {
            ed.set_value(new_content, window, cx);
        });
        self.suppressing_editor_sync = false;
        self.sync_derived_from_content(cx);
    }

    /// Called when the Source/Split `EditorState` emits `InputEvent::Change`.
    pub fn pull_from_editor(&mut self, cx: &mut App) -> bool {
        if self.suppressing_editor_sync || self.is_large_read_only() {
            return false;
        }
        let text = self.editor_state.read(cx).value().to_string();
        if text == self.content {
            return false;
        }
        self.content = text;
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        self.active_block = None;
        self.block_editor = None;
        self.sync_derived_from_content(cx);
        true
    }

    /// Activates inline editing on block `block_idx` in Live Preview mode.
    pub fn activate_block(&mut self, block_idx: usize, window: &mut Window, cx: &mut App) {
        if self.is_large_read_only() {
            return;
        }
        if self.active_block == Some(block_idx) && self.block_editor.is_some() {
            return;
        }
        self.commit_active_block(window, cx);
        let Some(block) = self.blocks.get(block_idx) else {
            return;
        };
        let raw = block.raw.clone();
        let ta = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 60)
                .default_value_at_end(raw, cx)
        });
        ta.update(cx, |st, cx| st.focus(window, cx));
        self.active_block = Some(block_idx);
        self.block_editor = Some(ta);
    }

    /// Commits the currently edited Live Preview block back into `self.content`.
    pub fn commit_active_block(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let Some(idx) = self.active_block.take() else {
            self.block_editor = None;
            return false;
        };
        let Some(ta) = self.block_editor.take() else {
            return false;
        };
        let Some(block) = self.blocks.get(idx).cloned() else {
            return false;
        };
        let edited = ta.read(cx).value().to_string();
        let trimmed_end = edited.trim_end_matches('\r');
        if trimmed_end == block.raw {
            return false;
        }
        let updated = replace_block(&self.content, block.byte_range, trimmed_end);
        self.set_content(updated, true, window, cx);
        true
    }

    /// Appends a new blank editable block at the bottom of the document and focuses it.
    pub fn append_new_block(&mut self, initial: &str, window: &mut Window, cx: &mut App) {
        self.commit_active_block(window, cx);
        let mut updated = self.content.clone();
        if !updated.is_empty() {
            if !updated.ends_with('\n') {
                updated.push('\n');
            }
            updated.push('\n');
        }
        let seed = if initial.is_empty() { " " } else { initial };
        updated.push_str(seed);
        self.set_content(updated, true, window, cx);
        if let Some(last) = self.blocks.len().checked_sub(1) {
            self.activate_block(last, window, cx);
            if initial.is_empty()
                && let Some(ta) = &self.block_editor
            {
                ta.update(cx, |st, cx| st.set_value("", window, cx));
            }
        }
    }

    /// Deletes the currently active block in Live Preview mode.
    pub fn delete_active_block(&mut self, window: &mut Window, cx: &mut App) {
        let Some(idx) = self.active_block.take() else {
            return;
        };
        self.block_editor = None;
        let Some(block) = self.blocks.get(idx).cloned() else {
            return;
        };
        let mut range = block.byte_range;
        let bytes = self.content.as_bytes();
        while range.end < bytes.len() && matches!(bytes[range.end], b'\r' | b'\n') {
            range.end += 1;
        }
        let updated = replace_block(&self.content, range, "");
        self.set_content(updated.trim_end().to_owned(), true, window, cx);
    }

    /// Moves the active block up or down by one slot.
    pub fn move_active_block(&mut self, delta: isize, window: &mut Window, cx: &mut App) {
        let Some(idx) = self.active_block else {
            return;
        };
        self.commit_active_block(window, cx);
        let target = idx as isize + delta;
        if target < 0 || target as usize >= self.blocks.len() {
            return;
        }
        let target = target as usize;
        let (a, b) = if idx < target {
            (idx, target)
        } else {
            (target, idx)
        };
        let raw_a = self.blocks[a].raw.clone();
        let raw_b = self.blocks[b].raw.clone();
        let range_a = self.blocks[a].byte_range.clone();
        let range_b = self.blocks[b].byte_range.clone();
        let mut updated = replace_block(&self.content, range_b, &raw_a);
        updated = replace_block(&updated, range_a, &raw_b);
        self.set_content(updated, true, window, cx);
        self.activate_block(target, window, cx);
    }

    /// Applies an interactive Markdown task checkbox toggle (`- [ ]` <-> `- [x]`).
    pub fn toggle_task_checkbox(
        &mut self,
        block_base_offset: usize,
        event: &TaskToggleEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_large_read_only() {
            return;
        }
        let m = event.marker_range();
        let abs = (block_base_offset + m.start)..(block_base_offset + m.end);
        if let Some(updated) = apply_task_toggle(&self.content, abs, event.checked()) {
            self.set_content(updated, true, window, cx);
        }
    }

    /// Recomputes literal search matches in `self.content`.
    pub fn recompute_find(&mut self, query: &str, match_case: bool) {
        self.find_matches.clear();
        self.find_current = 0;
        if query.is_empty() || self.is_large_read_only() {
            return;
        }
        if match_case {
            for (idx, _) in self.content.match_indices(query) {
                self.find_matches.push(idx..idx + query.len());
                if self.find_matches.len() >= 5000 {
                    break;
                }
            }
        } else {
            let hay = self.content.to_lowercase();
            let needle = query.to_lowercase();
            if needle.is_empty() {
                return;
            }
            // Only map byte ranges directly when lengths align safely (ASCII/standard UTF-8).
            if hay.len() == self.content.len() {
                for (idx, _) in hay.match_indices(&needle) {
                    if self.content.is_char_boundary(idx)
                        && self.content.is_char_boundary(idx + needle.len())
                    {
                        self.find_matches.push(idx..idx + needle.len());
                    }
                    if self.find_matches.len() >= 5000 {
                        break;
                    }
                }
            }
        }
    }
}

/// Resolves relative Markdown image URLs against the document's parent folder.
pub fn resolve_markdown_image(base_dir: Option<PathBuf>, uri: &SharedUri) -> ImageSource {
    let raw = uri.as_ref();
    if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("data:") {
        return ImageSource::from(uri.clone());
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return ImageSource::from(path.to_path_buf());
    }
    if let Some(dir) = base_dir {
        let joined = dir.join(path);
        if joined.is_file() {
            return ImageSource::from(joined);
        }
    }
    ImageSource::from(uri.clone())
}
