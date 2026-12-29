use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use encoding_rs::GB18030;
use memchr::memchr;

/// Files above 50 MB automatically open in zero-copy mmap read-only mode.
pub const LARGE_FILE_READ_ONLY_BYTES: usize = 50 * 1024 * 1024;
const SPARSE_STRIDE: usize = 64;
static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gb18030,
}

impl Encoding {
    pub const ALL: [Self; 5] = [
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Gb18030,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Gb18030 => "GB18030",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
        }
    }
}

pub enum LoadedFile {
    Editable {
        text: String,
        encoding: Encoding,
        line_ending: LineEnding,
        byte_len: usize,
        lossy: bool,
    },
    LargeReadOnly(LargeMmapFile),
}

/// Memory-mapped read-only viewer for >50 MB text/log files with sparse line indexing.
pub struct LargeMmapFile {
    #[cfg(target_os = "windows")]
    mapping: WindowsMmap,
    #[cfg(not(target_os = "windows"))]
    bytes: Vec<u8>,
    sparse_offsets: Vec<usize>,
    total_lines: usize,
    encoding: Encoding,
    bom_len: usize,
    line_ending: LineEnding,
    max_line_bytes: usize,
}

impl LargeMmapFile {
    pub fn open(path: &Path) -> Result<Self> {
        #[cfg(target_os = "windows")]
        let mapping = WindowsMmap::open(path)?;
        #[cfg(not(target_os = "windows"))]
        let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;

        #[cfg(target_os = "windows")]
        let slice = mapping.as_bytes();
        #[cfg(not(target_os = "windows"))]
        let slice = bytes.as_slice();

        let (encoding, bom_len) = detect_large_encoding(slice);

        let mut pos = bom_len.min(slice.len());
        let mut sparse_offsets = vec![pos];
        let mut line_idx = 0usize;
        let mut lf_count = 0usize;
        let mut crlf_count = 0usize;
        let mut max_line_bytes = 0usize;

        while let Some((nl_start, next_pos)) = find_next_newline(slice, pos, encoding, bom_len) {
            let line_slice = strip_trailing_cr(&slice[pos..nl_start], encoding);
            if line_slice.len() < nl_start - pos {
                crlf_count += 1;
            } else {
                lf_count += 1;
            }
            max_line_bytes = max_line_bytes.max(line_slice.len());
            pos = next_pos;
            line_idx += 1;
            if line_idx.is_multiple_of(SPARSE_STRIDE) {
                sparse_offsets.push(pos);
            }
        }
        let tail_slice = strip_trailing_cr(&slice[pos..], encoding);
        max_line_bytes = max_line_bytes.max(tail_slice.len());

        let total_lines = line_idx + 1;
        let line_ending = if crlf_count > 0 && crlf_count * 2 >= (crlf_count + lf_count) {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        };

        Ok(Self {
            #[cfg(target_os = "windows")]
            mapping,
            #[cfg(not(target_os = "windows"))]
            bytes,
            sparse_offsets,
            total_lines,
            encoding,
            bom_len,
            line_ending,
            max_line_bytes,
        })
    }

    fn as_bytes(&self) -> &[u8] {
        #[cfg(target_os = "windows")]
        {
            self.mapping.as_bytes()
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.bytes.as_slice()
        }
    }

    pub fn byte_len(&self) -> usize {
        self.as_bytes().len()
    }

