#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocStats {
    pub cjk_chars: usize,
    pub latin_words: usize,
    pub total_chars: usize,
    pub lines: usize,
    pub reading_minutes: usize,
}

impl DocStats {
    pub fn total_words(self) -> usize {
        self.cjk_chars + self.latin_words
    }
}

pub fn compute_stats(text: &str) -> DocStats {
    let mut cjk_chars = 0usize;
    let mut latin_words = 0usize;
    let mut in_word = false;
    let mut total_chars = 0usize;
    let mut newlines = 0usize;
    let mut prev_cr = false;

    for ch in text.chars() {
        total_chars += 1;
        if ch == '\n' {
            if !prev_cr {
                newlines += 1;
            }
            prev_cr = false;
            in_word = false;
        } else if ch == '\r' {
            newlines += 1;
            prev_cr = true;
            in_word = false;
        } else {
            prev_cr = false;
            if is_cjk(ch) {
                cjk_chars += 1;
                in_word = false;
            } else if ch.is_alphanumeric() || ch == '_' {
                if !in_word {
                    latin_words += 1;
                    in_word = true;
                }
            } else {
                in_word = false;
            }
        }
    }

    let lines = if text.is_empty() { 1 } else { newlines + 1 };

    let minutes_float = (cjk_chars as f64 / 400.0) + (latin_words as f64 / 220.0);
    let reading_minutes = if cjk_chars + latin_words == 0 {
        0
    } else {
        minutes_float.ceil().max(1.0) as usize
    };

    DocStats {
        cjk_chars,
        latin_words,
        total_chars,
        lines,
        reading_minutes,
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F
    )
}

/// Wraps a selected span with Markdown markers (e.g. `**`, `*`, `` ` ``, `~~`),
/// unwrapping only when `prefix` and `suffix` form a matching outer pair.
pub fn wrap_inline(text: &str, prefix: &str, suffix: &str) -> String {
    if is_matching_outer_pair(text, prefix, suffix) {
        text[prefix.len()..text.len() - suffix.len()].to_owned()
    } else {
        format!("{prefix}{text}{suffix}")
    }
}

