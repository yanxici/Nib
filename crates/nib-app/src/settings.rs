use std::fs;
use std::path::PathBuf;

pub const ACTION_COUNT: usize = 48;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    New,
    Open,
    Save,
    SaveAs,
    Find,
    Replace,
    Goto,
    CommandPalette,
    NextTab,
    PreviousTab,
    CloseTab,
    ToggleTheme,
    Settings,
    CheckUpdate,
    OpenFolder,
    SaveAll,
    FindInFiles,
    CloseAllTabs,
    CloseOtherTabs,
    ReopenClosedTab,
    ToggleWrap,
    ToggleFold,
    CollapseAll,
    ExpandAll,
    ToggleLineComment,
    ToggleBlockComment,
    CopyLine,
    DeleteLine,
    MoveLineUp,
    MoveLineDown,
    SortLinesAsc,
    SortLinesDesc,
    DeduplicateLines,
    TrimTrailingWhitespace,
    ToUpperCase,
    ToLowerCase,
    ToTitleCase,
    JoinLines,
    SplitSelection,
    CompleteWord,
    ToggleIndentMode,
    IncreaseTabWidth,
    DecreaseTabWidth,
    NewWindow,
    SplitRight,
    SplitDown,
    NextPane,
    CloseSplit,
}

impl Action {
    pub const ALL: [Self; ACTION_COUNT] = [
        Self::New,
        Self::Open,
        Self::Save,
        Self::SaveAs,
        Self::Find,
        Self::Replace,
        Self::Goto,
        Self::CommandPalette,
        Self::NextTab,
        Self::PreviousTab,
        Self::CloseTab,
        Self::ToggleTheme,
        Self::Settings,
        Self::CheckUpdate,
        Self::OpenFolder,
        Self::SaveAll,
        Self::FindInFiles,
        Self::CloseAllTabs,
        Self::CloseOtherTabs,
        Self::ReopenClosedTab,
        Self::ToggleWrap,
        Self::ToggleFold,
        Self::CollapseAll,
        Self::ExpandAll,
        Self::ToggleLineComment,
        Self::ToggleBlockComment,
        Self::CopyLine,
        Self::DeleteLine,
        Self::MoveLineUp,
        Self::MoveLineDown,
        Self::SortLinesAsc,
        Self::SortLinesDesc,
        Self::DeduplicateLines,
        Self::TrimTrailingWhitespace,
        Self::ToUpperCase,
        Self::ToLowerCase,
        Self::ToTitleCase,
        Self::JoinLines,
        Self::SplitSelection,
        Self::CompleteWord,
        Self::ToggleIndentMode,
        Self::IncreaseTabWidth,
        Self::DecreaseTabWidth,
        Self::NewWindow,
        Self::SplitRight,
        Self::SplitDown,
        Self::NextPane,
        Self::CloseSplit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::New => "新建文件",
            Self::Open => "打开文件",
            Self::OpenFolder => "打开文件夹",
            Self::Save => "保存",
            Self::SaveAs => "另存为",
            Self::SaveAll => "全部保存",
            Self::Find => "查找",
            Self::FindInFiles => "在文件中查找",
            Self::Replace => "替换",
            Self::Goto => "转到行",
            Self::CommandPalette => "命令面板",
            Self::NextTab => "下一个标签",
            Self::PreviousTab => "上一个标签",
            Self::CloseTab => "关闭标签",
            Self::CloseAllTabs => "关闭全部标签",
            Self::CloseOtherTabs => "关闭其他标签",
            Self::ReopenClosedTab => "重新打开关闭的标签",
            Self::ToggleWrap => "切换软换行",
            Self::ToggleFold => "折叠/展开光标处",
            Self::CollapseAll => "折叠全部",
            Self::ExpandAll => "展开全部",
            Self::ToggleLineComment => "切换行注释",
            Self::ToggleBlockComment => "切换块注释",
            Self::CopyLine => "复制行",
            Self::DeleteLine => "删除行",
            Self::MoveLineUp => "上移行",
            Self::MoveLineDown => "下移行",
            Self::SortLinesAsc => "行排序（升序）",
            Self::SortLinesDesc => "行排序（降序）",
            Self::DeduplicateLines => "删除重复行",
            Self::TrimTrailingWhitespace => "裁剪行尾空白",
            Self::ToUpperCase => "转为大写",
            Self::ToLowerCase => "转为小写",
            Self::ToTitleCase => "转为标题大小写",
            Self::JoinLines => "合并行",
            Self::SplitSelection => "拆分选择为多光标",
            Self::CompleteWord => "当前文档词补全",
            Self::ToggleIndentMode => "切换空格/Tab 缩进",
            Self::IncreaseTabWidth => "增大 Tab 宽度",
            Self::DecreaseTabWidth => "减小 Tab 宽度",
            Self::NewWindow => "新建窗口",
            Self::SplitRight => "向右分屏",
            Self::SplitDown => "向下分屏",
            Self::NextPane => "切换活动窗格",
            Self::CloseSplit => "关闭分屏",
            Self::ToggleTheme => "切换浅色/暗色",
            Self::Settings => "设置",
            Self::CheckUpdate => "检查更新",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Open => "open",
            Self::OpenFolder => "open_folder",
            Self::Save => "save",
            Self::SaveAs => "save_as",
            Self::SaveAll => "save_all",
            Self::Find => "find",
            Self::FindInFiles => "find_in_files",
            Self::Replace => "replace",
            Self::Goto => "goto",
            Self::CommandPalette => "command_palette",
            Self::NextTab => "next_tab",
            Self::PreviousTab => "previous_tab",
            Self::CloseTab => "close_tab",
            Self::CloseAllTabs => "close_all_tabs",
            Self::CloseOtherTabs => "close_other_tabs",
            Self::ReopenClosedTab => "reopen_closed_tab",
            Self::ToggleWrap => "toggle_wrap",
            Self::ToggleFold => "toggle_fold",
            Self::CollapseAll => "collapse_all",
            Self::ExpandAll => "expand_all",
            Self::ToggleLineComment => "toggle_line_comment",
            Self::ToggleBlockComment => "toggle_block_comment",
            Self::CopyLine => "copy_line",
            Self::DeleteLine => "delete_line",
            Self::MoveLineUp => "move_line_up",
            Self::MoveLineDown => "move_line_down",
            Self::SortLinesAsc => "sort_lines_asc",
            Self::SortLinesDesc => "sort_lines_desc",
            Self::DeduplicateLines => "deduplicate_lines",
            Self::TrimTrailingWhitespace => "trim_trailing_whitespace",
            Self::ToUpperCase => "to_upper_case",
            Self::ToLowerCase => "to_lower_case",
            Self::ToTitleCase => "to_title_case",
            Self::JoinLines => "join_lines",
            Self::SplitSelection => "split_selection",
            Self::CompleteWord => "complete_word",
            Self::ToggleIndentMode => "toggle_indent_mode",
            Self::IncreaseTabWidth => "increase_tab_width",
            Self::DecreaseTabWidth => "decrease_tab_width",
            Self::NewWindow => "new_window",
            Self::SplitRight => "split_right",
            Self::SplitDown => "split_down",
            Self::NextPane => "next_pane",
            Self::CloseSplit => "close_split",
            Self::ToggleTheme => "toggle_theme",
            Self::Settings => "settings",
            Self::CheckUpdate => "check_update",
        }
    }

    pub fn default_chord(self) -> &'static str {
        match self {
            Self::New => "Ctrl+N",
            Self::Open => "Ctrl+O",
            Self::OpenFolder => "Ctrl+Shift+O",
            Self::Save => "Ctrl+S",
            Self::SaveAs => "Ctrl+Shift+S",
            Self::SaveAll => "Ctrl+Alt+Shift+S",
            Self::Find => "Ctrl+F",
            Self::FindInFiles => "Ctrl+Shift+F",
            Self::Replace => "Ctrl+H",
            Self::Goto => "Ctrl+G",
            Self::CommandPalette => "Ctrl+Shift+P",
            Self::NextTab => "Ctrl+Tab",
            Self::PreviousTab => "Ctrl+Shift+Tab",
            Self::CloseTab => "Ctrl+W",
            Self::CloseAllTabs => "Ctrl+Shift+W",
            Self::CloseOtherTabs => "Ctrl+Alt+W",
            Self::ReopenClosedTab => "Ctrl+Shift+T",
            Self::ToggleWrap => "Alt+Z",
            Self::ToggleFold => "Ctrl+Shift+LeftBracket",
            Self::CollapseAll => "Ctrl+Alt+LeftBracket",
            Self::ExpandAll => "Ctrl+Alt+RightBracket",
            Self::ToggleLineComment => "Ctrl+Slash",
            Self::ToggleBlockComment => "Ctrl+Shift+A",
            Self::CopyLine => "Ctrl+Shift+C",
            Self::DeleteLine => "Ctrl+Shift+K",
            Self::MoveLineUp => "Alt+Up",
            Self::MoveLineDown => "Alt+Down",
            Self::SortLinesAsc => "Ctrl+Alt+S",
            Self::SortLinesDesc => "Ctrl+Alt+Shift+D",
            Self::DeduplicateLines => "Ctrl+Alt+D",
            Self::TrimTrailingWhitespace => "Ctrl+Alt+T",
            Self::ToUpperCase => "Ctrl+Alt+U",
            Self::ToLowerCase => "Ctrl+Alt+L",
            Self::ToTitleCase => "Ctrl+Alt+I",
            Self::JoinLines => "Ctrl+J",
            Self::SplitSelection => "Ctrl+Alt+Enter",
            Self::CompleteWord => "Ctrl+Space",
            Self::ToggleIndentMode => "Alt+Shift+Tab",
            Self::IncreaseTabWidth => "Ctrl+Alt+Right",
            Self::DecreaseTabWidth => "Ctrl+Alt+Left",
            Self::NewWindow => "Ctrl+Shift+N",
            Self::SplitRight => "Ctrl+Shift+Right",
            Self::SplitDown => "Ctrl+Shift+Down",
            Self::NextPane => "Ctrl+Alt+P",
            Self::CloseSplit => "Ctrl+Alt+Backslash",
            Self::ToggleTheme => "Ctrl+Shift+D",
            Self::Settings => "Ctrl+Comma",
            Self::CheckUpdate => "Ctrl+Shift+U",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|action| *action == self)
            .unwrap_or(0)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Binding {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: u32,
}

