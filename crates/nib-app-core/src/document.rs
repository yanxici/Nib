use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use anyhow::{Context, Result};
use encoding_rs::GB18030;
use memchr::memchr;

use crate::format::{
    ContainerHint, SNIFF_BYTES_LEN, UnsupportedFileInfo, UnsupportedKind, format_header_hex,
};
use crate::office_text::{ExtractedDocument, is_extractable_document_kind};

/// Files above 512 KB load asynchronously / stream on a background thread with a progress indicator.
pub const ASYNC_LOAD_THRESHOLD_BYTES: usize = 512 * 1024;
/// Chunk size emitted by the Portix-style streaming text loader so the first screen paints in <5 ms.
pub const STREAM_CHUNK_BYTES: usize = 256 * 1024;
/// Markdown files above 512 KB default to Source view to keep opening instantaneous.
pub const LARGE_MARKDOWN_SOURCE_BYTES: usize = 512 * 1024;
/// Editable files above 2 MB disable Tree-sitter syntax parsing for fast editor opening.
pub const DISABLE_SYNTAX_HIGHLIGHT_BYTES: usize = 2 * 1024 * 1024;
/// Text files above 256 MiB open in the read-only mmap viewer.
pub const LARGE_FILE_READ_ONLY_BYTES: usize = 256 * 1024 * 1024;
// Read ahead by at most 2 MiB of input while the UI appends a batch of chunks.
const STREAM_QUEUE_DEPTH: usize = 8;
const SPARSE_STRIDE: usize = 64;
static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LoadPhase {
    Inspecting = 0,
    Reading = 1,
    Decoding = 2,
    Indexing = 3,
    Done = 4,
}

impl LoadPhase {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Inspecting,
            1 => Self::Reading,
            2 => Self::Decoding,
            3 => Self::Indexing,
            _ => Self::Done,
        }
    }
}

/// Thread-safe progress & cancellation handle shared between background file loading and UI.
pub struct LoadProgress {
    total_bytes: AtomicU64,
    processed_bytes: AtomicU64,
    phase: AtomicU8,
    cancelled: AtomicBool,
}

impl LoadProgress {
    pub fn new(total_bytes: u64) -> Arc<Self> {
        Arc::new(Self {
            total_bytes: AtomicU64::new(total_bytes),
            processed_bytes: AtomicU64::new(0),
            phase: AtomicU8::new(LoadPhase::Inspecting as u8),
            cancelled: AtomicBool::new(false),
        })
    }

    pub fn total(&self) -> u64 {
        self.total_bytes.load(Ordering::Relaxed)
    }

    pub fn set_total(&self, total: u64) {
        self.total_bytes.store(total, Ordering::Relaxed);
    }

    pub fn processed(&self) -> u64 {
        self.processed_bytes.load(Ordering::Relaxed)
    }

    pub fn set_processed(&self, bytes: u64) {
        self.processed_bytes.store(bytes, Ordering::Relaxed);
        #[cfg(test)]
        tests::observe_progress(self);
    }

    pub fn fraction(&self) -> f32 {
        let total = self.total();
        if total == 0 {
            return if self.phase() == LoadPhase::Done {
                1.0
            } else {
                0.0
            };
        }
        (self.processed() as f64 / total as f64).clamp(0.0, 1.0) as f32
    }

    pub fn phase(&self) -> LoadPhase {
        LoadPhase::from_u8(self.phase.load(Ordering::Relaxed))
    }

    pub fn set_phase(&self, phase: LoadPhase) {
        self.phase.store(phase as u8, Ordering::Relaxed);
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gb18030,
    Gbk,
}

impl Encoding {
    pub const ALL: [Self; 5] = [
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Gb18030,
    ];

    /// Choices offered in the status bar encoding menu, ordered by everyday usage.
    pub const PICKER_ALL: [Self; 5] = [
        Self::Utf8,
        Self::Utf8Bom,
        Self::Gbk,
        Self::Gb18030,
        Self::Utf16Le,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Gb18030 => "GB18030",
            Self::Gbk => "GBK (ANSI)",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    #[default]
    CrLf,
}

impl std::fmt::Display for Encoding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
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
    ExtractedText(ExtractedDocument),
    LargeReadOnly(LargeMmapFile),
    Unsupported(UnsupportedFileInfo),
    Cancelled,
}

/// Portix-style streaming load events: the UI receives `Start` with the first 256 KB chunk
/// immediately so the user can view/scroll/edit while subsequent `Chunk`s arrive.
pub enum StreamEvent {
    Start {
        total_bytes: u64,
        encoding: Encoding,
        line_ending: LineEnding,
        lossy: bool,
        text: String,
        received_bytes: u64,
        done: bool,
    },
    Chunk {
        text: String,
        /// May change from UTF-8 to GB18030 after an all-ASCII prefix.
        encoding: Encoding,
        received_bytes: u64,
        lossy: bool,
        done: bool,
    },
    ExtractedText(ExtractedDocument),
    LargeReadOnly(LargeMmapFile),
    Unsupported(UnsupportedFileInfo),
    Cancelled,
    Error(String),
}

/// Normalizes line breaks (`\r\n` and lone `\r` -> `\n`) across streaming chunk boundaries.
/// Ported directly from Portix `stream.rs`: zero-copy (`Cow::Borrowed`) when no `\r` is present
/// and no trailing `\r` carry is pending; prevents DirectWrite lone-`\r` overpaint artifacts.
pub fn normalize_stream_chunk<'a>(
    text: &'a str,
    carry: &mut bool,
    last: bool,
) -> (Cow<'a, str>, bool) {
    let bytes = text.as_bytes();
    if !*carry && memchr(b'\r', bytes).is_none() {
        return (Cow::Borrowed(text), false);
    }
    if bytes.is_empty() {
        if last {
            *carry = false;
            return (Cow::Owned("\n".to_owned()), false);
        }
        return (Cow::Borrowed(text), false);
    }
    let prev_carry = std::mem::take(carry);
    let mut out = String::with_capacity(text.len() + usize::from(prev_carry));
    let mut saw_crlf = false;
    let mut start = 0usize;
    if prev_carry {
        out.push('\n');
        if bytes[0] == b'\n' {
            saw_crlf = true;
            start = 1;
        }
    }
    while let Some(rel) = memchr(b'\r', &bytes[start..]) {
        let cr = start + rel;
        out.push_str(&text[start..cr]);
        if cr + 1 < bytes.len() {
            out.push('\n');
            if bytes[cr + 1] == b'\n' {
                saw_crlf = true;
                start = cr + 2;
            } else {
                start = cr + 1;
            }
        } else {
            if last {
                out.push('\n');
            } else {
                *carry = true;
            }
            return (Cow::Owned(out), saw_crlf);
        }
    }
    out.push_str(&text[start..]);
    (Cow::Owned(out), saw_crlf)
}

/// Normalizes line breaks (`\r\n` and lone `\r` -> `\n`) in place across streaming chunks,
/// avoiding a second `String` allocation on Windows CRLF files.
/// Returns `true` if any `\r\n` pair was observed in this chunk (including across `carry`).
pub fn normalize_crlf_in_place(text: &mut String, carry: &mut bool, last: bool) -> bool {
    let bytes = text.as_bytes();
    let first_cr = memchr(b'\r', bytes);
    if !*carry && first_cr.is_none() {
        return false;
    }
    if bytes.is_empty() {
        if last {
            *carry = false;
            text.push('\n');
        }
        return false;
    }
    let prev_carry = std::mem::take(carry);
    let mut saw_crlf = false;
    let start_scan = if prev_carry {
        if bytes[0] == b'\n' {
            saw_crlf = true;
            1
        } else {
            let mut out = String::with_capacity(text.len() + 1);
            out.push('\n');
            let mut start = 0usize;
            while let Some(rel) = memchr(b'\r', &bytes[start..]) {
                let cr = start + rel;
                out.push_str(&text[start..cr]);
                if cr + 1 < bytes.len() {
                    out.push('\n');
                    if bytes[cr + 1] == b'\n' {
                        saw_crlf = true;
                        start = cr + 2;
                    } else {
                        start = cr + 1;
                    }
                } else {
                    if last {
                        out.push('\n');
                    } else {
                        *carry = true;
                    }
                    *text = out;
                    return saw_crlf;
                }
            }
            out.push_str(&text[start..]);
            *text = out;
            return saw_crlf;
        }
    } else {
        0
    };
    let Some(first_cr) = (if start_scan == 0 {
        first_cr
    } else {
        memchr(b'\r', &bytes[start_scan..]).map(|rel| start_scan + rel)
    }) else {
        return saw_crlf;
    };
    // SAFETY: Only ASCII `\r` (0x0D) and `\r\n` (0x0D 0x0A) are rewritten to
    // ASCII `\n` (0x0A) or dropped at chunk end when carrying `\r`. Neither byte
    // can appear inside a multi-byte UTF-8 sequence, so UTF-8 validity is preserved.
    let vec = unsafe { text.as_mut_vec() };
    let len = vec.len();
    let mut dst = first_cr;
    let mut src = first_cr;
    while src < len {
        let next_cr = memchr(b'\r', &vec[src..]).map(|rel| src + rel);
        let copy_end = next_cr.unwrap_or(len);
        if dst != src && copy_end > src {
            vec.copy_within(src..copy_end, dst);
        }
        dst += copy_end - src;
        let Some(cr) = next_cr else {
            break;
        };
        if cr + 1 < len {
            vec[dst] = b'\n';
            dst += 1;
            if vec[cr + 1] == b'\n' {
                saw_crlf = true;
                src = cr + 2;
            } else {
                src = cr + 1;
            }
        } else {
            if last {
                vec[dst] = b'\n';
                dst += 1;
            } else {
                *carry = true;
            }
            break;
        }
    }
    vec.truncate(dst);
    saw_crlf
}

