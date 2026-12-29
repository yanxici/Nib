use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionMode {
    #[default]
    System,
    Allow,
    Reduce,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextRendering {
    #[default]
    Grayscale,
    Subpixel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    /// Typora-inspired block live preview (active block edits inline, rest rendered).
    #[default]
    Live,
    /// Side-by-side Markdown source + synchronized live preview.
    Split,
    /// Pure rendered Markdown reading mode with full selection & task checkboxes.
    Read,
    /// Plain text / source code editor with line numbers and syntax highlighting.
    Source,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NibSettings {
    pub locale: String,
    pub dark: bool,
    pub color_theme: String,
    pub glass_enabled: bool,
    pub glass_editor_frame: bool,
    pub motion_mode: MotionMode,
    pub text_rendering: TextRendering,
    pub ui_font_family: String,
    pub mono_font_family: String,
    pub editor_font_size: f32,
    pub reading_font_size: f32,
    pub reading_max_width: f32,
    pub sidebar_width: f32,
    pub sidebar_open: bool,
    pub default_md_mode: ViewMode,
    pub word_wrap: bool,
    pub show_line_numbers: bool,
    pub auto_save: bool,
    /// User overrides keyed by stable action code.
    pub shortcuts: BTreeMap<String, String>,
}

impl Default for NibSettings {
    fn default() -> Self {
        Self {
            locale: "zh-CN".into(),
            dark: true,
            color_theme: "vscode".into(),
            glass_enabled: true,
            glass_editor_frame: true,
            motion_mode: MotionMode::System,
            text_rendering: TextRendering::Grayscale,
            ui_font_family: String::new(),
            mono_font_family: "JetBrains Mono".into(),
            editor_font_size: 13.5,
            reading_font_size: 15.0,
            reading_max_width: 780.0,
            sidebar_width: 264.0,
            sidebar_open: true,
            default_md_mode: ViewMode::Live,
            word_wrap: true,
            show_line_numbers: true,
            auto_save: false,
            shortcuts: BTreeMap::new(),
        }
    }
}

impl NibSettings {
    pub fn clamp(&mut self) {
        self.editor_font_size = self.editor_font_size.clamp(11.0, 26.0);
        self.reading_font_size = self.reading_font_size.clamp(12.0, 24.0);
        self.reading_max_width = self.reading_max_width.clamp(580.0, 1200.0);
        self.sidebar_width = self.sidebar_width.clamp(200.0, 480.0);
        if self.locale != "en-US" {
            self.locale = "zh-CN".into();
        }
    }

    pub fn load() -> Self {
        let Some(path) = settings_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut parsed: Self = serde_json::from_str(&raw).unwrap_or_default();
        parsed.clamp();
        parsed
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let Some(path) = settings_path() else {
            return Ok(());
        };
        write_json_atomic(&path, self)
    }
}

pub fn data_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let portable = parent.join("NibData");
        if portable.is_dir() {
            return Some(portable);
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return Some(PathBuf::from(appdata).join("Nib-v2"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(PathBuf::from(home).join(".config").join("nib-v2"));
    }
    None
}

fn settings_path() -> Option<PathBuf> {
    Some(data_dir()?.join("settings.json"))
}

pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut file = fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut file, &bytes)?;
        let _ = file.sync_all();
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        fs::write(path, &bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_chinese_emerald_glass_live_mode() {
        let s = NibSettings::default();
        assert_eq!(s.locale, "zh-CN");
        assert_eq!(s.color_theme, "vscode");
        assert!(s.glass_enabled);
        assert_eq!(s.default_md_mode, ViewMode::Live);
    }

    #[test]
    fn legacy_settings_default_to_empty_shortcuts() {
        let settings: NibSettings = serde_json::from_str(r#"{"locale":"en-US"}"#).unwrap();
        assert_eq!(settings.locale, "en-US");
        assert!(settings.shortcuts.is_empty());
    }

    #[test]
    fn shortcut_overrides_round_trip() {
        let settings = NibSettings {
            shortcuts: BTreeMap::from([
                ("save".into(), "Alt+Left".into()),
                ("openFile".into(), "Ctrl++".into()),
            ]),
            ..Default::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<NibSettings>(&json).unwrap(), settings);
    }

    #[test]
    fn clamp_bounds_numeric_fields() {
        let mut s = NibSettings {
            editor_font_size: 2.0,
            reading_font_size: 99.0,
            reading_max_width: 100.0,
            sidebar_width: 999.0,
            locale: "unknown".into(),
            ..Default::default()
        };
        s.clamp();
        assert_eq!(s.editor_font_size, 11.0);
        assert_eq!(s.reading_font_size, 24.0);
        assert_eq!(s.reading_max_width, 580.0);
        assert_eq!(s.sidebar_width, 480.0);
        assert_eq!(s.locale, "zh-CN");
    }
}
