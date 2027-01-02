use gpui_base::input::FoldRange;

use super::context::{
    CommentStyle, ScanState, rust_char_literal_end, rust_raw_string_close, rust_raw_string_open,
};

pub(crate) fn compute_fold_ranges(language: &str, text: &str) -> Vec<FoldRange> {
    match language {
        "markdown" => markdown_fold_ranges(text),
        "python" => indent_fold_ranges(text, 8, false),
        "yaml" => indent_fold_ranges(text, 4, true),
        other => brace_fold_ranges(CommentStyle::for_language(other), text),
    }
}

/// Structural folding for Markdown:
/// - YAML frontmatter (`---` at line 0 through `---`/`...`)
/// - Fenced code blocks (`` ``` `` or `~~~`, matching length >= open length)
/// - ATX headings (`#`..`######`), folding through the last non-blank line
///   before the next heading of equal or higher level (or EOF).
fn markdown_fold_ranges(text: &str) -> Vec<FoldRange> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let mut ranges = Vec::new();
    let mut heading_stack: Vec<(usize, usize)> = Vec::new(); // (level, line_idx)
    let mut last_content_line = vec![0usize; lines.len()];
    let mut last_non_blank = 0usize;

    let mut idx = 0usize;
    let mut in_fence: Option<(u8, usize, usize)> = None; // (marker, min_len, open_line)

    // Optional YAML frontmatter at line 0 (aligned with nib-markdown/src/blocks.rs).
    if lines[0].trim_end() == "---" {
        for (j, line) in lines.iter().enumerate().skip(1) {
            let t = line.trim_end();
            if t == "---" || t == "..." {
                if j == 1 || !lines[1].trim().is_empty() {
                    if j >= 2 {
                        ranges.push(FoldRange::new(0, j));
                    }
                    idx = j + 1;
                    last_non_blank = j;
                }
                break;
            }
        }
    }

    while idx < lines.len() {
        let line = lines[idx];
        if !line.trim().is_empty() {
            last_non_blank = idx;
        }
        last_content_line[idx] = last_non_blank;

        if let Some((marker, min_len, open_line)) = in_fence {
            if is_fence_close(line, marker, min_len) {
                if idx.saturating_sub(open_line) >= 2 {
                    ranges.push(FoldRange::new(open_line, idx));
                }
                in_fence = None;
            }
            idx += 1;
            continue;
        }

        if let Some((marker, fence_len)) = parse_fence_open(line) {
            in_fence = Some((marker, fence_len, idx));
            idx += 1;
            continue;
        }

        if let Some(level) = parse_atx_heading_level(line) {
            while let Some(&(top_level, start_line)) = heading_stack.last() {
                if top_level >= level {
                    heading_stack.pop();
                    let end_line = if idx > 0 {
                        last_content_line[idx - 1]
                    } else {
                        0
                    };
                    if end_line > start_line {
                        ranges.push(FoldRange::new(start_line, end_line));
                    }
                } else {
                    break;
                }
            }
            heading_stack.push((level, idx));
        }
        idx += 1;
    }

    if let Some((_, _, open_line)) = in_fence {
        let end_line = lines.len().saturating_sub(1);
        if end_line.saturating_sub(open_line) >= 2 {
            ranges.push(FoldRange::new(open_line, end_line));
        }
    }

    while let Some((_, start_line)) = heading_stack.pop() {
        if last_non_blank > start_line {
            ranges.push(FoldRange::new(start_line, last_non_blank));
        }
    }

    ranges.sort_by_key(|r| r.start_line);
    ranges.dedup_by_key(|r| r.start_line);
    ranges
}

fn leading_spaces_up_to_3(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut spaces = 0usize;
    while spaces < bytes.len() && bytes[spaces] == b' ' {
        spaces += 1;
        if spaces > 3 {
            return None;
        }
    }
    Some(&line[spaces..])
}

fn parse_fence_open(line: &str) -> Option<(u8, usize)> {
    let rest = leading_spaces_up_to_3(line)?;
    let bytes = rest.as_bytes();
    let marker = *bytes.first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let count = bytes.iter().take_while(|&&b| b == marker).count();
    if count < 3 {
        return None;
    }
    if marker == b'`' && bytes[count..].contains(&b'`') {
        return None;
    }
    Some((marker, count))
}

fn is_fence_close(line: &str, marker: u8, min_len: usize) -> bool {
    let Some(rest) = leading_spaces_up_to_3(line) else {
        return false;
    };
    let bytes = rest.as_bytes();
    let count = bytes.iter().take_while(|&&b| b == marker).count();
    count >= min_len && bytes[count..].iter().all(|b| b.is_ascii_whitespace())
}