/// Sends the first decoded block as soon as it is available.
pub fn spawn_file_stream(
    path: PathBuf,
    progress: Arc<LoadProgress>,
) -> mpsc::Receiver<StreamEvent> {
    spawn_file_stream_with_limit(path, progress, LARGE_FILE_READ_ONLY_BYTES)
}

/// Further cap the editable text size for this open. Zero forces read-only mmap,
/// even for empty text files. Container inspection and extraction take precedence.
pub fn spawn_file_stream_with_limit(
    path: PathBuf,
    progress: Arc<LoadProgress>,
    editable_limit: usize,
) -> mpsc::Receiver<StreamEvent> {
    let (tx, rx) = mpsc::sync_channel(STREAM_QUEUE_DEPTH);
    std::thread::spawn(move || {
        let result = stream_file(&path, &progress, &tx, editable_limit);
        let event = match result {
            _ if progress.is_cancelled() => StreamEvent::Cancelled,
            Ok(None) => return,
            Ok(Some(event)) => event,
            Err(err) => StreamEvent::Error(err.to_string()),
        };
        let _ = tx.send(event);
    });
    rx
}

fn stream_file(
    path: &Path,
    progress: &LoadProgress,
    tx: &mpsc::SyncSender<StreamEvent>,
    editable_limit: usize,
) -> Result<Option<StreamEvent>> {
    let (mut file, size, prefix) = match prepare_file_inner(path, Some(progress), editable_limit)? {
        Prepared::Text {
            file,
            byte_len,
            prefix,
        } => (file, byte_len, prefix),
        Prepared::Extracted(doc) => return Ok(Some(StreamEvent::ExtractedText(doc))),
        Prepared::Unsupported(info) => return Ok(Some(StreamEvent::Unsupported(info))),
        Prepared::Large(file) => return Ok(Some(StreamEvent::LargeReadOnly(file))),
        Prepared::Cancelled => return Ok(Some(StreamEvent::Cancelled)),
    };
    let first_len = size.min(STREAM_CHUNK_BYTES);
    let mut block = vec![0; first_len];
    let pre_len = prefix.len().min(first_len);
    block[..pre_len].copy_from_slice(&prefix[..pre_len]);
    if first_len > pre_len {
        file.read_exact(&mut block[pre_len..])?;
    }
    let (mut encoding, skip) = detect_encoding(&block, size == block.len());
    let header = block[..block.len().min(16)].to_vec();
    // encoding_rs keeps odd UTF-16 bytes and pending high surrogates across calls.
    let mut decoder = stream_decoder(encoding);
    let mut undecided = encoding == Encoding::Utf8;
    let mut pending = Vec::new();
    let mut received = block.len();
    let mut first = true;
    let mut carry = false;
    let mut lossy = false;
    loop {
        if report_cancelled(Some(progress), received) {
            return Ok(Some(StreamEvent::Cancelled));
        }
        let done = received == size;
        let unchecked = if first {
            &block[block.len().min(SNIFF_BYTES_LEN)..]
        } else {
            &block[..]
        };
        if contains_binary_data(unchecked, encoding) {
            progress.set_phase(LoadPhase::Done);
            return Ok(Some(StreamEvent::Unsupported(UnsupportedFileInfo {
                kind: UnsupportedKind::Binary,
                container: ContainerHint::BinaryBytes,
                extension: path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                byte_len: size as u64,
                header_hex: format_header_hex(&header),
            })));
        }
        let bytes = if first { &block[skip..] } else { &block[..] };
        // ASCII is identical in both encodings. Keep only an incomplete first
        // character until the next block can distinguish UTF-8 from GB18030.
        let joined;
        let bytes = if pending.is_empty() {
            bytes
        } else {
            pending.extend_from_slice(bytes);
            joined = std::mem::take(&mut pending);
            &joined
        };
        let mut input = bytes;
        if undecided {
            if let Some(split) = ascii_prefix(bytes, done) {
                pending.extend_from_slice(&bytes[split..]);
                input = &bytes[..split];
            } else {
                undecided = false;
                if !first {
                    encoding = detect_narrow(bytes, done);
                    decoder = stream_decoder(encoding);
                }
            }
        }
        let (mut decoded, errors) = decode_block(&mut decoder, input, done);
        lossy |= errors;
        let ending = first.then(|| detect_line_ending(&decoded));
        normalize_crlf_in_place(&mut decoded, &mut carry, done);
        let text = decoded;
        if progress.is_cancelled() {
            return Ok(Some(StreamEvent::Cancelled));
        }
        let received_bytes = received as u64;
        let event = if let Some(line_ending) = ending {
            StreamEvent::Start {
                total_bytes: size as u64,
                encoding,
                line_ending,
                lossy,
                text,
                received_bytes,
                done,
            }
        } else {
            StreamEvent::Chunk {
                text,
                encoding,
                received_bytes,
                lossy,
                done,
            }
        };
        if tx.send(event).is_err() {
            return Ok(None);
        }
        if done {
            progress.set_phase(LoadPhase::Done);
            return Ok(None);
        }
        if progress.is_cancelled() {
            return Ok(Some(StreamEvent::Cancelled));
        }
        first = false;
        block.truncate(size - received);
        file.read_exact(&mut block)?;
        received += block.len();
    }
}

// The header has already passed inspect_file. Look for dense runs of non-text
// bytes anywhere in the block, not signatures that only make sense at offset 0.
// NUL alone is common in preallocated files, and UTF-16 code units can contain
// arbitrary control bytes even in ordinary text.
fn contains_binary_data(bytes: &[u8], encoding: Encoding) -> bool {
    if matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be) {
        return false;
    }
    bytes.chunks(1024).any(|sample| {
        let mut suspicious = 0usize;
        let mut has_nul = false;
        let threshold = sample.len() * 8;
        for &b in sample {
            if b == 0 {
                has_nul = true;
                if suspicious >= 2 {
                    return true;
                }
            } else if matches!(b, 1..=8 | 14..=31 | 127 | 0xff) {
                // 0xff is invalid in both UTF-8 and GB18030.
                suspicious += 1;
                if (suspicious >= 2 && has_nul) || (suspicious >= 4 && suspicious * 100 > threshold)
                {
                    return true;
                }
            }
        }
        false
    })
}

fn stream_decoder(encoding: Encoding) -> encoding_rs::Decoder {
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => encoding_rs::UTF_8,
        Encoding::Gb18030 => GB18030,
        Encoding::Gbk => encoding_rs::GBK,
        Encoding::Utf16Le => encoding_rs::UTF_16LE,
        Encoding::Utf16Be => encoding_rs::UTF_16BE,
    }
    .new_decoder_without_bom_handling()
}

fn decode_block(decoder: &mut encoding_rs::Decoder, bytes: &[u8], done: bool) -> (String, bool) {
    let mut decoded = String::with_capacity(decoder.max_utf8_buffer_length(bytes.len()).unwrap());
    let (_, consumed, errors) = decoder.decode_to_string(bytes, &mut decoded, done);
    debug_assert_eq!(consumed, bytes.len());
    (decoded, errors)
}

/// Memory-mapped read-only viewer for text/log files with sparse line indexing.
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
    last_cursor: Mutex<Option<(usize, usize)>>,
}

