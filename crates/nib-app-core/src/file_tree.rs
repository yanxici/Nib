use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::document::{decode_bytes, is_markdown_path};
use crate::format::{SNIFF_BYTES_LEN, is_likely_unsupported_path, sniff_bytes};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_markdown: bool,
    pub is_unsupported: bool,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub path: PathBuf,
    pub file_name: String,
    pub line: usize,
    pub preview: String,
}

const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".idea",
    ".vscode",
    "dist",
    "build",
    "__pycache__",
];

const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn is_skipped_dir_name(name: &std::ffi::OsStr) -> bool {
    let Some(s) = name.to_str() else {
        return false;
    };
    SKIP_DIRS.iter().any(|skip| skip.eq_ignore_ascii_case(s))
}

pub fn list_directory(dir: &Path) -> Vec<FileEntry> {
    list_directory_cancellable(dir, &AtomicBool::new(false))
}

fn list_directory_cancellable(dir: &Path, cancel: &AtomicBool) -> Vec<FileEntry> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let path = entry.path();
        let raw_name = entry.file_name();
        if raw_name
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(".git"))
        {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() && is_skipped_dir_name(&raw_name) {
            continue;
        }
        // Follow symlinks and Windows NTFS directory junctions (reparse points).
        let is_reparse = ft.is_symlink() || (!ft.is_dir() && !ft.is_file());
        let meta = if is_reparse {
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            meta
        } else {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            meta
        };
        let is_dir = meta.is_dir();
        let name = raw_name.to_string_lossy().into_owned();
        if is_dir && is_reparse && SKIP_DIRS.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
            continue;
        }
        out.push(FileEntry {
            is_markdown: !is_dir && is_markdown_path(Some(&path)),
            is_unsupported: !is_dir && is_likely_unsupported_path(&path),
            name,
            path,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
        });
    }
    out.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase(), entry.name.clone()));
    out
}

pub fn search_folder(root: &Path, query: &str, max_hits: usize) -> Vec<SearchHit> {
    search_folder_cancellable(root, query, max_hits, &AtomicBool::new(false))
}

enum SearchMatcher<'a> {
    AsciiCaseInsensitive {
        needle: &'a [u8],
        first_lower: u8,
        first_upper: u8,
    },
    ExactUtf8 {
        finder: Box<memchr::memmem::Finder<'a>>,
    },
    UnicodeCaseInsensitive {
        needle: &'a str,
    },
}

impl<'a> SearchMatcher<'a> {
    fn new(needle: &'a str) -> Self {
        if needle.is_ascii() {
            let bytes = needle.as_bytes();
            let first_lower = bytes[0];
            Self::AsciiCaseInsensitive {
                needle: bytes,
                first_lower,
                first_upper: first_lower.to_ascii_uppercase(),
            }
        } else if !needle
            .chars()
            .any(|c| c.to_uppercase().ne(c.to_lowercase()))
        {
            Self::ExactUtf8 {
                finder: Box::new(memchr::memmem::Finder::new(needle.as_bytes())),
            }
        } else {
            Self::UnicodeCaseInsensitive { needle }
        }
    }

    fn find_next(&self, haystack: &[u8], from: usize) -> Option<usize> {
        match self {
            Self::AsciiCaseInsensitive {
                needle,
                first_lower,
                first_upper,
            } => {
                let mut pos = from;
                while let Some(rel) = memchr::memchr2(*first_lower, *first_upper, &haystack[pos..])
                {
                    let idx = pos + rel;
                    if haystack
                        .get(idx..idx + needle.len())
                        .is_some_and(|w| w.eq_ignore_ascii_case(needle))
                    {
                        return Some(idx);
                    }
                    pos = idx + 1;
                }
                None
            }
            Self::ExactUtf8 { finder } => finder.find(&haystack[from..]).map(|rel| from + rel),
            Self::UnicodeCaseInsensitive { .. } => None,
        }
    }
}

pub fn search_folder_cancellable(
    root: &Path,
    query: &str,
    max_hits: usize,
    cancel: &AtomicBool,
) -> Vec<SearchHit> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() || max_hits == 0 || cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let matcher = SearchMatcher::new(&needle);
    let mut visited = HashSet::new();
    let canon_root = fs::canonicalize(root).ok();
    if let Some(ref canon) = canon_root {
        visited.insert(canon.clone());
    }
    let mut hits = Vec::new();
    let mut raw_scratch = Vec::new();
    search_recursive(
        root,
        canon_root.as_deref(),
        &matcher,
        max_hits,
        0,
        &mut visited,
        &mut hits,
        &mut raw_scratch,
        cancel,
    );
    hits
}

