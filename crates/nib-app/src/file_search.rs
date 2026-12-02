use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::UNIX_EPOCH;

use nib_core::search::{self, SearchOptions};

use crate::document::{decode_bytes, detect_text_line_ending, encode_text, Encoding, LineEnding};

const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const BINARY_PROBE_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchStamp {
    pub modified_ms: Option<u64>,
    pub len: u64,
}

#[derive(Clone, Debug)]
pub struct SearchRequest {
    pub generation: u64,
    pub root: PathBuf,
    pub query: String,
    pub options: SearchOptions,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub max_results: usize,
}

#[derive(Clone, Debug)]
pub struct FileMatch {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
    pub preview: String,
    pub match_start_char: usize,
    pub match_end_char: usize,
}

#[derive(Clone, Debug)]
pub struct FilePreview {
    pub path: PathBuf,
    pub matches: usize,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub writable: bool,
    pub stamp: SearchStamp,
}

#[derive(Clone, Debug)]
pub struct ReplaceRequest {
    pub generation: u64,
    pub query: String,
    pub options: SearchOptions,
    pub replacement: String,
    pub files: HashMap<PathBuf, SearchStamp>,
}

#[derive(Clone, Debug)]
pub enum SearchEvent {
    Started {
        generation: u64,
    },
    Match {
        generation: u64,
        found: FileMatch,
    },
    File {
        generation: u64,
        file: FilePreview,
    },
    Progress {
        generation: u64,
        files: usize,
        matches: usize,
    },
    Done {
        generation: u64,
        files: usize,
        matches: usize,
        truncated: bool,
    },
    Cancelled {
        generation: u64,
    },
    Error {
        generation: u64,
        error: String,
    },
    Replaced {
        generation: u64,
        path: PathBuf,
        matches: usize,
        backup: PathBuf,
    },
    ReplaceFailed {
        generation: u64,
        path: PathBuf,
        error: String,
    },
    ReplaceDone {
        generation: u64,
        files: usize,
        matches: usize,
        skipped: usize,
    },
}

enum Request {
    Search(SearchRequest),
    Replace(ReplaceRequest),
}

pub struct SearchService {
    requests: Option<Sender<Request>>,
    events: Receiver<SearchEvent>,
    generation: Arc<AtomicU64>,
    worker: Option<JoinHandle<()>>,
}

impl SearchService {
    pub fn new() -> Self {
        let (request_tx, request_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let worker_generation = generation.clone();
        let worker = thread::Builder::new()
            .name("nib-file-search".to_string())
            .spawn(move || worker_loop(request_rx, event_tx, worker_generation))
            .ok();
        Self {
            requests: Some(request_tx),
            events: event_rx,
            generation,
            worker,
        }
    }

    pub fn search(&self, request: SearchRequest) -> bool {
        self.generation.store(request.generation, Ordering::Release);
        self.send(Request::Search(request))
    }

    pub fn replace(&self, request: ReplaceRequest) -> bool {
        self.generation.store(request.generation, Ordering::Release);
        self.send(Request::Replace(request))
    }

    pub fn cancel(&self, generation: u64) {
        self.generation
            .store(generation.wrapping_add(1), Ordering::Release);
    }

    pub fn try_recv(&self) -> Option<SearchEvent> {
        self.events.try_recv().ok()
    }

    fn send(&self, request: Request) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|requests| requests.send(request).is_ok())
    }
}

impl Drop for SearchService {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Release);
        self.requests.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn worker_loop(
    requests: Receiver<Request>,
    events: Sender<SearchEvent>,
    generation: Arc<AtomicU64>,
) {
    while let Ok(request) = requests.recv() {
        match request {
            Request::Search(request) => run_search(&request, &events, &generation),
            Request::Replace(request) => run_replace(&request, &events, &generation),
        }
    }
}