    pub fn line_count(&self) -> usize {
        self.total_lines
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn max_line_bytes(&self) -> usize {
        self.max_line_bytes
    }

    pub fn line_text(&self, line: usize) -> String {
        if line >= self.total_lines {
            return String::new();
        }
        let data = self.as_bytes();
        let bucket = line / SPARSE_STRIDE;
        let mut cur_line = bucket * SPARSE_STRIDE;
        let mut pos = self
            .sparse_offsets
            .get(bucket)
            .copied()
            .unwrap_or(self.bom_len)
            .min(data.len());
        while cur_line < line {
            let Some((_, next_pos)) = find_next_newline(data, pos, self.encoding, self.bom_len)
            else {
                return String::new();
            };
            pos = next_pos;
            cur_line += 1;
        }
        let end = find_next_newline(data, pos, self.encoding, self.bom_len)
            .map_or(data.len(), |(nl, _)| nl);
        let slice = strip_trailing_cr(&data[pos..end], self.encoding);

        // Cap single pathological minified lines so UI layout never stalls.
        const MAX_LINE_BYTES: usize = 8192;
        match self.encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => {
                if slice.len() > MAX_LINE_BYTES {
                    let mut cut = MAX_LINE_BYTES;
                    let mut steps = 0usize;
                    while cut > 0 && steps < 3 && (slice[cut] & 0xC0) == 0x80 {
                        cut -= 1;
                        steps += 1;
                    }
                    let mut out = String::from_utf8_lossy(&slice[..cut]).into_owned();
                    out.push_str(" ...");
                    return out;
                }
                String::from_utf8_lossy(slice).into_owned()
            }
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let be = matches!(self.encoding, Encoding::Utf16Be);
                if slice.len() > MAX_LINE_BYTES {
                    let mut cut = MAX_LINE_BYTES & !1;
                    if cut >= 2 {
                        let last_cu = if be {
                            u16::from_be_bytes([slice[cut - 2], slice[cut - 1]])
                        } else {
                            u16::from_le_bytes([slice[cut - 2], slice[cut - 1]])
                        };
                        if (0xD800..=0xDBFF).contains(&last_cu) {
                            cut -= 2;
                        }
                    }
                    let (mut out, _) = decode_utf16_bytes(&slice[..cut], be);
                    out.push_str(" ...");
                    return out;
                }
                decode_utf16_bytes(slice, be).0
            }
            Encoding::Gb18030 => {
                if slice.len() > MAX_LINE_BYTES {
                    let mut dec = GB18030.new_decoder_without_bom_handling();
                    let mut out = String::with_capacity(MAX_LINE_BYTES + 4);
                    let _ = dec.decode_to_string(&slice[..MAX_LINE_BYTES], &mut out, false);
                    out.push_str(" ...");
                    return out;
                }
                GB18030.decode_without_bom_handling(slice).0.into_owned()
            }
        }
    }
}

fn detect_large_encoding(slice: &[u8]) -> (Encoding, usize) {
    if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (Encoding::Utf8Bom, 3);
    }
    if slice.starts_with(&[0xFF, 0xFE]) {
        return (Encoding::Utf16Le, 2);
    }
    if slice.starts_with(&[0xFE, 0xFF]) {
        return (Encoding::Utf16Be, 2);
    }
    let sample_len = slice.len().min(65536);
    let sample = &slice[..sample_len];
    let is_eof = slice.len() <= sample_len;
    if let Some(enc) = detect_bomless_utf16(sample) {
        return (enc, 0);
    }
    if is_valid_utf8_prefix(sample, is_eof) {
        return (Encoding::Utf8, 0);
    }
    if is_valid_gb18030_prefix(sample, is_eof) {
        return (Encoding::Gb18030, 0);
    }
    (Encoding::Utf8, 0)
}

fn is_valid_utf8_prefix(sample: &[u8], is_eof: bool) -> bool {
    match std::str::from_utf8(sample) {
        Ok(_) => true,
        Err(err) => !is_eof && err.error_len().is_none(),
    }
}

fn is_valid_gb18030_prefix(sample: &[u8], is_eof: bool) -> bool {
    let mut dec = GB18030.new_decoder_without_bom_handling();
    let mut dst = String::with_capacity(sample.len());
    let (_, _, had_errors) = dec.decode_to_string(sample, &mut dst, is_eof);
    !had_errors
}

fn find_next_newline(
    data: &[u8],
    from: usize,
    encoding: Encoding,
    bom_len: usize,
) -> Option<(usize, usize)> {
    if from >= data.len() {
        return None;
    }
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom | Encoding::Gb18030 => {
            memchr(b'\n', &data[from..]).map(|rel| (from + rel, from + rel + 1))
        }
        Encoding::Utf16Le => {
            let mut search = from;
            while let Some(rel) = memchr(0x0A, &data[search..]) {
                let idx = search + rel;
                if (idx - bom_len).is_multiple_of(2)
                    && idx + 1 < data.len()
                    && data[idx + 1] == 0x00
                {
                    return Some((idx, idx + 2));
                }
                search = idx + 1;
            }
            None
        }
        Encoding::Utf16Be => {
            let mut search = from;
            while let Some(rel) = memchr(0x0A, &data[search..]) {
                let idx = search + rel;
                if (idx - bom_len) % 2 == 1 && idx > bom_len && data[idx - 1] == 0x00 {
                    return Some((idx - 1, idx + 1));
                }
                search = idx + 1;
            }
            None
        }
    }
}

