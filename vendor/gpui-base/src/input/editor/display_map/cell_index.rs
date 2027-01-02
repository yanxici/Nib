//! Column geometry for long lines in a monospace font.
//!
//! A line of tens of thousands of characters used to be shaped (and walked glyph
//! by glyph while painting) in full every frame, although only a screen-wide window of it is ever
//! visible. When every character of a line advances by exactly one verified monospace cell, the
//! x position of any byte is `column * advance`, so only the visible window needs shaping. The
//! rest of the line is represented by measured, unshaped fragments.

use std::collections::HashMap;
use std::ops::Range;

use gpui::{Pixels, SharedString, px};

use crate::input::tab_stops::next_tab_stop;

/// Lines at least this long are shaped one visible window at a time when eligible.
pub(crate) const WINDOWED_LINE_MIN_BYTES: usize = 2048;

/// Characters between byte/x checkpoints of a non-ASCII or tab-bearing line.
const CHECKPOINT_COLUMNS: usize = 64;

/// Columns shaped on either side of the viewport, matching `long_lines::WINDOW_MARGIN_COLUMNS`.
const WINDOW_MARGIN_COLUMNS: f64 = 128.0;

/// Band size in columns for snapping window edges, matching `long_lines::WINDOW_QUANTUM_COLUMNS`.
const WINDOW_QUANTUM_COLUMNS: f64 = 256.0;

/// Tolerance when comparing a shaped glyph position with its expected cell position.
const CELL_EPSILON: f32 = 0.01;

/// Share of a window-relative x offset allowed for accumulated `f32` rounding.
const WINDOW_TOLERANCE_RATIO: f64 = 1e-5;

/// Advance classification for a single character in a windowed long line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CellAdvance {
    /// Fixed horizontal advance in pixels (1-cell glyph or uniform CJK glyph).
    Fixed(f64),
    /// Horizontal tab advancing to the next multiple of `tab_stop`.
    Tab,
    /// Must fall back to full shaping.
    Variable,
}

/// Whether characters of the editor font advance by fixed measurable widths, learned by shaping.
pub(crate) struct CellWidths {
    advance: Pixels,
    known: HashMap<char, Option<f64>>,
    /// Test-only: accept every candidate character without shaping it.
    #[cfg(test)]
    assume_candidates: bool,
}

impl CellWidths {
    /// Detect the cell advance of a monospace font.
    ///
    /// `glyph_starts` returns the x position of every glyph of a shaped string followed by the
    /// string's width. Returns `None` unless every printable ASCII character starts exactly one
    /// cell after the previous one (a proportional font, kerning, or a ligature that changes
    /// widths all disqualify the font).
    pub(crate) fn detect(mut glyph_starts: impl FnMut(&str) -> Vec<Pixels>) -> Option<Self> {
        let printable: String = (b' '..=b'~').map(char::from).collect();
        let starts = glyph_starts(&printable);
        let advance = *starts.get(1)?;
        if advance <= px(0.) || !starts_are_cells(&starts, printable.len(), advance) {
            return None;
        }
        // Repeated pairs catch kerning that only appears between specific neighbours.
        let pairs: String = printable.chars().flat_map(|c| [c, 'W', c, 'i']).collect();
        let pair_starts = glyph_starts(&pairs);
        if !starts_are_cells(&pair_starts, pairs.chars().count(), advance) {
            return None;
        }
        Some(Self {
            advance,
            known: HashMap::new(),
            #[cfg(test)]
            assume_candidates: false,
        })
    }

    /// Test-only: a font with a fixed cell `advance` (the GPUI test text system measures every
    /// glyph as zero wide, so detection cannot run there).
    #[cfg(test)]
    pub(crate) fn with_advance(advance: Pixels) -> Self {
        Self {
            advance,
            known: HashMap::new(),
            assume_candidates: true,
        }
    }

    /// Width of one cell.
    pub(crate) fn advance(&self) -> Pixels {
        self.advance
    }

    /// Whether `c` renders as exactly one cell wide glyph in this font.
    ///
    /// Printable ASCII was verified by [`Self::detect`]. Other characters are only considered
    /// within scripts that monospace fonts lay out on the grid, and each is verified once by
    /// shaping it repeatedly. Tabs, control and zero-width characters, combining marks, and wide
    /// or right-to-left scripts are never cells, which keeps their lines on the full-shaping path.
    #[cfg(test)]
    pub(crate) fn is_cell(
        &mut self,
        c: char,
        glyph_starts: &mut impl FnMut(&str) -> Vec<Pixels>,
    ) -> bool {
        if matches!(c, ' '..='~') {
            return true;
        }
        if !is_cell_candidate(c) {
            return false;
        }
        #[cfg(test)]
        if self.assume_candidates {
            return true;
        }
        let ascii = f64::from(f32::from(self.advance));
        matches!(
            self.measure_candidate(c, glyph_starts),
            Some(w) if (w - ascii).abs() <= f64::from(CELL_EPSILON)
        )
    }