fn run_search(request: &SearchRequest, events: &Sender<SearchEvent>, generation: &AtomicU64) {
    let _ = events.send(SearchEvent::Started {
        generation: request.generation,
    });
    if request.query.is_empty() {
        let _ = events.send(SearchEvent::Done {
            generation: request.generation,
            files: 0,
            matches: 0,
            truncated: false,
        });
        return;
    }
    if let Err(error) = validate_query(&request.query, request.options) {
        let _ = events.send(SearchEvent::Error {
            generation: request.generation,
            error,
        });
        return;
    }
    let mut files = 0usize;
    let mut matched = 0usize;
    let mut truncated = false;
    let mut stack = vec![request.root.clone()];
    while let Some(directory) = stack.pop() {
        if !is_current(generation, request.generation) {
            let _ = events.send(SearchEvent::Cancelled {
                generation: request.generation,
            });
            return;
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                if directory == request.root {
                    let _ = events.send(SearchEvent::Error {
                        generation: request.generation,
                        error: format!("读取搜索目录失败: {error}"),
                    });
                    return;
                }
                continue;
            }
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if !is_current(generation, request.generation) {
                let _ = events.send(SearchEvent::Cancelled {
                    generation: request.generation,
                });
                return;
            }
            let path = entry.path();
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.file_type().is_symlink() || is_skipped_path(&path) {
                continue;
            }
            if metadata.is_dir() {
                stack.push(path);
                continue;
            }
            if !metadata.is_file()
                || metadata.len() > MAX_FILE_BYTES
                || !matches_globs(
                    &path,
                    &request.root,
                    &request.include_globs,
                    &request.exclude_globs,
                )
            {
                continue;
            }
            files += 1;
            let remaining = request.max_results.saturating_sub(matched);
            if remaining == 0 {
                truncated = true;
                break;
            }
            if let Ok((Some(file), matches, file_truncated)) = search_one(
                &path,
                &request.query,
                request.options,
                remaining,
                request.generation,
                events,
            ) {
                matched += matches;
                truncated |= file_truncated;
                let _ = events.send(SearchEvent::File {
                    generation: request.generation,
                    file,
                });
            }
            let _ = events.send(SearchEvent::Progress {
                generation: request.generation,
                files,
                matches: matched,
            });
            if matched >= request.max_results {
                truncated = true;
                break;
            }
        }
        if truncated {
            break;
        }
    }
    let _ = events.send(SearchEvent::Done {
        generation: request.generation,
        files,
        matches: matched,
        truncated,
    });
}

fn search_one(
    path: &Path,
    query: &str,
    options: SearchOptions,
    limit: usize,
    generation: u64,
    events: &Sender<SearchEvent>,
) -> Result<(Option<FilePreview>, usize, bool), String> {
    let bytes = fs::read(path).map_err(|error| format!("读取失败: {error}"))?;
    if looks_binary(&bytes) {
        return Ok((None, 0, false));
    }
    let (encoding, text) = decode_bytes(bytes).map_err(|error| format!("解码失败: {error}"))?;
    let (line_ending, _) = detect_text_line_ending(&text);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let result = search::find_all(&text, query, options, limit)?;
    if result.matches.is_empty() {
        return Ok((None, 0, false));
    }
    let (char_starts, byte_starts) = line_start_tables(&text);
    for found in &result.matches {
        let line = char_starts
            .partition_point(|start| *start <= found.start)
            .saturating_sub(1);
        let line_start = char_starts[line];
        let byte_start = byte_starts[line];
        let byte_end = byte_starts.get(line + 1).copied().unwrap_or(text.len());
        let preview: String = text[byte_start..byte_end]
            .chars()
            .take(240)
            .collect::<String>()
            .trim_end_matches(['\r', '\n'])
            .to_string();
        let _ = events.send(SearchEvent::Match {
            generation,
            found: FileMatch {
                path: path.to_path_buf(),
                line: line + 1,
                column: found.start.saturating_sub(line_start) + 1,
                preview,
                match_start_char: found.start,
                match_end_char: found.end,
            },
        });
    }
    let stamp = file_stamp(path).unwrap_or(SearchStamp {
        modified_ms: None,
        len: 0,
    });
    let writable = fs::metadata(path)
        .map(|metadata| !metadata.permissions().readonly())
        .unwrap_or(false);
    Ok((
        Some(FilePreview {
            path: path.to_path_buf(),
            matches: result.matches.len(),
            encoding,
            line_ending,
            writable,
            stamp,
        }),
        result.matches.len(),
        result.truncated,
    ))
}