fn strip_trailing_cr(slice: &[u8], encoding: Encoding) -> &[u8] {
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom | Encoding::Gb18030 => {
            slice.strip_suffix(b"\r").unwrap_or(slice)
        }
        Encoding::Utf16Le => slice.strip_suffix(&[0x0D, 0x00]).unwrap_or(slice),
        Encoding::Utf16Be => slice.strip_suffix(&[0x00, 0x0D]).unwrap_or(slice),
    }
}

#[cfg(target_os = "windows")]
struct WindowsMmap {
    _file: File,
    mapping_handle: windows::Win32::Foundation::HANDLE,
    ptr: *const u8,
    len: usize,
}

#[cfg(target_os = "windows")]
unsafe impl Send for WindowsMmap {}
#[cfg(target_os = "windows")]
unsafe impl Sync for WindowsMmap {}

#[cfg(target_os = "windows")]
impl WindowsMmap {
    fn open(path: &Path) -> Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
        };

        // Keep standard Windows read+write+delete sharing so active log files remain viewable.
        const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x1 | 0x2 | 0x4;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ_WRITE_DELETE)
            .open(path)
            .with_context(|| format!("open {}", path.display()))?;
        let raw_len = file.metadata()?.len();
        let len = usize::try_from(raw_len).with_context(|| {
            format!(
                "file too large to map ({raw_len} bytes): {}",
                path.display()
            )
        })?;
        if len == 0 {
            return Ok(Self {
                _file: file,
                mapping_handle: HANDLE::default(),
                ptr: std::ptr::null(),
                len: 0,
            });
        }
        let handle = HANDLE(file.as_raw_handle());
        let mapping_handle = unsafe {
            CreateFileMappingW(handle, None, PAGE_READONLY, 0, 0, None)
                .with_context(|| format!("CreateFileMappingW failed for {}", path.display()))?
        };
        let view = unsafe { MapViewOfFile(mapping_handle, FILE_MAP_READ, 0, 0, 0) };
        if view.Value.is_null() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(mapping_handle);
            }
            anyhow::bail!("MapViewOfFile failed for {}", path.display());
        }
        Ok(Self {
            _file: file,
            mapping_handle,
            ptr: view.Value.cast::<u8>(),
            len,
        })
    }

    /// Returns the mapped view as a byte slice.
    ///
    /// # Safety / External Mutation Invariant
    /// Read-only viewing of active log files intentionally allows `FILE_SHARE_WRITE`.
    /// Callers rely on `LargeMmapFile` never mutating through this view and bounds-checking
    /// offsets against `self.len` (which is fixed at `open()` time via `usize::try_from`),
    /// assuming external writers do not truncate the file below `self.len` during viewing.
    fn as_bytes(&self) -> &[u8] {
        if self.len == 0 || self.ptr.is_null() {
            &[]
        } else {
            // SAFETY: `self.ptr` is a valid non-null read-only `MapViewOfFile` base
            // for `self.len` bytes, owned for the lifetime of `self`.
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for WindowsMmap {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile};
        if !self.ptr.is_null() {
            unsafe {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.ptr as *mut _,
                });
            }
        }
        if !self.mapping_handle.is_invalid() && !self.mapping_handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.mapping_handle);
            }
        }
    }
}

pub fn load_file(path: &Path) -> Result<LoadedFile> {
    let meta = fs::metadata(path).with_context(|| format!("stat {}", path.display()))?;
    let byte_len = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    if byte_len > LARGE_FILE_READ_ONLY_BYTES {
        return Ok(LoadedFile::LargeReadOnly(LargeMmapFile::open(path)?));
    }
    let raw = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let (decoded, encoding, lossy) = decode_bytes_checked(&raw);
    let line_ending = detect_line_ending(&decoded);
    let normalized = decoded.replace("\r\n", "\n");
    Ok(LoadedFile::Editable {
        text: normalized,
        encoding,
        line_ending,
        byte_len,
        lossy,
    })
}

