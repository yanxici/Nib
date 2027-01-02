use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Frontmatter,
    Heading(u8),
    CodeFence { lang: String },
    Blockquote,
    List,
    Table,
    ThematicBreak,
    Paragraph,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdBlock {
    pub index: usize,
    pub kind: BlockKind,
    /// Exact byte span of the block content (excluding trailing blank separator lines).
    pub byte_range: Range<usize>,
    /// 1-based inclusive line numbers.
    pub start_line: usize,
    pub end_line: usize,
    pub raw: String,
}

/// Losslessly splits a Markdown document into editable logical blocks suitable for
/// Typora-style block live preview (active block edits inline, rest rendered).
pub fn split_blocks(source: &str) -> Vec<MdBlock> {
    if source.is_empty() {
        return Vec::new();
    }

    let lines = split_lines_with_offsets(source);

    let mut blocks = Vec::new();
    let mut i = 0usize;
    let n = lines.len();

    while i < n {
        if lines[i].3.trim().is_empty() {
            i += 1;
            continue;
        }

        let start_idx = i;
        let start_byte = lines[i].0;
        let trimmed = lines[i].3.trim_start();
        let block_indent = strip_block_indent(lines[i].3);

        // 1. YAML Frontmatter at line 0 (only when properly closed and not immediately blank-separated)
        if i == 0
            && let Some(end_idx) = detect_frontmatter_end(&lines)
        {
            let end_byte = lines[end_idx].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::Frontmatter,
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: end_idx + 1,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i = end_idx + 1;
            continue;
        }

        // 2. Fenced code block (``` or ~~~)
        if let Some((fc, flen)) = detect_fence_open(lines[i].3) {
            let lang = trimmed[flen..]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_owned();
            let mut j = i + 1;
            while j < n {
                if is_fence_close(lines[j].3, fc, flen) {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let end_idx = j - 1;
            let end_byte = lines[end_idx].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::CodeFence { lang },
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: end_idx + 1,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i = j;
            continue;
        }

        // 3. ATX Heading
        if let Some(level) = block_indent.and_then(detect_atx_level) {
            let end_byte = lines[i].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::Heading(level),
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: start_idx + 1,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i += 1;
            continue;
        }

        // 4. Thematic break (---, ***, ___)
        if block_indent.is_some_and(is_thematic_break) {
            let end_byte = lines[i].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::ThematicBreak,
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: start_idx + 1,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i += 1;
            continue;
        }

        // 5. Blockquote
        if block_indent.is_some_and(|bt| bt.starts_with('>')) {
            let mut j = i + 1;
            while j < n
                && !lines[j].3.trim().is_empty()
                && strip_block_indent(lines[j].3).is_some_and(|bt| bt.starts_with('>'))
            {
                j += 1;
            }
            let end_idx = j - 1;
            let end_byte = lines[end_idx].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::Blockquote,
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: end_idx + 1,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i = j;
            continue;
        }

        // 6. GFM Table (header row with unescaped | followed by matching separator row)
        if i + 1 < n && is_table_header_and_separator(lines[i].3, lines[i + 1].3) {
            let mut j = i + 2;
            while j < n && !lines[j].3.trim().is_empty() && has_unescaped_pipe(lines[j].3) {
                j += 1;
            }
            let end_idx = j - 1;
            let end_byte = lines[end_idx].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::Table,
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: end_idx + 1,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i = j;
            continue;
        }

        // 7. List (unordered or ordered, including nested indented continuations)
        if block_indent.is_some_and(is_list_line) {
            let mut j = i + 1;
            while j < n {
                let raw = lines[j].3;
                if raw.trim().is_empty() {
                    // Keep loose list together if next non-empty line is another list item
                    if j + 1 < n
                        && let Some(next_bt) = strip_block_indent(lines[j + 1].3)
                        && !is_thematic_break(next_bt)
                        && is_list_line(next_bt)
                    {
                        j += 1;
                        continue;
                    }
                    break;
                }
                if let Some(bt) = strip_block_indent(raw) {
                    if is_thematic_break(bt) {
                        break;
                    }
                    if is_list_line(bt) || raw.starts_with("  ") {
                        j += 1;
                        continue;
                    }
                } else if raw.starts_with("  ") || raw.starts_with('\t') {
                    j += 1;
                    continue;
                }
                break;
            }
            let mut end_idx = j - 1;
            while end_idx > start_idx && lines[end_idx].3.trim().is_empty() {
                end_idx -= 1;
            }
            let end_byte = lines[end_idx].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::List,
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: end_idx + 1,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i = j;
            continue;
        }

        // 8. Setext Heading (eligible line followed by === or ---)
        if i + 1 < n
            && is_setext_prev_eligible(lines[i].3)
            && let Some(level) = detect_setext_level(lines[i + 1].3)
        {
            let end_byte = lines[i + 1].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::Heading(level),
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: start_idx + 2,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i += 2;
            continue;
        }

        // 9. Paragraph (runs until blank line or block boundary)
        let mut j = i + 1;
        while j < n {
            let raw = lines[j].3;
            let bt = strip_block_indent(raw);
            if raw.trim().is_empty()
                || detect_fence_open(raw).is_some()
                || bt.is_some_and(|t| {
                    detect_atx_level(t).is_some()
                        || is_thematic_break(t)
                        || t.starts_with('>')
                        || is_list_line(t)
                })
                || (j + 1 < n && is_table_header_and_separator(raw, lines[j + 1].3))
                || (j + 1 < n
                    && is_setext_prev_eligible(raw)
                    && detect_setext_level(lines[j + 1].3).is_some())
            {
                break;
            }
            j += 1;
        }
        let end_idx = j - 1;
        let end_byte = lines[end_idx].1;
        blocks.push(MdBlock {
            index: blocks.len(),
            kind: BlockKind::Paragraph,
            byte_range: start_byte..end_byte,
            start_line: start_idx + 1,
            end_line: end_idx + 1,
            raw: source[start_byte..end_byte].to_owned(),
        });
        i = j;
    }

    blocks
}

pub fn replace_block(source: &str, block_range: Range<usize>, new_raw: &str) -> String {
    if block_range.start > block_range.end {
        return source.to_owned();
    }
    let start = block_range.start.min(source.len());
    let end = block_range.end.min(source.len());
    if !source.is_char_boundary(start) || !source.is_char_boundary(end) {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len() - (end - start) + new_raw.len());
    out.push_str(&source[..start]);
    out.push_str(new_raw);
    out.push_str(&source[end..]);
    out
}

pub fn try_replace_block(source: &str, block_range: Range<usize>, new_raw: &str) -> Option<String> {
    if block_range.start > block_range.end
        || block_range.end > source.len()
        || !source.is_char_boundary(block_range.start)
        || !source.is_char_boundary(block_range.end)
    {
        return None;
    }
    let mut out =
        String::with_capacity(source.len() - (block_range.end - block_range.start) + new_raw.len());
    out.push_str(&source[..block_range.start]);
    out.push_str(new_raw);
    out.push_str(&source[block_range.end..]);
    Some(out)
}

pub fn apply_task_toggle(
    source: &str,
    marker_range: Range<usize>,
    checked: bool,
) -> Option<String> {
    if marker_range.end > source.len()
        || marker_range.start >= marker_range.end
        || !source.is_char_boundary(marker_range.start)
        || !source.is_char_boundary(marker_range.end)
    {
        return None;
    }
    let slice = source.get(marker_range.clone())?;
    if !matches!(slice, "[ ]" | "[x]" | "[X]") {
        return None;
    }
    let replacement = if checked { "[x]" } else { "[ ]" };
    try_replace_block(source, marker_range, replacement)
}

pub fn block_index_for_offset(blocks: &[MdBlock], byte_offset: usize) -> Option<usize> {
    if blocks.is_empty() {
        return None;
    }
    let pos = blocks.partition_point(|b| b.byte_range.start <= byte_offset);
    if pos == 0 {
        return Some(blocks[0].index);
    }
    Some(blocks[pos - 1].index)
}

/// Splits `source` into `(byte_start, byte_end_without_eol, byte_end_with_eol, line_str)`
/// handling `\n`, `\r\n`, and standalone `\r` line endings.
pub(crate) fn split_lines_with_offsets(source: &str) -> Vec<(usize, usize, usize, &str)> {
    let mut lines = Vec::new();
    let bytes = source.as_bytes();
    let n = bytes.len();
    let mut start = 0usize;
    while let Some(rel) = memchr::memchr2(b'\n', b'\r', &bytes[start..]) {
        let eol = start + rel;
        let next = if bytes[eol] == b'\r' && eol + 1 < n && bytes[eol + 1] == b'\n' {
            eol + 2
        } else {
            eol + 1
        };
        lines.push((start, eol, next, &source[start..eol]));
        start = next;
    }
    if start < n {
        lines.push((start, n, n, &source[start..n]));
    }
    lines
}

/// Strips up to 3 leading ASCII spaces; returns `None` for 4+ spaces or a leading tab.
pub(crate) fn strip_block_indent(line: &str) -> Option<&str> {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    if rest.starts_with('\t') {
        return None;
    }
    Some(rest)
}

pub(crate) fn detect_frontmatter_end(lines: &[(usize, usize, usize, &str)]) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let open = strip_block_indent(lines[0].3)?;
    if open.trim_end_matches([' ', '\t']) != "---" {
        return None;
    }
    let close_idx = (1..lines.len()).find(|&j| {
        strip_block_indent(lines[j].3)
            .is_some_and(|t| matches!(t.trim_end_matches([' ', '\t']), "---" | "..."))
    })?;
    if close_idx == 1 {
        return Some(close_idx);
    }
    if lines[1].3.trim().is_empty() {
        return None;
    }
    let mut has_mapping_key = false;
    let mut saw_entry = false;
    let mut block_scalar_indent: Option<usize> = None;
    let mut prev_entry_indent: usize = 0;

    for &(_, _, _, line) in &lines[1..close_idx] {
        if line.trim().is_empty() {
            continue;
        }
        let indent = line
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        if let Some(bs_indent) = block_scalar_indent {
            if indent > bs_indent {
                continue;
            }
            block_scalar_indent = None;
        }
        let t = line.trim_start();
        if t.starts_with('#') {
            continue;
        }
        if saw_entry && indent > prev_entry_indent {
            continue;
        }
        if let Some(starts_block_scalar) = is_yaml_mapping_line(t) {
            has_mapping_key = true;
            saw_entry = true;
            prev_entry_indent = indent;
            if starts_block_scalar {
                block_scalar_indent = Some(indent);
            }
        } else if t == "-" || t.starts_with("- ") {
            saw_entry = true;
            prev_entry_indent = indent;
        } else {
            return None;
        }
    }

    has_mapping_key.then_some(close_idx)
}

/// Checks whether a trimmed line looks like a YAML mapping entry (`key:` or `key: value`).
/// Returns `Some(starts_block_scalar)` if it matches.
fn is_yaml_mapping_line(t: &str) -> Option<bool> {
    let bytes = t.as_bytes();
    let &first = bytes.first()?;
    let colon_idx = if first == b'"' || first == b'\'' {
        let quote = first;
        let mut i = 1usize;
        while i < bytes.len() {
            if quote == b'"' && bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == quote {
                break;
            }
            i += 1;
        }
        let after_quote = i + 1;
        if after_quote < bytes.len()
            && bytes[after_quote] == b':'
            && bytes
                .get(after_quote + 1)
                .is_none_or(|&n| n == b' ' || n == b'\t')
        {
            after_quote
        } else {
            return None;
        }
    } else {
        if matches!(
            first,
            b'#' | b'-' | b'*' | b'>' | b'|' | b'!' | b'&' | b'[' | b'{'
        ) {
            return None;
        }
        let mut found = None;
        for (idx, &b) in bytes.iter().enumerate() {
            if b == b':' {
                if idx > 0 && bytes.get(idx + 1).is_none_or(|&n| n == b' ' || n == b'\t') {
                    found = Some(idx);
                }
                break;
            }
            if b == b'#' && idx > 0 && (bytes[idx - 1] == b' ' || bytes[idx - 1] == b'\t') {
                return None;
            }
        }
        found?
    };

    if colon_idx == 0 {
        return None;
    }
    let val = t[colon_idx + 1..].trim();
    let starts_block_scalar = matches!(val, "|" | "|-" | "|+" | ">" | ">-" | ">+");
    Some(starts_block_scalar)
}

pub(crate) fn detect_fence_open(line: &str) -> Option<(char, usize)> {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let trimmed = &line[indent..];
    for fc in ['`', '~'] {
        if trimmed.starts_with(fc) {
            let count = trimmed.chars().take_while(|&c| c == fc).count();
            if count >= 3 {
                let info = &trimmed[count..];
                if fc == '`' && info.contains('`') {
                    return None;
                }
                return Some((fc, count));
            }
        }
    }
    None
}

pub(crate) fn is_fence_close(line: &str, fc: char, flen: usize) -> bool {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    if indent > 3 {
        return false;
    }
    let t = &line[indent..];
    t.starts_with(fc)
        && t.chars().take_while(|&c| c == fc).count() >= flen
        && t.trim_start_matches(fc)
            .bytes()
            .all(|b| b == b' ' || b == b'\t')
}

pub(crate) fn detect_atx_level(trimmed: &str) -> Option<u8> {
    let count = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&count) {
        let rest = &trimmed[count..];
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            return Some(count as u8);
        }
    }
    None
}