    /// Classify `c` for windowed long-line indexing, supporting printable ASCII,
    /// tabs (when `tab_stop > 0.0`), verified 1-cell scripts, and uniform-advance
    /// CJK ideographs/fullwidth punctuation.
    pub(crate) fn cell_advance(
        &mut self,
        c: char,
        tab_stop: f64,
        glyph_starts: &mut impl FnMut(&str) -> Vec<Pixels>,
    ) -> CellAdvance {
        let ascii = f64::from(f32::from(self.advance));
        if matches!(c, ' '..='~') {
            return CellAdvance::Fixed(ascii);
        }
        if c == '\t' {
            return if tab_stop > 0.0 {
                CellAdvance::Tab
            } else {
                CellAdvance::Variable
            };
        }
        if !is_cell_candidate(c) && !is_cjk_wide_candidate(c) {
            return CellAdvance::Variable;
        }
        #[cfg(test)]
        if self.assume_candidates {
            let w = if is_cjk_wide_candidate(c) {
                ascii * 2.0
            } else {
                ascii
            };
            return CellAdvance::Fixed(w);
        }
        self.measure_candidate(c, glyph_starts)
            .map_or(CellAdvance::Variable, CellAdvance::Fixed)
    }

    fn measure_candidate(
        &mut self,
        c: char,
        glyph_starts: &mut impl FnMut(&str) -> Vec<Pixels>,
    ) -> Option<f64> {
        let ascii = f64::from(f32::from(self.advance));
        let is_cjk = is_cjk_wide_candidate(c);
        *self.known.entry(c).or_insert_with(|| {
            let sample: String = [c, c, 'x', c].iter().collect();
            let starts = glyph_starts(&sample);
            if starts.len() != 5 {
                return None;
            }
            let at = |ix: usize| f64::from(f32::from(starts[ix]));
            let w0 = at(1) - at(0);
            let w1 = at(2) - at(1);
            let wx = at(3) - at(2);
            let w2 = at(4) - at(3);
            let eps = f64::from(CELL_EPSILON);
            if w0 <= 0.0
                || (w1 - w0).abs() > eps
                || (w2 - w0).abs() > eps
                || (wx - ascii).abs() > eps
            {
                return None;
            }
            let measured = (w0 + w1 + w2) / 3.0;
            if is_cjk {
                if (measured - 2.0 * ascii).abs() <= eps {
                    Some(2.0 * ascii)
                } else {
                    Some(measured)
                }
            } else if (measured - ascii).abs() <= eps {
                Some(ascii)
            } else {
                None
            }
        })
    }
}

/// Whether `starts` holds exactly `count` glyphs, one per cell, followed by the full width.
///
/// Checks both per-glyph step accuracy (`<= CELL_EPSILON`) and cumulative drift
/// (`<= max(CELL_EPSILON, expected * WINDOW_TOLERANCE_RATIO)`), so true monospace fonts
/// whose `f32` advance accumulates past `0.01 px` across the 380-character pair probe
/// (e.g. JetBrains Mono at 12px/13px/16px on DirectWrite) are not falsely rejected, while
/// proportional glyphs, kerning, and width-changing ligatures still fail immediately.
fn starts_are_cells(starts: &[Pixels], count: usize, advance: Pixels) -> bool {
    if starts.len() != count + 1 {
        return false;
    }
    let adv = f64::from(f32::from(advance));
    let eps = f64::from(CELL_EPSILON);
    for (ix, start) in starts.iter().enumerate() {
        let x = f64::from(f32::from(*start));
        let expected = adv * ix as f64;
        let tol = eps.max(expected * WINDOW_TOLERANCE_RATIO);
        if (x - expected).abs() > tol {
            return false;
        }
        if ix > 0 {
            let prev = f64::from(f32::from(starts[ix - 1]));
            if ((x - prev) - adv).abs() > eps {
                return false;
            }
        }
    }
    true
}

