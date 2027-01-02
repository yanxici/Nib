use super::inline_line::InputLine;
mod async_wrap;
mod char_widths;
mod measurements;
mod monospace;
mod wrap_width;
pub use async_wrap::{
    AsyncWrapSnapshot, DroppedWrapTree, MAX_WORKSPACE_WRAP_BYTES, MAX_WRAP_TREE_BYTES,
    PrecomputedWrap, WrapBuildError, estimate_base_wrap_bytes, workspace_wrap_bytes,
};
pub(crate) use async_wrap::{LongLineWrapCursor, WrapBytesGuard};
use char_widths::{CharWidths, LineWidths};
use gpui::Half;
use measurements::WidthMeasurements;
use monospace::{MonospaceWidths, is_printable_ascii};
use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use wrap_width::{MeasuredWrap, WidthRange};

use gpui::{
    App, Bounds, ContentMask, Font, FontStyle, FontWeight, LineFragment, Pixels, Point, ShapedLine,
    Size, TextAlign, Window, point, px, size,
};
use ropey::Rope;
use smallvec::SmallVec;
use sum_tree::{Bias, Dimensions, SumTree};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::input::{
    Point as TreeSitterPoint, RopeExt, TabSize,
    layout::{LastLayout, WhitespaceIndicators},
    tab_stops::{expanded_width, tab_stop_width},
};

/// A byte range drawn in another weight or style than the wrapper's font, such as a bold
/// text decoration. Wrapping measures it as drawn, so it does not run past the wrap width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FontSpan {
    pub(crate) range: Range<usize>,
    pub(crate) weight: Option<FontWeight>,
    pub(crate) style: Option<FontStyle>,
}

impl FontSpan {
    fn font(&self, base: &Font) -> Font {
        Font {
            weight: self.weight.unwrap_or(base.weight),
            style: self.style.unwrap_or(base.style),
            ..base.clone()
        }
    }
}

/// Controls how soft-wrapped continuation lines are indented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WrappingIndent {
    /// Continuation lines start flush-left at the full editor width.
    None,
    /// Continuation lines keep the same indentation as the first line.
    #[default]
    Same,
}

/// Unmodified upstream character-first algorithm is the independent differential-test oracle.
#[cfg(test)]
fn measured_wrap_boundaries(
    text: &str,
    width: Pixels,
    wrapping_indent: WrappingIndent,
    mut measure: impl FnMut(&str) -> Pixels,
) -> Vec<gpui::Boundary> {
    let indent = if wrapping_indent == WrappingIndent::Same {
        text.chars()
            .take_while(|&c| c == ' ')
            .count()
            .min(gpui::LineWrapper::MAX_INDENT as usize)
    } else {
        0
    };
    let indent_width = measure(&text[..indent]);
    let ends: Vec<usize> = text
        .grapheme_indices(true)
        .map(|(ix, grapheme)| ix + grapheme.len())
        .collect();
    let opportunities: Vec<usize> = unicode_linebreak::linebreaks(text)
        .map(|(ix, _)| ix)
        .filter(|ix| ends.binary_search(ix).is_ok())
        .collect();
    let mut result = Vec::new();
    let mut first = 0;
    let mut start = 0;
    while first < ends.len() {
        let available = if start == 0 {
            width
        } else {
            width - indent_width
        };
        // Find the fitting prefix locally. Exponential probing avoids shaping
        // the entire remaining logical line for every visual row of a long paste.
        let remaining = ends.len() - first;
        let mut low = 0;
        let mut high = 1;
        while measure(&text[start..ends[first + high - 1]]) <= available {
            low = high;
            if high == remaining {
                break;
            }
            high = (high * 2).min(remaining);
        }
        while low + 1 < high {
            let mid = (low + high) / 2;
            if measure(&text[start..ends[first + mid - 1]]) <= available {
                low = mid;
            } else {
                high = mid;
            }
        }
        // An indivisible grapheme wider than the viewport still consumes a row.
        let fitting_end = ends[first + low.max(1) - 1];
        if fitting_end == text.len() {
            break;
        }
        let candidate = opportunities.partition_point(|&ix| ix <= fitting_end);
        let end = candidate
            .checked_sub(1)
            .map(|ix| opportunities[ix])
            .filter(|&ix| ix > start && (start != 0 || ix > indent))
            .unwrap_or(fitting_end);
        result.push(gpui::Boundary {
            ix: end,
            next_indent: indent as u32,
        });
        first = ends.partition_point(|&ix| ix <= end);
        start = end;
    }
    result
}

/// [`measured_wrap`] for printable ASCII in a font whose widths come from `widths`.
///
/// A byte is a character here, and the lookup equals the shaped width. Widths also grow with
/// every character, so a line that fits whole needs no search: every prefix the search would
/// probe fits too, and the widest of them is the whole line.
fn monospace_wrap(
    text: &str,
    width: Pixels,
    wrapping_indent: WrappingIndent,
    scratch: &mut WrapScratch,
    widths: &MonospaceWidths,
    mut shaped: impl FnMut(&str) -> Pixels,
) -> MeasuredWrap {
    if text.is_empty() {
        return MeasuredWrap::unbroken(WidthRange::all());
    }
    if let Some(line_width) = widths.width(text.len())
        && line_width <= width
    {
        let mut valid_widths = WidthRange::all();
        valid_widths.fits(line_width, width, px(0.));
        return MeasuredWrap::unbroken(valid_widths);
    }
    measured_wrap(text, width, wrapping_indent, scratch, |text| {
        widths.width(text.len()).unwrap_or_else(|| shaped(text))
    })
}

/// [`measured_wrap`] for a line whose widths come from `widths`.
///
/// Widths grow with every character, so a line that fits whole needs no search.
fn fast_wrap(
    text: &str,
    width: Pixels,
    wrapping_indent: WrappingIndent,
    scratch: &mut WrapScratch,
    widths: &LineWidths<'_>,
) -> MeasuredWrap {
    let line_width = widths.width(0..text.len());
    if line_width <= width {
        let mut valid_widths = WidthRange::all();
        valid_widths.fits(line_width, width, px(0.));
        return MeasuredWrap::unbroken(valid_widths);
    }
    measured_wrap_ranges(text, width, wrapping_indent, scratch, |range| {
        widths.width(range)
    })
}

/// Preserve the measured comparisons that make these breaks valid at nearby widths.
fn measured_wrap(
    text: &str,
    width: Pixels,
    wrapping_indent: WrappingIndent,
    scratch: &mut WrapScratch,
    mut measure: impl FnMut(&str) -> Pixels,
) -> MeasuredWrap {
    measured_wrap_ranges(text, width, wrapping_indent, scratch, |range| {
        measure(&text[range])
    })
}

/// The break search behind [`measured_wrap`], measuring byte ranges of `text`.
fn measured_wrap_ranges(
    text: &str,
    width: Pixels,
    wrapping_indent: WrappingIndent,
    scratch: &mut WrapScratch,
    mut measure: impl FnMut(Range<usize>) -> Pixels,
) -> MeasuredWrap {
    #[cfg(test)]
    wrap_width::MEASURED_LINES.with(|count| count.set(count.get() + 1));
    let mut valid_widths = WidthRange::all();
    let indent = if wrapping_indent == WrappingIndent::Same {
        text.chars()
            .take_while(|&c| c == ' ')
            .count()
            .min(gpui::LineWrapper::MAX_INDENT as usize)
    } else {
        0
    };
    let indent_width = measure(0..indent);
    let WrapScratch {
        ends,
        opportunities,
    } = scratch;
    let ends = GraphemeEnds::new(text, ends);
    opportunities.clear();
    opportunities.extend(
        unicode_linebreak::linebreaks(text)
            .map(|(ix, _)| ix)
            .filter(|&ix| ends.contains(ix)),
    );
    let opportunities = opportunities.as_slice();
    let mut result = Vec::new();
    let mut first = 0;
    let mut start = 0;
    while first < ends.len() {
        let available = if start == 0 {
            width
        } else {
            width - indent_width
        };
        // Probe legal word breaks first. Character-fit changes inside the same word do not
        // change the result, so they must not invalidate a cached line during a divider drag.
        // Bound word probes before shaping: a single word can span the entire remaining line.
        // Beyond this local window, use the original exponential grapheme search instead.
        const MAX_WORD_PROBE_GRAPHEMES: usize = 256;
        let word_probe_end = if first + MAX_WORD_PROBE_GRAPHEMES <= ends.len() {
            ends.get(first + MAX_WORD_PROBE_GRAPHEMES - 1)
        } else {
            text.len()
        };
        let mut fits = |end: usize, limit: Option<usize>| {
            if limit.is_some_and(|limit| end > limit) {
                return None;
            }
            Some(valid_widths.fits(
                measure(start..end),
                available,
                if start == 0 { px(0.) } else { indent_width },
            ))
        };
        let first_word =
            opportunities.partition_point(|&ix| ix <= start || (start == 0 && ix <= indent));
        let words = &opportunities[first_word..];
        let end = if let Some(word_count) =
            fitting_count(words.len(), |ix| fits(words[ix], Some(word_probe_end)))
            && word_count > 0
        {
            words[word_count - 1]
        } else {
            // An oversized word retains the original complete-grapheme fallback. At least one
            // grapheme is consumed even when it is wider than the available viewport.
            let count =
                fitting_count(ends.len() - first, |ix| fits(ends.get(first + ix), None)).unwrap();
            let fitting_end = ends.get(first + count.max(1) - 1);
            if fitting_end == text.len() {
                break;
            }
            let word_count = words.partition_point(|&ix| ix <= fitting_end);
            word_count
                .checked_sub(1)
                .map(|ix| words[ix])
                .unwrap_or(fitting_end)
        };
        if end == text.len() {
            break;
        }
        result.push(gpui::Boundary {
            ix: end,
            next_indent: indent as u32,
        });
        first = ends.count_through(end);
        start = end;
    }
    MeasuredWrap {
        boundaries: result,
        valid_widths,
    }
}

/// How many leading candidates fit, by exponential then binary search over `fits(index)`.
///
/// `None` when a probe returns `None`, which a caller uses to bound how far it measures.
fn fitting_count(count: usize, mut fits: impl FnMut(usize) -> Option<bool>) -> Option<usize> {
    let mut low = 0;
    let mut high = 1;
    while high <= count && fits(high - 1)? {
        low = high;
        if high == count {
            break;
        }
        high = (high * 2).min(count);
    }
    while low + 1 < high {
        let mid = (low + high) / 2;
        if fits(mid - 1)? {
            low = mid;
        } else {
            high = mid;
        }
    }
    Some(low)
}

/// Buffers [`measured_wrap`] refills for every line, kept so a document does not allocate them
/// once per line.
#[derive(Default)]
struct WrapScratch {
    ends: Vec<usize>,
    opportunities: Vec<usize>,
}

impl WrapScratch {
    /// A buffer grown for one giant line is not kept around afterwards.
    fn release_excess(&mut self) {
        const MAX_RETAINED: usize = 64 * 1024;
        if self.ends.capacity() > MAX_RETAINED || self.opportunities.capacity() > MAX_RETAINED {
            *self = Self::default();
        }
    }
}

/// End offsets of a line's grapheme clusters.
#[derive(Clone, Copy)]
enum GraphemeEnds<'a> {
    /// Printable ASCII of this byte length, where every byte is its own grapheme.
    Bytes(usize),
    Segmented(&'a [usize]),
}

impl<'a> GraphemeEnds<'a> {
    fn new(text: &str, buffer: &'a mut Vec<usize>) -> Self {
        if is_printable_ascii(text) {
            return Self::Bytes(text.len());
        }
        buffer.clear();
        buffer.extend(
            text.grapheme_indices(true)
                .map(|(ix, grapheme)| ix + grapheme.len()),
        );
        Self::Segmented(buffer.as_slice())
    }

    fn len(self) -> usize {
        match self {
            Self::Bytes(len) => len,
            Self::Segmented(ends) => ends.len(),
        }
    }

    fn get(self, index: usize) -> usize {
        match self {
            Self::Bytes(_) => index + 1,
            Self::Segmented(ends) => ends[index],
        }
    }

    /// Number of graphemes ending at or before `offset`.
    fn count_through(self, offset: usize) -> usize {
        match self {
            Self::Bytes(len) => offset.min(len),
            Self::Segmented(ends) => ends.partition_point(|&ix| ix <= offset),
        }
    }

    fn contains(self, offset: usize) -> bool {
        match self {
            Self::Bytes(len) => (1..=len).contains(&offset),
            Self::Segmented(ends) => ends.binary_search(&offset).is_ok(),
        }
    }
}

/// What a rewrap keeps from the previous wrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reuse {
    /// The text, font, tab stops or inline metrics changed, so every line is remeasured.
    Nothing,
    /// Only the width changed: measurements are kept, and every line that keeps its breaks at
    /// the new width keeps its rows. Covers the whole text.
    Widths,
    /// Only the width changed and `range` covers lines whose breaks change: measurements are kept.
    Measurements,
}

/// Rewrapping only the stale runs pays off while at most one row in this many is stale.
const ROWS_PER_STALE_ROW: usize = 64;

/// A line with soft wrapped lines info.
#[derive(Debug, Clone)]
pub(crate) struct LineItem {
    /// The byte length of the line, without the end `\n`.
    len: usize,
    /// Number of leading characters of the line reserved as indentation for continuation wrapped
    /// lines, when [`WrappingIndent::Same`] is used.
    ///
    /// Zero when [`WrappingIndent::None`] is used or the line is not wrapped.
    pub(crate) indent: u32,
    /// The soft wrapped lines relative byte range (0..len) of this line (Include first line).
    ///
    /// Not contains the line end `\n`.
    pub(crate) wrapped_lines: SmallVec<[Range<usize>; 1]>,
    /// Width-only reuse is valid only while every measured fit decision stays unchanged.
    valid_widths: WidthRange,
}

impl LineItem {
    /// Get the bytes length of this line.
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Get number of soft wrapped lines of this line (include the first line).
    #[inline]
    pub(crate) fn lines_len(&self) -> usize {
        self.wrapped_lines.len()
    }
}

/// Summary of a subtree of [`LineItem`]s, maintained incrementally by the [`SumTree`].
#[derive(Debug, Clone)]
pub(crate) struct LineSummary {
    /// Number of buffer lines.
    buffer_rows: usize,
    /// Number of wrap rows (sum of each line's `lines_len()`).
    wrap_rows: usize,
    /// Sum of byte lengths of the buffer lines (without the trailing `\n`).
    bytes: usize,
    /// Byte length of the longest line in this subtree.
    max_line_len: usize,
    /// Buffer row (relative to this subtree) of the first line achieving `max_line_len`.
    longest_row: usize,
    /// Intersection permits a constant-time no-op when every line retains its current breaks.
    valid_widths: WidthRange,
}

impl sum_tree::Summary for LineSummary {
    type Context<'a> = &'a ();

    fn zero(_: &()) -> Self {
        LineSummary {
            buffer_rows: 0,
            wrap_rows: 0,
            bytes: 0,
            max_line_len: 0,
            longest_row: 0,
            valid_widths: WidthRange::all(),
        }
    }

    fn add_summary(&mut self, other: &Self, _: &()) {
        // Keep the leftmost row that achieves a strictly greater length
        if other.max_line_len > self.max_line_len {
            self.longest_row = self.buffer_rows + other.longest_row;
            self.max_line_len = other.max_line_len;
        }
        self.buffer_rows += other.buffer_rows;
        self.wrap_rows += other.wrap_rows;
        self.bytes += other.bytes;
        self.valid_widths.intersect(other.valid_widths);
    }
}

impl sum_tree::Item for LineItem {
    type Summary = LineSummary;

    fn summary(&self, _: &()) -> LineSummary {
        LineSummary {
            buffer_rows: 1,
            wrap_rows: self.lines_len(),
            bytes: self.len(),
            max_line_len: self.len(),
            longest_row: 0,
            valid_widths: self.valid_widths,
        }
    }
}

/// Cursor dimension counting buffer rows.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct BufferRows(pub usize);

impl<'a> sum_tree::Dimension<'a, LineSummary> for BufferRows {
    fn zero(_: &()) -> Self {
        BufferRows(0)
    }

    fn add_summary(&mut self, summary: &'a LineSummary, _: &()) {
        self.0 += summary.buffer_rows;
    }
}

/// Cursor dimension counting wrap rows.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WrapRows(pub usize);

impl<'a> sum_tree::Dimension<'a, LineSummary> for WrapRows {
    fn zero(_: &()) -> Self {
        WrapRows(0)
    }

    fn add_summary(&mut self, summary: &'a LineSummary, _: &()) {
        self.0 += summary.wrap_rows;
    }
}

/// Used to prepare the text with soft wrap to be get lines to displayed in the Editor.
///
/// After use lines to calculate the scroll size of the Editor.
pub(crate) struct TextWrapper {
    text: Rope,
    font: Font,
    font_size: Pixels,
    /// If is none, it means the text is not wrapped
    wrap_width: Option<Pixels>,
    wrapping_indent: WrappingIndent,
    /// Spaces per tab stop, so tabs are measured as they are drawn.
    tab_size: usize,
    /// The lines by split \n
    pub(crate) lines: SumTree<LineItem>,

