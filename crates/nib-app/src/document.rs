use std::fs;
use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

use nib_core::search::{SearchOptions, SearchResult};
use nib_core::{Buffer, Position};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, PAGE_READONLY,
};

const MAX_UNDO_STEPS: usize = 10_000;
pub const LARGE_FILE_READ_ONLY_BYTES: usize = 50 * 1024 * 1024;
const SPARSE_LINE_STRIDE: usize = 64;
const LARGE_SYNC_LINES: usize = 2_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineEnding {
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

#[derive(Clone, Debug)]
struct Edit {
    start: usize,
    removed: String,
    inserted: String,
}

#[derive(Clone, Debug)]
struct Transaction {
    edits: Vec<Edit>,
    before_cursor: Position,
    before_anchor: Position,
    after_cursor: Position,
    after_anchor: Position,
    before_extra: Vec<Cursor>,
    after_extra: Vec<Cursor>,
    external: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Cursor {
    pub cursor: Position,
    pub anchor: Position,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MoveDirection {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    DocumentStart,
    DocumentEnd,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextChange {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
    pub removed_utf16: usize,
    pub inserted_utf16: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

struct Mapping {
    base: *const u8,
    view: windows::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS,
    mapping: HANDLE,
    len: usize,
    start: usize,
    _file: File,
}

// The mapping is immutable for its whole lifetime. All index state is guarded
// by the mutex in `IndexState`, so sharing the read-only view across threads is
// sound.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.mapping);
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Checkpoint {
    line: usize,
    byte: usize,
    chars: usize,
}

struct IndexData {
    checkpoints: Vec<Checkpoint>,
    scanned_byte: usize,
    lines: usize,
    chars: usize,
    done: bool,
}

struct IndexState {
    data: Mutex<IndexData>,
    ready: Condvar,
}

struct LargeText {
    mapping: Arc<Mapping>,
    index: Arc<IndexState>,
    cancel: Arc<AtomicBool>,
    line_ending: LineEnding,
    line_cache: Mutex<Option<(usize, usize)>>,
}

impl LargeText {
    fn open(file: File, len: usize, bom: usize) -> Result<Self, String> {
        if len == 0 {
            return Err("空文件".to_string());
        }
        let raw = file.as_raw_handle() as isize;
        let mapping = unsafe {
            CreateFileMappingW(HANDLE(raw as *mut _), None, PAGE_READONLY, 0, 0, None)
                .map_err(|error| format!("CreateFileMappingW 失败: {error}"))?
        };
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0) };
        if view.Value.is_null() {
            unsafe {
                let _ = CloseHandle(mapping);
            }
            return Err("MapViewOfFile 失败".to_string());
        }
        let bytes = unsafe { std::slice::from_raw_parts(view.Value as *const u8, len) };
        let content = &bytes[bom..];
        let mut crlf = 0usize;
        let mut lf = 0usize;
        for pair in content.windows(2).take(1 << 20) {
            if pair[1] == b'\n' {
                if pair[0] == b'\r' {
                    crlf += 1;
                } else {
                    lf += 1;
                }
            }
        }
        let line_ending = if crlf >= lf && crlf > 0 {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        };
        let state = Arc::new(IndexState {
            data: Mutex::new(IndexData {
                checkpoints: vec![Checkpoint {
                    line: 0,
                    byte: 0,
                    chars: 0,
                }],
                scanned_byte: 0,
                lines: 0,
                chars: 0,
                done: false,
            }),
            ready: Condvar::new(),
        });
        {
            let mut data = state.data.lock().unwrap();
            scan_lines(content, &mut data, Some(LARGE_SYNC_LINES));
        }
        let mapping = Arc::new(Mapping {
            base: view.Value as *const u8,
            view,
            mapping,
            len,
            start: bom,
            _file: file,
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let large = Self {
            mapping: mapping.clone(),
            index: state.clone(),
            cancel: cancel.clone(),
            line_ending,
            line_cache: Mutex::new(None),
        };
        let spawned_index = state.clone();
        std::thread::Builder::new()
            .name("nib-line-index".to_string())
            .spawn(move || {
                let content = unsafe {
                    std::slice::from_raw_parts(
                        mapping.base.add(mapping.start),
                        mapping.len - mapping.start,
                    )
                };
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let (start_byte, start_line, start_chars) = {
                        let data = spawned_index.data.lock().unwrap();
                        if data.done {
                            break;
                        }
                        (data.scanned_byte, data.lines, data.chars)
                    };
                    let mut chunk = IndexData {
                        checkpoints: vec![Checkpoint {
                            line: start_line,
                            byte: start_byte,
                            chars: start_chars,
                        }],
                        scanned_byte: start_byte,
                        lines: start_line,
                        chars: start_chars,
                        done: false,
                    };
                    scan_lines(content, &mut chunk, Some(2048));
                    let done = chunk.done;
                    {
                        let mut data = spawned_index.data.lock().unwrap();
                        data.scanned_byte = chunk.scanned_byte;
                        data.lines = chunk.lines;
                        data.chars = chunk.chars;
                        data.checkpoints
                            .extend(chunk.checkpoints.into_iter().skip(1));
                        data.done = done;
                    }
                    if done {
                        spawned_index.ready.notify_all();
                        break;
                    }
                }
            })
            .map_err(|error| format!("启动索引线程失败: {error}"))?;
        Ok(large)
    }

    fn bytes(&self) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(
                self.mapping.base.add(self.mapping.start),
                self.mapping.len - self.mapping.start,
            )
        }
    }

    fn finish(&self) {
        let mut data = self.index.data.lock().unwrap();
        while !data.done {
            data = self.index.ready.wait(data).unwrap();
        }
    }

    fn line_count(&self) -> usize {
        let data = self.index.data.lock().unwrap();
        if data.done {
            data.lines + 1
        } else {
            data.lines.max(1)
        }
    }

    fn char_len(&self) -> usize {
        self.finish();
        self.index.data.lock().unwrap().chars
    }

    fn line_start(&self, line: usize) -> Option<usize> {
        self.finish_if_needed(line);
        {
            let cache = self.line_cache.lock().unwrap();
            if let Some((cached_line, cached_byte)) = *cache {
                if cached_line == line {
                    return Some(cached_byte);
                }
                if cached_line + 1 == line {
                    let bytes = self.bytes();
                    if let Some(offset) = bytes[cached_byte..]
                        .iter()
                        .position(|value| *value == b'\n')
                    {
                        let byte = cached_byte + offset + 1;
                        drop(cache);
                        *self.line_cache.lock().unwrap() = Some((line, byte));
                        return Some(byte);
                    }
                }
            }
        }
        let data = self.index.data.lock().unwrap();
        let total = data.lines + 1;
        if line >= total {
            return None;
        }
        let anchor = checkpoint_for_line(&data.checkpoints, line);
        let bytes = self.bytes();
        let mut byte = anchor.byte;
        let mut current = anchor.line;
        while current < line {
            let offset = bytes[byte..].iter().position(|value| *value == b'\n')?;
            byte += offset + 1;
            current += 1;
        }
        *self.line_cache.lock().unwrap() = Some((line, byte));
        Some(byte)
    }

    fn finish_if_needed(&self, line: usize) {
        let needs = {
            let data = self.index.data.lock().unwrap();
            line >= data.lines
        };
        if needs {
            self.finish();
        }
    }

    fn line_bytes(&self, line: usize) -> Option<&[u8]> {
        let start = self.line_start(line)?;
        let bytes = self.bytes();
        let newline = bytes[start..].iter().position(|value| *value == b'\n');
        let end = newline.map(|offset| start + offset).unwrap_or(bytes.len());
        if let Some(offset) = newline {
            *self.line_cache.lock().unwrap() = Some((line + 1, start + offset + 1));
        }
        let mut end = end;
        if end > start && bytes[end - 1] == b'\r' {
            end -= 1;
        }
        Some(&bytes[start..end])
    }

    fn line_text(&self, line: usize) -> Option<String> {
        Some(String::from_utf8_lossy(self.line_bytes(line)?).into_owned())
    }

    fn line_len_chars(&self, line: usize) -> Option<usize> {
        Some(
            String::from_utf8_lossy(self.line_bytes(line)?)
                .chars()
                .count(),
        )
    }

    fn position_to_char(&self, position: Position) -> Option<usize> {
        self.finish_if_needed(position.line);
        let data = self.index.data.lock().unwrap();
        let total = data.lines + 1;
        if position.line >= total {
            return None;
        }
        let anchor = checkpoint_for_line(&data.checkpoints, position.line);
        let bytes = self.bytes();
        let mut byte = anchor.byte;
        let mut chars = anchor.chars;
        let mut current = anchor.line;
        while current < position.line {
            let offset = bytes[byte..].iter().position(|value| *value == b'\n')?;
            chars += chars_in_line(&bytes[byte..byte + offset]) + 1;
            byte += offset + 1;
            current += 1;
        }
        let end = bytes[byte..]
            .iter()
            .position(|value| *value == b'\n')
            .map(|offset| byte + offset)
            .unwrap_or(bytes.len());
        let length = chars_in_line(&bytes[byte..end]);
        Some(chars + position.column.min(length))
    }

    fn char_to_position(&self, char_offset: usize) -> Option<Position> {
        {
            let data = self.index.data.lock().unwrap();
            if !data.done && char_offset > data.chars {
                drop(data);
                self.finish();
            }
        }
        let data = self.index.data.lock().unwrap();
        if char_offset > data.chars {
            return None;
        }
        let bytes = self.bytes();
        let anchor = checkpoint_for_chars(&data.checkpoints, char_offset);
        let mut line = anchor.line;
        let mut byte = anchor.byte;
        let mut chars = anchor.chars;
        loop {
            let end = bytes[byte..]
                .iter()
                .position(|value| *value == b'\n')
                .map(|offset| byte + offset)
                .unwrap_or(bytes.len());
            let line_chars = chars_in_line(&bytes[byte..end]);
            if char_offset <= chars + line_chars || end >= bytes.len() {
                return Some(Position::new(
                    line,
                    char_offset.saturating_sub(chars).min(line_chars),
                ));
            }
            chars += line_chars + 1;
            byte = end + 1;
            line += 1;
        }
    }

    fn char_to_byte(&self, char_offset: usize) -> Option<usize> {
        let position = self.char_to_position(char_offset)?;
        let start = self.line_start(position.line)?;
        let line = self.line_bytes(position.line)?;
        let byte_in_line: usize = String::from_utf8_lossy(line)
            .chars()
            .take(position.column)
            .map(char::len_utf8)
            .sum();
        Some(start + byte_in_line)
    }

    fn slice_chars(&self, start: usize, end: usize) -> Option<String> {
        let start = self.char_to_byte(start)?;
        let end = self.char_to_byte(end)?;
        Some(String::from_utf8_lossy(&self.bytes()[start..end]).into_owned())
    }

    fn text_owned(&self) -> String {
        self.finish();
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
}

impl Drop for LargeText {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.index.ready.notify_all();
    }
}

fn scan_lines(bytes: &[u8], data: &mut IndexData, limit: Option<usize>) {
    let mut byte = data.scanned_byte;
    let mut chars = data.chars;
    let mut lines = data.lines;
    let stop_at = limit.map(|limit| lines + limit);
    while byte < bytes.len() {
        let value = bytes[byte];
        let cr_of_crlf = value == b'\r' && bytes.get(byte + 1) == Some(&b'\n');
        if !cr_of_crlf && value & 0xC0 != 0x80 {
            chars += 1;
        }
        byte += 1;
        if value == b'\n' {
            lines += 1;
            if lines.is_multiple_of(SPARSE_LINE_STRIDE) {
                data.checkpoints.push(Checkpoint {
                    line: lines,
                    byte,
                    chars,
                });
            }
            if stop_at.is_some_and(|stop| lines >= stop) {
                break;
            }
        }
    }
    data.scanned_byte = byte;
    data.lines = lines;
    data.chars = chars;
    data.done = byte >= bytes.len();
}

fn checkpoint_for_line(checkpoints: &[Checkpoint], line: usize) -> Checkpoint {
    let index = match checkpoints.binary_search_by_key(&line, |checkpoint| checkpoint.line) {
        Ok(index) => index,
        Err(insert) => insert.saturating_sub(1),
    };
    checkpoints[index]
}

fn chars_in_line(bytes: &[u8]) -> usize {
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\r')
        .chars()
        .count()
}

fn checkpoint_for_chars(checkpoints: &[Checkpoint], chars: usize) -> Checkpoint {
    let index = match checkpoints.binary_search_by_key(&chars, |checkpoint| checkpoint.chars) {
        Ok(index) => index,
        Err(insert) => insert.saturating_sub(1),
    };
    checkpoints[index]
}

pub struct Document {
    buffer: Buffer,
    large: Option<LargeText>,
    path: Option<PathBuf>,
    encoding: Encoding,
    line_ending: LineEnding,
    read_only: bool,
    dirty: bool,
    cursor: Position,
    anchor: Position,
    preferred_column: Option<usize>,
    extra_cursors: Vec<Cursor>,
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
    disk_stamp: Option<FileStamp>,
    revision: u64,
}

impl Document {
    pub fn new() -> Self {
        Self::from_text("")
    }

    pub fn from_text(text: &str) -> Self {
        let (line_ending, text) = normalize_line_endings(text);
        let buffer = Buffer::from_text(&text);
        Self {
            buffer,
            large: None,
            path: None,
            encoding: Encoding::Utf8,
            line_ending,
            read_only: false,
            dirty: false,
            cursor: Position::default(),
            anchor: Position::default(),
            preferred_column: None,
            extra_cursors: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            disk_stamp: None,
            revision: 0,
        }
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|error| format!("读取失败: {error}"))?;
        let len = file
            .metadata()
            .map_err(|error| format!("读取文件信息失败: {error}"))?
            .len() as usize;
        let mut header = Vec::with_capacity(4);
        (&mut file)
            .take(4)
            .read_to_end(&mut header)
            .map_err(|error| format!("读取文件头失败: {error}"))?;
        let utf16 = header.starts_with(&[0xFF, 0xFE]) || header.starts_with(&[0xFE, 0xFF]);
        if len > LARGE_FILE_READ_ONLY_BYTES && !utf16 {
            let bom = usize::from(header.starts_with(&[0xEF, 0xBB, 0xBF])) * 3;
            let large = LargeText::open(file, len, bom)?;
            let encoding = if bom > 0 {
                Encoding::Utf8Bom
            } else {
                Encoding::Utf8
            };
            let line_ending = large.line_ending;
            return Ok(Self {
                buffer: Buffer::new(),
                large: Some(large),
                path: Some(path.to_path_buf()),
                encoding,
                line_ending,
                read_only: true,
                dirty: false,
                cursor: Position::default(),
                anchor: Position::default(),
                preferred_column: None,
                extra_cursors: Vec::new(),
                undo: Vec::new(),
                redo: Vec::new(),
                disk_stamp: file_stamp(path),
                revision: 0,
            });
        }
        let bytes = fs::read(path).map_err(|error| format!("读取失败: {error}"))?;
        let read_only = bytes.len() > LARGE_FILE_READ_ONLY_BYTES;
        let (encoding, text) = decode(bytes)?;
        let (line_ending, has_carriage_return) = detect_line_ending(&text);
        let text = if has_carriage_return {
            normalize_newlines(&text)
        } else {
            text
        };
        let buffer = Buffer::from_text(&text);
        Ok(Self {
            buffer,
            large: None,
            path: Some(path.to_path_buf()),
            encoding,
            line_ending,
            read_only,
            dirty: false,
            cursor: Position::default(),
            anchor: Position::default(),
            preferred_column: None,
            extra_cursors: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            disk_stamp: file_stamp(path),
            revision: 0,
        })
    }

    pub fn save(&mut self) -> Result<(), String> {
        if self.read_only {
            return Err("大文件以只读模式打开，不能保存".to_string());
        }
        let Some(path) = self.path.clone() else {
            return Err("尚未指定文件路径".to_string());
        };
        self.write_to(&path)
    }

    pub fn save_as(&mut self, path: &Path) -> Result<(), String> {
        if self.read_only {
            return Err("大文件以只读模式打开，不能另存为".to_string());
        }
        self.write_to(path)?;
        self.path = Some(path.to_path_buf());
        Ok(())
    }

    fn write_to(&mut self, path: &Path) -> Result<(), String> {
        let text = self.buffer.to_string();
        let text = match self.line_ending {
            LineEnding::Lf => text,
            LineEnding::CrLf => text.replace('\n', "\r\n"),
        };
        let bytes = encode(&text, self.encoding);
        fs::write(path, bytes).map_err(|error| format!("保存失败: {error}"))?;
        self.dirty = false;
        self.disk_stamp = file_stamp(path);
        Ok(())
    }

    pub fn disk_stamp(&self) -> Option<FileStamp> {
        self.disk_stamp
    }

    pub fn current_disk_stamp(&self) -> Option<FileStamp> {
        self.path.as_deref().and_then(file_stamp)
    }

    pub fn disk_changed(&self) -> bool {
        self.path.is_some() && self.current_disk_stamp() != self.disk_stamp
    }

    pub fn reload_from_disk(&mut self) -> Result<(), String> {
        let Some(path) = self.path.clone() else {
            return Err("文档没有磁盘路径".to_string());
        };
        let replacement = Self::open(&path)?;
        *self = replacement;
        Ok(())
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn display_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名".to_string())
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn text_line_count(&self) -> usize {
        match &self.large {
            Some(large) => large.line_count(),
            None => self.buffer.len_lines(),
        }
    }

    fn text_line_text(&self, line: usize) -> String {
        match &self.large {
            Some(large) => large.line_text(line).unwrap_or_default(),
            None => self.buffer.line_text(line).unwrap_or_default(),
        }
    }

    fn text_line_len_chars(&self, line: usize) -> usize {
        match &self.large {
            Some(large) => large.line_len_chars(line).unwrap_or(0),
            None => self.buffer.line_len_chars(line).unwrap_or(0),
        }
    }

    fn text_len_chars(&self) -> usize {
        match &self.large {
            Some(large) => large.char_len(),
            None => self.buffer.len_chars(),
        }
    }

    fn text_char_at(&self, offset: usize) -> Option<char> {
        match &self.large {
            Some(large) => {
                let position = large.char_to_position(offset)?;
                large.line_text(position.line)?.chars().nth(position.column)
            }
            None => self.buffer.char_at(offset),
        }
    }

    fn text_char_to_position(&self, offset: usize) -> Option<Position> {
        match &self.large {
            Some(large) => large.char_to_position(offset),
            None => self.buffer.char_to_position(offset),
        }
    }

    fn text_position_to_char(&self, position: Position) -> Option<usize> {
        match &self.large {
            Some(large) => large.position_to_char(position),
            None => self.buffer.position_to_char(position),
        }
    }

    fn text_range(&self, start: usize, end: usize) -> String {
        match &self.large {
            Some(large) => large.slice_chars(start, end).unwrap_or_default(),
            None => self.buffer.slice_chars(start..end).unwrap_or_default(),
        }
    }

    fn text_string(&self) -> String {
        match &self.large {
            Some(large) => large.text_owned(),
            None => self.buffer.to_string(),
        }
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn line_count(&self) -> usize {
        self.text_line_count()
    }

    pub fn max_line_chars(&self) -> usize {
        match &self.large {
            Some(_) => 0,
            None => self.buffer.max_line_chars(),
        }
    }

    pub fn line_text(&self, line: usize) -> String {
        self.text_line_text(line)
    }

    pub fn line_len_chars(&self, line: usize) -> usize {
        self.text_line_len_chars(line)
    }

    pub fn text(&self) -> String {
        self.text_string()
    }

    pub fn text_slice(&self, start: usize, end: usize) -> String {
        self.text_range(start.min(end), start.max(end))
    }

    pub fn char_len(&self) -> usize {
        self.text_len_chars()
    }

    pub fn cursor(&self) -> Position {
        self.cursor
    }

    pub fn selection(&self) -> Option<(Position, Position)> {
        let range = self.selection_char_range()?;
        let start = self.text_char_to_position(range.start)?;
        let end = self.text_char_to_position(range.end)?;
        Some((start, end))
    }

    pub fn selection_text(&self) -> String {
        self.selection_char_range()
            .map(|range| self.text_slice(range.start, range.end))
            .unwrap_or_default()
    }

    pub fn selection_char_offsets(&self) -> Option<(usize, usize)> {
        let range = self.selection_char_range()?;
        Some((range.start, range.end))
    }

    pub fn select_char_offsets(&mut self, start: usize, end: usize) {
        let Some(start_position) = self.text_char_to_position(start) else {
            return;
        };
        let Some(end_position) = self.text_char_to_position(end) else {
            return;
        };
        self.anchor = start_position;
        self.cursor = end_position;
        self.preferred_column = None;
        self.extra_cursors.clear();
    }

    pub fn search(
        &self,
        query: &str,
        options: SearchOptions,
        limit: usize,
    ) -> Result<SearchResult, String> {
        nib_core::search::find_all(&self.text_string(), query, options, limit)
    }

    pub fn replace_whole_text(&mut self, text: &str) -> Option<TextChange> {
        if self.read_only {
            return None;
        }
        let length = self.text_len_chars();
        self.apply_edit(0..length, text).ok()
    }

    pub fn set_cursor(&mut self, position: Position, extend: bool) {
        let line = position.line.min(self.line_count().saturating_sub(1));
        let column = position.column.min(self.text_line_len_chars(line));
        self.cursor = Position::new(line, column);
        if !extend {
            self.anchor = self.cursor;
            self.extra_cursors.clear();
        }
        self.preferred_column = None;
    }

    pub fn set_cursor_char(&mut self, offset: usize, extend: bool) {
        if let Some(position) = self.text_char_to_position(offset) {
            self.set_cursor(position, extend);
        }
    }

    pub fn select_all(&mut self) {
        let last_line = self.line_count().saturating_sub(1);
        self.anchor = Position::new(0, 0);
        self.cursor = Position::new(last_line, self.line_len_chars(last_line));
        self.preferred_column = None;
        self.extra_cursors.clear();
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend {
            if let Some(range) = self.selection_char_range() {
                self.set_cursor_char(range.start, false);
                return;
            }
        }
        let offset = self.cursor_char().saturating_sub(1);
        self.set_cursor_char(offset, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend {
            if let Some(range) = self.selection_char_range() {
                self.set_cursor_char(range.end, false);
                return;
            }
        }
        let offset = (self.cursor_char() + 1).min(self.text_len_chars());
        self.set_cursor_char(offset, extend);
    }

    pub fn move_up(&mut self, extend: bool) {
        let preferred = self.preferred_column.unwrap_or(self.cursor.column);
        let line = self.cursor.line.saturating_sub(1);
        let column = preferred.min(self.line_len_chars(line));
        self.cursor = Position::new(line, column);
        if !extend {
            self.anchor = self.cursor;
        }
        self.preferred_column = Some(preferred);
    }

    pub fn move_down(&mut self, extend: bool) {
        let preferred = self.preferred_column.unwrap_or(self.cursor.column);
        let line = (self.cursor.line + 1).min(self.line_count().saturating_sub(1));
        let column = preferred.min(self.line_len_chars(line));
        self.cursor = Position::new(line, column);
        if !extend {
            self.anchor = self.cursor;
        }
        self.preferred_column = Some(preferred);
    }

    pub fn move_home(&mut self, extend: bool) {
        self.set_cursor(Position::new(self.cursor.line, 0), extend);
    }

    pub fn move_end(&mut self, extend: bool) {
        let column = self.line_len_chars(self.cursor.line);
        self.set_cursor(Position::new(self.cursor.line, column), extend);
    }

    pub fn move_document_start(&mut self, extend: bool) {
        self.set_cursor(Position::default(), extend);
    }

    pub fn move_document_end(&mut self, extend: bool) {
        let last_line = self.line_count().saturating_sub(1);
        self.set_cursor(
            Position::new(last_line, self.line_len_chars(last_line)),
            extend,
        );
    }

    pub fn insert(&mut self, text: &str) -> Option<TextChange> {
        if self.read_only {
            return None;
        }
        let normalized = normalize_newlines(text);
        let range = self
            .selection_char_range()
            .unwrap_or_else(|| self.cursor_char()..self.cursor_char());
        if normalized.is_empty() && range.is_empty() {
            return None;
        }
        self.apply_edit(range, &normalized).ok()
    }

    pub fn extra_cursors(&self) -> &[Cursor] {
        &self.extra_cursors
    }

    pub fn has_extra_cursors(&self) -> bool {
        !self.extra_cursors.is_empty()
    }

    pub fn add_extra_cursor(&mut self, position: Position) {
        let line = position.line.min(self.line_count().saturating_sub(1));
        let column = position.column.min(self.text_line_len_chars(line));
        let position = Position::new(line, column);
        if position == self.cursor
            || self
                .extra_cursors
                .iter()
                .any(|cursor| cursor.cursor == position)
        {
            return;
        }
        self.extra_cursors.push(Cursor {
            cursor: position,
            anchor: position,
        });
    }

    pub fn toggle_extra_cursor(&mut self, position: Position) {
        let line = position.line.min(self.line_count().saturating_sub(1));
        let column = position.column.min(self.text_line_len_chars(line));
        let position = Position::new(line, column);
        if let Some(index) = self
            .extra_cursors
            .iter()
            .position(|cursor| cursor.cursor == position)
        {
            self.extra_cursors.remove(index);
        } else {
            self.add_extra_cursor(position);
        }
    }

    pub fn clear_extra_cursors(&mut self) {
        self.extra_cursors.clear();
    }

    pub fn move_all(&mut self, direction: MoveDirection, extend: bool) {
        if self.extra_cursors.is_empty() {
            match direction {
                MoveDirection::Left => self.move_left(extend),
                MoveDirection::Right => self.move_right(extend),
                MoveDirection::Up => self.move_up(extend),
                MoveDirection::Down => self.move_down(extend),
                MoveDirection::Home => self.move_home(extend),
                MoveDirection::End => self.move_end(extend),
                MoveDirection::DocumentStart => self.move_document_start(extend),
                MoveDirection::DocumentEnd => self.move_document_end(extend),
            }
            return;
        }
        let mut cursors = Vec::with_capacity(self.extra_cursors.len() + 1);
        cursors.push(Cursor {
            cursor: self.cursor,
            anchor: self.anchor,
        });
        cursors.extend_from_slice(&self.extra_cursors);
        let last_line = self.line_count().saturating_sub(1);
        for cursor in &mut cursors {
            let cursor_offset = self.text_position_to_char(cursor.cursor).unwrap_or(0);
            let anchor_offset = self
                .text_position_to_char(cursor.anchor)
                .unwrap_or(cursor_offset);
            let target = match direction {
                MoveDirection::Left => {
                    if !extend && anchor_offset != cursor_offset {
                        cursor_offset.min(anchor_offset)
                    } else {
                        cursor_offset.saturating_sub(1)
                    }
                }
                MoveDirection::Right => {
                    if !extend && anchor_offset != cursor_offset {
                        cursor_offset.max(anchor_offset)
                    } else {
                        (cursor_offset + 1).min(self.text_len_chars())
                    }
                }
                MoveDirection::Up => {
                    let line = cursor.cursor.line.saturating_sub(1);
                    let column = cursor.cursor.column.min(self.text_line_len_chars(line));
                    self.text_position_to_char(Position::new(line, column))
                        .unwrap_or(cursor_offset)
                }
                MoveDirection::Down => {
                    let line = (cursor.cursor.line + 1).min(last_line);
                    let column = cursor.cursor.column.min(self.text_line_len_chars(line));
                    self.text_position_to_char(Position::new(line, column))
                        .unwrap_or(cursor_offset)
                }
                MoveDirection::Home => self
                    .text_position_to_char(Position::new(cursor.cursor.line, 0))
                    .unwrap_or(cursor_offset),
                MoveDirection::End => {
                    let line = cursor.cursor.line;
                    let column = self.text_line_len_chars(line);
                    self.text_position_to_char(Position::new(line, column))
                        .unwrap_or(cursor_offset)
                }
                MoveDirection::DocumentStart => 0,
                MoveDirection::DocumentEnd => self.text_len_chars(),
            };
            let Some(position) = self.text_char_to_position(target) else {
                continue;
            };
            cursor.cursor = position;
            if !extend {
                cursor.anchor = position;
            }
        }
        self.cursor = cursors[0].cursor;
        self.anchor = cursors[0].anchor;
        self.extra_cursors = cursors.split_off(1);
        self.preferred_column = None;
    }

    pub fn line_start_offset(&self, line: usize) -> Option<usize> {
        self.text_position_to_char(Position::new(line, 0))
    }

    pub fn insert_multi(&mut self, text: &str) -> bool {
        if self.read_only || self.extra_cursors.is_empty() {
            return false;
        }
        let normalized = normalize_newlines(text);
        let ranges = self.cursor_ranges();
        self.apply_multi_replace(&ranges, &normalized, 0)
    }

    pub fn backspace_multi(&mut self) -> bool {
        if self.read_only || self.extra_cursors.is_empty() {
            return false;
        }
        let mut ranges = Vec::new();
        for (start, end) in self.cursor_ranges() {
            if start != end {
                ranges.push((start, end));
            } else if start > 0 {
                ranges.push((start - 1, start));
            } else {
                ranges.push((start, start));
            }
        }
        self.apply_multi_replace(&ranges, "", 0)
    }

    pub fn delete_multi(&mut self) -> bool {
        if self.read_only || self.extra_cursors.is_empty() {
            return false;
        }
        let mut ranges = Vec::new();
        let length = self.buffer.len_chars();
        for (start, end) in self.cursor_ranges() {
            if start != end {
                ranges.push((start, end));
            } else {
                ranges.push((start, (start + 1).min(length)));
            }
        }
        self.apply_multi_replace(&ranges, "", 0)
    }

    pub fn apply_multi_replace(
        &mut self,
        ranges: &[(usize, usize)],
        inserted: &str,
        primary_index: usize,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let mut ranges: Vec<(usize, usize)> = ranges
            .iter()
            .map(|(start, end)| ((*start).min(*end), (*start).max(*end)))
            .collect();
        if ranges.is_empty() {
            return false;
        }
        let primary_start = ranges
            .get(primary_index)
            .map(|(start, _)| *start)
            .unwrap_or(ranges[0].0);
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
        for (start, end) in ranges {
            if let Some(last) = merged.last_mut() {
                if start <= last.1 {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            merged.push((start, end));
        }
        let inserted_len = inserted.chars().count();
        let mut after_offsets = Vec::with_capacity(merged.len());
        let mut shift = 0isize;
        for (start, end) in &merged {
            let final_start = start.saturating_add_signed(shift);
            after_offsets.push(final_start + inserted_len);
            shift += inserted_len as isize - (end - start) as isize;
        }
        let before_cursor = self.cursor;
        let before_anchor = self.anchor;
        let before_extra = self.extra_cursors.clone();
        let mut edits = Vec::with_capacity(merged.len());
        let mut changed = false;
        for (start, end) in merged.iter().rev() {
            let removed = self.buffer.slice_chars(*start..*end).unwrap_or_default();
            if start != end || !inserted.is_empty() {
                changed = true;
            }
            if self.buffer.replace_range(*start..*end, inserted).is_err() {
                continue;
            }
            edits.push(Edit {
                start: *start,
                removed,
                inserted: inserted.to_string(),
            });
        }
        if !changed {
            return false;
        }
        edits.reverse();
        let primary_merged = merged
            .iter()
            .position(|(start, end)| *start <= primary_start && primary_start <= *end)
            .unwrap_or(0);
        let primary_offset = after_offsets.get(primary_merged).copied().unwrap_or(0);
        let primary = self
            .buffer
            .char_to_position(primary_offset)
            .unwrap_or(before_cursor);
        let mut extras = Vec::with_capacity(after_offsets.len().saturating_sub(1));
        for (index, offset) in after_offsets.iter().enumerate() {
            if index == primary_merged {
                continue;
            }
            if let Some(position) = self.buffer.char_to_position(*offset) {
                extras.push(Cursor {
                    cursor: position,
                    anchor: position,
                });
            }
        }
        self.cursor = primary;
        self.anchor = primary;
        self.extra_cursors = extras;
        self.preferred_column = None;
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        self.redo.clear();
        self.undo.push(Transaction {
            edits,
            before_cursor,
            before_anchor,
            after_cursor: primary,
            after_anchor: primary,
            before_extra,
            after_extra: self.extra_cursors.clone(),
            external: false,
        });
        if self.undo.len() > MAX_UNDO_STEPS {
            self.undo.remove(0);
        }
        true
    }

    fn cursor_ranges(&self) -> Vec<(usize, usize)> {
        let mut ranges = Vec::with_capacity(self.extra_cursors.len() + 1);
        ranges.push(self.current_selection_offsets());
        for cursor in &self.extra_cursors {
            let cursor_offset = self.buffer.position_to_char(cursor.cursor).unwrap_or(0);
            let anchor_offset = self
                .buffer
                .position_to_char(cursor.anchor)
                .unwrap_or(cursor_offset);
            ranges.push((
                cursor_offset.min(anchor_offset),
                cursor_offset.max(anchor_offset),
            ));
        }
        ranges
    }

    fn current_selection_offsets(&self) -> (usize, usize) {
        let cursor = self.cursor_char();
        let anchor = self.text_position_to_char(self.anchor).unwrap_or(cursor);
        (cursor.min(anchor), cursor.max(anchor))
    }

    pub fn backspace(&mut self) -> Option<TextChange> {
        if self.read_only {
            return None;
        }
        let range = if let Some(range) = self.selection_char_range() {
            range
        } else {
            let offset = self.cursor_char();
            if offset == 0 {
                return None;
            }
            offset - 1..offset
        };
        self.apply_edit(range, "").ok()
    }

    pub fn delete_forward(&mut self) -> Option<TextChange> {
        if self.read_only {
            return None;
        }
        let range = if let Some(range) = self.selection_char_range() {
            range
        } else {
            let offset = self.cursor_char();
            if offset >= self.buffer.len_chars() {
                return None;
            }
            offset..offset + 1
        };
        self.apply_edit(range, "").ok()
    }

    pub fn undo(&mut self) {
        if self.read_only {
            return;
        }
        let Some(transaction) = self.undo.pop() else {
            return;
        };
        for edit in &transaction.edits {
            let inserted_len = edit.inserted.chars().count();
            let _ = self
                .buffer
                .replace_range(edit.start..edit.start + inserted_len, &edit.removed);
        }
        self.cursor = transaction.before_cursor;
        self.anchor = transaction.before_anchor;
        self.extra_cursors = transaction.before_extra.clone();
        self.preferred_column = None;
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        self.redo.push(transaction);
    }

    pub fn redo(&mut self) {
        if self.read_only {
            return;
        }
        let Some(transaction) = self.redo.pop() else {
            return;
        };
        for edit in transaction.edits.iter().rev() {
            let removed_len = edit.removed.chars().count();
            let _ = self
                .buffer
                .replace_range(edit.start..edit.start + removed_len, &edit.inserted);
        }
        self.cursor = transaction.after_cursor;
        self.anchor = transaction.after_anchor;
        self.extra_cursors = transaction.after_extra.clone();
        self.preferred_column = None;
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        self.undo.push(transaction);
    }

    pub fn goto_line(&mut self, line: usize) {
        let line = line.min(self.line_count().saturating_sub(1));
        self.set_cursor(Position::new(line, 0), false);
    }

    pub fn cursor_line_text(&self) -> String {
        self.line_text(self.cursor.line)
    }

    pub fn insert_newline_auto(&mut self) -> Option<TextChange> {
        let line = self.line_text(self.cursor.line);
        let column = self.cursor.column.min(line.chars().count());
        let before: String = line.chars().take(column).collect();
        let indent: String = line
            .chars()
            .take_while(|character| *character == ' ' || *character == '\t')
            .collect();
        let mut inserted = String::from("\n");
        inserted.push_str(&indent);
        if before
            .trim_end()
            .chars()
            .next_back()
            .is_some_and(|character| matches!(character, '{' | '[' | '('))
        {
            inserted.push_str("    ");
        }
        self.insert(&inserted)
    }

    pub fn dedent_line(&mut self) -> Option<TextChange> {
        let line = self.cursor.line;
        let text = self.line_text(line);
        let remove = if text.starts_with('\t') {
            1
        } else {
            text.chars()
                .take_while(|character| *character == ' ')
                .count()
                .min(4)
        };
        if remove == 0 {
            return None;
        }
        let start = self.line_start_offset(line)?;
        let column = self.cursor.column.saturating_sub(remove);
        let change = self.apply_edit(start..start + remove, "").ok();
        if change.is_some() {
            self.set_cursor(Position::new(line, column), false);
        }
        change
    }

    pub fn bracket_pair(&self) -> Option<(Position, Position)> {
        let cursor = self.cursor_char();
        let (offset, character, forward) =
            if let Some(character) = self.text_char_at(cursor).filter(|c| is_bracket(*c)) {
                (cursor, character, is_opening_bracket(character))
            } else {
                let offset = cursor.checked_sub(1)?;
                let character = self.text_char_at(offset).filter(|c| is_bracket(*c))?;
                (offset, character, is_opening_bracket(character))
            };
        let target = matching_bracket(character)?;
        let mut depth = 1usize;
        let mut scan = offset;
        for _ in 0..20_000 {
            if forward {
                scan += 1;
                let current = self.text_char_at(scan)?;
                if current == character {
                    depth += 1;
                } else if current == target {
                    depth -= 1;
                    if depth == 0 {
                        return Some((
                            self.text_char_to_position(offset)?,
                            self.text_char_to_position(scan)?,
                        ));
                    }
                }
            } else {
                scan = scan.checked_sub(1)?;
                let current = self.text_char_at(scan)?;
                if current == character {
                    depth += 1;
                } else if current == target {
                    depth -= 1;
                    if depth == 0 {
                        return Some((
                            self.text_char_to_position(scan)?,
                            self.text_char_to_position(offset)?,
                        ));
                    }
                }
            }
        }
        None
    }

    pub fn cursor_char_offset(&self) -> usize {
        self.cursor_char()
    }

    pub fn position_for_char_offset(&self, offset: usize) -> Option<Position> {
        if let Some(large) = &self.large {
            large.char_to_position(offset)
        } else {
            self.buffer.char_to_position(offset)
        }
    }

    pub fn byte_len(&self) -> usize {
        match &self.large {
            Some(large) => large.mapping.len - large.mapping.start,
            None => self.buffer.len_bytes(),
        }
    }

    /// Monotonic text revision used to invalidate background syntax results.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn position_for_utf16_offset(&self, offset: usize) -> Option<Position> {
        if let Some(large) = &self.large {
            let mut utf16 = 0;
            for (char_offset, character) in large.text_owned().chars().enumerate() {
                if utf16 >= offset {
                    return large.char_to_position(char_offset);
                }
                utf16 += character.len_utf16();
            }
            return large.char_to_position(large.char_len());
        }
        let char_offset = self.buffer.utf16_to_char(offset);
        self.buffer.char_to_position(char_offset)
    }

    pub fn char_offset_for_utf16(&self, offset: usize) -> usize {
        if let Some(large) = &self.large {
            let mut utf16 = 0;
            for (char_offset, character) in large.text_owned().chars().enumerate() {
                if utf16 >= offset {
                    return char_offset;
                }
                utf16 += character.len_utf16();
            }
            return large.char_len();
        }
        self.buffer.utf16_to_char(offset)
    }

    pub fn anchor_char_offset(&self) -> usize {
        self.text_position_to_char(self.anchor)
            .unwrap_or_else(|| self.cursor_char())
    }

    pub fn utf16_offset_for_char(&self, char_offset: usize) -> usize {
        if let Some(large) = &self.large {
            large
                .text_owned()
                .chars()
                .take(char_offset)
                .map(char::len_utf16)
                .sum()
        } else {
            self.buffer.char_to_utf16(char_offset)
        }
    }

    /// Apply a single TSF-driven edit without copying the whole document.
    /// Offsets are character offsets; cursor/anchor are the post-edit caret.
    pub fn replace_range_from_external(
        &mut self,
        start: usize,
        end: usize,
        inserted: &str,
        cursor: usize,
        anchor: usize,
        record_undo: bool,
    ) -> Option<TextChange> {
        if self.read_only {
            return None;
        }
        let length = self.text_len_chars();
        let start = start.min(length);
        let end = end.clamp(start, length);
        let removed = self.text_slice(start, end);
        let before_cursor = self.cursor;
        let before_anchor = self.anchor;
        let before_extra = self.extra_cursors.clone();
        if removed != inserted {
            self.buffer.replace_range(start..end, inserted).ok()?;
            self.dirty = true;
            self.revision = self.revision.wrapping_add(1);
        }
        let after_cursor = self
            .text_char_to_position(cursor.min(self.text_len_chars()))
            .unwrap_or(before_cursor);
        let after_anchor = self
            .text_char_to_position(anchor.min(self.text_len_chars()))
            .unwrap_or(after_cursor);
        self.cursor = after_cursor;
        self.anchor = after_anchor;
        self.extra_cursors.clear();
        self.preferred_column = None;
        if record_undo && removed != inserted {
            self.redo.clear();
            self.undo.push(Transaction {
                edits: vec![Edit {
                    start,
                    removed: removed.clone(),
                    inserted: inserted.to_string(),
                }],
                before_cursor,
                before_anchor,
                after_cursor,
                after_anchor,
                before_extra,
                after_extra: Vec::new(),
                external: true,
            });
            if self.undo.len() > MAX_UNDO_STEPS {
                self.undo.remove(0);
            }
        }
        Some(TextChange {
            start,
            old_end: end,
            new_end: start + inserted.chars().count(),
            removed_utf16: removed.encode_utf16().count(),
            inserted_utf16: inserted.encode_utf16().count(),
        })
    }

    pub fn set_selection_from_external(&mut self, cursor: usize, anchor: usize) {
        if let Some(position) = self.text_char_to_position(cursor.min(self.text_len_chars())) {
            self.cursor = position;
        }
        if let Some(position) = self.text_char_to_position(anchor.min(self.text_len_chars())) {
            self.anchor = position;
        } else {
            self.anchor = self.cursor;
        }
        self.extra_cursors.clear();
        self.preferred_column = None;
    }

    pub fn push_external_edit(
        &mut self,
        before_text: String,
        before_cursor: Position,
        before_anchor: Position,
    ) {
        let after_text = self.buffer.to_string();
        if before_text == after_text {
            return;
        }
        self.redo.clear();
        self.undo.push(Transaction {
            edits: vec![Edit {
                start: 0,
                removed: before_text,
                inserted: after_text,
            }],
            before_cursor,
            before_anchor,
            after_cursor: self.cursor,
            after_anchor: self.anchor,
            before_extra: Vec::new(),
            after_extra: self.extra_cursors.clone(),
            external: true,
        });
        if self.undo.len() > MAX_UNDO_STEPS {
            self.undo.remove(0);
        }
    }

    pub fn anchor_position(&self) -> Position {
        self.anchor
    }

    pub fn take_last_external_edit(&mut self) -> Option<(String, Position, Position)> {
        let is_external = self
            .undo
            .last()
            .map(|transaction| {
                transaction.external
                    && transaction.edits.len() == 1
                    && transaction.edits[0].start == 0
            })
            .unwrap_or(false);
        if !is_external {
            return None;
        }
        let transaction = self.undo.pop()?;
        let edit = transaction.edits.into_iter().next()?;
        Some((
            edit.removed,
            transaction.before_cursor,
            transaction.before_anchor,
        ))
    }

    fn cursor_char(&self) -> usize {
        self.text_position_to_char(self.cursor)
            .unwrap_or_else(|| self.text_len_chars())
    }

    fn selection_char_range(&self) -> Option<Range<usize>> {
        let cursor = self.cursor_char();
        let anchor = self.text_position_to_char(self.anchor).unwrap_or(cursor);
        if cursor == anchor {
            None
        } else if anchor < cursor {
            Some(anchor..cursor)
        } else {
            Some(cursor..anchor)
        }
    }

    fn apply_edit(&mut self, range: Range<usize>, inserted: &str) -> Result<TextChange, String> {
        let removed = self
            .buffer
            .slice_chars(range.clone())
            .ok_or_else(|| "编辑范围无效".to_string())?;
        let removed_utf16 = removed.encode_utf16().count();
        let inserted_utf16 = inserted.encode_utf16().count();
        let before_cursor = self.cursor;
        let before_anchor = self.anchor;
        let before_extra = self.extra_cursors.clone();
        self.buffer.replace_range(range.clone(), inserted)?;
        let new_offset = range.start + inserted.chars().count();
        let after_cursor = self
            .buffer
            .char_to_position(new_offset)
            .unwrap_or(before_cursor);
        self.cursor = after_cursor;
        self.anchor = after_cursor;
        self.extra_cursors.clear();
        self.preferred_column = None;
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        self.redo.clear();
        self.undo.push(Transaction {
            edits: vec![Edit {
                start: range.start,
                removed,
                inserted: inserted.to_string(),
            }],
            before_cursor,
            before_anchor,
            after_cursor,
            after_anchor: after_cursor,
            before_extra,
            after_extra: self.extra_cursors.clone(),
            external: false,
        });
        if self.undo.len() > MAX_UNDO_STEPS {
            self.undo.remove(0);
        }
        Ok(TextChange {
            start: range.start,
            old_end: range.end,
            new_end: new_offset,
            removed_utf16,
            inserted_utf16,
        })
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

fn is_bracket(character: char) -> bool {
    matches!(character, '(' | ')' | '[' | ']' | '{' | '}')
}

fn is_opening_bracket(character: char) -> bool {
    matches!(character, '(' | '[' | '{')
}

fn matching_bracket(character: char) -> Option<char> {
    match character {
        '(' => Some(')'),
        ')' => Some('('),
        '[' => Some(']'),
        ']' => Some('['),
        '{' => Some('}'),
        '}' => Some('{'),
        _ => None,
    }
}

fn normalize_newlines(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            output.push('\n');
        } else {
            output.push(character);
        }
    }
    output
}

fn normalize_line_endings(text: &str) -> (LineEnding, String) {
    let crlf = text.matches("\r\n").count();
    let lf_total = text.matches('\n').count();
    let lf = lf_total.saturating_sub(crlf);
    let line_ending = if crlf >= lf {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    };
    (line_ending, normalize_newlines(text))
}

fn detect_line_ending(text: &str) -> (LineEnding, bool) {
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut has_carriage_return = false;
    let mut previous_cr = false;
    for byte in text.bytes() {
        match byte {
            b'\r' => {
                has_carriage_return = true;
                previous_cr = true;
            }
            b'\n' => {
                if previous_cr {
                    crlf += 1;
                } else {
                    lf += 1;
                }
                previous_cr = false;
            }
            _ => previous_cr = false,
        }
    }
    let line_ending = if crlf >= lf {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    };
    (line_ending, has_carriage_return)
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

fn decode(bytes: Vec<u8>) -> Result<(Encoding, String), String> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let mut content = bytes;
        content.drain(..3);
        let text = String::from_utf8(content).map_err(|_| "UTF-8 BOM 文件解码失败".to_string())?;
        return Ok((Encoding::Utf8Bom, text));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return decode_utf16(&bytes[2..], true).map(|text| (Encoding::Utf16Le, text));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return decode_utf16(&bytes[2..], false).map(|text| (Encoding::Utf16Be, text));
    }
    let text = String::from_utf8(bytes).map_err(|_| "暂不支持非 UTF-8/UTF-16 编码".to_string())?;
    Ok((Encoding::Utf8, text))
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, String> {
    if !bytes.len().is_multiple_of(2) {
        return Err("UTF-16 字节数不是偶数".to_string());
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16(&units).map_err(|_| "UTF-16 文本包含无效代理项".to_string())
}

fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => {
            let mut bytes = vec![0xEF, 0xBB, 0xBF];
            bytes.extend_from_slice(text.as_bytes());
            bytes
        }
        Encoding::Utf16Le => {
            let mut bytes = vec![0xFF, 0xFE];
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes
        }
        Encoding::Utf16Be => {
            let mut bytes = vec![0xFE, 0xFF];
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            bytes
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_and_undo_redo() {
        let mut document = Document::from_text("one\ntwo");
        document.set_cursor(Position::new(0, 3), false);
        document.insert("!");
        assert_eq!(document.line_text(0), "one!");
        assert!(document.is_dirty());
        document.undo();
        assert_eq!(document.line_text(0), "one");
        document.redo();
        assert_eq!(document.line_text(0), "one!");
    }

    #[test]
    fn read_only_document_rejects_edits_and_saves() {
        let mut document = Document::from_text("locked\ntext");
        document.read_only = true;
        document.set_cursor(Position::new(0, 6), false);
        assert!(document.insert("!").is_none());
        assert!(document.backspace().is_none());
        assert!(document.delete_forward().is_none());
        document.undo();
        document.redo();
        assert_eq!(document.text(), "locked\ntext");
        assert!(!document.is_dirty());
        assert!(document.save().is_err());
    }

    #[test]
    fn selection_replaces_and_backspace_deletes_selection() {
        let mut document = Document::from_text("hello world");
        document.set_cursor(Position::new(0, 0), false);
        document.set_cursor(Position::new(0, 5), true);
        assert_eq!(document.selection_text(), "hello");
        document.insert("hi");
        assert_eq!(document.line_text(0), "hi world");
        document.set_cursor(Position::new(0, 0), false);
        document.set_cursor(Position::new(0, 2), true);
        document.backspace();
        assert_eq!(document.line_text(0), " world");
    }

    #[test]
    fn vertical_movement_keeps_preferred_column() {
        let mut document = Document::from_text("abcdef\nxy\nabcdef");
        document.set_cursor(Position::new(0, 5), false);
        document.move_down(false);
        assert_eq!(document.cursor(), Position::new(1, 2));
        document.move_down(false);
        assert_eq!(document.cursor(), Position::new(2, 5));
    }

    #[test]
    fn searches_and_selects_matches() {
        let mut document = Document::from_text("alpha beta alpha");
        let result = document
            .search("alpha", SearchOptions::default(), 100)
            .unwrap();
        assert_eq!(result.matches.len(), 2);
        let found = result.matches[1];
        document.select_char_offsets(found.start, found.end);
        assert_eq!(
            document.selection(),
            Some((Position::new(0, 11), Position::new(0, 16)))
        );
    }

    #[test]
    fn round_trips_utf16_crlf() {
        let path = std::env::temp_dir().join(format!(
            "nib-m1-utf16-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let bytes = {
            let mut bytes = vec![0xFF, 0xFE];
            for unit in "你\r\n好".encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes
        };
        fs::write(&path, bytes).unwrap();
        let mut document = Document::open(&path).unwrap();
        assert_eq!(document.encoding(), Encoding::Utf16Le);
        assert_eq!(document.line_ending(), LineEnding::CrLf);
        assert_eq!(document.text(), "你\n好");
        document.insert("!");
        document.save().unwrap();
        let saved = fs::read(&path).unwrap();
        assert!(saved.starts_with(&[0xFF, 0xFE]));
        assert!(saved.windows(2).any(|pair| pair == [0x0D, 0x00]));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn goto_line_clamps_to_document() {
        let mut document = Document::from_text("a\nb\nc");
        document.goto_line(99);
        assert_eq!(document.cursor(), Position::new(2, 0));
    }

    #[test]
    fn detects_and_reloads_external_changes() {
        let path = std::env::temp_dir().join(format!(
            "nib-m2-external-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::write(&path, "first").unwrap();
        let mut document = Document::open(&path).unwrap();
        assert!(!document.disk_changed());
        fs::write(&path, "second version").unwrap();
        assert!(document.disk_changed());
        document.reload_from_disk().unwrap();
        assert_eq!(document.text(), "second version");
        assert!(!document.disk_changed());
        assert!(!document.is_dirty());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn multi_cursor_insert_is_one_undo_transaction() {
        let mut document = Document::from_text("ab\ncd");
        document.set_cursor(Position::new(0, 1), false);
        document.add_extra_cursor(Position::new(1, 1));
        assert!(document.insert_multi("X"));
        assert_eq!(document.text(), "aXb\ncXd");
        document.undo();
        assert_eq!(document.text(), "ab\ncd");
        document.redo();
        assert_eq!(document.text(), "aXb\ncXd");
    }

    #[test]
    fn auto_indent_copies_prefix_and_opens_a_level() {
        let mut document = Document::from_text("    fn main() {");
        document.set_cursor(Position::new(0, 15), false);
        document.insert_newline_auto().unwrap();
        assert_eq!(document.text(), "    fn main() {\n        ");
        document.dedent_line().unwrap();
        assert_eq!(document.text(), "    fn main() {\n    ");
    }

    #[test]
    fn matches_nested_brackets_around_the_cursor() {
        let mut document = Document::from_text("fn main() { (x + 1) }");
        document.set_cursor(Position::new(0, 13), false);
        assert_eq!(
            document.bracket_pair(),
            Some((Position::new(0, 12), Position::new(0, 18)))
        );
    }

    #[test]
    fn maps_large_utf8_crlf_file_with_sparse_index() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!(
            "nib-large-{}-{}.txt",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let block = "line αβγ\r\n".repeat(1024);
        {
            let mut file = std::io::BufWriter::new(File::create(&path).unwrap());
            for _ in 0..4000 {
                file.write_all(block.as_bytes()).unwrap();
            }
        }
        let mut document = Document::open(&path).unwrap();
        assert!(document.is_read_only());
        assert_eq!(document.encoding(), Encoding::Utf8);
        assert_eq!(document.line_ending(), LineEnding::CrLf);
        assert_eq!(document.byte_len(), 53_248_000);
        let initial_lines = document.line_count();
        assert!((2000..=4_096_001).contains(&initial_lines));
        assert_eq!(document.char_len(), 4_096_000 * 9);
        assert_eq!(document.line_count(), 4_096_001);
        assert_eq!(document.line_text(0), "line αβγ");
        assert_eq!(document.line_text(4_095_999), "line αβγ");
        assert_eq!(document.line_text(4_096_000), "");

        document.set_cursor(Position::new(1000, 4), false);
        assert_eq!(document.cursor_char_offset(), 1000 * 9 + 4);
        assert_eq!(document.utf16_offset_for_char(1000 * 9 + 4), 1000 * 9 + 4);
        assert_eq!(
            document.position_for_utf16_offset(1000 * 9 + 4),
            Some(Position::new(1000, 4))
        );
        document.move_document_end(false);
        assert_eq!(document.cursor(), Position::new(4_096_000, 0));

        drop(document);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn large_text_crlf_columns_ignore_carriage_return() {
        let path = std::env::temp_dir().join(format!(
            "nib-large-crlf-{}-{}.txt",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::write(&path, "αβγ\r\n第二行\r\nabc").unwrap();
        let len = fs::metadata(&path).unwrap().len() as usize;
        let large = LargeText::open(File::open(&path).unwrap(), len, 0).unwrap();

        assert_eq!(large.position_to_char(Position::new(0, 3)), Some(3));
        assert_eq!(large.position_to_char(Position::new(1, 3)), Some(7));
        assert_eq!(large.char_to_byte(3), Some(6));
        assert_eq!(large.char_to_byte(7), Some("αβγ\r\n第二行".len()));
        assert_eq!(large.slice_chars(1, 3).as_deref(), Some("βγ"));

        drop(large);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn large_text_slices_front_without_scanning_to_eof() {
        let path = std::env::temp_dir().join(format!(
            "nib-large-slice-{}-{}.txt",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut text = String::from("prefix-αβγ\r\n");
        text.push_str(&"padding line\r\n".repeat(10_000));
        fs::write(&path, text).unwrap();
        let len = fs::metadata(&path).unwrap().len() as usize;
        let large = LargeText::open(File::open(&path).unwrap(), len, 0).unwrap();

        assert_eq!(large.char_to_byte(0), Some(0));
        assert_eq!(large.char_to_byte(6), Some(6));
        assert_eq!(large.slice_chars(0, 11).as_deref(), Some("prefix-αβγ\r\n"));
        assert_eq!(large.slice_chars(7, 10).as_deref(), Some("αβγ"));

        drop(large);
        fs::remove_file(path).unwrap();
    }
}