/// Whether shaped glyphs of `text` sit exactly on the cell grid of `advance`.
///
/// `glyphs` yields each glyph's byte index into `text` and its x, in paint order, and `width` is
/// the shaped width. A line is indexed with the regular editor face, but its window is shaped
/// with the highlighted runs, whose bold, italic, or fallback faces may advance differently.
/// Such a window does not line up with the cell-measured rest of the line, so it must not be
/// used. Glyphs out of byte order or not on a character boundary also fail the check.
pub(crate) fn glyphs_on_grid(
    text: &str,
    advance: Pixels,
    glyphs: impl IntoIterator<Item = (usize, Pixels)>,
    width: Pixels,
) -> bool {
    let on_cell = |x: Pixels, column: usize| {
        (f32::from(x) - f32::from(advance) * column as f32).abs() <= CELL_EPSILON
    };
    let mut chars = text.char_indices().enumerate().peekable();
    for (index, x) in glyphs {
        let column = loop {
            match chars.peek() {
                Some(&(_, (byte, _))) if byte < index => {
                    chars.next();
                }
                Some(&(column, (byte, _))) if byte == index => break column,
                _ => return false,
            }
        };
        if !on_cell(x, column) {
            return false;
        }
    }
    on_cell(width, text.chars().count())
}

/// Scripts that monospace programming fonts commonly draw one cell wide.
fn is_cell_candidate(c: char) -> bool {
    matches!(c,
        '\u{00A0}'..='\u{00AC}'
        | '\u{00AE}'..='\u{024F}'
        | '\u{0370}'..='\u{03FF}'
        | '\u{0400}'..='\u{04FF}'
        | '\u{1E00}'..='\u{1EFF}'
        | '\u{2010}'..='\u{2027}'
        | '\u{2030}'..='\u{205E}'
        | '\u{20A0}'..='\u{20C0}'
        | '\u{2190}'..='\u{21FF}'
        | '\u{2500}'..='\u{259F}')
}

/// CJK ideographs, kana, hangul, and fullwidth forms with stable standalone advances.
fn is_cjk_wide_candidate(c: char) -> bool {
    matches!(
        c,
        '\u{3000}'..='\u{303F}'
            | '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF01}'..='\u{FF60}'
            | '\u{FFE0}'..='\u{FFE6}'
    )
}

#[derive(Clone, Copy, Debug)]
struct Checkpoint {
    byte: usize,
    #[cfg(test)]
    column: usize,
    x: f64,
}

/// Byte <-> column <-> x mapping of one line with fixed-advance glyphs and optional tabs/CJK.
pub(crate) struct CellIndex {
    text: SharedString,
    advance: Pixels,
    columns: usize,
    total_x: f64,
    tab_stop: f64,
    has_tabs: bool,
    wide_advance: Option<f64>,
    overrides: Option<Box<HashMap<char, f64>>>,
    /// `None` for pure printable ASCII lines, where a column is a byte offset and
    /// `x == column * advance`.
    checkpoints: Option<Vec<Checkpoint>>,
}

impl CellIndex {
    /// Index `text` strictly as 1-cell-per-character, returning `None` for tabs or
    /// any character not accepted by `is_cell`.
    #[cfg(test)]
    pub(crate) fn build(
        text: SharedString,
        advance: Pixels,
        mut is_cell: impl FnMut(char) -> bool,
    ) -> Option<Self> {
        let ascii = f64::from(f32::from(advance));
        Self::build_with_layout(text, advance, 0.0, |c| {
            if is_cell(c) {
                CellAdvance::Fixed(ascii)
            } else {
                CellAdvance::Variable
            }
        })
    }