impl Binding {
    pub fn parse(value: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        let mut key = None;
        for part in value
            .split('+')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "shift" => shift = true,
                "alt" => alt = true,
                _ => key = key_name_to_vk(part),
            }
        }
        Some(Self {
            ctrl,
            shift,
            alt,
            key: key?,
        })
    }

    pub fn matches(&self, key: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        self.key == key && self.ctrl == ctrl && self.shift == shift && self.alt == alt
    }

    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        parts.push(vk_name(self.key).to_string());
        parts.join("+")
    }
}

pub fn chord_from_key(key: u32, ctrl: bool, shift: bool, alt: bool) -> Option<String> {
    if matches!(key, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C) {
        return None;
    }
    vk_name_opt(key)?;
    Some(
        Binding {
            ctrl,
            shift,
            alt,
            key,
        }
        .label(),
    )
}

fn key_name_to_vk(value: &str) -> Option<u32> {
    let upper = value.to_ascii_uppercase();
    if upper.len() == 1 {
        let byte = upper.as_bytes()[0];
        if byte.is_ascii_alphanumeric() {
            return Some(byte as u32);
        }
    }
    if let Some(number) = upper.strip_prefix('F') {
        if let Ok(function) = number.parse::<u32>() {
            if (1..=24).contains(&function) {
                return Some(0x70 + function - 1);
            }
        }
    }
    Some(match upper.as_str() {
        "TAB" => 0x09,
        "ENTER" | "RETURN" => 0x0D,
        "ESC" | "ESCAPE" => 0x1B,
        "SPACE" => 0x20,
        "PAGEUP" => 0x21,
        "PAGEDOWN" => 0x22,
        "END" => 0x23,
        "HOME" => 0x24,
        "LEFT" => 0x25,
        "UP" => 0x26,
        "RIGHT" => 0x27,
        "DOWN" => 0x28,
        "COMMA" => 0xBC,
        "PERIOD" => 0xBE,
        "SLASH" => 0xBF,
        "SEMICOLON" => 0xBA,
        "QUOTE" => 0xDE,
        "BACKSLASH" => 0xDC,
        "MINUS" => 0xBD,
        "EQUALS" => 0xBB,
        "LEFTBRACKET" => 0xDB,
        "RIGHTBRACKET" => 0xDD,
        "BACKQUOTE" => 0xC0,
        _ => return None,
    })
}

