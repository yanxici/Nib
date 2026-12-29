use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nib_app_core::{
    ContainerHint, DISABLE_SYNTAX_HIGHLIGHT_BYTES, Encoding, ExtractedDocument, HexInspector,
    LARGE_MARKDOWN_SOURCE_BYTES, LargeMmapFile, LineEnding, LoadProgress, LoadedFile,
    UnsupportedFileInfo, UnsupportedKind, ViewMode, detect_language, is_markdown_path,
};
use nib_markdown::{
    DocStats, HeadingItem, MdBlock, apply_task_toggle, block_index_for_offset, compute_stats,
    extract_outline, replace_block, split_blocks,
};
use nib_ui_kit::ui_kit::*;

use crate::hscroll::{self, SoftWrapFlag};

/// Metadata for a WPS / Office / RTF document opened as Notepad-style extracted plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedSourceMeta {
    pub kind: UnsupportedKind,
    pub container: ContainerHint,
    pub extension: String,
    pub byte_len: u64,
}

/// Active Portix-style chunked streaming state on a `DocTab`.
pub struct TabStreamState {
    pub progress: Arc<LoadProgress>,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub active: bool,
    pub partial: bool,
    pub user_edited_during_stream: bool,
    pub pending_append: String,
}

/// Non-standard document stage states encapsulated outside `WorkspaceView`.
pub enum TabSpecialState {
    None,
    Loading {
        byte_len: u64,
        progress: Arc<LoadProgress>,
    },
    ExtractedText(ExtractedSourceMeta),
    Unsupported(UnsupportedFileInfo),
    HexInspect {
        info: UnsupportedFileInfo,
        hex: Arc<HexInspector>,
        scroll: UniformListScrollHandle,
    },
}