    /// Index `text` supporting pure printable ASCII (fast path), horizontal tabs
    /// aligned to `tab_stop`, verified 1-cell scripts, and uniform-advance CJK glyphs.
    pub(crate) fn build_with_layout(
        text: SharedString,
        advance: Pixels,
        tab_stop: f64,
        mut classify: impl FnMut(char) -> CellAdvance,
    ) -> Option<Self> {
        let ascii = f64::from(f32::from(advance));
        if text.is_ascii() && text.bytes().all(|byte| matches!(byte, b' '..=b'~')) {
            return Some(Self {
                columns: text.len(),
                total_x: ascii * text.len() as f64,
                tab_stop,
                has_tabs: false,
                wide_advance: None,
                overrides: None,
                text,
                advance,
                checkpoints: None,
            });
        }
        let mut checkpoints = Vec::with_capacity(text.len() / CHECKPOINT_COLUMNS + 1);
        let mut columns = 0;
        let mut x = 0.0_f64;
        let mut has_tabs = false;
        let mut wide_advance: Option<f64> = None;
        let mut overrides: Option<Box<HashMap<char, f64>>> = None;
        let eps = f64::from(CELL_EPSILON);

        for (byte, c) in text.char_indices() {
            if columns % CHECKPOINT_COLUMNS == 0 {
                checkpoints.push(Checkpoint {
                    byte,
                    #[cfg(test)]
                    column: columns,
                    x,
                });
            }
            if c == '\t' {
                if tab_stop <= 0.0 {
                    return None;
                }
                has_tabs = true;
                x = next_tab_stop(x, tab_stop);
            } else if matches!(c, ' '..='~') {
                x += ascii;
            } else {
                match classify(c) {
                    CellAdvance::Fixed(w) if w > 0.0 && w.is_finite() => {
                        if (w - ascii).abs() <= eps {
                            x += ascii;
                        } else if is_cjk_wide_candidate(c) {
                            match wide_advance {
                                None => {
                                    wide_advance = Some(w);
                                    x += w;
                                }
                                Some(wa) if (w - wa).abs() <= wa * WINDOW_TOLERANCE_RATIO => {
                                    x += wa;
                                }
                                Some(_) => {
                                    overrides
                                        .get_or_insert_with(Default::default)
                                        .insert(c, w);
                                    x += w;
                                }
                            }
                        } else {
                            overrides
                                .get_or_insert_with(Default::default)
                                .insert(c, w);
                            x += w;
                        }
                    }
                    CellAdvance::Tab if tab_stop > 0.0 => {
                        has_tabs = true;
                        x = next_tab_stop(x, tab_stop);
                    }
                    _ => return None,
                }
            }
            columns += 1;
        }
        Some(Self {
            text,
            advance,
            columns,
            total_x: x,
            tab_stop,
            has_tabs,
            wide_advance,
            overrides,
            checkpoints: Some(checkpoints),
        })
    }

    #[inline]
    fn step_x(&self, c: char, x: f64) -> f64 {
        if c == '\t' {
            return next_tab_stop(x, self.tab_stop);
        }
        if matches!(c, ' '..='~') {
            return x + f64::from(f32::from(self.advance));
        }
        if let Some(w) = self.overrides.as_ref().and_then(|map| map.get(&c).copied()) {
            return x + w;
        }
        if is_cjk_wide_candidate(c)
            && let Some(w) = self.wide_advance
        {
            return x + w;
        }
        x + f64::from(f32::from(self.advance))
    }

    /// Whether the indexed line contains any horizontal tab characters.
    pub(crate) fn has_tabs(&self) -> bool {
        self.has_tabs
    }

    /// The indexed line text.
    pub(crate) fn text(&self) -> &SharedString {
        &self.text
    }

    /// Number of characters in the line.
    #[cfg(test)]
    pub(crate) fn columns(&self) -> usize {
        self.columns
    }

    /// Width of the whole line.
    pub(crate) fn width(&self) -> Pixels {
        px(self.total_x as f32)
    }

    /// Left edge of `column` for pure 1-cell lines (or exact x for indexed lines).
    #[cfg(test)]
    pub(crate) fn x_for_column(&self, column: usize) -> Pixels {
        if self.checkpoints.is_none() {
            return self.advance * column as f32;
        }
        self.x_for_byte(self.byte_for_column(column))
    }

    /// Exact `f64` x position of the character containing `byte`.
    pub(crate) fn x_f64_for_byte(&self, byte: usize) -> f64 {
        let byte = byte.min(self.text.len());
        let Some(checkpoints) = &self.checkpoints else {
            return f64::from(f32::from(self.advance)) * byte as f64;
        };
        if checkpoints.is_empty() {
            return 0.0;
        }
        if byte >= self.text.len() {
            return self.total_x;
        }
        let slot = checkpoints.partition_point(|cp| cp.byte <= byte).max(1) - 1;
        let cp = checkpoints[slot];
        let mut x = cp.x;
        for (rel, c) in self.text[cp.byte..].char_indices() {
            let char_start = cp.byte + rel;
            if char_start + c.len_utf8() > byte {
                break;
            }
            x = self.step_x(c, x);
        }
        x
    }

    /// Column (character index) of the first character starting at or after `byte`.
    #[cfg(test)]
    pub(crate) fn column_for_byte(&self, byte: usize) -> usize {
        let byte = byte.min(self.text.len());
        let Some(checkpoints) = &self.checkpoints else {
            return byte;
        };
        if checkpoints.is_empty() {
            return 0;
        }
        let slot = checkpoints.partition_point(|cp| cp.byte <= byte).max(1) - 1;
        let cp = checkpoints[slot];
        cp.column
            + self.text[cp.byte..]
                .char_indices()
                .take_while(|(ix, _)| cp.byte + ix < byte)
                .count()
    }

