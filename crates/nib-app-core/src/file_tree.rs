use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::document::{decode_bytes, is_markdown_path};
use crate::format::{is_likely_unsupported_path, sniff_bytes};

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
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // Follow symlinks and Windows NTFS directory junctions (reparse points).
        let meta = if ft.is_symlink() || (!ft.is_dir() && !ft.is_file()) {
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
        if is_dir && SKIP_DIRS.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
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
    out.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
    out
}

pub fn search_folder(root: &Path, query: &str, max_hits: usize) -> Vec<SearchHit> {
    search_folder_cancellable(root, query, max_hits, &AtomicBool::new(false))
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
    let mut visited = HashSet::new();
    if let Ok(canon) = fs::canonicalize(root) {
        visited.insert(canon);
    }
    let mut hits = Vec::new();
    search_recursive(root, &needle, max_hits, 0, &mut visited, &mut hits, cancel);
    hits
}

fn search_recursive(
    dir: &Path,
    needle: &str,
    max_hits: usize,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    hits: &mut Vec<SearchHit>,
    cancel: &AtomicBool,
) {
    if depth > 6 || hits.len() >= max_hits || cancel.load(Ordering::Relaxed) {
        return;
    }
    let needle_is_ascii = needle.is_ascii();
    let needle_bytes = needle.as_bytes();
    for entry in list_directory_cancellable(dir, cancel) {
        if hits.len() >= max_hits || cancel.load(Ordering::Relaxed) {
            break;
        }
        if entry.is_dir {
            let Ok(canon) = fs::canonicalize(&entry.path) else {
                continue;
            };
            if !visited.insert(canon) {
                continue;
            }
            search_recursive(
                &entry.path,
                needle,
                max_hits,
                depth + 1,
                visited,
                hits,
                cancel,
            );
        } else if !entry.is_unsupported && entry.size <= 2 * 1024 * 1024 {
            let Ok(raw) = fs::read(&entry.path) else {
                continue;
            };
            if sniff_bytes(&entry.path, &raw, raw.len() as u64).is_some() {
                continue;
            }
            let (text, _) = decode_bytes(&raw);
            for (idx, line) in text.lines().enumerate() {
                if idx.is_multiple_of(256) && cancel.load(Ordering::Relaxed) {
                    return;
                }
                let matched = if needle_is_ascii && line.is_ascii() {
                    line.len() >= needle_bytes.len()
                        && line
                            .as_bytes()
                            .windows(needle_bytes.len())
                            .any(|w| w.eq_ignore_ascii_case(needle_bytes))
                } else {
                    line.to_lowercase().contains(needle)
                };
                if matched {
                    let trimmed = line.trim();
                    let preview: String = trimmed.chars().take(120).collect();
                    hits.push(SearchHit {
                        path: entry.path.clone(),
                        file_name: entry.name.clone(),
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
}
