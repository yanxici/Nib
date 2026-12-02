use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use nib_core::BufferSnapshot;

const BLOCK_LINES: usize = 512;

#[derive(Clone, Copy, Debug)]
pub struct WrapSegment {
    pub start: usize,
    pub end: usize,
}

pub struct WrapEdit {
    pub start_line: usize,
    pub new_end_line: usize,
    pub new_line_count: usize,
}

#[derive(Clone)]
pub struct WrapIndex {
    pub revision: u64,
    pub width_cells: usize,
    line_count: usize,
    counts: Vec<u32>,
    hidden: Vec<bool>,
    block_prefix: Vec<usize>,
    total: usize,
}

impl WrapIndex {
    pub fn build_with_hidden(
        snapshot: &BufferSnapshot,
        revision: u64,
        width_cells: usize,
        hidden: &[bool],
        current: &impl Fn() -> bool,
    ) -> Option<Self> {
        let line_count = snapshot.len_lines();
        let mut counts = Vec::with_capacity(line_count);
        for line in 0..line_count {
            if line % 1024 == 0 && !current() {
                return None;
            }
            let text = snapshot.line_text(line).unwrap_or_default();
            counts.push(segments_for_line(&text, width_cells).len() as u32);
        }
        let mut index = Self {
            revision,
            width_cells,
            line_count,
            counts,
            hidden: normalize_hidden(hidden, line_count),
            block_prefix: Vec::new(),
            total: 0,
        };
        index.rebuild_total();
        index.rebuild_blocks();
        Some(index)
    }

    pub fn line_count(&self) -> usize {
        self.line_count
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.hidden.get(line).copied().unwrap_or(false)
    }

    pub fn total_rows(&self) -> usize {
        self.total.max(1)
    }

    pub fn row_for_line(&self, line: usize) -> usize {
        if self.counts.is_empty() {
            return 0;
        }
        let line = line.min(self.line_count.saturating_sub(1));
        let block = line / BLOCK_LINES;
        let mut row = self.block_prefix.get(block).copied().unwrap_or(0);
        let start = block * BLOCK_LINES;
        for (offset, count) in self.counts[start..line].iter().enumerate() {
            if !self.hidden.get(start + offset).copied().unwrap_or(false) {
                row += *count as usize;
            }
        }
        row
    }

    pub fn line_for_row(&self, row: usize) -> usize {
        if self.counts.is_empty() {
            return 0;
        }
        let row = row.min(self.total.saturating_sub(1));
        let block = self
            .block_prefix
            .partition_point(|prefix| *prefix <= row)
            .saturating_sub(1);
        let mut remaining = row.saturating_sub(self.block_prefix[block]);
        let start = block * BLOCK_LINES;
        let end = (start + BLOCK_LINES).min(self.line_count);
        for (offset, value) in self.counts[start..end].iter().enumerate() {
            if self.hidden.get(start + offset).copied().unwrap_or(false) {
                continue;
            }
            let count = (*value).max(1) as usize;
            if remaining < count {
                return start + offset;
            }
            remaining -= count;
        }
        self.line_count.saturating_sub(1)
    }

    pub fn apply_change(
        &mut self,
        snapshot: &BufferSnapshot,
        revision: u64,
        width_cells: usize,
        edit: WrapEdit,
        hidden: &[bool],
    ) -> bool {
        let WrapEdit {
            start_line,
            new_end_line,
            new_line_count,
        } = edit;
        if width_cells != self.width_cells
            || start_line >= self.counts.len()
            || new_end_line < start_line
        {
            return false;
        }
        let new_len = new_end_line - start_line + 1;
        let delta = new_line_count as isize - self.line_count as isize;
        let old_len_signed = new_len as isize - delta;
        if old_len_signed <= 0 {
            return false;
        }
        let old_len = old_len_signed as usize;
        if start_line + old_len > self.counts.len() {
            return false;
        }
        let mut new_counts = Vec::with_capacity(new_len);
        for line in start_line..=new_end_line {
            let text = snapshot.line_text(line).unwrap_or_default();
            new_counts.push(segments_for_line(&text, width_cells).len() as u32);
        }
        self.counts
            .splice(start_line..start_line + old_len, new_counts);
        self.line_count = new_line_count;
        self.hidden = normalize_hidden(hidden, new_line_count);
        self.revision = revision;
        self.rebuild_blocks();
        true
    }

    pub fn set_hidden(&mut self, hidden: &[bool]) {
        self.hidden = normalize_hidden(hidden, self.line_count);
        self.rebuild_total();
        self.rebuild_blocks();
    }