pub fn decode_bytes(raw: &[u8]) -> (String, Encoding) {
    let (text, encoding, _) = decode_bytes_checked(raw);
    (text, encoding)
}

pub fn decode_bytes_checked(raw: &[u8]) -> (String, Encoding, bool) {
    if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return match std::str::from_utf8(rest) {
            Ok(utf8) => (utf8.to_owned(), Encoding::Utf8Bom, false),
            Err(_) => (
                String::from_utf8_lossy(rest).into_owned(),
                Encoding::Utf8Bom,
                true,
            ),
        };
    }
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        let (text, lossy) = decode_utf16_bytes(rest, false);
        return (text, Encoding::Utf16Le, lossy);
    }
    if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        let (text, lossy) = decode_utf16_bytes(rest, true);
        return (text, Encoding::Utf16Be, lossy);
    }
    if let Some(enc) = detect_bomless_utf16(raw) {
        let be = matches!(enc, Encoding::Utf16Be);
        let (text, lossy) = decode_utf16_bytes(raw, be);
        return (text, enc, lossy);
    }
    if let Ok(utf8) = std::str::from_utf8(raw) {
        return (utf8.to_owned(), Encoding::Utf8, false);
    }
    let (cow, had_errors) = GB18030.decode_without_bom_handling(raw);
    if !had_errors {
        return (cow.into_owned(), Encoding::Gb18030, false);
    }
    (
        String::from_utf8_lossy(raw).into_owned(),
        Encoding::Utf8,
        true,
    )
}

fn decode_utf16_bytes(bytes: &[u8], big_endian: bool) -> (String, bool) {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    let mut out = String::with_capacity(chunks.len());
    let mut lossy = !remainder.is_empty();
    let units = chunks.iter().map(|&c| {
        if big_endian {
            u16::from_be_bytes(c)
        } else {
            u16::from_le_bytes(c)
        }
    });
    for decoded in std::char::decode_utf16(units) {
        match decoded {
            Ok(ch) => out.push(ch),
            Err(_) => {
                out.push('\u{FFFD}');
                lossy = true;
            }
        }
    }
    if !remainder.is_empty() {
        out.push('\u{FFFD}');
    }
    (out, lossy)
}

fn detect_bomless_utf16(sample: &[u8]) -> Option<Encoding> {
    if sample.len() < 2 || !sample.contains(&0) {
        return None;
    }
    let check_len = sample.len().min(65536);
    let (chunks, _) = sample[..check_len].as_chunks::<2>();
    if chunks.is_empty() {
        return None;
    }
    let mut even_nul = 0usize;
    let mut odd_nul = 0usize;
    for &[b0, b1] in chunks {
        if b0 == 0 {
            even_nul += 1;
        }
        if b1 == 0 {
            odd_nul += 1;
        }
    }
    let pairs = chunks.len();
    if pairs == 1 {
        let [b0, b1] = chunks[0];
        if b1 == 0 && b0 != 0 && (b0.is_ascii_graphic() || b0.is_ascii_whitespace()) {
            return Some(Encoding::Utf16Le);
        }
        if b0 == 0 && b1 != 0 && (b1.is_ascii_graphic() || b1.is_ascii_whitespace()) {
            return Some(Encoding::Utf16Be);
        }
        return None;
    }
    let is_le = odd_nul >= 2
        && odd_nul > even_nul.saturating_mul(4)
        && (odd_nul.saturating_mul(2) >= pairs
            || std::str::from_utf8(&sample[..check_len]).is_err());
    if is_le {
        return Some(Encoding::Utf16Le);
    }
    let is_be = even_nul >= 2
        && even_nul > odd_nul.saturating_mul(4)
        && (even_nul.saturating_mul(2) >= pairs
            || std::str::from_utf8(&sample[..check_len]).is_err());
    if is_be {
        return Some(Encoding::Utf16Be);
    }
    None
}

