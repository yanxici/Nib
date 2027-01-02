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
    pub auto_check_updates: bool,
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
            auto_check_updates: true,
            shortcuts: BTreeMap::new(),
        }
    }
}

impl NibSettings {
    pub fn clamp(&mut self) {
        let defaults = Self::default();
        if !self.editor_font_size.is_finite() {
            self.editor_font_size = defaults.editor_font_size;
        }
        if !self.reading_font_size.is_finite() {
            self.reading_font_size = defaults.reading_font_size;
        }
        if !self.reading_max_width.is_finite() {
            self.reading_max_width = defaults.reading_max_width;
        }
        if !self.sidebar_width.is_finite() {
            self.sidebar_width = defaults.sidebar_width;
        }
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
        Self::load_from_path(&path)
    }

    fn load_from_path(path: &Path) -> Self {
        let mut parsed: Self = load_json_with_backup(path);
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

pub fn is_portable_install_dir(dir: &Path) -> bool {
    dir.join("NibData").is_dir() || dir.join("portable.ini").is_file()
}

pub fn data_dir() -> Option<PathBuf> {
    static DATA_DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DATA_DIR.get_or_init(resolve_data_dir).clone()
}

fn resolve_data_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
        && is_portable_install_dir(parent)
    {
        return Some(parent.join("NibData"));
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

pub(crate) fn load_json_with_backup<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    let Ok(raw) = fs::read_to_string(path) else {
        return T::default();
    };
    match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(err) => {
            eprintln!("nib: corrupt JSON in {}: {err}", path.display());
            if let Some(name) = path.file_name() {
                let backup = path.with_file_name(format!("{}.corrupt", name.to_string_lossy()));
                if let Ok(mut file) = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&backup)
                {
                    let _ = std::io::Write::write_all(&mut file, raw.as_bytes());
                }
            }
            T::default()
        }
    }
}

pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    crate::document::write_bytes_atomic(path, &bytes, "json-tmp")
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
        assert!(s.auto_check_updates);
    }

    #[test]
    fn legacy_settings_default_to_empty_shortcuts_and_auto_check_enabled() {
        let settings: NibSettings = serde_json::from_str(r#"{"locale":"en-US"}"#).unwrap();
        assert_eq!(settings.locale, "en-US");
        assert!(settings.shortcuts.is_empty());
        assert!(settings.auto_check_updates);

        let disabled: NibSettings =
            serde_json::from_str(r#"{"auto_check_updates":false}"#).unwrap();
        assert!(!disabled.auto_check_updates);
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
        assert_eq!(
            serde_json::from_str::<NibSettings>(&json).unwrap(),
            settings
        );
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

    #[test]
    fn clamp_guards_nan_and_infinity() {
        let mut s = NibSettings {
            editor_font_size: f32::NAN,
            reading_font_size: f32::INFINITY,
            reading_max_width: f32::NEG_INFINITY,
            sidebar_width: f32::NAN,
            ..Default::default()
        };
        s.clamp();
        let def = NibSettings::default();
        assert_eq!(s.editor_font_size, def.editor_font_size);
        assert_eq!(s.reading_font_size, def.reading_font_size);
        assert_eq!(s.reading_max_width, def.reading_max_width);
        assert_eq!(s.sidebar_width, def.sidebar_width);
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("null"));
    }

    #[test]
    fn write_json_atomic_concurrent_and_self_named_tmp() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nib_settings_test_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());

        let s1 = NibSettings {
            locale: "en-US".into(),
            ..Default::default()
        };
        let s2 = NibSettings {
            locale: "zh-CN".into(),
            ..Default::default()
        };
        let p1 = dir.join("config.json");
        let p2 = dir.join("config.yaml");

        let h1 = std::thread::spawn({
            let p1 = p1.clone();
            move || {
                for _ in 0..25 {
                    write_json_atomic(&p1, &s1).unwrap();
                }
            }
        });
        let h2 = std::thread::spawn({
            let p2 = p2.clone();
            move || {
                for _ in 0..25 {
                    write_json_atomic(&p2, &s2).unwrap();
                }
            }
        });
        h1.join().unwrap();
        h2.join().unwrap();

        let loaded1: NibSettings = serde_json::from_str(&fs::read_to_string(&p1).unwrap()).unwrap();
        let loaded2: NibSettings = serde_json::from_str(&fs::read_to_string(&p2).unwrap()).unwrap();
        assert_eq!(loaded1.locale, "en-US");
        assert_eq!(loaded2.locale, "zh-CN");

        // File literally named `settings.json.tmp` must not self-truncate.
        let self_tmp = dir.join("settings.json.tmp");
        write_json_atomic(&self_tmp, &loaded1).unwrap();
        let loaded3: NibSettings =
            serde_json::from_str(&fs::read_to_string(&self_tmp).unwrap()).unwrap();
        assert_eq!(loaded3.locale, "en-US");
    }

    #[test]
    fn corrupt_settings_json_backs_up_once_without_overwriting_existing_backup() {
        let dir = std::env::temp_dir().join(format!("nib_settings_corrupt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let backup = dir.join("settings.json.corrupt");
        fs::write(&path, "{bad json").unwrap();
        assert_eq!(NibSettings::load_from_path(&path), NibSettings::default());
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{bad json");

        fs::write(&path, "{other bad").unwrap();
        assert_eq!(NibSettings::load_from_path(&path), NibSettings::default());
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{bad json");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn portable_detection_accepts_nibdata_dir_or_portable_ini() {
        let base =
            std::env::temp_dir().join(format!("nib_settings_portable_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        assert!(!is_portable_install_dir(&base));
        fs::write(base.join("portable.ini"), "portable=1\n").unwrap();
        assert!(is_portable_install_dir(&base));
        let _ = fs::remove_dir_all(&base);
    }
}