fn run_replace(request: &ReplaceRequest, events: &Sender<SearchEvent>, generation: &AtomicU64) {
    let mut files = 0usize;
    let mut matches = 0usize;
    let mut skipped = 0usize;
    for (path, expected) in &request.files {
        if !is_current(generation, request.generation) {
            let _ = events.send(SearchEvent::Cancelled {
                generation: request.generation,
            });
            return;
        }
        if file_stamp(path) != Some(*expected) {
            skipped += 1;
            let _ = events.send(SearchEvent::ReplaceFailed {
                generation: request.generation,
                path: path.clone(),
                error: "文件在搜索后被外部修改".to_string(),
            });
            continue;
        }
        match replace_one_file(path, request) {
            Ok((count, backup)) => {
                files += 1;
                matches += count;
                let _ = events.send(SearchEvent::Replaced {
                    generation: request.generation,
                    path: path.clone(),
                    matches: count,
                    backup,
                });
            }
            Err(error) => {
                skipped += 1;
                let _ = events.send(SearchEvent::ReplaceFailed {
                    generation: request.generation,
                    path: path.clone(),
                    error,
                });
            }
        }
    }
    let _ = events.send(SearchEvent::ReplaceDone {
        generation: request.generation,
        files,
        matches,
        skipped,
    });
}

fn replace_one_file(path: &Path, request: &ReplaceRequest) -> Result<(usize, PathBuf), String> {
    let metadata = fs::metadata(path).map_err(|error| format!("读取文件信息失败: {error}"))?;
    if metadata.permissions().readonly() {
        return Err("文件只读".to_string());
    }
    let bytes = fs::read(path).map_err(|error| format!("读取失败: {error}"))?;
    if looks_binary(&bytes) {
        return Err("二进制文件".to_string());
    }
    let (encoding, text) =
        decode_bytes(bytes.clone()).map_err(|error| format!("解码失败: {error}"))?;
    let (line_ending, _) = detect_text_line_ending(&text);
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let (replaced, count) = search::replace_all(
        &normalized,
        &request.query,
        &request.replacement,
        request.options,
    )?;
    if count == 0 {
        return Err("搜索后已无匹配".to_string());
    }
    let encoded = encode_text(&replaced, encoding, line_ending, false)?;
    if file_stamp(path) != Some(file_stamp_from_metadata(&metadata)) {
        return Err("文件在替换过程中被外部修改".to_string());
    }
    let backup = crate::backup::write_replace_backup(path, &bytes)?;
    crate::atomic::write_atomic(path, &encoded)?;
    Ok((count, backup))
}

fn line_start_tables(text: &str) -> (Vec<usize>, Vec<usize>) {
    let mut char_starts = vec![0usize];
    let mut byte_starts = vec![0usize];
    let mut chars = 0usize;
    for (byte, character) in text.char_indices() {
        chars += 1;
        if character == '\n' {
            char_starts.push(chars);
            byte_starts.push(byte + 1);
        }
    }
    (char_starts, byte_starts)
}

fn validate_query(query: &str, options: SearchOptions) -> Result<(), String> {
    search::find_all("", query, options, 1).map(|_| ())
}

fn looks_binary(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return false;
    }
    let probe = &bytes[..bytes.len().min(BINARY_PROBE_BYTES)];
    if probe.contains(&0) {
        return true;
    }
    let controls = probe
        .iter()
        .filter(|byte| **byte < 0x20 && !matches!(**byte, b'\r' | b'\n' | b'\t' | 0x0C))
        .count();
    controls * 100 > probe.len().max(1) * 15
}

