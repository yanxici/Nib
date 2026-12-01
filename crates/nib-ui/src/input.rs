use std::ops::Range;

use nib_core::{Buffer, Position};

pub fn line_char_range(buffer: &Buffer, line_index: usize) -> Option<Range<usize>> {
    let start = buffer.position_to_char(Position::new(line_index, 0))?;
    let len = buffer.line_len_chars(line_index)?;
    Some(start..start + len)
}

pub fn replace_line(buffer: &mut Buffer, line_index: usize, text: &str) -> Result<(), String> {
    let range = line_char_range(buffer, line_index)
        .ok_or_else(|| format!("line {line_index} is out of range"))?;
    buffer.replace_range(range, text)
}

pub fn status_text(line: usize, column: usize, selected: usize) -> (String, String) {
    (
        format!("行 {}，列 {}", line + 1, column + 1),
        format!("已选 {selected}"),
    )
}