fn vk_name(key: u32) -> &'static str {
    vk_name_opt(key).unwrap_or("Unknown")
}

fn vk_name_opt(key: u32) -> Option<&'static str> {
    const LETTERS: [&str; 26] = [
        "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R",
        "S", "T", "U", "V", "W", "X", "Y", "Z",
    ];
    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    const FUNCTIONS: [&str; 24] = [
        "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14",
        "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
    ];
    if (0x41..=0x5A).contains(&key) {
        return LETTERS.get((key - 0x41) as usize).copied();
    }
    if (0x30..=0x39).contains(&key) {
        return DIGITS.get((key - 0x30) as usize).copied();
    }
    if (0x70..=0x87).contains(&key) {
        return FUNCTIONS.get((key - 0x70) as usize).copied();
    }
    Some(match key {
        0x09 => "Tab",
        0x0D => "Enter",
        0x1B => "Escape",
        0x20 => "Space",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0xBC => "Comma",
        0xBE => "Period",
        0xBF => "Slash",
        0xBA => "Semicolon",
        0xDE => "Quote",
        0xDC => "Backslash",
        0xBD => "Minus",
        0xBB => "Equals",
        0xDB => "LeftBracket",
        0xDD => "RightBracket",
        0xC0 => "Backquote",
        _ => return None,
    })
}