impl LargeMmapFile {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_progress(path, None)?
            .ok_or_else(|| anyhow::anyhow!("cancelled opening {}", path.display()))
    }

    pub fn open_with_progress(
        path: &Path,
        progress: Option<&LoadProgress>,
    ) -> Result<Option<Self>> {
        if let Some(p) = progress {
            if p.is_cancelled() {
                return Ok(None);
            }
            p.set_phase(LoadPhase::Indexing);
        }
        let file = open_shared_read(path)?;
        let raw_len = file.metadata()?.len();
        Self::open_from_file(file, raw_len, path, progress)
    }

    fn open_from_file(
        file: File,
        raw_len: u64,
        path: &Path,
        progress: Option<&LoadProgress>,
    ) -> Result<Option<Self>> {
        if let Some(p) = progress {
            if p.is_cancelled() {
                return Ok(None);
            }
            p.set_phase(LoadPhase::Indexing);
        }
        #[cfg(target_os = "windows")]
        let mapping = WindowsMmap::from_file(file, raw_len, path)?;
        #[cfg(not(target_os = "windows"))]
        let bytes = {
            use std::io::Seek;
            let _ = raw_len;
            let mut file = file;
            file.seek(io::SeekFrom::Start(0))?;
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)
                .with_context(|| format!("read {}", path.display()))?;
            buf
        };

        #[cfg(target_os = "windows")]
        let slice = mapping.as_bytes();
        #[cfg(not(target_os = "windows"))]
        let slice = bytes.as_slice();

        if let Some(p) = progress {
            p.set_total(slice.len() as u64);
        }

        let (mut encoding, bom_len) = detect_large_encoding(slice);
        let mut undecided = (encoding == Encoding::Utf8).then_some(0);

        let mut pos = bom_len.min(slice.len());
        let mut sparse_offsets = Vec::with_capacity((slice.len() / 4096).clamp(1, 1_048_576));
        sparse_offsets.push(pos);
        let mut line_idx = 0usize;
        let mut lf_count = 0usize;
        let mut crlf_count = 0usize;
        let mut max_line_bytes = 0usize;

        // Bound cancellation latency even for a single line spanning the entire file.
        const BLOCK: usize = 1024 * 1024;
        for (index, block) in slice[bom_len..].chunks(BLOCK).enumerate() {
            let base = bom_len + index * BLOCK;
            // UTF-8 and GB18030 share ASCII line breaks. Refine the encoding
            // during indexing, retaining a split first character by offset only.
            if let Some(start) = undecided {
                let end = base + block.len();
                let sample = &slice[start..end];
                let done = end == slice.len();
                undecided = ascii_prefix(sample, done).map(|len| start + len);
                if undecided.is_none() {
                    encoding = detect_narrow(sample, done);
                }
            }
            let mut record = |start: usize, next: usize| {
                let line = strip_trailing_cr(&slice[pos..start], encoding);
                if line.len() < start - pos {
                    crlf_count += 1;
                } else {
                    lf_count += 1;
                }
                max_line_bytes = max_line_bytes.max(line.len());
                pos = next;
                line_idx += 1;
                if line_idx.is_multiple_of(SPARSE_STRIDE) {
                    sparse_offsets.push(next);
                }
                line_idx.is_multiple_of(4096) && report_cancelled(progress, next)
            };
            match encoding {
                Encoding::Utf8 | Encoding::Utf8Bom | Encoding::Gb18030 | Encoding::Gbk => {
                    for offset in memchr::memchr_iter(b'\n', block) {
                        if record(base + offset, base + offset + 1) {
                            return Ok(None);
                        }
                    }
                }
                Encoding::Utf16Le | Encoding::Utf16Be => {
                    // BLOCK is even and the first block starts immediately after the BOM.
                    let mut from = 0;
                    while let Some((start, next)) = find_next_newline(block, from, encoding, 0) {
                        if record(base + start, base + next) {
                            return Ok(None);
                        }
                        from = next;
                    }
                }
            }
            if report_cancelled(progress, base + block.len()) {
                return Ok(None);
            }
        }
        let tail_slice = strip_trailing_cr(&slice[pos..], encoding);
        max_line_bytes = max_line_bytes.max(tail_slice.len());
        if let Some(p) = progress {
            if p.is_cancelled() {
                return Ok(None);
            }
            p.set_processed(slice.len() as u64);
            p.set_phase(LoadPhase::Done);
        }

        let total_lines = line_idx + 1;
        let line_ending = if crlf_count > 0 && crlf_count * 2 >= (crlf_count + lf_count) {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        };

        Ok(Some(Self {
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
            last_cursor: Mutex::new(None),
        }))
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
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
        if let Ok(guard) = self.last_cursor.lock()
            && let Some((cached_line, cached_pos)) = *guard
            && cached_line >= cur_line
            && cached_line <= line
            && cached_pos <= data.len()
        {
            cur_line = cached_line;
            pos = cached_pos;
        }
        while cur_line < line {
            let Some((_, next_pos)) = find_next_newline(data, pos, self.encoding, self.bom_len)
            else {
                return String::new();
            };
            pos = next_pos;
            cur_line += 1;
        }
        let next_nl = find_next_newline(data, pos, self.encoding, self.bom_len);
        let end = next_nl.map_or(data.len(), |(nl, _)| nl);
        if let Ok(mut guard) = self.last_cursor.lock() {
            *guard = Some(match next_nl {
                Some((_, next_pos)) => (line + 1, next_pos),
                None => (line, pos),
            });
        }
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
                    trim_dangling_joiner(&mut out);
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
                    trim_dangling_joiner(&mut out);
                    out.push_str(" ...");
                    return out;
                }
                decode_utf16_bytes(slice, be).0
            }
            Encoding::Gb18030 | Encoding::Gbk => {
                let enc = if self.encoding == Encoding::Gbk {
                    encoding_rs::GBK
                } else {
                    GB18030
                };
                if slice.len() > MAX_LINE_BYTES {
                    let mut dec = enc.new_decoder_without_bom_handling();
                    let cap = dec
                        .max_utf8_buffer_length(MAX_LINE_BYTES)
                        .unwrap_or(MAX_LINE_BYTES * 3);
                    let mut out = String::with_capacity(cap.saturating_add(4));
                    let mut offset = 0usize;
                    while offset < MAX_LINE_BYTES {
                        let (res, read, _) =
                            dec.decode_to_string(&slice[offset..MAX_LINE_BYTES], &mut out, false);
                        offset += read;
                        match res {
                            encoding_rs::CoderResult::InputEmpty => break,
                            encoding_rs::CoderResult::OutputFull => {
                                if read == 0 && out.capacity() - out.len() >= 16 {
                                    break;
                                }
                                out.reserve(1024);
                            }
                        }
                    }
                    trim_dangling_joiner(&mut out);
                    out.push_str(" ...");
                    return out;
                }
                enc.decode_without_bom_handling(slice).0.into_owned()
            }
        }
    }
}

/// Never leave a dangling zero-width joiner right before the truncation ellipsis.
fn trim_dangling_joiner(text: &mut String) {
    while text.ends_with('\u{200d}') {
        text.pop();
    }
}

fn report_cancelled(progress: Option<&LoadProgress>, bytes: usize) -> bool {
    progress.is_some_and(|p| {
        p.set_processed(bytes as u64);
        p.is_cancelled()
    })
}

fn detect_large_encoding(slice: &[u8]) -> (Encoding, usize) {
    let size = slice.len().min(65536);
    detect_encoding(&slice[..size], size == slice.len())
}

fn detect_encoding(slice: &[u8], is_eof: bool) -> (Encoding, usize) {
    if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (Encoding::Utf8Bom, 3);
    }
    if slice.starts_with(&[0xFF, 0xFE]) {
        return (Encoding::Utf16Le, 2);
    }
    if slice.starts_with(&[0xFE, 0xFF]) {
        return (Encoding::Utf16Be, 2);
    }
    let sample = slice;
    if let Some(enc) = detect_bomless_utf16(sample, !is_eof) {
        return (enc, 0);
    }
    (detect_narrow(sample, is_eof), 0)
}

fn ascii_prefix(bytes: &[u8], done: bool) -> Option<usize> {
    if done {
        return None;
    }
    if bytes.is_ascii() {
        return Some(bytes.len());
    }
    match std::str::from_utf8(bytes) {
        Err(e) if e.error_len().is_none() && bytes[..e.valid_up_to()].is_ascii() => {
            Some(e.valid_up_to())
        }
        _ => None,
    }
}

fn detect_narrow(sample: &[u8], is_eof: bool) -> Encoding {
    if !is_valid_utf8_prefix(sample, is_eof) && is_valid_gb18030_prefix(sample, is_eof) {
        Encoding::Gb18030
    } else {
        Encoding::Utf8
    }
}

fn is_valid_utf8_prefix(sample: &[u8], is_eof: bool) -> bool {
    match std::str::from_utf8(sample) {
        Ok(_) => true,
        Err(err) => !is_eof && err.error_len().is_none(),
    }
}

fn is_valid_gb18030_prefix(sample: &[u8], is_eof: bool) -> bool {
    let mut dec = GB18030.new_decoder_without_bom_handling();
    let mut dst = [0u8; 4096];
    let mut src = sample;
    loop {
        let (result, read, _written, had_errors) = dec.decode_to_utf8(src, &mut dst, is_eof);
        if had_errors {
            return false;
        }
        src = &src[read..];
        match result {
            encoding_rs::CoderResult::InputEmpty => return true,
            encoding_rs::CoderResult::OutputFull => {
                if read == 0 {
                    return false;
                }
            }
        }
    }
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
        Encoding::Utf8 | Encoding::Utf8Bom | Encoding::Gb18030 | Encoding::Gbk => {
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
        Encoding::Utf8 | Encoding::Utf8Bom | Encoding::Gb18030 | Encoding::Gbk => {
            slice.strip_suffix(b"\r").unwrap_or(slice)
        }
        Encoding::Utf16Le => slice.strip_suffix(&[0x0D, 0x00]).unwrap_or(slice),
        Encoding::Utf16Be => slice.strip_suffix(&[0x00, 0x0D]).unwrap_or(slice),
    }
}

#[cfg(target_os = "windows")]
pub(crate) struct WindowsMmap {
    _file: File,
    mapping_handle: windows::Win32::Foundation::HANDLE,
    ptr: *const u8,
    len: usize,
}