fn parse_atx_heading_level(line: &str) -> Option<usize> {
    let rest = leading_spaces_up_to_3(line)?;
    let bytes = rest.as_bytes();
    let level = bytes.iter().take_while(|&&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    match bytes.get(level) {
        None | Some(b' ') | Some(b'\t') => Some(level),
        _ => None,
    }
}

fn is_yaml_sequence_item(trimmed: &str) -> bool {
    trimmed == "-" || trimmed.starts_with("- ") || trimmed.starts_with("-\t")
}

fn is_yaml_mapping_key(trimmed: &str) -> bool {
    let without_comment = trimmed
        .find(" #")
        .map_or(trimmed, |pos| &trimmed[..pos])
        .trim_end();
    !is_yaml_sequence_item(without_comment) && without_comment.ends_with(':')
}

/// Indentation-based folding for Python and YAML, ignoring blank and `#` comment-only lines.
fn indent_fold_ranges(text: &str, tab_width: usize, allow_yaml_zero_seq: bool) -> Vec<FoldRange> {
    let mut significant: Vec<(usize, usize, bool, bool)> = Vec::new(); // (line_idx, indent_cols, is_seq, is_key)
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut indent = 0usize;
        for b in line.bytes() {
            match b {
                b' ' => indent += 1,
                b'\t' => indent = (indent / tab_width + 1) * tab_width,
                _ => break,
            }
        }
        let is_seq = allow_yaml_zero_seq && is_yaml_sequence_item(trimmed);
        let is_key = allow_yaml_zero_seq && is_yaml_mapping_key(trimmed);
        significant.push((idx, indent, is_seq, is_key));
    }

    let mut ranges = Vec::new();
    let mut stack: Vec<(usize, usize, bool)> = Vec::new(); // (line_idx, eff_indent, is_yaml_key)
    let mut prev_line = 0usize;

    for (line_idx, indent, is_seq, is_key) in significant {
        let mut under_same_indent_key = false;
        while let Some(&(_, top_indent, top_is_key)) = stack.last() {
            if is_seq && top_is_key && indent == top_indent {
                under_same_indent_key = true;
                break;
            }
            if indent <= top_indent {
                let (start_line, _, _) = stack.pop().expect("checked non-empty");
                if prev_line > start_line {
                    ranges.push(FoldRange::new(start_line, prev_line));
                }
            } else {
                break;
            }
        }
        let eff_indent = if under_same_indent_key {
            indent.saturating_add(1)
        } else {
            indent
        };
        stack.push((line_idx, eff_indent, is_key));
        prev_line = line_idx;
    }

    while let Some((start_line, _, _)) = stack.pop() {
        if prev_line > start_line {
            ranges.push(FoldRange::new(start_line, prev_line));
        }
    }

    ranges.sort_by_key(|r| r.start_line);
    ranges.dedup_by_key(|r| r.start_line);
    ranges
}

/// Brace folding that respects strings, line comments (`//`, `#`, `--`),
/// `/* ... */` block comments (including nesting where supported), Rust raw
/// strings/lifetimes/char literals, Go raw backticks, and SQL quote doubling.
fn brace_fold_ranges(style: CommentStyle, text: &str) -> Vec<FoldRange> {
    let mut starts: Vec<usize> = Vec::new();
    let mut ranges: Vec<FoldRange> = Vec::new();
    let mut state = ScanState::default();

    for (line_number, line) in text.lines().enumerate() {
        let bytes = line.as_bytes();
        let mut quote: Option<u8> = None;
        let mut escaped = false;
        let mut i = 0usize;

        while i < bytes.len() {
            let b = bytes[i];
            if state.block_comment_depth > 0 {
                if style.nested_block_comments && b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    state.block_comment_depth += 1;
                    i += 2;
                    continue;
                }
                if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    state.block_comment_depth -= 1;
                    i += 2;
                    continue;
                }
                i += 1;
                continue;
            }
            if let Some(hashes) = state.raw_string_hashes {
                if let Some(close_end) = rust_raw_string_close(bytes, i, hashes) {
                    state.raw_string_hashes = None;
                    i = close_end;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(open) = quote {
                let allows_escape = style.backslash_escape && !(style.raw_backtick && open == b'`');
                if escaped {
                    escaped = false;
                } else if allows_escape && b == b'\\' {
                    escaped = true;
                } else if style.doubled_single_quote
                    && open == b'\''
                    && b == b'\''
                    && bytes.get(i + 1) == Some(&b'\'')
                {
                    i += 2;
                    continue;
                } else if b == open {
                    quote = None;
                }
                i += 1;
                continue;
            }

            if style.block_slash_star && b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                state.block_comment_depth = 1;
                i += 2;
                continue;
            }
            if style.is_line_comment_at(bytes, i) {
                break;
            }
            if style.rust_raw_strings
                && let Some((hashes, content_start)) = rust_raw_string_open(bytes, i)
            {
                state.raw_string_hashes = Some(hashes);
                i = content_start;
                continue;
            }
            match b {
                b'"' => {
                    quote = Some(b'"');
                    i += 1;
                }
                b'`' if style.backtick => {
                    quote = Some(b'`');
                    i += 1;
                }
                b'\'' if style.single_quote => {
                    if style.rust_lifetimes {
                        if let Some(char_end) = rust_char_literal_end(bytes, i) {
                            i = char_end;
                        } else {
                            i += 1;
                        }
                    } else {
                        quote = Some(b'\'');
                        i += 1;
                    }
                }
                b'{' => {
                    starts.push(line_number);
                    i += 1;
                }
                b'}' => {
                    if let Some(start) = starts.pop()
                        && line_number.saturating_sub(start) >= 2
                    {
                        ranges.push(FoldRange::new(start, line_number));
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
    }

    ranges.sort_by_key(|r| r.start_line);
    ranges.dedup_by_key(|r| r.start_line);
    ranges
}