fn is_matching_outer_pair(text: &str, prefix: &str, suffix: &str) -> bool {
    if prefix.is_empty()
        || suffix.is_empty()
        || !text.starts_with(prefix)
        || !text.ends_with(suffix)
        || text.len() < prefix.len() + suffix.len()
    {
        return false;
    }
    let inner = &text[prefix.len()..text.len() - suffix.len()];
    if prefix == suffix {
        let mut chars = prefix.chars();
        let Some(delim) = chars.next() else {
            return false;
        };
        if chars.all(|c| c == delim) {
            let m = prefix.chars().count();
            let open_run = text.chars().take_while(|&c| c == delim).count();
            let close_run = text.chars().rev().take_while(|&c| c == delim).count();
            if delim == '`' && (open_run != m || close_run != m) {
                return false;
            }
            if m == 1 && open_run == 2 && close_run == 2 {
                return false;
            }
            if !inner.is_empty() && inner.chars().all(|c| c == delim) {
                return false;
            }
            // Reject when an unescaped run of the exact marker length appears inside `inner`.
            let bytes = inner.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() {
                if delim != '`' && bytes[i] == b'\\' {
                    i += inner[i + 1..]
                        .chars()
                        .next()
                        .map_or(1, |c| 1 + c.len_utf8());
                    continue;
                }
                let ch = inner[i..].chars().next().unwrap();
                if ch == delim {
                    let mut run = 0usize;
                    let mut j = i;
                    while j < bytes.len() {
                        let c = inner[j..].chars().next().unwrap();
                        if c != delim {
                            break;
                        }
                        run += 1;
                        j += c.len_utf8();
                    }
                    if run == m {
                        return false;
                    }
                    i = j;
                } else {
                    i += ch.len_utf8();
                }
            }
            return true;
        }
        return !inner.contains(prefix);
    }

    let mut depth = 0usize;
    let mut i = 0usize;
    while i < inner.len() {
        if inner[i..].starts_with(prefix) {
            depth += 1;
            i += prefix.len();
        } else if inner[i..].starts_with(suffix) {
            if depth == 0 {
                return false;
            }
            depth -= 1;
            i += suffix.len();
        } else {
            let ch = inner[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }
    }
    depth == 0
}

/// Sets or toggles an ATX heading level (1..=6; 0 clears heading markers) on a single line.
pub fn toggle_heading_line(line: &str, level: u8) -> String {
    let (existing, body) = if let Some(trimmed) = crate::blocks::strip_block_indent(line) {
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        let rest = &trimmed[hashes..];
        let is_atx = (1..=6).contains(&hashes)
            && (rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t'));

        if is_atx {
            (hashes, rest.trim_start_matches([' ', '\t']))
        } else {
            (0, trimmed)
        }
    } else {
        (0, line)
    };

    if level == 0 || (existing > 0 && existing == level as usize) {
        body.to_owned()
    } else {
        format!("{} {body}", "#".repeat(level.clamp(1, 6) as usize))
    }
}

pub fn insert_table_template() -> &'static str {
    "| 列 1 | 列 2 | 列 3 |\n| --- | --- | --- |\n| 内容 | 内容 | 内容 |"
}

/// Exports a clean, Portix-themed standalone HTML document for sharing or browser printing to PDF.
pub fn export_standalone_html(title: &str, markdown_source: &str, dark: bool) -> String {
    let (bg, fg, muted, border, code_bg, accent) = if dark {
        (
            "#090b0f", "#f1f5f9", "#8d99ab", "#262d38", "#161b22", "#2ed39a",
        )
    } else {
        (
            "#ffffff", "#0f172a", "#566478", "#dde3eb", "#f7f8fa", "#059669",
        )
    };
    let escaped_title = escape_html(title);
    let body = render_basic_html(markdown_source);
    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{escaped_title}</title>
<style>
:root {{ color-scheme: {scheme}; }}
body {{ margin: 0; padding: 48px 24px; background: {bg}; color: {fg}; font: 15px/1.75 "PingFang SC","HarmonyOS Sans SC","MiSans","Noto Sans SC","Segoe UI",sans-serif; }}
main {{ max-width: 780px; margin: 0 auto; }}
h1,h2,h3,h4 {{ font-weight: 600; line-height: 1.35; margin: 1.4em 0 0.6em; }}
h1 {{ font-size: 1.9em; border-bottom: 1px solid {border}; padding-bottom: 0.3em; }}
h2 {{ font-size: 1.45em; }}
blockquote {{ margin: 1em 0; padding: 0.4em 1em; border-left: 3px solid {accent}; color: {muted}; background: {code_bg}; border-radius: 0 7px 7px 0; }}
pre {{ background: {code_bg}; border: 1px solid {border}; border-radius: 8px; padding: 14px 16px; overflow-x: auto; font: 13px/1.6 "JetBrains Mono",Consolas,monospace; }}
code {{ font-family: "JetBrains Mono",Consolas,monospace; background: {code_bg}; padding: 2px 5px; border-radius: 4px; font-size: 0.9em; }}
pre code {{ background: none; padding: 0; }}
table {{ border-collapse: collapse; width: 100%; margin: 1em 0; }}
th,td {{ border: 1px solid {border}; padding: 8px 12px; text-align: left; }}
th {{ background: {code_bg}; }}
hr {{ border: none; border-top: 1px solid {border}; margin: 1.8em 0; }}
a {{ color: {accent}; }}
</style>
</head>
<body><main>{body}</main></body>
</html>"#,
        scheme = if dark { "dark" } else { "light" },
    )
}

fn write_escaped_html(out: &mut String, s: &str) {
    let mut last = 0usize;
    for (idx, b) in s.bytes().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#x27;",
            _ => continue,
        };
        out.push_str(&s[last..idx]);
        out.push_str(esc);
        last = idx + 1;
    }
    out.push_str(&s[last..]);
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    write_escaped_html(&mut out, s);
    out
}

fn strip_ordered_marker(t: &str) -> Option<&str> {
    let digits = t.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 9 {
        let rest = &t[digits..];
        if let Some(item) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some(item);
        }
    }
    None
}