#[cfg(target_os = "windows")]
unsafe impl Send for WindowsMmap {}
#[cfg(target_os = "windows")]
unsafe impl Sync for WindowsMmap {}

fn open_shared_read(path: &Path) -> Result<File> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Keep standard Windows read+write+delete sharing so active log files remain viewable.
        const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x1 | 0x2 | 0x4;
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ_WRITE_DELETE)
            .open(path)
            .with_context(|| format!("open {}", path.display()))
    }
    #[cfg(not(target_os = "windows"))]
    {
        File::open(path).with_context(|| format!("open {}", path.display()))
    }
}

#[cfg(target_os = "windows")]
impl WindowsMmap {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let file = open_shared_read(path)?;
        let raw_len = file.metadata()?.len();
        Self::from_file(file, raw_len, path)
    }

    pub(crate) fn from_file(file: File, raw_len: u64, path: &Path) -> Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
        };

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
    pub(crate) fn as_bytes(&self) -> &[u8] {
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
    load_file_with_progress(path, None)
}

enum Prepared {
    Text {
        file: File,
        byte_len: usize,
        prefix: Vec<u8>,
    },
    Large(LargeMmapFile),
    Extracted(ExtractedDocument),
    Unsupported(UnsupportedFileInfo),
    Cancelled,
}

fn prepare_file_inner(
    path: &Path,
    progress: Option<&LoadProgress>,
    editable_limit: usize,
) -> Result<Prepared> {
    if let Some(p) = progress {
        if p.is_cancelled() {
            return Ok(Prepared::Cancelled);
        }
        p.set_phase(LoadPhase::Inspecting);
    }
    let mut file = open_shared_read(path)?;
    let raw_len = file.metadata()?.len();
    if let Some(p) = progress {
        p.set_total(raw_len);
    }
    let mut prefix = Vec::with_capacity(raw_len.min(SNIFF_BYTES_LEN as u64) as usize);
    std::io::Read::by_ref(&mut file)
        .take(SNIFF_BYTES_LEN as u64)
        .read_to_end(&mut prefix)?;
    if let Some(info) = crate::format::sniff_bytes(path, &prefix, raw_len) {
        if is_extractable_document_kind(info.kind) {
            if let Some(p) = progress {
                if p.is_cancelled() {
                    return Ok(Prepared::Cancelled);
                }
                p.set_phase(LoadPhase::Decoding);
            }
            if let Some(extracted) = crate::office_text::extract_office_text_from_file(
                file, raw_len, &prefix, path, info.kind, progress,
            )? {
                if let Some(p) = progress {
                    p.set_processed(raw_len);
                    p.set_phase(LoadPhase::Done);
                }
                return Ok(Prepared::Extracted(extracted));
            }
            if progress.is_some_and(LoadProgress::is_cancelled) {
                return Ok(Prepared::Cancelled);
            }
        }
        if let Some(p) = progress {
            p.set_processed(raw_len);
            p.set_phase(LoadPhase::Done);
        }
        return Ok(Prepared::Unsupported(info));
    }
    let byte_len = usize::try_from(raw_len).unwrap_or(usize::MAX);
    if editable_limit == 0 || byte_len > editable_limit.min(LARGE_FILE_READ_ONLY_BYTES) {
        return match LargeMmapFile::open_from_file(file, raw_len, path, progress)? {
            Some(mmap) => Ok(Prepared::Large(mmap)),
            None => Ok(Prepared::Cancelled),
        };
    }
    if let Some(p) = progress {
        if p.is_cancelled() {
            return Ok(Prepared::Cancelled);
        }
        p.set_phase(LoadPhase::Reading);
    }
    Ok(Prepared::Text {
        file,
        byte_len,
        prefix,
    })
}

pub fn load_file_with_progress(path: &Path, progress: Option<&LoadProgress>) -> Result<LoadedFile> {
    let (mut file, byte_len, prefix) =
        match prepare_file_inner(path, progress, LARGE_FILE_READ_ONLY_BYTES)? {
            Prepared::Text {
                file,
                byte_len,
                prefix,
            } => (file, byte_len, prefix),
            Prepared::Extracted(doc) => return Ok(LoadedFile::ExtractedText(doc)),
            Prepared::Unsupported(info) => return Ok(LoadedFile::Unsupported(info)),
            Prepared::Large(file) => return Ok(LoadedFile::LargeReadOnly(file)),
            Prepared::Cancelled => return Ok(LoadedFile::Cancelled),
        };
    let mut raw = Vec::with_capacity(byte_len);
    raw.extend_from_slice(&prefix);
    const CHUNK: usize = 256 * 1024;
    loop {
        let take_len = if raw.len() < CHUNK {
            CHUNK - raw.len()
        } else {
            CHUNK
        };
        let count = Read::by_ref(&mut file)
            .take(take_len as u64)
            .read_to_end(&mut raw)
            .with_context(|| format!("read {}", path.display()))?;
        if report_cancelled(progress, raw.len()) {
            return Ok(LoadedFile::Cancelled);
        }
        if count < take_len {
            break;
        }
    }
    if let Some(p) = progress {
        if p.is_cancelled() {
            return Ok(LoadedFile::Cancelled);
        }
        p.set_total(raw.len() as u64);
        p.set_phase(LoadPhase::Decoding);
    }
    let prefix = &raw[..raw.len().min(STREAM_CHUNK_BYTES)];
    let (mut encoding, skip) = detect_encoding(prefix, prefix.len() == raw.len());
    if encoding == Encoding::Utf8 {
        let mut start = 0;
        let mut end = prefix.len();
        while let Some(len) = ascii_prefix(&raw[start..end], end == raw.len()) {
            start += len;
            end = (end + STREAM_CHUNK_BYTES).min(raw.len());
        }
        if start > 0 {
            encoding = detect_narrow(&raw[start..end], end == raw.len());
        }
    }
    let (mut decoded, lossy) = decode_block(&mut stream_decoder(encoding), &raw[skip..], true);
    let line_ending = detect_line_ending(&decoded);
    normalize_crlf_in_place(&mut decoded, &mut false, true);
    let normalized = decoded;
    if let Some(p) = progress {
        if p.is_cancelled() {
            return Ok(LoadedFile::Cancelled);
        }
        p.set_phase(LoadPhase::Done);
    }
    Ok(LoadedFile::Editable {
        text: normalized,
        encoding,
        line_ending,
        byte_len: raw.len(),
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
    if let Some(enc) = detect_bomless_utf16(raw, false) {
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

pub(crate) fn detect_bomless_utf16(raw: &[u8], partial: bool) -> Option<Encoding> {
    let sample = &raw[..raw.len().min(crate::format::SNIFF_BYTES_LEN)];
    if (!partial && !raw.len().is_multiple_of(2))
        || !sample.contains(&0)
        || sample.starts_with(crate::format::OLE2)
    {
        return None;
    }
    let (pairs, _) = sample.as_chunks::<2>();
    let mut even = 0;
    let mut odd = 0;
    for &[a, b] in pairs {
        even += usize::from(a == 0);
        odd += usize::from(b == 0);
    }
    let (encoding, decode): (_, fn([u8; 2]) -> u16) = if odd > even * 4 {
        (Encoding::Utf16Le, u16::from_le_bytes)
    } else if even > odd * 4 {
        (Encoding::Utf16Be, u16::from_be_bytes)
    } else {
        return None;
    };
    let single_nul = even.max(odd) == 1 && pairs.len() > 1;
    if even.max(odd) * 2 < pairs.len() && std::str::from_utf8(sample).is_ok() && !single_nul {
        return None;
    }
    // A prefix can stop between the two halves of a surrogate pair.
    let mut units = pairs.iter().copied().map(decode);
    if (partial || sample.len() < raw.len())
        && pairs
            .last()
            .is_some_and(|&pair| (0xd800..=0xdbff).contains(&decode(pair)))
    {
        units.next_back();
    }
    let mut controls = 0;
    let mut has_line_break = false;
    let mut has_cjk = false;
    for ch in char::decode_utf16(units) {
        match ch.ok()? {
            '\n' | '\r' => has_line_break = true,
            '\t' => {}
            '\u{3400}'..='\u{9fff}' => has_cjk = true,
            '\0' | '\u{fffe}' | '\u{ffff}' => return None,
            c if c.is_control() => controls += 1,
            _ => {}
        }
    }
    // A lone NUL in ordinary bytes is weak evidence. Require a CJK line with an aligned break.
    if single_nul && !(has_line_break && has_cjk) {
        return None;
    }
    (controls * 100 <= pairs.len() * 5).then_some(encoding)
}

/// Marker embedded in `io::Error` messages when text contains characters that
/// cannot be represented in the selected legacy encoding (GBK / GB18030).
pub const ENCODING_UNREPRESENTABLE_TAG: &str = "nib-encoding-unrepresentable";

/// Streaming check whether all borrowed text chunks (e.g. `Rope::chunks()`)
/// can be encoded in `encoding` without losing or altering any character.
/// Uses a 4 KiB stack buffer with zero heap allocation and exits on first error.
pub fn text_chunks_are_representable_in<'a>(
    chunks: impl IntoIterator<Item = &'a str>,
    encoding: Encoding,
) -> bool {
    let enc = match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom | Encoding::Utf16Le | Encoding::Utf16Be => {
            return true;
        }
        Encoding::Gb18030 => GB18030,
        Encoding::Gbk => encoding_rs::GBK,
    };
    let mut encoder = enc.new_encoder();
    let mut dst = [0u8; 4096];
    let mut iter = chunks.into_iter();
    let Some(mut cur) = iter.next() else {
        return true;
    };
    loop {
        let next = iter.next();
        let last = next.is_none();
        let mut src = cur;
        loop {
            let (result, read, written) =
                encoder.encode_from_utf8_without_replacement(src, &mut dst, last);
            src = &src[read..];
            match result {
                encoding_rs::EncoderResult::InputEmpty => break,
                encoding_rs::EncoderResult::OutputFull => {
                    if read == 0 && written == 0 {
                        return false;
                    }
                }
                encoding_rs::EncoderResult::Unmappable(_) => return false,
            }
        }
        match next {
            Some(n) => cur = n,
            None => return true,
        }
    }
}

/// Whether `text` can be encoded in `encoding` without losing or altering any
/// character (used to protect files from silent data loss on encoding switch).
pub fn text_is_representable_in(text: &str, encoding: Encoding) -> bool {
    text_chunks_are_representable_in([text], encoding)
}

pub fn encode_bytes(text: &str, encoding: Encoding, line_ending: LineEnding) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    write_encoded_chunks(&mut bytes, [text], encoding, line_ending)
        .expect("writing to a Vec cannot fail");
    bytes
}

fn write_encoded_chunks<'a>(
    out: &mut impl Write,
    chunks: impl IntoIterator<Item = &'a str>,
    encoding: Encoding,
    line_ending: LineEnding,
) -> io::Result<()> {
    out.write_all(match encoding {
        Encoding::Utf8Bom => b"\xef\xbb\xbf",
        Encoding::Utf16Le => b"\xff\xfe",
        Encoding::Utf16Be => b"\xfe\xff",
        Encoding::Utf8 | Encoding::Gb18030 | Encoding::Gbk => b"",
    })?;

    // Coalesce small Rope leaves but also cap a single arbitrarily large &str.
    // Keep a trailing CR until the next block: only CRLF, not lone CR, is rewritten.
    const BLOCK: usize = 64 * 1024;
    let mut buf = String::with_capacity(BLOCK);
    for mut chunk in chunks {
        while !chunk.is_empty() {
            let n = chunk.floor_char_boundary(BLOCK - buf.len());
            buf.push_str(&chunk[..n]);
            chunk = &chunk[n..];
            if buf.len() > BLOCK - 4 {
                let end = buf.len() - usize::from(buf.ends_with('\r'));
                write_encoded_block(out, &buf[..end], encoding, line_ending)?;
                buf.drain(..end);
            }
        }
    }
    write_encoded_block(out, &buf, encoding, line_ending)
}

