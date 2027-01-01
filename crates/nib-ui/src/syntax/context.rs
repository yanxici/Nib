use gpui_base::input::{Rope, RopeExt, SyntaxContext, SyntaxContextProvider};
use ropey::LineType;

/// Comment and string rules derived from the canonical language name.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CommentStyle {
    pub slash_slash: bool,
    pub block_slash_star: bool,
    pub hash: bool,
    pub double_dash: bool,
    pub backtick: bool,
    pub single_quote: bool,
    pub rust_lifetimes: bool,
}

impl CommentStyle {
    pub(crate) fn for_language(language: &str) -> Self {
        match language {
            "rust" => Self {
                slash_slash: true,
                block_slash_star: true,
                hash: false,
                double_dash: false,
                backtick: false,
                single_quote: true,
                rust_lifetimes: true,
            },
            "c" | "cpp" | "go" | "java" | "csharp" | "kotlin" | "swift" | "zig" | "scala"
            | "dart" | "objective-c" | "objective-c++" | "jsonc" => Self {
                slash_slash: true,
                block_slash_star: true,
                hash: false,
                double_dash: false,
                backtick: false,
                single_quote: true,
                rust_lifetimes: false,
            },
            "javascript" | "typescript" | "tsx" | "jsx" => Self {
                slash_slash: true,
                block_slash_star: true,
                hash: false,
                double_dash: false,
                backtick: true,
                single_quote: true,
                rust_lifetimes: false,
            },
            "css" | "scss" | "less" => Self {
                slash_slash: language != "css",
                block_slash_star: true,
                hash: false,
                double_dash: false,
                backtick: false,
                single_quote: true,
                rust_lifetimes: false,
            },
            "sql" => Self {
                slash_slash: false,
                block_slash_star: true,
                hash: false,
                double_dash: true,
                backtick: true,
                single_quote: true,
                rust_lifetimes: false,
            },
            "lua" | "haskell" => Self {
                slash_slash: false,
                block_slash_star: false,
                hash: false,
                double_dash: true,
                backtick: false,
                single_quote: true,
                rust_lifetimes: false,
            },
            "bash" | "shell" | "sh" | "zsh" => Self {
                slash_slash: false,
                block_slash_star: false,
                hash: true,
                double_dash: false,
                backtick: true,
                single_quote: true,
                rust_lifetimes: false,
            },
            "python" | "toml" | "yaml" | "ruby" | "perl" | "make" | "dockerfile" | "r"
            | "elixir" | "nim" | "ini" => Self {
                slash_slash: false,
                block_slash_star: false,
                hash: true,
                double_dash: false,
                backtick: false,
                single_quote: true,
                rust_lifetimes: false,
            },
            "php" => Self {
                slash_slash: true,
                block_slash_star: true,
                hash: true,
                double_dash: false,
                backtick: true,
                single_quote: true,
                rust_lifetimes: false,
            },
            "json" => Self {
                slash_slash: false,
                block_slash_star: false,
                hash: false,
                double_dash: false,
                backtick: false,
                single_quote: false,
                rust_lifetimes: false,
            },
            _ => Self {
                slash_slash: true,
                block_slash_star: true,
                hash: true,
                double_dash: false,
                backtick: true,
                single_quote: true,
                rust_lifetimes: false,
            },
        }
    }

    pub(crate) fn is_line_comment_at(self, bytes: &[u8], i: usize) -> bool {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        (self.slash_slash && b == b'/' && next == Some(b'/'))
            || (self.double_dash && b == b'-' && next == Some(b'-'))
            || (self.hash && b == b'#')
    }
}

/// If `bytes[i]` is `'` and starts a valid Rust char literal (not a lifetime like `'a`),
/// returns the index immediately after the closing `'`.
pub(crate) fn rust_char_literal_end(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    let next = *bytes.get(i + 1)?;
    if next == b'\\' {
        // Escaped char literal: '\n', '\'', '\x7f', '\u{1234}'
        let mut j = i + 2;
        if j >= bytes.len() {
            return None;
        }
        let max = (j + 10).min(bytes.len());
        j += 1;
        while j < max {
            if bytes[j] == b'\'' {
                return Some(j + 1);
            }
            if bytes[j] == b'\n' || bytes[j] == b'\r' {
                return None;
            }
            j += 1;
        }
        None
    } else {
        // Single UTF-8 scalar value followed immediately by `'`.
        let s = std::str::from_utf8(&bytes[i + 1..]).ok()?;
        let ch = s.chars().next()?;
        let end = i + 1 + ch.len_utf8();
        if bytes.get(end) == Some(&b'\'') {
            Some(end + 1)
        } else {
            None
        }
    }
}