    fn rebuild_total(&mut self) {
        self.total = self
            .counts
            .iter()
            .enumerate()
            .filter(|(line, _)| !self.hidden.get(*line).copied().unwrap_or(false))
            .map(|(_, count)| *count as usize)
            .sum();
    }

    fn rebuild_blocks(&mut self) {
        let blocks = self.counts.len().div_ceil(BLOCK_LINES);
        self.block_prefix.clear();
        self.block_prefix.reserve(blocks);
        let mut sum = 0usize;
        for block in 0..blocks {
            self.block_prefix.push(sum);
            let start = block * BLOCK_LINES;
            let end = (start + BLOCK_LINES).min(self.counts.len());
            sum += self.counts[start..end]
                .iter()
                .enumerate()
                .filter(|(offset, _)| !self.hidden.get(start + offset).copied().unwrap_or(false))
                .map(|(_, count)| *count as usize)
                .sum::<usize>();
        }
        self.total = sum;
    }
}

fn normalize_hidden(hidden: &[bool], line_count: usize) -> Vec<bool> {
    let mut result = vec![false; line_count];
    for (target, source) in result.iter_mut().zip(hidden.iter().copied()) {
        *target = source;
    }
    result
}

pub fn segments_for_line(text: &str, width_cells: usize) -> Vec<WrapSegment> {
    let width_cells = width_cells.max(1);
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![WrapSegment { start: 0, end: 0 }];
    }
    let mut segments = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let mut cells = 0usize;
        let mut last_break = None;
        let mut index = start;
        while index < chars.len() {
            let cells_here = char_cells(chars[index]);
            if cells + cells_here > width_cells && index > start {
                break;
            }
            cells += cells_here;
            if is_break_char(chars[index]) {
                last_break = Some(index + 1);
            }
            index += 1;
        }
        if index >= chars.len() {
            segments.push(WrapSegment {
                start,
                end: chars.len(),
            });
            break;
        }
        let cut = last_break
            .filter(|cut| *cut > start)
            .unwrap_or(index)
            .clamp(start + 1, chars.len());
        segments.push(WrapSegment { start, end: cut });
        start = cut;
    }
    if segments.is_empty() {
        segments.push(WrapSegment { start: 0, end: 0 });
    }
    segments
}

pub fn segment_index_for_column(segments: &[WrapSegment], column: usize) -> (usize, usize) {
    for (index, segment) in segments.iter().enumerate() {
        if column < segment.end || index == segments.len() - 1 {
            return (index, column.saturating_sub(segment.start));
        }
    }
    (0, column)
}

pub fn column_for_visual_x(text: &str, cells: usize) -> usize {
    let mut used = 0usize;
    let mut column = 0usize;
    for character in text.chars() {
        let width = char_cells(character);
        if used + width > cells {
            break;
        }
        used += width;
        column += 1;
    }
    column
}

pub fn char_cells(character: char) -> usize {
    let code = character as u32;
    if character == '\t' {
        return 4;
    }
    if matches!(
        code,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
            | 0x200B..=0x200F
            | 0xFEFF
    ) {
        return 0;
    }
    if matches!(
        code,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    ) {
        return 2;
    }
    1
}

fn is_break_char(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '-' | '_' | '/' | '\\' | '.' | ',' | ';' | ':' | ')' | ']' | '}' | '>'
        )
}

pub struct WrapRequest {
    pub generation: u64,
    pub revision: u64,
    pub width_cells: usize,
    pub snapshot: BufferSnapshot,
    pub hidden: Vec<bool>,
}

pub struct WrapResponse {
    pub generation: u64,
    pub revision: u64,
    pub width_cells: usize,
    pub index: WrapIndex,
}

pub struct WrapService {
    requests: Option<Sender<WrapRequest>>,
    responses: Receiver<WrapResponse>,
    generation: Arc<AtomicU64>,
    worker: Option<JoinHandle<()>>,
}