fn encode_legacy_segment(
    encoder: &mut encoding_rs::Encoder,
    out: &mut impl Write,
    mut src: &str,
    dst: &mut [u8; 4096],
    last: bool,
    label: Encoding,
) -> io::Result<()> {
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(src, &mut dst[..], last);
        src = &src[read..];
        if written > 0 {
            out.write_all(&dst[..written])?;
        }
        match result {
            encoding_rs::EncoderResult::InputEmpty => return Ok(()),
            encoding_rs::EncoderResult::OutputFull if read > 0 || written > 0 => continue,
            encoding_rs::EncoderResult::OutputFull => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{ENCODING_UNREPRESENTABLE_TAG}|{label}|"),
                ));
            }
            encoding_rs::EncoderResult::Unmappable(ch) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{ENCODING_UNREPRESENTABLE_TAG}|{label}|{ch}"),
                ));
            }
        }
    }
}

fn for_each_normalized_segment(
    text: &str,
    line_ending: LineEnding,
    mut emit: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<()> {
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut search = 0usize;
    match line_ending {
        LineEnding::Lf => {
            while let Some(rel) = memchr(b'\r', &bytes[search..]) {
                let cr = search + rel;
                if bytes.get(cr + 1) == Some(&b'\n') {
                    if cr > start {
                        emit(&text[start..cr])?;
                    }
                    emit("\n")?;
                    start = cr + 2;
                    search = start;
                } else {
                    search = cr + 1;
                }
            }
        }
        LineEnding::CrLf => {
            while let Some(rel) = memchr(b'\n', &bytes[search..]) {
                let lf = search + rel;
                if lf > 0 && bytes[lf - 1] == b'\r' {
                    search = lf + 1;
                } else {
                    if lf > start {
                        emit(&text[start..lf])?;
                    }
                    emit("\r\n")?;
                    start = lf + 1;
                    search = start;
                }
            }
        }
    }
    if start < bytes.len() {
        emit(&text[start..])?;
    }
    Ok(())
}

fn write_encoded_block(
    out: &mut impl Write,
    text: &str,
    encoding: Encoding,
    line_ending: LineEnding,
) -> io::Result<()> {
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => {
            for_each_normalized_segment(text, line_ending, |seg| out.write_all(seg.as_bytes()))
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let mut buf = [0u8; 4096];
            let mut pos = 0usize;
            let be = encoding == Encoding::Utf16Be;
            for_each_normalized_segment(text, line_ending, |seg| {
                for unit in seg.encode_utf16() {
                    let pair = if be {
                        unit.to_be_bytes()
                    } else {
                        unit.to_le_bytes()
                    };
                    buf[pos] = pair[0];
                    buf[pos + 1] = pair[1];
                    pos += 2;
                    if pos == buf.len() {
                        out.write_all(&buf)?;
                        pos = 0;
                    }
                }
                Ok(())
            })?;
            if pos > 0 {
                out.write_all(&buf[..pos])?;
            }
            Ok(())
        }
        Encoding::Gb18030 | Encoding::Gbk => {
            let enc = if encoding == Encoding::Gbk {
                encoding_rs::GBK
            } else {
                GB18030
            };
            let mut encoder = enc.new_encoder();
            let mut dst = [0u8; 4096];
            for_each_normalized_segment(text, line_ending, |seg| {
                encode_legacy_segment(&mut encoder, out, seg, &mut dst, false, encoding)
            })?;
            encode_legacy_segment(&mut encoder, out, "", &mut dst, true, encoding)
        }
    }
}

pub fn save_file_atomic(
    path: &Path,
    text: &str,
    encoding: Encoding,
    line_ending: LineEnding,
) -> Result<()> {
    save_file_atomic_chunks(path, [text], encoding, line_ending)
}

/// Atomically save borrowed text chunks (e.g. `Rope::chunks()`) with bounded buffering.
pub fn save_file_atomic_chunks<'a>(
    path: &Path,
    chunks: impl IntoIterator<Item = &'a str>,
    encoding: Encoding,
    line_ending: LineEnding,
) -> Result<()> {
    save_file_atomic_chunks_checked(path, chunks, encoding, line_ending, None)
}

/// As above, optionally rechecking the target's (byte length, modification time)
/// after writing the temporary file and immediately before replacing the target.
pub fn save_file_atomic_chunks_checked<'a>(
    path: &Path,
    chunks: impl IntoIterator<Item = &'a str>,
    encoding: Encoding,
    line_ending: LineEnding,
    expected: Option<(u64, std::time::SystemTime)>,
) -> Result<()> {
    write_atomic(path, "nib-tmp", expected, |file| {
        write_encoded_chunks(file, chunks, encoding, line_ending)
    })
}

pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8], tag: &str) -> Result<()> {
    write_atomic(path, tag, None, |file| file.write_all(bytes))
}

