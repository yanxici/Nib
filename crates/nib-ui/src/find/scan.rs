//! Literal search on byte-indexed Rope slices (including borrowed `&str`).
//! Windowing, checkpoints and per-character sigma folding follow Portix 4.0.2
//! `portix-editor/src/{search,search_scan,replace}.rs` (MIT). The scanner also
//! streams the untouched gaps, so replacement needs neither a range list nor
//! a second traversal of the input.
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use memchr::memmem::{Finder, FinderRev};
use ropey::{Rope, RopeBuilder, RopeSlice};

pub(super) const CHUNK_BYTES: usize = 128 * 1024;
const WINDOW: usize = 5000;
const STRIDE: usize = WINDOW / 2;

#[derive(Default)]
pub(super) struct Catalog {
    pub total: usize,
    pub matched_bytes: usize,
    // Entry i is the byte offset of hit i * STRIDE, not a local window index.
    pub checkpoints: Vec<usize>,
}

pub(super) struct Hits {
    pub catalog: Arc<Catalog>,
    pub start: usize,
    pub current: usize,
    pub ranges: Vec<Range<usize>>,
}

fn fold_char(ch: char) -> impl Iterator<Item = char> {
    ch.to_lowercase().map(|c| if c == 'ς' { 'σ' } else { c })
}

// Build an offset map only if the UTF-8 lengths actually change. Never allow a
// match to consume half of a lowercase expansion (e.g. İ -> i + combining dot).
fn lowercase(raw: &str, folded: &mut String, offsets: &mut Vec<usize>) {
    folded.clear();
    offsets.clear();
    if raw.is_ascii() {
        folded.push_str(raw);
        folded.make_ascii_lowercase();
        return;
    }
    if folded.capacity() < raw.len() {
        folded.reserve(raw.len() - folded.capacity());
    }
    for (offset, ch) in raw.char_indices() {
        if ch.is_ascii() {
            folded.push(ch.to_ascii_lowercase());
            if !offsets.is_empty() {
                offsets.push(offset);
            }
            continue;
        }
        // CJK unified ideographs are caseless and dominate non-ASCII logs/prose;
        // skipping `char::to_lowercase` avoids building a case iterator per glyph.
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch) {
            folded.push(ch);
            if !offsets.is_empty() {
                offsets.push(offset);
                offsets.resize(folded.len(), usize::MAX);
            }
            continue;
        }
        folded.extend(fold_char(ch));
        if offsets.is_empty() && folded.len() == offset + ch.len_utf8() {
            continue;
        }
        if offsets.is_empty() {
            offsets.reserve(raw.len() + 1);
            offsets.extend(0..offset);
        }
        offsets.push(offset);
        offsets.resize(folded.len(), usize::MAX);
    }
    if !offsets.is_empty() {
        offsets.push(raw.len());
    }
}

