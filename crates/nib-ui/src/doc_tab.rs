use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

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

static NEXT_BLOCK_ID: AtomicU64 = AtomicU64::new(1);

const IMAGE_CACHE_LIMIT: usize = 512;
const MAX_MARKDOWN_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct ImageResolveCache {
    entries: HashMap<(PathBuf, String), (Option<PathBuf>, u64)>,
    tick: u64,
}

impl ImageResolveCache {
    fn evict_oldest_half(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        let mut ticks: Vec<u64> = self.entries.values().map(|&(_, tick)| tick).collect();
        let mid = ticks.len() / 2;
        let (_, &mut cutoff, _) = ticks.select_nth_unstable(mid);
        self.entries.retain(|_, &mut (_, tick)| tick > cutoff);
        if self.entries.len() >= IMAGE_CACHE_LIMIT {
            self.entries.clear();
        }
    }

    fn get(&mut self, key: &(PathBuf, String)) -> Option<Option<PathBuf>> {
        self.tick = self.tick.wrapping_add(1);
        let entry = self.entries.get_mut(key)?;
        entry.1 = self.tick;
        Some(entry.0.clone())
    }

    fn insert(&mut self, key: (PathBuf, String), value: Option<PathBuf>) {
        if self.entries.len() >= IMAGE_CACHE_LIMIT && !self.entries.contains_key(&key) {
            self.evict_oldest_half();
        }
        self.tick = self.tick.wrapping_add(1);
        self.entries.insert(key, (value, self.tick));
    }
}

fn image_resolve_cache() -> &'static Mutex<ImageResolveCache> {
    static CACHE: OnceLock<Mutex<ImageResolveCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ImageResolveCache::default()))
}