pub(crate) struct NibSyntaxContextProvider {
    style: CommentStyle,
}

impl NibSyntaxContextProvider {
    pub(crate) fn for_language(language: &str) -> Self {
        Self {
            style: CommentStyle::for_language(language),
        }
    }
}

const MAX_CONTEXT_SCAN_BYTES: usize = 32 * 1024;
const MAX_BLOCK_COMMENT_LOOKBACK_LINES: usize = 64;

impl SyntaxContextProvider for NibSyntaxContextProvider {
    fn context_at(&self, text: &Rope, offset: usize) -> SyntaxContext {
        let len = text.len();
        if len == 0 {
            return SyntaxContext::Code;
        }
        let clamped = offset.min(len);
        let row = text.offset_to_point(clamped).row;
        let line_start = text.line_start_offset(row);
        let col = clamped.saturating_sub(line_start);
        if col > MAX_CONTEXT_SCAN_BYTES {
            return SyntaxContext::Code;
        }

        let mut in_block_comment = false;
        if self.style.block_slash_star {
            let start_row = row.saturating_sub(MAX_BLOCK_COMMENT_LOOKBACK_LINES);
            let mut scanned_bytes = 0usize;
            let mut line_buf = String::new();
            for r in start_row..row {
                let slice = text.line(r, LineType::LF);
                if scanned_bytes + slice.len() > MAX_CONTEXT_SCAN_BYTES {
                    in_block_comment = false;
                    break;
                }
                scanned_bytes += slice.len();
                line_buf.clear();
                for chunk in slice.chunks() {
                    line_buf.push_str(chunk);
                }
                let (_, next_block) = scan_prefix(
                    self.style,
                    line_buf.as_bytes(),
                    line_buf.len(),
                    in_block_comment,
                );
                in_block_comment = next_block;
            }
        }

        let line_slice = text.line(row, LineType::LF);
        let mut line_buf = String::with_capacity(col.min(256));
        for chunk in line_slice.chunks() {
            if line_buf.len() >= col {
                break;
            }
            let take = (col - line_buf.len()).min(chunk.len());
            line_buf.push_str(&chunk[..take]);
        }
        let (ctx, _) = scan_prefix(
            self.style,
            line_buf.as_bytes(),
            line_buf.len(),
            in_block_comment,
        );
        ctx
    }
}

fn scan_prefix(
    style: CommentStyle,
    bytes: &[u8],
    limit: usize,
    mut in_block_comment: bool,
) -> (SyntaxContext, bool) {
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut i = 0usize;
    let end = limit.min(bytes.len());

    while i < end {
        let b = bytes[i];
        if in_block_comment {
            if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                in_block_comment = false;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == open {
                quote = None;
            }
            i += 1;
            continue;
        }

        if style.block_slash_star && b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            in_block_comment = true;
            i += 2;
            continue;
        }
        if style.is_line_comment_at(bytes, i) {
            return (SyntaxContext::Comment, false);
        }
        if b == b'"' {
            quote = Some(b'"');
            i += 1;
            continue;
        }
        if b == b'`' && style.backtick {
            quote = Some(b'`');
            i += 1;
            continue;
        }
        if b == b'\'' && style.single_quote {
            if style.rust_lifetimes {
                if let Some(char_end) = rust_char_literal_end(bytes, i) {
                    if char_end > end {
                        return (SyntaxContext::String, false);
                    }
                    i = char_end;
                    continue;
                }
                i += 1;
                continue;
            }
            quote = Some(b'\'');
            i += 1;
            continue;
        }
        i += 1;
    }

    if in_block_comment {
        (SyntaxContext::Comment, true)
    } else if quote.is_some() {
        (SyntaxContext::String, false)
    } else {
        (SyntaxContext::Code, false)
    }
}