    /// Byte offset where `column` starts, clamped to the line end.
    #[cfg(test)]
    pub(crate) fn byte_for_column(&self, column: usize) -> usize {
        if column >= self.columns {
            return self.text.len();
        }
        let Some(checkpoints) = &self.checkpoints else {
            return column;
        };
        let cp = checkpoints[column / CHECKPOINT_COLUMNS];
        self.text[cp.byte..]
            .char_indices()
            .nth(column - cp.column)
            .map_or(self.text.len(), |(ix, _)| cp.byte + ix)
    }

    /// Left edge of the character containing `byte`.
    pub(crate) fn x_for_byte(&self, byte: usize) -> Pixels {
        px(self.x_f64_for_byte(byte) as f32)
    }

    /// The character boundary closest to `x`.
    pub(crate) fn closest_byte_for_x(&self, x: Pixels) -> usize {
        let target = f64::from(f32::from(x)).max(0.0);
        let Some(checkpoints) = &self.checkpoints else {
            let column = (f32::from(x) / f32::from(self.advance)).round().max(0.) as usize;
            return column.min(self.text.len());
        };
        if checkpoints.is_empty() || target >= self.total_x {
            return self.text.len();
        }
        let slot = checkpoints.partition_point(|cp| cp.x <= target).max(1) - 1;
        let cp = checkpoints[slot];
        let mut cur_x = cp.x;
        for (rel, c) in self.text[cp.byte..].char_indices() {
            let next_x = self.step_x(c, cur_x);
            if target < next_x {
                let abs_byte = cp.byte + rel;
                return if target - cur_x <= next_x - target {
                    abs_byte
                } else {
                    abs_byte + c.len_utf8()
                };
            }
            cur_x = next_x;
        }
        self.text.len()
    }

    fn byte_for_x_floor(&self, target: f64) -> usize {
        let Some(checkpoints) = &self.checkpoints else {
            let adv = f64::from(f32::from(self.advance)).max(1.0);
            return ((target / adv).floor().max(0.0) as usize).min(self.text.len());
        };
        if checkpoints.is_empty() || target <= 0.0 {
            return 0;
        }
        if target >= self.total_x {
            return self.text.len();
        }
        let slot = checkpoints.partition_point(|cp| cp.x <= target).max(1) - 1;
        let cp = checkpoints[slot];
        let mut cur_x = cp.x;
        for (rel, c) in self.text[cp.byte..].char_indices() {
            let next_x = self.step_x(c, cur_x);
            if next_x > target {
                return cp.byte + rel;
            }
            cur_x = next_x;
        }
        self.text.len()
    }

    fn byte_for_x_ceil(&self, target: f64) -> usize {
        let Some(checkpoints) = &self.checkpoints else {
            let adv = f64::from(f32::from(self.advance)).max(1.0);
            return ((target / adv).ceil().max(0.0) as usize).min(self.text.len());
        };
        if checkpoints.is_empty() || target <= 0.0 {
            return 0;
        }
        if target >= self.total_x {
            return self.text.len();
        }
        let slot = checkpoints.partition_point(|cp| cp.x <= target).max(1) - 1;
        let cp = checkpoints[slot];
        let mut cur_x = cp.x;
        for (rel, c) in self.text[cp.byte..].char_indices() {
            let next_x = self.step_x(c, cur_x);
            if next_x >= target {
                return cp.byte + rel + c.len_utf8();
            }
            cur_x = next_x;
        }
        self.text.len()
    }

    /// Byte range covering visible x interval `visible` plus a margin, snapped to bands.
    pub(crate) fn window_byte_range(&self, visible: &Range<Pixels>) -> Range<usize> {
        let adv = f64::from(f32::from(self.advance));
        if adv <= 0.0 {
            return 0..self.text.len();
        }
        if self.checkpoints.is_none() {
            let left = (f32::from(visible.start) / f32::from(self.advance))
                .floor()
                .max(0.) as usize;
            let right = (f32::from(visible.end) / f32::from(self.advance))
                .ceil()
                .max(0.) as usize;
            let margin = WINDOW_MARGIN_COLUMNS as usize;
            let quantum = WINDOW_QUANTUM_COLUMNS as usize;
            let start = left.saturating_sub(margin) / quantum * quantum;
            let end = right
                .saturating_add(margin)
                .div_ceil(quantum)
                .saturating_mul(quantum);
            return start.min(self.columns)..end.min(self.columns);
        }
        let margin = WINDOW_MARGIN_COLUMNS * adv;
        let quantum = WINDOW_QUANTUM_COLUMNS * adv;
        let left = (f64::from(f32::from(visible.start)) - margin).max(0.0);
        let right = (f64::from(f32::from(visible.end)) + margin).max(0.0);
        let start_x = (left / quantum).floor() * quantum;
        let end_x = (right / quantum).ceil() * quantum;
        let start = self.byte_for_x_floor(start_x);
        let end = self.byte_for_x_ceil(end_x);
        start..end.max(start)
    }