pub fn normalize_path_key(path: &Path) -> String {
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

pub use nib_app_core::{FileStamp, file_stamp};

pub struct DocTab {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub normalized_path_key: Option<String>,
    pub title: String,
    pub dirty: bool,
    pub decode_lossy: bool,
    pub fast_mode: bool,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub view_mode: ViewMode,
    /// Mirror for Markdown and small documents only. Large Source documents use
    /// editor_state.text() directly, including for find, edits and saving.
    pub content: String,
    rope_only: bool,
    editor_revision: u64,
    pub disk_stamp: Option<FileStamp>,
    pub saving: bool,
    pub budget_read_only: bool,
    pub wrap_job: crate::wrap_job::WrapJob,
    pub find_index: crate::find::FindIndex,
    pub large_file: Option<Arc<LargeMmapFile>>,
    pub special_state: TabSpecialState,
    pub stream: Option<TabStreamState>,
    pub soft_wrap_flag: SoftWrapFlag,
    pub editor_state: Entity<EditorState>,
    pub preview_state: Entity<TextViewState>,
    pub blocks: Vec<MdBlock>,
    pub block_raw_cache: Vec<SharedString>,
    pub block_ids: Vec<u64>,
    next_block_id: u64,
    pub outline: Vec<HeadingItem>,
    pub stats: DocStats,
    pub active_block: Option<usize>,
    pub block_editor: Option<Entity<TextareaState>>,
    pub live_scroll: ListState,
    pub read_scroll: ScrollHandle,
    pub split_scroll: ScrollHandle,
    pub large_scroll: UniformListScrollHandle,
    pub find_matches: Vec<Range<usize>>,
    pub find_current: usize,
    pub revision: u64,
    pub derived_revision: u64,
    pub(crate) pending_sync: Option<Task<()>>,
    pub blocks_synced_revision: u64,
    preview_synced_revision: u64,
    pub suppressing_editor_sync: bool,
    pub pending_jump_line: Option<usize>,
    pub forced_source_only: bool,
}

impl Drop for DocTab {
    fn drop(&mut self) {
        self.cancel_loading();
    }
}

impl DocTab {
    fn blank(
        id: u64,
        path: Option<PathBuf>,
        title: String,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let title = path.as_ref().map_or(title, |p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        });
        // Never build a temporary wrap tree before the editor knows its viewport.
        let editor_state = cx.new(|cx| {
            let mut ed = EditorState::new(window, cx)
                .soft_wrap(false)
                .searchable(false);
            ed.set_highlighter_factory(crate::syntax::highlighter_factory(), cx);
            ed
        });
        let soft_wrap_flag = hscroll::new_soft_wrap_flag();
        hscroll::install_editor_scrollbar(&editor_state, soft_wrap_flag.clone(), cx);
        let preview_state = cx.new(|cx| {
            TextViewState::markdown("", cx)
                .selectable(true)
                .hit_testable(true)
        });
        let normalized_path_key = path.as_deref().map(normalize_path_key);
        Self {
            id,
            disk_stamp: path.as_deref().and_then(file_stamp),
            path,
            normalized_path_key,
            title,
            dirty: false,
            decode_lossy: false,
            fast_mode: false,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
            view_mode: ViewMode::Source,
            content: String::new(),
            rope_only: false,
            editor_revision: 0,
            saving: false,
            budget_read_only: false,
            wrap_job: Default::default(),
            large_file: None,
            special_state: TabSpecialState::None,
            stream: None,
            soft_wrap_flag,
            editor_state,
            preview_state,
            blocks: Vec::new(),
            block_raw_cache: Vec::new(),
            block_ids: Vec::new(),
            next_block_id: 0,
            outline: Vec::new(),
            stats: DocStats::default(),
            active_block: None,
            block_editor: None,
            live_scroll: ListState::new(0, ListAlignment::Top, px(180.)),
            read_scroll: ScrollHandle::new(),
            split_scroll: ScrollHandle::new(),
            large_scroll: UniformListScrollHandle::new(),
            find_index: Default::default(),
            find_matches: Vec::new(),
            find_current: 0,
            revision: 0,
            derived_revision: u64::MAX,
            pending_sync: None,
            blocks_synced_revision: u64::MAX,
            preview_synced_revision: u64::MAX,
            suppressing_editor_sync: false,
            pending_jump_line: None,
            forced_source_only: false,
        }
    }

    pub fn new_empty(
        id: u64,
        title: String,
        initial_content: String,
        view_mode: ViewMode,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let mut tab = Self::blank(id, None, title, window, cx);
        tab.view_mode = view_mode;
        tab.initialize_text(initial_content, "markdown", window, cx);
        tab
    }

    pub fn new_loading(
        id: u64,
        path: PathBuf,
        byte_len: u64,
        progress: Arc<LoadProgress>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let mut tab = Self::blank(id, Some(path), String::new(), window, cx);
        tab.special_state = TabSpecialState::Loading { byte_len, progress };
        tab
    }

    pub fn from_loaded(
        id: u64,
        path: PathBuf,
        loaded: LoadedFile,
        default_md_mode: ViewMode,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let lang = detect_language(&path);
        let mut tab = Self::blank(id, Some(path), String::new(), window, cx);
        match loaded {
            LoadedFile::Editable {
                text,
                encoding,
                line_ending,
                byte_len,
                lossy,
            } => {
                tab.encoding = encoding;
                tab.line_ending = line_ending;
                tab.decode_lossy = lossy;
                tab.fast_mode = byte_len > DISABLE_SYNTAX_HIGHLIGHT_BYTES;
                if tab.is_markdown() && byte_len <= LARGE_MARKDOWN_SOURCE_BYTES {
                    tab.view_mode = default_md_mode;
                }
                tab.initialize_text(text, lang, window, cx);
            }
            LoadedFile::LargeReadOnly(mmap) => {
                tab.encoding = mmap.encoding();
                tab.line_ending = mmap.line_ending();
                tab.stats.lines = mmap.line_count();
                tab.large_file = Some(Arc::new(mmap));
                tab.fast_mode = true;
            }
            LoadedFile::ExtractedText(ExtractedDocument {
                text,
                source_kind,
                container,
                extension,
                byte_len,
            }) => {
                tab.special_state = TabSpecialState::ExtractedText(ExtractedSourceMeta {
                    kind: source_kind,
                    container,
                    extension,
                    byte_len,
                });
                tab.initialize_text(text, "plain", window, cx);
            }
            LoadedFile::Unsupported(info) => tab.special_state = TabSpecialState::Unsupported(info),
            LoadedFile::Cancelled => {}
        }
        tab
    }

    fn initialize_text(&mut self, text: String, language: &str, window: &mut Window, cx: &mut App) {
        self.fast_mode |= text.len() > DISABLE_SYNTAX_HIGHLIGHT_BYTES;
        self.rope_only = self.fast_mode && self.view_mode == ViewMode::Source;
        if !self.rope_only {
            self.content = text.clone();
        }
        self.editor_state.update(cx, |ed, cx| {
            ed.set_highlighter(if self.fast_mode { "plain" } else { language }, cx);
            ed.set_folding(!self.fast_mode, window, cx);
            ed.set_value(text, window, cx);
            self.editor_revision = ed.document_revision();
        });
        self.sync_derived_for_mode(cx);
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
                .is_some_and(|s| s.active && Arc::ptr_eq(&s.progress, progress)),
        }
    }

    pub fn rope_only(&self) -> bool {
        self.rope_only
    }

    fn alloc_block_id(&mut self) -> u64 {
        let id = NEXT_BLOCK_ID.fetch_add(1, Ordering::Relaxed);
        self.next_block_id = id;
        id
    }

    pub fn set_path(&mut self, path: Option<PathBuf>) {
        self.normalized_path_key = path.as_deref().map(normalize_path_key);
        self.path = path;
    }

    pub fn refresh_normalized_path_key(&mut self) {
        self.normalized_path_key = self.path.as_deref().map(normalize_path_key);
    }

    fn invalidate_content(&mut self) {
        self.pending_sync = None;
        self.revision = self.revision.wrapping_add(1);
        self.find_index = Default::default();
        self.find_matches.clear();
        self.find_current = 0;
        if let Some(idx) = self.active_block.take()
            && idx < self.live_scroll.item_count()
        {
            self.live_scroll.splice(idx..idx + 1, 1);
        }
        self.block_editor = None;
    }

    pub fn on_path_changed(&mut self, window: &mut Window, cx: &mut App) {
        if self.is_read_only_surface() {
            return;
        }
        let lang = self.path.as_deref().map(detect_language).unwrap_or("plain");
        if !self.is_markdown() {
            self.view_mode = ViewMode::Source;
        }
        self.outline.clear();
        self.blocks.clear();
        self.block_raw_cache.clear();
        self.block_ids.clear();
        if let Some(idx) = self.active_block.take()
            && idx < self.live_scroll.item_count()
        {
            self.live_scroll.splice(idx..idx + 1, 1);
        }
        self.block_editor = None;
        self.derived_revision = u64::MAX;
        self.blocks_synced_revision = u64::MAX;
        self.preview_synced_revision = u64::MAX;
        self.pending_sync = None;
        self.editor_state.update(cx, |ed, cx| {
            ed.set_highlighter(if self.fast_mode { "plain" } else { lang }, cx);
            ed.set_folding(!self.fast_mode, window, cx);
        });
        self.sync_derived_for_mode(cx);
    }

    pub fn start_stream(&mut self, text: String, total: u64, window: &mut Window, cx: &mut App) {
        self.special_state = TabSpecialState::None;
        self.fast_mode = total > DISABLE_SYNTAX_HIGHLIGHT_BYTES as u64;
        self.view_mode = ViewMode::Source;
        self.soft_wrap_flag.set(false);
        self.editor_state
            .update(cx, |ed, cx| ed.set_soft_wrap(false, window, cx));
        self.invalidate_content();
        self.content.clear();
        let language = self.path.as_deref().map(detect_language).unwrap_or("plain");
        self.initialize_text(text, language, window, cx);
    }

    pub fn append_stream_text(&mut self, chunk: &str, window: &mut Window, cx: &mut App) {
        if chunk.is_empty() {
            return;
        }
        // Account for edits queued by GPUI before recording the silent append's revision.
        self.pull_from_editor(cx);
        self.editor_state.update(cx, |ed, cx| {
            ed.append_without_undo(chunk, window, cx);
            self.editor_revision = ed.document_revision();
            self.stats.lines = ed.text().lines_len();
            if !self.fast_mode && ed.text().len() > DISABLE_SYNTAX_HIGHLIGHT_BYTES {
                self.fast_mode = true;
                self.rope_only = true;
                self.content = String::new();
                ed.set_highlighter("plain", cx);
                ed.set_folding(false, window, cx);
            }
        });
        if !self.rope_only {
            self.content.push_str(chunk);
        }
        // Stream appends arrive in bursts while in Source mode: advance the
        // revision and cancel active find jobs only when present, without
        // tearing down unrelated sync/block state on every chunk.
        self.revision = self.revision.wrapping_add(1);
        if self.find_index.is_active() {
            self.find_index = Default::default();
        }
        if !self.find_matches.is_empty() {
            self.find_matches.clear();
        }
        if self.find_current != 0 {
            self.find_current = 0;
        }
    }

    pub fn set_rope_content(&mut self, text: Rope, window: &mut Window, cx: &mut App) {
        if text.len() <= DISABLE_SYNTAX_HIGHLIGHT_BYTES {
            self.set_content(text.to_string(), true, window, cx);
            return;
        }
        self.view_mode = ViewMode::Source;
        self.fast_mode = true;
        self.rope_only = true;
        self.content = String::new();
        self.dirty = true;
        self.invalidate_content();
        self.soft_wrap_flag.set(false);
        self.editor_state.update(cx, |ed, cx| {
            ed.set_plain_rope(text, window, cx);
            self.editor_revision = ed.document_revision();
        });
        self.sync_derived_for_mode(cx);
    }

    /// Only an explicit Markdown operation may request a contiguous mirror of a
    /// large source document. Retain the historical 32 MiB preview ceiling.
    pub fn prepare_markdown(&mut self, cx: &App) -> bool {
        if !self.rope_only {
            return true;
        }
        let text = self.editor_state.read(cx).text();
        if text.len() > MAX_MARKDOWN_BYTES {
            return false;
        }
        self.content = text.to_string();
        self.rope_only = false;
        self.derived_revision = self.revision.wrapping_sub(1);
        true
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
            && !self.is_streaming()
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
    pub fn byte_offset_for_line(&self, line_no: usize, cx: &App) -> usize {
        self.editor_state
            .read(cx)
            .text()
            .line_start_offset(line_no.saturating_sub(1))
    }

    /// Live builds individual blocks. Only Read and Split consume the full preview.
    pub fn sync_derived_for_mode(&mut self, cx: &mut App) {
        if self.is_read_only_surface() {
            return;
        }
        if self.rope_only {
            self.stats = DocStats {
                lines: self.editor_state.read(cx).text().lines_len(),
                ..Default::default()
            };
            self.outline.clear();
            self.blocks.clear();
            self.block_raw_cache.clear();
            self.block_ids.clear();
            self.blocks_synced_revision = u64::MAX;
            self.preview_synced_revision = u64::MAX;
            self.derived_revision = self.revision;
            return;
        }
        if self.derived_revision != self.revision {
            self.stats = compute_stats(&self.content);
            if self.is_markdown() {
                self.outline = extract_outline(&self.content);
            }
            self.derived_revision = self.revision;
        }
        if !self.is_markdown() {
            return;
        }
        match self.view_mode {
            ViewMode::Live if self.blocks_synced_revision != self.revision => {
                let new_blocks = split_blocks(&self.content);
                let old_len = self.blocks.len();
                let new_len = new_blocks.len();
                let can_splice = self.blocks_synced_revision != u64::MAX
                    && self.live_scroll.item_count() == old_len + 1
                    && self.block_ids.len() == old_len
                    && self.block_raw_cache.len() == old_len
                    && old_len > 0
                    && new_len > 0;
                let (prefix, suffix) = if can_splice {
                    let common_min = old_len.min(new_len);
                    let mut prefix = 0;
                    while prefix < common_min && self.blocks[prefix].raw == new_blocks[prefix].raw {
                        prefix += 1;
                    }
                    let mut suffix = 0;
                    while suffix < (common_min - prefix)
                        && self.blocks[old_len - 1 - suffix].raw
                            == new_blocks[new_len - 1 - suffix].raw
                    {
                        suffix += 1;
                    }
                    (prefix, suffix)
                } else {
                    (0, 0)
                };
                let reuse = can_splice && (prefix > 0 || suffix > 0);
                let mut new_ids = Vec::with_capacity(new_len);
                let mut new_raw_cache = Vec::with_capacity(new_len);
                if reuse {
                    new_ids.extend_from_slice(&self.block_ids[..prefix]);
                    new_raw_cache.extend(self.block_raw_cache[..prefix].iter().cloned());
                    for block in &new_blocks[prefix..new_len - suffix] {
                        new_ids.push(self.alloc_block_id());
                        new_raw_cache.push(SharedString::from(block.raw.clone()));
                    }
                    if suffix > 0 {
                        new_ids.extend_from_slice(&self.block_ids[old_len - suffix..]);
                        new_raw_cache
                            .extend(self.block_raw_cache[old_len - suffix..].iter().cloned());
                    }
                    let old_start = prefix;
                    let old_end = old_len - suffix;
                    let new_count = new_len - prefix - suffix;
                    if old_start != old_end || new_count > 0 {
                        self.live_scroll.splice(old_start..old_end, new_count);
                    }
                } else {
                    let anchor = self.live_scroll.logical_scroll_top();
                    for block in &new_blocks {
                        new_ids.push(self.alloc_block_id());
                        new_raw_cache.push(SharedString::from(block.raw.clone()));
                    }
                    // Include the add-block row. Replace the height estimate as each row is laid out.
                    self.live_scroll
                        .reset_with_uniform_height(new_len + 1, px(48.));
                    self.live_scroll.scroll_to(anchor);
                }
                self.blocks = new_blocks;
                self.block_ids = new_ids;
                self.block_raw_cache = new_raw_cache;
                self.blocks_synced_revision = self.revision;
            }
            ViewMode::Read | ViewMode::Split if self.preview_synced_revision != self.revision => {
                self.preview_state
                    .update(cx, |st, cx| st.set_text(&self.content, cx));
                self.preview_synced_revision = self.revision;
            }
            _ => {}
        }
    }

    /// Flushes any deferred derived computation for the current mode immediately.
    pub fn ensure_derived_synced(&mut self, cx: &mut App) {
        self.sync_derived_for_mode(cx);
    }

    /// Refreshes derived data for the current view.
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
        if !self.rope_only && self.content == new_content {
            return;
        }
        self.dirty |= mark_dirty;
        self.invalidate_content();
        self.fast_mode = new_content.len() > DISABLE_SYNTAX_HIGHLIGHT_BYTES;
        self.rope_only = self.fast_mode && self.view_mode == ViewMode::Source;
        self.content = if self.rope_only {
            String::new()
        } else {
            new_content.clone()
        };
        self.editor_state.update(cx, |ed, cx| {
            if self.rope_only {
                ed.set_highlighter("plain", cx);
                ed.set_folding(false, window, cx);
            }
            ed.set_value(new_content, window, cx);
            self.editor_revision = ed.document_revision();
        });
        self.sync_derived_for_mode(cx);
    }

    /// Track the editor's revision, not just the length: a same-size edit still
    /// invalidates a search. Large documents never flatten the Rope on a keystroke.
    pub fn pull_from_editor(&mut self, cx: &mut App) -> bool {
        if self.suppressing_editor_sync || self.is_read_only_surface() {
            return false;
        }
        let editor = self.editor_state.read(cx);
        if self.editor_revision == editor.document_revision() {
            return false;
        }
        self.editor_revision = editor.document_revision();
        let text = editor.text();
        let over_md_ceiling = self.view_mode != ViewMode::Source && text.len() > MAX_MARKDOWN_BYTES;
        self.fast_mode = text.len() > DISABLE_SYNTAX_HIGHLIGHT_BYTES
            || self
                .stream
                .as_ref()
                .is_some_and(|s| s.active && s.total_bytes > DISABLE_SYNTAX_HIGHLIGHT_BYTES as u64);
        if over_md_ceiling {
            self.view_mode = ViewMode::Source;
            self.rope_only = true;
            self.content.clear();
            self.blocks.clear();
            self.outline.clear();
            self.block_raw_cache.clear();
            self.block_ids.clear();
            self.blocks_synced_revision = u64::MAX;
            self.preview_synced_revision = u64::MAX;
            self.stats = DocStats {
                lines: text.lines_len(),
                ..Default::default()
            };
            self.forced_source_only = true;
        } else if self.fast_mode && self.view_mode == ViewMode::Source {
            self.content = String::new();
            self.rope_only = true;
            self.stats = DocStats {
                lines: text.lines_len(),
                ..Default::default()
            };
        } else {
            let updated = text.to_string();
            if !self.rope_only && updated == self.content {
                return false;
            }
            self.content = updated;
            self.rope_only = false;
        }
        self.dirty = true;
        self.invalidate_content();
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
        self.begin_block_edit(resolved_idx, block.raw.clone(), window, cx);
    }

    fn begin_block_edit(&mut self, idx: usize, raw: String, window: &mut Window, cx: &mut App) {
        let ta = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 60)
                .default_value_at_end(raw, cx)
        });
        ta.update(cx, |st, cx| st.focus(window, cx));
        // GPUI keeps the focused textarea mounted even when it scrolls out of view.
        self.live_scroll
            .splice_focusable(idx..idx + 1, [Some(ta.focus_handle(cx))]);
        self.active_block = Some(idx);
        self.block_editor = Some(ta);
    }

    fn block_separator(&self) -> &'static str {
        if self.content.is_empty() || self.content.ends_with("\n\n") {
            ""
        } else if self.content.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        }
    }

    pub fn live_block_line(&self, idx: usize) -> usize {
        self.blocks.get(idx).map_or_else(
            || self.stats.lines + self.block_separator().len(),
            |block| block.start_line,
        )
    }

    fn append_block_text(&mut self, text: &str, window: &mut Window, cx: &mut App) {
        let updated = format!("{}{}{text}", self.content, self.block_separator());
        self.set_content(updated, true, window, cx);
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
        self.live_scroll.splice(idx..idx + 1, 1);
        let edited = ta.read(cx).value();
        let trimmed_end = edited.trim_end_matches('\r');
        if idx == self.blocks.len() {
            if trimmed_end.is_empty() {
                return false;
            }
            self.append_block_text(trimmed_end, window, cx);
            return true;
        }
        let Some(block) = self.blocks.get(idx) else {
            return false;
        };
        if trimmed_end == block.raw {
            return false;
        }
        let updated = replace_block(&self.content, block.byte_range.clone(), trimmed_end);
        self.set_content(updated, true, window, cx);
        true
    }

    /// An empty draft uses the footer row until committed. Markdown discards blank blocks,
    /// so parsing a whitespace placeholder would target the previous block instead.
    pub fn append_new_block(&mut self, initial: &str, window: &mut Window, cx: &mut App) {
        self.commit_active_block(window, cx);
        self.ensure_derived_synced(cx);
        if initial.is_empty() {
            self.begin_block_edit(self.blocks.len(), String::new(), window, cx);
        } else {
            self.append_block_text(initial, window, cx);
            if let Some(last) = self.blocks.len().checked_sub(1) {
                self.activate_block(last, window, cx);
            }
        }
        self.live_scroll.scroll_to_end();
    }

    /// Deletes the currently active block in Live Preview mode.
    pub fn delete_active_block(&mut self, window: &mut Window, cx: &mut App) {
        self.ensure_derived_synced(cx);
        let Some(idx) = self.active_block.take() else {
            return;
        };
        self.block_editor = None;
        if idx < self.live_scroll.item_count() {
            self.live_scroll.splice(idx..idx + 1, 1);
        }
        let Some(block) = self.blocks.get(idx) else {
            return;
        };
        let trailing_nl = if self.content.ends_with("\r\n") {
            "\r\n"
        } else if self.content.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let mut range = block.byte_range.clone();
        let bytes = self.content.as_bytes();
        while range.end < bytes.len() && matches!(bytes[range.end], b'\r' | b'\n') {
            range.end += 1;
        }
        let updated = replace_block(&self.content, range, "");
        let mut out = updated.trim_end_matches(['\r', '\n']).to_owned();
        if !out.is_empty() && !trailing_nl.is_empty() {
            out.push_str(trailing_nl);
        }
        self.set_content(out, true, window, cx);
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
        let rendered_rev = match self.view_mode {
            ViewMode::Live => self.blocks_synced_revision,
            ViewMode::Read | ViewMode::Split => self.preview_synced_revision,
            ViewMode::Source => self.derived_revision,
        };
        self.commit_active_block(window, cx);
        self.pull_from_editor(cx);
        if self.revision != rendered_rev {
            self.sync_derived_for_mode(cx);
            return;
        }
        let m = event.marker_range();
        let abs = (block_base_offset + m.start)..(block_base_offset + m.end);
        if let Some(updated) = apply_task_toggle(&self.content, abs, event.checked()) {
            self.set_content(updated, true, window, cx);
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

fn strip_uri_query_and_fragment(raw: &str) -> &str {
    let end = raw.find(['?', '#']).unwrap_or(raw.len());
    &raw[..end]
}

fn is_unc_or_network_path(raw: &str) -> bool {
    let trimmed = raw.trim_start();
    trimmed.starts_with(r"\\")
        || trimmed.starts_with("//")
        || trimmed.starts_with(r"\/")
        || trimmed.starts_with(r"/\")
}

fn strip_verbatim_drive_prefix(path: &Path) -> Option<PathBuf> {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\?\UNC\") {
        return None;
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return Some(PathBuf::from(rest));
        }
        return None;
    }
    if is_unc_or_network_path(&raw) {
        return None;
    }
    Some(path.to_path_buf())
}

fn path_is_within(candidate: &Path, base: &Path) -> bool {
    let cand_parts: Vec<_> = candidate.components().collect();
    let base_parts: Vec<_> = base.components().collect();
    if base_parts.is_empty() || cand_parts.len() < base_parts.len() {
        return false;
    }
    base_parts.iter().zip(&cand_parts).all(|(&b, &c)| {
        #[cfg(windows)]
        {
            b.as_os_str().to_string_lossy().to_lowercase()
                == c.as_os_str().to_string_lossy().to_lowercase()
        }
        #[cfg(not(windows))]
        {
            b.as_os_str() == c.as_os_str()
        }
    })
}

fn blocked_image_source() -> ImageSource {
    ImageSource::from(SharedUri::from(""))
}

fn has_file_scheme(raw: &str) -> bool {
    raw.get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file://"))
}

fn parse_file_uri(raw: &str) -> Option<PathBuf> {
    if !has_file_scheme(raw) {
        return None;
    }
    let rest = &raw[7..];
    let tail = if let Some(after_slash) = rest.strip_prefix('/') {
        after_slash
    } else {
        let slash = rest.find('/')?;
        let host = &rest[..slash];
        if !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        &rest[slash + 1..]
    };
    if tail.starts_with('/') || tail.starts_with('\\') {
        return None;
    }
    let decoded = percent_decode_utf8(tail);
    if decoded.is_empty() || decoded.contains('\0') || is_unc_or_network_path(&decoded) {
        return None;
    }
    let bytes = decoded.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let normalized = if cfg!(windows) {
            decoded.replace('/', "\\")
        } else {
            decoded
        };
        return Some(PathBuf::from(normalized));
    }
    let abs = format!("/{decoded}");
    Some(PathBuf::from(abs))
}

