use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::settings::{data_dir, write_json_atomic};

const RECENT_LIMIT: usize = 12;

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
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut session: Self = serde_json::from_str(&raw).unwrap_or_default();
        session.recent_files.truncate(RECENT_LIMIT);
        session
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