#[allow(clippy::too_many_arguments)]
fn search_recursive(
    dir: &Path,
    canon_dir: Option<&Path>,
    matcher: &SearchMatcher<'_>,
    max_hits: usize,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    hits: &mut Vec<SearchHit>,
    raw_scratch: &mut Vec<u8>,
    cancel: &AtomicBool,
) {
    if depth > 6 || hits.len() >= max_hits || cancel.load(Ordering::Relaxed) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut prefix = [0u8; SNIFF_BYTES_LEN];
    for entry in entries.flatten() {
        if hits.len() >= max_hits || cancel.load(Ordering::Relaxed) {
            break;
        }
        let raw_name = entry.file_name();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // Skip excluded directories before calling metadata() or canonicalize().
        if ft.is_dir() && is_skipped_dir_name(&raw_name) {
            continue;
        }
        let path = entry.path();
        let is_reparse = ft.is_symlink() || (!ft.is_dir() && !ft.is_file());
        if is_reparse {
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if is_skipped_dir_name(&raw_name) {
                    continue;
                }
                let Ok(canon) = fs::canonicalize(&path) else {
                    continue;
                };
                if !visited.insert(canon.clone()) {
                    continue;
                }
                search_recursive(
                    &path,
                    Some(&canon),
                    matcher,
                    max_hits,
                    depth + 1,
                    visited,
                    hits,
                    raw_scratch,
                    cancel,
                );
                continue;
            }
            if is_likely_unsupported_path(&path) || meta.len() > MAX_SEARCH_FILE_BYTES {
                continue;
            }
            search_file(
                &path,
                &raw_name,
                meta.len(),
                &mut prefix,
                raw_scratch,
                matcher,
                max_hits,
                hits,
                cancel,
            );
        } else if ft.is_dir() {
            let child_canon = canon_dir
                .map(|cd| cd.join(&raw_name))
                .or_else(|| fs::canonicalize(&path).ok());
            if let Some(ref canon) = child_canon
                && !visited.insert(canon.clone())
            {
                continue;
            }
            search_recursive(
                &path,
                child_canon.as_deref(),
                matcher,
                max_hits,
                depth + 1,
                visited,
                hits,
                raw_scratch,
                cancel,
            );
        } else if ft.is_file() && !is_likely_unsupported_path(&path) {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let len = meta.len();
            if len > MAX_SEARCH_FILE_BYTES {
                continue;
            }
            search_file(
                &path,
                &raw_name,
                len,
                &mut prefix,
                raw_scratch,
                matcher,
                max_hits,
                hits,
                cancel,
            );
        }
    }
}

fn has_lone_cr(bytes: &[u8]) -> bool {
    let mut pos = 0;
    while let Some(rel) = memchr::memchr(b'\r', &bytes[pos..]) {
        let idx = pos + rel;
        if bytes.get(idx + 1) != Some(&b'\n') {
            return true;
        }
        pos = idx + 2;
    }
    false
}

fn normalize_line_endings_to_lf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut last = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push_str(&text[last..i]);
            out.push('\n');
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            last = i + 1;
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