pub(crate) fn is_thematic_break(trimmed: &str) -> bool {
    let Some(&first) = trimmed.as_bytes().first() else {
        return false;
    };
    if !matches!(first, b'-' | b'*' | b'_') {
        return false;
    }
    let marker = char::from(first);
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if ch == marker {
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

fn is_escaped_at(s: &str, idx: usize) -> bool {
    s.as_bytes()[..idx]
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count()
        % 2
        == 1
}

pub(crate) fn has_unescaped_pipe(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while let Some(rel) = memchr::memchr(b'|', &bytes[i..]) {
        let pos = i + rel;
        if !is_escaped_at(line, pos) {
            return true;
        }
        i = pos + 1;
    }
    false
}

pub(crate) fn split_table_cells(line: &str) -> Vec<&str> {
    let t = line.trim();
    let after_lead = t.strip_prefix('|').unwrap_or(t);
    let inner = if after_lead.ends_with('|') && !is_escaped_at(after_lead, after_lead.len() - 1) {
        &after_lead[..after_lead.len() - 1]
    } else {
        after_lead
    };
    if inner.is_empty() {
        return Vec::new();
    }
    let mut cells = Vec::new();
    let bytes = inner.as_bytes();
    let mut start = 0usize;
    let mut scan = 0usize;
    while let Some(rel) = memchr::memchr(b'|', &bytes[scan..]) {
        let pos = scan + rel;
        if !is_escaped_at(inner, pos) {
            cells.push(inner[start..pos].trim());
            start = pos + 1;
        }
        scan = pos + 1;
    }
    cells.push(inner[start..].trim());
    cells
}

fn is_table_header_and_separator(header: &str, separator: &str) -> bool {
    if !has_unescaped_pipe(header) || !is_table_separator(separator) {
        return false;
    }
    let header_cells = split_table_cells(header);
    let sep_cells = split_table_cells(separator);
    !sep_cells.is_empty() && header_cells.len() == sep_cells.len()
}

fn is_table_separator(line: &str) -> bool {
    if !has_unescaped_pipe(line) {
        return false;
    }
    let cells = split_table_cells(line);
    if cells.is_empty() {
        return false;
    }
    cells.iter().all(|cell| {
        if cell.is_empty() {
            return false;
        }
        let mid = cell.strip_prefix(':').unwrap_or(cell);
        let mid = mid.strip_suffix(':').unwrap_or(mid);
        !mid.is_empty() && mid.bytes().all(|b| b == b'-')
    })
}

pub(crate) fn detect_setext_level(line: &str) -> Option<u8> {
    let trimmed = strip_block_indent(line)?.trim_end();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|b| b == b'=') {
        Some(1)
    } else if trimmed.bytes().all(|b| b == b'-') {
        Some(2)
    } else {
        None
    }
}

pub(crate) fn is_setext_prev_eligible(line: &str) -> bool {
    let Some(bt) = strip_block_indent(line) else {
        return false;
    };
    !bt.trim().is_empty()
        && !has_unescaped_pipe(line)
        && !is_thematic_break(bt)
        && !bt.starts_with('>')
        && !is_list_line(bt)
        && detect_setext_level(line).is_none()
}

pub(crate) fn is_list_line(trimmed: &str) -> bool {
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        let _ = rest;
        return true;
    }
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 9 {
        let rest = &trimmed[digits..];
        if rest.starts_with(". ") || rest.starts_with(") ") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_replaces_blocks_losslessly() {
        let md =
            "# 标题\n\n第一段文字。\n\n- [ ] 待办一\n- [x] 待办二\n\n```rust\nfn main() {}\n```\n";
        let blocks = split_blocks(md);
        assert_eq!(blocks.len(), 4);
        assert_eq!(blocks[0].kind, BlockKind::Heading(1));
        assert_eq!(blocks[1].kind, BlockKind::Paragraph);
        assert_eq!(blocks[2].kind, BlockKind::List);
        assert!(matches!(blocks[3].kind, BlockKind::CodeFence { .. }));

        let updated = replace_block(md, blocks[1].byte_range.clone(), "修改后的段落。");
        assert!(updated.contains("# 标题\n\n修改后的段落。\n\n- [ ] 待办一"));
    }

    #[test]
    fn toggles_task_checkbox_in_place() {
        let md = "- [ ] 写文档\n";
        let toggled = apply_task_toggle(md, 2..5, true).unwrap();
        assert_eq!(toggled, "- [x] 写文档\n");

        let upper = "- [X] 已完成\n";
        assert_eq!(
            apply_task_toggle(upper, 2..5, false).unwrap(),
            "- [ ] 已完成\n"
        );
    }

    #[test]
    fn replace_block_and_try_replace_block_handle_utf8_boundaries() {
        let s = "你好😀世界";
        // Mid-CJK / mid-emoji byte offsets must never panic.
        assert_eq!(replace_block(s, 1..4, "X"), s);
        assert_eq!(replace_block(s, 0..7, "X"), s); // 7 is inside 4-byte emoji (6..10)
        assert_eq!(replace_block(s, 100..200, "!"), "你好😀世界!");

        assert_eq!(try_replace_block(s, 1..4, "X"), None);
        assert_eq!(try_replace_block(s, 0..7, "X"), None);
        assert_eq!(try_replace_block(s, Range { start: 10, end: 6 }, "X"), None);
        assert_eq!(try_replace_block(s, 0..100, "X"), None);
        assert_eq!(
            try_replace_block(s, 6..10, "🎉").as_deref(),
            Some("你好🎉世界")
        );
    }

    #[test]
    fn task_toggle_rejects_non_checkbox_spans_and_invalid_bounds() {
        let md = "- [link](url) item\n- [ ] 中文\n";
        assert_eq!(apply_task_toggle(md, 2..8, true), None);
        assert_eq!(apply_task_toggle(md, 2..7, true), None);
        // Mid-UTF8 offset in "中文"
        assert_eq!(apply_task_toggle(md, 26..29, true), None);
    }

    #[test]
    fn unclosed_frontmatter_and_blank_separated_break_do_not_swallow_document() {
        let unclosed = "---\ntitle: demo\n\n# Heading\n\nParagraph\n";
        let blocks = split_blocks(unclosed);
        assert_eq!(blocks[0].kind, BlockKind::ThematicBreak);
        assert!(blocks.iter().any(|b| b.kind == BlockKind::Heading(1)));
        assert!(blocks.iter().any(|b| b.kind == BlockKind::Paragraph));

        let blank_after = "---\n\n# Heading\n\n---\n";
        let blocks2 = split_blocks(blank_after);
        assert_eq!(blocks2.len(), 3);
        assert_eq!(blocks2[0].kind, BlockKind::ThematicBreak);
        assert_eq!(blocks2[1].kind, BlockKind::Heading(1));
        assert_eq!(blocks2[2].kind, BlockKind::ThematicBreak);

        let empty_fm = "---\n---\n# After\n";
        let blocks3 = split_blocks(empty_fm);
        assert_eq!(blocks3.len(), 2);
        assert_eq!(blocks3[0].kind, BlockKind::Frontmatter);
        assert_eq!(blocks3[1].kind, BlockKind::Heading(1));
    }

    #[test]
    fn table_separator_validation_and_paragraph_adjacent_table() {
        assert!(!is_table_separator("---"));
        assert!(!is_table_separator(" | "));
        assert!(!is_table_separator("| : | --- |"));
        assert!(!is_table_separator("| --- ||"));
        assert!(is_table_separator("| --- | :---: | ---: | :--- |"));
        assert!(is_table_separator("--- | ---"));

        // `a | b\n---` must NOT be parsed as a table.
        let not_table = "a | b\n---\n";
        let blocks = split_blocks(not_table);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(blocks[1].kind, BlockKind::ThematicBreak);

        // Paragraph immediately followed by a GFM table must split cleanly.
        let para_then_table = "Intro line\n| Col1 | Col2 |\n| --- | --- |\n| v1 | v2 |\n";
        let blocks2 = split_blocks(para_then_table);
        assert_eq!(blocks2.len(), 2);
        assert_eq!(blocks2[0].kind, BlockKind::Paragraph);
        assert_eq!(blocks2[0].raw, "Intro line");
        assert_eq!(blocks2[1].kind, BlockKind::Table);
    }

    #[test]
    fn standalone_cr_and_fence_rules() {
        let cr_doc = "# H1\rPara line\r\r- item\r";
        let blocks = split_blocks(cr_doc);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].kind, BlockKind::Heading(1));
        assert_eq!(blocks[1].kind, BlockKind::Paragraph);
        assert_eq!(blocks[2].kind, BlockKind::List);

        // 4 spaces is indented code/paragraph, not a fence.
        assert_eq!(detect_fence_open("    ```rust"), None);
        assert_eq!(detect_fence_open("   ```rust"), Some(('`', 3)));
        // Backtick info string cannot contain backticks.
        assert_eq!(detect_fence_open("```inline```"), None);
        assert_eq!(detect_fence_open("~~~inline~~~"), Some(('~', 3)));

        let doc = "Here is ```inline``` code\n";
        let blocks2 = split_blocks(doc);
        assert_eq!(blocks2.len(), 1);
        assert_eq!(blocks2[0].kind, BlockKind::Paragraph);
        assert!(!is_fence_close("```\u{00a0}", '`', 3));
        assert!(is_fence_close("``` \t", '`', 3));
    }

    #[test]
    fn frontmatter_rejects_indented_delimiters_and_markdown_between_breaks() {
        let indented = "    ---\ntitle: demo\n---\n";
        assert!(split_blocks(indented)[0].kind != BlockKind::Frontmatter);
        let tabbed = "\t---\ntitle: demo\n---\n";
        assert!(split_blocks(tabbed)[0].kind != BlockKind::Frontmatter);
        let heading_wrapped = "---\n# Heading\n---\n";
        let b1 = split_blocks(heading_wrapped);
        assert_eq!(b1[0].kind, BlockKind::ThematicBreak);
        assert_eq!(b1[1].kind, BlockKind::Heading(1));
        assert_eq!(b1[2].kind, BlockKind::ThematicBreak);
        let setext_wrapped = "---\nJust prose here.\n---\n";
        let b2 = split_blocks(setext_wrapped);
        assert_eq!(b2[0].kind, BlockKind::ThematicBreak);
        assert_eq!(b2[1].kind, BlockKind::Heading(2));
        let prose_wrapped = "---\nJust prose here.\n\n---\n";
        let b3 = split_blocks(prose_wrapped);
        assert_eq!(b3[0].kind, BlockKind::ThematicBreak);
        assert_eq!(b3[1].kind, BlockKind::Paragraph);
        assert_eq!(b3[2].kind, BlockKind::ThematicBreak);
        let yaml_block_scalar = "---\n# meta\ntitle: demo\nbody: |\n  prose line\n---\n";
        assert_eq!(
            split_blocks(yaml_block_scalar)[0].kind,
            BlockKind::Frontmatter
        );
    }

    #[test]
    fn respects_block_indent_escaped_pipes_setext_and_list_break() {
        let indented = "    # Not heading\n\t> Not quote\n    - Not list\n    ---\n";
        let b = split_blocks(indented);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].kind, BlockKind::Paragraph);

        assert_eq!(split_table_cells(r"| a \| b | c |"), vec![r"a \| b", "c"]);
        assert_eq!(split_table_cells(r"| a \|"), vec![r"a \|"]);
        assert_eq!(split_table_cells(r"| a \\|"), vec![r"a \\"]);
        let mismatched = "| A | B | C |\n| --- | --- |\n";
        assert_eq!(split_blocks(mismatched)[0].kind, BlockKind::Paragraph);
        let escaped_header = "a \\| b\n| --- |\n";
        assert_eq!(split_blocks(escaped_header)[0].kind, BlockKind::Paragraph);

        let setext = "Intro\nHeading\n===\nSub\n---\n";
        let sb = split_blocks(setext);
        assert_eq!(sb.len(), 3);
        assert_eq!(sb[0].kind, BlockKind::Paragraph);
        assert_eq!(sb[1].kind, BlockKind::Heading(1));
        assert_eq!(sb[2].kind, BlockKind::Heading(2));

        let list_then_hr = "- item\n  ---\n";
        let lb = split_blocks(list_then_hr);
        assert_eq!(lb.len(), 2);
        assert_eq!(lb[0].kind, BlockKind::List);
        assert_eq!(lb[1].kind, BlockKind::ThematicBreak);

        let s = "你好😀世界";
        assert_eq!(replace_block(s, Range { start: 10, end: 6 }, "X"), s);
    }
}