    /// Whether shaped glyphs of `self.text[range]` match this index's measured x positions.
    pub(crate) fn glyphs_match(
        &self,
        range: Range<usize>,
        glyphs: impl IntoIterator<Item = (usize, Pixels)>,
        width: Pixels,
    ) -> bool {
        let Some(text) = self.text.get(range.clone()) else {
            return false;
        };
        if self.checkpoints.is_none() {
            return glyphs_on_grid(text, self.advance, glyphs, width);
        }
        let start_x = self.x_f64_for_byte(range.start);
        let mut cur_x = start_x;
        let mut chars = text.char_indices().peekable();
        let eps = f64::from(CELL_EPSILON);
        let matches_x = |actual: Pixels, expected_abs: f64| {
            let expected_rel = expected_abs - start_x;
            let tol = eps.max(expected_rel.abs() * WINDOW_TOLERANCE_RATIO);
            (f64::from(f32::from(actual)) - expected_rel).abs() <= tol
        };
        for (index, glyph_x) in glyphs {
            let found = loop {
                match chars.peek() {
                    Some(&(byte, c)) if byte < index => {
                        cur_x = self.step_x(c, cur_x);
                        chars.next();
                    }
                    Some(&(byte, _)) if byte == index => break true,
                    _ => break false,
                }
            };
            if !found || !matches_x(glyph_x, cur_x) {
                return false;
            }
        }
        for (_, c) in chars {
            cur_x = self.step_x(c, cur_x);
        }
        matches_x(width, cur_x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monospace_starts(advance: f32) -> impl FnMut(&str) -> Vec<Pixels> {
        move |text: &str| {
            let count = text.chars().count();
            (0..=count).map(|ix| px(advance * ix as f32)).collect()
        }
    }

    #[test]
    fn detects_a_monospace_font_and_rejects_proportional_ones() {
        assert!(CellWidths::detect(monospace_starts(7.5)).is_some());
        let proportional = |text: &str| {
            let mut x = px(0.);
            let mut starts = vec![x];
            for c in text.chars() {
                x += if c == 'W' { px(11.) } else { px(6.) };
                starts.push(x);
            }
            starts
        };
        assert!(CellWidths::detect(proportional).is_none());

        // True monospace font whose non-dyadic f32 advance drifts past 0.01 px across 380 glyphs
        // (matching JetBrains Mono at 13px on DirectWrite: 7.8px + ~0.00003px/glyph rounding).
        let drifting_mono = |text: &str| {
            let count = text.chars().count();
            (0..=count)
                .map(|ix| px((7.8_f64 + 0.00003) as f32 * ix as f32))
                .collect()
        };
        assert!(CellWidths::detect(drifting_mono).is_some());

        // A real single-glyph kerning step (>= 0.02 px) must still be rejected.
        let kerned = |text: &str| {
            let mut x = 0.0_f64;
            let mut starts = vec![px(0.)];
            for (ix, _) in text.char_indices() {
                x += if ix == 5 { 7.83 } else { 7.8 };
                starts.push(px(x as f32));
            }
            starts
        };
        assert!(CellWidths::detect(kerned).is_none());
    }

    #[test]
    fn verifies_non_ascii_cells_once_and_rejects_wide_or_combining_characters() {
        let mut starts = monospace_starts(8.);
        let mut cells = CellWidths::detect(&mut starts).unwrap();
        let calls = std::cell::Cell::new(0);
        let mut counting = |text: &str| {
            calls.set(calls.get() + 1);
            starts(text)
        };
        assert!(cells.is_cell('č', &mut counting));
        assert!(cells.is_cell('č', &mut counting));
        assert_eq!(calls.get(), 1, "a verified character is cached");
        assert!(!cells.is_cell('\t', &mut counting));
        assert!(!cells.is_cell('\u{0301}', &mut counting), "combining mark");
        assert!(!cells.is_cell('漢', &mut counting), "wide script");
        assert!(!cells.is_cell('\u{00AD}', &mut counting), "soft hyphen");

        let mut fallback = |text: &str| {
            // A glyph from a fallback font that is wider than a cell.
            let count = text.chars().count();
            (0..=count).map(|ix| px(12. * ix as f32)).collect()
        };
        assert!(!cells.is_cell('Ω', &mut fallback));
    }

    #[test]
    fn shaped_windows_must_sit_on_the_cell_grid() {
        let on_grid = |text: &str| {
            text.char_indices()
                .enumerate()
                .map(|(column, (byte, _))| (byte, px(8. * column as f32)))
                .collect::<Vec<_>>()
        };
        let text = "SELECT čaj FROM t";
        let columns = text.chars().count() as f32;
        assert!(glyphs_on_grid(
            text,
            px(8.),
            on_grid(text),
            px(8. * columns)
        ));

        // A bold face one tenth of a pixel wider drifts off the grid.
        let wider: Vec<_> = text
            .char_indices()
            .enumerate()
            .map(|(column, (byte, _))| (byte, px(8.1 * column as f32)))
            .collect();
        assert!(!glyphs_on_grid(text, px(8.), wider, px(8.1 * columns)));
        // Right glyph positions but a different total width.
        assert!(!glyphs_on_grid(
            text,
            px(8.),
            on_grid(text),
            px(8. * columns + 2.)
        ));
        // Glyphs out of byte order, or inside a multi-byte character.
        let mut reversed = on_grid(text);
        reversed.swap(0, 1);
        assert!(!glyphs_on_grid(text, px(8.), reversed, px(8. * columns)));
        assert!(!glyphs_on_grid("č", px(8.), [(1, px(0.))], px(8.)));
    }

    #[test]
    fn ascii_lines_map_columns_to_bytes_directly() {
        let index = CellIndex::build("abc def".into(), px(10.), |_| true).unwrap();
        assert_eq!(index.columns(), 7);
        assert_eq!(index.width(), px(70.));
        assert_eq!(index.x_for_column(2), px(20.));
        assert_eq!(index.x_for_byte(3), px(30.));
        assert_eq!(index.byte_for_column(4), 4);
        assert_eq!(index.closest_byte_for_x(px(44.)), 4);
        assert_eq!(index.closest_byte_for_x(px(46.)), 5);
        assert_eq!(index.closest_byte_for_x(px(1000.)), 7);
        assert!(CellIndex::build("a\tb".into(), px(10.), |_| true).is_none());
    }

    #[test]
    fn non_ascii_lines_round_trip_through_checkpoints() {
        let text: String = "žluťoučký kůň úpěl ďábelské ódy "
            .chars()
            .cycle()
            .take(1000)
            .collect();
        let index = CellIndex::build(text.clone().into(), px(8.), |_| true).unwrap();
        assert_eq!(index.columns(), 1000);
        for (column, (byte, _)) in text.char_indices().enumerate() {
            assert_eq!(index.byte_for_column(column), byte);
            assert_eq!(index.column_for_byte(byte), column);
            assert_eq!(index.x_for_byte(byte), px(8. * column as f32));
        }
        assert_eq!(index.byte_for_column(1000), text.len());
        assert_eq!(index.column_for_byte(text.len()), 1000);
        assert!(CellIndex::build("a\u{0301}".into(), px(8.), |c| c != '\u{0301}').is_none());
    }

    #[test]
    fn tab_and_cjk_lines_compute_exact_positions_and_hit_testing() {
        // '中' = 14px (non-2:1 fallback like Consolas + YaHei), ASCII = 8px, tab_stop = 32px.
        let text = "中a\tbb\t汉";
        let index = CellIndex::build_with_layout(text.into(), px(8.), 32.0, |c| match c {
            '中' | '汉' => CellAdvance::Fixed(14.0),
            '\t' => CellAdvance::Tab,
            _ => CellAdvance::Fixed(8.0),
        })
        .unwrap();
        assert!(index.has_tabs());
        // '中' @ 0..3 -> [0, 14)
        // 'a'  @ 3..4 -> [14, 22)
        // '\t' @ 4..5 -> [22, 32)
        // 'b'  @ 5..6 -> [32, 40)
        // 'b'  @ 6..7 -> [40, 48)
        // '\t' @ 7..8 -> [48, 64)
        // '汉' @ 8..11 -> [64, 78)
        assert_eq!(index.x_for_byte(0), px(0.));
        assert_eq!(index.x_for_byte(3), px(14.));
        assert_eq!(index.x_for_byte(4), px(22.));
        assert_eq!(index.x_for_byte(5), px(32.));
        assert_eq!(index.x_for_byte(7), px(48.));
        assert_eq!(index.x_for_byte(8), px(64.));
        assert_eq!(index.width(), px(78.));
        assert_eq!(index.closest_byte_for_x(px(6.)), 0);
        assert_eq!(index.closest_byte_for_x(px(10.)), 3);
        assert_eq!(index.closest_byte_for_x(px(28.)), 5);
        assert_eq!(index.closest_byte_for_x(px(70.)), 8);
        assert_eq!(index.closest_byte_for_x(px(75.)), 11);

        // Window starting at "a\tbb" (byte 3..7, base_x = 14px, width = 34px).
        let window_glyphs = [(0, px(0.)), (1, px(8.)), (2, px(18.)), (3, px(26.))];
        assert!(index.glyphs_match(3..7, window_glyphs, px(34.)));
        // Mismatched fallback width (e.g. bold drift) must be rejected.
        let drifted = [(0, px(0.)), (1, px(8.)), (2, px(18.5)), (3, px(26.5))];
        assert!(!index.glyphs_match(3..7, drifted, px(34.5)));

        // Window byte range stays on valid UTF-8 boundaries and covers visible x.
        let long_cjk: String = "中ab\t".repeat(400);
        let long_index =
            CellIndex::build_with_layout(long_cjk.clone().into(), px(8.), 32.0, |c| match c {
                '中' => CellAdvance::Fixed(14.0),
                '\t' => CellAdvance::Tab,
                _ => CellAdvance::Fixed(8.0),
            })
            .unwrap();
        let range = long_index.window_byte_range(&(px(4000.)..px(4800.)));
        assert!(long_cjk.is_char_boundary(range.start));
        assert!(long_cjk.is_char_boundary(range.end));
        assert!(long_index.x_for_byte(range.start) <= px(4000.));
        assert!(long_index.x_for_byte(range.end) >= px(4800.));
        assert!(range.len() < long_cjk.len());
    }

    #[test]
    fn cell_widths_measures_uniform_cjk_and_rejects_mixed_or_zero_tab_stop() {
        let mut mixed = |text: &str| {
            let mut x = 0.0_f32;
            let mut starts = vec![px(0.)];
            for c in text.chars() {
                x += if c == '中' { 14.0 } else { 8.0 };
                starts.push(px(x));
            }
            starts
        };
        let mut cells = CellWidths::detect(&mut mixed).unwrap();
        assert_eq!(
            cells.cell_advance('中', 32.0, &mut mixed),
            CellAdvance::Fixed(14.0)
        );
        assert_eq!(cells.cell_advance('\t', 32.0, &mut mixed), CellAdvance::Tab);
        assert_eq!(
            cells.cell_advance('\t', 0.0, &mut mixed),
            CellAdvance::Variable
        );
        // Existing is_cell contract remains strictly 1-cell only.
        assert!(!cells.is_cell('中', &mut mixed));
        assert!(!cells.is_cell('\t', &mut mixed));
    }

    #[test]
    fn wide_cjk_slight_advance_mismatch_uses_override_instead_of_drifting() {
        let text = "中汉".repeat(500);
        let index = CellIndex::build_with_layout(text.into(), px(8.), 32.0, |c| match c {
            '中' => CellAdvance::Fixed(14.0),
            '汉' => CellAdvance::Fixed(14.009),
            _ => CellAdvance::Fixed(8.0),
        })
        .unwrap();
        let expected_total = 500.0 * (14.0 + 14.009);
        assert!(
            (f64::from(f32::from(index.width())) - expected_total).abs() < 0.01,
            "expected {expected_total}, got {:?}",
            index.width()
        );
    }

    #[test]
    fn x_for_byte_returns_left_edge_for_interior_utf8_bytes() {
        let index = CellIndex::build_with_layout("中a".into(), px(8.), 32.0, |c| match c {
            '中' => CellAdvance::Fixed(14.0),
            _ => CellAdvance::Fixed(8.0),
        })
        .unwrap();
        assert_eq!(index.x_for_byte(0), px(0.));
        assert_eq!(index.x_for_byte(1), px(0.));
        assert_eq!(index.x_for_byte(2), px(0.));
        assert_eq!(index.x_for_byte(3), px(14.));
        assert_eq!(index.x_for_byte(4), px(22.));
    }
}
