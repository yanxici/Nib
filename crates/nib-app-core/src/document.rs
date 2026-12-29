use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use encoding_rs::GB18030;
use memchr::memchr;

/// Files above 50 MB automatically open in zero-copy mmap read-only mode.
pub const LARGE_FILE_READ_ONLY_BYTES: usize = 50 * 1024 * 1024;
const SPARSE_STRIDE: usize = 64;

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

        let encoding = if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
            Encoding::Utf8Bom
        } else {
            Encoding::Utf8
        };

        let mut sparse_offsets = vec![0usize];
        let mut line_idx = 0usize;
        let mut pos = 0usize;
        while let Some(rel) = memchr(b'\n', &slice[pos..]) {
            pos += rel + 1;
            line_idx += 1;
            if line_idx.is_multiple_of(SPARSE_STRIDE) {
                sparse_offsets.push(pos);
            }
        }
        let total_lines = line_idx + 1;

        Ok(Self {
            #[cfg(target_os = "windows")]
            mapping,
            #[cfg(not(target_os = "windows"))]
            bytes,
            sparse_offsets,
            total_lines,
            encoding,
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

    pub fn line_text(&self, line: usize) -> String {
        if line >= self.total_lines {
            return String::new();
        }
        let data = self.as_bytes();
        let bucket = line / SPARSE_STRIDE;
        let mut cur_line = bucket * SPARSE_STRIDE;
        let mut pos = self.sparse_offsets.get(bucket).copied().unwrap_or(0);
        while cur_line < line {
            let Some(rel) = memchr(b'\n', &data[pos..]) else {
                return String::new();
            };
            pos += rel + 1;
            cur_line += 1;
        }
        let end = match memchr(b'\n', &data[pos..]) {
            Some(rel) => pos + rel,
            None => data.len(),
        };
        let mut slice = &data[pos..end];
        if line == 0 && slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
            slice = &slice[3..];
        }
        if slice.ends_with(b"\r") {
            slice = &slice[..slice.len() - 1];
        }
        // Cap single pathological minified lines so UI layout never stalls.
        const MAX_LINE_BYTES: usize = 8192;
        if slice.len() > MAX_LINE_BYTES {
            let mut cut = MAX_LINE_BYTES;
            while cut > 0 && !slice[..cut].is_ascii() && std::str::from_utf8(&slice[..cut]).is_err()
            {
                cut -= 1;
                if MAX_LINE_BYTES - cut > 4 {
                    break;
                }
            }
            let mut out = String::from_utf8_lossy(&slice[..cut]).into_owned();
            out.push_str(" ...");
            return out;
        }
        String::from_utf8_lossy(slice).into_owned()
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
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
        };

        let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let len = file.metadata()?.len() as usize;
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

    fn as_bytes(&self) -> &[u8] {
        if self.len == 0 || self.ptr.is_null() {
            &[]
        } else {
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
    let byte_len = meta.len() as usize;
    if byte_len > LARGE_FILE_READ_ONLY_BYTES {
        return Ok(LoadedFile::LargeReadOnly(LargeMmapFile::open(path)?));
    }
    let raw = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let (decoded, encoding) = decode_bytes(&raw);
    let line_ending = detect_line_ending(&decoded);
    let normalized = decoded.replace("\r\n", "\n");
    Ok(LoadedFile::Editable {
        text: normalized,
        encoding,
        line_ending,
        byte_len,
    })
}

pub fn decode_bytes(raw: &[u8]) -> (String, Encoding) {
    if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (String::from_utf8_lossy(rest).into_owned(), Encoding::Utf8Bom);
    }
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return (String::from_utf16_lossy(&u16s), Encoding::Utf16Le);
    }
    if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        let u16s: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return (String::from_utf16_lossy(&u16s), Encoding::Utf16Be);
    }
    if let Ok(utf8) = std::str::from_utf8(raw) {
        return (utf8.to_owned(), Encoding::Utf8);
    }
    let (cow, _, had_errors) = GB18030.decode(raw);
    if !had_errors {
        return (cow.into_owned(), Encoding::Gb18030);
    }
    (String::from_utf8_lossy(raw).into_owned(), Encoding::Utf8)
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
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = encode_bytes(text, encoding, line_ending);
    let tmp = path.with_extension("nib-tmp");
    {
        let mut f = File::create(&tmp)?;
        f.write_all(&bytes)?;
        let _ = f.sync_all();
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        fs::write(path, &bytes)?;
    }
    Ok(())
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
}