#[derive(Clone)]
pub struct Settings {
    pub dark: bool,
    pub font_size: f32,
    pub line_width: usize,
    pub sidebar_width: u32,
    pub tab_width: u32,
    pub use_spaces: bool,
    pub indent_overrides: Vec<(String, u32)>,
    pub auto_check_updates: bool,
    pub shortcuts: [String; ACTION_COUNT],
}

pub const SIDEBAR_DEFAULT: u32 = 248;
pub const SIDEBAR_MIN: u32 = 160;
pub const SIDEBAR_MAX: u32 = 420;

pub fn normalize_sidebar_width(width: u32) -> u32 {
    width.clamp(SIDEBAR_MIN, SIDEBAR_MAX)
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: false,
            font_size: 13.0,
            line_width: 100,
            sidebar_width: SIDEBAR_DEFAULT,
            tab_width: 4,
            use_spaces: true,
            indent_overrides: Vec::new(),
            auto_check_updates: true,
            shortcuts: std::array::from_fn(|index| Action::ALL[index].default_chord().to_string()),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let Some(path) = storage_path() else {
            return Self::default();
        };
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut settings = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"');
            match key.trim() {
                "theme" => settings.dark = value.eq_ignore_ascii_case("dark"),
                "font_size" => {
                    if let Ok(size) = value.parse::<f32>() {
                        settings.font_size = normalize_font_size(size);
                    }
                }
                "line_width" => {
                    if let Ok(width) = value.parse::<usize>() {
                        settings.line_width = normalize_line_width(width);
                    }
                }
                "sidebar_width" => {
                    if let Ok(width) = value.parse::<u32>() {
                        settings.sidebar_width = normalize_sidebar_width(width);
                    }
                }
                "tab_width" => {
                    if let Ok(width) = value.parse::<u32>() {
                        settings.tab_width = width.clamp(1, 16);
                    }
                }
                "use_spaces" => {
                    settings.use_spaces = !value.eq_ignore_ascii_case("false");
                }
                "auto_check_updates" => {
                    settings.auto_check_updates = !value.eq_ignore_ascii_case("false");
                }
                "shortcut.new" => settings.set_chord(Action::New, value),
                "shortcut.open" => settings.set_chord(Action::Open, value),
                "shortcut.open_folder" => settings.set_chord(Action::OpenFolder, value),
                "shortcut.save" => settings.set_chord(Action::Save, value),
                "shortcut.save_as" => settings.set_chord(Action::SaveAs, value),
                "shortcut.save_all" => settings.set_chord(Action::SaveAll, value),
                "shortcut.find" => settings.set_chord(Action::Find, value),
                "shortcut.find_in_files" => settings.set_chord(Action::FindInFiles, value),
                "shortcut.replace" => settings.set_chord(Action::Replace, value),
                "shortcut.goto" => settings.set_chord(Action::Goto, value),
                "shortcut.command_palette" => settings.set_chord(Action::CommandPalette, value),
                "shortcut.next_tab" => settings.set_chord(Action::NextTab, value),
                "shortcut.previous_tab" => settings.set_chord(Action::PreviousTab, value),
                "shortcut.close_tab" => settings.set_chord(Action::CloseTab, value),
                "shortcut.close_all_tabs" => settings.set_chord(Action::CloseAllTabs, value),
                "shortcut.close_other_tabs" => settings.set_chord(Action::CloseOtherTabs, value),
                "shortcut.reopen_closed_tab" => settings.set_chord(Action::ReopenClosedTab, value),
                "shortcut.toggle_wrap" => settings.set_chord(Action::ToggleWrap, value),
                "shortcut.toggle_fold" => settings.set_chord(Action::ToggleFold, value),
                "shortcut.collapse_all" => settings.set_chord(Action::CollapseAll, value),
                "shortcut.expand_all" => settings.set_chord(Action::ExpandAll, value),
                "shortcut.toggle_line_comment" => {
                    settings.set_chord(Action::ToggleLineComment, value)
                }
                "shortcut.toggle_block_comment" => {
                    settings.set_chord(Action::ToggleBlockComment, value)
                }
                "shortcut.copy_line" => settings.set_chord(Action::CopyLine, value),
                "shortcut.delete_line" => settings.set_chord(Action::DeleteLine, value),
                "shortcut.move_line_up" => settings.set_chord(Action::MoveLineUp, value),
                "shortcut.move_line_down" => settings.set_chord(Action::MoveLineDown, value),
                "shortcut.sort_lines_asc" => settings.set_chord(Action::SortLinesAsc, value),
                "shortcut.sort_lines_desc" => settings.set_chord(Action::SortLinesDesc, value),
                "shortcut.deduplicate_lines" => settings.set_chord(Action::DeduplicateLines, value),
                "shortcut.trim_trailing_whitespace" => {
                    settings.set_chord(Action::TrimTrailingWhitespace, value)
                }
                "shortcut.to_upper_case" => settings.set_chord(Action::ToUpperCase, value),
                "shortcut.to_lower_case" => settings.set_chord(Action::ToLowerCase, value),
                "shortcut.to_title_case" => settings.set_chord(Action::ToTitleCase, value),
                "shortcut.join_lines" => settings.set_chord(Action::JoinLines, value),
                "shortcut.split_selection" => settings.set_chord(Action::SplitSelection, value),
                "shortcut.complete_word" => settings.set_chord(Action::CompleteWord, value),
                "shortcut.toggle_indent_mode" => {
                    settings.set_chord(Action::ToggleIndentMode, value)
                }
                "shortcut.increase_tab_width" => {
                    settings.set_chord(Action::IncreaseTabWidth, value)
                }
                "shortcut.decrease_tab_width" => {
                    settings.set_chord(Action::DecreaseTabWidth, value)
                }
                "shortcut.new_window" => settings.set_chord(Action::NewWindow, value),
                "shortcut.split_right" => settings.set_chord(Action::SplitRight, value),
                "shortcut.split_down" => settings.set_chord(Action::SplitDown, value),
                "shortcut.next_pane" => settings.set_chord(Action::NextPane, value),
                "shortcut.close_split" => settings.set_chord(Action::CloseSplit, value),
                "shortcut.toggle_theme" => settings.set_chord(Action::ToggleTheme, value),
                "shortcut.settings" => settings.set_chord(Action::Settings, value),
                "shortcut.check_update" => settings.set_chord(Action::CheckUpdate, value),
                _ => {
                    if let Some(language) = key.trim().strip_prefix("indent.") {
                        if let Ok(width) = value.parse::<u32>() {
                            settings.set_indent_width(language, width);
                        }
                    }
                }
            }
        }
        settings
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = storage_path() else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建设置目录失败: {error}"))?;
        }
        let mut text = format!(
            "theme = \"{}\"\nfont_size = {}\nline_width = {}\nsidebar_width = {}\ntab_width = {}\nuse_spaces = {}\nauto_check_updates = {}\n",
            if self.dark { "dark" } else { "light" },
            self.font_size,
            self.line_width,
            self.sidebar_width,
            self.tab_width,
            self.use_spaces,
            self.auto_check_updates
        );
        let mut indent_overrides = self.indent_overrides.clone();
        indent_overrides.sort_by(|left, right| left.0.cmp(&right.0));
        for (language, width) in indent_overrides {
            text.push_str(&format!("indent.{} = {}\n", language, width));
        }
        for action in Action::ALL {
            text.push_str(&format!(
                "shortcut.{} = \"{}\"\n",
                action.key(),
                self.chord(action)
            ));
        }
        fs::write(path, text).map_err(|error| format!("写入设置失败: {error}"))
    }

    pub fn chord(&self, action: Action) -> &str {
        self.shortcuts
            .get(action.index())
            .map(String::as_str)
            .unwrap_or(action.default_chord())
    }

    pub fn binding(&self, action: Action) -> Option<Binding> {
        Binding::parse(self.chord(action)).or_else(|| Binding::parse(action.default_chord()))
    }

    pub fn set_chord(&mut self, action: Action, chord: &str) {
        if Binding::parse(chord).is_some() {
            if let Some(slot) = self.shortcuts.get_mut(action.index()) {
                *slot = chord.to_string();
            }
        }
    }

    pub fn action_for(&self, key: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Action> {
        Action::ALL.into_iter().find(|action| {
            self.binding(*action)
                .is_some_and(|binding| binding.matches(key, ctrl, shift, alt))
        })
    }

    pub fn indent_width(&self, language: &str) -> u32 {
        self.indent_overrides
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(language))
            .map(|(_, width)| *width)
            .unwrap_or(self.tab_width)
    }

    pub fn set_indent_width(&mut self, language: &str, width: u32) {
        let width = width.clamp(1, 16);
        if let Some((_, value)) = self
            .indent_overrides
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(language))
        {
            *value = width;
        } else {
            self.indent_overrides.push((language.to_string(), width));
        }
    }
}