fn write_atomic(
    path: &Path,
    tag: &str,
    expected: Option<(u64, std::time::SystemTime)>,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> Result<()> {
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
    let file = tmp_file.context("missing temporary file handle")?;

    let write_res = (|| -> Result<()> {
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        write(&mut writer)?;
        writer.flush()?;
        let file = writer.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        drop(file);
        if let Some(stamp) = expected {
            let meta = fs::metadata(&target)?;
            if (meta.len(), meta.modified()?) != stamp {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("file changed before save: {}", target.display()),
                )
                .into());
            }
        }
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

fn ext_in(ext: &str, candidates: &[&str]) -> bool {
    candidates.iter().any(|c| ext.eq_ignore_ascii_case(c))
}

pub fn is_markdown_path(path: Option<&Path>) -> bool {
    let Some(path) = path else {
        return true;
    };
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext_in(ext, &["md", "markdown", "mdown", "mkd", "mdx"]))
}

pub fn detect_language(path: &Path) -> &'static str {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return "plain";
    };
    if ext_in(ext, &["md", "markdown", "mdown", "mkd", "mdx"]) {
        "markdown"
    } else if ext.eq_ignore_ascii_case("rs") {
        "rust"
    } else if ext_in(ext, &["js", "mjs", "cjs"]) {
        "javascript"
    } else if ext_in(ext, &["ts", "mts", "cts"]) {
        "typescript"
    } else if ext_in(ext, &["tsx", "jsx"]) {
        "tsx"
    } else if ext.eq_ignore_ascii_case("py") {
        "python"
    } else if ext_in(ext, &["json", "jsonc"]) {
        "json"
    } else if ext.eq_ignore_ascii_case("toml") {
        "toml"
    } else if ext_in(ext, &["yaml", "yml"]) {
        "yaml"
    } else if ext_in(ext, &["c", "h"]) {
        "c"
    } else if ext_in(ext, &["cpp", "cc", "cxx", "hpp", "hxx"]) {
        "cpp"
    } else if ext_in(ext, &["sh", "bash", "zsh"]) {
        "bash"
    } else if ext_in(ext, &["html", "htm"]) {
        "html"
    } else if ext_in(ext, &["css", "scss"]) {
        "css"
    } else if ext.eq_ignore_ascii_case("sql") {
        "sql"
    } else if ext.eq_ignore_ascii_case("go") {
        "go"
    } else if ext_in(ext, &["diff", "patch"]) {
        "diff"
    } else {
        "plain"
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
    fn container_headers_override_utf16_like_payloads() {
        use crate::format::{ContainerHint::*, OLE2, UnsupportedKind::*};
        let dir = TempDir::new("containers");
        for (name, kind, container) in [
            ("a.wps", WpsWriter, Ole2Compound),
            ("a.et", WpsSpreadsheet, Ole2Compound),
            ("a.dps", WpsPresentation, Ole2Compound),
            ("b.WPS", WpsWriter, ZipArchive),
            ("b.docx", OfficeWord, ZipArchive),
            ("b.xlsx", OfficeExcel, ZipArchive),
            ("unknown", Binary, Ole2Compound),
        ] {
            let path = dir.path().join(name);
            let mut header = if container == Ole2Compound {
                OLE2
            } else {
                b"PK\x03\x04"
            }
            .to_vec();
            header.extend(b"A\0".repeat(512));
            if container == Ole2Compound {
                assert!(detect_bomless_utf16(&header, false).is_none());
            }
            let len = header.len() as u64;
            fs::write(&path, header).unwrap();
            let LoadedFile::Unsupported(info) = load_file(&path).unwrap() else {
                panic!("{name}")
            };
            let rx = crate::spawn_file_stream_with_limit(path, LoadProgress::new(0), 0);
            let Ok(StreamEvent::Unsupported(stream)) = rx.recv() else {
                panic!("forced mmap must not bypass {name} container detection")
            };
            assert_eq!(stream, info);
            assert!(rx.recv().is_err());
            assert_eq!(info.kind, kind);
            assert_eq!(
                info.kind.is_wps(),
                matches!(kind, WpsWriter | WpsSpreadsheet | WpsPresentation)
            );
            assert_eq!(info.container, container);
            assert_eq!(info.byte_len, len);
        }
    }

    #[test]
    fn unknown_extensions_distinguish_binary_and_text() {
        use crate::format::{ContainerHint, SNIFF_BYTES_LEN, sniff_bytes};
        let dir = TempDir::new("sniff");
        let path = dir.path().join("unknown.dat");
        for (data, hint) in [
            (b"abc\0def".as_slice(), ContainerHint::BinaryBytes),
            (b"\x01\0\x02\0\x03\0", ContainerHint::BinaryBytes),
            (b"a\0b\0\x01\xd8", ContainerHint::BinaryBytes),
            (b"\x7fELF", ContainerHint::ElfBinary),
            (b"\x89PNG\r\n\x1a\n", ContainerHint::ImageHeader),
            (b"RIFF1234WEBP", ContainerHint::ImageHeader),
            (b"SQLite format 3\0", ContainerHint::SqliteDatabase),
        ] {
            fs::write(&path, data).unwrap();
            let LoadedFile::Unsupported(info) = load_file(&path).unwrap() else {
                panic!("{data:?}")
            };
            assert_eq!(info.container, hint);
            if hint == ContainerHint::BinaryBytes {
                assert_eq!(info.kind, crate::format::UnsupportedKind::Binary);
            }
        }
        let mut bytes = [b'x'; 100];
        bytes[..8].fill(1);
        assert!(sniff_bytes(&path, &bytes, 100).is_none());
        bytes[8] = 127;
        assert!(sniff_bytes(&path, &bytes, 100).is_some());
        let mut prefix = vec![b'a'; SNIFF_BYTES_LEN];
        prefix.push(0);
        fs::write(&path, &prefix).unwrap();
        assert!(crate::format::inspect_file(&path).unwrap().is_none());
        assert!(sniff_bytes(&path, &prefix, prefix.len() as u64).is_none());
        for enc in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Gb18030,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let expected = format!("{}🙂中文", "a".repeat(4095));
            let data = encode_bytes(&expected, enc, LineEnding::Lf);
            let skip = if matches!(enc, Encoding::Utf16Le | Encoding::Utf16Be) {
                2
            } else {
                0
            };
            fs::write(&path, &data[skip..]).unwrap();
            let LoadedFile::Editable {
                encoding,
                text,
                lossy,
                ..
            } = load_file(&path).unwrap()
            else {
                panic!("{enc:?}")
            };
            assert_eq!(encoding, enc);
            assert_eq!(text, expected);
            assert!(!lossy);
        }
    }

    #[test]
    fn short_bomless_cjk_lines_and_crlf_across_index_blocks() {
        let dir = TempDir::new("block_boundary");
        let path = dir.path().join("data");
        for enc in [Encoding::Utf16Le, Encoding::Utf16Be] {
            let data = encode_bytes("中文\n", enc, LineEnding::Lf);
            fs::write(&path, &data[2..]).unwrap();
            let LoadedFile::Editable { encoding, text, .. } = load_file(&path).unwrap() else {
                panic!("{enc:?}")
            };
            assert_eq!(encoding, enc);
            assert_eq!(text, "中文\n");
        }
        for enc in [
            Encoding::Utf8Bom,
            Encoding::Gb18030,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let width = if matches!(enc, Encoding::Utf16Le | Encoding::Utf16Be) {
                2
            } else {
                1
            };
            let line_len = 1024 * 1024 / width - 1;
            let prefix = if enc == Encoding::Gb18030 { "中" } else { "" };
            let prefix_bytes = if prefix.is_empty() { 0 } else { 2 };
            let text = format!("{prefix}{}\n上海", "a".repeat(line_len - prefix_bytes));
            fs::write(&path, encode_bytes(&text, enc, LineEnding::CrLf)).unwrap();
            let index = LargeMmapFile::open(&path).unwrap();
            assert_eq!(index.line_count(), 2);
            assert_eq!(index.line_ending(), LineEnding::CrLf);
            assert_eq!(index.max_line_bytes(), line_len * width);
            assert_eq!(index.encoding(), enc);
            assert_eq!(index.line_text(1), "上海");
        }
    }

    #[test]
    fn hex_rows_are_safe_at_both_ends() {
        use crate::format::HexInspector;
        let dir = TempDir::new("hex");
        let path = dir.path().join("hex");
        for (data, rows, tail) in [
            (b"".as_slice(), 1, ""),
            (b"\xff", 1, "."),
            (b"0123456789abcdef", 1, "0123456789abcdef"),
            (b"0123456789abcdefZ\0", 2, "Z."),
        ] {
            fs::write(&path, data).unwrap();
            let hex = HexInspector::open(&path).unwrap();
            assert_eq!(hex.byte_len(), data.len());
            assert_eq!(hex.row_count(), rows);
            let last = hex.format_row(rows - 1);
            assert_eq!(last.ascii, tail);
            if rows == 2 {
                assert_eq!(last.offset, "00000010");
                assert_eq!(last.hex.trim(), "5A 00");
            }
            for row in [rows, usize::MAX] {
                assert!(hex.format_row(row).ascii.is_empty());
                assert!(hex.format_row(row).hex.trim().is_empty());
            }
        }
    }

    // Trigger cancellation at a deterministic checkpoint without racing the loader thread.
    thread_local! {
        static UPDATES: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
        static CANCEL_ON_UPDATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub(super) fn observe_progress(p: &LoadProgress) {
        UPDATES.with_borrow_mut(|values| values.push(p.processed()));
        if CANCEL_ON_UPDATE.get() {
            p.cancel();
        }
    }

    #[test]
    fn progress_and_cancellation_for_editable_and_long_unbroken_lines() {
        let dir = TempDir::new("progress");
        let path = dir.path().join("progress.txt");
        // Cross multiple 1 MiB indexing blocks without sizing fixtures to the production limit.
        let mmap_len = 2 * 1024 * 1024 + 1024;
        for (len, bom) in [
            (ASYNC_LOAD_THRESHOLD_BYTES, b"".as_slice()),
            (mmap_len, b""),
            (mmap_len, b"\xfe\xff"),
        ] {
            let mut data = vec![b'x'; len];
            data[..bom.len()].copy_from_slice(bom);
            fs::write(&path, data).unwrap();
            let p = LoadProgress::new(0);
            p.cancel();
            assert!(matches!(
                load_file_with_progress(&path, Some(&p)).unwrap(),
                LoadedFile::Cancelled
            ));
            assert!(
                LargeMmapFile::open_with_progress(&path, Some(&p))
                    .unwrap()
                    .is_none()
            );
            let load = |p: &LoadProgress| {
                if len == mmap_len {
                    LargeMmapFile::open_with_progress(&path, Some(p))
                        .unwrap()
                        .map_or(LoadedFile::Cancelled, LoadedFile::LargeReadOnly)
                } else {
                    load_file_with_progress(&path, Some(p)).unwrap()
                }
            };
            let p = LoadProgress::new(0);
            CANCEL_ON_UPDATE.set(true);
            let result = load(&p);
            CANCEL_ON_UPDATE.set(false);
            assert!(matches!(result, LoadedFile::Cancelled));
            assert!(p.processed() > 0 && p.processed() < p.total());

            let p = LoadProgress::new(0);
            UPDATES.with_borrow_mut(Vec::clear);
            let result = load(&p);
            assert_eq!(
                matches!(result, LoadedFile::LargeReadOnly(_)),
                len == mmap_len
            );
            assert_eq!(p.phase(), LoadPhase::Done);
            assert_eq!(p.fraction(), 1.0);
            assert_eq!(p.processed(), len as u64);
            UPDATES.with_borrow(|values| {
                assert!(values.is_sorted());
                assert!(values.iter().any(|&n| n > 0 && n < len as u64));
            });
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
            _ => panic!("expected editable, got non-editable variant"),
        }
    }

    #[test]
    fn legacy_encoding_never_silently_corrupts_unrepresentable_characters() {
        let dir = TempDir::new("strict_encoding");
        let path = dir.path().join("note.txt");

        // Plain Chinese fits both GBK (ANSI / CP936) and GB18030.
        save_file_atomic(&path, "中文测试\r\n第二行", Encoding::Gbk, LineEnding::CrLf).unwrap();
        let raw = fs::read(&path).unwrap();
        assert!(!raw.starts_with(&[0xef, 0xbb, 0xbf]));
        assert_eq!(
            raw,
            encoding_rs::GBK.encode("中文测试\r\n第二行").0.to_vec()
        );

        // Emoji and rare extension-B characters are not in GBK.
        let before = fs::read(&path).unwrap();
        for bad in ["带 emoji 🚀 的文本", "生僻字 \u{20000}"] {
            let err = save_file_atomic(&path, bad, Encoding::Gbk, LineEnding::CrLf).unwrap_err();
            assert!(
                err.to_string().contains(ENCODING_UNREPRESENTABLE_TAG),
                "expected encoding guard error, got: {err}"
            );
            assert!(!text_is_representable_in(bad, Encoding::Gbk));
            assert_eq!(
                fs::read(&path).unwrap(),
                before,
                "failed save must not touch original"
            );
        }
        assert!(text_is_representable_in("普通中文 ABC", Encoding::Gbk));
    }

    #[test]
    fn chunked_save_matches_all_encodings_across_crlf_and_buffer_boundaries() {
        let dir = TempDir::new("save_chunks");
        let path = dir.path().join("chunks.txt");
        let prefix = "x".repeat(64 * 1024 - 1) + "\r";
        let large = "中文𠀀\r\n".repeat(23_000);
        let chunks = [
            prefix.as_str(),
            "",
            "\n\n",
            &large,
            "a\r",
            "b\r\r",
            "\n末\r",
        ];
        let lf = chunks.concat().replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        for encoding in Encoding::ALL {
            for (eol, expected) in [(LineEnding::Lf, &lf), (LineEnding::CrLf, &crlf)] {
                crate::save_file_atomic_chunks(&path, chunks, encoding, eol).unwrap();
                let (text, found, lossy) = decode_bytes_checked(&fs::read(&path).unwrap());
                assert_eq!(found, encoding);
                assert!(!lossy);
                assert_eq!(&text, expected);
            }
            let bom: &[u8] = match encoding {
                Encoding::Utf8Bom => b"\xef\xbb\xbf",
                Encoding::Utf16Le => b"\xff\xfe",
                Encoding::Utf16Be => b"\xfe\xff",
                _ => b"",
            };
            crate::save_file_atomic_chunks(&path, [], encoding, LineEnding::Lf).unwrap();
            assert_eq!(fs::read(&path).unwrap(), bom);
        }
    }

    #[test]
    fn checked_save_rechecks_target_after_encoding_and_cleans_up_on_conflict() {
        use std::io::ErrorKind;
        let dir = TempDir::new("save_conflict");
        let path = dir.path().join("doc.txt");
        let stamp = || {
            let meta = fs::metadata(&path).unwrap();
            (meta.len(), meta.modified().unwrap())
        };
        for removed in [false, true] {
            fs::write(&path, "original").unwrap();
            let expected = stamp();
            let chunks = std::iter::once_with(|| {
                if removed {
                    fs::remove_file(&path).unwrap();
                } else {
                    fs::write(&path, "external update").unwrap();
                }
                "edited"
            });
            let err = crate::save_file_atomic_chunks_checked(
                &path,
                chunks,
                Encoding::Utf8,
                LineEnding::Lf,
                Some(expected),
            )
            .unwrap_err();
            let kind = err.downcast_ref::<std::io::Error>().unwrap().kind();
            if removed {
                assert_eq!(kind, ErrorKind::NotFound);
                assert!(!path.exists());
            } else {
                assert_eq!(kind, ErrorKind::InvalidData);
                assert_eq!(fs::read_to_string(&path).unwrap(), "external update");
            }
            assert_eq!(
                fs::read_dir(dir.path()).unwrap().count(),
                usize::from(!removed)
            );
        }
        fs::write(&path, "original").unwrap();
        let (len, time) = stamp();
        let save = |expected| {
            crate::save_file_atomic_chunks_checked(
                &path,
                ["ed", "ited"],
                Encoding::Utf8,
                LineEnding::Lf,
                Some(expected),
            )
        };
        for stale in [
            (len + 1, time),
            (len, time + std::time::Duration::from_secs(1)),
        ] {
            let err = save(stale).unwrap_err();
            assert_eq!(
                err.downcast_ref::<std::io::Error>().unwrap().kind(),
                ErrorKind::InvalidData
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        }
        save((len, time)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "edited");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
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
    fn streaming_splits_characters_and_crlf() {
        let dir = TempDir::new("stream");
        let path = dir.path().join("stream.txt");
        for encoding in Encoding::ALL {
            let wide = matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be);
            let unit = if wide { 2 } else { 1 };
            let mut source = String::from("中文\r\n");
            for (index, suffix) in [if wide { "𠀀" } else { "汉" }, "\r\n", "𠀀"]
                .into_iter()
                .enumerate()
            {
                let used = encode_bytes(&source, encoding, LineEnding::CrLf).len();
                let pad = ((index + 1) * STREAM_CHUNK_BYTES - used) / unit - 1;
                source.extend(std::iter::repeat_n('a', pad));
                source.push_str(suffix);
            }
            source.push_str("末尾\r下一行\r");
            let bytes = encode_bytes(&source, encoding, LineEnding::CrLf);
            fs::write(&path, &bytes).unwrap();
            let LoadedFile::Editable { text, .. } = load_file(&path).unwrap() else {
                panic!()
            };
            assert_eq!(text, source.replace("\r\n", "\n").replace('\r', "\n"));
            let progress = LoadProgress::new(0);
            let rx = spawn_file_stream(path.clone(), progress.clone());
            let StreamEvent::Start {
                text: mut actual,
                encoding: found,
                received_bytes,
                done: false,
                lossy: false,
                ..
            } = rx.recv().unwrap()
            else {
                panic!()
            };
            assert_eq!(found, encoding);
            assert_eq!(received_bytes as usize, STREAM_CHUNK_BYTES);
            for part in 2..=4 {
                let StreamEvent::Chunk {
                    text,
                    encoding: chunk_encoding,
                    received_bytes,
                    done,
                    lossy: false,
                } = rx.recv().unwrap()
                else {
                    panic!()
                };
                assert_eq!(chunk_encoding, encoding);
                assert_eq!(
                    received_bytes as usize,
                    bytes.len().min(part * STREAM_CHUNK_BYTES)
                );
                assert_eq!(done, part == 4);
                actual.push_str(&text);
            }
            assert!(rx.recv().is_err());
            assert_eq!(progress.processed(), bytes.len() as u64);
            assert_eq!(actual.as_bytes(), text.as_bytes());
        }
    }

    #[test]
    fn gb18030_after_ascii_prefix() {
        let dir = TempDir::new("delayed_gb");
        let path = dir.path().join("delayed.txt");
        for prefix in [STREAM_CHUNK_BYTES - 1, STREAM_CHUNK_BYTES * 2] {
            let expected = "x".repeat(prefix) + "中文𠀀" + &"y".repeat(STREAM_CHUNK_BYTES);
            fs::write(
                &path,
                encode_bytes(&expected, Encoding::Gb18030, LineEnding::Lf),
            )
            .unwrap();
            let LoadedFile::Editable { text, encoding, .. } = load_file(&path).unwrap() else {
                panic!()
            };
            assert_eq!(encoding, Encoding::Gb18030);
            assert_eq!(text, expected);
            let mut actual = String::new();
            for event in spawn_file_stream(path.clone(), LoadProgress::new(0)) {
                match event {
                    StreamEvent::Start {
                        text,
                        encoding: Encoding::Utf8,
                        lossy: false,
                        ..
                    } => actual.push_str(&text),
                    StreamEvent::Chunk {
                        text,
                        encoding,
                        lossy: false,
                        ..
                    } => {
                        actual.push_str(&text);
                        let expected_encoding = if actual.len() > prefix {
                            Encoding::Gb18030
                        } else {
                            Encoding::Utf8
                        };
                        assert_eq!(encoding, expected_encoding);
                    }
                    _ => panic!("lossy stream"),
                }
            }
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn default_editable_limit_is_256_mib() {
        assert_eq!(LARGE_FILE_READ_ONLY_BYTES, 256 * 1024 * 1024);
    }

    #[test]
    fn streamed_binary_after_text_ends_the_stream_before_decoding_that_block() {
        use crate::format::{ContainerHint, UnsupportedKind};
        let dir = TempDir::new("late_binary");
        let path = dir.path().join("mixed.txt");
        for payload in [
            b"\0\x01\x02\xff".repeat(512),
            vec![0x1f; 4096],
            b"\0\xff\x80\0".repeat(512),
        ] {
            let mut bytes = vec![b'x'; STREAM_CHUNK_BYTES + 12_345];
            bytes.extend_from_slice(&payload);
            bytes.resize(3 * STREAM_CHUNK_BYTES, b'y');
            fs::write(&path, &bytes).unwrap();
            let progress = LoadProgress::new(0);
            let rx = spawn_file_stream(path.clone(), progress.clone());
            assert!(matches!(
                rx.recv(),
                Ok(StreamEvent::Start { done: false, .. })
            ));
            let Ok(StreamEvent::Unsupported(info)) = rx.recv() else {
                panic!("binary data was delivered as editable text")
            };
            assert_eq!(info.kind, UnsupportedKind::Binary);
            assert_eq!(info.container, ContainerHint::BinaryBytes);
            assert_eq!(info.byte_len, bytes.len() as u64);
            assert_eq!(info.extension, "txt");
            assert_eq!(info.header_hex, crate::format::format_header_hex(&bytes));
            assert!(rx.recv().is_err());
            assert_eq!(progress.phase(), LoadPhase::Done);
        }
    }

    #[test]
    fn streamed_zero_padding_and_wide_text_are_not_binary() {
        let dir = TempDir::new("stream_padding");
        let path = dir.path().join("padded.txt");
        let mut padded = vec![b'x'; STREAM_CHUNK_BYTES + 1024];
        padded.resize(2 * STREAM_CHUNK_BYTES + 16, 0);
        padded.extend_from_slice(b"tail");
        let wide = "丁a".repeat(STREAM_CHUNK_BYTES);
        for data in [
            padded,
            encode_bytes(&wide, Encoding::Utf16Le, LineEnding::Lf),
            encode_bytes(&wide, Encoding::Utf16Be, LineEnding::Lf),
        ] {
            fs::write(&path, data).unwrap();
            let rx = spawn_file_stream(path.clone(), LoadProgress::new(0));
            assert!(matches!(
                rx.into_iter().last(),
                Some(StreamEvent::Chunk { done: true, .. })
            ));
        }
    }

    #[test]
    fn mmap_detects_gb18030_after_ascii_lines() {
        let dir = TempDir::new("mmap_delayed_gb");
        let path = dir.path().join("late.txt");
        let text = "a".repeat(1024 * 1024 - 2) + "\n中文𠀀";
        fs::write(
            &path,
            encode_bytes(&text, Encoding::Gb18030, LineEnding::Lf),
        )
        .unwrap();
        let mapped = LargeMmapFile::open(&path).unwrap();
        assert_eq!(mapped.encoding(), Encoding::Gb18030);
        assert_eq!(mapped.line_text(1), "中文𠀀");
    }

    #[test]
    fn stream_routes_binary_and_threshold() {
        let dir = TempDir::new("stream_route");
        for name in ["x.png", "x.mp4", "x.exe", "x.unknown"] {
            let path = dir.path().join(name);
            fs::write(&path, [0; 512]).unwrap();
            let rx = spawn_file_stream(path, LoadProgress::new(0));
            assert!(matches!(rx.recv(), Ok(StreamEvent::Unsupported(_))));
            assert!(rx.recv().is_err());
        }
        let path = dir.path().join("limit.txt");
        fs::write(&path, b"text").unwrap();
        for limit in [5, 4, 3, 0] {
            let rx = spawn_file_stream_with_limit(path.clone(), LoadProgress::new(0), limit);
            match rx.recv().unwrap() {
                StreamEvent::Start {
                    text, done: true, ..
                } if limit >= 4 => assert_eq!(text, "text"),
                StreamEvent::LargeReadOnly(file) if limit < 4 => {
                    assert_eq!(file.line_text(0), "text")
                }
                _ => panic!("wrong route at {limit}"),
            }
            assert!(rx.recv().is_err());
        }
        fs::write(&path, b"").unwrap();
        let rx = crate::spawn_file_stream_with_limit(path, LoadProgress::new(0), 0);
        assert!(matches!(rx.recv(), Ok(StreamEvent::LargeReadOnly(_))));
        assert!(rx.recv().is_err());

        let path = dir.path().join("doc.rtf");
        fs::write(&path, br"{\rtf1 Hello}").unwrap();
        let rx = crate::spawn_file_stream_with_limit(path, LoadProgress::new(0), 0);
        assert!(matches!(rx.recv(), Ok(StreamEvent::ExtractedText(_))));
        assert!(rx.recv().is_err());
    }

    #[test]
    fn cancel_after_first_stream_block() {
        let dir = TempDir::new("cancel_stream");
        let path = dir.path().join("cancel.txt");
        fs::write(&path, vec![b'x'; STREAM_CHUNK_BYTES * 12]).unwrap();
        let p = LoadProgress::new(0);
        let rx = spawn_file_stream(path, p.clone());
        assert!(matches!(
            rx.recv(),
            Ok(StreamEvent::Start { done: false, .. })
        ));
        p.cancel();
        for event in rx {
            match event {
                StreamEvent::Cancelled => {
                    assert!(p.processed() < p.total());
                    return;
                }
                StreamEvent::Chunk { done: false, .. } => (),
                _ => panic!("unexpected terminal event"),
            }
        }
        panic!("missing cancellation")
    }

    #[test]
    fn large_mmap_utf16_and_gb18030_and_8192_boundary() {
        let dir = TempDir::new("large_mmap");
        let pad_len = 2 * 1024 * 1024 + 1024;

        // UTF-16 LE with '上' (U+4E0A -> 0x0A 0x4E) which must NOT split on 0x0A
        let utf16_le_path = dir.path().join("big_le.txt");
        {
            let mut f = File::create(&utf16_le_path).unwrap();
            let head = encode_bytes("上海\n第二行\n", Encoding::Utf16Le, LineEnding::CrLf);
            f.write_all(&head).unwrap();
            f.seek(SeekFrom::Start(pad_len as u64)).unwrap();
            f.write_all(&[0x41, 0x00]).unwrap();
        }
        let mmap_le = LargeMmapFile::open(&utf16_le_path).unwrap();
        assert_eq!(mmap_le.encoding(), Encoding::Utf16Le);
        assert_eq!(mmap_le.line_ending(), LineEnding::CrLf);
        assert_eq!(mmap_le.line_text(0), "上海");
        assert_eq!(mmap_le.line_text(1), "第二行");

        // UTF-16 BE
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

        // GB18030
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

    #[test]
    fn large_mmap_gbk_long_cjk_line_and_chunk_encoding_check() {
        let dir = TempDir::new("gbk_long_cjk");
        let pad_len = 2 * 1024 * 1024 + 1024;
        let path = dir.path().join("gbk_cjk.txt");
        {
            let mut f = File::create(&path).unwrap();
            let cjk = "汉".repeat(5000); // 10,000 GB18030 bytes (> MAX_LINE_BYTES = 8192)
            let bytes = encode_bytes(&cjk, Encoding::Gb18030, LineEnding::Lf);
            assert_eq!(bytes.len(), 10_000);
            f.write_all(&bytes).unwrap();
            f.seek(SeekFrom::Start(pad_len as u64)).unwrap();
            f.write_all(b"\n").unwrap();
        }
        let mmap = LargeMmapFile::open(&path).unwrap();
        assert_eq!(mmap.encoding(), Encoding::Gb18030);
        let text = mmap.line_text(0);
        assert!(text.ends_with(" ..."));
        // 8192 GBK bytes = 4096 complete CJK chars (previously silently truncated around ~2730)
        assert_eq!(text.chars().filter(|&c| c == '汉').count(), 4096);

        assert!(text_chunks_are_representable_in(
            ["你好", "世界", "，测试！"],
            Encoding::Gbk
        ));
        assert!(!text_chunks_are_representable_in(
            ["你好", "😀", "世界"],
            Encoding::Gbk
        ));
    }
}
