use std::fs;
use std::path::{Path, PathBuf};

use crate::document::is_markdown_path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_markdown: bool,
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
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name == ".git" {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let is_dir = meta.is_dir();
        if is_dir && SKIP_DIRS.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
            continue;
        }
        out.push(FileEntry {
            is_markdown: !is_dir && is_markdown_path(Some(&path)),
            name,
            path,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
        });
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

pub fn search_folder(root: &Path, query: &str, max_hits: usize) -> Vec<SearchHit> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() || max_hits == 0 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    search_recursive(root, &needle, max_hits, 0, &mut hits);
    hits
}

fn search_recursive(
    dir: &Path,
    needle: &str,
    max_hits: usize,
    depth: usize,
    hits: &mut Vec<SearchHit>,
) {
    if depth > 6 || hits.len() >= max_hits {
        return;
    }
    for entry in list_directory(dir) {
        if hits.len() >= max_hits {
            break;
        }
        if entry.is_dir {
            search_recursive(&entry.path, needle, max_hits, depth + 1, hits);
        } else if entry.size <= 2 * 1024 * 1024 {
            let Ok(text) = fs::read_to_string(&entry.path) else {
                continue;
            };
            for (idx, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(needle) {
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