fn matches_globs(path: &Path, root: &Path, include: &[String], exclude: &[String]) -> bool {
    let relative = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let included = include.is_empty()
        || include
            .iter()
            .any(|pattern| glob_match(pattern, &relative) || glob_match(pattern, &name));
    let excluded = exclude
        .iter()
        .any(|pattern| glob_match(pattern, &relative) || glob_match(pattern, &name));
    included && !excluded
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.replace('\\', "/").to_lowercase().chars().collect();
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let mut memo = HashMap::new();
    fn visit(
        pattern: &[char],
        text: &[char],
        pattern_index: usize,
        text_index: usize,
        memo: &mut HashMap<(usize, usize), bool>,
    ) -> bool {
        if let Some(value) = memo.get(&(pattern_index, text_index)) {
            return *value;
        }
        let result = if pattern_index == pattern.len() {
            text_index == text.len()
        } else if pattern[pattern_index] == '*' {
            let double = pattern.get(pattern_index + 1) == Some(&'*');
            let next = if double {
                pattern_index + 2
            } else {
                pattern_index + 1
            };
            let skip = visit(pattern, text, next, text_index, memo);
            let consume = text_index < text.len()
                && (double || text[text_index] != '/')
                && visit(pattern, text, pattern_index, text_index + 1, memo);
            skip || consume
        } else {
            text_index < text.len()
                && (pattern[pattern_index] == '?' || pattern[pattern_index] == text[text_index])
                && visit(pattern, text, pattern_index + 1, text_index + 1, memo)
        };
        memo.insert((pattern_index, text_index), result);
        result
    }
    visit(&pattern, &text, 0, 0, &mut memo)
}

