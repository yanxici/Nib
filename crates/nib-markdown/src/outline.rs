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
    let mut offset = 0usize;
    let mut line_no = 0usize;
    let mut in_fence: Option<(char, usize)> = None;
    let mut in_frontmatter = false;

    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    for (idx, raw_line) in lines.iter().enumerate() {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let line_start = offset;
        let line_end = offset + raw_line.len();
        offset = line_end;
        line_no += 1;

        if idx == 0 && line.trim() == "---" {
            in_frontmatter = true;
            continue;
        }
        if in_frontmatter {
            if line.trim() == "---" || line.trim() == "..." {
                in_frontmatter = false;
            }
            continue;
        }

        let trimmed = line.trim_start();
        if let Some((fc, flen)) = in_fence {
            if trimmed.starts_with(fc)
                && trimmed.chars().take_while(|&c| c == fc).count() >= flen
                && trimmed.trim_start_matches(fc).trim().is_empty()
            {
                in_fence = None;
            }
            continue;
        }
        if let Some(fc) = ['`', '~'].into_iter().find(|&c| trimmed.starts_with(c)) {
            let count = trimmed.chars().take_while(|&c| c == fc).count();
            if count >= 3 {
                in_fence = Some((fc, count));
                continue;
            }
        }

        if let Some((level, title)) = parse_atx_heading(trimmed) {
            headings.push(HeadingItem {
                level,
                title,
                line: line_no,
                byte_start: line_start,
                byte_end: line_end,
            });
        }
    }

    headings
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
    let cleaned = rest.trim().trim_end_matches('#').trim();
    if cleaned.is_empty() {
        return None;
    }
    Some((hashes as u8, strip_inline_md(cleaned)))
}

fn strip_inline_md(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '`' | '*' | '_' | '~' => {
                i += 1;
            }
            '[' => {
                if let Some(close_b) = chars[i + 1..].iter().position(|&c| c == ']') {
                    let close_idx = i + 1 + close_b;
                    if close_idx + 1 < chars.len() && chars[close_idx + 1] == '(' {
                        if let Some(close_p) = chars[close_idx + 2..].iter().position(|&c| c == ')')
                        {
                            for &c in &chars[i + 1..close_idx] {
                                out.push(c);
                            }
                            i = close_idx + 2 + close_p + 1;
                            continue;
                        }
                    }
                }
                out.push('[');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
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
        assert_eq!((outline[1].level, outline[1].title.as_str()), (2, "二级 链接"));
        assert_eq!((outline[2].level, outline[2].title.as_str()), (3, "三级标题"));
    }
}
