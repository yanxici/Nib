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
        if let Some(level) = detect_atx_level(trimmed) {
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
        if is_thematic_break(trimmed) {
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
        if trimmed.starts_with('>') {
            let mut j = i + 1;
            while j < n && !lines[j].3.trim().is_empty() && lines[j].3.trim_start().starts_with('>')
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

        // 6. GFM Table (header row with | followed by separator row)
        if i + 1 < n && lines[i].3.contains('|') && is_table_separator(lines[i + 1].3) {
            let mut j = i + 2;
            while j < n && !lines[j].3.trim().is_empty() && lines[j].3.contains('|') {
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
        if is_list_line(trimmed) {
            let mut j = i + 1;
            while j < n {
                let raw = lines[j].3;
                if raw.trim().is_empty() {
                    // Keep loose list together if next non-empty line is another list item
                    if j + 1 < n && is_list_line(lines[j + 1].3.trim_start()) {
                        j += 1;
                        continue;
                    }
                    break;
                }
                let t = raw.trim_start();
                if is_list_line(t) || raw.starts_with("  ") || raw.starts_with('\t') {
                    j += 1;
                } else {
                    break;
                }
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

        // 8. Paragraph (runs until blank line or block boundary)
        let mut j = i + 1;
        while j < n {
            let raw = lines[j].3;
            let t = raw.trim_start();
            if raw.trim().is_empty()
                || detect_fence_open(raw).is_some()
                || detect_atx_level(t).is_some()
                || is_thematic_break(t)
                || t.starts_with('>')
                || is_list_line(t)
                || (j + 1 < n && raw.contains('|') && is_table_separator(lines[j + 1].3))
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
    let start = block_range.start.min(source.len());
    let end = block_range.end.min(source.len()).max(start);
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
    for block in blocks {
        if byte_offset >= block.byte_range.start && byte_offset <= block.byte_range.end {
            return Some(block.index);
        }
    }
    // Nearest preceding block
    blocks
        .iter()
        .rfind(|b| b.byte_range.start <= byte_offset)
        .map(|b| b.index)
        .or(Some(0))
}

/// Splits `source` into `(byte_start, byte_end_without_eol, byte_end_with_eol, line_str)`
/// handling `\n`, `\r\n`, and standalone `\r` line endings.
pub(crate) fn split_lines_with_offsets(source: &str) -> Vec<(usize, usize, usize, &str)> {
    let mut lines = Vec::new();
    let bytes = source.as_bytes();
    let n = bytes.len();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < n {
        match bytes[i] {
            b'\n' => {
                lines.push((start, i, i + 1, &source[start..i]));
                i += 1;
                start = i;
            }
            b'\r' => {
                let end_without_eol = i;
                if i + 1 < n && bytes[i + 1] == b'\n' {
                    i += 2;
                } else {
                    i += 1;
                }
                lines.push((start, end_without_eol, i, &source[start..end_without_eol]));
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < n {
        lines.push((start, n, n, &source[start..n]));
    }
    lines
}

pub(crate) fn detect_frontmatter_end(lines: &[(usize, usize, usize, &str)]) -> Option<usize> {
    if lines.is_empty() || lines[0].3.trim() != "---" {
        return None;
    }
    let close_idx = (1..lines.len()).find(|&j| {
        let t = lines[j].3.trim();
        t == "---" || t == "..."
    })?;
    if close_idx == 1 || !lines[1].3.trim().is_empty() {
        Some(close_idx)
    } else {
        None
    }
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
        && t.trim_start_matches(fc).trim().is_empty()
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
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3 && matches!(chars[0], '-' | '*' | '_') && chars.iter().all(|&c| c == chars[0])
}

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('|') {
        return false;
    }
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let mut count = 0usize;
    for raw_cell in inner.split('|') {
        let cell = raw_cell.trim();
        if cell.is_empty() {
            return false;
        }
        let mid = cell.strip_prefix(':').unwrap_or(cell);
        let mid = mid.strip_suffix(':').unwrap_or(mid);
        if mid.is_empty() || !mid.bytes().all(|b| b == b'-') {
            return false;
        }
        count += 1;
    }
    count > 0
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
    }
}