fn parse_globs(value: &str) -> Vec<String> {
    value
        .split([';', ','])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn split_globs(value: &str) -> Vec<String> {
    parse_globs(value)
}

fn is_skipped_path(path: &Path) -> bool {
    let value = path.to_string_lossy().to_lowercase();
    value.contains("\\$recycle.bin")
        || value.contains("\\system volume information")
        || value.contains("\\windows\\winsxs")
        || value.contains("\\windows\\system32")
}

fn is_current(generation: &AtomicU64, wanted: u64) -> bool {
    generation.load(Ordering::Acquire) == wanted
}

fn file_stamp(path: &Path) -> Option<SearchStamp> {
    fs::metadata(path)
        .ok()
        .map(|metadata| file_stamp_from_metadata(&metadata))
}

fn file_stamp_from_metadata(metadata: &fs::Metadata) -> SearchStamp {
    SearchStamp {
        modified_ms: metadata.modified().ok().map(|time| {
            time.duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64
        }),
        len: metadata.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Encoding;
    use std::time::SystemTime;

    fn test_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "nib-file-search-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn utf16_bom_is_not_treated_as_binary() {
        assert!(!looks_binary(&[0xFF, 0xFE, b'a', 0, b'b', 0]));
        assert!(!looks_binary(&[0xFE, 0xFF, 0, b'a', 0, b'b']));
        assert!(looks_binary(&[b'a', 0, b'b', 0]));
    }

    #[test]
    fn invalid_regex_is_rejected_before_traversal() {
        let root = test_dir("invalid-regex");
        let request = SearchRequest {
            generation: 1,
            root: root.clone(),
            query: "(".to_string(),
            options: SearchOptions {
                regex: true,
                ..SearchOptions::default()
            },
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            max_results: 10,
        };
        let (event_tx, event_rx) = mpsc::channel();
        run_search(&request, &event_tx, &AtomicU64::new(1));
        let events: Vec<_> = event_rx.try_iter().collect();
        assert!(matches!(
            events.as_slice(),
            [SearchEvent::Started { .. }, SearchEvent::Error { .. }]
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn line_tables_track_char_and_byte_starts() {
        let (chars, bytes) = line_start_tables("aα\r\nb\n😀c");
        assert_eq!(chars, vec![0, 4, 6]);
        assert_eq!(bytes, vec![0, "aα\r\n".len(), "aα\r\nb\n".len()]);
    }

    #[test]
    fn globbing_supports_includes_excludes_and_double_star() {
        let root = Path::new(r"D:\work");
        assert!(matches_globs(
            Path::new(r"D:\work\src\main.rs"),
            root,
            &["src/**.rs".to_string()],
            &[]
        ));
        assert!(!matches_globs(
            Path::new(r"D:\work\target\main.rs"),
            root,
            &["src/*.rs".to_string()],
            &[]
        ));
        assert!(matches_globs(
            Path::new(r"D:\work\src\main.rs"),
            root,
            &["*.rs".to_string()],
            &[]
        ));
        assert!(!matches_globs(
            Path::new(r"D:\work\src\main.rs"),
            root,
            &["*.rs".to_string()],
            &["src/**".to_string()]
        ));
        assert!(glob_match("a/?/c*", "a/b/cdef"));
    }

    #[test]
    fn searches_mixed_encodings_and_line_endings() {
        let root = test_dir("mixed");
        fs::write(root.join("utf8.txt"), "hello\r\nWorld\r\n").unwrap();
        let gbk = crate::document::encode_text(
            "你好\n世界\n",
            Encoding::WindowsAnsi,
            LineEnding::Lf,
            false,
        )
        .unwrap();
        fs::write(root.join("gbk.txt"), gbk).unwrap();
        fs::write(root.join("binary.bin"), [0, 1, 2, 3, 4]).unwrap();
        let request = SearchRequest {
            generation: 1,
            root: root.clone(),
            query: "hello|世界".to_string(),
            options: SearchOptions {
                regex: true,
                ..SearchOptions::default()
            },
            include_globs: vec!["*.txt".to_string()],
            exclude_globs: Vec::new(),
            max_results: 100,
        };
        let (event_tx, event_rx) = mpsc::channel();
        let generation = AtomicU64::new(1);
        run_search(&request, &event_tx, &generation);
        let events: Vec<_> = event_rx.try_iter().collect();
        assert!(events
            .iter()
            .any(|event| matches!(event, SearchEvent::Match { found, .. } if found.line == 1)));
        assert!(events
            .iter()
            .any(|event| matches!(event, SearchEvent::Match { found, .. } if found.line == 2)));
        assert!(events
            .iter()
            .any(|event| matches!(event, SearchEvent::Done { .. })));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelled_search_stops_before_results() {
        let root = test_dir("cancel");
        fs::write(root.join("a.txt"), "hit").unwrap();
        let request = SearchRequest {
            generation: 7,
            root: root.clone(),
            query: "hit".to_string(),
            options: SearchOptions::default(),
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            max_results: 100,
        };
        let (event_tx, event_rx) = mpsc::channel();
        let generation = AtomicU64::new(8);
        run_search(&request, &event_tx, &generation);
        let events: Vec<_> = event_rx.try_iter().collect();
        assert!(events
            .iter()
            .any(|event| matches!(event, SearchEvent::Cancelled { .. })));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn replace_rejects_external_changes_and_keeps_original() {
        let root = test_dir("replace");
        let path = root.join("a.txt");
        fs::write(&path, "old").unwrap();
        let mut files = HashMap::new();
        files.insert(path.clone(), file_stamp(&path).unwrap());
        fs::write(&path, "changed").unwrap();
        let request = ReplaceRequest {
            generation: 1,
            query: "old".to_string(),
            options: SearchOptions::default(),
            replacement: "new".to_string(),
            files,
        };
        let (event_tx, event_rx) = mpsc::channel();
        let generation = AtomicU64::new(1);
        run_replace(&request, &event_tx, &generation);
        assert_eq!(fs::read_to_string(&path).unwrap(), "changed");
        let events: Vec<_> = event_rx.try_iter().collect();
        assert!(events.iter().any(
            |event| matches!(event, SearchEvent::ReplaceFailed { error, .. } if error.contains("外部修改"))
        ));
        fs::remove_dir_all(root).unwrap();
    }
}
