use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::settings::{data_dir, load_json_with_backup, write_json_atomic};

const RECENT_LIMIT: usize = 12;
const OPEN_FILES_LIMIT: usize = 128;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionState {
    pub workspace_folder: Option<PathBuf>,
    pub open_files: Vec<PathBuf>,
    pub active_index: usize,
    pub recent_files: Vec<PathBuf>,
}

impl SessionState {
    pub fn load() -> Self {
        let Some(path) = session_path() else {
            return Self::default();
        };
        Self::load_from_path(&path)
    }

    fn load_from_path(path: &Path) -> Self {
        let mut session: Self = load_json_with_backup(path);
        session.sanitize();
        session
    }

    fn sanitize(&mut self) {
        let mut seen = HashSet::new();
        let orig_active = self.active_index;
        let mut new_active = 0usize;
        let mut deduped = Vec::with_capacity(self.open_files.len().min(OPEN_FILES_LIMIT));
        for (idx, path) in self.open_files.drain(..).enumerate() {
            if seen.insert(path.clone()) {
                if idx <= orig_active {
                    new_active = deduped.len();
                }
                deduped.push(path);
                if deduped.len() >= OPEN_FILES_LIMIT {
                    break;
                }
            }
        }
        self.open_files = deduped;
        self.active_index = if self.open_files.is_empty() {
            0
        } else {
            new_active.min(self.open_files.len() - 1)
        };

        let mut recent_seen = HashSet::new();
        self.recent_files.retain(|p| recent_seen.insert(p.clone()));
        self.recent_files.truncate(RECENT_LIMIT);
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let Some(path) = session_path() else {
            return Ok(());
        };
        write_json_atomic(&path, self)
    }
}

pub fn record_recent(recent: &mut Vec<PathBuf>, path: &Path) {
    recent.retain(|p| p != path);
    recent.insert(0, path.to_path_buf());
    recent.truncate(RECENT_LIMIT);
}

fn session_path() -> Option<PathBuf> {
    Some(data_dir()?.join("session.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn corrupt_session_backs_up_and_sanitize_dedups_and_clamps() {
        let dir = std::env::temp_dir().join(format!("nib_session_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.json");
        fs::write(&path, "not-json").unwrap();
        let loaded = SessionState::load_from_path(&path);
        assert!(loaded.open_files.is_empty());
        assert_eq!(loaded.active_index, 0);
        assert_eq!(
            fs::read_to_string(dir.join("session.json.corrupt")).unwrap(),
            "not-json"
        );

        let mut s = SessionState {
            workspace_folder: None,
            open_files: vec![
                PathBuf::from("a.md"),
                PathBuf::from("b.md"),
                PathBuf::from("a.md"),
                PathBuf::from("c.md"),
            ],
            active_index: 99,
            recent_files: (0..20)
                .map(|i| PathBuf::from(format!("r{}.md", i % 15)))
                .collect(),
        };
        s.sanitize();
        assert_eq!(
            s.open_files,
            vec![
                PathBuf::from("a.md"),
                PathBuf::from("b.md"),
                PathBuf::from("c.md")
            ]
        );
        assert_eq!(s.active_index, 2);
        assert_eq!(s.recent_files.len(), RECENT_LIMIT);

        let mut s2 = SessionState {
            open_files: (0..200)
                .map(|i| PathBuf::from(format!("f{i}.md")))
                .collect(),
            active_index: 150,
            ..Default::default()
        };
        s2.sanitize();
        assert_eq!(s2.open_files.len(), OPEN_FILES_LIMIT);
        assert_eq!(s2.active_index, OPEN_FILES_LIMIT - 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
