use std::cell::RefCell;
use std::fmt;
use std::ops::Range;
use std::sync::OnceLock;

use ropey::Rope;

use crate::Position;

/// A rope-backed text buffer with a lazily rebuilt line-offset cache.
///
/// The cache stores the character offset of each line start. Edits only mark it
/// dirty; the next line/column query rebuilds it in one pass. This keeps edits
/// O(1) for the cache bookkeeping while preserving O(log n) line lookup for
/// ordinary editing. A future milestone can replace the rebuild with a range
/// patch for very large files.
pub struct Buffer {
    rope: Rope,
    index: RefCell<LineIndex>,
}

pub struct BufferSnapshot {
    rope: Rope,
    starts: OnceLock<Vec<usize>>,
}

impl BufferSnapshot {
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn len_lines(&self) -> usize {
        self.line_starts().len()
    }

    pub fn line_text(&self, line: usize) -> Option<String> {
        let starts = self.line_starts();
        let start = *starts.get(line)?;
        let mut end = starts
            .get(line + 1)
            .copied()
            .unwrap_or_else(|| self.rope.len_chars());
        if end > start {
            if self.rope.char(end - 1) == '\n' {
                end -= 1;
            }
            if end > start && self.rope.char(end - 1) == '\r' {
                end -= 1;
            }
        }
        Some(self.rope.slice(start..end).to_string())
    }

    fn line_starts(&self) -> &[usize] {
        self.starts.get_or_init(|| {
            let mut starts = Vec::with_capacity(self.rope.len_lines());
            starts.push(0);
            let mut offset = 0usize;
            for chunk in self.rope.chunks() {
                for character in chunk.chars() {
                    offset += 1;
                    if character == '\n' {
                        starts.push(offset);
                    }
                }
            }
            starts
        })
    }
}

struct LineIndex {
    starts: Vec<usize>,
    max_line_chars: usize,
    dirty: bool,
}

impl Buffer {
    pub fn new() -> Self {
        Self::from_text("")
    }