pub fn encode_bytes(text: &str, encoding: Encoding, line_ending: LineEnding) -> Vec<u8> {
    let with_eol = match line_ending {
        LineEnding::Lf => text.replace("\r\n", "\n"),
        LineEnding::CrLf => text.replace("\r\n", "\n").replace('\n', "\r\n"),
    };
    match encoding {
        Encoding::Utf8 => with_eol.into_bytes(),
        Encoding::Utf8Bom => {
            let mut out = Vec::with_capacity(with_eol.len() + 3);
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(with_eol.as_bytes());
            out
        }
        Encoding::Utf16Le => {
            let mut out = vec![0xFF, 0xFE];
            for unit in with_eol.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            out
        }
        Encoding::Utf16Be => {
            let mut out = vec![0xFE, 0xFF];
            for unit in with_eol.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            out
        }
        Encoding::Gb18030 => {
            let (cow, _, _) = GB18030.encode(&with_eol);
            cow.into_owned()
        }
    }
}

pub fn save_file_atomic(
    path: &Path,
    text: &str,
    encoding: Encoding,
    line_ending: LineEnding,
) -> Result<()> {
    let bytes = encode_bytes(text, encoding, line_ending);
    write_bytes_atomic(path, &bytes, "nib-tmp")
}

pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8], tag: &str) -> Result<()> {
    let target = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(path)
            .with_context(|| format!("resolve symlink target {}", path.display()))?,
        Ok(_) => path.to_path_buf(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
        Err(err) => return Err(err).with_context(|| format!("stat {}", path.display())),
    };

    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let base_name = target.file_name().and_then(|n| n.to_str()).unwrap_or("nib");
    let pid = std::process::id();

    let mut tmp_path = None;
    let mut tmp_file = None;
    for _ in 0..64 {
        let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!("{base_name}.{tag}.{pid}.{seq}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(f) => {
                tmp_path = Some(candidate);
                tmp_file = Some(f);
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(err).with_context(|| format!("create temp {}", candidate.display()));
            }
        }
    }

    let tmp = tmp_path.context("exhausted unique temporary filenames")?;
    let mut file = tmp_file.context("missing temporary file handle")?;

    let write_res = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &target)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

fn detect_line_ending(text: &str) -> LineEnding {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count();
    if crlf > 0 && crlf * 2 >= lf {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    }
}

pub fn is_markdown_path(path: Option<&Path>) -> bool {
    let Some(path) = path else {
        return true;
    };
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("md" | "markdown" | "mdown" | "mkd" | "mdx")
    )
}