#[allow(clippy::too_many_arguments)]
fn search_file(
    path: &Path,
    raw_name: &std::ffi::OsStr,
    file_len: u64,
    prefix: &mut [u8; SNIFF_BYTES_LEN],
    raw: &mut Vec<u8>,
    matcher: &SearchMatcher<'_>,
    max_hits: usize,
    hits: &mut Vec<SearchHit>,
    cancel: &AtomicBool,
) {
    let Ok(mut file) = File::open(path) else {
        return;
    };
    let mut pre_len = 0usize;
    while pre_len < prefix.len() {
        match file.read(&mut prefix[pre_len..]) {
            Ok(0) => break,
            Ok(n) => pre_len += n,
            Err(_) => return,
        }
    }
    let sniff_len = file_len.max(pre_len as u64);
    if sniff_bytes(path, &prefix[..pre_len], sniff_len).is_some() {
        return;
    }
    raw.clear();
    let want_cap = (file_len as usize)
        .max(pre_len)
        .min(MAX_SEARCH_FILE_BYTES as usize);
    if raw.capacity() < want_cap {
        raw.reserve(want_cap - raw.capacity());
    }
    raw.extend_from_slice(&prefix[..pre_len]);
    if pre_len == prefix.len() {
        let remaining_cap = MAX_SEARCH_FILE_BYTES.saturating_sub(pre_len as u64);
        if file.take(remaining_cap).read_to_end(raw).is_err() {
            return;
        }
        let is_utf16 = raw.starts_with(b"\xff\xfe")
            || raw.starts_with(b"\xfe\xff")
            || crate::document::detect_bomless_utf16(
                &raw[..raw.len().min(SNIFF_BYTES_LEN)],
                raw.len() > SNIFF_BYTES_LEN,
            )
            .is_some();
        if !is_utf16 && memchr::memchr(0, &raw[pre_len..]).is_some() {
            return;
        }
    }
    let decoded_owned;
    let raw_text = if memchr::memchr(0, raw).is_none()
        && let Ok(s) = std::str::from_utf8(raw)
    {
        s.strip_prefix('\u{feff}').unwrap_or(s)
    } else {
        decoded_owned = decode_bytes(raw).0;
        decoded_owned.as_str()
    };
    let normalized_owned;
    let text = if has_lone_cr(raw_text.as_bytes()) {
        normalized_owned = normalize_line_endings_to_lf(raw_text);
        normalized_owned.as_str()
    } else {
        raw_text
    };

    let mut file_name_cache: Option<String> = None;
    match matcher {
        SearchMatcher::AsciiCaseInsensitive { .. } | SearchMatcher::ExactUtf8 { .. } => {
            let bytes = text.as_bytes();
            let mut cur_line_no = 1usize;
            let mut cur_line_start = 0usize;
            let mut search_from = 0usize;
            let mut checks = 0usize;
            while search_from < bytes.len() {
                checks += 1;
                if checks.is_multiple_of(256) && cancel.load(Ordering::Relaxed) {
                    return;
                }
                let Some(pos) = matcher.find_next(bytes, search_from) else {
                    break;
                };
                let line_start = memchr::memrchr(b'\n', &bytes[cur_line_start..pos])
                    .map_or(cur_line_start, |rel| cur_line_start + rel + 1);
                cur_line_no +=
                    memchr::memchr_iter(b'\n', &bytes[cur_line_start..line_start]).count();
                cur_line_start = line_start;
                let raw_line_end =
                    memchr::memchr(b'\n', &bytes[pos..]).map_or(bytes.len(), |rel| pos + rel);
                let line_end = if raw_line_end > line_start && bytes[raw_line_end - 1] == b'\r' {
                    raw_line_end - 1
                } else {
                    raw_line_end
                };
                let preview: String = text[line_start..line_end]
                    .trim()
                    .chars()
                    .take(120)
                    .collect();
                let file_name = file_name_cache
                    .get_or_insert_with(|| raw_name.to_string_lossy().into_owned())
                    .clone();
                hits.push(SearchHit {
                    path: path.to_path_buf(),
                    file_name,
                    line: cur_line_no,
                    preview,
                });
                if hits.len() >= max_hits {
                    break;
                }
                search_from = raw_line_end.saturating_add(1);
            }
        }
        SearchMatcher::UnicodeCaseInsensitive { needle } => {
            for (idx, line) in text.lines().enumerate() {
                if idx.is_multiple_of(256) && cancel.load(Ordering::Relaxed) {
                    return;
                }
                if line.to_lowercase().contains(needle) {
                    let preview: String = line.trim().chars().take(120).collect();
                    let file_name = file_name_cache
                        .get_or_insert_with(|| raw_name.to_string_lossy().into_owned())
                        .clone();
                    hits.push(SearchHit {
                        path: path.to_path_buf(),
                        file_name,
                        line: idx + 1,
                        preview,
                    });
                    if hits.len() >= max_hits {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Encoding, LineEnding, encode_bytes};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("nib_tree_{prefix}_{}_{n}", std::process::id()));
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
    fn search_skips_known_formats_and_binary_content() {
        let dir = TempDir::new("binary_search");
        for (name, bytes) in [
            ("fake.WPS", b"needle".as_slice()),
            ("unknown.dat", b"needle\0data"),
            ("packed", b"PK\x03\x04needle"),
            ("text.svg", b"<svg>needle</svg>"),
        ] {
            fs::write(dir.path().join(name), bytes).unwrap();
        }
        let hits = search_folder(dir.path(), "needle", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].file_name, "text.svg");
    }

    #[test]
    fn search_folder_decodes_gb18030_and_utf16() {
        let dir = TempDir::new("encodings");
        let gb_path = dir.path().join("notes_gb.md");
        let u16_path = dir.path().join("notes_u16.txt");
        fs::write(
            &gb_path,
            encode_bytes(
                "第一行\n查找关键词 NeedleGB\n",
                Encoding::Gb18030,
                LineEnding::Lf,
            ),
        )
        .unwrap();
        fs::write(
            &u16_path,
            encode_bytes("alpha\nNeedleU16\n", Encoding::Utf16Le, LineEnding::Lf),
        )
        .unwrap();

        let hits_gb = search_folder(dir.path(), "needlegb", 10);
        assert_eq!(hits_gb.len(), 1);
        assert_eq!(hits_gb[0].line, 2);

        let hits_u16 = search_folder(dir.path(), "needleu16", 10);
        assert_eq!(hits_u16.len(), 1);
        assert_eq!(hits_u16[0].line, 2);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn list_directory_and_search_handle_ntfs_junctions_and_cycles() {
        use std::process::Command;

        let dir = TempDir::new("junction");
        let real_sub = dir.path().join("real_sub");
        fs::create_dir_all(&real_sub).unwrap();
        fs::write(real_sub.join("target.md"), "unique_junction_token\n").unwrap();

        // Junction inside root -> real_sub
        let j_sub = dir.path().join("j_sub");
        let st1 = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &j_sub.to_string_lossy(),
                &real_sub.to_string_lossy(),
            ])
            .output()
            .unwrap();
        assert!(st1.status.success(), "mklink /J failed: {:?}", st1);

        // Cycle junction inside real_sub -> root
        let j_loop = real_sub.join("loop_to_root");
        let st2 = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &j_loop.to_string_lossy(),
                &dir.path().to_string_lossy(),
            ])
            .output()
            .unwrap();
        assert!(st2.status.success(), "mklink /J loop failed: {:?}", st2);

        // Broken junction -> nonexistent dir (must be skipped cleanly)
        let missing = dir.path().join("deleted_target");
        fs::create_dir_all(&missing).unwrap();
        let j_broken = dir.path().join("j_broken");
        let st3 = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &j_broken.to_string_lossy(),
                &missing.to_string_lossy(),
            ])
            .output()
            .unwrap();
        assert!(st3.status.success());
        fs::remove_dir(&missing).unwrap();

        let entries = list_directory(dir.path());
        let j_entry = entries.iter().find(|e| e.name == "j_sub").unwrap();
        assert!(j_entry.is_dir);
        assert_eq!(j_entry.size, 0);
        assert!(entries.iter().all(|e| e.name != "j_broken"));

        // Must terminate without cycle blowup and find target.md once.
        let hits = search_folder(dir.path(), "unique_junction_token", 50);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].file_name, "target.md");
    }

    #[test]
    fn search_skips_late_nul_binary_and_counts_lone_cr_lines() {
        let dir = TempDir::new("late_nul_and_cr");
        let mut late_bin = vec![b'a'; SNIFF_BYTES_LEN + 100];
        late_bin.extend_from_slice(b"late_needle\0binary");
        fs::write(dir.path().join("late.dat"), late_bin).unwrap();
        fs::write(dir.path().join("mac.txt"), "one\rtwo\rthree late_needle\r").unwrap();
        fs::write(dir.path().join("uni.txt"), "one\rtwo\rÉ late_needle\r").unwrap();

        let hits_ascii = search_folder(dir.path(), "late_needle", 10);
        assert_eq!(hits_ascii.len(), 2);
        assert!(hits_ascii.iter().all(|h| h.line == 3));

        let hits_uni = search_folder(dir.path(), "é late_needle", 10);
        assert_eq!(hits_uni.len(), 1);
        assert_eq!(hits_uni[0].line, 3);
    }

    #[test]
    fn list_directory_skips_git_case_insensitively_and_sorts_deterministically() {
        let dir = TempDir::new("git_and_sort");
        fs::write(dir.path().join(".GIT"), "gitdir: ../foo").unwrap();
        fs::write(dir.path().join("a.txt"), "a").unwrap();
        fs::write(dir.path().join("b.txt"), "b").unwrap();
        let entries = list_directory(dir.path());
        assert!(entries.iter().all(|e| !e.name.eq_ignore_ascii_case(".git")));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "a.txt");
        assert_eq!(entries[1].name, "b.txt");
    }
}