fn boundary(text: RopeSlice<'_>, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Visit a gap followed by a match, or just the remaining gap at a chunk end.
/// Returning false stops the scan, including a sparse-window refill, immediately.
fn scan(
    text: RopeSlice<'_>,
    mut base: usize,
    query: &str,
    match_case: bool,
    cancel: &AtomicBool,
    mut visit: impl FnMut(&str, Option<Range<usize>>) -> bool,
) {
    if query.is_empty() || cancel.load(Ordering::Relaxed) {
        return;
    }
    let lower;
    let (needle, span) = if match_case {
        (query, query.len())
    } else {
        lower = query.chars().flat_map(fold_char).collect::<String>();
        // Each folded scalar can have consumed at most four source bytes.
        (lower.as_str(), lower.chars().count().saturating_mul(4))
    };
    let finder = Finder::new(needle.as_bytes());
    let mut raw = String::new();
    let mut folded = String::new();
    let mut offsets = Vec::new();
    while base < text.len() && !cancel.load(Ordering::Relaxed) {
        // Own starts in [base, stop); include enough lookahead to finish any
        // such match. Let long needles enlarge the stride too, to stay linear.
        let stop = boundary(text, base.saturating_add(CHUNK_BYTES.max(span)));
        let end = boundary(text, stop.saturating_add(span));
        let slice = text.slice(base..end);
        let original = slice.as_str().unwrap_or_else(|| {
            raw.clear();
            raw.extend(slice.chunks());
            &raw
        });
        let bytes = if match_case {
            original.as_bytes()
        } else {
            lowercase(original, &mut folded, &mut offsets);
            folded.as_bytes()
        };
        let source_offset = |pos| {
            if offsets.is_empty() {
                pos
            } else {
                offsets[pos]
            }
        };
        let mut cursor = 0;
        let mut consumed = 0;
        while let Some(relative) = finder.find(&bytes[cursor..]) {
            let pos = cursor + relative;
            let next = pos + needle.len();
            let start = source_offset(pos);
            let finish = source_offset(next);
            if start == usize::MAX || finish == usize::MAX {
                cursor = pos + 1;
                continue;
            }
            if base + start >= stop {
                break;
            }
            if !visit(
                &original[consumed..start],
                Some(base + start..base + finish),
            ) {
                return;
            }
            consumed = finish;
            cursor = next;
        }
        if consumed < stop - base && !visit(&original[consumed..stop - base], None) {
            return;
        }
        base = stop.max(base + consumed);
    }
}

pub(super) fn search(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    cached: Option<Arc<Catalog>>,
    target: isize,
    cancel: &AtomicBool,
) -> Option<Hits> {
    let mut ranges = Vec::new();
    let catalog = cached.unwrap_or_else(|| {
        let mut catalog = Catalog::default();
        scan(text, 0, query, match_case, cancel, |_, hit| {
            if let Some(hit) = hit {
                if catalog.total.is_multiple_of(STRIDE) {
                    catalog.checkpoints.push(hit.start);
                }
                catalog.total += 1;
                catalog.matched_bytes += hit.len();
                if ranges.len() < WINDOW {
                    ranges.push(hit);
                }
            }
            true
        });
        Arc::new(catalog)
    });
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let current = target.rem_euclid(catalog.total.max(1) as isize) as usize;
    let mut start = 0;
    if catalog.total > 0 && current >= ranges.len() {
        // Keep room on both sides so alternating next/previous at a boundary
        // does not keep rescanning the same page.
        let checkpoint = current.saturating_sub(STRIDE / 2) / STRIDE;
        start = checkpoint * STRIDE;
        let offset = catalog.checkpoints[checkpoint];
        let wanted = WINDOW.min(catalog.total - start);
        ranges.clear();
        scan(text, offset, query, match_case, cancel, |_, hit| {
            if let Some(hit) = hit {
                ranges.push(hit);
            }
            ranges.len() < wanted
        });
    }
    (!cancel.load(Ordering::Relaxed)).then_some(Hits {
        catalog,
        start,
        current,
        ranges,
    })
}

/// WPS-style directional step from a byte offset rather than a remembered list
/// index. Forward finds the first match starting at or after `from_byte`;
/// backward finds the last match ending at or before it. Both wrap at file end /
/// start. Reuses the catalog checkpoints to scan at most one checkpoint stride
/// plus the page window, so multi-million-hit logs never rescan from byte zero.
#[cfg(test)]
pub(super) fn search_anchored(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    cached: Option<Arc<Catalog>>,
    from_byte: usize,
    forward: bool,
    cancel: &AtomicBool,
) -> Option<Hits> {
    let catalog = match cached {
        Some(catalog) => catalog,
        None => search(text, query, match_case, None, 0, cancel)?.catalog,
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if catalog.total == 0 {
        return Some(Hits {
            catalog,
            start: 0,
            current: 0,
            ranges: Vec::new(),
        });
    }
    let target = ordinal_near(
        text, query, match_case, &catalog, from_byte, forward, cancel,
    )?;
    search(text, query, match_case, Some(catalog), target, cancel)
}

/// Like search_anchored but lands on a first match at/after `from_byte` used
/// when typing a fresh query (query edits keep focus on the match under the
/// cursor rather than skipping past a selection that the search itself made).
pub(super) fn search_from(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    cached: Option<Arc<Catalog>>,
    from_byte: usize,
    cancel: &AtomicBool,
) -> Option<Hits> {
    let catalog = match cached {
        Some(catalog) => catalog,
        None => search(text, query, match_case, None, 0, cancel)?.catalog,
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if catalog.total == 0 {
        return Some(Hits {
            catalog,
            start: 0,
            current: 0,
            ranges: Vec::new(),
        });
    }
    let target = ordinal_from(text, query, match_case, &catalog, from_byte, cancel)?;
    search(text, query, match_case, Some(catalog), target, cancel)
}

pub(super) enum StepScan {
    Found(Range<usize>),
    NotFound,
    ExhaustedBudget,
}

/// Pure cursor-anchored forward step: first match starting at or after
/// `from_byte`, wrapping to the very first match in the document if none exists
/// below. Stops scanning at the first hit — never scans the whole file up front.
pub(super) fn next_from(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    from_byte: usize,
    cancel: &AtomicBool,
) -> Option<Range<usize>> {
    match next_from_limited(text, query, match_case, from_byte, usize::MAX, cancel) {
        StepScan::Found(hit) => Some(hit),
        StepScan::NotFound | StepScan::ExhaustedBudget => None,
    }
}

/// Budgeted variant of `next_from` so large-document UI clicks can probe nearby
/// matches synchronously and hand off long gaps to a cancellable background job.
pub(super) fn next_from_limited(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    from_byte: usize,
    max_bytes: usize,
    cancel: &AtomicBool,
) -> StepScan {
    if query.is_empty() || cancel.load(Ordering::Relaxed) {
        return StepScan::NotFound;
    }
    let start = boundary(text, from_byte);
    let mut visited = 0usize;
    let mut found = None;
    let mut exhausted = false;
    let probe = |base: usize,
                 budget: usize,
                 found: &mut Option<Range<usize>>,
                 visited: &mut usize,
                 exhausted: &mut bool| {
        if budget == 0 {
            *exhausted = true;
            return;
        }
        let mut local_visited = 0usize;
        scan(text, base, query, match_case, cancel, |gap, hit| {
            local_visited = local_visited.saturating_add(gap.len());
            if let Some(hit) = hit {
                local_visited = local_visited.saturating_add(hit.len());
                *found = Some(hit);
                return false;
            }
            if local_visited >= budget {
                *exhausted = true;
                return false;
            }
            true
        });
        *visited = visited.saturating_add(local_visited);
    };
    probe(start, max_bytes, &mut found, &mut visited, &mut exhausted);
    if let Some(hit) = found {
        return StepScan::Found(hit);
    }
    if cancel.load(Ordering::Relaxed) {
        return StepScan::NotFound;
    }
    if exhausted {
        return StepScan::ExhaustedBudget;
    }
    if start > 0 {
        let remaining = max_bytes.saturating_sub(visited);
        probe(0, remaining, &mut found, &mut visited, &mut exhausted);
        if let Some(hit) = found {
            return StepScan::Found(hit);
        }
        if exhausted && !cancel.load(Ordering::Relaxed) {
            return StepScan::ExhaustedBudget;
        }
    }
    StepScan::NotFound
}

/// Upper bound on how many source bytes a match of `query` can span.
pub(super) fn max_match_span(query: &str, match_case: bool) -> usize {
    if match_case {
        query.len()
    } else {
        // Each folded scalar can have consumed at most four source bytes.
        query.chars().flat_map(fold_char).count().saturating_mul(4)
    }
}

/// Reverse chunked literal search ending at or before `limit_end` (char boundary).
/// Uses `memchr::memmem::FinderRev` on 128 KiB chunks with overlap `span - 1`
/// so cross-chunk matches and Unicode case-folding boundaries stay exact.
fn rfind_before_limited(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    limit_end: usize,
    budget: &mut usize,
    cancel: &AtomicBool,
) -> StepScan {
    let lower;
    let (needle, span) = if match_case {
        (query, query.len())
    } else {
        lower = query.chars().flat_map(fold_char).collect::<String>();
        // Each folded scalar can have consumed at most four source bytes.
        (lower.as_str(), lower.chars().count().saturating_mul(4))
    };
    if needle.is_empty() {
        return StepScan::NotFound;
    }
    let rev = FinderRev::new(needle.as_bytes());
    let min_window = if match_case { needle.len() } else { 1 };
    let overlap = span.saturating_sub(1);
    let chunk_cap = CHUNK_BYTES.max(span);
    let mut raw = String::new();
    let mut folded = String::new();
    let mut offsets = Vec::new();
    let mut window_end = boundary(text, limit_end);

    while window_end >= min_window && !cancel.load(Ordering::Relaxed) {
        if *budget == 0 || (*budget < span && window_end > *budget) {
            return StepScan::ExhaustedBudget;
        }
        let step = chunk_cap.min(*budget);
        let slice_start = boundary(text, window_end.saturating_sub(step));
        let slice_len = window_end.saturating_sub(slice_start);
        *budget = budget.saturating_sub(slice_len);

        let slice = text.slice(slice_start..window_end);
        let original = slice.as_str().unwrap_or_else(|| {
            raw.clear();
            raw.extend(slice.chunks());
            &raw
        });
        let bytes = if match_case {
            offsets.clear();
            original.as_bytes()
        } else {
            lowercase(original, &mut folded, &mut offsets);
            folded.as_bytes()
        };
        let source_offset = |pos| {
            if offsets.is_empty() {
                pos
            } else {
                offsets[pos]
            }
        };

        let mut search_end = bytes.len();
        while let Some(pos) = rev.rfind(&bytes[..search_end]) {
            let next = pos + needle.len();
            let start = source_offset(pos);
            let finish = source_offset(next);
            if start != usize::MAX && finish != usize::MAX {
                return StepScan::Found(slice_start + start..slice_start + finish);
            }
            match next.checked_sub(1) {
                Some(prev_end) => search_end = prev_end,
                None => break,
            }
        }
        if slice_start == 0 {
            return StepScan::NotFound;
        }
        if step < chunk_cap {
            return StepScan::ExhaustedBudget;
        }
        // `slice_start <= window_end - chunk_cap <= window_end - span`, so
        // `slice_start + overlap <= window_end - 1` guarantees strict progress.
        let next_end = boundary(text, slice_start.saturating_add(overlap));
        if next_end >= window_end {
            return StepScan::NotFound;
        }
        window_end = next_end;
    }
    StepScan::NotFound
}

/// Pure cursor-anchored backward step: last match ending at or before
/// `from_byte`, wrapping to the last match in the document if none qualifies.
pub(super) fn prev_from(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    from_byte: usize,
    cancel: &AtomicBool,
) -> Option<Range<usize>> {
    match prev_from_limited(text, query, match_case, from_byte, usize::MAX, cancel) {
        StepScan::Found(hit) => Some(hit),
        StepScan::NotFound | StepScan::ExhaustedBudget => None,
    }
}

/// Budgeted variant of `prev_from` using reverse chunk scanning.
pub(super) fn prev_from_limited(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    from_byte: usize,
    max_bytes: usize,
    cancel: &AtomicBool,
) -> StepScan {
    if query.is_empty() || cancel.load(Ordering::Relaxed) {
        return StepScan::NotFound;
    }
    let from_byte = boundary(text, from_byte);
    let mut budget = max_bytes;
    match rfind_before_limited(text, query, match_case, from_byte, &mut budget, cancel) {
        StepScan::Found(hit) => return StepScan::Found(hit),
        StepScan::ExhaustedBudget => return StepScan::ExhaustedBudget,
        StepScan::NotFound => {}
    }
    if from_byte < text.len() && !cancel.load(Ordering::Relaxed) {
        return rfind_before_limited(text, query, match_case, text.len(), &mut budget, cancel);
    }
    StepScan::NotFound
}

/// Ordinal of a known match using catalog checkpoints; scans at most one
/// checkpoint stride (2,500 hits) rather than the whole document.
pub(super) fn ordinal_for_hit(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    catalog: &Catalog,
    target: &Range<usize>,
    cancel: &AtomicBool,
) -> Option<usize> {
    if catalog.total == 0 || catalog.checkpoints.is_empty() {
        return None;
    }
    let k = catalog
        .checkpoints
        .partition_point(|&c| c <= target.start)
        .saturating_sub(1);
    let base_off = catalog.checkpoints.get(k).copied().unwrap_or(0);
    let mut ord = k * STRIDE;
    let mut found = None;
    scan(text, base_off, query, match_case, cancel, |_, hit| {
        if let Some(hit) = hit {
            if hit.start >= target.start {
                if hit.start == target.start && hit.end == target.end {
                    found = Some(ord);
                }
                return false;
            }
            ord += 1;
        }
        true
    });
    found
}

fn bracket_checkpoint(catalog: &Catalog, from_byte: usize) -> (usize, usize) {
    let k = match catalog.checkpoints.binary_search(&from_byte) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    (k * STRIDE, catalog.checkpoints.get(k).copied().unwrap_or(0))
}

fn ordinal_from(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    catalog: &Catalog,
    from_byte: usize,
    cancel: &AtomicBool,
) -> Option<isize> {
    let (mut ord, base_off) = bracket_checkpoint(catalog, from_byte);
    let mut found = None;
    scan(text, base_off, query, match_case, cancel, |_, hit| {
        if let Some(hit) = hit {
            if hit.start >= from_byte {
                found = Some(ord as isize);
                return false;
            }
            ord += 1;
        }
        true
    });
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(found.unwrap_or(0))
}

#[cfg(test)]
fn ordinal_near(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    catalog: &Catalog,
    from_byte: usize,
    forward: bool,
    cancel: &AtomicBool,
) -> Option<isize> {
    if forward {
        return ordinal_from(text, query, match_case, catalog, from_byte, cancel);
    }
    let (base_ord, base_off) = bracket_checkpoint(catalog, from_byte);
    let mut ord = base_ord;
    let mut last = None;
    scan(text, base_off, query, match_case, cancel, |_, hit| {
        if let Some(hit) = hit {
            // Hits from scan() never overlap and are strictly ordered. Once a
            // match starts past from_byte, no later match can end before it.
            if hit.start > from_byte {
                return false;
            }
            if hit.end <= from_byte {
                last = Some(ord as isize);
            }
            ord += 1;
        }
        true
    });
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    // If the first hit at the checkpoint already crosses from_byte, the match
    // immediately before the checkpoint ends <= checkpoints[k] <= from_byte.
    Some(last.unwrap_or_else(|| {
        if base_ord > 0 {
            (base_ord - 1) as isize
        } else {
            (catalog.total - 1) as isize
        }
    }))
}

#[derive(Debug)]
pub(super) struct TooLarge;

pub(super) fn replace_all(
    text: RopeSlice<'_>,
    query: &str,
    match_case: bool,
    replacement: &str,
    cancel: &AtomicBool,
    limit: usize,
) -> Result<Option<Rope>, TooLarge> {
    if query.is_empty() || (match_case && query == replacement) {
        return Ok(None);
    }
    let mut builder = RopeBuilder::new();
    let mut written = 0usize;
    let mut matched = false;
    scan(text, 0, query, match_case, cancel, |gap, hit| {
        let insert = if hit.is_some() { replacement } else { "" };
        written = written
            .saturating_add(gap.len())
            .saturating_add(insert.len());
        if written > limit || cancel.load(Ordering::Relaxed) {
            return false;
        }
        builder.append(gap);
        if hit.is_some() {
            matched = true;
            builder.append(insert);
        }
        true
    });
    if written > limit {
        return Err(TooLarge);
    }
    Ok((matched && !cancel.load(Ordering::Relaxed)).then(|| builder.finish()))
}

#[cfg(test)]
mod anchor_tests {
    use super::*;

    #[test]
    fn anchored_steps_follow_cursor_across_checkpoints_and_wrap() {
        let rope = Rope::from("中 hit x\n".repeat(6000).as_str());
        let cancel = AtomicBool::new(false);
        // Cursor sits between hit #3100 and #3101 (each line is 10 bytes: "中 "=4, "hit"=3, " x\n"=3).
        let cursor = 3100 * 10 + 9;
        let next =
            search_anchored((&rope).into(), "hit", true, None, cursor, true, &cancel).unwrap();
        assert_eq!(next.current, 3101);
        let prev = search_anchored(
            (&rope).into(),
            "hit",
            true,
            Some(next.catalog.clone()),
            next.ranges[next.current - next.start].start,
            false,
            &cancel,
        )
        .unwrap();
        assert_eq!(prev.current, 3100);
        // At end of file forward wraps to the very first hit.
        let wrapped = search_anchored(
            (&rope).into(),
            "hit",
            true,
            Some(prev.catalog.clone()),
            rope.len(),
            true,
            &cancel,
        )
        .unwrap();
        assert_eq!(wrapped.current, 0);
        assert_eq!(wrapped.ranges[0], 4..7);
        // At start of file backward wraps to the last hit.
        let back = search_anchored((&rope).into(), "hit", true, None, 0, false, &cancel).unwrap();
        assert_eq!(back.current, 5999);
        // Fresh query typing from inside a cursor position does not skip a match starting at cursor.
        let fresh = search_from((&rope).into(), "hit", true, None, 2, &cancel).unwrap();
        assert_eq!(fresh.current, 0);
    }
}

#[cfg(test)]
mod cursor_step_tests {
    use super::*;
    #[test]
    fn cursor_steps_forward_backward_and_wrap_exactly() {
        let text = "foo bar foo baz foo\n".repeat(20);
        let cancel = AtomicBool::new(false);
        let n = next_from(text.as_str().into(), "foo", true, 4, &cancel).unwrap();
        assert_eq!(n, 8..11);
        let p = prev_from(text.as_str().into(), "foo", true, n.start, &cancel).unwrap();
        assert_eq!(p, 0..3);
        let last = text.rfind("foo").unwrap();
        let w = next_from(text.as_str().into(), "foo", true, last + 3, &cancel).unwrap();
        assert_eq!(w, 0..3);
        let wb = prev_from(text.as_str().into(), "foo", true, 0, &cancel).unwrap();
        assert_eq!(wb.start, last);
    }

    #[test]
    fn replace_all_noop_match_case_returns_none() {
        let cancel = AtomicBool::new(false);
        assert!(
            replace_all("foo bar".into(), "foo", true, "foo", &cancel, 1024)
                .unwrap()
                .is_none()
        );
        // Case-insensitive replace with differing case is still a real edit.
        let edited = replace_all("FOO bar".into(), "foo", false, "foo", &cancel, 1024)
            .unwrap()
            .unwrap();
        assert_eq!(edited.to_string(), "foo bar");
    }

    #[test]
    fn rfind_before_limited_does_not_exhaust_when_remainder_fits_budget() {
        let cancel = AtomicBool::new(false);
        // Match span is 6 bytes, window_end is 5 bytes, budget is 5 bytes:
        // the entire prefix fits inside the remaining budget and must report NotFound.
        let res = prev_from_limited("hello".into(), "abcdef", true, 5, 5, &cancel);
        assert!(matches!(res, StepScan::NotFound));
        assert_eq!(max_match_span("abc", true), 3);
        assert_eq!(max_match_span("İ", false), 8);
    }
}
