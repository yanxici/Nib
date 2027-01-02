//! Off-main-thread soft-wrap builder for large documents.
//!
//! Captures an O(1) `Rope` snapshot together with font advances verified once on the UI
//! thread, wraps all monospace ASCII / tab / uniform-CJK lines on a background thread with
//! live line progress, instant cancellation, incremental `SumTree` batching, and hard memory
//! budgets, and returns any rare fallback lines (emoji, RTL, combining marks, font spans,
//! inline elements) for strictly time-budgeted UI-thread resolution.
use std::{
    collections::HashMap,
    mem::size_of,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

use gpui::{App, Font, Global, Pixels, px};
use ropey::{Rope, RopeSlice};
use smallvec::SmallVec;
use sum_tree::SumTree;
use unicode_segmentation::UnicodeSegmentation as _;

use super::{
    LineItem, LinesFrom, WrapScratch, WrappingIndent,
    char_widths::LineWidths,
    fast_wrap,
    monospace::{MonospaceWidths, TABLE_CHARS, is_printable_ascii},
    monospace_wrap,
    wrap_width::WidthRange,
};
use crate::input::tab_stops::next_tab_stop;

/// Lines longer than this take the bounded chunked wrapper so `unicode_linebreak` never
/// allocates multi-megabyte break tables for pathological single-line dumps.
const MAX_UNICODE_LINEBREAK_BYTES: usize = 16 * 1024;

/// Maximum bytes of a single fallback line sent whole to platform shaping; longer lines
/// wrap incrementally through [`LongLineWrapCursor`] without copying the entire line.
/// Tuned to 2 KiB based on Windows DirectWrite measurements where pure emoji/ZWJ lines
/// of 4–8 KiB spend 8.3–9.5 ms in a single `measured_wrap` call.
pub(super) const MAX_FALLBACK_SHAPE_LINE_BYTES: usize = 2 * 1024;

/// How often the background loop publishes progress and polls cancellation.
const PROGRESS_STRIDE_LINES: usize = 256;

/// Flush wrapped `LineItem`s into the `SumTree` in fixed batches so peak temporary buffer
/// usage stays ~128 KiB instead of duplicating an entire `Vec<LineItem>` alongside the tree.
pub(super) const TREE_BATCH_SIZE: usize = 2048;

/// Chunk size and lookahead for incremental grapheme-safe slicing of oversized lines.
const LONG_LINE_CHUNK_BYTES: usize = 2048;
const LONG_LINE_LOOKAHEAD_BYTES: usize = 256;
/// Upper bound when extending a chunk window to cover a single pathological grapheme cluster
/// (e.g. hundreds of combining marks or a long ZWJ sequence straddling a chunk boundary).
const MAX_GRAPHEME_EXTEND_BYTES: usize = 64 * 1024;
const LONG_LINE_POLL_STRIDE: usize = 64;

/// Maximum inserted bytes / rows wrapped synchronously on the UI thread when editing an already
/// soft-wrapped document with `defer_wrap_recompute` enabled; larger pastes defer to the async
/// wrap pipeline in O(1) without blocking the UI thread.
pub(super) const MAX_SYNC_EDIT_WRAP_BYTES: usize = 32 * 1024;
pub(super) const MAX_SYNC_EDIT_WRAP_LINES: usize = 500;

/// Estimated heap bytes per extra wrapped continuation row (`SmallVec<[Range<usize>; 1]>` spills
/// to heap with power-of-2 growth averaging ~1.5x element count).
pub(super) const EXTRA_WRAP_ROW_BYTES: usize =
    size_of::<Range<usize>>() + size_of::<Range<usize>>() / 2;

/// Maximum estimated memory for a single document's soft-wrap tree (256 MiB, rejecting
/// pathological multi-million-line files such as 7 MiB / 3.5M lines of `"a\n"`).
pub const MAX_WRAP_TREE_BYTES: usize = 256 * 1024 * 1024;

/// Maximum estimated combined memory across all live, in-flight, and pending-drop wrap trees.
pub const MAX_WORKSPACE_WRAP_BYTES: usize = 512 * 1024 * 1024;

static WORKSPACE_WRAP_BYTES: AtomicUsize = AtomicUsize::new(0);

/// Current tracked estimated bytes held by live, in-flight, and pending-drop wrap trees.
pub fn workspace_wrap_bytes() -> usize {
    WORKSPACE_WRAP_BYTES.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrapBuildError {
    Canceled,
    MemoryBudgetExceeded {
        estimated_bytes: usize,
        budget_bytes: usize,
    },
    AllocationFailed,
    UnsupportedFont,
}

/// Conservative amortized byte cost per logical line in `SumTree<LineItem>`.
///
/// `gpui_sum_tree::Node<LineItem>` is an enum whose `Leaf` variant allocates inline arrays of
/// `2 * TREE_BASE` slots for BOTH `items: ArrayVec<LineItem, { 2 * TREE_BASE }, u8>` AND
/// `item_summaries: ArrayVec<LineSummary, { 2 * TREE_BASE }, u8>`, plus the leaf `summary`
/// (`LineSummary`), `Arc` strong/weak counts (`2 * usize`), and enum tag / ArrayVec metadata /
/// allocator rounding (~32 B). With `TREE_BASE = 6` (12 slots/leaf), assuming 75% typical B-tree
/// leaf fill (9 items/leaf) plus ~1/(fill - 1) internal nodes of the same enum size:
///   leaf_bytes     = size_of::<LineSummary>()
///                  + 2 * TREE_BASE * (size_of::<LineItem>() + size_of::<LineSummary>())
///                  + 2 * size_of::<usize>() + 32
///   amortized_node = leaf_bytes + ceil(leaf_bytes / (expected_fill - 1))
///   per_item       = ceil(amortized_node / expected_fill)
/// On 64-bit (`LineItem` = 48 B, `LineSummary` = 48 B, `TREE_BASE` = 6): 1248 B/leaf -> 156 B/line.
pub(super) fn base_line_item_bytes() -> usize {
    let max_leaf = 2 * sum_tree::TREE_BASE;
    let leaf_bytes = size_of::<super::LineSummary>()
        + max_leaf * (size_of::<LineItem>() + size_of::<super::LineSummary>())
        + 2 * size_of::<usize>()
        + 32;
    let expected_fill = (max_leaf * 3 / 4).max(1);
    let internal_denom = expected_fill.saturating_sub(1).max(1);
    let amortized_node = leaf_bytes + leaf_bytes.div_ceil(internal_denom);
    amortized_node.div_ceil(expected_fill)
}

/// Exact additive byte estimate of a `SumTree<LineItem>` computed in O(1) from its root summary.
/// Keeping all builders and incremental edits reconciled against this formula guarantees zero
/// ledger drift across inserts, deletes, rewraps, and drops.
pub(super) fn tree_summary_estimated_bytes(summary: &super::LineSummary) -> usize {
    let base = summary.buffer_rows.saturating_mul(base_line_item_bytes());
    let extra = summary
        .wrap_rows
        .saturating_sub(summary.buffer_rows)
        .saturating_mul(EXTRA_WRAP_ROW_BYTES);
    base.saturating_add(extra)
}

fn slice_floor_char_boundary(slice: RopeSlice<'_>, mut byte: usize) -> usize {
    byte = byte.min(slice.len());
    while byte > 0 && !slice.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn slice_ceil_char_boundary(slice: RopeSlice<'_>, mut byte: usize) -> usize {
    let len = slice.len();
    byte = byte.min(len);
    while byte < len && !slice.is_char_boundary(byte) {
        byte += 1;
    }
    byte
}

/// Conservative base wrap-tree memory estimate for `total_lines` logical lines.
pub fn estimate_base_wrap_bytes(total_lines: usize) -> Option<usize> {
    total_lines.checked_mul(base_line_item_bytes())
}

pub(super) fn reserve_wrap_bytes(add: usize, per_doc_used: usize) -> Result<(), WrapBuildError> {
    if add == 0 {
        return Ok(());
    }
    let next_doc = per_doc_used.checked_add(add).ok_or(WrapBuildError::MemoryBudgetExceeded {
        estimated_bytes: usize::MAX,
        budget_bytes: MAX_WRAP_TREE_BYTES,
    })?;
    if next_doc > MAX_WRAP_TREE_BYTES {
        return Err(WrapBuildError::MemoryBudgetExceeded {
            estimated_bytes: next_doc,
            budget_bytes: MAX_WRAP_TREE_BYTES,
        });
    }
    let mut cur = WORKSPACE_WRAP_BYTES.load(Ordering::Relaxed);
    loop {
        let next = cur
            .checked_add(add)
            .ok_or(WrapBuildError::MemoryBudgetExceeded {
                estimated_bytes: usize::MAX,
                budget_bytes: MAX_WORKSPACE_WRAP_BYTES,
            })?;
        if next > MAX_WORKSPACE_WRAP_BYTES {
            return Err(WrapBuildError::MemoryBudgetExceeded {
                estimated_bytes: next,
                budget_bytes: MAX_WORKSPACE_WRAP_BYTES,
            });
        }
        match WORKSPACE_WRAP_BYTES.compare_exchange_weak(
            cur,
            next,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_) => return Ok(()),
            Err(observed) => cur = observed,
        }
    }
}

pub(super) fn release_wrap_bytes(bytes: usize) {
    if bytes == 0 {
        return;
    }
    let mut cur = WORKSPACE_WRAP_BYTES.load(Ordering::Relaxed);
    loop {
        let next = cur.saturating_sub(bytes);
        match WORKSPACE_WRAP_BYTES.compare_exchange_weak(
            cur,
            next,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_) => return,
            Err(observed) => cur = observed,
        }
    }
}

pub(crate) struct WrapBytesGuard {
    bytes: usize,
}

impl WrapBytesGuard {
    pub(crate) fn new() -> Self {
        Self { bytes: 0 }
    }

    pub(crate) fn reserve(&mut self, add: usize) -> Result<(), WrapBuildError> {
        reserve_wrap_bytes(add, self.bytes)?;
        self.bytes = self.bytes.saturating_add(add);
        Ok(())
    }

    pub(super) fn release_some(&mut self, amount: usize) {
        let take = amount.min(self.bytes);
        if take > 0 {
            self.bytes -= take;
            release_wrap_bytes(take);
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn into_bytes(mut self) -> usize {
        let b = self.bytes;
        self.bytes = 0;
        b
    }
}

impl Drop for WrapBytesGuard {
    fn drop(&mut self) {
        if self.bytes > 0 {
            release_wrap_bytes(self.bytes);
            self.bytes = 0;
        }
    }
}

/// Displaced `SumTree<LineItem>` returned from O(1) commit/disable/tab-close so callers drop
/// large allocations on a background worker while keeping [`workspace_wrap_bytes`] exact until
/// deallocation completes.
pub struct DroppedWrapTree {
    tree: SumTree<LineItem>,
    bytes: usize,
}

impl DroppedWrapTree {
    pub(super) fn new(tree: SumTree<LineItem>, bytes: usize) -> Self {
        Self { tree, bytes }
    }

    pub fn estimated_bytes(&self) -> usize {
        self.bytes
    }
}

impl Drop for DroppedWrapTree {
    fn drop(&mut self) {
        let empty = SumTree::new(&());
        let tree = std::mem::replace(&mut self.tree, empty);
        drop(tree);
        if self.bytes > 0 {
            release_wrap_bytes(self.bytes);
            self.bytes = 0;
        }
    }
}

/// Uniform-advance probe results for CJK ideographs and fullwidth punctuation.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CjkAdvances {
    pub(super) ideograph: Option<f64>,
    pub(super) punctuation: Option<f64>,
}

#[derive(Default)]
struct CjkAdvanceCache(HashMap<(Font, u32, u32), CjkAdvances>);

impl Global for CjkAdvanceCache {}

fn probe_uniform_advance(
    sample: &str,
    glyph_starts: &mut impl FnMut(&str) -> Vec<Pixels>,
) -> Option<f64> {
    let count = sample.chars().count();
    let starts = glyph_starts(sample);
    if starts.len() != count + 1 {
        return None;
    }
    let at = |ix: usize| f64::from(f32::from(starts[ix]));
    let first = at(1) - at(0);
    if first <= 0.0 || !first.is_finite() {
        return None;
    }
    let mut sum = first;
    for ix in 1..count {
        let step = at(ix + 1) - at(ix);
        if (step - first).abs() > 0.02 {
            return None;
        }
        sum += step;
    }
    Some(sum / count as f64)
}

pub(super) fn cached_cjk_advances(
    font: &Font,
    font_size: Pixels,
    scale_bits: u32,
    mut glyph_starts: impl FnMut(&str) -> Vec<Pixels>,
    cx: &mut App,
) -> CjkAdvances {
    let key = (font.clone(), f32::from(font_size).to_bits(), scale_bits);
    let cache = cx.default_global::<CjkAdvanceCache>();
    if let Some(&adv) = cache.0.get(&key) {
        return adv;
    }
    let ideograph = probe_uniform_advance("中文汉字测试日志一二三四五六七八", &mut glyph_starts);
    let punctuation = probe_uniform_advance("，。（）【】；：！？、《》「」", &mut glyph_starts);
    let adv = CjkAdvances {
        ideograph,
        punctuation,
    };
    cx.default_global::<CjkAdvanceCache>().0.insert(key, adv);
    adv
}

fn is_cjk_ideograph(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}')
}

fn is_cjk_fullwidth_punct(c: char) -> bool {
    matches!(
        c,
        '\u{3000}'..='\u{301F}' | '\u{FF01}'..='\u{FF60}' | '\u{FFE0}'..='\u{FFE6}'
    )
}

#[derive(Clone, Copy)]
struct WrapToken {
    end: usize,
    is_tab: bool,
    base_w: f64,
    is_break: bool,
}

fn is_soft_break_cluster(cluster: &str) -> bool {
    let mut chars = cluster.chars();
    let Some(ch) = chars.next() else {
        return false;
    };
    if chars.next().is_some() {
        return false;
    }
    (ch.is_ascii() && is_ascii_soft_break(ch as u8))
        || matches!(ch, '，' | '。' | '、' | '；' | '：')
}

fn recompute_wrap_tokens(tokens: &[WrapToken], tab_stop: f64) -> (f64, Option<usize>) {
    let mut row_w = 0.0f64;
    let mut last_break_idx = None;
    for (ix, tok) in tokens.iter().enumerate() {
        if tok.is_tab {
            row_w = next_tab_stop(row_w, tab_stop);
        } else {
            row_w += tok.base_w;
        }
        if tok.is_break {
            last_break_idx = Some(ix);
        }
    }
    (row_w, last_break_idx)
}

/// Resumable, grapheme-safe wrapper for a single oversized line (> 8 KiB) that never flattens
/// the full `RopeSlice` into a `String`, enforces strict break overflow checking, and pauses
/// cleanly at `deadline` so UI slices stay bounded even on 32 MiB single lines.
pub(crate) struct LongLineWrapCursor {
    pub(super) row: usize,
    line_len: usize,
    pos: usize,
    row_start: usize,
    row_w: f64,
    indent: usize,
    indent_w: f64,
    indent_done: bool,
    last_break_idx: Option<usize>,
    row_tokens: Vec<WrapToken>,
    wrapped_lines: SmallVec<[Range<usize>; 1]>,
    measured_graphemes: HashMap<String, f64>,
    extra_bytes: usize,
    budget_bytes: usize,
}

impl LongLineWrapCursor {
    pub(super) fn new(row: usize, line_len: usize, budget_bytes: usize) -> Self {
        Self {
            row,
            line_len,
            pos: 0,
            row_start: 0,
            row_w: 0.0,
            indent: 0,
            indent_w: 0.0,
            indent_done: false,
            last_break_idx: None,
            row_tokens: Vec::new(),
            wrapped_lines: SmallVec::new(),
            measured_graphemes: HashMap::new(),
            extra_bytes: 0,
            budget_bytes,
        }
    }

    fn resolve_grapheme_width(
        &mut self,
        cluster: &str,
        monospace_ascii: Option<f64>,
        cjk: CjkAdvances,
        measure_grapheme: &mut impl FnMut(&str) -> f64,
    ) -> f64 {
        let mut chars = cluster.chars();
        if let Some(ch) = chars.next()
            && chars.next().is_none()
        {
            if let Some(adv) = monospace_ascii {
                if matches!(ch, ' '..='~') {
                    return adv;
                }
                if is_cjk_ideograph(ch)
                    && let Some(a) = cjk.ideograph
                {
                    return a;
                }
                if is_cjk_fullwidth_punct(ch)
                    && let Some(a) = cjk.punctuation
                {
                    return a;
                }
            }
        }
        if let Some(&w) = self.measured_graphemes.get(cluster) {
            return w;
        }
        let w = measure_grapheme(cluster).max(0.0);
        if self.measured_graphemes.len() < 4096 {
            self.measured_graphemes.insert(cluster.to_owned(), w);
        }
        w
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn step(
        &mut self,
        line_slice: RopeSlice<'_>,
        wrap_width: Pixels,
        wrapping_indent: WrappingIndent,
        tab_stop: f64,
        monospace_ascii: Option<f64>,
        cjk: CjkAdvances,
        measure_grapheme: &mut impl FnMut(&str) -> f64,
        deadline: Option<Instant>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Option<LineItem>, WrapBuildError> {
        let wrap_w = f64::from(f32::from(wrap_width)).max(1.0);
        let min_w = monospace_ascii.unwrap_or(4.0).max(1.0);
        if !self.indent_done {
            self.indent_done = true;
            if wrapping_indent == WrappingIndent::Same {
                let max_indent =
                    slice_floor_char_boundary(line_slice, gpui::LineWrapper::MAX_INDENT as usize);
                let prefix = line_slice.slice(0..max_indent).to_string();
                self.indent = prefix.bytes().take_while(|&b| b == b' ').count();
                if self.indent > 0 {
                    self.indent_w = match monospace_ascii {
                        Some(adv) => self.indent as f64 * adv,
                        None => measure_grapheme(&prefix[..self.indent]),
                    };
                }
            }
        }

        let mut processed_graphemes = 0usize;
        while self.pos < self.line_len {
            if let Some(c) = cancel
                && c.load(Ordering::Relaxed)
            {
                return Err(WrapBuildError::Canceled);
            }
            if processed_graphemes > 0
                && let Some(dl) = deadline
                && Instant::now() >= dl
            {
                return Ok(None);
            }

            // Grow the chunk window if needed so a single overlong grapheme cluster (e.g. >256 B
            // of combining marks or a long ZWJ chain straddling the chunk boundary) is never split.
            // Whenever `more_after` is true, we never consume the final grapheme touching
            // `chunk_str.len()`, because following codepoints could extend it under UAX #29.
            let mut window_len = LONG_LINE_CHUNK_BYTES + LONG_LINE_LOOKAHEAD_BYTES;
            let (chunk_str, more_after) = loop {
                let raw_end = self.pos.saturating_add(window_len).min(self.line_len);
                let chunk_end = slice_ceil_char_boundary(line_slice, raw_end);
                let candidate = line_slice.slice(self.pos..chunk_end).to_string();
                let has_more = chunk_end < self.line_len;
                if !has_more {
                    break (candidate, false);
                }
                let has_interior_break = candidate
                    .grapheme_indices(true)
                    .any(|(g_ix, g)| g_ix + g.len() < candidate.len());
                if has_interior_break || window_len >= MAX_GRAPHEME_EXTEND_BYTES {
                    // If a single pathological cluster exceeded MAX_GRAPHEME_EXTEND_BYTES,
                    // consume it cleanly at the char boundary rather than stalling or panicking.
                    break (candidate, has_interior_break);
                }
                window_len = (window_len * 2).min(MAX_GRAPHEME_EXTEND_BYTES);
            };
            let chunk_byte_len = chunk_str.len();
            let mut consumed = 0usize;

            for (g_ix, grapheme) in chunk_str.grapheme_indices(true) {
                let local_end = g_ix + grapheme.len();
                if more_after && local_end >= chunk_byte_len {
                    // Defer any cluster touching the synthetic chunk cut to the next window.
                    break;
                }
                if more_after && g_ix >= LONG_LINE_CHUNK_BYTES && consumed > 0 {
                    break;
                }
                if processed_graphemes > 0 && processed_graphemes % LONG_LINE_POLL_STRIDE == 0 {
                    if let Some(c) = cancel
                        && c.load(Ordering::Relaxed)
                    {
                        return Err(WrapBuildError::Canceled);
                    }
                    if let Some(dl) = deadline
                        && Instant::now() >= dl
                    {
                        self.pos += consumed;
                        return Ok(None);
                    }
                }
                let g_end = self.pos + local_end;
                let is_tab = grapheme == "\t" && tab_stop > 0.0;
                let is_break = is_soft_break_cluster(grapheme);
                let raw_w = if is_tab {
                    0.0
                } else {
                    self.resolve_grapheme_width(grapheme, monospace_ascii, cjk, measure_grapheme)
                };
                let mut avail = if self.row_start == 0 {
                    wrap_w
                } else {
                    (wrap_w - self.indent_w).max(min_w)
                };
                let mut step_w = if is_tab {
                    next_tab_stop(self.row_w, tab_stop) - self.row_w
                } else {
                    raw_w
                };

                while !self.row_tokens.is_empty() && self.row_w + step_w > avail {
                    let cut_tok_end = self
                        .last_break_idx
                        .filter(|&b_ix| {
                            let byte = self.row_tokens[b_ix].end;
                            byte > self.row_start && (self.row_start != 0 || byte > self.indent)
                        })
                        .map_or(self.row_tokens.len(), |b_ix| b_ix + 1);
                    let cut_byte = self.row_tokens[cut_tok_end - 1].end;
                    self.push_wrapped_range(self.row_start..cut_byte)?;
                    self.row_start = cut_byte;
                    self.row_tokens.drain(..cut_tok_end);
                    let (next_w, next_break) = recompute_wrap_tokens(&self.row_tokens, tab_stop);
                    self.row_w = next_w;
                    self.last_break_idx = next_break;
                    avail = (wrap_w - self.indent_w).max(min_w);
                    step_w = if is_tab {
                        next_tab_stop(self.row_w, tab_stop) - self.row_w
                    } else {
                        raw_w
                    };
                }

                self.row_tokens.push(WrapToken {
                    end: g_end,
                    is_tab,
                    base_w: raw_w,
                    is_break,
                });
                self.row_w += step_w;
                if is_break {
                    self.last_break_idx = Some(self.row_tokens.len() - 1);
                }
                consumed = local_end;
                processed_graphemes += 1;
            }

            if consumed == 0 {
                // Failsafe forward progress on a valid UTF-8 boundary.
                self.pos = slice_ceil_char_boundary(line_slice, self.pos.saturating_add(1));
                break;
            }
            self.pos += consumed;
        }

        if self.row_start < self.line_len || self.wrapped_lines.is_empty() {
            self.push_wrapped_range(self.row_start..self.line_len)?;
        }
        let wrapped_lines = std::mem::take(&mut self.wrapped_lines);
        let indent = if wrapped_lines.len() > 1 {
            self.indent as u32
        } else {
            0
        };
        Ok(Some(LineItem {
            len: self.line_len,
            indent,
            wrapped_lines,
            valid_widths: WidthRange::empty(),
        }))
    }

    fn push_wrapped_range(&mut self, range: Range<usize>) -> Result<(), WrapBuildError> {
        let next_extra = if self.wrapped_lines.is_empty() {
            0
        } else {
            self.extra_bytes.saturating_add(EXTRA_WRAP_ROW_BYTES)
        };
        if next_extra > self.budget_bytes {
            return Err(WrapBuildError::MemoryBudgetExceeded {
                estimated_bytes: next_extra,
                budget_bytes: self.budget_bytes,
            });
        }
        self.wrapped_lines
            .try_reserve(1)
            .map_err(|_| WrapBuildError::AllocationFailed)?;
        self.wrapped_lines.push(range);
        self.extra_bytes = next_extra;
        Ok(())
    }
}

/// Self-contained, `Send` snapshot of everything needed to soft-wrap a document off the UI thread.
pub struct AsyncWrapSnapshot {
    pub(super) text: Rope,
    pub(super) document_revision: u64,
    pub(super) layout_version: u64,
    pub(super) scale_bits: u32,
    pub(super) wrap_width: Pixels,
    pub(super) wrapping_indent: WrappingIndent,
    pub(super) tab_stop: f64,
    pub(super) monospace: Option<Arc<MonospaceWidths>>,
    pub(super) ascii_advance: f64,
    pub(super) cjk: CjkAdvances,
    pub(super) known_chars: HashMap<char, f64>,
    pub(super) guarded_ranges: Vec<Range<usize>>,
    pub(super) total_lines: usize,
}

/// Precomputed soft-wrap tree produced off the UI thread and ready for bounded fallback
/// resolution, off-thread tree merge, and O(1) atomic UI installation.
pub struct PrecomputedWrap {
    pub(super) document_revision: u64,
    pub(super) layout_version: u64,
    pub(super) scale_bits: u32,
    pub(super) wrap_width: Pixels,
    pub(super) wrapping_indent: WrappingIndent,
    pub(super) tree: SumTree<LineItem>,
    pub(super) fallback_rows: Vec<usize>,
    pub(super) fallback_cursor: usize,
    pub(super) resolved_fallbacks: Vec<(usize, LineItem)>,
    pub(super) active_long_line: Option<LongLineWrapCursor>,
    pub(super) tracked_bytes: usize,
}

fn remaining_wrap_budget(doc_used: usize, ws_used: usize) -> usize {
    MAX_WRAP_TREE_BYTES
        .saturating_sub(doc_used)
        .min(MAX_WORKSPACE_WRAP_BYTES.saturating_sub(ws_used))
}

impl Drop for PrecomputedWrap {
    fn drop(&mut self) {
        let tree = std::mem::replace(&mut self.tree, SumTree::new(&()));
        drop(tree);
        let fallbacks = std::mem::take(&mut self.resolved_fallbacks);
        drop(fallbacks);
        if self.tracked_bytes > 0 {
            release_wrap_bytes(self.tracked_bytes);
            self.tracked_bytes = 0;
        }
    }
}

impl PrecomputedWrap {
    /// Document revision this wrap was computed against.
    pub fn document_revision(&self) -> u64 {
        self.document_revision
    }

    /// Layout version (font, size, tab size, indent, DPI, spans, inlays) captured at start.
    pub fn layout_version(&self) -> u64 {
        self.layout_version
    }

    /// Display scale factor bits captured at start.
    pub fn scale_bits(&self) -> u32 {
        self.scale_bits
    }

    /// Wrap width in logical pixels this tree targets.
    pub fn wrap_width(&self) -> Pixels {
        self.wrap_width
    }

    /// Estimated bytes reserved by this tree.
    pub fn estimated_bytes(&self) -> usize {
        self.tracked_bytes
    }

    /// Total rare lines requiring UI-thread platform shaping (emoji, RTL, spans, inlays).
    pub fn fallback_row_count(&self) -> usize {
        self.fallback_rows.len()
    }

    /// Fallback rows already shaped on the UI thread.
    pub fn fallback_done_count(&self) -> usize {
        self.fallback_cursor
    }

    /// Remaining fallback rows still awaiting time-budgeted UI shaping.
    pub fn fallback_remaining(&self) -> usize {
        self.fallback_rows.len().saturating_sub(self.fallback_cursor)
    }

    /// True when resolved fallback items must be merged back into `tree` on a background thread
    /// before O(1) UI installation.
    pub fn needs_background_merge(&self) -> bool {
        self.fallback_remaining() == 0
            && self.active_long_line.is_none()
            && !self.resolved_fallbacks.is_empty()
    }

    /// True when the tree is completely finalized and ready for O(1) UI installation.
    pub fn is_ready(&self) -> bool {
        self.fallback_remaining() == 0
            && self.active_long_line.is_none()
            && self.resolved_fallbacks.is_empty()
    }

    /// Merge all UI-resolved fallback `LineItem`s into `self.tree` on a background thread in a
    /// single sorted forward `SumTree` pass, polling `cancel` periodically so large merges abort
    /// promptly without touching the UI thread.
    pub fn merge_resolved_fallbacks(mut self, cancel: &AtomicBool) -> Option<Self> {
        if self.resolved_fallbacks.is_empty() {
            return Some(self);
        }
        let resolved = std::mem::take(&mut self.resolved_fallbacks);
        let mut cursor = self.tree.cursor::<super::BufferRows>(&());
        let mut new_tree = SumTree::new(&());
        let mut step = 0usize;
        for (row, item) in resolved {
            if step % PROGRESS_STRIDE_LINES == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            new_tree.append(
                cursor.slice(&super::BufferRows(row), sum_tree::Bias::Right),
                &(),
            );
            cursor.seek_forward(&super::BufferRows(row + 1), sum_tree::Bias::Right);
            new_tree.push(item, &());
            step += 1;
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        new_tree.append(cursor.suffix(), &());
        drop(cursor);
        self.tree = new_tree;
        self.fallback_rows.clear();
        self.fallback_rows.shrink_to_fit();
        self.fallback_cursor = 0;
        Some(self)
    }

    pub(super) fn take_tree_and_bytes(mut self) -> (SumTree<LineItem>, usize) {
        let tree = std::mem::replace(&mut self.tree, SumTree::new(&()));
        let bytes = std::mem::take(&mut self.tracked_bytes);
        (tree, bytes)
    }
}

/// Bounded grapheme-safe wrapper for a single oversized fallback line (> 8 KiB) that checks
/// carry-over overflows strictly and never splits ZWJ/flag/combining grapheme clusters.
#[cfg(test)]
pub(super) fn wrap_oversized_fallback_line(
    line_str: &str,
    wrap_width: Pixels,
    wrapping_indent: WrappingIndent,
    sample_px_per_char: f64,
) -> LineItem {
    let rope = Rope::from(line_str);
    let mut cursor = LongLineWrapCursor::new(0, line_str.len(), MAX_WRAP_TREE_BYTES);
    let char_w = sample_px_per_char.max(1.0);
    cursor
        .step(
            rope.slice(..),
            wrap_width,
            wrapping_indent,
            char_w * 4.0,
            Some(char_w),
            CjkAdvances {
                ideograph: Some(char_w * 2.0),
                punctuation: Some(char_w * 2.0),
            },
            &mut |g| {
                let mut chars = g.chars();
                if let Some(ch) = chars.next()
                    && chars.next().is_none()
                    && ch.is_ascii()
                {
                    char_w
                } else {
                    char_w * 2.0
                }
            },
            None,
            None,
        )
        .ok()
        .flatten()
        .unwrap_or_else(|| identity_line_item(line_str.len()))
}

impl AsyncWrapSnapshot {
    /// Total logical lines in the snapshot.
    pub fn total_lines(&self) -> usize {
        self.total_lines
    }

    /// Target wrap width in logical pixels.
    pub fn wrap_width(&self) -> Pixels {
        self.wrap_width
    }

    /// Document revision captured by this snapshot.
    pub fn document_revision(&self) -> u64 {
        self.document_revision
    }

    /// Layout version captured by this snapshot.
    pub fn layout_version(&self) -> u64 {
        self.layout_version
    }

    /// True when the active font passed monospace verification and can wrap off the UI thread.
    /// Merge host-prewarmed character advances (measured once per font/size via
    /// the platform text system) into the snapshot's known-character table. This
    /// lets `build_checked` wrap lines containing common smart quotes, dashes and
    /// symbols on background threads instead of queueing UI-thread fallback rows.
    pub fn extend_known_chars(&mut self, advances: &HashMap<char, f64>) {
        self.known_chars.extend(
            advances
                .iter()
                .filter(|&(&k, &v)| {
                    v.is_finite()
                        && v >= 0.0
                        && !matches!(k, '\t' | '\n' | '\r')
                        && !k.is_control()
                })
                .map(|(&k, &v)| (k, v)),
        );
    }

    pub fn is_fast_monospace(&self) -> bool {
        self.monospace.is_some()
    }

    /// Build the wrap tree with hard memory budget checks and fallible allocation.
    pub fn build_checked(
        self,
        progress: &AtomicUsize,
        cancel: &AtomicBool,
    ) -> Result<PrecomputedWrap, WrapBuildError> {
        let monospace = self.monospace.ok_or(WrapBuildError::UnsupportedFont)?;
        let wrap_width = self.wrap_width.max(px(1.));
        let wrap_w_f64 = f64::from(f32::from(wrap_width));
        let ascii_adv = self.ascii_advance.max(1.0);
        let max_ascii_fit = max_fitting_ascii_len(&monospace, wrap_width);

        // Reject pathological line counts (e.g. 32 MiB of `"a\n"` = 16.8M lines) BEFORE allocating.
        let base_est = estimate_base_wrap_bytes(self.total_lines).ok_or(
            WrapBuildError::MemoryBudgetExceeded {
                estimated_bytes: usize::MAX,
                budget_bytes: MAX_WRAP_TREE_BYTES,
            },
        )?;
        let mut reservation = WrapBytesGuard::new();
        reservation.reserve(base_est)?;

        let mut tree = SumTree::new(&());
        let mut batch = Vec::new();
        batch
            .try_reserve(self.total_lines.min(TREE_BATCH_SIZE))
            .map_err(|_| WrapBuildError::AllocationFailed)?;
        let mut fallback_rows = Vec::new();
        let mut scratch = WrapScratch::default();
        let mut prefix = Vec::new();
        let mut tabs = Vec::new();
        let mut guard_idx = 0usize;
        let mut counted_rows = 0usize;

        for (row, (line_start, line_str)) in LinesFrom::new(&self.text, 0).enumerate() {
            if row % PROGRESS_STRIDE_LINES == 0 {
                if cancel.load(Ordering::Relaxed) {
                    return Err(WrapBuildError::Canceled);
                }
                progress.store(row, Ordering::Relaxed);
            }
            counted_rows = row + 1;

            let line_end = line_start + line_str.len();
            while guard_idx < self.guarded_ranges.len()
                && self.guarded_ranges[guard_idx].end < line_start
            {
                guard_idx += 1;
            }
            let has_guard = self
                .guarded_ranges
                .get(guard_idx)
                .is_some_and(|r| r.start <= line_end && r.end >= line_start);
            let item = if has_guard {
                fallback_rows
                    .try_reserve(1)
                    .map_err(|_| WrapBuildError::AllocationFailed)?;
                fallback_rows.push(row);
                identity_line_item(line_str.len())
            } else if line_str.is_empty() {
                LineItem {
                    len: 0,
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..0],
                    valid_widths: WidthRange::all(),
                }
            } else if is_printable_ascii(&line_str) {
                if line_str.len() <= max_ascii_fit {
                    let line_w = monospace
                        .width(line_str.len())
                        .unwrap_or_else(|| px((line_str.len() as f64 * ascii_adv) as f32));
                    let mut valid_widths = WidthRange::all();
                    valid_widths.fits(line_w, wrap_width, px(0.));
                    LineItem {
                        len: line_str.len(),
                        indent: 0,
                        wrapped_lines: smallvec::smallvec![0..line_str.len()],
                        valid_widths,
                    }
                } else if line_str.len() <= MAX_UNICODE_LINEBREAK_BYTES {
                    wrap_ascii_line_item(
                        &line_str,
                        wrap_width,
                        self.wrapping_indent,
                        &mut scratch,
                        &monospace,
                        ascii_adv,
                    )
                } else {
                    let remaining_budget =
                        remaining_wrap_budget(reservation.bytes(), workspace_wrap_bytes());
                    wrap_long_ascii_chunked(
                        &line_str,
                        wrap_w_f64,
                        self.wrapping_indent,
                        ascii_adv,
                        remaining_budget,
                        cancel,
                    )?
                }
            } else {
                let remaining_budget =
                    remaining_wrap_budget(reservation.bytes(), workspace_wrap_bytes());
                match try_wrap_fast_non_ascii(
                    &line_str,
                    wrap_width,
                    wrap_w_f64,
                    self.wrapping_indent,
                    ascii_adv,
                    self.tab_stop,
                    self.cjk,
                    &self.known_chars,
                    remaining_budget,
                    &mut scratch,
                    &mut prefix,
                    &mut tabs,
                    cancel,
                )? {
                    Some(item) => item,
                    None => {
                        fallback_rows
                            .try_reserve(1)
                            .map_err(|_| WrapBuildError::AllocationFailed)?;
                        fallback_rows.push(row);
                        identity_line_item(line_str.len())
                    }
                }
            };

            let extra = item
                .wrapped_lines
                .len()
                .saturating_sub(1)
                .saturating_mul(EXTRA_WRAP_ROW_BYTES);
            reservation.reserve(extra)?;
            if row >= self.total_lines {
                reservation.reserve(base_line_item_bytes())?;
            }
            batch.push(item);
            if batch.len() >= TREE_BATCH_SIZE {
                tree.extend(batch.drain(..), &());
            }
        }

        if !batch.is_empty() {
            tree.extend(batch.drain(..), &());
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(WrapBuildError::Canceled);
        }
        // Reconcile reservation with exact root summary formula so incremental edits & drops stay exact.
        let exact = tree_summary_estimated_bytes(tree.summary());
        if exact < reservation.bytes() {
            reservation.release_some(reservation.bytes() - exact);
        } else if exact > reservation.bytes() {
            reservation.reserve(exact - reservation.bytes())?;
        }
        let _ = counted_rows;
        progress.store(self.total_lines, Ordering::Relaxed);
        Ok(PrecomputedWrap {
            document_revision: self.document_revision,
            layout_version: self.layout_version,
            scale_bits: self.scale_bits,
            wrap_width,
            wrapping_indent: self.wrapping_indent,
            tree,
            fallback_rows,
            fallback_cursor: 0,
            resolved_fallbacks: Vec::new(),
            active_long_line: None,
            tracked_bytes: reservation.into_bytes(),
        })
    }

    /// Wrap the full snapshot on a background thread, returning `None` on cancel or error.
    pub fn build(
        self,
        progress: &AtomicUsize,
        cancel: &AtomicBool,
    ) -> Option<PrecomputedWrap> {
        self.build_checked(progress, cancel).ok()
    }
}

fn identity_line_item(len: usize) -> LineItem {
    LineItem {
        len,
        indent: 0,
        wrapped_lines: smallvec::smallvec![0..len],
        valid_widths: WidthRange::empty(),
    }
}

fn max_fitting_ascii_len(monospace: &MonospaceWidths, wrap_width: Pixels) -> usize {
    let mut lo = 0usize;
    let mut hi = TABLE_CHARS;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if monospace.width(mid).is_some_and(|w| w <= wrap_width) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

fn wrap_ascii_line_item(
    line_str: &str,
    wrap_width: Pixels,
    wrapping_indent: WrappingIndent,
    scratch: &mut WrapScratch,
    monospace: &MonospaceWidths,
    ascii_adv: f64,
) -> LineItem {
    let mut wrap_slice = |slice: &str, width: Pixels| {
        monospace_wrap(slice, width, wrapping_indent, scratch, monospace, |s| {
            px((s.len() as f64 * ascii_adv) as f32)
        })
    };
    assemble_line_item(line_str, wrap_width, wrapping_indent, &mut wrap_slice)
}

#[allow(clippy::too_many_arguments)]
fn try_wrap_fast_non_ascii(
    line_str: &str,
    wrap_width: Pixels,
    wrap_w_f64: f64,
    wrapping_indent: WrappingIndent,
    ascii_adv: f64,
    tab_stop: f64,
    cjk: CjkAdvances,
    known_chars: &HashMap<char, f64>,
    remaining_budget: usize,
    scratch: &mut WrapScratch,
    prefix: &mut Vec<f64>,
    tabs: &mut Vec<usize>,
    cancel: &AtomicBool,
) -> Result<Option<LineItem>, WrapBuildError> {
    if tab_stop <= 0.0 && line_str.contains('\t') {
        return Ok(None);
    }

    // Ultra-long non-ASCII lines use bounded chunked wrapping without building a huge prefix Vec.
    if line_str.len() > MAX_UNICODE_LINEBREAK_BYTES {
        return wrap_long_non_ascii_chunked(
            line_str,
            wrap_w_f64,
            wrapping_indent,
            ascii_adv,
            tab_stop,
            cjk,
            known_chars,
            remaining_budget,
            cancel,
        );
    }

    prefix.clear();
    tabs.clear();
    prefix
        .try_reserve(line_str.len().saturating_add(1).saturating_sub(prefix.len()))
        .map_err(|_| WrapBuildError::AllocationFailed)?;
    prefix.push(0.0);
    let mut sum = 0.0;
    for (offset, c) in line_str.char_indices() {
        if c == '\t' {
            tabs.push(offset);
        } else if matches!(c, ' '..='~') {
            sum += ascii_adv;
        } else if is_cjk_ideograph(c) {
            let Some(adv) = cjk.ideograph else {
                return Ok(None);
            };
            sum += adv;
        } else if is_cjk_fullwidth_punct(c) {
            let Some(adv) = cjk.punctuation else {
                return Ok(None);
            };
            sum += adv;
        } else if let Some(&adv) = known_chars.get(&c) {
            sum += adv;
        } else {
            return Ok(None);
        }
        for _ in 0..c.len_utf8() {
            prefix.push(sum);
        }
    }

    let widths = LineWidths::from_parts(prefix, tabs, tab_stop);
    let total_w = widths.width(0..line_str.len());
    if total_w <= wrap_width {
        let mut valid_widths = WidthRange::all();
        valid_widths.fits(total_w, wrap_width, px(0.));
        return Ok(Some(LineItem {
            len: line_str.len(),
            indent: 0,
            wrapped_lines: smallvec::smallvec![0..line_str.len()],
            valid_widths,
        }));
    }

    let mut wrapped_lines = SmallVec::<[Range<usize>; 1]>::new();
    let mut prev_boundary_ix = 0;
    let mut indent_chars = 0u32;
    let mut valid_widths = WidthRange::all();
    match wrapping_indent {
        WrappingIndent::Same => {
            let measured = fast_wrap(line_str, wrap_width, WrappingIndent::Same, scratch, &widths);
            valid_widths.intersect(measured.valid_widths);
            for b in measured.boundaries {
                wrapped_lines.push(prev_boundary_ix..b.ix);
                prev_boundary_ix = b.ix;
                indent_chars = b.next_indent;
            }
        }
        WrappingIndent::None => {
            let first = fast_wrap(line_str, wrap_width, WrappingIndent::None, scratch, &widths);
            valid_widths.intersect(first.valid_widths);
            for b in first.boundaries {
                wrapped_lines.push(prev_boundary_ix..b.ix);
                prev_boundary_ix = b.ix;
            }
        }
    }
    if prev_boundary_ix < line_str.len() || prev_boundary_ix == 0 {
        wrapped_lines.push(prev_boundary_ix..line_str.len());
    }
    Ok(Some(LineItem {
        len: line_str.len(),
        indent: indent_chars,
        wrapped_lines,
        valid_widths,
    }))
}

fn assemble_line_item(
    line_str: &str,
    wrap_width: Pixels,
    wrapping_indent: WrappingIndent,
    wrap_slice: &mut impl FnMut(&str, Pixels) -> super::wrap_width::MeasuredWrap,
) -> LineItem {
    let mut wrapped_lines = SmallVec::<[Range<usize>; 1]>::new();
    let mut prev_boundary_ix = 0;
    let mut indent_chars = 0;
    let mut valid_widths = WidthRange::all();
    match wrapping_indent {
        WrappingIndent::Same => {
            let measured = wrap_slice(line_str, wrap_width);
            valid_widths.intersect(measured.valid_widths);
            for boundary in measured.boundaries {
                wrapped_lines.push(prev_boundary_ix..boundary.ix);
                prev_boundary_ix = boundary.ix;
                indent_chars = boundary.next_indent;
            }
        }
        WrappingIndent::None => {
            let boundaries = wrap_slice(line_str, wrap_width);
            valid_widths.intersect(boundaries.valid_widths);
            if let Some(first_ix) = boundaries.boundaries.first().map(|b| b.ix) {
                wrapped_lines.push(prev_boundary_ix..first_ix);
                prev_boundary_ix = first_ix;

                let continuation = wrap_slice(&line_str[first_ix..], wrap_width);
                valid_widths.intersect(continuation.valid_widths);
                for boundary in continuation.boundaries {
                    let ix = first_ix + boundary.ix;
                    wrapped_lines.push(prev_boundary_ix..ix);
                    prev_boundary_ix = ix;
                }
            }
        }
    }
    if prev_boundary_ix < line_str.len() || prev_boundary_ix == 0 {
        wrapped_lines.push(prev_boundary_ix..line_str.len());
    }
    LineItem {
        len: line_str.len(),
        indent: indent_chars,
        wrapped_lines,
        valid_widths,
    }
}

fn is_ascii_soft_break(b: u8) -> bool {
    matches!(b, b' ' | b',' | b';' | b':' | b'/' | b'\\' | b']' | b'}' | b')' | b'-')
}

/// O(N) chunked wrapper for ultra-long printable ASCII lines (> 16 KiB) with zero huge scratch
/// allocations, budget enforcement, and frequent cancellation polling.
fn wrap_long_ascii_chunked(
    line_str: &str,
    wrap_w_f64: f64,
    wrapping_indent: WrappingIndent,
    ascii_adv: f64,
    remaining_budget: usize,
    cancel: &AtomicBool,
) -> Result<LineItem, WrapBuildError> {
    let bytes = line_str.as_bytes();
    let indent = if wrapping_indent == WrappingIndent::Same {
        bytes
            .iter()
            .take_while(|&&b| b == b' ')
            .count()
            .min(gpui::LineWrapper::MAX_INDENT as usize)
    } else {
        0
    };
    let max_first_cols = ((wrap_w_f64 / ascii_adv).floor() as usize).max(1);
    let cont_w = (wrap_w_f64 - indent as f64 * ascii_adv).max(ascii_adv);
    let max_cont_cols = ((cont_w / ascii_adv).floor() as usize).max(1);

    let mut wrapped_lines = SmallVec::<[Range<usize>; 1]>::new();
    let mut start = 0usize;
    let mut visual_rows = 0usize;
    let mut extra_bytes = 0usize;
    while start < bytes.len() {
        if visual_rows % PROGRESS_STRIDE_LINES == 0 && cancel.load(Ordering::Relaxed) {
            return Err(WrapBuildError::Canceled);
        }
        let max_cols = if start == 0 {
            max_first_cols
        } else {
            max_cont_cols
        };
        let limit = (start + max_cols).min(bytes.len());
        let end = if limit == bytes.len() {
            bytes.len()
        } else {
            let search_floor = start + (max_cols / 2).max(1);
            let mut chosen = limit;
            if search_floor < limit {
                for ix in (search_floor..limit).rev() {
                    if is_ascii_soft_break(bytes[ix]) && (start != 0 || ix + 1 > indent) {
                        chosen = ix + 1;
                        break;
                    }
                }
            }
            chosen.max((start + 1).min(bytes.len()))
        };
        if !wrapped_lines.is_empty() {
            extra_bytes = extra_bytes.saturating_add(EXTRA_WRAP_ROW_BYTES);
            if extra_bytes > remaining_budget {
                return Err(WrapBuildError::MemoryBudgetExceeded {
                    estimated_bytes: extra_bytes,
                    budget_bytes: remaining_budget,
                });
            }
        }
        wrapped_lines
            .try_reserve(1)
            .map_err(|_| WrapBuildError::AllocationFailed)?;
        wrapped_lines.push(start..end);
        start = end;
        visual_rows += 1;
    }
    if wrapped_lines.is_empty() {
        wrapped_lines.push(0..bytes.len());
    }
    Ok(LineItem {
        len: bytes.len(),
        indent: if wrapped_lines.len() > 1 {
            indent as u32
        } else {
            0
        },
        wrapped_lines,
        valid_widths: WidthRange::empty(),
    })
}

/// O(N) chunked wrapper for ultra-long non-ASCII lines (> 16 KiB) using strict carry-over
/// overflow checking so carried-over text after a soft break can never overflow a row.
#[allow(clippy::too_many_arguments)]
fn wrap_long_non_ascii_chunked(
    line_str: &str,
    wrap_w_f64: f64,
    wrapping_indent: WrappingIndent,
    ascii_adv: f64,
    tab_stop: f64,
    cjk: CjkAdvances,
    known_chars: &HashMap<char, f64>,
    remaining_budget: usize,
    cancel: &AtomicBool,
) -> Result<Option<LineItem>, WrapBuildError> {
    let indent = if wrapping_indent == WrappingIndent::Same {
        line_str
            .chars()
            .take_while(|&c| c == ' ')
            .count()
            .min(gpui::LineWrapper::MAX_INDENT as usize)
    } else {
        0
    };
    let indent_w = indent as f64 * ascii_adv;
    let mut wrapped_lines = SmallVec::<[Range<usize>; 1]>::new();
    let mut row_tokens: Vec<WrapToken> = Vec::new();
    let mut row_start = 0usize;
    let mut row_w = 0.0f64;
    let mut last_break_idx: Option<usize> = None;
    let mut visual_rows = 0usize;
    let mut chars_seen = 0usize;
    let mut extra_bytes = 0usize;

    for (idx, ch) in line_str.char_indices() {
        if chars_seen % PROGRESS_STRIDE_LINES == 0 && cancel.load(Ordering::Relaxed) {
            return Err(WrapBuildError::Canceled);
        }
        chars_seen += 1;
        let ch_end = idx + ch.len_utf8();
        let is_tab = ch == '\t';
        let raw_w = if is_tab {
            0.0
        } else if matches!(ch, ' '..='~') {
            ascii_adv
        } else if is_cjk_ideograph(ch) {
            let Some(a) = cjk.ideograph else {
                return Ok(None);
            };
            a
        } else if is_cjk_fullwidth_punct(ch) {
            let Some(a) = cjk.punctuation else {
                return Ok(None);
            };
            a
        } else if let Some(&a) = known_chars.get(&ch) {
            a
        } else {
            return Ok(None);
        };
        let is_break = (ch.is_ascii() && is_ascii_soft_break(ch as u8))
            || matches!(ch, '，' | '。' | '、' | '；' | '：');
        let mut avail = if row_start == 0 {
            wrap_w_f64
        } else {
            (wrap_w_f64 - indent_w).max(ascii_adv)
        };
        let mut step_w = if is_tab {
            next_tab_stop(row_w, tab_stop) - row_w
        } else {
            raw_w
        };

        while !row_tokens.is_empty() && row_w + step_w > avail {
            if visual_rows % PROGRESS_STRIDE_LINES == 0 && cancel.load(Ordering::Relaxed) {
                return Err(WrapBuildError::Canceled);
            }
            let cut_tok_end = last_break_idx
                .filter(|&b_ix| {
                    let byte = row_tokens[b_ix].end;
                    byte > row_start && (row_start != 0 || byte > indent)
                })
                .map_or(row_tokens.len(), |b_ix| b_ix + 1);
            let cut_byte = row_tokens[cut_tok_end - 1].end;
            if !wrapped_lines.is_empty() {
                extra_bytes = extra_bytes.saturating_add(EXTRA_WRAP_ROW_BYTES);
                if extra_bytes > remaining_budget {
                    return Err(WrapBuildError::MemoryBudgetExceeded {
                        estimated_bytes: extra_bytes,
                        budget_bytes: remaining_budget,
                    });
                }
            }
            wrapped_lines
                .try_reserve(1)
                .map_err(|_| WrapBuildError::AllocationFailed)?;
            wrapped_lines.push(row_start..cut_byte);
            visual_rows += 1;
            row_start = cut_byte;
            row_tokens.drain(..cut_tok_end);
            let (next_w, next_break) = recompute_wrap_tokens(&row_tokens, tab_stop);
            row_w = next_w;
            last_break_idx = next_break;
            avail = (wrap_w_f64 - indent_w).max(ascii_adv);
            step_w = if is_tab {
                next_tab_stop(row_w, tab_stop) - row_w
            } else {
                raw_w
            };
        }

        row_tokens.push(WrapToken {
            end: ch_end,
            is_tab,
            base_w: raw_w,
            is_break,
        });
        row_w += step_w;
        if is_break {
            last_break_idx = Some(row_tokens.len() - 1);
        }
    }
    if row_start < line_str.len() || wrapped_lines.is_empty() {
        wrapped_lines
            .try_reserve(1)
            .map_err(|_| WrapBuildError::AllocationFailed)?;
        wrapped_lines.push(row_start..line_str.len());
    }
    Ok(Some(LineItem {
        len: line_str.len(),
        indent: if wrapped_lines.len() > 1 {
            indent as u32
        } else {
            0
        },
        wrapped_lines,
        valid_widths: WidthRange::empty(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::RopeExt;

    const ASCII_ADV: f64 = 7.5;
    const CJK_ADV: f64 = 14.0;

    fn synthetic_monospace() -> Arc<MonospaceWidths> {
        let starts = |text: &str| {
            let mut x = 0.0;
            let mut out = vec![px(0.)];
            for _ in text.chars() {
                x += ASCII_ADV;
                out.push(px(x as f32));
            }
            out
        };
        let measure = |text: &str| px((text.chars().count() as f64 * ASCII_ADV) as f32);
        Arc::new(MonospaceWidths::detect(starts, measure).unwrap())
    }

    fn make_snapshot(text: &str, wrap_width: Pixels) -> AsyncWrapSnapshot {
        let rope = Rope::from(text);
        AsyncWrapSnapshot {
            total_lines: rope.lines_len(),
            text: rope,
            document_revision: 7,
            layout_version: 3,
            scale_bits: 1.0_f32.to_bits(),
            wrap_width,
            wrapping_indent: WrappingIndent::Same,
            tab_stop: ASCII_ADV * 4.0,
            monospace: Some(synthetic_monospace()),
            ascii_advance: ASCII_ADV,
            cjk: CjkAdvances {
                ideograph: Some(CJK_ADV),
                punctuation: Some(CJK_ADV),
            },
            known_chars: HashMap::new(),
            guarded_ranges: Vec::new(),
        }
    }

    #[test]
    fn builds_ascii_cjk_and_flags_emoji_fallback_rows() {
        let doc = "short ascii\n\
            [26/12/29-18:51:29 016][MQTT] {\"payload\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaa\"}\n\
            中文日志消息测试自动换行超宽分段展示内容\n\
            has emoji 🚀 fallback\n";
        let snap = make_snapshot(doc, px(150.));
        let progress = AtomicUsize::new(0);
        let cancel = AtomicBool::new(false);
        let built = snap
            .build_checked(&progress, &cancel)
            .expect("wrap should complete");

        assert_eq!(built.document_revision, 7);
        assert_eq!(built.layout_version, 3);
        assert_eq!(built.fallback_rows, vec![3]);
        assert_eq!(progress.load(Ordering::Relaxed), 5);
        assert_eq!(built.tree.summary().buffer_rows, 5);
        assert!(built.tree.summary().wrap_rows > 5);

        let items: Vec<&LineItem> = built.tree.iter().collect();
        assert_eq!(items[0].lines_len(), 1);
        assert!(items[1].lines_len() >= 3);
        assert!(items[2].lines_len() >= 2);
        for (row, line) in doc.split('\n').enumerate() {
            let item = items[row];
            assert_eq!(item.len(), line.len());
            let mut pos = 0;
            for r in &item.wrapped_lines {
                assert_eq!(r.start, pos);
                assert!(line.is_char_boundary(r.start) && line.is_char_boundary(r.end));
                pos = r.end;
            }
            assert_eq!(pos, line.len());
        }
    }

    #[test]
    fn cancellation_aborts_promptly_and_returns_err_canceled() {
        let mut doc = String::new();
        for i in 0..2000 {
            doc.push_str(&format!("[{i}] {}\n", "payload,".repeat(30)));
        }
        let snap = make_snapshot(&doc, px(120.));
        let progress = AtomicUsize::new(0);
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            snap.build_checked(&progress, &cancel),
            Err(WrapBuildError::Canceled)
        ));
    }

    #[test]
    fn high_line_count_budget_rejects_before_allocating() {
        let mut snap = make_snapshot("a\n", px(120.));
        snap.total_lines = 16_777_216; // simulates 32 MiB of "a\n"
        let progress = AtomicUsize::new(0);
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            snap.build_checked(&progress, &cancel),
            Err(WrapBuildError::MemoryBudgetExceeded { .. })
        ));
    }

    #[test]
    fn carry_over_after_comma_before_cjk_never_overflows_row_width() {
        // Prompt counterexample: width fits 10 ASCII chars; comma + 9 ASCII + 2-cell CJK + tail.
        let mut line = String::from(",123456789中");
        line.push_str(&"x".repeat(20_000));
        let item = wrap_oversized_fallback_line(&line, px(10.0), WrappingIndent::None, 1.0);
        let mut pos = 0;
        for r in &item.wrapped_lines {
            assert_eq!(r.start, pos);
            let seg = &line[r.clone()];
            let w: f64 = seg
                .graphemes(true)
                .map(|g| if g.is_ascii() { 1.0 } else { 2.0 })
                .sum();
            assert!(
                w <= 10.0 + 1e-6 || seg.graphemes(true).count() == 1,
                "overflowed width 10.0: seg={seg:?} width={w}"
            );
            pos = r.end;
        }
        assert_eq!(pos, line.len());

        // Same counterexample in wrap_long_non_ascii_chunked.
        let cancel = AtomicBool::new(false);
        let item2 = wrap_long_non_ascii_chunked(
            &line,
            10.0,
            WrappingIndent::None,
            1.0,
            4.0,
            CjkAdvances {
                ideograph: Some(2.0),
                punctuation: Some(2.0),
            },
            &HashMap::new(),
            MAX_WRAP_TREE_BYTES,
            &cancel,
        )
        .unwrap()
        .unwrap();
        let mut pos2 = 0;
        for r in &item2.wrapped_lines {
            assert_eq!(r.start, pos2);
            let seg = &line[r.clone()];
            let w: f64 = seg
                .chars()
                .map(|c| if c.is_ascii() { 1.0 } else { 2.0 })
                .sum();
            assert!(
                w <= 10.0 + 1e-6 || seg.chars().count() == 1,
                "chunked non-ASCII overflowed width 10.0: seg={seg:?} width={w}"
            );
            pos2 = r.end;
        }
        assert_eq!(pos2, line.len());
    }

    #[test]
    fn ultra_long_single_line_wraps_in_bounded_time_without_panic() {
        let huge = "ab,".repeat(40_000); // 120 KB single ASCII line
        let snap = make_snapshot(&huge, px(300.));
        let progress = AtomicUsize::new(0);
        let cancel = AtomicBool::new(false);
        let built = snap.build_checked(&progress, &cancel).expect("huge line wraps");
        assert!(built.fallback_rows.is_empty());
        let item = built.tree.iter().next().unwrap();
        assert!(item.lines_len() > 2000);
        assert_eq!(item.wrapped_lines.last().unwrap().end, huge.len());
    }

    #[test]
    fn directwrite_cumulative_drift_still_passes_monospace_detect() {
        let base_adv = 7.200_000_286_102_295_f64;
        let table_starts = |text: &str| {
            let mut out = vec![px(0.)];
            for ix in 1..=text.len() {
                let drift = if text.as_bytes()[0] != b'0' {
                    (ix as f64) * 3e-5
                } else {
                    0.0
                };
                out.push(px((ix as f64 * base_adv + drift) as f32));
            }
            out
        };
        let measure = |text: &str| *table_starts(text).last().unwrap();
        assert!(
            MonospaceWidths::detect(table_starts, measure).is_some(),
            "JetBrains Mono DirectWrite rounding drift must keep monospace fast path active"
        );
    }

    #[test]
    fn long_line_cursor_never_splits_zwj_or_combining_clusters() {
        let mut s = String::from("12345678");
        s.push_str("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}");
        s.push_str("e\u{0301}");
        s.push_str("\u{1F1E8}\u{1F1F3}");
        s.push_str(&"x".repeat(4096));
        let item = wrap_oversized_fallback_line(&s, px(10.0), WrappingIndent::None, 1.0);
        let mut pos = 0;
        for r in &item.wrapped_lines {
            assert_eq!(r.start, pos);
            let seg = &s[r.clone()];
            assert!(
                !seg.starts_with('\u{200D}')
                    && !seg.starts_with('\u{0301}')
                    && !seg.ends_with('\u{200D}'),
                "grapheme cluster split: {seg:?}"
            );
            pos = r.end;
        }
        assert_eq!(pos, s.len());
    }

    #[test]
    fn long_line_cursor_clamps_multibyte_chunk_boundaries_without_panic() {
        // Every character is 3-byte CJK or 4-byte emoji so fixed byte windows (2048 + 256)
        // land strictly inside multi-byte UTF-8 sequences.
        let mut s = String::with_capacity(12_000);
        for i in 0..1500 {
            if i % 3 == 0 {
                s.push_str("🚀");
            } else {
                s.push_str("中");
            }
        }
        assert!(s.len() > LONG_LINE_CHUNK_BYTES + LONG_LINE_LOOKAHEAD_BYTES);
        let item = wrap_oversized_fallback_line(&s, px(80.0), WrappingIndent::None, 7.0);
        let mut pos = 0;
        for r in &item.wrapped_lines {
            assert_eq!(r.start, pos);
            assert!(s.is_char_boundary(r.start) && s.is_char_boundary(r.end));
            pos = r.end;
        }
        assert_eq!(pos, s.len());
    }

    #[test]
    fn estimate_base_wrap_bytes_covers_real_sum_tree_leaf_slots_and_summaries() {
        let max_leaf = 2 * sum_tree::TREE_BASE;
        let leaf_min = size_of::<super::super::LineSummary>()
            + max_leaf * (size_of::<LineItem>() + size_of::<super::super::LineSummary>());
        let typical_fill = (max_leaf * 3 / 4).max(1);
        let conservative_per_line = leaf_min.div_ceil(typical_fill);

        let lines = 10_000usize;
        let est = estimate_base_wrap_bytes(lines).expect("10k lines estimate");
        assert!(
            est >= lines * conservative_per_line,
            "estimate_base_wrap_bytes({lines}) = {est} underestimates real SumTree layout ({} B/line)",
            conservative_per_line
        );
        let est_3_5m = estimate_base_wrap_bytes(3_500_000).expect("3.5M lines estimate");
        assert!(
            est_3_5m > MAX_WRAP_TREE_BYTES,
            "3.5M lines estimate ({est_3_5m}) must exceed MAX_WRAP_TREE_BYTES ({MAX_WRAP_TREE_BYTES})"
        );
    }

    #[test]
    fn long_line_cursor_extends_across_chunk_boundary_for_over_256_byte_combining_cluster() {
        // Construct a single grapheme cluster > 256 bytes (1 base char + 200 two-byte combining
        // acute accents = 401 bytes) straddling the 2048-byte chunk boundary AND the 2304-byte
        // default lookahead end, plus a second cluster > 2500 bytes (larger than an entire chunk!).
        let cluster_401 = format!("e{}", "\u{0301}".repeat(200));
        assert!(cluster_401.len() > LONG_LINE_LOOKAHEAD_BYTES);
        let cluster_2601 = format!("a{}", "\u{0301}".repeat(1300));
        assert!(cluster_2601.len() > LONG_LINE_CHUNK_BYTES + LONG_LINE_LOOKAHEAD_BYTES);

        let mut s = "x".repeat(LONG_LINE_CHUNK_BYTES - 50);
        let c1_start = s.len();
        s.push_str(&cluster_401);
        let c1_end = s.len();
        s.push_str(&"y".repeat(200));
        let c2_start = s.len();
        s.push_str(&cluster_2601);
        let c2_end = s.len();
        s.push_str(&"z".repeat(300));

        let item = wrap_oversized_fallback_line(&s, px(80.0), WrappingIndent::None, 7.0);
        let mut pos = 0usize;
        let mut saw_c1_intact = false;
        let mut saw_c2_intact = false;
        for r in &item.wrapped_lines {
            assert_eq!(r.start, pos, "segments must form a contiguous cover of 0..len");
            assert!(s.is_char_boundary(r.start) && s.is_char_boundary(r.end));
            let seg = &s[r.clone()];
            assert!(
                !seg.starts_with('\u{0301}'),
                "combining grapheme cluster was split at byte {}: {:?}",
                r.start,
                &seg[..seg.len().min(32)]
            );
            if r.start <= c1_start && r.end >= c1_end {
                saw_c1_intact = true;
            }
            if r.start <= c2_start && r.end >= c2_end {
                saw_c2_intact = true;
            }
            pos = r.end;
        }
        assert_eq!(pos, s.len());
        assert!(saw_c1_intact, "401-byte combining cluster must remain intact in one row");
        assert!(saw_c2_intact, "2601-byte combining cluster must remain intact in one row");
    }

    #[test]
    fn remaining_wrap_budget_bounds_by_doc_and_workspace_headroom() {
        assert_eq!(remaining_wrap_budget(100, 100), MAX_WRAP_TREE_BYTES - 100);
        assert_eq!(
            remaining_wrap_budget(100, MAX_WORKSPACE_WRAP_BYTES - 50),
            50
        );
        assert_eq!(remaining_wrap_budget(MAX_WRAP_TREE_BYTES + 10, 0), 0);
        assert_eq!(remaining_wrap_budget(0, MAX_WORKSPACE_WRAP_BYTES + 10), 0);
    }

    #[test]
    fn extend_known_chars_filters_invalid_and_control_entries() {
        let mut snap = make_snapshot("hello", px(120.));
        let mut advances = HashMap::new();
        advances.insert('—', 14.0);
        advances.insert('·', 0.0);
        advances.insert('…', f64::NAN);
        advances.insert('€', f64::INFINITY);
        advances.insert('£', -1.0);
        advances.insert('\t', 30.0);
        advances.insert('\n', 0.0);
        advances.insert('\r', 0.0);
        advances.insert('\u{0007}', 7.0);
        advances.insert('\u{007F}', 7.0);

        snap.extend_known_chars(&advances);
        assert_eq!(snap.known_chars.get(&'—'), Some(&14.0));
        assert_eq!(snap.known_chars.get(&'·'), Some(&0.0));
        assert_eq!(snap.known_chars.len(), 2);
    }

    #[test]
    fn is_cjk_fullwidth_punct_includes_ideographic_space_and_fullwidth_symbols() {
        assert!(is_cjk_fullwidth_punct('\u{3000}'));
        for c in '\u{FFE0}'..='\u{FFE6}' {
            assert!(is_cjk_fullwidth_punct(c), "missing fullwidth symbol {c:?}");
        }
    }

    #[test]
    fn wrap_long_non_ascii_chunked_cancels_even_without_wrapping() {
        let line = "中".repeat(20_000);
        let cancel = AtomicBool::new(true);
        let res = wrap_long_non_ascii_chunked(
            &line,
            1_000_000.0,
            WrappingIndent::None,
            ASCII_ADV,
            ASCII_ADV * 4.0,
            CjkAdvances {
                ideograph: Some(CJK_ADV),
                punctuation: Some(CJK_ADV),
            },
            &HashMap::new(),
            MAX_WRAP_TREE_BYTES,
            &cancel,
        );
        assert!(matches!(res, Err(WrapBuildError::Canceled)));
    }
}