pub fn detect_language(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("md" | "markdown" | "mdown" | "mkd" | "mdx") => "markdown",
        Some("rs") => "rust",
        Some("js" | "mjs" | "cjs") => "javascript",
        Some("ts" | "mts" | "cts") => "typescript",
        Some("tsx" | "jsx") => "tsx",
        Some("py") => "python",
        Some("json" | "jsonc") => "json",
        Some("toml") => "toml",
        Some("yaml" | "yml") => "yaml",
        Some("c" | "h") => "c",
        Some("cpp" | "cc" | "cxx" | "hpp" | "hxx") => "cpp",
        Some("sh" | "bash" | "zsh") => "bash",
        Some("html" | "htm") => "html",
        Some("css" | "scss") => "css",
        Some("sql") => "sql",
        Some("go") => "go",
        Some("diff" | "patch") => "diff",
        _ => "plain",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom};
    use std::sync::atomic::AtomicUsize;

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("nib_app_core_{prefix}_{}_{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn roundtrips_gb18030_and_utf8_bom() {
        let src = "你好，Nib！\n第二行";
        let gb = encode_bytes(src, Encoding::Gb18030, LineEnding::CrLf);
        let (decoded, enc) = decode_bytes(&gb);
        assert_eq!(enc, Encoding::Gb18030);
        assert_eq!(decoded.replace("\r\n", "\n"), src);

        let bom = encode_bytes(src, Encoding::Utf8Bom, LineEnding::Lf);
        let (decoded2, enc2) = decode_bytes(&bom);
        assert_eq!(enc2, Encoding::Utf8Bom);
        assert_eq!(decoded2, src);
    }

    #[test]
    fn detects_markdown_and_code_languages() {
        assert!(is_markdown_path(None));
        assert!(is_markdown_path(Some(Path::new("notes/README.MD"))));
        assert!(!is_markdown_path(Some(Path::new("src/main.rs"))));
        assert_eq!(detect_language(Path::new("a.rs")), "rust");
        assert_eq!(detect_language(Path::new("a.md")), "markdown");
        assert_eq!(detect_language(Path::new("a.txt")), "plain");
    }

    #[test]
    fn decode_bytes_checked_handles_odd_utf16_bomless_and_lossy() {
        let (txt, enc, lossy) = decode_bytes_checked(&[0xFF, 0xFE, 0x61, 0x00, 0x62]);
        assert_eq!(enc, Encoding::Utf16Le);
        assert_eq!(txt, "a\u{FFFD}");
        assert!(lossy);

        let (txt_be, enc_be, lossy_be) = decode_bytes_checked(&[0xFE, 0xFF, 0x00, 0x61, 0x62]);
        assert_eq!(enc_be, Encoding::Utf16Be);
        assert_eq!(txt_be, "a\u{FFFD}");
        assert!(lossy_be);

        let (bomless_le, enc_ble, lossy_ble) = decode_bytes_checked(b"H\0i\0");
        assert_eq!(enc_ble, Encoding::Utf16Le);
        assert_eq!(bomless_le, "Hi");
        assert!(!lossy_ble);

        let (bomless_be, enc_bbe, lossy_bbe) = decode_bytes_checked(b"\0H\0i");
        assert_eq!(enc_bbe, Encoding::Utf16Be);
        assert_eq!(bomless_be, "Hi");
        assert!(!lossy_bbe);

        // Invalid UTF-8 & invalid GB18030 sequence
        let (bad, enc_bad, lossy_bad) = decode_bytes_checked(&[0x80, 0xFF, b'a']);
        assert_eq!(enc_bad, Encoding::Utf8);
        assert!(bad.contains('\u{FFFD}'));
        assert!(lossy_bad);

        let dir = TempDir::new("load_lossy");
        let file_path = dir.path().join("bad.bin");
        fs::write(&file_path, [0x80, 0xFF, b'x']).unwrap();
        match load_file(&file_path).unwrap() {
            LoadedFile::Editable { lossy, .. } => assert!(lossy),
            LoadedFile::LargeReadOnly(_) => panic!("expected editable"),
        }
    }

    #[test]
    fn save_file_atomic_concurrent_stress_and_self_named_tmp() {
        let dir = TempDir::new("atomic_stress");
        let p_md = dir.path().join("shared.md");
        let p_txt = dir.path().join("shared.txt");

        let handles: Vec<_> = (0..2)
            .map(|tid| {
                let path = if tid == 0 {
                    p_md.clone()
                } else {
                    p_txt.clone()
                };
                let expected = if tid == 0 {
                    "MD_CONTENT_12345"
                } else {
                    "TXT_CONTENT_67890"
                };
                std::thread::spawn(move || {
                    for _ in 0..30 {
                        save_file_atomic(&path, expected, Encoding::Utf8, LineEnding::Lf).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(fs::read_to_string(&p_md).unwrap(), "MD_CONTENT_12345");
        assert_eq!(fs::read_to_string(&p_txt).unwrap(), "TXT_CONTENT_67890");

        // Saving a file literally named `bar.nib-tmp` must not truncate itself,
        // and bystander `foo.nib-tmp` must remain untouched.
        let bar = dir.path().join("bar.nib-tmp");
        let bystander = dir.path().join("foo.nib-tmp");
        fs::write(&bystander, "BYSTANDER").unwrap();
        save_file_atomic(&bar, "KEEP_BAR", Encoding::Utf8, LineEnding::Lf).unwrap();
        assert_eq!(fs::read_to_string(&bar).unwrap(), "KEEP_BAR");
        assert_eq!(fs::read_to_string(&bystander).unwrap(), "BYSTANDER");

        // Read-only target must return Err without truncating original or leaving temp files.
        let ro = dir.path().join("readonly.txt");
        fs::write(&ro, "ORIGINAL").unwrap();
        let mut perms = fs::metadata(&ro).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro, perms).unwrap();
        let err = save_file_atomic(&ro, "OVERWRITE", Encoding::Utf8, LineEnding::Lf);
        assert!(err.is_err());
        assert_eq!(fs::read_to_string(&ro).unwrap(), "ORIGINAL");
        // Restore writable so TempDir::drop can delete it cleanly.
        let mut perms = fs::metadata(&ro).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&ro, perms).unwrap();
    }

    #[test]
    fn large_mmap_utf16_and_gb18030_and_8192_boundary() {
        let dir = TempDir::new("large_mmap");
        let pad_len = LARGE_FILE_READ_ONLY_BYTES + 1024;

        // >50 MB UTF-16 LE with '上' (U+4E0A -> 0x0A 0x4E) which must NOT split on 0x0A
        let utf16_le_path = dir.path().join("big_le.txt");
        {
            let mut f = File::create(&utf16_le_path).unwrap();
            let head = encode_bytes("上海\n第二行\n", Encoding::Utf16Le, LineEnding::CrLf);
            f.write_all(&head).unwrap();
            f.seek(SeekFrom::Start(pad_len as u64)).unwrap();
            f.write_all(&[0x41, 0x00]).unwrap();
        }
        let LoadedFile::LargeReadOnly(mmap_le) = load_file(&utf16_le_path).unwrap() else {
            panic!("expected LargeReadOnly");
        };
        assert_eq!(mmap_le.encoding(), Encoding::Utf16Le);
        assert_eq!(mmap_le.line_ending(), LineEnding::CrLf);
        assert_eq!(mmap_le.line_text(0), "上海");
        assert_eq!(mmap_le.line_text(1), "第二行");

        // >50 MB UTF-16 BE
        let utf16_be_path = dir.path().join("big_be.txt");
        {
            let mut f = File::create(&utf16_be_path).unwrap();
            let head = encode_bytes("上海\n第二行\n", Encoding::Utf16Be, LineEnding::Lf);
            f.write_all(&head).unwrap();
            f.seek(SeekFrom::Start(pad_len as u64)).unwrap();
            f.write_all(&[0x00, 0x41]).unwrap();
        }
        let mmap_be = LargeMmapFile::open(&utf16_be_path).unwrap();
        assert_eq!(mmap_be.encoding(), Encoding::Utf16Be);
        assert_eq!(mmap_be.line_ending(), LineEnding::Lf);
        assert_eq!(mmap_be.line_text(0), "上海");
        assert_eq!(mmap_be.line_text(1), "第二行");

        // >50 MB GB18030
        let gb_path = dir.path().join("big_gb.txt");
        {
            let mut f = File::create(&gb_path).unwrap();
            let head = encode_bytes(
                "中文日志第一行\n第二行\n",
                Encoding::Gb18030,
                LineEnding::Lf,
            );
            f.write_all(&head).unwrap();
            f.seek(SeekFrom::Start(pad_len as u64)).unwrap();
            f.write_all(b"end").unwrap();
        }
        let mmap_gb = LargeMmapFile::open(&gb_path).unwrap();
        assert_eq!(mmap_gb.encoding(), Encoding::Gb18030);
        assert_eq!(mmap_gb.line_text(0), "中文日志第一行");
        assert_eq!(mmap_gb.line_text(1), "第二行");

        // 8192-byte truncation with earlier invalid UTF-8 byte must NOT shrink past trailing ASCII
        let long_path = dir.path().join("long_8192.txt");
        {
            let mut f = File::create(&long_path).unwrap();
            let mut line = Vec::with_capacity(8200);
            line.push(0xFF); // invalid UTF-8 at start
            line.resize(8193, b'x');
            f.write_all(&line).unwrap();
            f.seek(SeekFrom::Start(pad_len as u64)).unwrap();
            f.write_all(b"\n").unwrap();
        }
        let mmap_long = LargeMmapFile::open(&long_path).unwrap();
        let text = mmap_long.line_text(0);
        assert!(text.ends_with(" ..."));
        // Leading 0xFF becomes U+FFFD (3 UTF-8 bytes), followed by 8191 'x', plus " ..."
        assert_eq!(text.chars().count(), 1 + 8191 + 4);
        assert!(mmap_long.max_line_bytes() >= 8193);
    }
}