pub fn normalize_font_size(size: f32) -> f32 {
    [10.0, 11.0, 12.0, 13.0, 15.0]
        .into_iter()
        .min_by(|left, right| (left - size).abs().total_cmp(&(right - size).abs()))
        .unwrap_or(13.0)
}

pub fn normalize_line_width(width: usize) -> usize {
    width.clamp(40, 240)
}

fn storage_path() -> Option<PathBuf> {
    data_directory().map(|directory| directory.join("settings.toml"))
}

pub fn data_directory() -> Option<PathBuf> {
    if let Some(base) = portable_base() {
        return Some(base);
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))?;
    Some(base.join("Nib"))
}

fn portable_base() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let directory = exe.parent()?;
    directory
        .join("portable.ini")
        .is_file()
        .then(|| directory.join("NibData"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_font_size_to_tokens() {
        assert_eq!(normalize_font_size(9.6), 10.0);
        assert_eq!(normalize_font_size(14.1), 15.0);
        assert_eq!(normalize_font_size(13.2), 13.0);
    }

    #[test]
    fn parses_and_matches_default_shortcuts() {
        let binding = Binding::parse("Ctrl+Shift+P").unwrap();
        assert!(binding.matches(0x50, true, true, false));
        assert!(!binding.matches(0x50, true, false, false));
        let comma = Binding::parse("Ctrl+Comma").unwrap();
        assert!(comma.matches(0xBC, true, false, false));
    }

    #[test]
    fn all_default_shortcuts_are_unique() {
        let mut chords = std::collections::HashSet::new();
        for action in Action::ALL {
            assert!(
                chords.insert(action.default_chord()),
                "duplicate shortcut {}",
                action.default_chord()
            );
        }
    }

    #[test]
    fn captures_regular_and_function_keys() {
        assert_eq!(
            chord_from_key(0x50, true, true, false).as_deref(),
            Some("Ctrl+Shift+P")
        );
        assert_eq!(chord_from_key(0x11, true, false, false), None);
        assert_eq!(
            chord_from_key(0x70, false, false, false).as_deref(),
            Some("F1")
        );
    }

    #[test]
    fn settings_keep_shortcut_defaults_for_invalid_values() {
        let mut settings = Settings::default();
        settings.set_chord(Action::Find, "not a chord");
        assert_eq!(settings.chord(Action::Find), "Ctrl+F");
        assert_eq!(
            settings.action_for(0x46, true, false, false),
            Some(Action::Find)
        );
    }

    #[test]
    fn clamps_sidebar_width_to_drag_range() {
        assert_eq!(normalize_sidebar_width(120), SIDEBAR_MIN);
        assert_eq!(normalize_sidebar_width(248), 248);
        assert_eq!(normalize_sidebar_width(999), SIDEBAR_MAX);
    }

    #[test]
    fn default_settings_enable_auto_update_and_check_action() {
        let settings = Settings::default();
        assert!(settings.auto_check_updates);
        assert_eq!(settings.chord(Action::CheckUpdate), "Ctrl+Shift+U");
        assert_eq!(
            settings.action_for(0x55, true, true, false),
            Some(Action::CheckUpdate)
        );
    }
}
