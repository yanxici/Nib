use gpui_base::input::{Rope, RopeExt, SyntaxContext, SyntaxContextProvider};
use ropey::LineType;

/// Comment and string rules derived from the canonical language name.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CommentStyle {
    pub slash_slash: bool,
    pub block_slash_star: bool,
    pub nested_block_comments: bool,
    pub hash: bool,
    pub double_dash: bool,
    pub backtick: bool,
    pub raw_backtick: bool,
    pub single_quote: bool,
    pub backslash_escape: bool,
    pub doubled_single_quote: bool,
    pub rust_lifetimes: bool,
    pub rust_raw_strings: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ScanState {
    pub block_comment_depth: usize,
    pub raw_string_hashes: Option<usize>,
}

impl CommentStyle {
    pub(crate) fn for_language(language: &str) -> Self {
        match language {
            "rust" => Self {
                slash_slash: true,
                block_slash_star: true,
                nested_block_comments: true,
                hash: false,
                double_dash: false,
                backtick: false,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: true,
                rust_raw_strings: true,
            },
            "go" => Self {
                slash_slash: true,
                block_slash_star: true,
                nested_block_comments: false,
                hash: false,
                double_dash: false,
                backtick: true,
                raw_backtick: true,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "c" | "cpp" | "java" | "csharp" | "kotlin" | "swift" | "zig" | "scala" | "dart"
            | "objective-c" | "objective-c++" | "jsonc" => Self {
                slash_slash: true,
                block_slash_star: true,
                nested_block_comments: matches!(language, "kotlin" | "swift"),
                hash: false,
                double_dash: false,
                backtick: false,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "javascript" | "typescript" | "tsx" | "jsx" => Self {
                slash_slash: true,
                block_slash_star: true,
                nested_block_comments: false,
                hash: false,
                double_dash: false,
                backtick: true,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "css" | "scss" | "less" => Self {
                slash_slash: language != "css",
                block_slash_star: true,
                nested_block_comments: false,
                hash: false,
                double_dash: false,
                backtick: false,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "sql" => Self {
                slash_slash: false,
                block_slash_star: true,
                nested_block_comments: false,
                hash: false,
                double_dash: true,
                backtick: true,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: false,
                doubled_single_quote: true,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "lua" | "haskell" => Self {
                slash_slash: false,
                block_slash_star: false,
                nested_block_comments: false,
                hash: false,
                double_dash: true,
                backtick: false,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "bash" | "shell" | "sh" | "zsh" => Self {
                slash_slash: false,
                block_slash_star: false,
                nested_block_comments: false,
                hash: true,
                double_dash: false,
                backtick: true,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "python" | "toml" | "yaml" | "ruby" | "perl" | "make" | "dockerfile" | "r"
            | "elixir" | "nim" | "ini" => Self {
                slash_slash: false,
                block_slash_star: false,
                nested_block_comments: false,
                hash: true,
                double_dash: false,
                backtick: false,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "php" => Self {
                slash_slash: true,
                block_slash_star: true,
                nested_block_comments: false,
                hash: true,
                double_dash: false,
                backtick: true,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            "json" => Self {
                slash_slash: false,
                block_slash_star: false,
                nested_block_comments: false,
                hash: false,
                double_dash: false,
                backtick: false,
                raw_backtick: false,
                single_quote: false,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
            },
            _ => Self {
                slash_slash: true,
                block_slash_star: true,
                nested_block_comments: false,
                hash: true,
                double_dash: false,
                backtick: true,
                raw_backtick: false,
                single_quote: true,
                backslash_escape: true,
                doubled_single_quote: false,
                rust_lifetimes: false,
                rust_raw_strings: false,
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

/// If `bytes[i]` starts a Rust raw string (`r"..."`, `r#"..."#`, `br"..."`, `br#"..."#`),
/// returns `(hash_count, content_start)`.
pub(crate) fn rust_raw_string_open(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if i > 0 {
        let prev = bytes[i - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return None;
        }
    }
    let mut p = if bytes.get(i) == Some(&b'r') {
        i + 1
    } else if bytes.get(i) == Some(&b'b') && bytes.get(i + 1) == Some(&b'r') {
        i + 2
    } else {
        return None;
    };
    let mut hashes = 0usize;
    while bytes.get(p) == Some(&b'#') {
        hashes += 1;
        p += 1;
    }
    (bytes.get(p) == Some(&b'"')).then_some((hashes, p + 1))
}

/// If `bytes[i]` closes a Rust raw string with `hashes` trailing `#` delimiters,
/// returns the index immediately after the closing delimiter.
pub(crate) fn rust_raw_string_close(bytes: &[u8], i: usize, hashes: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let rest = bytes.get(i + 1..i + 1 + hashes)?;
    rest.iter().all(|&c| c == b'#').then_some(i + 1 + hashes)
}

/// If `bytes[i]` is `'` and starts a valid Rust char literal (not a lifetime like `'a`),
/// returns the index immediately after the closing `'`.
pub(crate) fn rust_char_literal_end(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    let next = *bytes.get(i + 1)?;
    if next == b'\\' {
        let esc = *bytes.get(i + 2)?;
        match esc {
            b'n' | b'r' | b't' | b'\\' | b'0' | b'\'' | b'"' => {
                (bytes.get(i + 3) == Some(&b'\'')).then_some(i + 4)
            }
            b'x' => {
                let h1 = *bytes.get(i + 3)?;
                let h2 = *bytes.get(i + 4)?;
                (h1.is_ascii_hexdigit()
                    && h2.is_ascii_hexdigit()
                    && bytes.get(i + 5) == Some(&b'\''))
                .then_some(i + 6)
            }
            b'u' => {
                if bytes.get(i + 3) != Some(&b'{') {
                    return None;
                }
                let mut j = i + 4;
                let mut digits = 0usize;
                while j < bytes.len() && bytes[j] != b'}' {
                    if !bytes[j].is_ascii_hexdigit() || digits >= 6 {
                        return None;
                    }
                    digits += 1;
                    j += 1;
                }
                if digits == 0 || bytes.get(j) != Some(&b'}') {
                    return None;
                }
                (bytes.get(j + 1) == Some(&b'\'')).then_some(j + 2)
            }
            _ => None,
        }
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

        let mut scan_state = ScanState::default();
        if self.style.block_slash_star || self.style.rust_raw_strings {
            let start_row = row.saturating_sub(MAX_BLOCK_COMMENT_LOOKBACK_LINES);
            let mut scanned_bytes = 0usize;
            let mut prev_rows = Vec::new();
            for r in (start_row..row).rev() {
                let slice = text.line(r, LineType::LF);
                if scanned_bytes + slice.len() > MAX_CONTEXT_SCAN_BYTES {
                    break;
                }
                scanned_bytes += slice.len();
                prev_rows.push(r);
            }
            let mut line_buf = String::new();
            for r in prev_rows.into_iter().rev() {
                let slice = text.line(r, LineType::LF);
                line_buf.clear();
                for chunk in slice.chunks() {
                    line_buf.push_str(chunk);
                }
                let (_, next_state) =
                    scan_prefix(self.style, line_buf.as_bytes(), line_buf.len(), scan_state);
                scan_state = next_state;
            }
        }

        let line_slice = text.line(row, LineType::LF);
        let mut line_buf = String::with_capacity(col.min(256));
        for chunk in line_slice.chunks() {
            if line_buf.len() >= col {
                break;
            }
            let mut take = (col - line_buf.len()).min(chunk.len());
            while take > 0 && !chunk.is_char_boundary(take) {
                take -= 1;
            }
            if take == 0 {
                break;
            }
            line_buf.push_str(&chunk[..take]);
        }
        let (ctx, _) = scan_prefix(self.style, line_buf.as_bytes(), line_buf.len(), scan_state);
        ctx
    }
}

fn scan_prefix(
    style: CommentStyle,
    bytes: &[u8],
    limit: usize,
    mut state: ScanState,
) -> (SyntaxContext, ScanState) {
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut i = 0usize;
    let end = limit.min(bytes.len());

    while i < end {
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
            return (SyntaxContext::Comment, state);
        }
        if style.rust_raw_strings
            && let Some((hashes, content_start)) = rust_raw_string_open(bytes, i)
        {
            if content_start > end {
                return (SyntaxContext::String, state);
            }
            state.raw_string_hashes = Some(hashes);
            i = content_start;
            continue;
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
                        return (SyntaxContext::String, state);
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

    if state.block_comment_depth > 0 {
        (SyntaxContext::Comment, state)
    } else if state.raw_string_hashes.is_some() || quote.is_some() {
        (SyntaxContext::String, state)
    } else {
        (SyntaxContext::Code, state)
    }
}