/// Resolves local Markdown image URLs strictly within the document's parent folder.
pub fn resolve_markdown_image(base_dir: Option<PathBuf>, uri: &SharedUri) -> ImageSource {
    let raw = uri.as_ref();
    if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("data:") {
        return ImageSource::from(uri.clone());
    }
    let stripped = strip_uri_query_and_fragment(raw);
    if stripped.is_empty() || is_unc_or_network_path(stripped) {
        return blocked_image_source();
    }
    let is_file_uri = has_file_scheme(stripped);
    if !is_file_uri && stripped.contains("://") {
        return blocked_image_source();
    }
    let Some(dir) = base_dir else {
        return blocked_image_source();
    };
    let key = (dir.clone(), stripped.to_owned());
    if let Some(cached) = image_resolve_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        return match cached {
            Some(resolved) => ImageSource::from(resolved),
            None => blocked_image_source(),
        };
    }

    let candidate = if is_file_uri {
        parse_file_uri(stripped)
    } else {
        let decoded = percent_decode_utf8(stripped);
        if decoded.is_empty() || decoded.contains('\0') || is_unc_or_network_path(&decoded) {
            None
        } else {
            let path = Path::new(&decoded);
            if path.is_absolute() {
                Some(path.to_path_buf())
            } else if path
                .components()
                .any(|c| matches!(c, std::path::Component::Prefix(_)))
            {
                None
            } else {
                Some(dir.join(path))
            }
        }
    };

    let resolved = candidate.and_then(|cand| {
        let base_canon = std::fs::canonicalize(&dir).ok()?;
        let cand_canon = std::fs::canonicalize(&cand).ok()?;
        let base_clean = strip_verbatim_drive_prefix(&base_canon)?;
        let cand_clean = strip_verbatim_drive_prefix(&cand_canon)?;
        if !path_is_within(&cand_clean, &base_clean) {
            return None;
        }
        cand_clean.is_file().then_some(cand_clean)
    });

    image_resolve_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, resolved.clone());
    match resolved {
        Some(found) => ImageSource::from(found),
        None => blocked_image_source(),
    }
}
