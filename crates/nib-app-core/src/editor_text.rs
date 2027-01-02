//! Pure text helpers for Notepad-compatible editing workflows (timestamp
//! insertion, go-to-line parsing, and line-based offsets).

/// Format local time in the classic Notepad `HH:mm yyyy/M/d` layout.
pub fn format_timestamp_local(hour: u32, minute: u32, year: u32, month: u32, day: u32) -> String {
    format!("{hour:02}:{minute:02} {year}/{month}/{day}")
}

/// Parse a user-typed `line` or `line:column` target (both 1-based).
/// Returns `(line, Option<column>)` or `None` when the input is not positive integers.
pub fn parse_go_to_target(raw: &str) -> Option<(u64, Option<u64>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (line_str, col_str) = match trimmed.split_once(':') {
        Some((l, c)) => (l.trim(), Some(c.trim())),
        None => (trimmed, None),
    };
    if line_str.starts_with('+') {
        return None;
    }
    let line: u64 = line_str.parse().ok()?;
    if line == 0 {
        return None;
    }
    let col = match col_str {
        Some(s) => {
            if s.starts_with('+') {
                return None;
            }
            let c: u64 = s.parse().ok()?;
            if c == 0 {
                return None;
            }
            Some(c)
        }
        None => None,
    };
    Some((line, col))
}

/// Compute the UTF-8 byte offset for a 1-based `line` and optional 1-based `col`,
/// clamped to the last line and line end. Returns `(byte_offset, clamped_line, clamped_col)`.
pub fn locate_line_and_column(
    text: &str,
    line_1: u64,
    col_1: Option<u64>,
    line_ending: crate::LineEnding,
) -> (usize, usize, usize) {
    let line_1 = line_1.max(1);
    let mut cur_line: u64 = 1;
    let mut line_start = 0usize;

    for idx in memchr::memchr_iter(b'\n', text.as_bytes()) {
        if cur_line == line_1 {
            let end = if line_ending == crate::LineEnding::CrLf
                && idx > line_start
                && text.as_bytes()[idx - 1] == b'\r'
            {
                idx - 1
            } else {
                idx
            };
            let (offset, clamped_col) = col_offset_on_line(text, line_start, end, col_1);
            return (offset, line_1 as usize, clamped_col);
        }
        cur_line += 1;
        line_start = idx + 1;
    }

    // Reached EOF before finding `line_1`: land on the last line.
    let target_line = cur_line as usize;
    let end = text.len();
    let line_start = line_start.min(end);
    let (offset, clamped_col) = col_offset_on_line(text, line_start, end, col_1);
    (offset, target_line, clamped_col)
}

fn col_offset_on_line(text: &str, start: usize, end: usize, col_1: Option<u64>) -> (usize, usize) {
    let slice = &text[start..end];
    let want = col_1.unwrap_or(1).saturating_sub(1);
    let mut byte_off = 0usize;
    let mut char_idx = 0u64;
    for ch in slice.chars() {
        if char_idx >= want {
            break;
        }
        byte_off += ch.len_utf8();
        char_idx += 1;
    }
    (start + byte_off, (char_idx + 1) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LineEnding;

    #[test]
    fn timestamp_matches_notepad_layout() {
        assert_eq!(format_timestamp_local(9, 5, 2026, 12, 3), "09:05 2026/12/3");
        assert_eq!(
            format_timestamp_local(23, 59, 2026, 1, 31),
            "23:59 2026/1/31"
        );
    }

    #[test]
    fn go_to_target_parses_line_and_optional_column() {
        assert_eq!(parse_go_to_target("12"), Some((12, None)));
        assert_eq!(parse_go_to_target(" 42 : 7 "), Some((42, Some(7))));
        assert_eq!(parse_go_to_target("0"), None);
        assert_eq!(parse_go_to_target("1:0"), None);
        assert_eq!(parse_go_to_target("abc"), None);
        assert_eq!(parse_go_to_target("-3"), None);
        assert_eq!(parse_go_to_target("+3"), None);
        assert_eq!(parse_go_to_target("1:+2"), None);
        assert_eq!(parse_go_to_target(""), None);
        assert_eq!(parse_go_to_target("1:2:3"), None);
    }

    #[test]
    fn locate_line_and_column_handles_cjk_crlf_and_out_of_bounds() {
        let text = "第一行\r\n中文 abc\r\n第三行";
        let (off, l, c) = locate_line_and_column(text, 2, None, LineEnding::CrLf);
        assert_eq!(&text[off..off + 6], "中文");
        assert_eq!((l, c), (2, 1));

        let (off_col, _, clamped_col) = locate_line_and_column(text, 2, Some(3), LineEnding::CrLf);
        assert_eq!(&text[off_col..off_col + 1], " ");
        assert_eq!(clamped_col, 3);

        // Line 999 clamps to last line; column 999 clamps to line end.
        let (last_off, last_line, last_col) =
            locate_line_and_column(text, 999, Some(999), LineEnding::CrLf);
        assert_eq!(last_off, text.len());
        assert_eq!(last_line, 3);
        assert_eq!(last_col, 4);

        // Trailing newline lands on the empty line after it.
        let with_trailing = "one\ntwo\n";
        let (off_end, l_end, _) = locate_line_and_column(with_trailing, 3, None, LineEnding::Lf);
        assert_eq!(off_end, with_trailing.len());
        assert_eq!(l_end, 3);
    }
}
