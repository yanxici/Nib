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

    for ch in text.chars() {
        total_chars += 1;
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

    let lines = if text.is_empty() {
        1
    } else {
        text.bytes().filter(|&b| b == b'\n').count() + 1
    };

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

/// Wraps a selected span with Markdown markers (e.g. `**`, `*`, `` ` ``, `~~`).
pub fn wrap_inline(text: &str, prefix: &str, suffix: &str) -> String {
    if text.starts_with(prefix) && text.ends_with(suffix) && text.len() >= prefix.len() + suffix.len()
    {
        text[prefix.len()..text.len() - suffix.len()].to_owned()
    } else {
        format!("{prefix}{text}{suffix}")
    }
}

/// Sets or toggles an ATX heading level (1..=6; 0 clears heading markers) on a single line.
pub fn toggle_heading_line(line: &str, level: u8) -> String {
    let trimmed = line.trim_start();
    let existing = trimmed.bytes().take_while(|&b| b == b'#').count();
    let body = if existing > 0 && trimmed[existing..].starts_with(' ') {
        trimmed[existing + 1..].trim_start()
    } else {
        trimmed
    };
    if level == 0 || existing == level as usize {
        body.to_owned()
    } else {
        format!("{} {body}", "#".repeat(level.min(6) as usize))
    }
}

pub fn insert_table_template() -> &'static str {
    "| 列 1 | 列 2 | 列 3 |\n| --- | --- | --- |\n| 内容 | 内容 | 内容 |"
}

/// Exports a clean, Portix-themed standalone HTML document for sharing or browser printing to PDF.
pub fn export_standalone_html(title: &str, markdown_source: &str, dark: bool) -> String {
    let (bg, fg, muted, border, code_bg, accent) = if dark {
        ("#090b0f", "#f1f5f9", "#8d99ab", "#262d38", "#161b22", "#2ed39a")
    } else {
        ("#ffffff", "#0f172a", "#566478", "#dde3eb", "#f7f8fa", "#059669")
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

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_basic_html(src: &str) -> String {
    let mut out = String::new();
    for block in crate::blocks::split_blocks(src) {
        match block.kind {
            crate::blocks::BlockKind::Heading(lvl) => {
                let text = block.raw.trim_start_matches('#').trim();
                out.push_str(&format!("<h{lvl}>{}</h{lvl}>\n", escape_html(text)));
            }
            crate::blocks::BlockKind::CodeFence { .. } => {
                let inner: Vec<&str> = block.raw.lines().collect();
                let code = if inner.len() >= 2 {
                    inner[1..inner.len() - 1].join("\n")
                } else {
                    String::new()
                };
                out.push_str(&format!("<pre><code>{}</code></pre>\n", escape_html(&code)));
            }
            crate::blocks::BlockKind::Blockquote => {
                let text: String = block
                    .raw
                    .lines()
                    .map(|l| l.trim_start().trim_start_matches('>').trim_start())
                    .collect::<Vec<_>>()
                    .join("<br>");
                out.push_str(&format!("<blockquote>{}</blockquote>\n", escape_html(&text)));
            }
            crate::blocks::BlockKind::ThematicBreak => out.push_str("<hr>\n"),
            crate::blocks::BlockKind::List => {
                out.push_str("<ul>\n");
                for line in block.raw.lines() {
                    let t = line.trim_start();
                    let item = t
                        .strip_prefix("- ")
                        .or_else(|| t.strip_prefix("* "))
                        .or_else(|| t.strip_prefix("+ "))
                        .unwrap_or(t);
                    out.push_str(&format!("<li>{}</li>\n", escape_html(item)));
                }
                out.push_str("</ul>\n");
            }
            crate::blocks::BlockKind::Frontmatter => {}
            _ => {
                out.push_str(&format!("<p>{}</p>\n", escape_html(&block.raw)));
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
    }
}