fn render_basic_html(src: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(src.len());
    for block in crate::blocks::split_blocks(src) {
        match block.kind {
            crate::blocks::BlockKind::Heading(lvl) => {
                let text = crate::blocks::strip_block_indent(&block.raw)
                    .and_then(crate::outline::strip_atx_markers)
                    .map(|(_, title)| title)
                    .unwrap_or_else(|| {
                        crate::blocks::split_lines_with_offsets(&block.raw)
                            .first()
                            .map(|l| l.3.trim())
                            .unwrap_or("")
                    });
                let _ = write!(&mut out, "<h{lvl}>");
                write_escaped_html(&mut out, text);
                let _ = writeln!(&mut out, "</h{lvl}>");
            }
            crate::blocks::BlockKind::CodeFence { .. } => {
                let lines = crate::blocks::split_lines_with_offsets(&block.raw);
                out.push_str("<pre><code>");
                if lines.len() >= 2 {
                    let has_closing =
                        crate::blocks::detect_fence_open(lines[0].3).is_some_and(|(fc, flen)| {
                            crate::blocks::is_fence_close(lines[lines.len() - 1].3, fc, flen)
                        });
                    let end = if has_closing {
                        lines.len() - 1
                    } else {
                        lines.len()
                    };
                    for (idx, l) in lines[1..end].iter().enumerate() {
                        if idx > 0 {
                            out.push('\n');
                        }
                        write_escaped_html(&mut out, l.3);
                    }
                }
                out.push_str("</code></pre>\n");
            }
            crate::blocks::BlockKind::Blockquote => {
                out.push_str("<blockquote>");
                for (idx, (_, _, _, l)) in crate::blocks::split_lines_with_offsets(&block.raw)
                    .into_iter()
                    .enumerate()
                {
                    if idx > 0 {
                        out.push_str("<br>");
                    }
                    let after_indent =
                        crate::blocks::strip_block_indent(l).unwrap_or(l.trim_start());
                    let content = after_indent
                        .strip_prefix('>')
                        .map(|rest| rest.strip_prefix(' ').unwrap_or(rest))
                        .unwrap_or(after_indent);
                    write_escaped_html(&mut out, content);
                }
                out.push_str("</blockquote>\n");
            }
            crate::blocks::BlockKind::ThematicBreak => out.push_str("<hr>\n"),
            crate::blocks::BlockKind::Table => {
                let lines = crate::blocks::split_lines_with_offsets(&block.raw);
                if lines.len() >= 2 {
                    out.push_str("<table>\n<thead><tr>");
                    for cell in crate::blocks::split_table_cells(lines[0].3) {
                        out.push_str("<th>");
                        write_escaped_html(&mut out, cell);
                        out.push_str("</th>");
                    }
                    out.push_str("</tr></thead>\n<tbody>\n");
                    for (_, _, _, row) in &lines[2..] {
                        out.push_str("<tr>");
                        for cell in crate::blocks::split_table_cells(row) {
                            out.push_str("<td>");
                            write_escaped_html(&mut out, cell);
                            out.push_str("</td>");
                        }
                        out.push_str("</tr>\n");
                    }
                    out.push_str("</tbody>\n</table>\n");
                } else {
                    out.push_str("<p>");
                    write_escaped_html(&mut out, &block.raw);
                    out.push_str("</p>\n");
                }
            }
            crate::blocks::BlockKind::List => {
                let lines = crate::blocks::split_lines_with_offsets(&block.raw);
                let mut current_tag: Option<&'static str> = None;
                let mut item_open = false;

                for (_, _, _, line) in lines {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let marker = crate::blocks::strip_block_indent(line).and_then(|t| {
                        if let Some(rest) = t
                            .strip_prefix("- ")
                            .or_else(|| t.strip_prefix("* "))
                            .or_else(|| t.strip_prefix("+ "))
                        {
                            Some(("ul", rest))
                        } else {
                            strip_ordered_marker(t).map(|rest| ("ol", rest))
                        }
                    });
                    if let Some((tag, item)) = marker {
                        if item_open {
                            out.push_str("</li>\n");
                        }
                        if current_tag != Some(tag) {
                            if let Some(prev) = current_tag {
                                let _ = writeln!(&mut out, "</{prev}>");
                            }
                            let _ = writeln!(&mut out, "<{tag}>");
                            current_tag = Some(tag);
                        }
                        out.push_str("<li>");
                        write_escaped_html(&mut out, item);
                        item_open = true;
                    } else if item_open {
                        out.push(' ');
                        write_escaped_html(&mut out, line.trim());
                    } else {
                        if current_tag != Some("ul") {
                            if let Some(prev) = current_tag {
                                let _ = writeln!(&mut out, "</{prev}>");
                            }
                            out.push_str("<ul>\n");
                            current_tag = Some("ul");
                        }
                        out.push_str("<li>");
                        write_escaped_html(&mut out, line.trim());
                        item_open = true;
                    }
                }
                if item_open {
                    out.push_str("</li>\n");
                }
                if let Some(tag) = current_tag {
                    let _ = writeln!(&mut out, "</{tag}>");
                }
            }
            crate::blocks::BlockKind::Frontmatter => {}
            crate::blocks::BlockKind::Paragraph => {
                out.push_str("<p>");
                write_escaped_html(&mut out, &block.raw);
                out.push_str("</p>\n");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_cjk_and_latin_words_and_reading_time() {
        let stats = compute_stats("# 你好世界\nHello Nib editor!\n");
        assert_eq!(stats.cjk_chars, 4);
        assert_eq!(stats.latin_words, 3);
        assert_eq!(stats.total_words(), 7);
        assert_eq!(stats.reading_minutes, 1);
    }

    #[test]
    fn toggles_heading_levels_cleanly() {
        assert_eq!(toggle_heading_line("标题", 2), "## 标题");
        assert_eq!(toggle_heading_line("## 标题", 2), "标题");
        assert_eq!(toggle_heading_line("## 标题", 3), "### 标题");
        assert_eq!(toggle_heading_line("#\tTitle", 1), "Title");
        assert_eq!(toggle_heading_line("#\tTitle", 2), "## Title");
        assert_eq!(toggle_heading_line("###", 3), "");
        assert_eq!(toggle_heading_line("###", 0), "");
        assert_eq!(toggle_heading_line("### ", 0), "");
        assert_eq!(toggle_heading_line("#hashtag", 1), "# #hashtag");
    }

    #[test]
    fn html_export_handles_unclosed_fence_blockquote_br_tables_and_ordered_lists() {
        let md = "```rust\nlet x = 1;\nlet y = 2;\n";
        let html = export_standalone_html("Test", md, false);
        assert!(html.contains("<pre><code>let x = 1;\nlet y = 2;</code></pre>"));

        let bq = "> line <1>\n> line &2\n";
        let bq_html = export_standalone_html("BQ", bq, false);
        assert!(bq_html.contains("<blockquote>line &lt;1&gt;<br>line &amp;2</blockquote>"));
        assert!(!bq_html.contains("&lt;br&gt;"));

        let tbl = "| H1 | H2 |\n| --- | :---: |\n| a | <b&c> |\n";
        let tbl_html = export_standalone_html("Tbl", tbl, false);
        assert!(tbl_html.contains("<table>\n<thead><tr><th>H1</th><th>H2</th></tr></thead>\n<tbody>\n<tr><td>a</td><td>&lt;b&amp;c&gt;</td></tr>\n</tbody>\n</table>"));

        let ol = "1. First\n2) <Second>\n";
        let ol_html = export_standalone_html("OL", ol, false);
        assert!(ol_html.contains("<ol>\n<li>First</li>\n<li>&lt;Second&gt;</li>\n</ol>"));
    }

    #[test]
    fn html_export_fixes_lists_headings_quotes_tables_and_single_quote_escape() {
        let md = "- a\n  cont\n\n- b\n1. one\n2. two\n";
        let html = export_standalone_html("L", md, false);
        assert!(html.contains(
            "<ul>\n<li>a cont</li>\n<li>b</li>\n</ul>\n<ol>\n<li>one</li>\n<li>two</li>\n</ol>"
        ));

        let h = "## C# ###\n\nSetext\n===\n";
        let hh = export_standalone_html("H", h, false);
        assert!(hh.contains("<h2>C#</h2>"));
        assert!(hh.contains("<h1>Setext</h1>"));

        let bq = ">> nested's quote\n";
        let bqh = export_standalone_html("Q", bq, false);
        assert!(bqh.contains("<blockquote>&gt; nested&#x27;s quote</blockquote>"));

        let tbl = "| a \\| b | c |\n| --- | --- |\n| 1 \\| 2 | 3 |\n";
        let th = export_standalone_html("T", tbl, false);
        assert!(th.contains("<th>a \\| b</th><th>c</th>"));
        assert!(th.contains("<td>1 \\| 2</td><td>3</td>"));
    }

    #[test]
    fn wrap_inline_checks_matching_outer_pairs_and_toggle_keeps_code_indent() {
        assert_eq!(wrap_inline("**hello**", "**", "**"), "hello");
        assert_eq!(
            wrap_inline("**a** and **b**", "**", "**"),
            "****a** and **b****"
        );
        assert_eq!(wrap_inline("*a **b** c*", "*", "*"), "a **b** c");
        assert_eq!(wrap_inline("**a**", "*", "*"), "***a***");
        assert_eq!(wrap_inline("`a` + `b`", "`", "`"), "``a` + `b``");
        assert_eq!(wrap_inline("`a ``b`` c`", "`", "`"), "a ``b`` c");
        assert_eq!(wrap_inline("(a) + (b)", "(", ")"), "((a) + (b))");
        assert_eq!(wrap_inline("(a (b) c)", "(", ")"), "a (b) c");
        assert_eq!(toggle_heading_line("    code", 0), "    code");
        assert_eq!(toggle_heading_line("    # code", 0), "    # code");
        assert_eq!(compute_stats("a\rb\r\nc\n").lines, 4);
    }
}