    pub fn from_text(text: &str) -> Self {
        let rope = Rope::from_str(text);
        let mut buffer = Self {
            rope,
            index: RefCell::new(LineIndex {
                starts: Vec::new(),
                max_line_chars: 0,
                dirty: true,
            }),
        };
        buffer.rebuild_line_index();
        buffer
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    pub fn snapshot(&self) -> BufferSnapshot {
        BufferSnapshot {
            rope: self.rope.clone(),
            starts: OnceLock::new(),
        }
    }

    pub fn char_to_utf16(&self, char_offset: usize) -> usize {
        self.rope
            .char_to_utf16_cu(char_offset.min(self.rope.len_chars()))
    }

    pub fn utf16_to_char(&self, utf16_offset: usize) -> usize {
        self.rope
            .utf16_cu_to_char(utf16_offset.min(self.rope.len_utf16_cu()))
    }

    pub fn char_at_utf16(&self, utf16_offset: usize) -> Option<char> {
        let offset = self.utf16_to_char(utf16_offset);
        self.char_at(offset)
    }

    pub fn char_at(&self, char_offset: usize) -> Option<char> {
        (char_offset < self.rope.len_chars()).then(|| self.rope.char(char_offset))
    }

    pub fn len_lines(&self) -> usize {
        self.ensure_index();
        self.index.borrow().starts.len()
    }

    pub fn max_line_chars(&self) -> usize {
        self.ensure_index();
        self.index.borrow().max_line_chars
    }

    pub fn line_text(&self, line: usize) -> Option<String> {
        let (start, end) = self.line_char_range(line)?;
        Some(self.rope.slice(start..end).to_string())
    }

    pub fn line_len_chars(&self, line: usize) -> Option<usize> {
        let (start, end) = self.line_char_range(line)?;
        Some(end - start)
    }

    pub fn position_to_char(&self, position: Position) -> Option<usize> {
        self.ensure_index();
        let index = self.index.borrow();
        if position.line >= index.starts.len() {
            return None;
        }
        let start = index.starts[position.line];
        let end = self.line_end_with(&index.starts, position.line);
        Some(start + position.column.min(end - start))
    }

    pub fn char_to_position(&self, char_offset: usize) -> Option<Position> {
        self.ensure_index();
        if char_offset > self.rope.len_chars() {
            return None;
        }
        let index = self.index.borrow();
        let line = match index.starts.binary_search(&char_offset) {
            Ok(index) => index,
            Err(insert_at) => insert_at.saturating_sub(1),
        };
        let line = line.min(index.starts.len().saturating_sub(1));
        let start = index.starts[line];
        let end = self.line_end_with(&index.starts, line);
        Some(Position::new(
            line,
            char_offset.saturating_sub(start).min(end - start),
        ))
    }

    pub fn replace_range(&mut self, chars: Range<usize>, text: &str) -> Result<(), String> {
        let len = self.rope.len_chars();
        if chars.start > chars.end || chars.end > len {
            return Err(format!(
                "invalid replacement range {}..{} for {} chars",
                chars.start, chars.end, len
            ));
        }
        if chars.start != chars.end {
            self.rope.remove(chars.clone());
        }
        if !text.is_empty() {
            self.rope.insert(chars.start, text);
        }
        self.index.borrow_mut().dirty = true;
        Ok(())
    }

    pub fn slice_chars(&self, chars: Range<usize>) -> Option<String> {
        if chars.start > chars.end || chars.end > self.rope.len_chars() {
            return None;
        }
        Some(self.rope.slice(chars).to_string())
    }

    fn line_char_range(&self, line: usize) -> Option<(usize, usize)> {
        self.ensure_index();
        let index = self.index.borrow();
        if line >= index.starts.len() {
            return None;
        }
        Some((index.starts[line], self.line_end_with(&index.starts, line)))
    }

    fn line_end_with(&self, starts: &[usize], line: usize) -> usize {
        let next_start = starts
            .get(line + 1)
            .copied()
            .unwrap_or_else(|| self.rope.len_chars());
        let mut end = next_start;
        if end > starts[line] {
            let last = end - 1;
            if self.rope.char(last) == '\n' {
                end -= 1;
            }
            if end > starts[line] && self.rope.char(end - 1) == '\r' {
                end -= 1;
            }
        }
        end
    }

    fn ensure_index(&self) {
        let mut index = self.index.borrow_mut();
        if !index.dirty {
            return;
        }
        let (starts, max_line_chars) = scan_line_starts(&self.rope);
        index.starts = starts;
        index.max_line_chars = max_line_chars;
        index.dirty = false;
    }

    fn rebuild_line_index(&mut self) {
        let (starts, max_line_chars) = scan_line_starts(&self.rope);
        self.index = RefCell::new(LineIndex {
            starts,
            max_line_chars,
            dirty: false,
        });
    }
}

fn scan_line_starts(rope: &Rope) -> (Vec<usize>, usize) {
    let mut starts = Vec::with_capacity(rope.len_lines() + 1);
    starts.push(0);
    let mut char_offset = 0;
    let mut line_chars = 0usize;
    let mut max_line_chars = 0usize;
    let mut prev_cr = false;
    for chunk in rope.chunks() {
        for ch in chunk.chars() {
            char_offset += 1;
            if ch == '\n' {
                let effective = if prev_cr {
                    line_chars.saturating_sub(1)
                } else {
                    line_chars
                };
                max_line_chars = max_line_chars.max(effective);
                starts.push(char_offset);
                line_chars = 0;
                prev_cr = false;
            } else {
                line_chars += 1;
                prev_cr = ch == '\r';
            }
        }
    }
    (starts, max_line_chars.max(line_chars))
}

impl fmt::Display for Buffer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.rope.to_string())
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_empty_and_single_line() {
        let buffer = Buffer::from_text("hello");
        assert_eq!(buffer.len_lines(), 1);
        assert_eq!(buffer.line_text(0).as_deref(), Some("hello"));
        assert_eq!(buffer.position_to_char(Position::new(0, 99)), Some(5));
    }

    #[test]
    fn handles_crlf_and_trailing_newline() {
        let buffer = Buffer::from_text("a\r\nb\n");
        assert_eq!(buffer.len_lines(), 3);
        assert_eq!(buffer.line_text(0).as_deref(), Some("a"));
        assert_eq!(buffer.line_text(1).as_deref(), Some("b"));
        assert_eq!(buffer.line_text(2).as_deref(), Some(""));
        assert_eq!(buffer.char_to_position(3), Some(Position::new(1, 0)));
    }

    #[test]
    fn snapshot_splits_only_on_newline_like_the_buffer() {
        let text = "a\u{2028}b\u{000C}c\nnext";
        let buffer = Buffer::from_text(text);
        let snapshot = buffer.snapshot();
        assert_eq!(snapshot.len_lines(), buffer.len_lines());
        assert_eq!(snapshot.len_lines(), 2);
        assert_eq!(
            snapshot.line_text(0).as_deref(),
            Some("a\u{2028}b\u{000C}c")
        );
        assert_eq!(snapshot.line_text(1).as_deref(), Some("next"));
    }

    #[test]
    fn maps_unicode_columns_in_chars() {
        let buffer = Buffer::from_text("你a\n好");
        assert_eq!(buffer.line_len_chars(0), Some(2));
        assert_eq!(buffer.char_to_position(1), Some(Position::new(0, 1)));
        assert_eq!(buffer.position_to_char(Position::new(1, 1)), Some(4));
    }

    #[test]
    fn edits_invalidate_the_line_cache() {
        let mut buffer = Buffer::from_text("one\ntwo");
        assert_eq!(buffer.len_lines(), 2);
        buffer.replace_range(3..3, "\ninserted").unwrap();
        assert_eq!(buffer.len_lines(), 3);
        assert_eq!(buffer.line_text(1).as_deref(), Some("inserted"));
        assert_eq!(buffer.line_text(2).as_deref(), Some("two"));
    }

    #[test]
    fn slices_by_character_offset() {
        let buffer = Buffer::from_text("你a\n好");
        assert_eq!(buffer.slice_chars(0..2).as_deref(), Some("你a"));
        assert_eq!(buffer.slice_chars(3..4).as_deref(), Some("好"));
        assert_eq!(buffer.slice_chars(2..4).as_deref(), Some("\n好"));
        assert!(buffer.slice_chars(0..5).is_none());
    }

    #[test]
    fn maps_utf16_code_units_across_surrogates_and_cjk() {
        let buffer = Buffer::from_text("a你𝄞b");
        assert_eq!(buffer.len_utf16(), 5);
        assert_eq!(buffer.char_to_utf16(0), 0);
        assert_eq!(buffer.char_to_utf16(1), 1);
        assert_eq!(buffer.char_to_utf16(2), 2);
        assert_eq!(buffer.char_to_utf16(3), 4);
        assert_eq!(buffer.char_to_utf16(4), 5);
        assert_eq!(buffer.utf16_to_char(0), 0);
        assert_eq!(buffer.utf16_to_char(1), 1);
        assert_eq!(buffer.utf16_to_char(2), 2);
        assert_eq!(buffer.utf16_to_char(3), 2);
        assert_eq!(buffer.utf16_to_char(4), 3);
        assert_eq!(buffer.utf16_to_char(5), 4);
        assert_eq!(buffer.char_at_utf16(2), Some('𝄞'));
    }

    #[test]
    fn tracks_max_line_chars_across_edits() {
        let mut buffer = Buffer::from_text("short\nvery long log line 12345\nmid\r\n");
        assert_eq!(buffer.max_line_chars(), 24);
        buffer.replace_range(0..5, "tiny").unwrap();
        assert_eq!(buffer.max_line_chars(), 24);
        buffer
            .replace_range(buffer.len_chars()..buffer.len_chars(), &"x".repeat(40))
            .unwrap();
        assert_eq!(buffer.max_line_chars(), 40);
    }
}