    inline_metrics: Rc<[(Range<usize>, Pixels)]>,
    /// Sorted, disjoint ranges drawn in another weight or style than `font`.
    font_spans: Rc<[FontSpan]>,
    /// Exact native widths avoid reshaping the same prefix when a drag crosses wrap thresholds.
    width_measurements: Rc<std::cell::RefCell<WidthMeasurements>>,
    /// Bumped whenever the lines are wrapped again.
    version: usize,
    /// Whether the font measures printable ASCII by lookup; `None` until first needed.
    monospace: Option<Option<Arc<MonospaceWidths>>>,
    scratch: WrapScratch,
    char_widths: CharWidths,
    /// True once an unwrapped prepare/update intentionally leaves `lines` empty
    /// (identity buffer-row <-> wrap-row mapping backed directly by `text`).
    unwrapped_ready: bool,
    /// Cached `(row, byte_len)` of the longest line while in unwrapped identity mode;
    /// `None` means recompute lazily on `longest_row()`.
    unwrapped_longest_row: std::cell::Cell<Option<(usize, usize)>>,
    /// Estimated bytes currently held by `self.lines` and registered in `WORKSPACE_WRAP_BYTES`.
    tracked_wrap_bytes: usize,
    /// When true, oversized edits on an already-wrapped document defer rewrapping to the async
    /// pipeline instead of blocking the UI thread.
    defer_wrap_recompute: bool,
    /// Displaced wrap trees waiting for off-thread drop after deferred/degraded edits.
    pending_dropped_trees: Vec<DroppedWrapTree>,
    /// Set when a large edit deferred wrapping to the async pipeline.
    edit_wrap_deferred: bool,
    /// Set when an edit exceeded wrap-tree memory budgets and degraded cleanly to unwrapped mode.
    edit_wrap_budget_error: Option<WrapBuildError>,
    /// Lets tests compare the summed-width path with the shaped one.
    #[cfg(test)]
    fast_non_ascii: bool,
    _initialized: bool,
}

impl Drop for TextWrapper {
    fn drop(&mut self) {
        let tree = std::mem::replace(&mut self.lines, SumTree::new(&()));
        drop(tree);
        if self.tracked_wrap_bytes > 0 {
            async_wrap::release_wrap_bytes(self.tracked_wrap_bytes);
            self.tracked_wrap_bytes = 0;
        }
    }
}

#[allow(unused)]
impl TextWrapper {
    pub(crate) fn new(font: Font, font_size: Pixels, wrap_width: Option<Pixels>) -> Self {
        Self {
            text: Rope::new(),
            font,
            font_size,
            wrap_width,
            wrapping_indent: WrappingIndent::default(),
            tab_size: TabSize::default().tab_size,
            lines: SumTree::new(&()),
            inline_metrics: Rc::from([]),
            font_spans: Rc::from([]),
            width_measurements: Rc::default(),
            version: 0,
            monospace: None,
            scratch: WrapScratch::default(),
            char_widths: CharWidths::default(),
            unwrapped_ready: false,
            unwrapped_longest_row: std::cell::Cell::new(None),
            tracked_wrap_bytes: 0,
            defer_wrap_recompute: false,
            pending_dropped_trees: Vec::new(),
            edit_wrap_deferred: false,
            edit_wrap_budget_error: None,
            #[cfg(test)]
            fast_non_ascii: true,
            _initialized: false,
        }
    }

    pub(crate) fn set_defer_wrap_recompute(&mut self, defer: bool) {
        self.defer_wrap_recompute = defer;
    }

    pub(crate) fn take_pending_dropped_wrap_trees(&mut self) -> Vec<DroppedWrapTree> {
        std::mem::take(&mut self.pending_dropped_trees)
    }

    pub(crate) fn take_edit_wrap_deferred(&mut self) -> bool {
        std::mem::take(&mut self.edit_wrap_deferred)
    }

    pub(crate) fn take_edit_wrap_budget_error(&mut self) -> Option<WrapBuildError> {
        self.edit_wrap_budget_error.take()
    }

    fn reconcile_tracked_wrap_bytes(&mut self) -> Result<(), WrapBuildError> {
        let target = if self.lines.is_empty() {
            0
        } else {
            async_wrap::tree_summary_estimated_bytes(self.lines.summary())
        };
        if target > self.tracked_wrap_bytes {
            let delta = target - self.tracked_wrap_bytes;
            async_wrap::reserve_wrap_bytes(delta, self.tracked_wrap_bytes)?;
            self.tracked_wrap_bytes = target;
        } else if target < self.tracked_wrap_bytes {
            let delta = self.tracked_wrap_bytes - target;
            async_wrap::release_wrap_bytes(delta);
            self.tracked_wrap_bytes = target;
        }
        Ok(())
    }

    /// Gracefully moves an already-wrapped document into O(1) unwrapped identity mode when a
    /// large edit defers rewrapping (`err.is_none()`) or exceeds memory budgets (`err.is_some()`).
    fn degrade_or_defer_wrapped_edit(
        &mut self,
        changed_text: &Rope,
        err: Option<WrapBuildError>,
    ) {
        let old_tree = std::mem::replace(&mut self.lines, SumTree::new(&()));
        let old_bytes = std::mem::take(&mut self.tracked_wrap_bytes);
        if !old_tree.is_empty() || old_bytes > 0 {
            let dropped = DroppedWrapTree::new(old_tree, old_bytes);
            if self.defer_wrap_recompute {
                self.pending_dropped_trees.push(dropped);
            } else {
                drop(dropped);
            }
        }
        self.wrap_width = None;
        self.text = changed_text.clone();
        self.unwrapped_ready = true;
        self.unwrapped_longest_row.set(None);
        self.version = self.version.wrapping_add(1);
        if let Some(budget_err) = err {
            self.edit_wrap_budget_error = Some(budget_err);
            self.edit_wrap_deferred = false;
        } else {
            self.edit_wrap_deferred = true;
        }
    }

    fn precheck_edit_wrap_budget(&self, new_total_lines: usize) -> Result<(), WrapBuildError> {
        let est_base = estimate_base_wrap_bytes(new_total_lines).ok_or(
            WrapBuildError::MemoryBudgetExceeded {
                estimated_bytes: usize::MAX,
                budget_bytes: MAX_WRAP_TREE_BYTES,
            },
        )?;
        if est_base > MAX_WRAP_TREE_BYTES {
            return Err(WrapBuildError::MemoryBudgetExceeded {
                estimated_bytes: est_base,
                budget_bytes: MAX_WRAP_TREE_BYTES,
            });
        }
        if est_base > self.tracked_wrap_bytes {
            let delta = est_base - self.tracked_wrap_bytes;
            let next_ws = workspace_wrap_bytes().saturating_add(delta);
            if next_ws > MAX_WORKSPACE_WRAP_BYTES {
                return Err(WrapBuildError::MemoryBudgetExceeded {
                    estimated_bytes: next_ws,
                    budget_bytes: MAX_WORKSPACE_WRAP_BYTES,
                });
            }
        }
        Ok(())
    }

    /// Diagnostic/benchmark helper measuring one single line through the exact `wrap_line_item`
    /// platform-shaping path (`measured_wrap`), returning its wrapped visual row count.
    #[doc(hidden)]
    pub(crate) fn bench_wrap_single_line_measured(
        &mut self,
        line: &str,
        wrap_width: Pixels,
        cx: &mut App,
    ) -> usize {
        let prev_width = self.wrap_width;
        self.wrap_width = Some(wrap_width);
        let wrapping_indent = self.wrapping_indent;
        let mut rows = 0usize;
        self.with_wrap_line(Reuse::Nothing, cx, |_this, wrap_line| {
            let item = Self::wrap_line_item(Some(wrap_width), wrapping_indent, line, 0, wrap_line);
            rows = item.lines_len();
        });
        self.wrap_width = prev_width;
        rows
    }

    /// True when soft wrap is disabled and `lines` is intentionally empty,
    /// using O(1) identity row mapping backed directly by `text`.
    #[inline]
    pub(crate) fn is_identity(&self) -> bool {
        self.wrap_width.is_none() && self.lines.is_empty() && self.unwrapped_ready
    }

    #[inline]
    fn identity_line_item(len: usize) -> LineItem {
        LineItem {
            len,
            indent: 0,
            wrapped_lines: smallvec::smallvec![0..len],
            valid_widths: WidthRange::all(),
        }
    }

    /// Whether the text has been shaped once, which happens at the first layout.
    #[inline]
    pub(crate) fn is_prepared(&self) -> bool {
        self._initialized
    }

    #[inline]
    pub(crate) fn set_default_text(&mut self, text: &Rope) {
        self.text = text.clone();
        // Rows wrapped before the first layout (turning soft wrap on, say) were for the old text.
        // Kept, they would outlive it: the first layout of a shorter text replaces only as many
        // rows as the new text has, and its lines are then read past their end.
        if !self._initialized {
            let old_tree = std::mem::replace(&mut self.lines, SumTree::new(&()));
            drop(old_tree);
            if self.tracked_wrap_bytes > 0 {
                async_wrap::release_wrap_bytes(self.tracked_wrap_bytes);
                self.tracked_wrap_bytes = 0;
            }
            self.unwrapped_ready = false;
            self.unwrapped_longest_row.set(None);
            self.version = self.version.wrapping_add(1);
        } else if self.wrap_width.is_none() {
            if !self.lines.is_empty() {
                let old_tree = std::mem::replace(&mut self.lines, SumTree::new(&()));
                drop(old_tree);
            }
            if self.tracked_wrap_bytes > 0 {
                async_wrap::release_wrap_bytes(self.tracked_wrap_bytes);
                self.tracked_wrap_bytes = 0;
            }
            self.unwrapped_ready = true;
            self.unwrapped_longest_row.set(None);
            self.version = self.version.wrapping_add(1);
        }
    }

    /// Get reference to the rope text.
    #[inline]
    pub(crate) fn text(&self) -> &Rope {
        &self.text
    }

    /// Get the total number of lines including wrapped lines.
    #[inline]
    pub(crate) fn len(&self) -> usize {
        if self.is_identity() {
            self.text.lines_len()
        } else {
            self.lines.summary().wrap_rows
        }
    }

    /// A number that changes whenever the lines are wrapped again.
    #[inline]
    pub(crate) fn version(&self) -> usize {
        self.version
    }

    /// Get the total number of buffer lines.
    #[inline]
    pub(crate) fn lines_count(&self) -> usize {
        if self.is_identity() {
            self.text.lines_len()
        } else {
            self.lines.summary().buffer_rows
        }
    }

    /// Get the 0-based row index of the longest line (by byte length).
    #[inline]
    pub(crate) fn longest_row(&self) -> usize {
        if self.is_identity() {
            if let Some((row, _)) = self.unwrapped_longest_row.get() {
                return row;
            }
            let mut best_row = 0;
            let mut best_len = 0;
            for (row, (_, line)) in LinesFrom::new(&self.text, 0).enumerate() {
                if line.len() > best_len {
                    best_len = line.len();
                    best_row = row;
                }
            }
            self.unwrapped_longest_row.set(Some((best_row, best_len)));
            return best_row;
        }
        self.lines.summary().longest_row
    }