impl WrapService {
    pub fn new() -> Self {
        let (request_tx, request_rx) = mpsc::channel();
        let (response_tx, response_rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let worker_generation = generation.clone();
        let worker = thread::Builder::new()
            .name("nib-wrap".to_string())
            .spawn(move || wrap_worker(request_rx, response_tx, worker_generation))
            .ok();
        Self {
            requests: Some(request_tx),
            responses: response_rx,
            generation,
            worker,
        }
    }

    pub fn request(&self, request: WrapRequest) -> bool {
        self.generation.store(request.generation, Ordering::Release);
        self.requests
            .as_ref()
            .is_some_and(|requests| requests.send(request).is_ok())
    }

    pub fn cancel(&self, generation: u64) {
        self.generation
            .store(generation.wrapping_add(1), Ordering::Release);
    }

    pub fn try_recv(&self) -> Option<WrapResponse> {
        self.responses.try_recv().ok()
    }
}

impl Drop for WrapService {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Release);
        self.requests.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn wrap_worker(
    requests: Receiver<WrapRequest>,
    responses: Sender<WrapResponse>,
    generation: Arc<AtomicU64>,
) {
    while let Ok(request) = requests.recv() {
        let wanted = request.generation;
        let current = || generation.load(Ordering::Acquire) == wanted;
        let Some(index) = WrapIndex::build_with_hidden(
            &request.snapshot,
            request.revision,
            request.width_cells,
            &request.hidden,
            &current,
        ) else {
            continue;
        };
        let _ = responses.send(WrapResponse {
            generation: wanted,
            revision: request.revision,
            width_cells: request.width_cells,
            index,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nib_core::Buffer;

    #[test]
    fn wraps_ascii_and_cjk_by_cells() {
        assert_eq!(
            segments_for_line("abcdef", 4)
                .iter()
                .map(|segment| (segment.start, segment.end))
                .collect::<Vec<_>>(),
            vec![(0, 4), (4, 6)]
        );
        let wide = segments_for_line("你好世界", 4);
        assert_eq!(wide.len(), 2);
        assert_eq!((wide[0].start, wide[0].end), (0, 2));
        assert_eq!(char_cells('你'), 2);
        assert_eq!(char_cells('a'), 1);
    }

    #[test]
    fn prefers_whitespace_breaks() {
        let segments = segments_for_line("hello world again", 8);
        assert_eq!((segments[0].start, segments[0].end), (0, 6));
        assert_eq!(segments[1].start, 6);
    }

    #[test]
    fn index_maps_rows_and_applies_edits() {
        let mut document = Buffer::from_text("abcdef\nxyz\n你好世界");
        let snapshot = document.snapshot();
        let index = WrapIndex::build_with_hidden(&snapshot, 1, 4, &[], &|| true).unwrap();
        assert_eq!(index.total_rows(), 5);
        assert_eq!(index.row_for_line(1), 2);
        assert_eq!(index.line_for_row(3), 2);

        document.replace_range(0..0, "1234").unwrap();
        let mut index = index;
        let snapshot = document.snapshot();
        assert!(index.apply_change(
            &snapshot,
            2,
            4,
            WrapEdit {
                start_line: 0,
                new_end_line: 0,
                new_line_count: 3,
            },
            &[],
        ));
        assert_eq!(index.line_count(), 3);
        assert_eq!(index.total_rows(), 6);
    }

    #[test]
    fn hidden_fold_lines_are_excluded_from_row_mapping() {
        let document = Buffer::from_text("aa\nbb\ncc\ndd\n");
        let snapshot = document.snapshot();
        let hidden = [false, false, true, true, false];
        let mut index = WrapIndex::build_with_hidden(&snapshot, 1, 4, &hidden, &|| true).unwrap();
        assert_eq!(index.total_rows(), 3);
        assert!(index.is_hidden(2));
        assert!(!index.is_hidden(0));
        assert_eq!(index.row_for_line(0), 0);
        assert_eq!(index.row_for_line(3), 2);
        assert_eq!(index.line_for_row(0), 0);
        assert_eq!(index.line_for_row(2), 4);
        index.set_hidden(&[false, false, false, false, false]);
        assert_eq!(index.total_rows(), 5);
        assert_eq!(index.line_for_row(2), 2);
    }

    #[test]
    fn apply_change_keeps_totals_in_sync_with_hidden_lines() {
        let mut buffer = Buffer::from_text("aa\nbb\ncc\ndd");
        let snapshot = buffer.snapshot();
        let hidden = [false, true, true, false];
        let mut index = WrapIndex::build_with_hidden(&snapshot, 1, 4, &hidden, &|| true).unwrap();
        assert_eq!(index.total_rows(), 2);

        buffer.replace_range(0..0, "x").unwrap();
        let snapshot = buffer.snapshot();
        assert!(index.apply_change(
            &snapshot,
            2,
            4,
            WrapEdit {
                start_line: 0,
                new_end_line: 0,
                new_line_count: 4,
            },
            &hidden,
        ));
        assert_eq!(index.total_rows(), 2);
        assert_eq!(index.line_for_row(0), 0);
        assert_eq!(index.line_for_row(1), 3);
    }
}
