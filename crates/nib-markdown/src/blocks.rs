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

    // Collect (byte_start, byte_end_without_eol, byte_end_with_eol, line_str)
    let mut lines = Vec::new();
    let mut pos = 0usize;
    for raw_line in source.split_inclusive('\n') {
        let trimmed_eol = raw_line.trim_end_matches(['\r', '\n']);
        lines.push((pos, pos + trimmed_eol.len(), pos + raw_line.len(), trimmed_eol));
        pos += raw_line.len();
    }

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

        // 1. YAML Frontmatter at line 0
        if i == 0 && lines[i].3.trim() == "---" {
            let mut j = i + 1;
            while j < n {
                if lines[j].3.trim() == "---" || lines[j].3.trim() == "..." {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let end_idx = j - 1;
            let end_byte = lines[end_idx].1;
            blocks.push(MdBlock {
                index: blocks.len(),
                kind: BlockKind::Frontmatter,
                byte_range: start_byte..end_byte,
                start_line: start_idx + 1,
                end_line: end_idx + 1,
                raw: source[start_byte..end_byte].to_owned(),
            });
            i = j;
            continue;
        }

        // 2. Fenced code block (``` or ~~~)
        if let Some((fc, flen)) = detect_fence_open(trimmed) {
            let lang = trimmed[flen..].trim().split_whitespace().next().unwrap_or("").to_owned();
            let mut j = i + 1;
            while j < n {
                let t = lines[j].3.trim_start();
                if t.starts_with(fc)
                    && t.chars().take_while(|&c| c == fc).count() >= flen
                    && t.trim_start_matches(fc).trim().is_empty()
                {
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
                || detect_fence_open(t).is_some()
                || detect_atx_level(t).is_some()
                || is_thematic_break(t)
                || t.starts_with('>')
                || is_list_line(t)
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
    let mut out = String::with_capacity(source.len() - (end - start) + new_raw.len());
    out.push_str(&source[..start]);
    out.push_str(new_raw);
    out.push_str(&source[end..]);
    out
}

pub fn apply_task_toggle(
    source: &str,
    marker_range: Range<usize>,
    checked: bool,
) -> Option<String> {
    if marker_range.end > source.len() || marker_range.start >= marker_range.end {
        return None;
    }
    let slice = source.get(marker_range.clone())?;
    if !slice.starts_with('[') || !slice.ends_with(']') {
        return None;
    }
    let replacement = if checked { "[x]" } else { "[ ]" };
    Some(replace_block(source, marker_range, replacement))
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

fn detect_fence_open(trimmed: &str) -> Option<(char, usize)> {
    for fc in ['`', '~'] {
        if trimmed.starts_with(fc) {
            let count = trimmed.chars().take_while(|&c| c == fc).count();
            if count >= 3 {
                return Some((fc, count));
            }
        }
    }
    None
}

fn detect_atx_level(trimmed: &str) -> Option<u8> {
    let count = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&count) {
        let rest = &trimmed[count..];
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            return Some(count as u8);
        }
    }
    None
}

fn is_thematic_break(trimmed: &str) -> bool {
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3 && matches!(chars[0], '-' | '*' | '_') && chars.iter().all(|&c| c == chars[0])
}

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('-') {
        return false;
    }
    trimmed
        .chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn is_list_line(trimmed: &str) -> bool {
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
        let md = "# 标题\n\n第一段文字。\n\n- [ ] 待办一\n- [x] 待办二\n\n```rust\nfn main() {}\n```\n";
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
    }
}
