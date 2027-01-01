use crate::blocks::{
    detect_fence_open, detect_frontmatter_end, is_fence_close, is_list_line, is_thematic_break,
    split_lines_with_offsets,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadingItem {
    pub level: u8,
    pub title: String,
    pub line: usize,
    pub byte_start: usize,
    pub byte_end: usize,
}

/// Extracts a clean document outline (ATX `#..######` and Setext headings),
/// skipping YAML frontmatter and fenced code blocks.
pub fn extract_outline(source: &str) -> Vec<HeadingItem> {
    let mut headings = Vec::new();
    let mut in_fence: Option<(char, usize)> = None;
    let lines = split_lines_with_offsets(source);
    let fm_end = detect_frontmatter_end(&lines);
    let mut prev_eligible = false;

    for (idx, &(line_start, _line_end_no_eol, line_end, line)) in lines.iter().enumerate() {
        let line_no = idx + 1;

        if let Some(end) = fm_end
            && idx <= end
        {
            prev_eligible = false;
            continue;
        }

        let trimmed = line.trim_start();
        if let Some((fc, flen)) = in_fence {
            if is_fence_close(line, fc, flen) {
                in_fence = None;
            }
            prev_eligible = false;
            continue;
        }
        if let Some(fence) = detect_fence_open(line) {
            in_fence = Some(fence);
            prev_eligible = false;
            continue;
        }

        if let Some((level, title)) = parse_atx_heading(trimmed) {
            headings.push(HeadingItem {
                level,
                title,
                line: line_no,
                byte_start: line_start,
                byte_end: line_end,
            });
            prev_eligible = false;
            continue;
        }

        if prev_eligible
            && idx > 0
            && let Some(level) = detect_setext_level(line)
        {
            let prev = lines[idx - 1];
            let title = strip_inline_md(prev.3.trim());
            if !title.is_empty() {
                headings.push(HeadingItem {
                    level,
                    title,
                    line: idx,
                    byte_start: prev.0,
                    byte_end: line_end,
                });
            }
            prev_eligible = false;
            continue;
        }

        prev_eligible = !trimmed.is_empty()
            && !line.contains('|')
            && !is_thematic_break(trimmed)
            && !trimmed.starts_with('>')
            && !is_list_line(trimmed)
            && detect_setext_level(line).is_none();
    }

    headings
}

fn detect_setext_level(line: &str) -> Option<u8> {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let trimmed = line[indent..].trim_end();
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

fn parse_atx_heading(trimmed: &str) -> Option<(u8, String)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let content = rest.trim();
    let without_closing = content.trim_end_matches('#');
    let cleaned = if without_closing.is_empty() || without_closing.ends_with([' ', '\t']) {
        without_closing.trim_end()
    } else {
        content
    };
    if cleaned.is_empty() {
        return None;
    }
    Some((hashes as u8, strip_inline_md(cleaned)))
}

fn find_matching_paren(text: &str, open_pos: usize, scan_budget: &mut usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    for (rel, &b) in bytes[open_pos..].iter().enumerate() {
        if *scan_budget == 0 {
            return None;
        }
        *scan_budget -= 1;
        match b {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open_pos + rel);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_inline_md(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut cached_close: Option<Option<usize>> = None;
    let last_paren = memchr::memrchr(b')', bytes);
    let mut paren_budget = bytes.len().saturating_mul(2);
    let mut i = 0usize;
    let mut prev_alnum = false;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        let next_i = i + ch.len_utf8();
        match ch {
            '`' | '*' | '~' => {
                prev_alnum = false;
                i = next_i;
            }
            '_' => {
                let next_alnum = text[next_i..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric);
                if prev_alnum && next_alnum {
                    out.push('_');
                }
                prev_alnum = false;
                i = next_i;
            }
            '[' => {
                let close_opt = match cached_close {
                    Some(Some(pos)) if pos >= next_i => Some(pos),
                    Some(None) => None,
                    _ => {
                        let found = memchr::memchr(b']', &bytes[next_i..]).map(|rel| next_i + rel);
                        cached_close = Some(found);
                        found
                    }
                };
                if let Some(close_idx) = close_opt
                    && bytes.get(close_idx + 1) == Some(&b'(')
                    && last_paren.is_some_and(|lp| lp > close_idx + 1)
                    && let Some(close_p) =
                        find_matching_paren(text, close_idx + 1, &mut paren_budget)
                {
                    out.push_str(&strip_inline_md(&text[next_i..close_idx]));
                    prev_alnum = false;
                    i = close_p + 1;
                    continue;
                }
                out.push('[');
                prev_alnum = false;
                i = next_i;
            }
            c => {
                out.push(c);
                prev_alnum = c.is_alphanumeric();
                i = next_i;
            }
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_chinese_headings_and_skips_code_and_frontmatter() {
        let md = "---\ntitle: 测试\n---\n\n# 主标题\n\n```rust\n# not a heading\n```\n\n## `二级` [链接](https://example.com)\n### 三级标题 ###\n";
        let outline = extract_outline(md);
        assert_eq!(outline.len(), 3);
        assert_eq!((outline[0].level, outline[0].title.as_str()), (1, "主标题"));
        assert_eq!(
            (outline[1].level, outline[1].title.as_str()),
            (2, "二级 链接")
        );
        assert_eq!(
            (outline[2].level, outline[2].title.as_str()),
            (3, "三级标题")
        );
    }

    #[test]
    fn unclosed_frontmatter_and_blank_separated_break_preserve_outline() {
        let unclosed = "---\ntitle: demo\n\n# Visible Heading\n";
        let outline = extract_outline(unclosed);
        assert_eq!(outline.len(), 1);
        assert_eq!(outline[0].title, "Visible Heading");

        let blank_after = "---\n\n# Heading One\n\n---\n";
        let outline2 = extract_outline(blank_after);
        assert_eq!(outline2.len(), 1);
        assert_eq!(outline2[0].title, "Heading One");
    }

    #[test]
    fn setext_headings_and_exclusions() {
        let md = "---\ntitle: fm\n...\n\nSetext One\n===\n\nSetext Two\n---\n\nCol A | Col B\n---\n\n> quote\n---\n\n- list\n---\n\n## ATX\n---\n";
        let outline = extract_outline(md);
        assert_eq!(outline.len(), 3);
        assert_eq!(
            (outline[0].level, outline[0].title.as_str(), outline[0].line),
            (1, "Setext One", 5)
        );
        assert_eq!(
            (outline[1].level, outline[1].title.as_str(), outline[1].line),
            (2, "Setext Two", 8)
        );
        assert_eq!(
            (outline[2].level, outline[2].title.as_str(), outline[2].line),
            (2, "ATX", 20)
        );
    }

    #[test]
    fn preserves_trailing_hash_identifiers_and_balanced_parens() {
        let md = "## C#\n## C# ###\n## foo_bar_baz\n## _italic_foo_bar_\n## [text](https://example.com/url_(a))\n";
        let outline = extract_outline(md);
        let titles: Vec<&str> = outline.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["C#", "C#", "foo_bar_baz", "italic_foo_bar", "text"]
        );
    }

    #[test]
    fn standalone_cr_outline() {
        let md = "# One\r\rTwo\r===\r";
        let outline = extract_outline(md);
        assert_eq!(outline.len(), 2);
        assert_eq!(
            (outline[0].level, outline[0].title.as_str(), outline[0].line),
            (1, "One", 1)
        );
        assert_eq!(
            (outline[1].level, outline[1].title.as_str(), outline[1].line),
            (1, "Two", 3)
        );
    }
}