pub struct DocTab {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub dirty: bool,
    pub decode_lossy: bool,
    pub fast_mode: bool,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub view_mode: ViewMode,
    pub content: String,
    pub large_file: Option<Arc<LargeMmapFile>>,
    pub special_state: TabSpecialState,
    pub stream: Option<TabStreamState>,
    pub soft_wrap_flag: SoftWrapFlag,
    pub editor_state: Entity<EditorState>,
    pub preview_state: Entity<TextViewState>,
    pub blocks: Vec<MdBlock>,
    pub outline: Vec<HeadingItem>,
    pub stats: DocStats,
    pub active_block: Option<usize>,
    pub block_editor: Option<Entity<TextareaState>>,
    pub live_scroll: ScrollHandle,
    pub read_scroll: ScrollHandle,
    pub split_scroll: ScrollHandle,
    pub large_scroll: UniformListScrollHandle,
    pub find_matches: Vec<Range<usize>>,
    pub find_current: usize,
    pub revision: u64,
    pub derived_revision: u64,
    pub blocks_synced_revision: u64,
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
        let soft_wrap_flag = hscroll::new_soft_wrap_flag();
        hscroll::install_editor_scrollbar(&editor_state, soft_wrap_flag.clone(), cx);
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
            decode_lossy: false,
            fast_mode: false,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
            view_mode,
            content: initial_content,
            large_file: None,
            special_state: TabSpecialState::None,
            stream: None,
            soft_wrap_flag,
            editor_state,
            preview_state,
            blocks,
            outline,
            stats,
            active_block: None,
            block_editor: None,
            live_scroll: ScrollHandle::new(),
            read_scroll: ScrollHandle::new(),
            split_scroll: ScrollHandle::new(),
            large_scroll: UniformListScrollHandle::new(),
            find_matches: Vec::new(),
            find_current: 0,
            revision: 0,
            derived_revision: 0,
            blocks_synced_revision: 0,
            suppressing_editor_sync: false,
        }
    }

    pub fn new_loading(
        id: u64,
        path: PathBuf,
        byte_len: u64,
        progress: Arc<LoadProgress>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let editor_state = cx.new(|cx| EditorState::new(window, cx));
        let soft_wrap_flag = hscroll::new_soft_wrap_flag();
        hscroll::install_editor_scrollbar(&editor_state, soft_wrap_flag.clone(), cx);
        let preview_state = cx.new(|cx| TextViewState::markdown("", cx));
        Self {
            id,
            path: Some(path),
            title,
            dirty: false,
            decode_lossy: false,
            fast_mode: false,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
            view_mode: ViewMode::Source,
            content: String::new(),
            large_file: None,
            special_state: TabSpecialState::Loading { byte_len, progress },
            stream: None,
            soft_wrap_flag,
            editor_state,
            preview_state,
            blocks: Vec::new(),
            outline: Vec::new(),
            stats: DocStats::default(),
            active_block: None,
            block_editor: None,
            live_scroll: ScrollHandle::new(),
            read_scroll: ScrollHandle::new(),
            split_scroll: ScrollHandle::new(),
            large_scroll: UniformListScrollHandle::new(),
            find_matches: Vec::new(),
            find_current: 0,
            revision: 0,
            derived_revision: 0,
            blocks_synced_revision: 0,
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
                byte_len,
                lossy,
            } => {
                let fast_mode = byte_len > DISABLE_SYNTAX_HIGHLIGHT_BYTES;
                let effective_lang = if fast_mode { "plain" } else { lang };
                let view_mode = if is_md && byte_len <= LARGE_MARKDOWN_SOURCE_BYTES {
                    default_md_mode
                } else {
                    ViewMode::Source
                };
                let editor_state = cx.new(|cx| {
                    let mut st = EditorState::new(window, cx).language(effective_lang);
                    st.set_value(text.clone(), window, cx);
                    st
                });
                let soft_wrap_flag = hscroll::new_soft_wrap_flag();
                hscroll::install_editor_scrollbar(&editor_state, soft_wrap_flag.clone(), cx);
                let preview_state = cx.new(|cx| {
                    if is_md && view_mode != ViewMode::Source {
                        TextViewState::markdown(&text, cx)
                            .selectable(true)
                            .hit_testable(true)
                    } else {
                        TextViewState::markdown("", cx)
                            .selectable(true)
                            .hit_testable(true)
                    }
                });
                let blocks = if is_md && view_mode != ViewMode::Source {
                    split_blocks(&text)
                } else {
                    Vec::new()
                };
                let blocks_synced_revision = if is_md && view_mode == ViewMode::Source {
                    u64::MAX
                } else {
                    0
                };
                let outline = if is_md && byte_len <= DISABLE_SYNTAX_HIGHLIGHT_BYTES {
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
                    decode_lossy: lossy,
                    fast_mode,
                    encoding,
                    line_ending,
                    view_mode,
                    content: text,
                    large_file: None,
                    special_state: TabSpecialState::None,
                    stream: None,
                    soft_wrap_flag,
                    editor_state,
                    preview_state,
                    blocks,
                    outline,
                    stats,
                    active_block: None,
                    block_editor: None,
                    live_scroll: ScrollHandle::new(),
                    read_scroll: ScrollHandle::new(),
                    split_scroll: ScrollHandle::new(),
                    large_scroll: UniformListScrollHandle::new(),
                    find_matches: Vec::new(),
                    find_current: 0,
                    revision: 0,
                    derived_revision: 0,
                    blocks_synced_revision,
                    suppressing_editor_sync: false,
                }
            }
            LoadedFile::LargeReadOnly(mmap) => {
                let encoding = mmap.encoding();
                let line_ending = mmap.line_ending();
                let total_lines = mmap.line_count();
                let editor_state = cx.new(|cx| EditorState::new(window, cx));
                let soft_wrap_flag = hscroll::new_soft_wrap_flag();
                hscroll::install_editor_scrollbar(&editor_state, soft_wrap_flag.clone(), cx);
                let preview_state = cx.new(|cx| TextViewState::markdown("", cx));
                Self {
                    id,
                    path: Some(path),
                    title,
                    dirty: false,
                    decode_lossy: false,
                    fast_mode: true,
                    encoding,
                    line_ending,
                    view_mode: ViewMode::Source,
                    content: String::new(),
                    large_file: Some(Arc::new(mmap)),
                    special_state: TabSpecialState::None,
                    stream: None,
                    soft_wrap_flag,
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
                    read_scroll: ScrollHandle::new(),
                    split_scroll: ScrollHandle::new(),
                    large_scroll: UniformListScrollHandle::new(),
                    find_matches: Vec::new(),
                    find_current: 0,
                    revision: 0,
                    derived_revision: 0,
                    blocks_synced_revision: 0,
                    suppressing_editor_sync: false,
                }
            }
            LoadedFile::ExtractedText(ExtractedDocument {
                text,
                source_kind,
                container,
                extension,
                byte_len,
            }) => {
                let fast_mode = text.len() > DISABLE_SYNTAX_HIGHLIGHT_BYTES;
                let editor_state = cx.new(|cx| {
                    let mut st = EditorState::new(window, cx).language("plain");
                    st.set_value(text.clone(), window, cx);
                    st
                });
                let soft_wrap_flag = hscroll::new_soft_wrap_flag();
                hscroll::install_editor_scrollbar(&editor_state, soft_wrap_flag.clone(), cx);
                let preview_state = cx.new(|cx| TextViewState::markdown("", cx));
                let stats = compute_stats(&text);
                Self {
                    id,
                    path: Some(path),
                    title,
                    dirty: false,
                    decode_lossy: false,
                    fast_mode,
                    encoding: Encoding::Utf8,
                    line_ending: LineEnding::Lf,
                    view_mode: ViewMode::Source,
                    content: text,
                    large_file: None,
                    special_state: TabSpecialState::ExtractedText(ExtractedSourceMeta {
                        kind: source_kind,
                        container,
                        extension,
                        byte_len,
                    }),
                    stream: None,
                    soft_wrap_flag,
                    editor_state,
                    preview_state,
                    blocks: Vec::new(),
                    outline: Vec::new(),
                    stats,
                    active_block: None,
                    block_editor: None,
                    live_scroll: ScrollHandle::new(),
                    read_scroll: ScrollHandle::new(),
                    split_scroll: ScrollHandle::new(),
                    large_scroll: UniformListScrollHandle::new(),
                    find_matches: Vec::new(),
                    find_current: 0,
                    revision: 0,
                    derived_revision: 0,
                    blocks_synced_revision: 0,
                    suppressing_editor_sync: false,
                }
            }
            LoadedFile::Unsupported(info) => {
                let editor_state = cx.new(|cx| EditorState::new(window, cx));
                let soft_wrap_flag = hscroll::new_soft_wrap_flag();
                hscroll::install_editor_scrollbar(&editor_state, soft_wrap_flag.clone(), cx);
                let preview_state = cx.new(|cx| TextViewState::markdown("", cx));
                Self {
                    id,
                    path: Some(path),
                    title,
                    dirty: false,
                    decode_lossy: false,
                    fast_mode: false,
                    encoding: Encoding::Utf8,
                    line_ending: LineEnding::Lf,
                    view_mode: ViewMode::Source,
                    content: String::new(),
                    large_file: None,
                    special_state: TabSpecialState::Unsupported(info),
                    stream: None,
                    soft_wrap_flag,
                    editor_state,
                    preview_state,
                    blocks: Vec::new(),
                    outline: Vec::new(),
                    stats: DocStats::default(),
                    active_block: None,
                    block_editor: None,
                    live_scroll: ScrollHandle::new(),
                    read_scroll: ScrollHandle::new(),
                    split_scroll: ScrollHandle::new(),
                    large_scroll: UniformListScrollHandle::new(),
                    find_matches: Vec::new(),
                    find_current: 0,
                    revision: 0,
                    derived_revision: 0,
                    blocks_synced_revision: 0,
                    suppressing_editor_sync: false,
                }
            }
            LoadedFile::Cancelled => {
                let editor_state = cx.new(|cx| EditorState::new(window, cx));
                let soft_wrap_flag = hscroll::new_soft_wrap_flag();
                hscroll::install_editor_scrollbar(&editor_state, soft_wrap_flag.clone(), cx);
                let preview_state = cx.new(|cx| TextViewState::markdown("", cx));
                Self {
                    id,
                    path: Some(path),
                    title,
                    dirty: false,
                    decode_lossy: false,
                    fast_mode: false,
                    encoding: Encoding::Utf8,
                    line_ending: LineEnding::Lf,
                    view_mode: ViewMode::Source,
                    content: String::new(),
                    large_file: None,
                    special_state: TabSpecialState::None,
                    stream: None,
                    soft_wrap_flag,
                    editor_state,
                    preview_state,
                    blocks: Vec::new(),
                    outline: Vec::new(),
                    stats: DocStats::default(),
                    active_block: None,
                    block_editor: None,
                    live_scroll: ScrollHandle::new(),
                    read_scroll: ScrollHandle::new(),
                    split_scroll: ScrollHandle::new(),
                    large_scroll: UniformListScrollHandle::new(),
                    find_matches: Vec::new(),
                    find_current: 0,
                    revision: 0,
                    derived_revision: 0,
                    blocks_synced_revision: 0,
                    suppressing_editor_sync: false,
                }
            }
        }
    }

    pub fn is_large_read_only(&self) -> bool {
        self.large_file.is_some()
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.special_state, TabSpecialState::Loading { .. })
    }

    pub fn is_unsupported(&self) -> bool {
        matches!(self.special_state, TabSpecialState::Unsupported(_))
    }

    pub fn is_hex_inspect(&self) -> bool {
        matches!(self.special_state, TabSpecialState::HexInspect { .. })
    }

    pub fn is_extracted_text(&self) -> bool {
        matches!(self.special_state, TabSpecialState::ExtractedText(_))
    }

    pub fn is_streaming(&self) -> bool {
        self.stream.as_ref().is_some_and(|s| s.active)
    }

    /// True when `progress` belongs to the current load/stream generation of this tab.
    pub fn matches_generation(&self, progress: &Arc<LoadProgress>) -> bool {
        match &self.special_state {
            TabSpecialState::Loading { progress: cur, .. } if Arc::ptr_eq(cur, progress) => true,
            _ => self
                .stream
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(&s.progress, progress)),
        }
    }

    /// Appends a streamed chunk to both `content` and the live `EditorState` without
    /// marking the tab dirty or disturbing the user's scroll position / selection.
    pub fn append_stream_text(&mut self, chunk: &str, window: &mut Window, cx: &mut App) {
        if chunk.is_empty() {
            return;
        }
        self.content.push_str(chunk);
        self.revision = self.revision.wrapping_add(1);
        self.suppressing_editor_sync = true;
        let chunk_owned = chunk.to_owned();
        self.editor_state.update(cx, |ed, cx| {
            let scroll = ed.scroll_offset();
            let sel = ed.selected_range();
            let end = ed.text().len();
            ed.set_selected_range(end..end, cx);
            ed.insert(chunk_owned, window, cx);
            let new_len = ed.text().len();
            ed.set_selected_range(sel.start.min(new_len)..sel.end.min(new_len), cx);
            ed.set_scroll_offset(scroll, cx);
        });
        self.suppressing_editor_sync = false;
        if self.content.len() <= 4 * 1024 * 1024 {
            self.stats = compute_stats(&self.content);
        } else {
            self.stats.lines = self.content.lines().count();
        }
    }

    /// Replaces the editor value once with the complete streamed content while preserving
    /// cursor/scroll, leaving a clean native undo stack.
    pub fn reset_editor_from_content(&mut self, window: &mut Window, cx: &mut App) {
        let content = self.content.clone();
        self.suppressing_editor_sync = true;
        self.editor_state.update(cx, |ed, cx| {
            let scroll = ed.scroll_offset();
            let sel = ed.selected_range();
            ed.set_value(content, window, cx);
            let len = ed.text().len();
            ed.set_selected_range(sel.start.min(len)..sel.end.min(len), cx);
            ed.set_scroll_offset(scroll, cx);
        });
        self.suppressing_editor_sync = false;
    }

    pub fn is_read_only_surface(&self) -> bool {
        self.is_large_read_only()
            || matches!(
                self.special_state,
                TabSpecialState::Loading { .. }
                    | TabSpecialState::Unsupported(_)
                    | TabSpecialState::HexInspect { .. }
            )
    }

    pub fn is_markdown(&self) -> bool {
        !self.is_read_only_surface()
            && !self.is_extracted_text()
            && is_markdown_path(self.path.as_deref())
    }

    pub fn cancel_loading(&mut self) {
        if let TabSpecialState::Loading { progress, .. } = &self.special_state {
            progress.cancel();
        }
        if let Some(stream) = &mut self.stream
            && stream.active
        {
            stream.progress.cancel();
            stream.active = false;
            stream.partial = true;
        }
    }

    pub fn enter_hex_inspect(&mut self, hex: Arc<HexInspector>) {
        if let TabSpecialState::Unsupported(info) =
            std::mem::replace(&mut self.special_state, TabSpecialState::None)
        {
            self.special_state = TabSpecialState::HexInspect {
                info,
                hex,
                scroll: UniformListScrollHandle::new(),
            };
        }
    }

    pub fn exit_hex_inspect(&mut self) {
        if let TabSpecialState::HexInspect { info, .. } =
            std::mem::replace(&mut self.special_state, TabSpecialState::None)
        {
            self.special_state = TabSpecialState::Unsupported(info);
        }
    }

    pub fn base_dir(&self) -> Option<PathBuf> {
        self.path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf))
    }

    /// Returns the UTF-8 byte offset of the start of 1-based line `line_no`.
    pub fn byte_offset_for_line(&self, line_no: usize) -> usize {
        if self.is_large_read_only() || line_no <= 1 {
            return 0;
        }
        let mut cur = 1usize;
        for (idx, b) in self.content.bytes().enumerate() {
            if b == b'\n' {
                cur += 1;
                if cur == line_no {
                    return idx + 1;
                }
            }
        }
        self.content.len()
    }

    /// Recomputes derived metadata (`stats`, `outline`) and, when not in `ViewMode::Source`,
    /// `blocks` + `preview_state` from `self.content`.
    pub fn sync_derived_for_mode(&mut self, cx: &mut App) {
        if self.is_read_only_surface() {
            return;
        }
        if self.derived_revision != self.revision {
            self.stats = compute_stats(&self.content);
            if self.is_markdown() {
                self.outline = extract_outline(&self.content);
            }
            self.derived_revision = self.revision;
        }
        if self.is_markdown()
            && self.view_mode != ViewMode::Source
            && self.blocks_synced_revision != self.revision
        {
            self.blocks = split_blocks(&self.content);
            let snapshot = self.content.clone();
            self.preview_state.update(cx, |st, cx| {
                st.set_text(&snapshot, cx);
            });
            self.blocks_synced_revision = self.revision;
        }
    }

    /// Flushes any deferred derived computation for the current mode immediately.
    pub fn ensure_derived_synced(&mut self, cx: &mut App) {
        self.sync_derived_for_mode(cx);
    }

    /// Recomputes parsed blocks, outline, stats, and preview `TextViewState` from `self.content`.
    pub fn sync_derived_from_content(&mut self, cx: &mut App) {
        self.sync_derived_for_mode(cx);
    }

    /// Replaces `self.content` programmatically and keeps EditorState + Preview + Outline in sync.
    pub fn set_content(
        &mut self,
        new_content: String,
        mark_dirty: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.content == new_content {
            return;
        }
        self.content = new_content.clone();
        if mark_dirty {
            self.dirty = true;
        }
        self.revision = self.revision.wrapping_add(1);
        self.find_matches.clear();
        self.find_current = 0;
        self.active_block = None;
        self.block_editor = None;
        self.suppressing_editor_sync = true;
        self.editor_state.update(cx, |ed, cx| {
            ed.set_value(new_content, window, cx);
        });
        self.suppressing_editor_sync = false;
        self.sync_derived_for_mode(cx);
    }

    /// Called when the Source/Split `EditorState` emits `InputEvent::Change`.
    /// Intentionally defers heavy full-doc `split_blocks` / `extract_outline` / `compute_stats`
    /// / `preview_state.set_text` work to the debounced / on-demand sync path.
    pub fn pull_from_editor(&mut self, cx: &mut App) -> bool {
        if self.suppressing_editor_sync || self.is_read_only_surface() {
            return false;
        }
        let text = self.editor_state.read(cx).value().to_string();
        if text == self.content {
            return false;
        }
        self.content = text;
        self.dirty = true;
        if let Some(stream) = &mut self.stream
            && stream.active
        {
            stream.user_edited_during_stream = true;
        }
        self.revision = self.revision.wrapping_add(1);
        self.find_matches.clear();
        self.find_current = 0;
        self.active_block = None;
        self.block_editor = None;
        true
    }

    /// Activates inline editing on block `block_idx` in Live Preview mode.
    pub fn activate_block(&mut self, block_idx: usize, window: &mut Window, cx: &mut App) {
        if self.is_read_only_surface() {
            return;
        }
        self.ensure_derived_synced(cx);
        if self.active_block == Some(block_idx) && self.block_editor.is_some() {
            return;
        }
        let prev_idx = self.active_block;
        let prev_len = self.content.len();
        let target_start = self.blocks.get(block_idx).map(|b| b.byte_range.start);
        let committed = self.commit_active_block(window, cx);
        let resolved_idx = if committed
            && let Some(prev) = prev_idx
            && let Some(orig_start) = target_start
        {
            if prev < block_idx {
                let delta = self.content.len() as isize - prev_len as isize;
                let shifted = (orig_start as isize + delta).max(0) as usize;
                block_index_for_offset(&self.blocks, shifted).unwrap_or(block_idx)
            } else {
                block_index_for_offset(&self.blocks, orig_start).unwrap_or(block_idx)
            }
        } else {
            block_idx
        };
        let Some(block) = self.blocks.get(resolved_idx) else {
            return;
        };
        let raw = block.raw.clone();
        let ta = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 60)
                .default_value_at_end(raw, cx)
        });
        ta.update(cx, |st, cx| st.focus(window, cx));
        self.active_block = Some(resolved_idx);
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
        self.ensure_derived_synced(cx);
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
        if idx >= self.blocks.len() {
            return;
        }
        let target = idx as isize + delta;
        if target < 0 || (target as usize) >= self.blocks.len() {
            return;
        }
        let target = target as usize;
        if idx == target {
            return;
        }
        let (a, b) = if idx < target {
            (idx, target)
        } else {
            (target, idx)
        };
        let raw_a = self.blocks[a].raw.clone();
        let raw_b = self.blocks[b].raw.clone();
        let range_a = self.blocks[a].byte_range.clone();
        let range_b = self.blocks[b].byte_range.clone();
        if range_a.end > range_b.start {
            return;
        }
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
        if self.is_read_only_surface() {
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
        if query.is_empty() || self.is_read_only_surface() {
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
            let needle = query.to_lowercase();
            if needle.is_empty() {
                return;
            }
            let mut folded = String::with_capacity(self.content.len());
            let mut orig_boundaries: Vec<Option<usize>> =
                Vec::with_capacity(self.content.len() + 1);
            for (orig_byte, ch) in self.content.char_indices() {
                let mut first = true;
                for lc in ch.to_lowercase() {
                    let len_before = folded.len();
                    folded.push(lc);
                    let added = folded.len() - len_before;
                    orig_boundaries.push(if first { Some(orig_byte) } else { None });
                    for _ in 1..added {
                        orig_boundaries.push(None);
                    }
                    first = false;
                }
            }
            orig_boundaries.push(Some(self.content.len()));

            for (idx, _) in folded.match_indices(&needle) {
                if let (Some(Some(orig_start)), Some(Some(orig_end))) = (
                    orig_boundaries.get(idx).copied(),
                    orig_boundaries.get(idx + needle.len()).copied(),
                ) && orig_start <= orig_end
                    && self.content.is_char_boundary(orig_start)
                    && self.content.is_char_boundary(orig_end)
                {
                    self.find_matches.push(orig_start..orig_end);
                    if self.find_matches.len() >= 5000 {
                        break;
                    }
                }
            }
        }
    }
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((hi << 4) | lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn parse_file_uri(raw: &str) -> Option<PathBuf> {
    let rest = raw.strip_prefix("file://")?;
    let (host, tail) = if let Some(after_slash) = rest.strip_prefix('/') {
        ("", after_slash)
    } else if let Some(after_localhost) = rest.strip_prefix("localhost/") {
        ("", after_localhost)
    } else {
        let slash = rest.find('/')?;
        (&rest[..slash], &rest[slash + 1..])
    };
    let decoded = percent_decode_utf8(tail);
    let bytes = decoded.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let normalized = if cfg!(windows) {
            decoded.replace('/', "\\")
        } else {
            decoded
        };
        return Some(PathBuf::from(normalized));
    }
    if !host.is_empty() && cfg!(windows) {
        let unc = format!(r"\\{host}\{}", decoded.replace('/', "\\"));
        return Some(PathBuf::from(unc));
    }
    let abs = format!("/{decoded}");
    Some(PathBuf::from(abs))
}

/// Resolves relative Markdown image URLs against the document's parent folder.
pub fn resolve_markdown_image(base_dir: Option<PathBuf>, uri: &SharedUri) -> ImageSource {
    let raw = uri.as_ref();
    if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("data:") {
        return ImageSource::from(uri.clone());
    }
    if let Some(file_path) = parse_file_uri(raw) {
        return ImageSource::from(file_path);
    }
    let decoded = percent_decode_utf8(raw);
    let path = Path::new(&decoded);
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