    /// Get the line item by buffer row index.
    #[inline]
    pub(crate) fn line(&self, row: usize) -> Option<Cow<'_, LineItem>> {
        if self.is_identity() {
            if row >= self.text.lines_len() {
                return None;
            }
            return Some(Cow::Owned(Self::identity_line_item(self.text.line_len(row))));
        }
        let mut cursor = self.lines.cursor::<BufferRows>(&());
        cursor.seek(&BufferRows(row), Bias::Right);
        cursor.item().map(Cow::Borrowed)
    }

    /// Iterate buffer lines in order.
    #[inline]
    pub(crate) fn iter_lines(&self) -> impl Iterator<Item = Cow<'_, LineItem>> {
        enum LinesIter<A, B> {
            Tree(A),
            Identity(B),
        }
        impl<'a, A, B> Iterator for LinesIter<A, B>
        where
            A: Iterator<Item = &'a LineItem>,
            B: Iterator<Item = (usize, Cow<'a, str>)>,
        {
            type Item = Cow<'a, LineItem>;
            fn next(&mut self) -> Option<Self::Item> {
                match self {
                    Self::Tree(iter) => iter.next().map(Cow::Borrowed),
                    Self::Identity(lines) => {
                        let (_, line) = lines.next()?;
                        Some(Cow::Owned(TextWrapper::identity_line_item(line.len())))
                    }
                }
            }
        }
        if self.is_identity() {
            LinesIter::Identity(LinesFrom::new(&self.text, 0))
        } else {
            LinesIter::Tree(self.lines.iter())
        }
    }

    /// First wrap row of buffer line `row`. Returns the total wrap row count if `row` is
    /// out of range.
    pub(crate) fn buffer_line_to_first_wrap_row(&self, row: usize) -> usize {
        if self.is_identity() {
            return row.min(self.text.lines_len());
        }
        let mut cursor = self.lines.cursor::<Dimensions<BufferRows, WrapRows>>(&());
        cursor.seek(&BufferRows(row), Bias::Right);
        cursor.start().1.0
    }

    /// Wrap row range of buffer line `row`.
    pub(crate) fn buffer_line_to_wrap_row_range(&self, row: usize) -> Range<usize> {
        if self.is_identity() {
            let count = self.text.lines_len();
            return if row < count {
                row..row + 1
            } else {
                count..count
            };
        }
        let mut cursor = self.lines.cursor::<Dimensions<BufferRows, WrapRows>>(&());
        cursor.seek(&BufferRows(row), Bias::Right);
        let start = cursor.start().1.0;
        let len = cursor.item().map(|l| l.lines_len()).unwrap_or(0);
        start..start + len
    }

    /// Buffer line containing wrap row `wrap_row`, clamped to the last line.
    pub(crate) fn wrap_row_to_buffer_line(&self, wrap_row: usize) -> usize {
        if self.is_identity() {
            return wrap_row.min(self.text.lines_len().saturating_sub(1));
        }
        let mut cursor = self.lines.cursor::<Dimensions<WrapRows, BufferRows>>(&());
        cursor.seek(&WrapRows(wrap_row), Bias::Right);
        match cursor.item() {
            Some(_) => cursor.start().1.0,
            None => self.lines_count().saturating_sub(1),
        }
    }

    pub(crate) fn wrap_width(&self) -> Option<Pixels> {
        self.wrap_width
    }

    pub(crate) fn font(&self) -> (&Font, Pixels) {
        (&self.font, self.font_size)
    }

    /// Build a `Send` snapshot for off-main-thread soft wrapping at `wrap_width`.
    ///
    /// Probes font metrics (monospace ASCII table + uniform CJK advances) once per font on the
    /// UI thread so the background pass needs zero platform shaping calls for normal lines.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_async_wrap(
        &mut self,
        text: &Rope,
        document_revision: u64,
        layout_version: u64,
        scale_bits: u32,
        wrap_width: Pixels,
        cx: &mut App,
    ) -> AsyncWrapSnapshot {
        let wrap_width = wrap_width.max(px(1.));
        let text_system = gpui::WindowTextSystem::new(cx.text_system().clone());
        let font = self.font.clone();
        let font_size = self.font_size;
        let tab_stop_px = tab_stop_width(&text_system, &font, font_size, self.tab_size);
        let layout = |sample: &str| {
            text_system.layout_line(
                sample,
                font_size,
                &[gpui::TextRun {
                    len: sample.len(),
                    font: font.clone(),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            )
        };
        let shaped = |sample: &str| expanded_width(&layout(sample), sample, tab_stop_px);
        let glyph_starts = |sample: &str| {
            let laid = layout(sample);
            let glyphs = laid.runs.iter().flat_map(|run| &run.glyphs);
            let mut starts: Vec<Pixels> = glyphs.map(|glyph| glyph.position.x).collect();
            starts.push(laid.width);
            starts
        };
        if self.monospace.is_none() {
            self.monospace = Some(MonospaceWidths::cached(
                &font,
                font_size,
                glyph_starts,
                shaped,
                cx,
            ));
        }
        let monospace = self.monospace.clone().flatten();
        let ascii_advance = monospace
            .as_ref()
            .map(|m| m.ascii_advance())
            .unwrap_or_else(|| f64::from(f32::from(shaped("0"))).max(1.0));
        let cjk = async_wrap::cached_cjk_advances(&font, font_size, scale_bits, glyph_starts, cx);

        let mut guarded_ranges: Vec<Range<usize>> =
            Vec::with_capacity(self.inline_metrics.len() + self.font_spans.len());
        guarded_ranges.extend(self.inline_metrics.iter().map(|(r, _)| r.clone()));
        guarded_ranges.extend(self.font_spans.iter().map(|s| s.range.clone()));
        guarded_ranges.sort_unstable_by_key(|r| (r.start, r.end));

        AsyncWrapSnapshot {
            total_lines: text.lines_len(),
            text: text.clone(),
            document_revision,
            layout_version,
            scale_bits,
            wrap_width,
            wrapping_indent: self.wrapping_indent,
            tab_stop: f64::from(f32::from(tab_stop_px)),
            monospace,
            ascii_advance,
            cjk,
            known_chars: self.char_widths.known_advances(),
            guarded_ranges,
        }
    }

    pub(crate) fn wrapping_indent(&self) -> WrappingIndent {
        self.wrapping_indent
    }

    /// Update wrapping indent without running a synchronous full-document rewrap.
    pub(crate) fn set_wrapping_indent_deferred(&mut self, wrapping_indent: WrappingIndent) -> bool {
        if wrapping_indent == self.wrapping_indent {
            return false;
        }
        self.wrapping_indent = wrapping_indent;
        self.width_measurements.borrow_mut().clear();
        true
    }

    /// Update font metadata without running a synchronous full-document rewrap. Returns `true`
    /// when the font changed and the caller must schedule an asynchronous rewrap.
    pub(crate) fn set_font_deferred(&mut self, font: Font, font_size: Pixels) -> bool {
        if self.font.eq(&font) && self.font_size == font_size {
            return false;
        }
        self.font = font;
        self.font_size = font_size;
        self.monospace = None;
        self.char_widths.clear();
        self.width_measurements.borrow_mut().clear();
        true
    }

    /// Update tab size without running a synchronous full-document rewrap. Returns `true` when
    /// the tab size changed and the caller must schedule an asynchronous rewrap.
    pub(crate) fn set_tab_size_deferred(&mut self, tab_size: usize) -> bool {
        if tab_size == self.tab_size {
            return false;
        }
        self.tab_size = tab_size;
        self.char_widths.clear();
        self.width_measurements.borrow_mut().clear();
        true
    }

    /// Time-budgeted UI-thread shaping for rare fallback rows collected in `built.fallback_rows`
    /// (emoji, RTL, combining marks, font spans, inlays). Oversized single lines (> 8 KiB) run
    /// through [`LongLineWrapCursor`] without flattening the full line and pause cleanly at
    /// `budget` so a UI frame is never stalled.
    pub(crate) fn step_precomputed_fallback(
        &mut self,
        text: &Rope,
        built: &mut PrecomputedWrap,
        budget: std::time::Duration,
        cx: &mut App,
    ) -> Result<(), WrapBuildError> {
        if built.active_long_line.is_none() && built.fallback_cursor >= built.fallback_rows.len() {
            return Ok(());
        }
        let prev_width = self.wrap_width;
        let prev_indent = self.wrapping_indent;
        self.wrap_width = Some(built.wrap_width);
        self.wrapping_indent = built.wrapping_indent;
        let wrap_width = built.wrap_width;
        let wrapping_indent = built.wrapping_indent;
        let max_row = text.lines_len().saturating_sub(1);
        let deadline = std::time::Instant::now() + budget;
        let text_system = gpui::WindowTextSystem::new(cx.text_system().clone());
        let font = self.font.clone();
        let font_size = self.font_size;
        let tab_stop_px = tab_stop_width(&text_system, &font, font_size, self.tab_size);
        let tab_stop_f64 = f64::from(f32::from(tab_stop_px));
        let monospace_ascii = self
            .monospace
            .as_ref()
            .and_then(|m| m.as_ref().map(|w| w.ascii_advance()));
        let cjk = {
            let layout = |sample: &str| {
                text_system.layout_line(
                    sample,
                    font_size,
                    &[gpui::TextRun {
                        len: sample.len(),
                        font: font.clone(),
                        color: gpui::black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                )
            };
            let glyph_starts = |sample: &str| {
                let laid = layout(sample);
                let mut starts: Vec<Pixels> = laid
                    .runs
                    .iter()
                    .flat_map(|run| &run.glyphs)
                    .map(|g| g.position.x)
                    .collect();
                starts.push(laid.width);
                starts
            };
            async_wrap::cached_cjk_advances(&font, font_size, built.scale_bits(), glyph_starts, cx)
        };

        let mut step_err: Option<WrapBuildError> = None;
        self.with_wrap_line(Reuse::Measurements, cx, |_this, wrap_line| {
            let mut measure_grapheme = |g: &str| -> f64 {
                let laid = text_system.layout_line(
                    g,
                    font_size,
                    &[gpui::TextRun {
                        len: g.len(),
                        font: font.clone(),
                        color: gpui::black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                f64::from(f32::from(laid.width)).max(0.0)
            };

            let mut stepped = 0usize;
            loop {
                if let Some(mut cursor) = built.active_long_line.take() {
                    let row = cursor.row;
                    if row > max_row {
                        built.fallback_cursor += 1;
                        continue;
                    }
                    let line_slice = text.slice_line(row);
                    match cursor.step(
                        line_slice,
                        wrap_width,
                        wrapping_indent,
                        tab_stop_f64,
                        monospace_ascii,
                        cjk,
                        &mut measure_grapheme,
                        Some(deadline),
                        None,
                    ) {
                        Ok(Some(item)) => {
                            let extra = item
                                .wrapped_lines
                                .len()
                                .saturating_sub(1)
                                .saturating_mul(async_wrap::EXTRA_WRAP_ROW_BYTES);
                            if let Err(err) = async_wrap::reserve_wrap_bytes(extra, built.tracked_bytes)
                            {
                                step_err = Some(err);
                                break;
                            }
                            built.tracked_bytes = built.tracked_bytes.saturating_add(extra);
                            built.resolved_fallbacks.push((row, item));
                            built.fallback_cursor += 1;
                            stepped += 1;
                        }
                        Ok(None) => {
                            built.active_long_line = Some(cursor);
                            break;
                        }
                        Err(err) => {
                            step_err = Some(err);
                            break;
                        }
                    }
                    if std::time::Instant::now() >= deadline {
                        break;
                    }
                    continue;
                }

                if built.fallback_cursor >= built.fallback_rows.len() {
                    break;
                }
                if stepped > 0 && std::time::Instant::now() >= deadline {
                    break;
                }
                let row = built.fallback_rows[built.fallback_cursor];
                if row > max_row {
                    built.fallback_cursor += 1;
                    continue;
                }
                let line_slice = text.slice_line(row);
                if line_slice.len() > async_wrap::MAX_FALLBACK_SHAPE_LINE_BYTES {
                    let remaining_budget =
                        MAX_WRAP_TREE_BYTES.saturating_sub(built.tracked_bytes);
                    built.active_long_line = Some(LongLineWrapCursor::new(
                        row,
                        line_slice.len(),
                        remaining_budget,
                    ));
                    continue;
                }
                let line_start = text.line_start_offset(row);
                let line_str: Cow<'_, str> = match line_slice.as_str() {
                    Some(s) => Cow::Borrowed(s),
                    None => Cow::Owned(line_slice.to_string()),
                };
                let item = Self::wrap_line_item(
                    Some(wrap_width),
                    wrapping_indent,
                    &line_str,
                    line_start,
                    wrap_line,
                );
                let extra = item
                    .wrapped_lines
                    .len()
                    .saturating_sub(1)
                    .saturating_mul(async_wrap::EXTRA_WRAP_ROW_BYTES);
                if let Err(err) = async_wrap::reserve_wrap_bytes(extra, built.tracked_bytes) {
                    step_err = Some(err);
                    break;
                }
                built.tracked_bytes = built.tracked_bytes.saturating_add(extra);
                built.resolved_fallbacks.push((row, item));
                built.fallback_cursor += 1;
                stepped += 1;
            }
        });

        self.wrap_width = prev_width;
        self.wrapping_indent = prev_indent;
        match step_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    /// Install a finalized `PrecomputedWrap` in strictly O(1) time (pointer swap only) and
    /// return the displaced tree so the caller can drop it on a background thread.
    pub(crate) fn install_precomputed_wrap(
        &mut self,
        text: &Rope,
        built: PrecomputedWrap,
    ) -> Option<DroppedWrapTree> {
        debug_assert!(
            built.is_ready(),
            "PrecomputedWrap must resolve and merge fallbacks off-thread before O(1) install"
        );
        let wrap_width = built.wrap_width;
        let wrapping_indent = built.wrapping_indent;
        let (new_tree, new_bytes) = built.take_tree_and_bytes();
        self.text = text.clone();
        self.wrap_width = Some(wrap_width);
        self.wrapping_indent = wrapping_indent;
        let old_tree = std::mem::replace(&mut self.lines, new_tree);
        let old_bytes = std::mem::replace(&mut self.tracked_wrap_bytes, new_bytes);
        self.unwrapped_ready = false;
        self.unwrapped_longest_row.set(None);
        self._initialized = true;
        self.version = self.version.wrapping_add(1);
        (!old_tree.is_empty() || old_bytes > 0).then(|| DroppedWrapTree::new(old_tree, old_bytes))
    }

    /// Extract the current wrap `SumTree` so callers (disable wrap, tab close, reload) can
    /// drop it off the UI thread while returning immediately to O(1) unwrapped identity mode.
    pub(crate) fn take_wrap_tree_for_drop(&mut self) -> Option<DroppedWrapTree> {
        self.wrap_width = None;
        let old_tree = std::mem::replace(&mut self.lines, SumTree::new(&()));
        let old_bytes = std::mem::take(&mut self.tracked_wrap_bytes);
        self.unwrapped_ready = true;
        self.unwrapped_longest_row.set(None);
        self.scratch.release_excess();
        self.char_widths.release_excess();
        self.width_measurements.borrow_mut().clear();
        self.version = self.version.wrapping_add(1);
        (!old_tree.is_empty() || old_bytes > 0).then(|| DroppedWrapTree::new(old_tree, old_bytes))
    }

    /// Wrap lines starting at `*next_row` up to `total_lines` within a strict wall-clock `budget`,
    /// building the `SumTree` incrementally in fixed batches and pausing inside oversized single
    /// lines via [`LongLineWrapCursor`]. Used for proportional-font non-blocking fallback.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn wrap_rows_budgeted_into(
        &mut self,
        text: &Rope,
        next_row: &mut usize,
        total_lines: usize,
        wrap_width: Pixels,
        budget: std::time::Duration,
        active_long_line: &mut Option<LongLineWrapCursor>,
        tree: &mut SumTree<LineItem>,
        batch: &mut Vec<LineItem>,
        reservation: &mut WrapBytesGuard,
        cx: &mut App,
    ) -> Result<(), WrapBuildError> {
        if active_long_line.is_none() && *next_row >= total_lines {
            return Ok(());
        }
        let prev_width = self.wrap_width;
        self.wrap_width = Some(wrap_width);
        let wrapping_indent = self.wrapping_indent;
        let deadline = std::time::Instant::now() + budget;
        let text_system = gpui::WindowTextSystem::new(cx.text_system().clone());
        let font = self.font.clone();
        let font_size = self.font_size;
        let tab_stop_f64 = f64::from(f32::from(tab_stop_width(
            &text_system,
            &font,
            font_size,
            self.tab_size,
        )));
        let max_row = text.lines_len().saturating_sub(1);
        let mut step_err: Option<WrapBuildError> = None;

        self.with_wrap_line(Reuse::Measurements, cx, |_this, wrap_line| {
            let mut measure_grapheme = |g: &str| -> f64 {
                let laid = text_system.layout_line(
                    g,
                    font_size,
                    &[gpui::TextRun {
                        len: g.len(),
                        font: font.clone(),
                        color: gpui::black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                f64::from(f32::from(laid.width)).max(0.0)
            };

            let mut stepped = 0usize;
            loop {
                if let Some(mut cursor) = active_long_line.take() {
                    let row = cursor.row;
                    let line_slice = text.slice_line(row.min(max_row));
                    match cursor.step(
                        line_slice,
                        wrap_width,
                        wrapping_indent,
                        tab_stop_f64,
                        None,
                        async_wrap::CjkAdvances::default(),
                        &mut measure_grapheme,
                        Some(deadline),
                        None,
                    ) {
                        Ok(Some(item)) => {
                            let extra = item
                                .wrapped_lines
                                .len()
                                .saturating_sub(1)
                                .saturating_mul(async_wrap::EXTRA_WRAP_ROW_BYTES);
                            if let Err(err) = reservation.reserve(extra) {
                                step_err = Some(err);
                                break;
                            }
                            batch.push(item);
                            if batch.len() >= async_wrap::TREE_BATCH_SIZE {
                                tree.extend(batch.drain(..), &());
                            }
                            *next_row = (*next_row).saturating_add(1);
                            stepped += 1;
                        }
                        Ok(None) => {
                            *active_long_line = Some(cursor);
                            break;
                        }
                        Err(err) => {
                            step_err = Some(err);
                            break;
                        }
                    }
                    if std::time::Instant::now() >= deadline {
                        break;
                    }
                    continue;
                }

                if *next_row >= total_lines {
                    break;
                }
                if stepped > 0 && std::time::Instant::now() >= deadline {
                    break;
                }
                let row = *next_row;
                if row > max_row {
                    *next_row = total_lines;
                    break;
                }
                let line_slice = text.slice_line(row);
                if line_slice.len() > async_wrap::MAX_FALLBACK_SHAPE_LINE_BYTES {
                    let remaining_budget = MAX_WRAP_TREE_BYTES.saturating_sub(reservation.bytes());
                    *active_long_line = Some(LongLineWrapCursor::new(
                        row,
                        line_slice.len(),
                        remaining_budget,
                    ));
                    continue;
                }
                let line_start = text.line_start_offset(row);
                let line_str: Cow<'_, str> = match line_slice.as_str() {
                    Some(s) => Cow::Borrowed(s),
                    None => Cow::Owned(line_slice.to_string()),
                };
                let item = Self::wrap_line_item(
                    Some(wrap_width),
                    wrapping_indent,
                    &line_str,
                    line_start,
                    wrap_line,
                );
                let extra = item
                    .wrapped_lines
                    .len()
                    .saturating_sub(1)
                    .saturating_mul(async_wrap::EXTRA_WRAP_ROW_BYTES);
                if let Err(err) = reservation.reserve(extra) {
                    step_err = Some(err);
                    break;
                }
                batch.push(item);
                if batch.len() >= async_wrap::TREE_BATCH_SIZE {
                    tree.extend(batch.drain(..), &());
                }
                *next_row += 1;
                stepped += 1;
            }
        });
        self.wrap_width = prev_width;
        match step_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    /// Finalize an incrementally built proportional-font [`PrecomputedWrap`].
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn precomputed_from_tree(
        document_revision: u64,
        layout_version: u64,
        scale_bits: u32,
        wrap_width: Pixels,
        wrapping_indent: WrappingIndent,
        mut tree: SumTree<LineItem>,
        mut batch: Vec<LineItem>,
        tracked_bytes: usize,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<PrecomputedWrap> {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            drop(batch);
            drop(tree);
            async_wrap::release_wrap_bytes(tracked_bytes);
            return None;
        }
        if !batch.is_empty() {
            tree.extend(batch.drain(..), &());
        }
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            drop(batch);
            drop(tree);
            async_wrap::release_wrap_bytes(tracked_bytes);
            return None;
        }
        let exact = async_wrap::tree_summary_estimated_bytes(tree.summary());
        let mut final_bytes = tracked_bytes;
        if exact < final_bytes {
            async_wrap::release_wrap_bytes(final_bytes - exact);
            final_bytes = exact;
        } else if exact > final_bytes {
            if async_wrap::reserve_wrap_bytes(exact - final_bytes, final_bytes).is_err() {
                drop(batch);
                drop(tree);
                async_wrap::release_wrap_bytes(final_bytes);
                return None;
            }
            final_bytes = exact;
        }
        Some(PrecomputedWrap {
            document_revision,
            layout_version,
            scale_bits,
            wrap_width,
            wrapping_indent,
            tree,
            fallback_rows: Vec::new(),
            fallback_cursor: 0,
            resolved_fallbacks: Vec::new(),
            active_long_line: None,
            tracked_bytes: final_bytes,
        })
    }

    /// Wrap the next whole-text update at `wrap_width`, leaving the current rows as they are.
    /// Ignored when the text is not wrapped.
    pub(crate) fn prepare_wrap_width(&mut self, wrap_width: Pixels) {
        if self.wrap_width.is_some() {
            self.wrap_width = Some(wrap_width);
        }
    }

    pub(crate) fn set_wrap_width(
        &mut self,
        wrap_width: Option<Pixels>,
        cx: &mut App,
    ) -> Option<DroppedWrapTree> {
        if wrap_width == self.wrap_width {
            return None;
        }

        let width_only = self.wrap_width.is_some() && wrap_width.is_some();
        self.wrap_width = wrap_width;
        let Some(width) = wrap_width else {
            // Transition true -> false: hand displaced tree back for off-thread drop.
            return self.take_wrap_tree_for_drop();
        };
        self.unwrapped_ready = false;
        self.unwrapped_longest_row.set(None);
        let text = self.text.clone();
        if !width_only {
            self.update_wrapped(&text, &(0..text.len()), &text, Reuse::Nothing, cx);
            return None;
        }
        if self.lines.summary().valid_widths.contains(width) {
            return None;
        }
        match self.stale_rows(width) {
            Some(stale_rows) => {
                let edits: Vec<(Range<usize>, Rope)> = stale_rows
                    .into_iter()
                    .map(|rows| {
                        let range =
                            text.line_start_offset(rows.start)..text.line_end_offset(rows.end - 1);
                        let new_text = Rope::from(text.slice(range.clone()));
                        (range, new_text)
                    })
                    .collect();
                self.update_wrapped_ranges(&text, &edits, Reuse::Measurements, cx);
            }
            None => self.update_wrapped(&text, &(0..text.len()), &text, Reuse::Widths, cx),
        }
        None
    }

    /// Runs of buffer rows whose breaks change at `wrap_width`, or `None` when there are so many
    /// that one pass over every line is cheaper than rewrapping each run.
    fn stale_rows(&self, wrap_width: Pixels) -> Option<Vec<Range<usize>>> {
        let limit = self.lines_count() / ROWS_PER_STALE_ROW;
        let mut runs: Vec<Range<usize>> = Vec::new();
        let mut stale_count = 0;
        let mut cursor = self
            .lines
            .filter::<_, BufferRows>(&(), |summary: &LineSummary| {
                !summary.valid_widths.contains(wrap_width)
            });
        cursor.next();
        while cursor.item().is_some() {
            stale_count += 1;
            if stale_count > limit {
                return None;
            }
            let row = cursor.start().0;
            match runs.last_mut() {
                Some(run) if run.end == row => run.end += 1,
                _ => runs.push(row..row + 1),
            }
            cursor.next();
        }
        Some(runs)
    }

    pub(crate) fn set_wrapping_indent(&mut self, wrapping_indent: WrappingIndent, cx: &mut App) -> bool {
        if wrapping_indent == self.wrapping_indent {
            return false;
        }

        self.wrapping_indent = wrapping_indent;
        self.update_all(&self.text.clone(), cx);
        true
    }

    /// Returns whether the tab size changed, and so the wrapping.
    pub(crate) fn set_tab_size(&mut self, tab_size: usize, cx: &mut App) -> bool {
        if tab_size == self.tab_size {
            return false;
        }

        self.tab_size = tab_size;
        self.char_widths.clear();
        self.update_all(&self.text.clone(), cx);
        true
    }

    #[cfg(test)]
    pub(super) fn set_fast_non_ascii(&mut self, enabled: bool) {
        self.fast_non_ascii = enabled;
    }

    pub(crate) fn set_font(&mut self, font: Font, font_size: Pixels, cx: &mut App) -> bool {
        if self.font.eq(&font) && self.font_size == font_size {
            return false;
        }

        self.font = font;
        self.font_size = font_size;
        self.monospace = None;
        self.char_widths.clear();
        self.update_all(&self.text.clone(), cx);
        true
    }

    pub(crate) fn prepare_if_need(&mut self, text: &Rope, cx: &mut App) -> bool {
        if self._initialized {
            return false;
        }
        self._initialized = true;
        // The first layout wraps `text` from scratch, whatever rows were made before it.
        self.lines = SumTree::new(&());
        self.text = text.clone();
        if self.wrap_width.is_none() {
            self.unwrapped_ready = true;
            self.unwrapped_longest_row.set(None);
            self.version = self.version.wrapping_add(1);
            return true;
        }
        self.update_all(text, cx);
        true
    }

    fn update_unwrapped_for_edits(
        &mut self,
        old_text: &Rope,
        changed_text: &Rope,
        edits: &[(Range<usize>, usize)],
    ) {
        if !self.lines.is_empty() {
            self.lines = SumTree::new(&());
        }
        if edits.len() == 1 {
            let (range, inserted_len) = &edits[0];
            self.update_unwrapped_longest_row(old_text, changed_text, range, *inserted_len);
        } else {
            self.unwrapped_longest_row.set(None);
        }
        self.text = changed_text.clone();
        self.unwrapped_ready = true;
        self.version = self.version.wrapping_add(1);
    }

    fn update_unwrapped_longest_row(
        &mut self,
        old_text: &Rope,
        changed_text: &Rope,
        range: &Range<usize>,
        inserted_len: usize,
    ) {
        let Some((mut best_row, mut best_len)) = self.unwrapped_longest_row.get() else {
            return;
        };
        let old_len = old_text.len();
        let old_start = range.start.min(old_len);
        let old_end = range.end.min(old_len);
        let old_start_row = old_text.offset_to_point(old_start).row;
        let old_end_row = old_text.offset_to_point(old_end).row;
        if best_row >= old_start_row && best_row <= old_end_row {
            // The previous longest line may have shrunk; recompute lazily if queried.
            self.unwrapped_longest_row.set(None);
            return;
        }
        let new_len = changed_text.len();
        let new_start = old_start.min(new_len);
        let new_end = (new_start + inserted_len).min(new_len);
        let new_start_row = changed_text.offset_to_point(new_start).row;
        let new_end_row = changed_text.offset_to_point(new_end).row;
        if old_end_row < best_row {
            let old_span = old_end_row - old_start_row;
            let new_span = new_end_row - new_start_row;
            best_row = best_row - old_span + new_span;
        }
        for row in new_start_row..=new_end_row {
            let line_len = changed_text.line_len(row);
            if line_len > best_len || (line_len == best_len && row < best_row) {
                best_len = line_len;
                best_row = row;
            }
        }
        self.unwrapped_longest_row.set(Some((best_row, best_len)));
    }

    /// Update the text wrapper and recalculate the wrapped lines.
    ///
    /// If the `text` is the same as the current text, do nothing.
    ///
    /// - `changed_text`: The text [`Rope`] that has changed.
    /// - `range`: The `selected_range` before change.
    /// - `new_text`: The inserted text.
    /// - `force`: Whether to force the update, if false, the update will be skipped if the text is the same.
    /// - `cx`: The application context.
    pub(crate) fn update(
        &mut self,
        changed_text: &Rope,
        range: &Range<usize>,
        new_text: &Rope,
        cx: &mut App,
    ) {
        self.update_wrapped(changed_text, range, new_text, Reuse::Nothing, cx);
    }

    /// Update the text wrapper for a sorted, disjoint batch of `(pre_edit_range, inserted_len)`
    /// edits in a single wrap setup and single `SumTree` pass.
    pub(crate) fn update_batch(
        &mut self,
        old_text: &Rope,
        changed_text: &Rope,
        edits: &[(Range<usize>, usize)],
        cx: &mut App,
    ) {
        if edits.is_empty() {
            return;
        }
        if self.wrap_width.is_none() {
            self.update_unwrapped_for_edits(old_text, changed_text, edits);
            return;
        }
        let buffer_line_count = self.lines_count();
        let old_len = old_text.len();
        let new_len = changed_text.len();
        let mut byte_delta: isize = 0;
        let mut row_splices: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(edits.len());

        for (range, inserted_len) in edits {
            let old_start_row = old_text
                .offset_to_point(range.start.min(old_len))
                .row
                .min(buffer_line_count.saturating_sub(1));
            let old_end_row = old_text
                .offset_to_point(range.end.min(old_len))
                .row
                .min(buffer_line_count.saturating_sub(1));
            let new_start = range.start.saturating_add_signed(byte_delta).min(new_len);
            let new_end = (new_start + *inserted_len).min(new_len);
            let new_start_row = changed_text.offset_to_point(new_start).row;
            let new_end_row = changed_text.offset_to_point(new_end).row;
            byte_delta += *inserted_len as isize - range.len() as isize;

            if let Some(last) = row_splices.last_mut()
                && (old_start_row <= last.1.saturating_add(1)
                    || new_start_row <= last.3.saturating_add(1))
            {
                last.1 = last.1.max(old_end_row);
                last.3 = last.3.max(new_end_row);
            } else {
                row_splices.push((old_start_row, old_end_row, new_start_row, new_end_row));
            }
        }

        let total_inserted_bytes: usize = edits.iter().map(|(_, len)| *len).sum();
        let total_rows_to_wrap: usize = row_splices
            .iter()
            .map(|&(_, _, ns, ne)| ne.saturating_sub(ns) + 1)
            .sum();
        if let Err(err) = self.precheck_edit_wrap_budget(changed_text.lines_len()) {
            self.degrade_or_defer_wrapped_edit(changed_text, Some(err));
            return;
        }
        if self.defer_wrap_recompute
            && (total_rows_to_wrap > async_wrap::MAX_SYNC_EDIT_WRAP_LINES
                || total_inserted_bytes > async_wrap::MAX_SYNC_EDIT_WRAP_BYTES)
        {
            self.degrade_or_defer_wrapped_edit(changed_text, None);
            return;
        }

        self.with_wrap_line(Reuse::Nothing, cx, |this, wrap_line| {
            this.splice_row_ranges(changed_text, &row_splices, wrap_line);
        });
    }

    fn update_wrapped(
        &mut self,
        changed_text: &Rope,
        range: &Range<usize>,
        new_text: &Rope,
        reuse: Reuse,
        cx: &mut App,
    ) {
        self.update_wrapped_ranges(
            changed_text,
            &[(range.clone(), new_text.clone())],
            reuse,
            cx,
        );
    }

    /// [`Self::update_wrapped`] for several disjoint edits in order, sharing one setup.
    fn update_wrapped_ranges(
        &mut self,
        changed_text: &Rope,
        edits: &[(Range<usize>, Rope)],
        reuse: Reuse,
        cx: &mut App,
    ) {
        if self.wrap_width.is_none() {
            let old_text = self.text.clone();
            let raw_edits: Vec<(Range<usize>, usize)> = edits
                .iter()
                .map(|(range, rope)| (range.clone(), rope.len()))
                .collect();
            self.update_unwrapped_for_edits(&old_text, changed_text, &raw_edits);
            return;
        }
        debug_assert!(reuse != Reuse::Widths || edits.len() == 1);
        self.with_wrap_line(reuse, cx, |this, wrap_line| {
            for (range, new_text) in edits {
                this.update_lines(
                    changed_text,
                    range,
                    new_text,
                    reuse == Reuse::Widths,
                    wrap_line,
                );
            }
        });
    }

    fn with_wrap_line<R>(
        &mut self,
        reuse: Reuse,
        cx: &mut App,
        f: impl FnOnce(&mut Self, &mut dyn FnMut(&str, Pixels, usize) -> MeasuredWrap) -> R,
    ) -> R {
        let mut line_wrapper = cx
            .text_system()
            .line_wrapper(self.font.clone(), self.font_size);
        let metrics = self.inline_metrics.clone();
        let spans = self.font_spans.clone();
        let measurements = self.width_measurements.clone();
        if reuse == Reuse::Nothing {
            measurements.borrow_mut().clear();
        }
        let text_system = gpui::WindowTextSystem::new(cx.text_system().clone());
        let font = self.font.clone();
        let font_size = self.font_size;
        let wrapping_indent = self.wrapping_indent;
        let tab_stop = tab_stop_width(&text_system, &font, font_size, self.tab_size);
        let layout = |text: &str| {
            text_system.layout_line(
                text,
                font_size,
                &[gpui::TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            )
        };
        let shaped = |text: &str| expanded_width(&layout(text), text, tab_stop);
        // `text` starts at buffer offset `start` and is drawn in `spans` where they cover it.
        let styled = |text: &str, start: usize, spans: &[FontSpan]| {
            let mut runs = Vec::with_capacity(spans.len() * 2 + 1);
            let mut offset = 0;
            let mut run = |len: usize, font: Font| {
                if len > 0 {
                    runs.push(gpui::TextRun {
                        len,
                        font,
                        color: gpui::black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
            };
            for span in spans {
                let from = span.range.start.saturating_sub(start).min(text.len());
                let to = span.range.end.saturating_sub(start).min(text.len());
                if from >= to || from < offset {
                    continue;
                }
                run(from - offset, font.clone());
                run(to - from, span.font(&font));
                offset = to;
            }
            run(text.len() - offset, font.clone());
            let layout = text_system.layout_line(text, font_size, &runs, None);
            expanded_width(&layout, text, tab_stop)
        };
        let cached = |text: &str| measurements.borrow_mut().measure(text, || shaped(text));
        let glyph_starts = |text: &str| {
            let layout = layout(text);
            let glyphs = layout.runs.iter().flat_map(|run| &run.glyphs);
            let mut starts: Vec<Pixels> = glyphs.map(|glyph| glyph.position.x).collect();
            starts.push(layout.width);
            starts
        };
        // Only wrapping measures text, so an unwrapped editor never pays for the detection.
        let monospace = if self.wrap_width.is_some() {
            if self.monospace.is_none() {
                self.monospace = Some(MonospaceWidths::cached(
                    &font,
                    font_size,
                    glyph_starts,
                    shaped,
                    cx,
                ));
            }
            self.monospace.clone().flatten()
        } else {
            None
        };
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut char_widths = std::mem::take(&mut self.char_widths);
        #[cfg(test)]
        let fast_non_ascii = self.fast_non_ascii;
        let mut wrap_line = |line_str: &str, wrap_width: Pixels, line_start: usize| {
            let mut fragments = Vec::new();
            let mut offset = 0;
            let mut inlays = Vec::new();
            let mut has_elements = false;
            // An inlay, whose range is empty, may sit at either end of the line.
            let first = metrics.partition_point(|(r, _)| r.end < line_start);
            for (range, width) in &metrics[first..] {
                if range.start > line_start + line_str.len() {
                    break;
                }
                if range.start < line_start || range.end > line_start + line_str.len() {
                    continue;
                }
                let range = range.start - line_start..range.end - line_start;
                if !line_str.is_char_boundary(range.start) || !line_str.is_char_boundary(range.end)
                {
                    continue;
                }
                if range.is_empty() {
                    inlays.push((range.start, *width));
                } else {
                    has_elements = true;
                }
                if offset < range.start {
                    fragments.push(LineFragment::text(&line_str[offset..range.start]));
                }
                fragments.push(LineFragment::element(*width, range.len()));
                offset = range.end;
            }
            if !has_elements {
                // A line drawn partly in another weight or style, or with inlays between its
                // characters, is measured as drawn. The shortcuts below, and the cache, know
                // only the wrapper's font and the text.
                let line_end = line_start + line_str.len();
                let first = spans.partition_point(|span| span.range.end <= line_start);
                let last = spans.partition_point(|span| span.range.start < line_end);
                let line_spans = &spans[first..last.max(first)];
                if (!line_spans.is_empty() || !inlays.is_empty()) && !line_str.is_empty() {
                    return measured_wrap_ranges(
                        line_str,
                        wrap_width,
                        wrapping_indent,
                        &mut scratch,
                        |range| {
                            // The text between two inlays is drawn as its own piece, with
                            // its own tab stops. An inlay at a wrap boundary starts the next
                            // row.
                            let mut width = px(0.);
                            let mut start = range.start;
                            for &(at, inlay_width) in &inlays {
                                if at < range.start {
                                    continue;
                                }
                                if at > range.end || (at == range.end && at < line_str.len()) {
                                    break;
                                }
                                if start < at {
                                    width += styled(
                                        &line_str[start..at],
                                        line_start + start,
                                        line_spans,
                                    );
                                    start = at;
                                }
                                width += inlay_width;
                            }
                            if start < range.end {
                                width += styled(
                                    &line_str[start..range.end],
                                    line_start + start,
                                    line_spans,
                                );
                            }
                            width
                        },
                    );
                }
                if let Some(monospace) = &monospace
                    && is_printable_ascii(line_str)
                {
                    return monospace_wrap(
                        line_str,
                        wrap_width,
                        wrapping_indent,
                        &mut scratch,
                        monospace,
                        cached,
                    );
                }
                #[cfg(test)]
                let fast = fast_non_ascii;
                #[cfg(not(test))]
                let fast = true;
                if fast
                    && let Some(monospace) = &monospace
                    && let Some(widths) = char_widths.line_widths(
                        line_str,
                        monospace,
                        tab_stop,
                        &mut |text: &str| shaped(text),
                        &mut |text: &str| glyph_starts(text),
                    )
                {
                    return fast_wrap(line_str, wrap_width, wrapping_indent, &mut scratch, &widths);
                }
                return measured_wrap(line_str, wrap_width, wrapping_indent, &mut scratch, cached);
            }
            if offset < line_str.len() {
                fragments.push(LineFragment::text(&line_str[offset..]));
            }
            // Inline element widths retain the original wrapper; no safe interval is inferred.
            MeasuredWrap::uncached(
                line_wrapper
                    .wrap_line(&fragments, wrap_width, gpui::IndentAdjustment::SameIndent)
                    .collect(),
            )
        };
        let result = f(self, &mut wrap_line);
        drop(wrap_line);
        scratch.release_excess();
        self.scratch = scratch;
        char_widths.release_excess();
        self.char_widths = char_widths;
        result
    }

    pub(crate) fn adjust_inline_metrics(&mut self, range: &Range<usize>, new_len: usize) {
        if self.inline_metrics.is_empty() {
            return;
        }
        let shift = new_len as isize - range.len() as isize;
        self.inline_metrics = self
            .inline_metrics
            .iter()
            .filter_map(|(token, width)| {
                if token.start < range.end && range.start < token.end {
                    return None;
                }
                let token = if token.start >= range.end {
                    token.start.checked_add_signed(shift)?..token.end.checked_add_signed(shift)?
                } else {
                    token.clone()
                };
                Some((token, *width))
            })
            .collect();
    }

    pub(crate) fn adjust_inline_metrics_batch(&mut self, edits: &[(Range<usize>, usize)]) {
        if self.inline_metrics.is_empty() || edits.is_empty() {
            return;
        }
        if edits.len() == 1 {
            self.adjust_inline_metrics(&edits[0].0, edits[0].1);
            return;
        }
        let prefix = crate::input::decorations::prefix_deltas(edits);
        self.inline_metrics = self
            .inline_metrics
            .iter()
            .filter_map(|(token, width)| {
                let ix = edits.partition_point(|(r, _)| r.end <= token.start);
                if let Some((r, _)) = edits.get(ix)
                    && r.start < token.end
                {
                    return None;
                }
                let shift = prefix[ix];
                let token =
                    token.start.checked_add_signed(shift)?..token.end.checked_add_signed(shift)?;
                Some((token, *width))
            })
            .collect();
    }

    pub(crate) fn set_inline_metrics(
        &mut self,
        metrics: Rc<[(Range<usize>, Pixels)]>,
        cx: &mut App,
    ) -> bool {
        if self.inline_metrics == metrics {
            return false;
        }
        // Only rows whose element geometry changed need another wrap pass.
        let mut affected = Vec::new();
        let (mut old, mut new) = (
            self.inline_metrics.iter().peekable(),
            metrics.iter().peekable(),
        );
        while old.peek().is_some() || new.peek().is_some() {
            match (old.peek(), new.peek()) {
                (Some(a), Some(b)) if a == b => {
                    old.next();
                    new.next();
                }
                (Some(a), Some(b)) if a.0.start <= b.0.start => {
                    affected.push(a.0.clone());
                    old.next();
                }
                (Some(_), Some(b)) | (None, Some(b)) => {
                    affected.push(b.0.clone());
                    new.next();
                }
                (Some(a), None) => {
                    affected.push(a.0.clone());
                    old.next();
                }
                (None, None) => break,
            }
        }
        self.inline_metrics = metrics;
        if self.wrap_width.is_none() {
            return true;
        }
        let text = self.text.clone();
        let mut rows: Vec<usize> = affected
            .iter()
            .map(|r| text.offset_to_point(r.start.min(text.len())).row)
            .collect();
        rows.sort_unstable();
        rows.dedup();
        let edits: Vec<(Range<usize>, Rope)> = rows
            .into_iter()
            .map(|row| {
                let range = text.line_start_offset(row)..text.line_end_offset(row);
                let new_text = Rope::from(text.slice(range.clone()));
                (range, new_text)
            })
            .collect();
        // The font is unchanged, so the cached plain widths stay valid.
        self.update_wrapped_ranges(&text, &edits, Reuse::Measurements, cx);
        true
    }

    /// Move the font spans over an edit of `range` into `new_len` bytes, the way text
    /// decorations move, so that only spans their owner changes need another wrap.
    pub(crate) fn adjust_font_spans(&mut self, range: &Range<usize>, new_len: usize) {
        if self.font_spans.is_empty() {
            return;
        }
        self.font_spans = self
            .font_spans
            .iter()
            .filter_map(|span| {
                let range =
                    crate::input::decorations::adjust_range_for_edit(&span.range, range, new_len);
                (!range.is_empty()).then(|| FontSpan {
                    range,
                    ..span.clone()
                })
            })
            .collect();
    }

    pub(crate) fn adjust_font_spans_batch(&mut self, edits: &[(Range<usize>, usize)]) {
        if self.font_spans.is_empty() || edits.is_empty() {
            return;
        }
        if edits.len() == 1 {
            self.adjust_font_spans(&edits[0].0, edits[0].1);
            return;
        }
        let prefix = crate::input::decorations::prefix_deltas(edits);
        self.font_spans = self
            .font_spans
            .iter()
            .filter_map(|span| {
                let range =
                    crate::input::decorations::adjust_range_for_edits(&span.range, edits, &prefix);
                (!range.is_empty()).then(|| FontSpan {
                    range,
                    ..span.clone()
                })
            })
            .collect();
    }

    /// Set the ranges drawn in another weight or style than the font, sorted and disjoint,
    /// and wrap again the lines whose spans changed.
    pub(crate) fn set_font_spans(&mut self, spans: Rc<[FontSpan]>, cx: &mut App) -> bool {
        if self.font_spans == spans {
            return false;
        }
        let old = std::mem::replace(&mut self.font_spans, spans);
        // Before the first layout there are no rows yet; that layout wraps with the spans.
        if !self._initialized || self.wrap_width.is_none() {
            return true;
        }
        // The spans in only one of the two lists are the ones that changed.
        let new = self.font_spans.clone();
        let (mut old, mut new) = (old.iter().peekable(), new.iter().peekable());
        let text = self.text.clone();
        let mut rows: Vec<Range<usize>> = Vec::new();
        loop {
            let changed = match (old.peek(), new.peek()) {
                (Some(a), Some(b)) if a == b => {
                    old.next();
                    new.next();
                    continue;
                }
                (Some(a), Some(b)) if a.range.start <= b.range.start => old.next(),
                (_, Some(_)) => new.next(),
                (Some(_), None) => old.next(),
                (None, None) => break,
            };
            let Some(span) = changed else { break };
            let start = text.offset_to_point(span.range.start.min(text.len())).row;
            let end = text.offset_to_point(span.range.end.min(text.len())).row + 1;
            rows.push(start..end);
        }
        rows.sort_unstable_by_key(|rows| rows.start);
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(rows.len());
        for row in rows {
            match merged.last_mut() {
                Some(last) if last.end >= row.start => last.end = last.end.max(row.end),
                _ => merged.push(row),
            }
        }
        let edits: Vec<(Range<usize>, Rope)> = merged
            .into_iter()
            .map(|rows| {
                let range = text.line_start_offset(rows.start)..text.line_end_offset(rows.end - 1);
                let new_text = Rope::from(text.slice(range.clone()));
                (range, new_text)
            })
            .collect();
        // The font is unchanged, so the cached plain widths stay valid.
        self.update_wrapped_ranges(&text, &edits, Reuse::Measurements, cx);
        true
    }

    /// Keep the existing synthetic edit tests independent of native glyph measurement.
    #[cfg(test)]
    fn _update<F>(
        &mut self,
        changed_text: &Rope,
        range: &Range<usize>,
        new_text: &Rope,
        wrap_line: &mut F,
    ) where
        F: FnMut(&str, Pixels, usize) -> Vec<gpui::Boundary>,
    {
        self.update_lines(
            changed_text,
            range,
            new_text,
            false,
            &mut |text, width, start| MeasuredWrap::uncached(wrap_line(text, width, start)),
        );
    }

    fn wrap_line_item<F>(
        wrap_width: Option<Pixels>,
        wrapping_indent: WrappingIndent,
        line_str: &str,
        line_start: usize,
        wrap_line: &mut F,
    ) -> LineItem
    where
        F: FnMut(&str, Pixels, usize) -> MeasuredWrap + ?Sized,
    {
        let mut wrapped_lines = SmallVec::<[Range<usize>; 1]>::new();
        let mut prev_boundary_ix = 0;
        let mut indent_chars = 0;
        let mut valid_widths = WidthRange::all();

        // If wrap_width is Pixels::MAX, skip wrapping to disable word wrap
        if let Some(wrap_width) = wrap_width {
            match wrapping_indent {
                WrappingIndent::Same => {
                    // Here only have wrapped line, if there is no wrap meet, the `line_wraps`
                    // result will empty.
                    let measured = wrap_line(line_str, wrap_width, line_start);
                    valid_widths.intersect(measured.valid_widths);
                    for boundary in measured.boundaries {
                        wrapped_lines.push(prev_boundary_ix..boundary.ix);
                        prev_boundary_ix = boundary.ix;
                        indent_chars = boundary.next_indent;
                    }
                }
                WrappingIndent::None => {
                    // The first visual line keeps the line's leading indentation, so it is
                    // wrapped as is.
                    let boundaries = wrap_line(line_str, wrap_width, line_start);
                    valid_widths.intersect(boundaries.valid_widths);
                    if let Some(first_ix) = boundaries.boundaries.first().map(|b| b.ix) {
                        wrapped_lines.push(prev_boundary_ix..first_ix);
                        prev_boundary_ix = first_ix;

                        let continuation =
                            wrap_line(&line_str[first_ix..], wrap_width, line_start + first_ix);
                        valid_widths.intersect(continuation.valid_widths);
                        for boundary in continuation.boundaries {
                            let ix = first_ix + boundary.ix;
                            wrapped_lines.push(prev_boundary_ix..ix);
                            prev_boundary_ix = ix;
                        }
                    }
                }
            }
        }

        // Rest of the line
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

    /// Splice several sorted, disjoint `(old_start_row, old_end_row, new_start_row, new_end_row)`
    /// edits into `self.lines` in a single forward `SumTree` pass.
    fn splice_row_ranges<F>(
        &mut self,
        changed_text: &Rope,
        row_splices: &[(usize, usize, usize, usize)],
        wrap_line: &mut F,
    ) where
        F: FnMut(&str, Pixels, usize) -> MeasuredWrap + ?Sized,
    {
        let wrap_width = self.wrap_width;
        let wrapping_indent = self.wrapping_indent;

        if self.lines.is_empty() {
            let last_row = changed_text.offset_to_point(changed_text.len()).row;
            let mut new_lines = Vec::with_capacity(last_row + 1);
            let mut lines = LinesFrom::new(changed_text, 0);
            for _ in 0..=last_row {
                let (line_start, line_str) = lines
                    .next()
                    .unwrap_or((changed_text.len(), Cow::Borrowed("")));
                new_lines.push(Self::wrap_line_item(
                    wrap_width,
                    wrapping_indent,
                    &line_str,
                    line_start,
                    wrap_line,
                ));
            }
            self.lines = SumTree::from_iter(new_lines, &());
        } else {
            let mut cursor = self.lines.cursor::<BufferRows>(&());
            let mut new_tree = SumTree::new(&());
            for &(old_start_row, old_end_row, new_start_row, new_end_row) in row_splices {
                new_tree.append(cursor.slice(&BufferRows(old_start_row), Bias::Right), &());
                cursor.seek_forward(&BufferRows(old_end_row + 1), Bias::Right);

                let mut new_lines =
                    Vec::with_capacity(new_end_row.saturating_sub(new_start_row) + 1);
                let mut lines = LinesFrom::new(changed_text, new_start_row);
                for _ in new_start_row..=new_end_row {
                    let (line_start, line_str) = lines
                        .next()
                        .unwrap_or((changed_text.len(), Cow::Borrowed("")));
                    new_lines.push(Self::wrap_line_item(
                        wrap_width,
                        wrapping_indent,
                        &line_str,
                        line_start,
                        wrap_line,
                    ));
                }
                new_tree.extend(new_lines, &());
            }
            new_tree.append(cursor.suffix(), &());
            drop(cursor);
            self.lines = new_tree;
        }

        self.text = changed_text.clone();
        self.version = self.version.wrapping_add(1);
        if let Err(err) = self.reconcile_tracked_wrap_bytes() {
            self.degrade_or_defer_wrapped_edit(changed_text, Some(err));
        }
    }

    /// Splice changed rows into the sole display map, retaining valid rows on full width passes.
    fn update_lines<F>(
        &mut self,
        changed_text: &Rope,
        range: &Range<usize>,
        new_text: &Rope,
        reuse_rows: bool,
        wrap_line: &mut F,
    ) where
        F: FnMut(&str, Pixels, usize) -> MeasuredWrap + ?Sized,
    {
        if self.wrap_width.is_none() {
            let old_text = self.text.clone();
            self.update_unwrapped_for_edits(&old_text, changed_text, &[(range.clone(), new_text.len())]);
            return;
        }
        // Remove the old changed lines.
        let buffer_line_count = self.lines_count();
        let start_row = self.text.offset_to_point(range.start).row;
        let start_row = start_row.min(buffer_line_count.saturating_sub(1));
        let end_row = self.text.offset_to_point(range.end).row;
        let end_row = end_row.min(buffer_line_count.saturating_sub(1));

        // To add the new lines.
        let new_start_row = changed_text.offset_to_point(range.start).row;
        let new_end_row = changed_text
            .offset_to_point(range.start + new_text.len())
            .row;
        let rows_to_wrap = new_end_row.saturating_sub(new_start_row) + 1;

        if let Err(err) = self.precheck_edit_wrap_budget(changed_text.lines_len()) {
            self.degrade_or_defer_wrapped_edit(changed_text, Some(err));
            return;
        }
        if self.defer_wrap_recompute
            && !reuse_rows
            && (rows_to_wrap > async_wrap::MAX_SYNC_EDIT_WRAP_LINES
                || new_text.len() > async_wrap::MAX_SYNC_EDIT_WRAP_BYTES)
        {
            self.degrade_or_defer_wrapped_edit(changed_text, None);
            return;
        }

        let mut new_lines = Vec::with_capacity(rows_to_wrap);
        let wrap_width = self.wrap_width;
        let wrapping_indent = self.wrapping_indent;
        let mut previous = self.lines.iter();
        debug_assert!(!reuse_rows || (new_start_row == 0 && range == &(0..self.text.len())));

        let mut lines = LinesFrom::new(changed_text, new_start_row);
        // line not contains `\n`.
        for _ in new_start_row..=new_end_row {
            let (line_start, line_str) = lines
                .next()
                .unwrap_or((changed_text.len(), Cow::Borrowed("")));
            if reuse_rows {
                if let Some(previous) = previous.next()
                    && wrap_width.is_some_and(|width| previous.valid_widths.contains(width))
                {
                    new_lines.push(previous.clone());
                    continue;
                }
            }
            new_lines.push(Self::wrap_line_item(
                wrap_width,
                wrapping_indent,
                &line_str,
                line_start,
                wrap_line,
            ));
        }

        drop(previous);
        if self.lines.is_empty() {
            self.lines = SumTree::from_iter(new_lines, &());
        } else {
            let mut cursor = self.lines.cursor::<BufferRows>(&());
            let mut new_tree = cursor.slice(&BufferRows(start_row), Bias::Right);
            // Skip the replaced rows
            cursor.seek_forward(&BufferRows(end_row + 1), Bias::Right);
            new_tree.extend(new_lines, &());
            // Untouched rows after the edit
            new_tree.append(cursor.suffix(), &());
            drop(cursor);
            self.lines = new_tree;
        }

        self.text = changed_text.clone();
        self.version = self.version.wrapping_add(1);
        if let Err(err) = self.reconcile_tracked_wrap_bytes() {
            self.degrade_or_defer_wrapped_edit(changed_text, Some(err));
        }
    }

    /// Update the text wrapper and recalculate the wrapped lines.
    ///
    /// If the `text` is the same as the current text, do nothing.
    fn update_all(&mut self, text: &Rope, cx: &mut App) {
        self.update(text, &(0..text.len()), &text, cx);
    }

    /// Return display point (with soft wrap) from the given byte offset in the text.
    ///
    /// Panics if the `offset` is out of bounds.
    pub(crate) fn offset_to_display_point(&self, offset: usize) -> WrapDisplayPoint {
        self.offset_to_display_point_with_affinity(offset, false)
    }

    /// Binary-search lookup of `local_offset` inside a monotonically ordered, contiguous
    /// `wrapped_lines` slice, matching the exact `line_end_affinity` semantics of linear scan.
    fn find_wrapped_row_for_local_offset(
        wrapped_lines: &[Range<usize>],
        wrapped_row: usize,
        local_offset: usize,
        line_end_affinity: bool,
    ) -> WrapDisplayPoint {
        let ix = if line_end_affinity {
            wrapped_lines.partition_point(|range| range.end < local_offset)
        } else {
            wrapped_lines.partition_point(|range| range.end <= local_offset)
        };
        if let Some(range) = wrapped_lines.get(ix)
            && (range.contains(&local_offset) || (line_end_affinity && local_offset == range.end))
        {
            return WrapDisplayPoint::new(
                wrapped_row + ix,
                ix,
                local_offset.saturating_sub(range.start),
            );
        }
        // Otherwise return the eof of the line.
        let last_range = wrapped_lines.last().unwrap_or(&(0..0));
        let last_ix = wrapped_lines.len().saturating_sub(1);
        WrapDisplayPoint::new(wrapped_row + last_ix, last_ix, last_range.len())
    }

    /// Like [`Self::offset_to_display_point`], but honours the caret's line-end affinity.
    ///
    /// A soft wrap boundary is one offset shared by two visual rows. Without affinity it always
    /// resolves to the start of the second row, which is wrong for a caret that is being drawn at
    /// the end of the first one -- vertical movement would then step from the row below the one
    /// the user can see.
    pub(crate) fn offset_to_display_point_with_affinity(
        &self,
        offset: usize,
        line_end_affinity: bool,
    ) -> WrapDisplayPoint {
        let row = self.text.offset_to_point(offset).row;
        let start = self.text.line_start_offset(row);
        if self.is_identity() {
            return WrapDisplayPoint::new(row, 0, offset.saturating_sub(start));
        }

        // Seek to buffer row
        let mut cursor = self.lines.cursor::<Dimensions<BufferRows, WrapRows>>(&());
        cursor.seek(&BufferRows(row), Bias::Right);
        let wrapped_row = cursor.start().1.0;
        let Some(line) = cursor.item() else {
            return WrapDisplayPoint::new(wrapped_row, 0, 0);
        };

        let local_offset = offset.saturating_sub(start);
        Self::find_wrapped_row_for_local_offset(
            &line.wrapped_lines,
            wrapped_row,
            local_offset,
            line_end_affinity,
        )
    }

    /// Return byte offset in the text from the given display point (with soft wrap).
    ///
    /// Panics if the `point.row` is out of bounds.
    pub(crate) fn display_point_to_offset(&self, point: WrapDisplayPoint) -> usize {
        if self.is_identity() {
            let count = self.text.lines_len();
            if point.row >= count {
                return self.text.len();
            }
            let line_start = self.text.line_start_offset(point.row);
            let line_len = self.text.line_len(point.row);
            return line_start + point.column.min(line_len);
        }
        // Seek to wrap row `point.row`
        let mut cursor = self.lines.cursor::<Dimensions<WrapRows, BufferRows>>(&());
        cursor.seek(&WrapRows(point.row), Bias::Right);
        let Some(line) = cursor.item() else {
            return self.text.len();
        };
        let wrapped_row = cursor.start().0.0;
        let row = cursor.start().1.0;

        let line_start = self.text.line_start_offset(row);
        let local_row = point.row.saturating_sub(wrapped_row);
        if let Some(range) = line.wrapped_lines.get(local_row) {
            line_start + (range.start + point.column).min(range.end)
        } else {
            // If not found, return the end of the line.
            line_start + line.len()
        }
    }

    pub(crate) fn display_point_to_point(&self, point: WrapDisplayPoint) -> TreeSitterPoint {
        let offset = self.display_point_to_offset(point);
        self.text.offset_to_point(offset)
    }

    pub(crate) fn point_to_display_point(&self, point: TreeSitterPoint) -> WrapDisplayPoint {
        let offset = self.text.point_to_offset(point);
        self.offset_to_display_point(offset)
    }
}

/// Lines of a rope from a row on, with their start offsets and without their `\n`.
///
/// Walks the rope's chunks once, where looking up every line from the root would descend the
/// tree twice per line. A line within one chunk is borrowed.
struct LinesFrom<'a> {
    chunks: ropey::iter::Chunks<'a>,
    /// Unread text of the current chunk.
    rest: &'a str,
    /// Start of a line continued from earlier chunks.
    pending: Option<String>,
    offset: usize,
    done: bool,
}

impl<'a> LinesFrom<'a> {
    fn new(text: &'a Rope, row: usize) -> Self {
        let offset = text.line_start_offset(row);
        let (mut chunks, chunk_start) = text.chunks_at(offset);
        let rest = chunks
            .next()
            .map_or("", |chunk| &chunk[offset - chunk_start..]);
        Self {
            chunks,
            rest,
            pending: None,
            offset,
            done: false,
        }
    }
}

impl<'a> Iterator for LinesFrom<'a> {
    type Item = (usize, Cow<'a, str>);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(newline) = self.rest.find('\n') {
                let piece = &self.rest[..newline];
                self.rest = &self.rest[newline + 1..];
                return Some(self.line(piece));
            }
            match self.chunks.next() {
                Some(chunk) => {
                    if !self.rest.is_empty() {
                        self.pending
                            .get_or_insert_with(String::new)
                            .push_str(self.rest);
                    }
                    self.rest = chunk;
                }
                // The text after the last `\n` is a line too, even when empty.
                None if !self.done => {
                    self.done = true;
                    let piece = std::mem::take(&mut self.rest);
                    return Some(self.line(piece));
                }
                None => return None,
            }
        }
    }
}

impl<'a> LinesFrom<'a> {
    fn line(&mut self, piece: &'a str) -> (usize, Cow<'a, str>) {
        let line = match self.pending.take() {
            Some(mut pending) => {
                pending.push_str(piece);
                Cow::Owned(pending)
            }
            None => Cow::Borrowed(piece),
        };
        let start = self.offset;
        self.offset += line.len() + 1;
        (start, line)
    }
}

/// A display point within the soft-wrapped text.
///
/// This represents a position in the text after soft-wrapping,
/// with an additional `local_row` field tracking the wrap line
/// within the original buffer line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WrapDisplayPoint {
    /// The 0-based soft wrapped row index in the text.
    pub row: usize,
    /// The 0-based row index in local line (include first line).
    ///
    /// This value only valid when return from [`TextWrapper::offset_to_display_point`], otherwise it will be ignored.
    pub local_row: usize,
    /// The 0-based column byte index in the display line (with soft wrap).
    pub column: usize,
}

impl WrapDisplayPoint {
    pub(crate) fn new(row: usize, local_row: usize, column: usize) -> Self {
        Self {
            row,
            local_row,
            column,
        }
    }
}

/// The layout info of a line with soft wrapped lines.
pub(crate) struct LineLayout {
    /// Total bytes length of this line (including any virtualized prefix/suffix rows).
    len: usize,
    /// Number of skipped visual sub-rows before `wrapped_lines[0]` (viewport virtualization).
    pub(crate) row_offset: usize,
    /// Total byte length covered by the skipped prefix rows before `wrapped_lines[0]`.
    pub(crate) byte_offset: usize,
    /// Number of skipped visual sub-rows after `wrapped_lines.last()`.
    pub(crate) suffix_rows: usize,
    /// The soft wrapped lines of this line (or only the near-viewport slice when virtualized).
    pub(crate) wrapped_lines: SmallVec<[InputLine; 1]>,
    /// Extra left offset applied to continuation wrapped lines, used to reserve the first line's
    /// indentation when [`WrappingIndent::Same`] is used.
    pub(crate) wrap_indent: Pixels,
    pub(crate) longest_width: Pixels,
    /// The edge this line's rows are aligned to.
    pub(crate) align: TextAlign,
    pub(crate) whitespace_indicators: Option<WhitespaceIndicators>,
    /// Whitespace indicators: (line_index, x_position, the tab's width, or `None` for a space)
    pub(crate) whitespace_chars: Vec<(usize, Pixels, Option<Pixels>)>,
    /// Whether any run of this line carries a background color, so [`Self::paint_background`]
    /// can skip the glyph walk for the common case of a line without highlights.
    has_background: bool,
}

impl LineLayout {
    pub(crate) fn new() -> Self {
        Self {
            len: 0,
            row_offset: 0,
            byte_offset: 0,
            suffix_rows: 0,
            longest_width: px(0.),
            align: TextAlign::Left,
            wrapped_lines: SmallVec::new(),
            wrap_indent: px(0.),
            whitespace_chars: Vec::new(),
            whitespace_indicators: None,
            has_background: false,
        }
    }

    /// Marks this layout as holding only `row_offset..row_offset + wrapped_lines.len()` of a
    /// much longer wrapped logical line while preserving full row count and byte length.
    pub(crate) fn with_virtual_window(
        mut self,
        row_offset: usize,
        byte_offset: usize,
        suffix_rows: usize,
        full_len: usize,
    ) -> Self {
        self.row_offset = row_offset;
        self.byte_offset = byte_offset;
        self.suffix_rows = suffix_rows;
        self.len = full_len;
        self
    }

    /// Total visual sub-rows occupied by this logical line (including virtualized prefix/suffix).
    #[inline]
    pub(crate) fn wrapped_row_count(&self) -> usize {
        self.row_offset + self.wrapped_lines.len() + self.suffix_rows
    }

    /// Record whether any run of this line carries a background color.
    pub(crate) fn with_background(mut self, has_background: bool) -> Self {
        self.has_background = has_background;
        self
    }

    /// Set the left offset reserved for continuation wrapped lines.
    pub(crate) fn wrap_indent(mut self, wrap_indent: Pixels) -> Self {
        self.wrap_indent = wrap_indent;
        self
    }

    /// The pixel indent applied to the given local visual line, relative to the line's
    /// leading text. Only continuation lines (global index > 0) are indented.
    #[inline]
    fn line_indent(&self, line_index: usize) -> Pixels {
        if self.row_offset + line_index == 0 {
            px(0.)
        } else {
            self.wrap_indent
        }
    }

    /// The edge a paragraph starts at: the right for one whose first strong
    /// character reads right to left (UAX #9, P2 and P3), else the left.
    pub(crate) fn start_align(&self) -> TextAlign {
        let direction = self
            .wrapped_lines
            .iter()
            .map(|row| unicode_bidi::get_base_direction(row.text.as_ref()))
            .find(|direction| *direction != unicode_bidi::Direction::Mixed);
        if direction == Some(unicode_bidi::Direction::Rtl) {
            TextAlign::Right
        } else {
            TextAlign::Left
        }
    }

    /// Where the given visual line starts, from the left of a text area
    /// `content_width` wide: its indent and its alignment.
    ///
    /// Each visual line is aligned on its own, by its own width, as it is
    /// painted, so the caret, a selection and a click land where it is drawn.
    pub(crate) fn row_x(&self, line_index: usize, content_width: Pixels) -> Pixels {
        let indent = self.line_indent(line_index);
        let width = self
            .wrapped_lines
            .get(line_index)
            .map_or(px(0.), |line| line.width);
        indent
            + match self.align {
                TextAlign::Left => px(0.),
                TextAlign::Center => (content_width - width).half().max(px(0.)),
                TextAlign::Right => (content_width - width).max(px(0.)),
            }
    }

    pub(crate) fn lines(mut self, wrapped_lines: SmallVec<[ShapedLine; 1]>) -> Self {
        self.set_wrapped_lines(wrapped_lines);
        self
    }

    pub(crate) fn set_wrapped_lines(&mut self, wrapped_lines: SmallVec<[ShapedLine; 1]>) {
        self.len = wrapped_lines.iter().map(|l| l.len).sum();
        let width = wrapped_lines
            .iter()
            .map(|l| l.width)
            .max()
            .unwrap_or_default();
        self.longest_width = width;
        self.wrapped_lines = wrapped_lines.into_iter().map(InputLine::from).collect();
    }

    pub(crate) fn inline_lines(mut self, lines: SmallVec<[InputLine; 1]>) -> Self {
        self.len = lines.iter().map(|line| line.len).sum();
        self.longest_width = lines
            .iter()
            .map(|line| line.width)
            .max()
            .unwrap_or_default();
        self.wrapped_lines = lines;
        self
    }

    pub(crate) fn with_whitespaces(mut self, indicators: Option<WhitespaceIndicators>) -> Self {
        self.whitespace_indicators = indicators;
        let Some(indicators) = self.whitespace_indicators.as_ref() else {
            return self;
        };

        let space_indicator_offset = indicators.space.width.half();

        for (line_index, wrapped_line) in self.wrapped_lines.iter().enumerate() {
            // A windowed long line only indicates whitespace it painted.
            let ranges = if wrapped_line.is_windowed() {
                wrapped_line.shaped_ranges()
            } else {
                vec![0..wrapped_line.text.len()]
            };
            let chars = ranges.into_iter().flat_map(|range| {
                wrapped_line.text[range.clone()]
                    .char_indices()
                    .map(move |(ix, c)| (range.start + ix, c))
            });
            for (relative_offset, c) in chars {
                if matches!(c, ' ' | '\t') {
                    let is_tab = c == '\t';
                    let (start_x, end_x) = wrapped_line
                        .x_range_for_chars(relative_offset..relative_offset + c.len_utf8());
                    // Center the indicator in the actual character's space
                    let x_position = if c == ' ' {
                        (start_x + end_x).half() - space_indicator_offset
                    } else {
                        start_x
                    };

                    self.whitespace_chars.push((
                        line_index,
                        x_position,
                        is_tab.then_some(end_x - start_x),
                    ));
                }
            }
        }
        self
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Get the position (x, y) for the given index in this line layout.
    ///
    /// - The `offset` is a local byte index in this line layout.
    /// - When `line_end_affinity` is true, an offset at a soft wrap boundary is placed at
    ///   the end of the current visual line rather than the start of the next one.
    /// - The return value is relative to the top-left corner of this line layout, start from (0, 0)
    pub(crate) fn position_for_index(
        &self,
        offset: usize,
        last_layout: &LastLayout,
        line_end_affinity: bool,
    ) -> Option<Point<Pixels>> {
        if offset < self.byte_offset {
            return None;
        }
        let mut acc_len = self.byte_offset;
        let mut offset_y = self.row_offset * last_layout.line_height;

        for (i, line) in self.wrapped_lines.iter().enumerate() {
            let is_last = self.suffix_rows == 0 && i + 1 == self.wrapped_lines.len();

            let matches = if line.len == 0 {
                // Empty visual lines still own their boundary offset.
                offset == acc_len
            } else if is_last || line_end_affinity {
                // Inclusive: cursor can sit at end of this visual line.
                offset >= acc_len && offset <= acc_len + line.len
            } else {
                // Exclusive: boundary offset belongs to the next visual line.
                offset >= acc_len && offset < acc_len + line.len
            };

            if matches {
                let x = line.x_for_index(offset.saturating_sub(acc_len))
                    + self.row_x(i, last_layout.content_width);
                return Some(point(x, offset_y));
            }

            // Always advance by actual line length. The last line gets +1 so the
            // cursor can be placed after the final character.
            acc_len += if is_last { line.len + 1 } else { line.len };
            offset_y += last_layout.line_height;
        }

        None
    }

    /// Get the closest index for the given x in this line layout.
    ///
    /// This ignores y, so it only makes sense for a layout that is known to occupy a single
    /// visual line. Wrapped layouts must use [`Self::closest_index_for_position`], which also
    /// reports the caret affinity that a wrap boundary needs.
    pub(crate) fn closest_index_for_x(&self, x: Pixels, last_layout: &LastLayout) -> usize {
        let mut acc_len = self.byte_offset;

        for (i, line) in self.wrapped_lines.iter().enumerate() {
            let x = x - self.row_x(i, last_layout.content_width);
            if x <= line.width {
                return acc_len + line.closest_index_for_x(x);
            }
            acc_len += line.len;
        }

        acc_len
    }

    /// Resolve `pos` to the wrapped sub-line under it.
    ///
    /// Returns the sub-line index, the byte offset that sub-line starts at within this line
    /// layout, and `pos.x` translated into that sub-line's own coordinate space.
    fn wrapped_line_at(
        &self,
        pos: Point<Pixels>,
        last_layout: &LastLayout,
    ) -> Option<(usize, usize, Pixels)> {
        let mut offset = self.byte_offset;
        let mut line_top = self.row_offset * last_layout.line_height;

        for (i, line) in self.wrapped_lines.iter().enumerate() {
            let line_bottom = line_top + last_layout.line_height;
            if pos.y >= line_top && pos.y < line_bottom {
                return Some((i, offset, pos.x - self.row_x(i, last_layout.content_width)));
            }

            offset += line.len;
            line_top = line_bottom;
        }

        None
    }

    /// Get the index for the given position (x, y) in this line layout.
    ///
    /// The `pos` is relative to the top-left corner of this line layout, start from (0, 0).
    ///
    /// Returns a local byte index in this line layout (start from 0) together with the caret
    /// affinity to use for it: `true` when the index landed on the wrap boundary of a non-final
    /// sub-line. That boundary offset is shared by the end of one visual line and the start of
    /// the next, so the affinity is what tells [`Self::position_for_index`] which of the two the
    /// caret belongs to. Without it a click past the last glyph of a wrapped line would put a
    /// visible caret on the following line.
    pub(crate) fn closest_index_for_position(
        &self,
        pos: Point<Pixels>,
        last_layout: &LastLayout,
    ) -> Option<(usize, bool)> {
        let (i, offset, x) = self.wrapped_line_at(pos, last_layout)?;
        let line = &self.wrapped_lines[i];
        let ix = line.closest_index_for_x(x);
        let line_end_affinity =
            (self.suffix_rows > 0 || i + 1 < self.wrapped_lines.len()) && ix == line.len;

        Some((offset + ix, line_end_affinity))
    }

    /// How many columns the given position sits past the end of the line under it.
    ///
    /// Past the end of a line there is no glyph to hit-test against, so a position out
    /// there resolves to the line end and loses how far right it really was. The extra
    /// distance is reported here in whole spaces, letting a columnar selection keep its
    /// width over a short row. Only the final visual line of a wrapped layout has that
    /// trailing space; a continuation line ends at a wrap boundary, where the next glyph
    /// merely lives on the following row.
    ///
    /// The `pos` is relative to the top-left corner of this line layout, start from (0, 0).
    pub(crate) fn columns_past_line_end(
        &self,
        pos: Point<Pixels>,
        last_layout: &LastLayout,
    ) -> usize {
        let Some((i, _, x)) = self.wrapped_line_at(pos, last_layout) else {
            return 0;
        };

        if self.suffix_rows > 0 || i + 1 < self.wrapped_lines.len() || last_layout.space_width <= px(0.) {
            return 0;
        }

        let past_end = x - self.wrapped_lines[i].width;
        if past_end <= px(0.) {
            return 0;
        }

        (past_end / last_layout.space_width).round() as usize
    }

    pub(crate) fn index_for_position(
        &self,
        pos: Point<Pixels>,
        last_layout: &LastLayout,
    ) -> Option<usize> {
        let (i, offset, x) = self.wrapped_line_at(pos, last_layout)?;

        Some(offset + self.wrapped_lines[i].index_for_x(x)?)
    }

    pub(crate) fn size(&self, line_height: Pixels) -> Size<Pixels> {
        let width = self
            .wrapped_lines
            .iter()
            .enumerate()
            .map(|(ix, line)| line.width + self.line_indent(ix))
            .max()
            .unwrap_or(self.longest_width);
        size(width, self.wrapped_row_count() * line_height)
    }

    /// Paint only the glyph background quads of this line.
    ///
    /// gpui's [`ShapedLine::paint`] does not draw backgrounds, so every line painted with
    /// [`Self::paint`] needs this called first, with the same origin and content width.
    pub(crate) fn paint_background(
        &self,
        pos: Point<Pixels>,
        line_height: Pixels,
        content_width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Painting a background walks every glyph and pushes a scene layer, so skip the
        // whole pass for lines that have no background color to paint.
        if !self.has_background {
            return;
        }

        for (ix, line) in self.wrapped_lines.iter().enumerate() {
            _ = line.paint_background(
                pos + point(
                    self.row_x(ix, content_width),
                    (self.row_offset + ix) * line_height,
                ),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    pub(crate) fn paint(
        &self,
        pos: Point<Pixels>,
        line_height: Pixels,
        content_width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (ix, line) in self.wrapped_lines.iter().enumerate() {
            _ = line.paint(
                pos + point(
                    self.row_x(ix, content_width),
                    (self.row_offset + ix) * line_height,
                ),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }

        // Paint whitespace indicators
        if let Some(indicators) = self.whitespace_indicators.as_ref() {
            for (line_index, x_position, tab_width) in &self.whitespace_chars {
                let origin = point(
                    pos.x + *x_position + self.row_x(*line_index, content_width),
                    pos.y + (self.row_offset + *line_index) as f32 * line_height,
                );

                match tab_width {
                    Some(tab_width) => {
                        let tab_cell = ContentMask {
                            bounds: Bounds::new(origin, size(*tab_width, line_height)),
                        };
                        window.with_content_mask(Some(tab_cell), |window| {
                            _ = indicators.tab.paint(
                                origin,
                                line_height,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        });
                    }
                    None => {
                        _ = indicators.space.paint(
                            origin,
                            line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[cfg(target_os = "linux")]
    use gpui::TestAppContext;
    use gpui::{Boundary, FontFeatures, FontStyle, FontWeight, px};

    #[cfg(target_os = "linux")]
    fn shaped_width(text: &str, font: &Font, font_size: Pixels, cx: &App) -> Pixels {
        gpui::WindowTextSystem::new(cx.text_system().clone())
            .layout_line(
                text,
                font_size,
                &[gpui::TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            )
            .width
    }

    // Linux exposes its native text engine without creating a desktop window.
    // macOS platform creation requires the main thread, and Windows headless
    // mode uses NoopTextSystem rather than native shaping.
    #[cfg(target_os = "linux")]
    fn shaping_test_context() -> TestAppContext {
        let platform = gpui_platform::current_platform(true);
        TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            platform.text_system(),
        )
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn production_wrap_keeps_shaped_cjk_latin_boundary_during_edits() {
        let cx = shaping_test_context();
        cx.update(|cx| {
            let font = test_font();
            let font_size = px(14.);
            let prefix = "abcd的";
            let width = shaped_width(prefix, &font, font_size, cx);
            assert!(shaped_width("abcd的s", &font, font_size, cx) > width);
            let mut wrapper = TextWrapper::new(font.clone(), font_size, Some(width));
            let mut previous = Rope::new();

            for value in ["abcd的", "abcd的s", "abcd的ss", "abcd的s", "abcd的"] {
                let text = Rope::from(value);
                let start = previous.len().min(text.len());
                let inserted = Rope::from(text.slice(start..).to_string());
                wrapper.update(&text, &(start..previous.len()), &inserted, cx);
                let expected = if value.ends_with('s') {
                    vec![0..prefix.len(), prefix.len()..value.len()]
                } else {
                    vec![0..prefix.len()]
                };
                assert_eq!(wrapper.line(0).unwrap().wrapped_lines.as_slice(), expected);
                for range in &wrapper.line(0).unwrap().wrapped_lines {
                    assert!(shaped_width(&value[range.clone()], &font, font_size, cx) <= width);
                }
                assert_eq!(
                    wrapper.offset_to_display_point(value.len()).row,
                    usize::from(value.ends_with('s'))
                );
                previous = text;
            }
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn production_wrap_preserves_words_and_complete_graphemes() {
        let cx = shaping_test_context();
        cx.update(|cx| {
            let font = test_font();
            let font_size = px(14.);
            for (value, prefix) in [("hello world", "hello "), ("a👩‍💻b", "a👩‍💻")] {
                // Either complete row must fit even when the native font makes
                // the second word wider than the first word and its space.
                let width = shaped_width(prefix, &font, font_size, cx).max(shaped_width(
                    &value[prefix.len()..],
                    &font,
                    font_size,
                    cx,
                ));
                assert!(shaped_width(value, &font, font_size, cx) > width);
                let text = Rope::from(value);
                let mut wrapper = TextWrapper::new(font.clone(), font_size, Some(width));
                wrapper.update(&text, &(0..0), &text, cx);
                assert_eq!(
                    wrapper.line(0).unwrap().wrapped_lines.as_slice(),
                    [0..prefix.len(), prefix.len()..value.len()]
                );
                for range in &wrapper.line(0).unwrap().wrapped_lines {
                    assert!(shaped_width(&value[range.clone()], &font, font_size, cx) <= width);
                }
            }
        });
    }

    #[test]
    fn measured_wrap_keeps_cjk_latin_boundary_stable_during_edits() {
        let measure = |text: &str| {
            px(text
                .chars()
                .map(|c| if c.is_ascii() { 1. } else { 2. })
                .sum())
        };
        let mut wrapper = TextWrapper::new(gpui::font("Arial"), px(14.), Some(px(6.)));
        let mut previous = Rope::new();
        for value in ["abcd的", "abcd的s", "abcd的ss", "abcd的s", "abcd的"] {
            let text = Rope::from(value);
            let start = previous.len().min(text.len());
            let inserted = Rope::from(text.slice(start..).to_string());
            wrapper._update(
                &text,
                &(start..previous.len()),
                &inserted,
                &mut |line, width, _| {
                    measured_wrap_boundaries(line, width, WrappingIndent::None, measure)
                },
            );
            let expected = if value.ends_with('s') {
                vec![0..7, 7..value.len()]
            } else {
                vec![0..7]
            };
            assert_eq!(wrapper.line(0).unwrap().wrapped_lines.as_slice(), expected);
            let cursor = wrapper.offset_to_display_point(value.len());
            assert_eq!(cursor.row, usize::from(value.ends_with('s')));
            previous = text;
        }
    }

    #[test]
    fn measured_wrap_preserves_words_graphemes_and_indentation() {
        let wrap = |text: &str, width, indent| {
            measured_wrap_boundaries(text, px(width), indent, |s| {
                px(s.graphemes(true).count() as f32)
            })
            .into_iter()
            .map(|b| b.ix)
            .collect::<Vec<_>>()
        };
        assert_eq!(wrap("hello world", 8., WrappingIndent::None), vec![6]);
        assert_eq!(wrap("a👩‍💻b", 2., WrappingIndent::None), vec!["a👩‍💻".len()]);
        assert_eq!(wrap("  abcdefgh", 5., WrappingIndent::Same), vec![5, 8]);
        assert_eq!(wrap("  abcdefgh", 5., WrappingIndent::None), vec![2, 7]);
        assert!(wrap("", 0., WrappingIndent::None).is_empty());
        assert_eq!(wrap("abc", 0., WrappingIndent::None), vec![1, 2]);
        // Closing punctuation stays with the preceding Chinese character.
        assert_eq!(wrap("你好，世界", 2., WrappingIndent::None), vec![3, 9]);
    }

    #[test]
    fn rope_lines_walk_matches_line_lookups() {
        let long = "x".repeat(5000);
        let texts = [
            String::new(),
            "\n".into(),
            "a\n\nb".into(),
            "Hello, 世界!\r\nsecond\nthird\n".into(),
            format!("{long}\n{long}é{long}\n\n中{long}"),
            format!("{long}\n").repeat(40),
        ];
        for text in texts {
            let rope = Rope::from(text.as_str());
            for row in 0..rope.lines_len() {
                let walked: Vec<(usize, String)> = LinesFrom::new(&rope, row)
                    .map(|(start, line)| (start, line.into_owned()))
                    .collect();
                let looked_up: Vec<(usize, String)> = (row..rope.lines_len())
                    .map(|row| {
                        (
                            rope.line_start_offset(row),
                            rope.slice_line(row).to_string(),
                        )
                    })
                    .collect();
                assert_eq!(walked, looked_up, "{text:?} from row {row}");
            }
        }
    }

    #[test]
    fn test_update() {
        let font = gpui::Font {
            family: "Arial".into(),
            weight: FontWeight::default(),
            style: FontStyle::Normal,
            features: FontFeatures::default(),
            fallbacks: None,
        };

        let mut wrapper = TextWrapper::new(font, px(14.), None);
        let mut text = Rope::from(
            "Hello, 世界!\r\nThis is second line.\nThis is third line.\n这里是第 4 行。",
        );

        fn fake_wrap_line(_line: &str, _wrap_width: Pixels, _: usize) -> Vec<Boundary> {
            vec![]
        }

        #[track_caller]
        fn assert_wrapper_lines(text: &Rope, wrapper: &TextWrapper, expected_lines: &[&[&str]]) {
            let mut actual_lines = vec![];
            let mut offset = 0;
            for line in wrapper.iter_lines() {
                actual_lines.push(
                    line.wrapped_lines
                        .iter()
                        .map(|range| text.slice(offset + range.start..offset + range.end))
                        .collect::<Vec<_>>(),
                );
                // +1 \n
                offset += line.len() + 1;
            }
            assert_eq!(actual_lines, expected_lines);
        }

        wrapper._update(&text, &(0..text.len()), &text, &mut fake_wrap_line);
        assert_eq!(wrapper.lines_count(), 4);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["Hello, 世界!\r"],
                &["This is second line."],
                &["This is third line."],
                &["这里是第 4 行。"],
            ],
        );

        // Add a new text to end
        let range = text.len()..text.len();
        let new_text = "New text";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "Hello, 世界!\r\nThis is second line.\nThis is third line.\n这里是第 4 行。New text"
        );
        assert_eq!(wrapper.lines_count(), 4);
        assert_eq!(wrapper.lines_count(), 4);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["Hello, 世界!\r"],
                &["This is second line."],
                &["This is third line."],
                &["这里是第 4 行。New text"],
            ],
        );

        // Replace first line `Hello` to `AAA`
        let range = 0..5;
        let new_text = "AAA";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "AAA, 世界!\r\nThis is second line.\nThis is third line.\n这里是第 4 行。New text"
        );
        assert_eq!(wrapper.lines_count(), 4);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["AAA, 世界!\r"],
                &["This is second line."],
                &["This is third line."],
                &["这里是第 4 行。New text"],
            ],
        );

        // Remove the second line
        let start_offset = text.line_start_offset(1);
        let end_offset = text.line_end_offset(1);
        let range = start_offset..end_offset + 1;
        text.replace(range.clone(), "");
        wrapper._update(&text, &range, &Rope::from(""), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "AAA, 世界!\r\nThis is third line.\n这里是第 4 行。New text"
        );
        assert_eq!(wrapper.lines_count(), 3);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["AAA, 世界!\r"],
                &["This is third line."],
                &["这里是第 4 行。New text"],
            ],
        );

        // Replace the first 2 lines to "This is a new line."
        let range = text.line_start_offset(0)..text.line_end_offset(1) + 1;
        let new_text = "This is a new line.\nThis is new line 2.\n";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "This is a new line.\nThis is new line 2.\n这里是第 4 行。New text"
        );
        assert_eq!(wrapper.lines_count(), 3);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["This is a new line."],
                &["This is new line 2."],
                &["这里是第 4 行。New text"],
            ],
        );

        // Add a new line at the end
        let range = text.len()..text.len();
        let new_text = "\nThis is a new line at the end.";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "This is a new line.\nThis is new line 2.\n这里是第 4 行。New text\nThis is a new line at the end."
        );
        assert_eq!(wrapper.lines_count(), 4);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["This is a new line."],
                &["This is new line 2."],
                &["这里是第 4 行。New text"],
                &["This is a new line at the end."],
            ],
        );

        // Add a new line at the beginning
        let range = 0..0;
        let new_text = "This is a new line at the beginning.\n";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "This is a new line at the beginning.\nThis is a new line.\nThis is new line 2.\n这里是第 4 行。New text\nThis is a new line at the end."
        );
        assert_eq!(wrapper.lines_count(), 5);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["This is a new line at the beginning."],
                &["This is a new line."],
                &["This is new line 2."],
                &["这里是第 4 行。New text"],
                &["This is a new line at the end."],
            ],
        );

        // Remove all to at least one line in `lines`.
        let range = 0..text.len();
        let new_text = "";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(text.to_string(), "");
        assert_eq!(wrapper.lines_count(), 1);
        assert_eq!(wrapper.line(0).unwrap().wrapped_lines.as_slice(), [0..0]);

        // Test update_all
        let range = 0..text.len();
        let new_text = "This is a full text.\nThis is a second line.";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &text, &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "This is a full text.\nThis is a second line."
        );
        assert_eq!(wrapper.lines_count(), 2);
    }

    fn test_font() -> gpui::Font {
        gpui::Font {
            family: "Arial".into(),
            weight: FontWeight::default(),
            style: FontStyle::Normal,
            features: FontFeatures::default(),
            fallbacks: None,
        }
    }

    /// Font spans move over edits by the same rule as the decorations they come from.
    #[test]
    fn font_spans_follow_edits_like_decorations() {
        let bold = |range: Range<usize>| FontSpan {
            range,
            weight: Some(FontWeight::BOLD),
            style: None,
        };
        let mut wrapper = TextWrapper::new(test_font(), px(14.), Some(px(100.)));
        wrapper.font_spans = Rc::from([bold(2..6), bold(10..12)]);
        // Typing at a span's edge leaves it as it is; typing inside widens it.
        wrapper.adjust_font_spans(&(2..2), 3);
        wrapper.adjust_font_spans(&(8..8), 1);
        assert_eq!(&*wrapper.font_spans, &[bold(5..10), bold(14..16)]);
        // A span whose text is deleted is dropped; one deleted in part shrinks.
        wrapper.adjust_font_spans(&(4..15), 0);
        assert_eq!(&*wrapper.font_spans, &[bold(4..5)]);
    }

    /// The longest-row summary stays exact when the previously-longest line is shrunk.
    #[test]
    fn test_longest_row_after_shrink() {
        let mut wrapper = TextWrapper::new(test_font(), px(14.), None);
        let mut text = Rope::from("aa\nthis is the longest line\nbb");
        wrapper._update(&text, &(0..text.len()), &text, &mut |_, _, _| vec![]);
        assert_eq!(wrapper.longest_row(), 1);

        // Shrink line 1 so line 2-equivalent isn't longest.
        // Make line 0 the longest now.
        let start = text.line_start_offset(0);
        let end = text.line_end_offset(0);
        let range = start..end;
        let new_text = "a very very long first line now";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut |_, _, _| vec![]);
        assert_eq!(wrapper.longest_row(), 0);
    }

    /// Editing the last line and deleting everything must keep the tree consistent.
    #[test]
    fn test_edit_last_line_and_full_delete() {
        let mut wrapper = TextWrapper::new(test_font(), px(14.), None);
        let mut text = Rope::from("one\ntwo\nthree");
        wrapper._update(&text, &(0..text.len()), &text, &mut |_, _, _| vec![]);
        assert_eq!(wrapper.lines_count(), 3);

        // Replace the last line only.
        let start = text.line_start_offset(2);
        let range = start..text.len();
        let new_text = "THREE EDITED";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut |_, _, _| vec![]);
        assert_eq!(wrapper.lines_count(), 3);
        assert_eq!(wrapper.line(2).unwrap().len(), "THREE EDITED".len());

        // Delete everything.
        let range = 0..text.len();
        text.replace(range.clone(), "");
        wrapper._update(&text, &range, &Rope::from(""), &mut |_, _, _| vec![]);
        assert_eq!(wrapper.lines_count(), 1);
        assert_eq!(wrapper.len(), 1);
        assert_eq!(wrapper.line(0).unwrap().wrapped_lines.as_slice(), [0..0]);
    }

    #[test]
    fn test_wrap_row_buffer_line_boundaries() {
        let mut wrapper = TextWrapper::new(test_font(), px(14.), None);
        wrapper.text = Rope::from("aa\nbbbb\nc");
        wrapper.lines = SumTree::from_iter(
            vec![
                LineItem {
                    len: 2,
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..2],
                    valid_widths: WidthRange::empty(),
                },
                LineItem {
                    len: 4,
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..2, 2..4],
                    valid_widths: WidthRange::empty(),
                },
                LineItem {
                    len: 1,
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..1],
                    valid_widths: WidthRange::empty(),
                },
            ],
            &(),
        );

        assert_eq!(wrapper.lines_count(), 3);
        assert_eq!(wrapper.len(), 4);

        assert_eq!(wrapper.buffer_line_to_first_wrap_row(0), 0);
        assert_eq!(wrapper.buffer_line_to_first_wrap_row(1), 1);
        assert_eq!(wrapper.buffer_line_to_first_wrap_row(2), 3);
        assert_eq!(wrapper.buffer_line_to_first_wrap_row(3), 4);

        assert_eq!(wrapper.buffer_line_to_wrap_row_range(0), 0..1);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(1), 1..3);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(2), 3..4);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(3), 4..4);

        assert_eq!(wrapper.wrap_row_to_buffer_line(0), 0);
        assert_eq!(wrapper.wrap_row_to_buffer_line(1), 1);
        assert_eq!(wrapper.wrap_row_to_buffer_line(2), 1);
        assert_eq!(wrapper.wrap_row_to_buffer_line(3), 2);
        assert_eq!(wrapper.wrap_row_to_buffer_line(4), 2);
    }

    #[test]
    fn test_wrap_row_queries_after_incremental_splice() {
        let mut wrapper = TextWrapper::new(test_font(), px(14.), Some(px(10.)));
        let mut text = Rope::from("aa\nbbbb\nc");
        let mut fake_wrap_line = |line: &str, _wrap_width: Pixels, _: usize| {
            if line.len() > 2 {
                vec![Boundary {
                    ix: 2,
                    next_indent: 0,
                }]
            } else {
                vec![]
            }
        };

        wrapper._update(&text, &(0..text.len()), &text, &mut fake_wrap_line);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(0), 0..1);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(1), 1..3);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(2), 3..4);

        let range = text.line_start_offset(1)..text.line_end_offset(1);
        let new_text = "dd\neeee";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);

        assert_eq!(wrapper.lines_count(), 4);
        assert_eq!(wrapper.len(), 5);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(0), 0..1);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(1), 1..2);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(2), 2..4);
        assert_eq!(wrapper.buffer_line_to_wrap_row_range(3), 4..5);
        assert_eq!(wrapper.wrap_row_to_buffer_line(0), 0);
        assert_eq!(wrapper.wrap_row_to_buffer_line(1), 1);
        assert_eq!(wrapper.wrap_row_to_buffer_line(2), 2);
        assert_eq!(wrapper.wrap_row_to_buffer_line(3), 2);
        assert_eq!(wrapper.wrap_row_to_buffer_line(4), 3);
    }

    #[test]
    fn test_line_layout() {
        let mut line_layout = LineLayout::new();

        let line1 = ShapedLine::default().with_len(100);
        let line2 = ShapedLine::default().with_len(50);
        let wrapped_lines = smallvec::smallvec![line1, line2];
        line_layout.set_wrapped_lines(wrapped_lines);
        assert_eq!(line_layout.len(), 150);
        assert_eq!(line_layout.wrapped_lines.len(), 2);
    }

    /// A layout context whose only load-bearing field is the line height.
    fn test_last_layout(line_height: Pixels) -> LastLayout {
        LastLayout {
            visible_range: 0..1,
            visible_buffer_lines: vec![0],
            visible_line_byte_offsets: vec![0],
            visible_top: px(0.),
            anchor_display_row: 0,
            visible_range_offset: 0..0,
            lines: Rc::new(vec![]),
            line_height,
            wrap_width: None,
            wrapping_indent: WrappingIndent::default(),
            line_number_width: px(0.),
            gutter_gap: px(0.),
            gutter_icon_width: px(0.),
            gutter_decorations_width: px(0.),
            ghost_lines: None,
            spacer_rows: Vec::new(),
            gutter_side: crate::Side::Left,
            gutter_order: crate::input::GutterColumn::DEFAULT_ORDER,
            text_origin_x: px(0.),
            gutter_origin_x: px(0.),
            text_width: px(0.),
            space_width: px(0.),
            cursor_bounds: None,
            text_align: TextAlign::Left,
            content_width: px(0.),
        }
    }

    #[test]
    fn test_position_for_index_prefers_first_leading_empty_visual_line() {
        let mut line_layout = LineLayout::new();
        line_layout.set_wrapped_lines(smallvec::smallvec![
            ShapedLine::default(),
            ShapedLine::default(),
            ShapedLine::default().with_len(3),
        ]);

        assert_eq!(
            line_layout.position_for_index(0, &test_last_layout(px(20.)), false),
            Some(point(px(0.), px(0.)))
        );
    }

    #[test]
    fn clicking_past_a_wrapped_row_keeps_the_caret_on_that_row() {
        // One buffer line wrapped into two visual rows, splitting at byte 10.
        let mut line_layout = LineLayout::new();
        line_layout.set_wrapped_lines(smallvec::smallvec![
            ShapedLine::default().with_len(10),
            ShapedLine::default().with_len(5),
        ]);
        let last_layout = test_last_layout(px(20.));

        // Clicking past the last glyph of the first row resolves to the wrap boundary, which is
        // also the first offset of the second row -- hence the affinity.
        let (ix, line_end_affinity) = line_layout
            .closest_index_for_position(point(px(999.), px(5.)), &last_layout)
            .unwrap();
        assert_eq!(ix, 10);
        assert!(line_end_affinity);

        // Carrying that affinity is what keeps the caret on the row that was clicked; dropping it
        // is the bug -- the caret shows up one row below the pointer.
        assert_eq!(
            line_layout
                .position_for_index(ix, &last_layout, line_end_affinity)
                .map(|pos| pos.y),
            Some(px(0.))
        );
        assert_eq!(
            line_layout
                .position_for_index(ix, &last_layout, false)
                .map(|pos| pos.y),
            Some(px(20.))
        );

        // The final row owns the end of the line outright, so there is nothing to disambiguate.
        let (ix, line_end_affinity) = line_layout
            .closest_index_for_position(point(px(999.), px(25.)), &last_layout)
            .unwrap();
        assert_eq!(ix, 15);
        assert!(!line_end_affinity);
    }

    #[test]
    fn a_wrap_boundary_offset_resolves_to_the_row_the_caret_is_drawn_on() {
        let mut wrapper = TextWrapper::new(test_font(), px(14.), None);
        wrapper.text = Rope::from("first line\nthis one wraps");
        wrapper.lines = SumTree::from_iter(
            vec![
                LineItem {
                    len: Rope::from("first line").len(),
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..10],
                    valid_widths: WidthRange::empty(),
                },
                LineItem {
                    len: Rope::from("this one wraps").len(),
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..9, 9..14],
                    valid_widths: WidthRange::empty(),
                },
            ],
            &(),
        );

        // Offset 20 is the wrap boundary of the second buffer line: 11 (line start) + 9.
        // It is the last offset of wrap row 1 and the first of wrap row 2 at the same time, so
        // only the affinity can say which row a vertical move should step away from.
        assert_eq!(
            wrapper.offset_to_display_point_with_affinity(20, true),
            WrapDisplayPoint::new(1, 0, 9)
        );
        assert_eq!(
            wrapper.offset_to_display_point_with_affinity(20, false),
            WrapDisplayPoint::new(2, 1, 0)
        );
        assert_eq!(
            wrapper.offset_to_display_point(20),
            wrapper.offset_to_display_point_with_affinity(20, false)
        );

        // An offset that is not on a boundary is unaffected either way.
        for line_end_affinity in [false, true] {
            assert_eq!(
                wrapper.offset_to_display_point_with_affinity(23, line_end_affinity),
                WrapDisplayPoint::new(2, 1, 3)
            );
        }
    }

    #[test]
    fn test_offset_to_display_point() {
        let font = gpui::Font {
            family: "Arial".into(),
            weight: FontWeight::default(),
            style: FontStyle::Normal,
            features: FontFeatures::default(),
            fallbacks: None,
        };

        let mut wrapper = TextWrapper::new(font, px(14.), None);
        wrapper.text = Rope::from(
            "Hello, 世界!\r\nThis is second line.\nThis is third line.\n这里是第 4 行。",
        );
        wrapper.lines = SumTree::from_iter(
            vec![
                // range: 0..15
                LineItem {
                    len: Rope::from("Hello, 世界!\r").len(),
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..15],
                    valid_widths: WidthRange::empty(),
                },
                // range: 16..36
                LineItem {
                    len: Rope::from("This is second line.\n").len(),
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..10, 10..20],
                    valid_widths: WidthRange::empty(),
                },
                // range: 37..56
                LineItem {
                    len: Rope::from("This is third line.\n").len(),
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..9, 9..15, 15..20],
                    valid_widths: WidthRange::empty(),
                },
                // range: 57..79
                LineItem {
                    len: Rope::from("这里是第 4 行。").len(),
                    indent: 0,
                    wrapped_lines: smallvec::smallvec![0..22],
                    valid_widths: WidthRange::empty(),
                },
            ],
            &(),
        );

        assert_eq!(
            wrapper.offset_to_display_point(12),
            WrapDisplayPoint::new(0, 0, 12)
        );
        assert_eq!(
            wrapper.offset_to_display_point(15),
            WrapDisplayPoint::new(0, 0, 15)
        );

        assert_eq!(
            wrapper.offset_to_display_point(16),
            WrapDisplayPoint::new(1, 0, 0)
        );
        assert_eq!(
            wrapper.offset_to_display_point(21),
            WrapDisplayPoint::new(1, 0, 5)
        );
        assert_eq!(
            wrapper.offset_to_display_point(27),
            WrapDisplayPoint::new(2, 1, 1)
        );
        assert_eq!(
            wrapper.offset_to_display_point(37),
            WrapDisplayPoint::new(3, 0, 0)
        );
        assert_eq!(
            wrapper.offset_to_display_point(54),
            WrapDisplayPoint::new(5, 2, 2)
        );
        assert_eq!(
            wrapper.offset_to_display_point(59),
            WrapDisplayPoint::new(6, 0, 2)
        );

        assert_eq!(
            wrapper.display_point_to_offset(WrapDisplayPoint::new(6, 0, 2)),
            59
        );
        assert_eq!(
            wrapper.display_point_to_offset(WrapDisplayPoint::new(5, 2, 2)),
            54
        );
        assert_eq!(
            wrapper.display_point_to_offset(WrapDisplayPoint::new(3, 0, 0)),
            37
        );
        assert_eq!(
            wrapper.display_point_to_offset(WrapDisplayPoint::new(2, 1, 1)),
            27
        );
        assert_eq!(
            wrapper.display_point_to_offset(WrapDisplayPoint::new(1, 0, 5)),
            21
        );
        assert_eq!(
            wrapper.display_point_to_offset(WrapDisplayPoint::new(1, 0, 0)),
            16
        );
        assert_eq!(
            wrapper.display_point_to_offset(WrapDisplayPoint::new(0, 0, 15)),
            15
        );
    }

    #[test]
    fn test_wrapping_indent_same_keeps_indent_reserved() {
        let mut wrapper = TextWrapper::new(test_font(), px(14.0), Some(px(10.)));
        wrapper.wrapping_indent = WrappingIndent::Same;
        let text = Rope::from("  abcdefghijklmnopqrstuv");
        let mut fake_wrap_line = |line: &str, _wrap_width: Pixels, _: usize| {
            if line.starts_with(' ') {
                vec![Boundary {
                    ix: 5,
                    next_indent: 2,
                }]
            } else {
                let mut boundaries = vec![];
                let mut i = 8;
                while i < line.len() {
                    boundaries.push(Boundary {
                        ix: i,
                        next_indent: 0,
                    });
                    i += 8;
                }
                boundaries
            }
        };

        wrapper._update(&text, &(0..text.len()), &text, &mut fake_wrap_line);

        let line = wrapper.line(0).unwrap();
        assert_eq!(line.indent, 2);
        assert_eq!(line.wrapped_lines.as_slice(), [0..5, 5..24]);
    }

    #[test]
    fn test_wrapping_indent_none_continuation_lines_wrapped_at_full_width() {
        let mut wrapper = TextWrapper::new(test_font(), px(14.0), Some(px(10.)));
        wrapper.wrapping_indent = WrappingIndent::None;
        let text = Rope::from("  abcdefghijklmnopqrstuv");
        let mut fake_wrap_line = |line: &str, _wrap_width: Pixels, _: usize| {
            if line.starts_with(' ') {
                vec![Boundary {
                    ix: 5,
                    next_indent: 2,
                }]
            } else {
                let mut boundaries = vec![];
                let mut i = 8;
                while i < line.len() {
                    boundaries.push(Boundary {
                        ix: i,
                        next_indent: 0,
                    });
                    i += 8;
                }
                boundaries
            }
        };

        wrapper._update(&text, &(0..text.len()), &text, &mut fake_wrap_line);

        let line = wrapper.line(0).unwrap();
        assert_eq!(line.indent, 0);
        assert_eq!(line.wrapped_lines.as_slice(), [0..5, 5..13, 13..21, 21..24]);
    }

    #[test]
    fn a_paragraph_starts_at_the_edge_it_reads_from() {
        let row = |text: &str, width: f32| {
            let mut row = InputLine::from(ShapedLine::default());
            row.text = text.to_owned().into();
            row.width = px(width);
            row
        };
        // Arabic-Indic digits are weak, so the first strong character decides.
        let mut arabic = LineLayout::new()
            .inline_lines(smallvec::smallvec![row("١٢ مرحبا", 60.), row("hello", 40.)]);
        assert_eq!(arabic.start_align(), TextAlign::Right);
        arabic.align = arabic.start_align();
        assert_eq!(
            arabic.row_x(0, px(100.)),
            px(40.),
            "each row by its own width"
        );
        assert_eq!(arabic.row_x(1, px(100.)), px(60.));

        let english = LineLayout::new().inline_lines(smallvec::smallvec![row("hi مرحبا", 60.)]);
        assert_eq!(english.start_align(), TextAlign::Left);
        let neutral = LineLayout::new().inline_lines(smallvec::smallvec![row("12 !", 30.)]);
        assert_eq!(neutral.start_align(), TextAlign::Left);
    }

    #[test]
    fn test_wrap_indent_offsets_continuation_lines() {
        let mut line_layout = LineLayout::new();
        line_layout.set_wrapped_lines(smallvec::smallvec![
            ShapedLine::default().with_len(5),
            ShapedLine::default().with_len(10),
        ]);

        line_layout = line_layout.wrap_indent(px(20.0));

        let last_layout = LastLayout {
            visible_range: 0..1,
            visible_buffer_lines: vec![0],
            visible_line_byte_offsets: vec![0],
            visible_top: px(0.),
            anchor_display_row: 0,
            visible_range_offset: 0..0,
            lines: Rc::new(vec![]),
            line_height: px(20.0),
            wrap_width: Some(px(10.)),
            wrapping_indent: WrappingIndent::Same,
            line_number_width: px(0.),
            gutter_gap: px(0.),
            gutter_icon_width: px(0.),
            gutter_decorations_width: px(0.),
            ghost_lines: None,
            spacer_rows: Vec::new(),
            gutter_side: crate::Side::Left,
            gutter_order: crate::input::GutterColumn::DEFAULT_ORDER,
            text_origin_x: px(0.),
            gutter_origin_x: px(0.),
            text_width: px(0.),
            space_width: px(0.),
            cursor_bounds: None,
            text_align: TextAlign::Left,
            content_width: px(0.),
        };

        assert_eq!(
            line_layout.position_for_index(0, &last_layout, false),
            Some(point(px(0.), px(0.))),
        );

        assert_eq!(
            line_layout.position_for_index(6, &last_layout, false),
            Some(point(px(20.), px(20.))),
        )
    }

    #[gpui::test]
    fn unwrapped_identity_mode_skips_line_items_and_toggles_soft_wrap(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let mut wrapper = TextWrapper::new(test_font(), px(14.), None);
            let mut text = Rope::from("alpha\nbeta\ngamma");
            assert!(wrapper.prepare_if_need(&text, cx));
            assert!(wrapper.is_identity());
            assert!(wrapper.lines.is_empty());
            assert_eq!(wrapper.lines_count(), 3);
            assert_eq!(wrapper.len(), 3);
            assert_eq!(wrapper.buffer_line_to_first_wrap_row(2), 2);
            assert_eq!(wrapper.buffer_line_to_wrap_row_range(1), 1..2);
            assert_eq!(wrapper.wrap_row_to_buffer_line(2), 2);
            assert_eq!(wrapper.wrap_row_to_buffer_line(99), 2);
            assert_eq!(wrapper.offset_to_display_point(7), WrapDisplayPoint::new(1, 0, 1));
            assert_eq!(wrapper.display_point_to_offset(WrapDisplayPoint::new(1, 0, 1)), 7);
            assert_eq!(wrapper.display_point_to_offset(WrapDisplayPoint::new(1, 0, 99)), 10);
            assert_eq!(wrapper.display_point_to_offset(WrapDisplayPoint::new(99, 0, 0)), text.len());
            assert_eq!(wrapper.line(1).unwrap().len(), 4);
            assert_eq!(wrapper.longest_row(), 0);

            // Insert a longer line after row 0 and delete row 0.
            let old = text.clone();
            let ins_at = text.len();
            let tail = "\ndelta_longest";
            text.replace(ins_at..ins_at, tail);
            wrapper.update_batch(&old, &text, &[(ins_at..ins_at, tail.len())], cx);
            assert!(wrapper.lines.is_empty());
            assert_eq!(wrapper.lines_count(), 4);
            assert_eq!(wrapper.longest_row(), 3);

            let old = text.clone();
            let del = 0..6; // "alpha\n"
            text.replace(del.clone(), "");
            wrapper.update_batch(&old, &text, &[(del, 0)], cx);
            assert!(wrapper.lines.is_empty());
            assert_eq!(wrapper.lines_count(), 3);
            assert_eq!(wrapper.longest_row(), 2);

            // Shrink the longest line lazily and verify recompute finds row 1 ("gamma").
            let old = text.clone();
            let start = text.line_start_offset(2);
            let del_range = start..text.len();
            text.replace(del_range.clone(), "z");
            wrapper.update_batch(&old, &text, &[(del_range, 1)], cx);
            assert!(wrapper.lines.is_empty());
            assert_eq!(wrapper.longest_row(), 1);

            // Toggle soft_wrap false -> true: builds SumTree on demand.
            wrapper.set_wrap_width(Some(px(200.)), cx);
            assert!(!wrapper.is_identity());
            assert_eq!(wrapper.lines.summary().buffer_rows, 3);
            assert_eq!(wrapper.longest_row(), 1);

            // Toggle soft_wrap true -> false: drops SumTree immediately.
            wrapper.set_wrap_width(None, cx);
            assert!(wrapper.is_identity());
            assert!(wrapper.lines.is_empty());
            assert_eq!(wrapper.lines_count(), 3);
            assert_eq!(wrapper.longest_row(), 1);
        });
    }

    #[test]
    fn binary_search_offset_to_display_point_matches_linear_reference_across_all_boundaries() {
        let linear_ref = |wrapped_lines: &[Range<usize>],
                          wrapped_row: usize,
                          local_offset: usize,
                          line_end_affinity: bool|
         -> WrapDisplayPoint {
            for (ix, range) in wrapped_lines.iter().enumerate() {
                let matches = range.contains(&local_offset)
                    || (line_end_affinity && local_offset == range.end);
                if matches {
                    return WrapDisplayPoint::new(
                        wrapped_row + ix,
                        ix,
                        local_offset.saturating_sub(range.start),
                    );
                }
            }
            let last_range = wrapped_lines.last().unwrap_or(&(0..0));
            let ix = wrapped_lines.len().saturating_sub(1);
            WrapDisplayPoint::new(wrapped_row + ix, ix, last_range.len())
        };

        // Cover empty line, single-row line, multi-byte UTF-8 boundaries, and long multi-row line.
        let cases: &[(&str, Vec<Range<usize>>)] = &[
            ("empty", vec![0..0]),
            ("single_ascii", vec![0..12]),
            ("two_rows", vec![0..10, 10..20]),
            ("utf8_cjk_rows", vec![0..9, 9..18, 18..25, 25..31]),
            (
                "many_rows",
                (0..64).map(|i| (i * 17)..((i + 1) * 17)).collect(),
            ),
        ];

        for (name, ranges) in cases {
            let max_end = ranges.last().map_or(0, |r| r.end);
            let mut offsets = vec![0usize, 1, max_end.saturating_sub(1), max_end, max_end + 1, max_end + 7];
            for r in ranges {
                offsets.push(r.start.saturating_sub(1));
                offsets.push(r.start);
                offsets.push(r.start + 1);
                offsets.push(r.end.saturating_sub(1));
                offsets.push(r.end);
                offsets.push(r.end + 1);
            }
            offsets.sort_unstable();
            offsets.dedup();

            for wrapped_row in [0usize, 13] {
                for &offset in &offsets {
                    for affinity in [false, true] {
                        let actual = TextWrapper::find_wrapped_row_for_local_offset(
                            ranges,
                            wrapped_row,
                            offset,
                            affinity,
                        );
                        let expected = linear_ref(ranges, wrapped_row, offset, affinity);
                        assert_eq!(
                            actual, expected,
                            "case={name} wrapped_row={wrapped_row} offset={offset} affinity={affinity}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn set_default_text_in_identity_mode_invalidates_cached_longest_row_and_version() {
        let mut wrapper = TextWrapper::new(gpui::font(".SystemUIFont"), px(14.), None);
        wrapper._initialized = true;
        wrapper.unwrapped_ready = true;
        wrapper.set_default_text(&Rope::from("short\nvery_long_first_line"));
        assert_eq!(wrapper.longest_row(), 1);
        assert_eq!(wrapper.unwrapped_longest_row.get(), Some((1, 20)));
        let version_before = wrapper.version();

        // Populate a stale wrap tree entry to ensure identity replacement clears it too.
        wrapper.lines.push(TextWrapper::identity_line_item(5), &());
        wrapper.set_default_text(&Rope::from("longer_line_at_zero\nx"));
        assert!(wrapper.version() > version_before);
        assert!(wrapper.lines.is_empty());
        assert!(wrapper.is_identity());
        assert_eq!(wrapper.unwrapped_longest_row.get(), None);
        assert_eq!(wrapper.longest_row(), 0);
    }
}
