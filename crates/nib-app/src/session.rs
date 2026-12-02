use std::fs;
use std::path::{Path, PathBuf};

const SESSION_VERSION: u32 = 1;
const RECENT_LIMIT: usize = 8;

#[derive(Default)]
pub struct Session {
    pub files: Vec<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub active: usize,
    pub workspace: Option<PathBuf>,
}

impl Session {
    pub fn load() -> Self {
        let Some(path) = storage_path() else {
            return Self::default();
        };
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_toml(&text)
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = storage_path() else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建会话目录失败: {error}"))?;
        }
        fs::write(path, self.to_toml()).map_err(|error| format!("写入会话失败: {error}"))
    }

    fn from_toml(text: &str) -> Self {
        let mut session = Self::default();
        let mut version = 0;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "version" => version = value.parse().unwrap_or(0),
                "active" => session.active = value.parse().unwrap_or(0),
                "files" => {
                    session.files = parse_string_array(value)
                        .into_iter()
                        .map(PathBuf::from)
                        .collect()
                }
                "recent" => {
                    session.recent = parse_string_array(value)
                        .into_iter()
                        .map(PathBuf::from)
                        .collect()
                }
                "workspace" => {
                    session.workspace = parse_string_array(value)
                        .into_iter()
                        .next()
                        .map(PathBuf::from)
                }
                _ => {}
            }
        }
        if version != SESSION_VERSION {
            return Self::default();
        }
        session.recent.truncate(RECENT_LIMIT);
        session
    }

    fn to_toml(&self) -> String {
        format!(
            "version = {SESSION_VERSION}\nactive = {}\nfiles = {}\nrecent = {}\nworkspace = {}\n",
            self.active,
            format_string_array(&self.files),
            format_string_array(&self.recent),
            format_string_array(&self.workspace.iter().cloned().collect::<Vec<PathBuf>>())
        )
    }
}

pub fn record_recent(recent: &mut Vec<PathBuf>, path: &Path) {
    recent.retain(|item| item != path);
    recent.insert(0, path.to_path_buf());
    recent.truncate(RECENT_LIMIT);
}

fn storage_path() -> Option<PathBuf> {
    if let Some(base) = portable_base() {
        return Some(base.join("session.toml"));
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))?;
    Some(base.join("Nib").join("session.toml"))
}

fn portable_base() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let directory = exe.parent()?;
    directory
        .join("portable.ini")
        .is_file()
        .then(|| directory.join("NibData"))
}

fn format_string_array(paths: &[PathBuf]) -> String {
    let items = paths
        .iter()
        .map(|path| format!("\"{}\"", escape(&path.to_string_lossy())))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{items}]")
}

fn escape(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            _ => output.push(character),
        }
    }
    output
}

fn parse_string_array(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '"' {
            continue;
        }
        let mut item = String::new();
        while let Some(character) = chars.next() {
            match character {
                '"' => break,
                '\\' => match chars.next() {
                    Some('\\') => item.push('\\'),
                    Some('"') => item.push('"'),
                    Some('n') => item.push('\n'),
                    Some('r') => item.push('\r'),
                    Some('t') => item.push('\t'),
                    Some(other) => item.push(other),
                    None => break,
                },
                _ => item.push(character),
            }
        }
        items.push(item);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_paths_and_recent_order() {
        let session = Session {
            files: vec![
                PathBuf::from(r"D:\work\nib\a.txt"),
                PathBuf::from("D:\\work\\quote\\\"b\".txt"),
            ],
            recent: vec![PathBuf::from(r"D:\work\nib\a.txt")],
            active: 1,
            workspace: Some(PathBuf::from(r"D:\work\nib")),
        };
        let text = session.to_toml();
        let parsed = Session::from_toml(&text);
        assert_eq!(parsed.files, session.files);
        assert_eq!(parsed.recent, session.recent);
        assert_eq!(parsed.active, 1);
        assert_eq!(parsed.workspace, session.workspace);
    }

    #[test]
    fn recent_list_deduplicates_and_caps() {
        let mut recent = Vec::new();
        for index in 0..10 {
            record_recent(&mut recent, Path::new(&format!("file-{index}.txt")));
        }
        record_recent(&mut recent, Path::new("file-5.txt"));
        assert_eq!(recent.len(), RECENT_LIMIT);
        assert_eq!(recent[0], PathBuf::from("file-5.txt"));
        assert_eq!(
            recent
                .iter()
                .filter(|path| path.as_path() == Path::new("file-5.txt"))
                .count(),
            1
        );
    }
}
