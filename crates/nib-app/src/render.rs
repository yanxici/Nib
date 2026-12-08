use std::collections::HashMap;

use windows::core::{BOOL, HSTRING};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    ID2D1SimplifiedGeometrySink, D2D1_ALPHA_MODE_IGNORE, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1GeometrySink, ID2D1HwndRenderTarget,
    ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
    IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_HIT_TEST_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Vector2;

use nib_syntax::{Style as SyntaxStyle, StyleSpan};

use crate::dialog::{ButtonStyle, Dialog, Tone};
use crate::tokens::Tokens;

const LAYOUT_CACHE_LIMIT: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Shell,
    Virtual,
    Ime,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Icon {
    Explorer,
    Search,
    Command,
    Settings,
    Panel,
    NewFile,
    Refresh,
    Filter,
    Folder,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    File,
    Sun,
    Moon,
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn resolve_fonts(dwrite: &IDWriteFactory) -> (String, String) {
    let tokens = Tokens::load();
    let mut collection: Option<IDWriteFontCollection> = None;
    let available = unsafe { dwrite.GetSystemFontCollection(&mut collection, false) }.is_ok();
    let has = |name: &str| -> bool {
        let Some(collection) = collection.as_ref() else {
            return false;
        };
        let mut index = 0u32;
        let mut exists = windows::core::BOOL(0);
        unsafe { collection.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists) }.is_ok()
            && exists.as_bool()
    };
    let sans = [
        tokens.string("font-sans"),
        tokens.string("font-sans-fallback"),
    ]
    .into_iter()
    .find(|name| available && has(name))
    .unwrap_or(tokens.string("font-sans"))
    .to_string();
    let mono = [
        tokens.string("font-mono"),
        tokens.string("font-mono-fallback"),
    ]
    .into_iter()
    .find(|name| available && has(name))
    .unwrap_or(tokens.string("font-mono-fallback"))
    .to_string();
    (sans, mono)
}

#[derive(Clone)]
pub struct DocumentView {
    pub title: String,
    pub lines: Vec<String>,
    pub total_lines: usize,
    pub total_rows: usize,
    pub logical_lines: Vec<usize>,
    pub segment_starts: Vec<usize>,
    pub segment_last: Vec<bool>,
    pub welcome: bool,
    pub cursor: (usize, usize),
    pub selection: Option<((usize, usize), (usize, usize))>,
    pub composition: Option<(usize, usize)>,
    pub selection_len: usize,
    pub status_items: Vec<String>,
    pub find_query: String,
    pub find_query_focus: bool,
    pub find_count: String,
    pub replace_text: String,
    pub find_replace: bool,
    pub find_case: bool,
    pub find_word: bool,
    pub find_regex: bool,
    pub find_replace_focus: bool,
    pub find_composition: Option<(usize, usize)>,
    pub extra_cursors: Vec<(usize, usize)>,
    pub syntax: Vec<Vec<StyleSpan>>,
    pub fold_markers: HashMap<usize, bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SplitAxis {
    Columns,
    Rows,
}

pub struct SplitPaneView {
    pub document: DocumentView,
    pub top_line: usize,
    pub scroll_x: f32,
    pub max_scroll_x: f32,
    pub bracket_match: Option<((usize, usize), (usize, usize))>,
    pub column_selection: Option<((usize, usize), (usize, usize))>,
    pub composition: Option<(usize, usize)>,
    pub preedit: String,
    pub mode: Mode,
    pub active_line: Option<usize>,
    pub active_text: String,
    pub font_size: f32,
    pub line_width: usize,
    pub scrollbar_hover: bool,
    pub hscrollbar_hover: bool,
}

pub struct SplitView {
    pub axis: SplitAxis,
    pub active: usize,
    pub panes: [SplitPaneView; 2],
}

struct EditorPaneView<'a> {
    document: Option<&'a DocumentView>,
    top_line: usize,
    scroll_x: f32,
    max_scroll_x: f32,
    bracket_match: Option<((usize, usize), (usize, usize))>,
    column_selection: Option<((usize, usize), (usize, usize))>,
    composition: Option<(usize, usize)>,
    preedit: &'a str,
    mode: Mode,
    active_line: Option<usize>,
    active_text: &'a str,
    font_size: f32,
    line_width: usize,
    scrollbar_hover: bool,
    hscrollbar_hover: bool,
    editor_focused: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct EditorRect {
    pub(crate) left: f32,
    pub(crate) top: f32,
    pub(crate) right: f32,
    pub(crate) bottom: f32,
}

pub struct TreeEntryView {
    pub name: String,
    pub directory: bool,
    pub depth: usize,
    pub expanded: bool,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectSearchFocus {
    Query,
    Replace,
    Include,
    Exclude,
}

pub struct ProjectSearchRowView {
    pub index: usize,
    pub path: String,
    pub location: String,
    pub preview: String,
}

pub struct ProjectSearchView {
    pub query: String,
    pub replacement: String,
    pub include: String,
    pub exclude: String,
    pub replace_mode: bool,
    pub focus: ProjectSearchFocus,
    pub selected: usize,
    pub rows: Vec<ProjectSearchRowView>,
    pub status: String,
    pub running: bool,
    pub error: Option<String>,
    pub can_replace: bool,
}

pub struct TabView {
    pub title: String,
    pub dirty: bool,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TitleAction {
    Theme,
    Search,
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatusTarget {
    Position,
    Selection,
    Update,
    Info(usize),
    Settings,
    Theme,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettingsTarget {
    Close,
    Theme(bool),
    FontSize(usize),
    LineWidth(usize),
    KeywordImport,
    KeywordExport,
    KeywordEdit,
    KeywordReload,
    Shortcut(usize),
    UpdateToggle,
    UpdateAction,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiButton {
    Activity(usize),
    SidebarAction(usize),
}

pub struct CommandItemView {
    pub label: String,
    pub shortcut: String,
}

pub struct CommandPaletteView {
    pub query: String,
    pub items: Vec<CommandItemView>,
    pub selected: usize,
}

pub struct CompletionView {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub row_height: f32,
    pub items: Vec<String>,
    pub selected: usize,
}

pub struct SettingsRowView {
    pub label: String,
    pub value: String,
    pub selected: bool,
    pub capturing: bool,
}

pub struct UpdateSettingsView {
    pub version: String,
    pub status: String,
    pub auto_check: bool,
    pub action_label: String,
    pub action_primary: bool,
    pub busy: bool,
}

pub struct SettingsView {
    pub rows: Vec<SettingsRowView>,
    pub update: UpdateSettingsView,
    pub keyword_summary: String,
    pub keyword_error: bool,
}

pub struct DialogView {
    pub dialog: Dialog,
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
}

pub struct Model {
    pub mode: Mode,
    pub dark: bool,
    pub top_line: usize,
    pub scroll_x: f32,
    pub max_scroll_x: f32,
    pub active_line: Option<usize>,
    pub active_text: String,
    pub composition: Option<(usize, usize)>,
    pub preedit: String,
    pub find_open: bool,
    pub find_hover: Option<FindBarTarget>,
    pub find_pressed: Option<FindBarTarget>,
    pub document: Option<DocumentView>,
    pub tabs: Vec<TabView>,
    pub hover_tab: Option<usize>,
    pub hover_tab_close: bool,
    pub tab_scroll: f32,
    pub title_hover: Option<TitleAction>,
    pub title_pressed: Option<TitleAction>,
    pub status_hover: Option<StatusTarget>,
    pub ui_hover: Option<UiButton>,
    pub ui_pressed: Option<UiButton>,
    pub settings_hover: Option<SettingsTarget>,
    pub settings_pressed: Option<SettingsTarget>,
    pub settings_scroll: f32,
    pub update_badge: Option<String>,
    pub recent_files: Vec<String>,
    pub bracket_match: Option<((usize, usize), (usize, usize))>,
    pub column_selection: Option<((usize, usize), (usize, usize))>,
    pub font_size: f32,
    pub line_width: usize,
    pub sidebar_width: f32,
    pub sidebar_visible: bool,
    pub tree_entries: Vec<TreeEntryView>,
    pub tree_filter: String,
    pub tree_filter_focus: bool,
    pub project_search: Option<ProjectSearchView>,
    pub scrollbar_hover: bool,
    pub hscrollbar_hover: bool,
    pub maximized: bool,
    pub command_palette: Option<CommandPaletteView>,
    pub completion: Option<CompletionView>,
    pub settings_page: Option<SettingsView>,
    pub dialog: Option<DialogView>,
    pub split: Option<SplitView>,
}

pub fn title_action_rect(
    action: TitleAction,
    width: f32,
    title_height: f32,
) -> (f32, f32, f32, f32) {
    let (left, button_width) = match action {
        TitleAction::Theme => (width - 184.0, 32.0),
        TitleAction::Search => (width - 148.0, 32.0),
        TitleAction::Minimize => (width - 108.0, 36.0),
        TitleAction::Maximize => (width - 72.0, 36.0),
        TitleAction::Close => (width - 36.0, 36.0),
    };
    (left, 0.0, button_width, title_height)
}

pub fn title_action_at(width: f32, title_height: f32, x: f32, y: f32) -> Option<TitleAction> {
    if y < 0.0 || y >= title_height {
        return None;
    }
    [
        TitleAction::Theme,
        TitleAction::Search,
        TitleAction::Minimize,
        TitleAction::Maximize,
        TitleAction::Close,
    ]
    .into_iter()
    .find(|action| {
        let (left, top, button_width, button_height) =
            title_action_rect(*action, width, title_height);
        x >= left && x < left + button_width && y >= top && y < top + button_height
    })
}

#[derive(Clone, Copy, Debug)]
pub struct CommandLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub query_height: f32,
    pub row_height: f32,
    pub row_top: f32,
    pub first: usize,
    pub count: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct SettingsLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub header_height: f32,
    pub row_height: f32,
    pub theme_top: f32,
    pub font_top: f32,
    pub line_top: f32,
    pub keyword_top: f32,
    pub shortcut_top: f32,
    pub shortcut_row_height: f32,
    pub shortcut_scroll: f32,
    pub column_width: f32,
    pub update_top: f32,
}

impl SettingsLayout {
    pub fn close_button_rect(&self) -> (f32, f32, f32, f32) {
        (self.x + self.width - 38.0, self.y + 10.0, 28.0, 28.0)
    }

    pub fn update_toggle_rect(&self) -> (f32, f32, f32, f32) {
        let button_w = 88.0;
        let toggle_w = 112.0;
        let button_x = self.x + self.width - 12.0 - button_w;
        let toggle_x = button_x - 8.0 - toggle_w;
        (toggle_x, self.update_top + 4.0, toggle_w, 24.0)
    }

    pub fn update_button_rect(&self) -> (f32, f32, f32, f32) {
        let button_w = 88.0;
        let button_x = self.x + self.width - 12.0 - button_w;
        (button_x, self.update_top + 4.0, button_w, 24.0)
    }

    fn keyword_button_rects(&self) -> [(f32, f32, f32, f32); 4] {
        const BUTTON_WIDTH: f32 = 46.0;
        const GAP: f32 = 6.0;
        let right = self.x + self.width - 12.0;
        let y = self.keyword_top + 4.0;
        let reload = right - BUTTON_WIDTH;
        let edit = reload - GAP - BUTTON_WIDTH;
        let export = edit - GAP - BUTTON_WIDTH;
        let import = export - GAP - BUTTON_WIDTH;
        [
            (import, y, BUTTON_WIDTH, 24.0),
            (export, y, BUTTON_WIDTH, 24.0),
            (edit, y, BUTTON_WIDTH, 24.0),
            (reload, y, BUTTON_WIDTH, 24.0),
        ]
    }

    pub fn keyword_import_rect(&self) -> (f32, f32, f32, f32) {
        self.keyword_button_rects()[0]
    }

    pub fn keyword_export_rect(&self) -> (f32, f32, f32, f32) {
        self.keyword_button_rects()[1]
    }

    pub fn keyword_edit_rect(&self) -> (f32, f32, f32, f32) {
        self.keyword_button_rects()[2]
    }

    pub fn keyword_reload_rect(&self) -> (f32, f32, f32, f32) {
        self.keyword_button_rects()[3]
    }

    pub fn target_at(&self, x: f32, y: f32, shortcut_count: usize) -> Option<SettingsTarget> {
        let in_rect = |(rx, ry, rw, rh): (f32, f32, f32, f32)| {
            x >= rx && x < rx + rw && y >= ry && y < ry + rh
        };
        if in_rect(self.close_button_rect()) {
            return Some(SettingsTarget::Close);
        }
        if in_rect(self.update_toggle_rect()) {
            return Some(SettingsTarget::UpdateToggle);
        }
        if in_rect(self.update_button_rect()) {
            return Some(SettingsTarget::UpdateAction);
        }
        if (self.theme_top + 4.0..self.theme_top + 28.0).contains(&y) {
            let seg_w = 72.0;
            let start_x = self.x + self.width - 12.0 - seg_w * 2.0 - 4.0;
            if x >= start_x && x < start_x + seg_w {
                return Some(SettingsTarget::Theme(false));
            }
            if x >= start_x + seg_w + 4.0 && x < start_x + seg_w * 2.0 + 4.0 {
                return Some(SettingsTarget::Theme(true));
            }
        }
        if (self.font_top + 4.0..self.font_top + 28.0).contains(&y) {
            let pill_w = 30.0;
            let total = 5.0 * pill_w + 4.0 * 4.0;
            let start_x = self.x + self.width - 12.0 - total;
            for slot in 0..5 {
                let px = start_x + slot as f32 * (pill_w + 4.0);
                if x >= px && x < px + pill_w {
                    return Some(SettingsTarget::FontSize(slot));
                }
            }
        }
        if (self.line_top + 4.0..self.line_top + 28.0).contains(&y) {
            let pill_w = 46.0;
            let total = 5.0 * pill_w + 4.0 * 4.0;
            let start_x = self.x + self.width - 12.0 - total;
            for slot in 0..5 {
                let px = start_x + slot as f32 * (pill_w + 4.0);
                if x >= px && x < px + pill_w {
                    return Some(SettingsTarget::LineWidth(slot));
                }
            }
        }
        for (rect, target) in [
            (self.keyword_import_rect(), SettingsTarget::KeywordImport),
            (self.keyword_export_rect(), SettingsTarget::KeywordExport),
            (self.keyword_edit_rect(), SettingsTarget::KeywordEdit),
            (self.keyword_reload_rect(), SettingsTarget::KeywordReload),
        ] {
            if in_rect(rect) {
                return Some(target);
            }
        }
        if y >= self.shortcut_top && y < self.update_top - 26.0 {
            let scrolled_y = y - self.shortcut_top + self.shortcut_scroll.max(0.0);
            let line = (scrolled_y.max(0.0) / self.shortcut_row_height) as usize;
            let space_3 = 12.0;
            for column in 0..2 {
                let col_x = self.x + space_3 + column as f32 * (self.column_width + space_3);
                if x >= col_x - 4.0 && x < col_x + self.column_width + 4.0 {
                    let slot = line * 2 + column;
                    if slot < shortcut_count {
                        return Some(SettingsTarget::Shortcut(slot));
                    }
                }
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FindBarTarget {
    Query,
    Replace,
    Previous,
    Next,
    Close,
    ToggleCase,
    ToggleWord,
    ToggleRegex,
    ReplaceOne,
    ReplaceAll,
}

#[derive(Clone, Copy, Debug)]
pub struct FindBarLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub row_height: f32,
    pub replace_row_height: f32,
    pub replace_mode: bool,
    pub query_input: (f32, f32, f32, f32),
    pub count_rect: (f32, f32, f32, f32),
    pub toggle_case: (f32, f32, f32, f32),
    pub toggle_word: (f32, f32, f32, f32),
    pub toggle_regex: (f32, f32, f32, f32),
    pub divider_x: f32,
    pub previous: (f32, f32, f32, f32),
    pub next: (f32, f32, f32, f32),
    pub close: (f32, f32, f32, f32),
    pub replace_input: Option<(f32, f32, f32, f32)>,
    pub replace_one: Option<(f32, f32, f32, f32)>,
    pub replace_all: Option<(f32, f32, f32, f32)>,
}

impl FindBarLayout {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.width && py >= self.y && py < self.y + self.height
    }

    pub fn target_at(&self, px: f32, py: f32) -> Option<FindBarTarget> {
        if !self.contains(px, py) {
            return None;
        }
        let in_rect = |(rx, ry, rw, rh): (f32, f32, f32, f32)| {
            px >= rx && px < rx + rw && py >= ry && py < ry + rh
        };
        if py < self.y + self.row_height {
            for (rect, target) in [
                (self.toggle_case, FindBarTarget::ToggleCase),
                (self.toggle_word, FindBarTarget::ToggleWord),
                (self.toggle_regex, FindBarTarget::ToggleRegex),
                (self.previous, FindBarTarget::Previous),
                (self.next, FindBarTarget::Next),
                (self.close, FindBarTarget::Close),
            ] {
                if in_rect(rect) {
                    return Some(target);
                }
            }
            if px < self.toggle_case.0 {
                return Some(FindBarTarget::Query);
            }
            None
        } else if self.replace_mode {
            for (rect, target) in [
                (self.replace_one, FindBarTarget::ReplaceOne),
                (self.replace_all, FindBarTarget::ReplaceAll),
            ] {
                if rect.is_some_and(in_rect) {
                    return Some(target);
                }
            }
            if self.replace_one.is_some_and(|r| px < r.0) {
                return Some(FindBarTarget::Replace);
            }
            None
        } else {
            None
        }
    }
}

pub fn find_bar_layout(
    viewport_width: f32,
    editor_top: f32,
    find_w: f32,
    row_h: f32,
    replace_h: f32,
    replace_mode: bool,
) -> FindBarLayout {
    let width = find_w.min((viewport_width - 24.0).max(320.0));
    let height = if replace_mode { replace_h } else { row_h };
    let replace_row_height = if replace_mode {
        (height - row_h).max(32.0)
    } else {
        0.0
    };
    let x = (viewport_width - width - 12.0).max(12.0);
    let y = editor_top + 12.0;
    let option_y = y + (row_h - 24.0) / 2.0;
    let right = x + width;
    let (replace_input, replace_one, replace_all) = if replace_mode {
        let replace_y = y + row_h;
        let btn_y = replace_y + (replace_row_height - 24.0) / 2.0;
        (
            Some((
                x + 46.0,
                replace_y,
                (width - 268.0).max(60.0),
                replace_row_height,
            )),
            Some((right - 172.0, btn_y, 50.0, 24.0)),
            Some((right - 116.0, btn_y, 50.0, 24.0)),
        )
    } else {
        (None, None, None)
    };
    FindBarLayout {
        x,
        y,
        width,
        height,
        row_height: row_h,
        replace_row_height,
        replace_mode,
        query_input: (x + 30.0, y, (width - 274.0).max(60.0), row_h),
        count_rect: (right - 240.0, y, 64.0, row_h),
        toggle_case: (right - 168.0, option_y, 24.0, 24.0),
        toggle_word: (right - 140.0, option_y, 24.0, 24.0),
        toggle_regex: (right - 112.0, option_y, 24.0, 24.0),
        divider_x: right - 83.0,
        previous: (right - 78.0, option_y, 24.0, 24.0),
        next: (right - 54.0, option_y, 24.0, 24.0),
        close: (right - 30.0, option_y, 24.0, 24.0),
        replace_input,
        replace_one,
        replace_all,
    }
}

/// The main editor owns keyboard focus only when no overlay input does.
fn editor_has_focus(model: &Model) -> bool {
    let find_focus = model.find_open
        && model
            .document
            .as_ref()
            .is_some_and(|document| document.find_query_focus || document.find_replace_focus);
    !(find_focus
        || model.command_palette.is_some()
        || model.settings_page.is_some()
        || model.dialog.is_some()
        || model.tree_filter_focus
        || model.project_search.is_some())
}

pub fn ui_button_at(
    x: f32,
    y: f32,
    title_h: f32,
    activity_w: f32,
    sidebar_visible: bool,
    sidebar_w: f32,
    status_top: f32,
) -> Option<UiButton> {
    if x >= 0.0 && x < activity_w && y > title_h && y < status_top {
        let item = 32.0;
        let item_y = title_h + 8.0;
        let centers = [
            item_y + item / 2.0,
            item_y + item + 18.0,
            item_y + 2.0 * item + 20.0,
            status_top - 40.0 + 16.0,
        ];
        for (index, cy) in centers.into_iter().enumerate() {
            if (y - cy).abs() <= 16.0 {
                return Some(UiButton::Activity(index));
            }
        }
    }
    if sidebar_visible && (title_h..title_h + 32.0).contains(&y) {
        let sidebar_right = activity_w + sidebar_w;
        let centers = [
            sidebar_right - 86.0,
            sidebar_right - 60.0,
            sidebar_right - 34.0,
        ];
        for (index, cx) in centers.into_iter().enumerate() {
            if (x - cx).abs() <= 12.0 {
                return Some(UiButton::SidebarAction(index));
            }
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum TextAlign {
    Leading,
    Center,
    Trailing,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct FormatKey {
    size_q: u32,
    mono: bool,
    align: TextAlign,
    weight: u16,
    wrap: bool,
    ellipsis: bool,
}

pub struct Renderer {
    tokens: Tokens,
    dwrite: IDWriteFactory,
    sans_font: String,
    mono_font: String,
    d2d_factory: Option<ID2D1Factory>,
    stroke_style: Option<ID2D1StrokeStyle>,
    geometries: HashMap<Icon, ID2D1PathGeometry>,
    logo_top: Option<ID2D1PathGeometry>,
    logo_bot: Option<ID2D1PathGeometry>,
    formats: HashMap<FormatKey, IDWriteTextFormat>,
    brush_generation: u64,
    target_generation: u64,
    brush: Option<ID2D1SolidColorBrush>,
    layouts: HashMap<LayoutKey, LayoutEntry>,
    layout_clock: u64,
    damage_rows: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct LayoutKey {
    hash: u64,
    len: usize,
    size_q: u32,
    mono: bool,
    align: TextAlign,
    weight: u16,
    width_q: u32,
    height_q: u32,
    wrap: bool,
    ellipsis: bool,
}

struct LayoutEntry {
    text: String,
    layout: IDWriteTextLayout,
    used: u64,
}

impl Renderer {
    pub fn new() -> windows::core::Result<Self> {
        let dwrite = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let (sans_font, mono_font) = resolve_fonts(&dwrite);
        Ok(Self {
            tokens: Tokens::load(),
            dwrite,
            sans_font,
            mono_font,
            d2d_factory: None,
            stroke_style: None,
            geometries: HashMap::new(),
            logo_top: None,
            logo_bot: None,
            formats: HashMap::new(),
            brush_generation: 0,
            target_generation: 1,
            brush: None,
            layouts: HashMap::new(),
            layout_clock: 0,
            damage_rows: None,
        })
    }

    pub fn create_hwnd_target(
        &self,
        factory: &windows::Win32::Graphics::Direct2D::ID2D1Factory,
        hwnd: windows::Win32::Foundation::HWND,
        width: u32,
        height: u32,
        scale: f32,
        software: bool,
    ) -> windows::core::Result<ID2D1HwndRenderTarget> {
        let mut props = render_target_properties(scale);
        if software {
            props.r#type = D2D1_RENDER_TARGET_TYPE_SOFTWARE;
        }
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width, height },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };
        unsafe { factory.CreateHwndRenderTarget(&props, &hwnd_props) }
    }

    /// Drop device-dependent cached resources before a target is replaced.
    pub fn release_target_resources(&mut self) {
        self.target_generation = self.target_generation.wrapping_add(1);
        self.brush_generation = 0;
        self.brush = None;
    }

    pub fn create_dc_target(
        &self,
        factory: &windows::Win32::Graphics::Direct2D::ID2D1Factory,
        scale: f32,
    ) -> windows::core::Result<ID2D1DCRenderTarget> {
        create_dc_target(factory, scale)
    }

    fn brush(&mut self, target: &ID2D1RenderTarget) -> windows::core::Result<Brush> {
        if self.brush_generation != self.target_generation || self.brush.is_none() {
            self.brush = Some(unsafe { target.CreateSolidColorBrush(&color(0x000000), None)? });
            self.brush_generation = self.target_generation;
        }
        Ok(Brush(
            self.brush.clone().expect("brush cache populated above"),
        ))
    }

    fn ensure_icon_resources(&mut self, target: &ID2D1RenderTarget) -> windows::core::Result<()> {
        if self.d2d_factory.is_none() {
            self.d2d_factory = Some(unsafe { target.GetFactory()? });
        }
        if self.stroke_style.is_none() {
            let factory = self.d2d_factory.as_ref().expect("factory initialized");
            let properties = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 2.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            self.stroke_style = Some(unsafe { factory.CreateStrokeStyle(&properties, None)? });
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn icon(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        kind: Icon,
        cx: f32,
        cy: f32,
        size: f32,
        color_value: u32,
        stroke: f32,
    ) -> windows::core::Result<()> {
        self.ensure_icon_resources(target)?;
        if !self.geometries.contains_key(&kind) {
            let factory = self.d2d_factory.as_ref().expect("factory initialized");
            let geometry = build_icon(factory, kind)?;
            self.geometries.insert(kind, geometry);
        }
        let geometry = self.geometries.get(&kind).expect("geometry cached").clone();
        let style = self
            .stroke_style
            .as_ref()
            .expect("stroke style cached")
            .clone();
        set_color(brush, color_value)?;
        let transform = windows_numerics::Matrix3x2 {
            M11: size,
            M12: 0.0,
            M21: 0.0,
            M22: size,
            M31: cx - size / 2.0,
            M32: cy - size / 2.0,
        };
        unsafe {
            target.SetTransform(&transform);
            target.DrawGeometry(&geometry, &brush.0, (stroke / size).max(0.001), &style);
            target.SetTransform(&windows_numerics::Matrix3x2::identity());
        }
        Ok(())
    }

    fn layout(
        &mut self,
        text: &str,
        size: f32,
        mono: bool,
        align: TextAlign,
        width: f32,
        height: f32,
    ) -> windows::core::Result<IDWriteTextLayout> {
        self.layout_weight(text, size, mono, align, width, height, 400)
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_weight(
        &mut self,
        text: &str,
        size: f32,
        mono: bool,
        align: TextAlign,
        width: f32,
        height: f32,
        weight: u16,
    ) -> windows::core::Result<IDWriteTextLayout> {
        self.layout_block(text, size, mono, align, width, height, weight, false, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_ellipsis_weight(
        &mut self,
        text: &str,
        size: f32,
        mono: bool,
        align: TextAlign,
        width: f32,
        height: f32,
        weight: u16,
    ) -> windows::core::Result<IDWriteTextLayout> {
        self.layout_block(text, size, mono, align, width, height, weight, false, true)
    }

    fn layout_wrapped(
        &mut self,
        text: &str,
        size: f32,
        mono: bool,
        width: f32,
        height: f32,
        weight: u16,
    ) -> windows::core::Result<IDWriteTextLayout> {
        self.layout_block(
            text,
            size,
            mono,
            TextAlign::Leading,
            width,
            height,
            weight,
            true,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_block(
        &mut self,
        text: &str,
        size: f32,
        mono: bool,
        align: TextAlign,
        width: f32,
        height: f32,
        weight: u16,
        wrap: bool,
        ellipsis: bool,
    ) -> windows::core::Result<IDWriteTextLayout> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut hasher);
        let key = LayoutKey {
            hash: hasher.finish(),
            len: text.len(),
            size_q: (size * 64.0).round() as u32,
            mono,
            align,
            weight,
            width_q: (width.max(1.0) * 16.0).round() as u32,
            height_q: (height.max(1.0) * 16.0).round() as u32,
            wrap,
            ellipsis,
        };
        self.layout_clock = self.layout_clock.wrapping_add(1);
        let clock = self.layout_clock;
        if let Some(entry) = self.layouts.get_mut(&key) {
            if entry.text == text {
                entry.used = clock;
                return Ok(entry.layout.clone());
            }
        }
        let format = self.format(size, mono, align, weight, wrap, ellipsis)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite
                .CreateTextLayout(&wide, &format, width.max(1.0), height.max(1.0))?
        };
        if self.layouts.len() >= LAYOUT_CACHE_LIMIT {
            if let Some(oldest) = self
                .layouts
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| *key)
            {
                self.layouts.remove(&oldest);
            }
        }
        self.layouts.insert(
            key,
            LayoutEntry {
                text: text.to_string(),
                layout: layout.clone(),
                used: clock,
            },
        );
        Ok(layout)
    }

    pub fn draw(&mut self, target: &ID2D1RenderTarget, width: f32, height: f32, model: &Model) {
        self.damage_rows = None;
        let _ = self.draw_inner(target, width, height, model);
    }

    pub fn draw_damage_rows(
        &mut self,
        target: &ID2D1RenderTarget,
        width: f32,
        height: f32,
        model: &Model,
        rows: (usize, usize),
    ) {
        self.damage_rows = Some(rows);
        let _ = self.draw_inner(target, width, height, model);
        self.damage_rows = None;
    }

    pub fn command_layout(
        &self,
        width: f32,
        height: f32,
        count: usize,
        selected: usize,
    ) -> CommandLayout {
        let overlay_width = self
            .tokens
            .px("command-width")
            .min(width - self.tokens.px("space-6"));
        let query_height = self.tokens.px("command-query-height");
        let row_height = self.tokens.px("command-row-height");
        let visible = count.min(8);
        let overlay_height = query_height
            + self.tokens.px("space-2")
            + visible.max(1) as f32 * row_height
            + self.tokens.px("space-2")
            + 28.0;
        let overlay_y = (self.tokens.px("titlebar-height")
            + self.tokens.px("tabbar-height")
            + self.tokens.px("space-6") * 2.0)
            .min((height - overlay_height).max(self.tokens.px("space-2")));
        let first = if count > 8 {
            selected.saturating_sub(7).min(count.saturating_sub(8))
        } else {
            0
        };
        CommandLayout {
            x: (width - overlay_width) / 2.0,
            y: overlay_y,
            width: overlay_width,
            height: overlay_height,
            query_height,
            row_height,
            row_top: overlay_y + query_height + self.tokens.px("space-2"),
            first,
            count,
        }
    }

    pub fn dialog_layout(
        &mut self,
        width: f32,
        height: f32,
        dialog: &Dialog,
    ) -> crate::dialog::Layout {
        let pad = self.tokens.px("space-6");
        let panel_width = self
            .tokens
            .px("dialog-width")
            .min((width - pad * 2.0).max(260.0));
        let body_width = (panel_width - pad * 2.0).max(80.0);
        let body_height = self.wrapped_height(&dialog.body, 13.0, body_width);
        let chrome = 66.0 + 24.0 + 32.0 + 24.0;
        let panel_height = (body_height + chrome).clamp(172.0, (height - 96.0).max(172.0));
        crate::dialog::Layout::new(
            width,
            height,
            dialog.buttons.len(),
            panel_width,
            panel_height,
        )
    }

    pub fn find_bar_layout(&self, viewport_width: f32, replace_mode: bool) -> FindBarLayout {
        find_bar_layout(
            viewport_width,
            self.tokens.px("titlebar-height") + self.tokens.px("tabbar-height"),
            self.tokens.px("findbar-width"),
            self.tokens.px("findbar-height"),
            self.tokens.px("findbar-replace-height"),
            replace_mode,
        )
    }

    pub fn settings_layout(&self, width: f32, height: f32) -> SettingsLayout {
        let overlay_width = self
            .tokens
            .px("settings-width")
            .min(width - self.tokens.px("space-6"));
        let overlay_height = self
            .tokens
            .px("settings-height")
            .min(height - self.tokens.px("space-6"));
        SettingsLayout {
            x: (width - overlay_width) / 2.0,
            y: (height - overlay_height) / 2.0,
            width: overlay_width,
            height: overlay_height,
            header_height: self.tokens.px("settings-header-height"),
            row_height: self.tokens.px("settings-row-height"),
            theme_top: (height - overlay_height) / 2.0
                + self.tokens.px("settings-header-height")
                + 24.0,
            font_top: (height - overlay_height) / 2.0
                + self.tokens.px("settings-header-height")
                + 24.0
                + self.tokens.px("settings-row-height")
                + 28.0,
            line_top: (height - overlay_height) / 2.0
                + self.tokens.px("settings-header-height")
                + 24.0
                + self.tokens.px("settings-row-height")
                + 28.0
                + self.tokens.px("settings-row-height"),
            keyword_top: (height - overlay_height) / 2.0
                + self.tokens.px("settings-header-height")
                + 24.0
                + self.tokens.px("settings-row-height")
                + 28.0
                + self.tokens.px("settings-row-height") * 2.0
                + 10.0,
            shortcut_top: (height - overlay_height) / 2.0
                + self.tokens.px("settings-header-height")
                + 24.0
                + self.tokens.px("settings-row-height")
                + 28.0
                + self.tokens.px("settings-row-height") * 2.0
                + self.tokens.px("settings-row-height")
                + 42.0,
            shortcut_row_height: 28.0,
            shortcut_scroll: 0.0,
            column_width: (overlay_width - self.tokens.px("space-3") * 3.0) / 2.0,
            update_top: (height - overlay_height) / 2.0 + overlay_height - 74.0,
        }
    }

    pub fn status_target_at(
        &mut self,
        width: f32,
        status_top: f32,
        status_height: f32,
        x: f32,
        y: f32,
        model: &Model,
    ) -> Option<StatusTarget> {
        if y < status_top || y >= status_top + status_height {
            return None;
        }
        if (7.0..98.0).contains(&x) {
            return Some(StatusTarget::Position);
        }
        if (104.0..188.0).contains(&x) {
            return Some(StatusTarget::Selection);
        }
        if let Some(badge) = &model.update_badge {
            let badge_w = (self.measure(badge, 10.5, false).ok()? + 22.0).clamp(72.0, 180.0);
            if (194.0..194.0 + badge_w).contains(&x) {
                return Some(StatusTarget::Update);
            }
        }
        if (width - 58.0..width - 30.0).contains(&x) {
            return Some(StatusTarget::Settings);
        }
        if (width - 28.0..width - 4.0).contains(&x) {
            return Some(StatusTarget::Theme);
        }
        let document = model.document.as_ref()?;
        let mut item_right = width - 62.0;
        for (index, label) in document.status_items.iter().enumerate().rev() {
            let item_width = self.measure(label, 11.0, false).ok()? + 16.0;
            let item_x = item_right - item_width;
            if x >= item_x && x < item_right {
                return Some(StatusTarget::Info(index));
            }
            item_right = item_x - 4.0;
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_logo_mark(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        x: f32,
        y: f32,
        size: f32,
        dark: bool,
    ) -> windows::core::Result<()> {
        if self.d2d_factory.is_none() {
            self.d2d_factory = Some(unsafe { target.GetFactory()? });
        }
        if self.logo_top.is_none() {
            let factory = self.d2d_factory.as_ref().expect("factory initialized");
            self.logo_top = Some(build_filled_polygon(
                factory,
                &[(50.0, 15.0), (36.0, 22.0), (28.0, 38.0), (32.0, 34.0)],
            )?);
            self.logo_bot = Some(build_filled_polygon(
                factory,
                &[(50.0, 15.0), (44.0, 31.0), (28.0, 38.0), (34.0, 32.0)],
            )?);
        }
        let bg = self.tokens.color("logo-bg", dark);
        let border = self.tokens.color("logo-border", dark);
        let line = self.tokens.color("logo-line", dark);
        let nib_top = self.tokens.color("logo-nib-light", dark);
        let nib_bot = self.tokens.color("logo-nib-dark", dark);
        let caret = self.tokens.color("logo-caret", dark);
        let bar = (0xD8 << 24) | (nib_top & 0x00FF_FFFF);

        let scale = size / 64.0;
        let transform = windows_numerics::Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: x,
            M32: y,
        };
        unsafe { target.SetTransform(&transform) };

        // Outer squircle container (64x64 viewBox)
        fill_round_rect(target, brush, 2.0, 2.0, 60.0, 60.0, 15.0, bg)?;
        set_color(brush, border)?;
        let border_rect = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 2.0,
                top: 2.0,
                right: 62.0,
                bottom: 62.0,
            },
            radiusX: 15.0,
            radiusY: 15.0,
        };
        unsafe { target.DrawRoundedRectangle(&border_rect, &brush.0, 2.0, None) };

        // Left minimalist code lines
        fill_round_rect(target, brush, 13.0, 20.0, 14.0, 3.0, 1.5, line)?;
        fill_round_rect(target, brush, 13.0, 28.0, 10.0, 3.0, 1.5, line)?;
        fill_round_rect(target, brush, 13.0, 36.0, 17.0, 3.0, 1.5, line)?;

        // Two-tone faceted nib
        if let Some(top) = &self.logo_top {
            set_color(brush, nib_top)?;
            unsafe { target.FillGeometry(top, &brush.0, None) };
        }
        if let Some(bot) = &self.logo_bot {
            set_color(brush, nib_bot)?;
            unsafe { target.FillGeometry(bot, &brush.0, None) };
        }

        // Breather hole
        set_color(brush, bg)?;
        let hole = D2D1_ELLIPSE {
            point: Vector2 { X: 38.0, Y: 27.0 },
            radiusX: 2.3,
            radiusY: 2.3,
        };
        unsafe { target.FillEllipse(&hole, &brush.0) };

        // Vertical code caret & active line bar
        fill_round_rect(target, brush, 23.5, 40.0, 3.5, 12.0, 1.75, caret)?;
        fill_round_rect(target, brush, 30.0, 45.0, 18.0, 3.2, 1.6, bar)?;

        unsafe { target.SetTransform(&windows_numerics::Matrix3x2::identity()) };
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_welcome(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        editor_x: f32,
        editor_top: f32,
        width: f32,
        status_top: f32,
        model: &Model,
    ) -> windows::core::Result<()> {
        let ink = self.tokens.color("ink", model.dark);
        let ink_2 = self.tokens.color("ink-2", model.dark);
        let ink_3 = self.tokens.color("ink-3", model.dark);
        let edge = self.tokens.color("edge", model.dark);
        let raised = self.tokens.color("raised", model.dark);
        let center_x = (editor_x + width) / 2.0;
        let center_y = (editor_top + status_top) / 2.0 - 58.0;
        self.draw_logo_mark(
            target,
            brush,
            center_x - 26.0,
            center_y - 24.0,
            52.0,
            model.dark,
        )?;
        self.text_weight(
            target,
            brush,
            "Nib",
            center_x - 120.0,
            center_y + 34.0,
            240.0,
            34.0,
            24.0,
            ink,
            false,
            TextAlign::Center,
            600,
        )?;
        self.text(
            target,
            brush,
            "轻量、克制的 Windows 原生编辑器",
            center_x - 180.0,
            center_y + 66.0,
            360.0,
            22.0,
            12.0,
            ink_3,
            false,
            TextAlign::Center,
        )?;
        let hints = [
            ("Ctrl+O", "打开文件"),
            ("Ctrl+Shift+P", "命令面板"),
            ("Ctrl+F", "查找"),
        ];
        let mut x = center_x - 210.0;
        for (key, label) in hints {
            let key_width = self.measure(key, 10.0, true)? + 14.0;
            fill_round_rect(
                target,
                brush,
                x,
                center_y + 104.0,
                key_width,
                22.0,
                5.0,
                raised,
            )?;
            stroke_round_rect(
                target,
                brush,
                x,
                center_y + 104.0,
                key_width,
                22.0,
                5.0,
                edge,
            )?;
            self.text(
                target,
                brush,
                key,
                x,
                center_y + 104.0,
                key_width,
                22.0,
                10.0,
                ink_2,
                true,
                TextAlign::Center,
            )?;
            self.text(
                target,
                brush,
                label,
                x + key_width + 6.0,
                center_y + 104.0,
                86.0,
                22.0,
                11.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
            x += key_width + 92.0;
        }
        if !model.recent_files.is_empty() {
            self.text(
                target,
                brush,
                "最近文件",
                center_x - 210.0,
                center_y + 146.0,
                120.0,
                20.0,
                10.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
            for (index, name) in model.recent_files.iter().take(3).enumerate() {
                self.text(
                    target,
                    brush,
                    name,
                    center_x - 128.0 + index as f32 * 118.0,
                    center_y + 146.0,
                    116.0,
                    20.0,
                    10.5,
                    ink_2,
                    false,
                    TextAlign::Center,
                )?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_editor_region(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        view: &EditorPaneView<'_>,
        rect: EditorRect,
        damage_rows: Option<(usize, usize)>,
        full_frame: bool,
        welcome_model: Option<&Model>,
        dark: bool,
    ) -> windows::core::Result<()> {
        let editor_x = rect.left;
        let editor_top = rect.top;
        let editor_right = rect.right;
        let status_top = rect.bottom;
        let total_lines = view
            .document
            .map(|document| document.total_lines)
            .unwrap_or_else(|| {
                if view.mode == Mode::Virtual {
                    1_000_000
                } else {
                    1
                }
            });
        let gutter_w = gutter_width_for_lines(total_lines, self.tokens.px("gutter-width"));
        let line_h = editor_metrics(view.font_size).0;
        let hair = {
            let mut dpi_x = 96.0;
            let mut _dpi_y = 96.0;
            unsafe { target.GetDpi(&mut dpi_x, &mut _dpi_y) };
            1.0 / (dpi_x / 96.0)
        };
        let app = self.tokens.color("app", dark);
        let select = self.tokens.color("select", dark);
        let edge_soft = self.tokens.color("edge-soft", dark);
        let ink = self.tokens.color("ink", dark);
        let ink_3 = self.tokens.color("ink-3", dark);
        let selection = self.tokens.color("selection", dark);
        let brand = self.tokens.color("brand", dark);
        let warning = self.tokens.color("warning", dark);
        let danger = self.tokens.color("danger", dark);
        let syntax_comment = self.tokens.color("syntax-comment", dark);
        let syntax_keyword = self.tokens.color("syntax-keyword", dark);
        let syntax_string = self.tokens.color("syntax-string", dark);
        let syntax_number = self.tokens.color("syntax-number", dark);
        let syntax_type = self.tokens.color("syntax-type", dark);
        let syntax_function = self.tokens.color("syntax-function", dark);
        let syntax_property = self.tokens.color("syntax-property", dark);
        let syntax_constant = self.tokens.color("syntax-constant", dark);

        let welcome = view.document.is_some_and(|document| document.welcome);
        let content_top = editor_top + EDITOR_PAD_TOP;
        let content_bottom = (status_top - EDITOR_PAD_BOTTOM).max(content_top + line_h);
        let visible_rows = if welcome {
            0
        } else {
            visible_whole_rows(editor_top, status_top, line_h)
        };
        if let Some((first, last)) = damage_rows {
            let first_row = first.saturating_sub(view.top_line).min(visible_rows);
            let last_row = (last.saturating_sub(view.top_line) + 1).min(visible_rows);
            let band_top = content_top + first_row as f32 * line_h;
            let band_bottom = (content_top + last_row as f32 * line_h).min(content_bottom);
            fill_rect(
                target,
                brush,
                editor_x,
                band_top,
                editor_right - editor_x,
                (band_bottom - band_top).max(0.0),
                app,
            )?;
            if !welcome {
                hairline_v(
                    target,
                    brush,
                    editor_x + gutter_w,
                    band_top,
                    (band_bottom - band_top).max(0.0),
                    hair,
                    edge_soft,
                )?;
            }
        } else {
            fill_rect(
                target,
                brush,
                editor_x,
                editor_top,
                editor_right - editor_x,
                status_top - editor_top,
                app,
            )?;
            if !welcome {
                hairline_v(
                    target,
                    brush,
                    editor_x + gutter_w,
                    content_top,
                    (content_bottom - content_top).max(0.0),
                    hair,
                    edge_soft,
                )?;
            }
        }
        let font_size = view.font_size;
        let advance = match font_size.round() as i32 {
            10 => self.tokens.px("editor-advance-10"),
            11 => self.tokens.px("editor-advance-11"),
            12 => self.tokens.px("editor-advance-12"),
            15 => self.tokens.px("editor-advance-15"),
            _ => self.tokens.px("editor-mono-advance"),
        };
        let guide_offset = if view.line_width > 0 {
            view.line_width as f32 * advance
        } else {
            0.0
        };
        let code_left = editor_x + gutter_w + EDITOR_CODE_GAP;
        let code_w = (editor_right - code_left - EDITOR_PAD_RIGHT).max(1.0);
        let scroll_x = view.scroll_x.max(0.0);
        let origin_x = code_left - scroll_x;
        let guide_x = origin_x + guide_offset;
        if !welcome
            && view.line_width > 0
            && guide_x > editor_x + gutter_w
            && guide_x < editor_right - 8.0
        {
            let (guide_top, guide_bottom) = if let Some((first, last)) = damage_rows {
                let first_row = first.saturating_sub(view.top_line).min(visible_rows);
                let last_row = (last.saturating_sub(view.top_line) + 1).min(visible_rows);
                (
                    content_top + first_row as f32 * line_h,
                    (content_top + last_row as f32 * line_h).min(content_bottom),
                )
            } else {
                (content_top, content_bottom)
            };
            unsafe {
                target.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: editor_x + gutter_w,
                        top: guide_top,
                        right: editor_right,
                        bottom: guide_bottom,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            let mut guide_y = guide_top;
            while guide_y < guide_bottom {
                let segment = (guide_bottom - guide_y).min(5.0);
                fill_rect(target, brush, guide_x, guide_y, hair, segment, edge_soft)?;
                guide_y += 9.0;
            }
            unsafe { target.PopAxisAlignedClip() };
        }
        for row in 0..visible_rows {
            let index = view.top_line + row;
            let logical_line = view
                .document
                .map(|document| {
                    document
                        .logical_lines
                        .get(row)
                        .copied()
                        .unwrap_or(usize::MAX)
                })
                .unwrap_or(index);
            let segment_start = view
                .document
                .and_then(|document| document.segment_starts.get(row).copied())
                .unwrap_or(0);
            let empty_row = view.document.is_some() && logical_line == usize::MAX;
            let segment_last = view
                .document
                .and_then(|document| document.segment_last.get(row).copied())
                .unwrap_or(true);
            if let Some((first, last)) = damage_rows {
                if index < first || index > last {
                    continue;
                }
            }
            let y = content_top + row as f32 * line_h;
            if y + line_h > content_bottom + 0.5 {
                break;
            }
            let document_line = view
                .document
                .and_then(|document| document.lines.get(row))
                .cloned();
            let line = document_line.unwrap_or_else(|| {
                if view.active_line == Some(index) {
                    view.active_text.to_string()
                } else {
                    line_text(view.mode, index)
                }
            });
            let line_chars = line.chars().count();
            let syntax = view
                .document
                .and_then(|document| document.syntax.get(row))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let line_tone = syntax
                .iter()
                .filter_map(|span| alert_tone(span.style, brand, warning, danger))
                .max_by_key(|tone| tone.rank);
            let adjusted_syntax;
            let syntax = if segment_start == 0 && segment_last {
                syntax
            } else {
                let segment_end = segment_start + line_chars;
                adjusted_syntax = syntax
                    .iter()
                    .filter_map(|span| {
                        let start = span.start.max(segment_start);
                        let end = span.end.min(segment_end);
                        (start < end).then_some(StyleSpan {
                            start: start - segment_start,
                            end: end - segment_start,
                            style: span.style,
                        })
                    })
                    .collect::<Vec<_>>();
                adjusted_syntax.as_slice()
            };
            let active = !empty_row
                && view
                    .document
                    .map(|document| document.cursor.0 == logical_line)
                    .unwrap_or(view.active_line == Some(logical_line));
            if active {
                fill_rect(
                    target,
                    brush,
                    editor_x,
                    y,
                    editor_right - editor_x,
                    line_h,
                    select,
                )?;
            }
            if let Some(tone) = line_tone {
                fill_rect(
                    target,
                    brush,
                    editor_x + gutter_w,
                    y,
                    (editor_right - editor_x - gutter_w).max(1.0),
                    line_h,
                    tone.line,
                )?;
                fill_rect(
                    target,
                    brush,
                    editor_x + gutter_w - 2.0,
                    y,
                    2.0,
                    line_h,
                    tone.rail,
                )?;
            }
            if segment_start == 0 && !empty_row {
                unsafe {
                    target.PushAxisAlignedClip(
                        &D2D_RECT_F {
                            left: editor_x,
                            top: content_top,
                            right: editor_x + gutter_w,
                            bottom: content_bottom,
                        },
                        D2D1_ANTIALIAS_MODE_ALIASED,
                    );
                }
                self.text_weight(
                    target,
                    brush,
                    &format!("{}", logical_line + 1),
                    editor_x + 6.0,
                    y,
                    (gutter_w - 28.0).max(1.0),
                    line_h,
                    self.tokens.px("line-number-size"),
                    if active { ink } else { ink_3 },
                    true,
                    TextAlign::Trailing,
                    if active { 500 } else { 400 },
                )?;
                if let Some(collapsed) = view
                    .document
                    .and_then(|document| document.fold_markers.get(&logical_line))
                    .copied()
                {
                    self.icon(
                        target,
                        brush,
                        if collapsed {
                            Icon::ChevronRight
                        } else {
                            Icon::ChevronDown
                        },
                        editor_x + gutter_w - 10.0,
                        y + line_h / 2.0,
                        8.0,
                        if active { ink } else { ink_3 },
                        tokens_stroke(&self.tokens),
                    )?;
                }
                unsafe { target.PopAxisAlignedClip() };
            }
            unsafe {
                target.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: editor_x + gutter_w,
                        top: content_top,
                        right: code_left + code_w,
                        bottom: content_bottom,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            if let Some(document) = view.document {
                if let Some(((start_line, start_col), (end_line, end_col))) = document.selection {
                    if !empty_row && logical_line >= start_line && logical_line <= end_line {
                        let segment_end = segment_start + line_chars;
                        let start = if logical_line == start_line {
                            start_col
                        } else {
                            0
                        };
                        let end = if logical_line == end_line {
                            end_col
                        } else {
                            usize::MAX
                        };
                        let local_start = start.max(segment_start) - segment_start;
                        let local_end = end
                            .min(segment_end)
                            .saturating_sub(segment_start)
                            .min(line_chars);
                        if local_start < local_end {
                            let prefix = char_prefix(&line, local_start);
                            let selected = char_slice(&line, local_start, local_end);
                            let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                            let selected_w =
                                self.mono_text_advance(&selected, font_size, advance)?;
                            fill_rect(
                                target,
                                brush,
                                origin_x + prefix_w,
                                y,
                                selected_w.max(hair),
                                line_h,
                                selection,
                            )?;
                        }
                    }
                }
            }
            if let Some(((start_line, start_col), (end_line, end_col))) = view.column_selection {
                let first_line = start_line.min(end_line);
                let last_line = start_line.max(end_line);
                if !empty_row && logical_line >= first_line && logical_line <= last_line {
                    let segment_end = segment_start + line_chars;
                    let start = start_col.min(end_col).max(segment_start);
                    let end = start_col.max(end_col).min(segment_end);
                    let local_start = start.saturating_sub(segment_start).min(line_chars);
                    let local_end = end.saturating_sub(segment_start).min(line_chars);
                    if local_start < local_end {
                        let prefix = char_prefix(&line, local_start);
                        let selected = char_slice(&line, local_start, local_end);
                        let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                        let selected_w = self.mono_text_advance(&selected, font_size, advance)?;
                        fill_rect(
                            target,
                            brush,
                            origin_x + prefix_w,
                            y,
                            selected_w.max(hair),
                            line_h,
                            selection,
                        )?;
                    }
                }
            }
            let indent_columns = if segment_start == 0 {
                line.chars()
                    .take_while(|character| *character == ' ')
                    .count()
            } else {
                0
            };
            if indent_columns >= 4 {
                for column in (4..=indent_columns).step_by(4) {
                    if column >= view.line_width.max(1) {
                        break;
                    }
                    fill_rect(
                        target,
                        brush,
                        origin_x + (column as f32 - 0.5) * advance,
                        y,
                        hair,
                        line_h,
                        edge_soft,
                    )?;
                }
            }
            let layout_w = (code_w + scroll_x + 4096.0).max(code_w);
            self.code_line(
                target,
                brush,
                &line,
                syntax,
                origin_x,
                y,
                layout_w,
                line_h,
                font_size,
                advance,
                ink,
                [
                    syntax_comment,
                    syntax_keyword,
                    syntax_string,
                    syntax_number,
                    syntax_type,
                    syntax_function,
                    syntax_property,
                    syntax_constant,
                ],
                [brand, warning, danger],
            )?;
            if let Some(((start_line, start_column), (end_line, end_column))) =
                view.bracket_match.filter(|_| !empty_row)
            {
                for (column, line_index) in [(start_column, start_line), (end_column, end_line)] {
                    if line_index != logical_line || column < segment_start {
                        continue;
                    }
                    let local_column = column - segment_start;
                    if local_column > line_chars {
                        continue;
                    }
                    let prefix = char_prefix(&line, local_column);
                    let bracket = char_slice(&line, local_column, local_column.saturating_add(1));
                    let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                    let bracket_w = self.mono_text_advance(&bracket, font_size, advance)?;
                    fill_round_rect(
                        target,
                        brush,
                        origin_x + prefix_w - 1.0,
                        y + 3.0,
                        bracket_w.max(hair) + 2.0,
                        line_h - 6.0,
                        4.0,
                        select,
                    )?;
                    set_color(brush, brand)?;
                    fill_rect(
                        target,
                        brush,
                        origin_x + prefix_w,
                        y + line_h - 3.0,
                        bracket_w.max(hair),
                        hair,
                        brand,
                    )?;
                }
            }
            let cursor_column = view
                .document
                .map(|document| document.cursor.1)
                .unwrap_or_else(|| segment_start + line_chars);
            let caret_here = view.editor_focused
                && !empty_row
                && active
                && cursor_column >= segment_start
                && (cursor_column < segment_start + line_chars
                    || (cursor_column == segment_start + line_chars && segment_last));
            if caret_here {
                let caret_column = cursor_column.saturating_sub(segment_start);
                let prefix = char_prefix(&line, caret_column);
                let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                let mut caret_x = origin_x + prefix_w;
                let composition = view
                    .document
                    .and_then(|document| document.composition)
                    .or_else(|| {
                        view.composition.map(|(start, end)| {
                            let utf16: Vec<u16> = line.encode_utf16().collect();
                            let start = start.min(utf16.len());
                            let end = end.clamp(start, utf16.len());
                            let prefix = String::from_utf16_lossy(&utf16[..start]);
                            let marked = String::from_utf16_lossy(&utf16[start..end]);
                            (
                                prefix.chars().count(),
                                prefix.chars().count() + marked.chars().count(),
                            )
                        })
                    });
                if let Some((start, end)) = composition.filter(|(start, end)| {
                    *start >= segment_start && *end <= segment_start + line_chars
                }) {
                    let start = start - segment_start;
                    let end = end - segment_start;
                    let start = start.min(line_chars);
                    let end = end.clamp(start, line_chars);
                    let prefix = char_prefix(&line, start);
                    let marked = char_slice(&line, start, end);
                    let prefix_w = self.measure(&prefix, font_size, true)?;
                    let marked_w = self.measure(&marked, font_size, true)?;
                    set_color(brush, brand)?;
                    fill_rect(
                        target,
                        brush,
                        origin_x + prefix_w,
                        y + line_h - 3.0,
                        marked_w.max(hair),
                        hair,
                        brand,
                    )?;
                }
                if !view.preedit.is_empty() {
                    self.text(
                        target,
                        brush,
                        view.preedit,
                        caret_x,
                        y,
                        (layout_w - prefix_w).max(1.0),
                        line_h,
                        font_size,
                        brand,
                        true,
                        TextAlign::Leading,
                    )?;
                    let preedit_w = self.measure(view.preedit, font_size, true)?;
                    set_color(brush, brand)?;
                    fill_rect(
                        target,
                        brush,
                        caret_x,
                        y + line_h - 3.0,
                        preedit_w,
                        hair,
                        brand,
                    )?;
                    caret_x += preedit_w;
                }
                set_color(brush, brand)?;
                fill_rect(
                    target,
                    brush,
                    caret_x,
                    y + 3.0,
                    self.tokens.px("caret-width"),
                    line_h - 6.0,
                    brand,
                )?;
            }
            if let Some(document) = view.document.filter(|_| view.editor_focused) {
                for (extra_line, extra_column) in &document.extra_cursors {
                    if *extra_line != logical_line
                        || *extra_column < segment_start
                        || *extra_column > segment_start + line_chars
                        || (*extra_column == segment_start + line_chars && !segment_last)
                    {
                        continue;
                    }
                    let prefix = char_prefix(&line, *extra_column - segment_start);
                    let prefix_w = self.measure(&prefix, font_size, true)?;
                    set_color(brush, brand)?;
                    fill_rect(
                        target,
                        brush,
                        origin_x + prefix_w,
                        y + 3.0,
                        self.tokens.px("caret-width"),
                        line_h - 6.0,
                        brand,
                    )?;
                }
            }
            unsafe { target.PopAxisAlignedClip() };
        }

        if full_frame {
            if let Some(document) = view.document {
                if document.welcome {
                    if let Some(model) = welcome_model {
                        self.draw_welcome(
                            target,
                            brush,
                            editor_x,
                            editor_top,
                            editor_right,
                            status_top,
                            model,
                        )?;
                    }
                }
                let total = document.total_rows.max(document.total_lines.min(1));
                if !welcome && total > visible_rows {
                    let track_top = editor_top + 6.0;
                    let track_height = (status_top - 14.0 - track_top).max(1.0);
                    let thumb_height = (track_height * visible_rows as f32 / total as f32)
                        .max(self.tokens.px("scrollbar-min-thumb"))
                        .min(track_height);
                    let max_scroll = total.saturating_sub(visible_rows) as f32;
                    let fraction = (view.top_line.min(max_scroll as usize) as f32
                        / max_scroll.max(1.0))
                    .clamp(0.0, 1.0);
                    let thumb_top = track_top + (track_height - thumb_height) * fraction;
                    let thumb_width = if view.scrollbar_hover { 6.0 } else { 4.0 };
                    let thumb_x = editor_right - thumb_width - 4.0;
                    let thumb_color = self.tokens.color("scrollbar-thumb", dark);
                    fill_round_rect(
                        target,
                        brush,
                        thumb_x,
                        thumb_top,
                        thumb_width,
                        thumb_height,
                        thumb_width / 2.0,
                        thumb_color,
                    )?;
                }
                if !welcome && view.max_scroll_x > 0.5 {
                    let track_left = editor_x + gutter_w + 6.0;
                    let track_width = (editor_right - 14.0 - track_left).max(1.0);
                    let content_width = code_w + view.max_scroll_x;
                    let thumb_width = (track_width * (code_w / content_width))
                        .max(self.tokens.px("scrollbar-min-thumb"))
                        .min(track_width);
                    let fraction = (scroll_x / view.max_scroll_x).clamp(0.0, 1.0);
                    let thumb_left = track_left + (track_width - thumb_width) * fraction;
                    let thumb_height = if view.hscrollbar_hover { 6.0 } else { 4.0 };
                    let thumb_y = status_top - thumb_height - 4.0;
                    let thumb_color = self.tokens.color("scrollbar-thumb", dark);
                    fill_round_rect(
                        target,
                        brush,
                        thumb_left,
                        thumb_y,
                        thumb_width,
                        thumb_height,
                        thumb_height / 2.0,
                        thumb_color,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn draw_inner(
        &mut self,
        target: &ID2D1RenderTarget,
        width: f32,
        height: f32,
        model: &Model,
    ) -> windows::core::Result<()> {
        let mut dpi_x = 96.0;
        let mut _dpi_y = 96.0;
        unsafe { target.GetDpi(&mut dpi_x, &mut _dpi_y) };
        let scale = dpi_x / 96.0;
        let hair = 1.0 / scale;
        let chrome = self.tokens.color("chrome", model.dark);
        let app = self.tokens.color("app", model.dark);
        let panel = self.tokens.color("panel", model.dark);
        let raised = self.tokens.color("raised", model.dark);
        let hover = self.tokens.color("hover", model.dark);
        let edge = self.tokens.color("edge", model.dark);
        let edge_soft = self.tokens.color("edge-soft", model.dark);
        let ink = self.tokens.color("ink", model.dark);
        let ink_2 = self.tokens.color("ink-2", model.dark);
        let ink_3 = self.tokens.color("ink-3", model.dark);
        let brand = self.tokens.color("brand", model.dark);
        let select = self.tokens.color("select", model.dark);
        let selection = self.tokens.color("selection", model.dark);
        let danger = self.tokens.color("danger", model.dark);
        let on_danger = self.tokens.color("on-danger", model.dark);
        let syntax_comment = self.tokens.color("syntax-comment", model.dark);
        let syntax_keyword = self.tokens.color("syntax-keyword", model.dark);
        let syntax_string = self.tokens.color("syntax-string", model.dark);
        let syntax_number = self.tokens.color("syntax-number", model.dark);
        let syntax_type = self.tokens.color("syntax-type", model.dark);
        let syntax_function = self.tokens.color("syntax-function", model.dark);
        let syntax_property = self.tokens.color("syntax-property", model.dark);
        let syntax_constant = self.tokens.color("syntax-constant", model.dark);
        let warning = self.tokens.color("warning", model.dark);

        let brush = self.brush(target)?;
        unsafe {
            target.SetTransform(&windows_numerics::Matrix3x2::identity());
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        let title_h = self.tokens.px("titlebar-height");
        let activity_w = self.tokens.px("activity-width");
        let sidebar_w = if model.sidebar_visible {
            model.sidebar_width.clamp(160.0, 420.0)
        } else {
            0.0
        };
        let tabbar_h = self.tokens.px("tabbar-height");
        let status_h = self.tokens.px("status-height");
        let total_lines = model
            .document
            .as_ref()
            .map(|document| document.total_lines)
            .unwrap_or_else(|| {
                if model.mode == Mode::Virtual {
                    1_000_000
                } else {
                    1
                }
            });
        let gutter_w = gutter_width_for_lines(total_lines, self.tokens.px("gutter-width"));
        let line_h = editor_metrics(model.font_size).0;
        let status_top = height - status_h;
        let editor_top = title_h + tabbar_h;
        let editor_x = activity_w + sidebar_w;
        let sidebar_x = activity_w;
        let editor_focused = editor_has_focus(model);

        let full_frame = self.damage_rows.is_none();
        if full_frame {
            fill_rect(target, &brush, 0.0, 0.0, width, height, app)?;

            // Title bar with integrated tabs (Portix-style single top bar).
            fill_rect(target, &brush, 0.0, 0.0, width, title_h, chrome)?;
            self.draw_logo_mark(
                target,
                &brush,
                12.0,
                (title_h - 20.0) / 2.0,
                20.0,
                model.dark,
            )?;
            self.text_weight(
                target,
                &brush,
                "Nib",
                38.0,
                0.0,
                42.0,
                title_h,
                13.0,
                ink,
                false,
                TextAlign::Leading,
                600,
            )?;
            set_color(&brush, edge)?;
            fill_rect(
                target,
                &brush,
                84.0,
                (title_h - 14.0) / 2.0,
                hair,
                14.0,
                edge,
            )?;
            let file_name = model
                .document
                .as_ref()
                .map(|document| document.title.clone())
                .unwrap_or_else(|| {
                    match model.mode {
                        Mode::Virtual => "1M-lines.txt",
                        Mode::Ime => "ime.txt",
                        Mode::Shell => "main.rs",
                    }
                    .to_string()
                });
            let tab_h = self.tokens.px("tab-height");
            let tab_y = (title_h - tab_h) / 2.0;
            let gap = self.tokens.px("space-1");
            let (strip_left, strip_right) = tab_strip_bounds(width);
            let plus_x = if model.tabs.is_empty() {
                let tab_w = self
                    .tokens
                    .px("tab-width")
                    .min((strip_right - strip_left).max(96.0));
                self.tab(
                    target, &brush, strip_left, tab_y, tab_w, tab_h, &file_name, true, false, true,
                    false, raised, brand, warning, edge, edge_soft, hover, ink, ink_2, ink_3,
                )?;
                tab_plus_x(strip_left, strip_right, 1, tab_w, gap, 0.0)
            } else {
                let tab_w = tab_width(strip_right - strip_left, model.tabs.len());
                let clip = D2D_RECT_F {
                    left: strip_left,
                    top: 0.0,
                    right: strip_right,
                    bottom: title_h,
                };
                unsafe {
                    target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                }
                let mut next_tab_x = strip_left - model.tab_scroll;
                for (index, tab) in model.tabs.iter().enumerate() {
                    if next_tab_x > strip_right {
                        break;
                    }
                    if next_tab_x + tab_w < strip_left {
                        next_tab_x += tab_w + gap;
                        continue;
                    }
                    let hovered = model.hover_tab == Some(index);
                    let show_close = tab.active || hovered;
                    let close_hover = hovered && model.hover_tab_close;
                    self.tab(
                        target,
                        &brush,
                        next_tab_x,
                        tab_y,
                        tab_w,
                        tab_h,
                        &tab.title,
                        tab.active,
                        tab.dirty,
                        show_close,
                        close_hover,
                        raised,
                        brand,
                        warning,
                        edge,
                        edge_soft,
                        hover,
                        ink,
                        ink_2,
                        ink_3,
                    )?;
                    next_tab_x += tab_w + gap;
                }
                unsafe {
                    target.PopAxisAlignedClip();
                }
                tab_plus_x(
                    strip_left,
                    strip_right,
                    model.tabs.len(),
                    tab_w,
                    gap,
                    model.tab_scroll,
                )
            };
            let plus_cx = plus_x + TAB_PLUS_WIDTH / 2.0;
            let plus_cy = title_h / 2.0;
            let plus_stroke = tokens_stroke(&self.tokens);
            fill_round_rect(
                target,
                &brush,
                plus_cx - 5.0,
                plus_cy - plus_stroke / 2.0,
                10.0,
                plus_stroke,
                plus_stroke / 2.0,
                ink_3,
            )?;
            fill_round_rect(
                target,
                &brush,
                plus_cx - plus_stroke / 2.0,
                plus_cy - 5.0,
                plus_stroke,
                10.0,
                plus_stroke / 2.0,
                ink_3,
            )?;

            let title_hover = model.title_hover;
            let title_pressed = model.title_pressed;
            for (action, icon) in [
                (
                    TitleAction::Theme,
                    if model.dark { Icon::Sun } else { Icon::Moon },
                ),
                (TitleAction::Search, Icon::Search),
            ] {
                let (x, _, button_width, _) = title_action_rect(action, width, title_h);
                let pressed = title_pressed == Some(action);
                let hovered = title_hover == Some(action);
                if pressed || hovered {
                    fill_round_rect(
                        target,
                        &brush,
                        x + 2.0,
                        6.0,
                        button_width - 4.0,
                        title_h - 12.0,
                        5.0,
                        if pressed { select } else { hover },
                    )?;
                }
                self.icon(
                    target,
                    &brush,
                    icon,
                    x + button_width / 2.0,
                    title_h / 2.0 + if pressed { 1.0 } else { 0.0 },
                    14.0,
                    if pressed || hovered { ink } else { ink_3 },
                    tokens_stroke(&self.tokens),
                )?;
            }
            set_color(&brush, edge)?;
            canvas_vline(target, &brush, width - 108.0, 12.0, 16.0, hair, edge)?;
            for action in [TitleAction::Minimize, TitleAction::Maximize] {
                let (x, _, button_width, _) = title_action_rect(action, width, title_h);
                if title_hover == Some(action) {
                    fill_rect(
                        target,
                        &brush,
                        x + 1.0,
                        6.0,
                        button_width - 2.0,
                        title_h - 12.0,
                        hover,
                    )?;
                }
            }
            self.icon(
                target,
                &brush,
                Icon::Minimize,
                width - 90.0,
                title_h / 2.0,
                11.0,
                if title_hover == Some(TitleAction::Minimize) {
                    ink
                } else {
                    ink_3
                },
                tokens_stroke(&self.tokens),
            )?;
            self.icon(
                target,
                &brush,
                if model.maximized {
                    Icon::Restore
                } else {
                    Icon::Maximize
                },
                width - 54.0,
                title_h / 2.0,
                10.0,
                if title_hover == Some(TitleAction::Maximize) {
                    ink
                } else {
                    ink_3
                },
                tokens_stroke(&self.tokens),
            )?;
            if title_hover == Some(TitleAction::Close) {
                let (x, _, button_width, _) = title_action_rect(TitleAction::Close, width, title_h);
                fill_round_rect(
                    target,
                    &brush,
                    x + 2.0,
                    6.0,
                    button_width - 4.0,
                    title_h - 12.0,
                    5.0,
                    danger,
                )?;
            }
            self.icon(
                target,
                &brush,
                Icon::Close,
                width - 18.0,
                title_h / 2.0,
                10.0,
                if title_hover == Some(TitleAction::Close) {
                    on_danger
                } else {
                    ink_3
                },
                tokens_stroke(&self.tokens),
            )?;
            hairline_h(target, &brush, 0.0, title_h, width, hair, edge)?;

            // Activity rail (Portix-style airy white/canvas rail).
            fill_rect(
                target,
                &brush,
                0.0,
                title_h,
                activity_w,
                status_top - title_h,
                app,
            )?;
            let item = 32.0;
            let item_x = (activity_w - item) / 2.0;
            let item_y = title_h + 8.0;
            let activity_items = [
                (0usize, item_y + item / 2.0, Icon::Explorer),
                (1usize, item_y + item + 18.0, Icon::Command),
                (2usize, item_y + 2.0 * item + 20.0, Icon::Panel),
            ];
            for (idx, cy, icon) in activity_items {
                let is_active = idx == 0 && model.sidebar_visible;
                let hovered = model.ui_hover == Some(UiButton::Activity(idx));
                let pressed = model.ui_pressed == Some(UiButton::Activity(idx));
                if is_active || hovered || pressed {
                    fill_round_rect(
                        target,
                        &brush,
                        item_x,
                        cy - item / 2.0,
                        item,
                        item,
                        6.0,
                        if pressed || is_active { select } else { hover },
                    )?;
                }
                self.icon(
                    target,
                    &brush,
                    icon,
                    activity_w / 2.0,
                    cy + if pressed { 1.0 } else { 0.0 },
                    16.0,
                    if is_active || hovered || pressed {
                        ink
                    } else {
                        ink_3
                    },
                    tokens_stroke(&self.tokens),
                )?;
                if is_active {
                    set_color(&brush, brand)?;
                    fill_round_rect(target, &brush, 0.0, cy - 9.0, 2.0, 18.0, 1.0, brand)?;
                }
            }
            let bottom_item_y = status_top - 40.0;
            hairline_h(
                target,
                &brush,
                8.0,
                bottom_item_y - 4.0,
                activity_w - 16.0,
                hair,
                edge_soft,
            )?;
            let settings_hovered = model.ui_hover == Some(UiButton::Activity(3));
            let settings_pressed = model.ui_pressed == Some(UiButton::Activity(3));
            if settings_hovered || settings_pressed {
                fill_round_rect(
                    target,
                    &brush,
                    item_x,
                    bottom_item_y,
                    item,
                    item,
                    6.0,
                    if settings_pressed { select } else { hover },
                )?;
            }
            self.icon(
                target,
                &brush,
                Icon::Settings,
                activity_w / 2.0,
                bottom_item_y + 16.0 + if settings_pressed { 1.0 } else { 0.0 },
                16.0,
                if settings_hovered || settings_pressed {
                    ink
                } else {
                    ink_3
                },
                tokens_stroke(&self.tokens),
            )?;
            hairline_v(
                target,
                &brush,
                activity_w,
                title_h,
                status_top - title_h,
                hair,
                edge,
            )?;

            // Sidebar.
            if model.sidebar_visible {
                fill_rect(
                    target,
                    &brush,
                    sidebar_x,
                    title_h,
                    sidebar_w,
                    status_top - title_h,
                    panel,
                )?;
                if let Some(search) = &model.project_search {
                    self.draw_project_search(
                        target, &brush, model, search, sidebar_x, sidebar_w, title_h, status_top,
                    )?;
                } else {
                    self.text_weight(
                        target,
                        &brush,
                        "资源管理器",
                        sidebar_x + 12.0,
                        title_h,
                        130.0,
                        32.0,
                        11.0,
                        ink_2,
                        false,
                        TextAlign::Leading,
                        600,
                    )?;
                    for (idx, cx, icon, size) in [
                        (0usize, sidebar_x + sidebar_w - 86.0, Icon::NewFile, 13.0),
                        (1usize, sidebar_x + sidebar_w - 60.0, Icon::Refresh, 12.0),
                        (2usize, sidebar_x + sidebar_w - 34.0, Icon::Panel, 13.0),
                    ] {
                        let hovered = model.ui_hover == Some(UiButton::SidebarAction(idx));
                        let pressed = model.ui_pressed == Some(UiButton::SidebarAction(idx));
                        if hovered || pressed {
                            fill_round_rect(
                                target,
                                &brush,
                                cx - 12.0,
                                title_h + 4.0,
                                24.0,
                                24.0,
                                5.0,
                                if pressed { select } else { hover },
                            )?;
                        }
                        self.icon(
                            target,
                            &brush,
                            icon,
                            cx,
                            title_h + 16.0 + if pressed { 1.0 } else { 0.0 },
                            size,
                            if hovered || pressed { ink } else { ink_3 },
                            tokens_stroke(&self.tokens),
                        )?;
                    }

                    let filter_x = sidebar_x + 8.0;
                    let filter_y = SIDEBAR_FILTER_Y;
                    let filter_w = sidebar_w - 16.0;
                    let filter_h = SIDEBAR_FILTER_H;
                    let filter_border = if model.tree_filter_focus { brand } else { edge };
                    fill_round_rect(
                        target,
                        &brush,
                        filter_x,
                        filter_y,
                        filter_w,
                        filter_h,
                        6.0,
                        filter_border,
                    )?;
                    fill_round_rect(
                        target,
                        &brush,
                        filter_x + hair,
                        filter_y + hair,
                        filter_w - hair * 2.0,
                        filter_h - hair * 2.0,
                        5.0,
                        app,
                    )?;
                    self.icon(
                        target,
                        &brush,
                        Icon::Filter,
                        filter_x + 14.0,
                        filter_y + 14.0,
                        12.0,
                        ink_3,
                        tokens_stroke(&self.tokens),
                    )?;
                    let filter_text = if model.tree_filter.is_empty() {
                        "筛选文件…"
                    } else {
                        model.tree_filter.as_str()
                    };
                    self.text(
                        target,
                        &brush,
                        filter_text,
                        filter_x + 27.0,
                        filter_y,
                        filter_w - 52.0,
                        filter_h,
                        11.5,
                        if model.tree_filter.is_empty() {
                            ink_3
                        } else {
                            ink
                        },
                        false,
                        TextAlign::Leading,
                    )?;
                    if !model.tree_filter.is_empty() {
                        self.icon(
                            target,
                            &brush,
                            Icon::Close,
                            filter_x + filter_w - 15.0,
                            filter_y + 14.0,
                            9.0,
                            ink_3,
                            tokens_stroke(&self.tokens),
                        )?;
                    }

                    unsafe {
                        target.PushAxisAlignedClip(
                            &D2D_RECT_F {
                                left: sidebar_x + 4.0,
                                top: SIDEBAR_TREE_Y,
                                right: sidebar_x + sidebar_w - 4.0,
                                bottom: status_top,
                            },
                            D2D1_ANTIALIAS_MODE_ALIASED,
                        );
                    }
                    if model.tree_entries.is_empty() {
                        self.text(
                            target,
                            &brush,
                            if model.tree_filter.is_empty() {
                                "目录为空"
                            } else {
                                "没有匹配的文件"
                            },
                            sidebar_x + 16.0,
                            SIDEBAR_TREE_Y + 6.0,
                            sidebar_w - 32.0,
                            22.0,
                            11.0,
                            ink_3,
                            false,
                            TextAlign::Leading,
                        )?;
                    }
                    for (index, entry) in model.tree_entries.iter().enumerate() {
                        let row_y = SIDEBAR_TREE_Y + index as f32 * SIDEBAR_ROW_H;
                        if row_y + SIDEBAR_ROW_H > status_top {
                            break;
                        }
                        let x = sidebar_x + 12.0 + entry.depth as f32 * 14.0;
                        if entry.directory {
                            self.icon(
                                target,
                                &brush,
                                if entry.expanded {
                                    Icon::ChevronDown
                                } else {
                                    Icon::ChevronRight
                                },
                                x + 3.0,
                                row_y + 12.0,
                                8.0,
                                ink_3,
                                tokens_stroke(&self.tokens),
                            )?;
                        }
                        let icon_x = x + 14.0;
                        let icon_color = if entry.directory {
                            ink_3
                        } else {
                            file_icon_color(&self.tokens, &entry.name, model.dark)
                        };
                        if entry.active {
                            fill_round_rect(
                                target,
                                &brush,
                                sidebar_x + 4.0,
                                row_y,
                                sidebar_w - 8.0,
                                SIDEBAR_ROW_H,
                                4.0,
                                select,
                            )?;
                        }
                        if entry.directory {
                            self.icon(
                                target,
                                &brush,
                                Icon::Folder,
                                icon_x,
                                row_y + 12.0,
                                13.0,
                                icon_color,
                                tokens_stroke(&self.tokens),
                            )?;
                        } else {
                            self.icon(
                                target,
                                &brush,
                                Icon::File,
                                icon_x,
                                row_y + 12.0,
                                12.0,
                                icon_color,
                                tokens_stroke(&self.tokens),
                            )?;
                        }
                        self.text_ellipsis_weight(
                            target,
                            &brush,
                            &entry.name,
                            icon_x + 11.0,
                            row_y,
                            sidebar_x + sidebar_w - icon_x - 18.0,
                            SIDEBAR_ROW_H,
                            11.5,
                            if entry.active { ink } else { ink_2 },
                            false,
                            TextAlign::Leading,
                            if entry.active { 500 } else { 400 },
                        )?;
                    }
                    unsafe { target.PopAxisAlignedClip() };
                }
                hairline_v(
                    target,
                    &brush,
                    sidebar_x + sidebar_w,
                    title_h,
                    status_top - title_h,
                    hair,
                    edge,
                )?;
            }
        }

        if model.split.is_none() {
            // Editor.
            let welcome = model
                .document
                .as_ref()
                .is_some_and(|document| document.welcome);
            let content_top = editor_top + EDITOR_PAD_TOP;
            let content_bottom = (status_top - EDITOR_PAD_BOTTOM).max(content_top + line_h);
            let visible_rows = if welcome {
                0
            } else {
                visible_whole_rows(editor_top, status_top, line_h)
            };
            if let Some((first, last)) = self.damage_rows {
                let first_row = first.saturating_sub(model.top_line).min(visible_rows);
                let last_row = (last.saturating_sub(model.top_line) + 1).min(visible_rows);
                let band_top = content_top + first_row as f32 * line_h;
                let band_bottom = (content_top + last_row as f32 * line_h).min(content_bottom);
                fill_rect(
                    target,
                    &brush,
                    editor_x,
                    band_top,
                    width - editor_x,
                    (band_bottom - band_top).max(0.0),
                    app,
                )?;
                if !welcome {
                    hairline_v(
                        target,
                        &brush,
                        editor_x + gutter_w,
                        band_top,
                        (band_bottom - band_top).max(0.0),
                        hair,
                        edge_soft,
                    )?;
                }
            } else {
                fill_rect(
                    target,
                    &brush,
                    editor_x,
                    editor_top,
                    width - editor_x,
                    status_top - editor_top,
                    app,
                )?;
                if !welcome {
                    hairline_v(
                        target,
                        &brush,
                        editor_x + gutter_w,
                        content_top,
                        (content_bottom - content_top).max(0.0),
                        hair,
                        edge_soft,
                    )?;
                }
            }
            let font_size = model.font_size;
            let advance = match font_size.round() as i32 {
                10 => self.tokens.px("editor-advance-10"),
                11 => self.tokens.px("editor-advance-11"),
                12 => self.tokens.px("editor-advance-12"),
                15 => self.tokens.px("editor-advance-15"),
                _ => self.tokens.px("editor-mono-advance"),
            };
            let guide_offset = if model.line_width > 0 {
                model.line_width as f32 * advance
            } else {
                0.0
            };
            let code_left = editor_x + gutter_w + EDITOR_CODE_GAP;
            let code_w = (width - code_left - EDITOR_PAD_RIGHT).max(1.0);
            let scroll_x = model.scroll_x.max(0.0);
            let origin_x = code_left - scroll_x;
            let guide_x = origin_x + guide_offset;
            if !welcome
                && model.line_width > 0
                && guide_x > editor_x + gutter_w
                && guide_x < width - 8.0
            {
                let (guide_top, guide_bottom) = if let Some((first, last)) = self.damage_rows {
                    let first_row = first.saturating_sub(model.top_line).min(visible_rows);
                    let last_row = (last.saturating_sub(model.top_line) + 1).min(visible_rows);
                    (
                        content_top + first_row as f32 * line_h,
                        (content_top + last_row as f32 * line_h).min(content_bottom),
                    )
                } else {
                    (content_top, content_bottom)
                };
                unsafe {
                    target.PushAxisAlignedClip(
                        &D2D_RECT_F {
                            left: editor_x + gutter_w,
                            top: guide_top,
                            right: width,
                            bottom: guide_bottom,
                        },
                        D2D1_ANTIALIAS_MODE_ALIASED,
                    );
                }
                let mut guide_y = guide_top;
                while guide_y < guide_bottom {
                    let segment = (guide_bottom - guide_y).min(5.0);
                    fill_rect(target, &brush, guide_x, guide_y, hair, segment, edge_soft)?;
                    guide_y += 9.0;
                }
                unsafe { target.PopAxisAlignedClip() };
            }
            for row in 0..visible_rows {
                let index = model.top_line + row;
                let logical_line = model
                    .document
                    .as_ref()
                    .map(|document| {
                        document
                            .logical_lines
                            .get(row)
                            .copied()
                            .unwrap_or(usize::MAX)
                    })
                    .unwrap_or(index);
                let segment_start = model
                    .document
                    .as_ref()
                    .and_then(|document| document.segment_starts.get(row).copied())
                    .unwrap_or(0);
                let empty_row = model.document.is_some() && logical_line == usize::MAX;
                let segment_last = model
                    .document
                    .as_ref()
                    .and_then(|document| document.segment_last.get(row).copied())
                    .unwrap_or(true);
                if let Some((first, last)) = self.damage_rows {
                    if index < first || index > last {
                        continue;
                    }
                }
                let y = content_top + row as f32 * line_h;
                if y + line_h > content_bottom + 0.5 {
                    break;
                }
                let document_line = model
                    .document
                    .as_ref()
                    .and_then(|document| document.lines.get(row))
                    .cloned();
                let line = document_line.unwrap_or_else(|| {
                    if model.active_line == Some(index) {
                        model.active_text.clone()
                    } else {
                        line_text(model.mode, index)
                    }
                });
                let line_chars = line.chars().count();
                let syntax = model
                    .document
                    .as_ref()
                    .and_then(|document| document.syntax.get(row))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let line_tone = syntax
                    .iter()
                    .filter_map(|span| alert_tone(span.style, brand, warning, danger))
                    .max_by_key(|tone| tone.rank);
                let adjusted_syntax;
                let syntax = if segment_start == 0 && segment_last {
                    syntax
                } else {
                    let segment_end = segment_start + line_chars;
                    adjusted_syntax = syntax
                        .iter()
                        .filter_map(|span| {
                            let start = span.start.max(segment_start);
                            let end = span.end.min(segment_end);
                            (start < end).then_some(StyleSpan {
                                start: start - segment_start,
                                end: end - segment_start,
                                style: span.style,
                            })
                        })
                        .collect::<Vec<_>>();
                    adjusted_syntax.as_slice()
                };
                let active = !empty_row
                    && model
                        .document
                        .as_ref()
                        .map(|document| document.cursor.0 == logical_line)
                        .unwrap_or(model.active_line == Some(logical_line));
                if active {
                    fill_rect(
                        target,
                        &brush,
                        editor_x,
                        y,
                        width - editor_x,
                        line_h,
                        select,
                    )?;
                }
                if let Some(tone) = line_tone {
                    fill_rect(
                        target,
                        &brush,
                        editor_x + gutter_w,
                        y,
                        (width - editor_x - gutter_w).max(1.0),
                        line_h,
                        tone.line,
                    )?;
                    fill_rect(
                        target,
                        &brush,
                        editor_x + gutter_w - 2.0,
                        y,
                        2.0,
                        line_h,
                        tone.rail,
                    )?;
                }
                if segment_start == 0 && !empty_row {
                    unsafe {
                        target.PushAxisAlignedClip(
                            &D2D_RECT_F {
                                left: editor_x,
                                top: content_top,
                                right: editor_x + gutter_w,
                                bottom: content_bottom,
                            },
                            D2D1_ANTIALIAS_MODE_ALIASED,
                        );
                    }
                    self.text_weight(
                        target,
                        &brush,
                        &format!("{}", logical_line + 1),
                        editor_x + 6.0,
                        y,
                        (gutter_w - 28.0).max(1.0),
                        line_h,
                        self.tokens.px("line-number-size"),
                        if active { ink } else { ink_3 },
                        true,
                        TextAlign::Trailing,
                        if active { 500 } else { 400 },
                    )?;
                    if let Some(collapsed) = model
                        .document
                        .as_ref()
                        .and_then(|document| document.fold_markers.get(&logical_line))
                        .copied()
                    {
                        self.icon(
                            target,
                            &brush,
                            if collapsed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            },
                            editor_x + gutter_w - 10.0,
                            y + line_h / 2.0,
                            8.0,
                            if active { ink } else { ink_3 },
                            tokens_stroke(&self.tokens),
                        )?;
                    }
                    unsafe { target.PopAxisAlignedClip() };
                }
                unsafe {
                    target.PushAxisAlignedClip(
                        &D2D_RECT_F {
                            left: editor_x + gutter_w,
                            top: content_top,
                            right: code_left + code_w,
                            bottom: content_bottom,
                        },
                        D2D1_ANTIALIAS_MODE_ALIASED,
                    );
                }
                if let Some(document) = &model.document {
                    if let Some(((start_line, start_col), (end_line, end_col))) = document.selection
                    {
                        if !empty_row && logical_line >= start_line && logical_line <= end_line {
                            let segment_end = segment_start + line_chars;
                            let start = if logical_line == start_line {
                                start_col
                            } else {
                                0
                            };
                            let end = if logical_line == end_line {
                                end_col
                            } else {
                                usize::MAX
                            };
                            let local_start = start.max(segment_start) - segment_start;
                            let local_end = end
                                .min(segment_end)
                                .saturating_sub(segment_start)
                                .min(line_chars);
                            if local_start < local_end {
                                let prefix = char_prefix(&line, local_start);
                                let selected = char_slice(&line, local_start, local_end);
                                let prefix_w =
                                    self.mono_text_advance(&prefix, font_size, advance)?;
                                let selected_w =
                                    self.mono_text_advance(&selected, font_size, advance)?;
                                fill_rect(
                                    target,
                                    &brush,
                                    origin_x + prefix_w,
                                    y,
                                    selected_w.max(hair),
                                    line_h,
                                    selection,
                                )?;
                            }
                        }
                    }
                }
                if let Some(((start_line, start_col), (end_line, end_col))) = model.column_selection
                {
                    let first_line = start_line.min(end_line);
                    let last_line = start_line.max(end_line);
                    if !empty_row && logical_line >= first_line && logical_line <= last_line {
                        let segment_end = segment_start + line_chars;
                        let start = start_col.min(end_col).max(segment_start);
                        let end = start_col.max(end_col).min(segment_end);
                        let local_start = start.saturating_sub(segment_start).min(line_chars);
                        let local_end = end.saturating_sub(segment_start).min(line_chars);
                        if local_start < local_end {
                            let prefix = char_prefix(&line, local_start);
                            let selected = char_slice(&line, local_start, local_end);
                            let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                            let selected_w =
                                self.mono_text_advance(&selected, font_size, advance)?;
                            fill_rect(
                                target,
                                &brush,
                                origin_x + prefix_w,
                                y,
                                selected_w.max(hair),
                                line_h,
                                selection,
                            )?;
                        }
                    }
                }
                let indent_columns = if segment_start == 0 {
                    line.chars()
                        .take_while(|character| *character == ' ')
                        .count()
                } else {
                    0
                };
                if indent_columns >= 4 {
                    for column in (4..=indent_columns).step_by(4) {
                        if column >= model.line_width.max(1) {
                            break;
                        }
                        fill_rect(
                            target,
                            &brush,
                            origin_x + (column as f32 - 0.5) * advance,
                            y,
                            hair,
                            line_h,
                            edge_soft,
                        )?;
                    }
                }
                let layout_w = (code_w + scroll_x + 4096.0).max(code_w);
                self.code_line(
                    target,
                    &brush,
                    &line,
                    syntax,
                    origin_x,
                    y,
                    layout_w,
                    line_h,
                    font_size,
                    advance,
                    ink,
                    [
                        syntax_comment,
                        syntax_keyword,
                        syntax_string,
                        syntax_number,
                        syntax_type,
                        syntax_function,
                        syntax_property,
                        syntax_constant,
                    ],
                    [brand, warning, danger],
                )?;
                if let Some(((start_line, start_column), (end_line, end_column))) =
                    model.bracket_match.filter(|_| !empty_row)
                {
                    for (column, line_index) in [(start_column, start_line), (end_column, end_line)]
                    {
                        if line_index != logical_line || column < segment_start {
                            continue;
                        }
                        let local_column = column - segment_start;
                        if local_column > line_chars {
                            continue;
                        }
                        let prefix = char_prefix(&line, local_column);
                        let bracket =
                            char_slice(&line, local_column, local_column.saturating_add(1));
                        let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                        let bracket_w = self.mono_text_advance(&bracket, font_size, advance)?;
                        fill_round_rect(
                            target,
                            &brush,
                            origin_x + prefix_w - 1.0,
                            y + 3.0,
                            bracket_w.max(hair) + 2.0,
                            line_h - 6.0,
                            4.0,
                            select,
                        )?;
                        set_color(&brush, brand)?;
                        fill_rect(
                            target,
                            &brush,
                            origin_x + prefix_w,
                            y + line_h - 3.0,
                            bracket_w.max(hair),
                            hair,
                            brand,
                        )?;
                    }
                }
                let cursor_column = model
                    .document
                    .as_ref()
                    .map(|document| document.cursor.1)
                    .unwrap_or_else(|| segment_start + line_chars);
                let caret_here = editor_focused
                    && !empty_row
                    && active
                    && cursor_column >= segment_start
                    && (cursor_column < segment_start + line_chars
                        || (cursor_column == segment_start + line_chars && segment_last));
                if caret_here {
                    let caret_column = cursor_column.saturating_sub(segment_start);
                    let prefix = char_prefix(&line, caret_column);
                    let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                    let mut caret_x = origin_x + prefix_w;
                    let composition = model
                        .document
                        .as_ref()
                        .and_then(|document| document.composition)
                        .or_else(|| {
                            model.composition.map(|(start, end)| {
                                let utf16: Vec<u16> = line.encode_utf16().collect();
                                let start = start.min(utf16.len());
                                let end = end.clamp(start, utf16.len());
                                let prefix = String::from_utf16_lossy(&utf16[..start]);
                                let marked = String::from_utf16_lossy(&utf16[start..end]);
                                (
                                    prefix.chars().count(),
                                    prefix.chars().count() + marked.chars().count(),
                                )
                            })
                        });
                    if let Some((start, end)) = composition.filter(|(start, end)| {
                        *start >= segment_start && *end <= segment_start + line_chars
                    }) {
                        let start = start - segment_start;
                        let end = end - segment_start;
                        let start = start.min(line_chars);
                        let end = end.clamp(start, line_chars);
                        let prefix = char_prefix(&line, start);
                        let marked = char_slice(&line, start, end);
                        let prefix_w = self.measure(&prefix, font_size, true)?;
                        let marked_w = self.measure(&marked, font_size, true)?;
                        set_color(&brush, brand)?;
                        fill_rect(
                            target,
                            &brush,
                            origin_x + prefix_w,
                            y + line_h - 3.0,
                            marked_w.max(hair),
                            hair,
                            brand,
                        )?;
                    }
                    if !model.preedit.is_empty() {
                        self.text(
                            target,
                            &brush,
                            &model.preedit,
                            caret_x,
                            y,
                            (layout_w - prefix_w).max(1.0),
                            line_h,
                            font_size,
                            brand,
                            true,
                            TextAlign::Leading,
                        )?;
                        let preedit_w = self.measure(&model.preedit, font_size, true)?;
                        set_color(&brush, brand)?;
                        fill_rect(
                            target,
                            &brush,
                            caret_x,
                            y + line_h - 3.0,
                            preedit_w,
                            hair,
                            brand,
                        )?;
                        caret_x += preedit_w;
                    }
                    set_color(&brush, brand)?;
                    fill_rect(
                        target,
                        &brush,
                        caret_x,
                        y + 3.0,
                        self.tokens.px("caret-width"),
                        line_h - 6.0,
                        brand,
                    )?;
                }
                if let Some(document) = model.document.as_ref().filter(|_| editor_focused) {
                    for (extra_line, extra_column) in &document.extra_cursors {
                        if *extra_line != logical_line
                            || *extra_column < segment_start
                            || *extra_column > segment_start + line_chars
                            || (*extra_column == segment_start + line_chars && !segment_last)
                        {
                            continue;
                        }
                        let prefix = char_prefix(&line, *extra_column - segment_start);
                        let prefix_w = self.measure(&prefix, font_size, true)?;
                        set_color(&brush, brand)?;
                        fill_rect(
                            target,
                            &brush,
                            origin_x + prefix_w,
                            y + 3.0,
                            self.tokens.px("caret-width"),
                            line_h - 6.0,
                            brand,
                        )?;
                    }
                }
                unsafe { target.PopAxisAlignedClip() };
            }

            if full_frame {
                if let Some(document) = &model.document {
                    if document.welcome {
                        self.draw_welcome(
                            target, &brush, editor_x, editor_top, width, status_top, model,
                        )?;
                    }
                    let total = document.total_rows.max(document.total_lines.min(1));
                    if !welcome && total > visible_rows {
                        let track_top = editor_top + 6.0;
                        let track_height = (status_top - 14.0 - track_top).max(1.0);
                        let thumb_height = (track_height * visible_rows as f32 / total as f32)
                            .max(self.tokens.px("scrollbar-min-thumb"))
                            .min(track_height);
                        let max_scroll = total.saturating_sub(visible_rows) as f32;
                        let fraction = (model.top_line.min(max_scroll as usize) as f32
                            / max_scroll.max(1.0))
                        .clamp(0.0, 1.0);
                        let thumb_top = track_top + (track_height - thumb_height) * fraction;
                        let thumb_width = if model.scrollbar_hover { 6.0 } else { 4.0 };
                        let thumb_x = width - thumb_width - 4.0;
                        let thumb_color = self.tokens.color("scrollbar-thumb", model.dark);
                        fill_round_rect(
                            target,
                            &brush,
                            thumb_x,
                            thumb_top,
                            thumb_width,
                            thumb_height,
                            thumb_width / 2.0,
                            thumb_color,
                        )?;
                    }
                    if !welcome && model.max_scroll_x > 0.5 {
                        let track_left = editor_x + gutter_w + 6.0;
                        let track_width = (width - 14.0 - track_left).max(1.0);
                        let content_width = code_w + model.max_scroll_x;
                        let thumb_width = (track_width * (code_w / content_width))
                            .max(self.tokens.px("scrollbar-min-thumb"))
                            .min(track_width);
                        let fraction = (scroll_x / model.max_scroll_x).clamp(0.0, 1.0);
                        let thumb_left = track_left + (track_width - thumb_width) * fraction;
                        let thumb_height = if model.hscrollbar_hover { 6.0 } else { 4.0 };
                        let thumb_y = status_top - thumb_height - 4.0;
                        let thumb_color = self.tokens.color("scrollbar-thumb", model.dark);
                        fill_round_rect(
                            target,
                            &brush,
                            thumb_left,
                            thumb_y,
                            thumb_width,
                            thumb_height,
                            thumb_height / 2.0,
                            thumb_color,
                        )?;
                    }
                }
            }
        } else if let Some(split) = &model.split {
            let (left, right) = match split.axis {
                SplitAxis::Columns => {
                    let divider = 1.0 / scale;
                    let middle = (editor_x + width) / 2.0;
                    (
                        [
                            EditorRect {
                                left: editor_x,
                                top: editor_top,
                                right: middle - divider,
                                bottom: status_top,
                            },
                            EditorRect {
                                left: middle + divider,
                                top: editor_top,
                                right: width,
                                bottom: status_top,
                            },
                        ],
                        (middle, true),
                    )
                }
                SplitAxis::Rows => {
                    let divider = 1.0 / scale;
                    let middle = (editor_top + status_top) / 2.0;
                    (
                        [
                            EditorRect {
                                left: editor_x,
                                top: editor_top,
                                right: width,
                                bottom: middle - divider,
                            },
                            EditorRect {
                                left: editor_x,
                                top: middle + divider,
                                right: width,
                                bottom: status_top,
                            },
                        ],
                        (middle, false),
                    )
                }
            };
            for (index, pane) in split.panes.iter().enumerate() {
                let view = EditorPaneView {
                    document: Some(&pane.document),
                    top_line: pane.top_line,
                    scroll_x: pane.scroll_x,
                    max_scroll_x: pane.max_scroll_x,
                    bracket_match: pane.bracket_match,
                    column_selection: pane.column_selection,
                    composition: pane.composition,
                    preedit: &pane.preedit,
                    mode: pane.mode,
                    active_line: pane.active_line,
                    active_text: &pane.active_text,
                    font_size: pane.font_size,
                    line_width: pane.line_width,
                    scrollbar_hover: pane.scrollbar_hover,
                    hscrollbar_hover: pane.hscrollbar_hover,
                    editor_focused,
                };
                self.draw_editor_region(
                    target,
                    &brush,
                    &view,
                    left[index],
                    None,
                    true,
                    (index == split.active).then_some(model),
                    model.dark,
                )?;
            }
            let (position, vertical) = right;
            set_color(&brush, edge)?;
            if vertical {
                fill_rect(
                    target,
                    &brush,
                    position,
                    editor_top,
                    1.0 / scale,
                    status_top - editor_top,
                    edge,
                )?;
            } else {
                fill_rect(
                    target,
                    &brush,
                    editor_x,
                    position,
                    width - editor_x,
                    1.0 / scale,
                    edge,
                )?;
            }
            let active_rect = left[split.active];
            set_color(&brush, brand)?;
            let inset = 2.0 / scale;
            fill_rect(
                target,
                &brush,
                active_rect.left + inset,
                active_rect.top + inset,
                active_rect.right - active_rect.left - inset * 2.0,
                inset,
                brand,
            )?;
        }

        if full_frame && model.find_open {
            let document = model.document.as_ref();
            let replace_mode = document.is_some_and(|document| document.find_replace);
            let layout = self.find_bar_layout(width, replace_mode);
            let find_x = layout.x;
            let find_y = layout.y;
            let find_w = layout.width;
            let find_h = layout.height;
            let row_h = layout.row_height;
            let find_hover = model.find_hover;
            let find_pressed = model.find_pressed;
            let find_query = document
                .map(|document| document.find_query.as_str())
                .unwrap_or("");
            let replace_text = document
                .map(|document| document.replace_text.as_str())
                .unwrap_or("");
            let query_focus = document.is_some_and(|document| document.find_query_focus);
            let replace_focus =
                replace_mode && document.is_some_and(|document| document.find_replace_focus);
            let find_composition = document.and_then(|document| document.find_composition);

            let shadow = self.tokens.color("shadow-pop-color", model.dark);
            for offset in [8.0, 4.0] {
                fill_round_rect(
                    target,
                    &brush,
                    find_x - offset / 2.0,
                    find_y + offset / 2.0,
                    find_w + offset,
                    find_h + offset,
                    12.0,
                    shadow,
                )?;
            }
            fill_round_rect(target, &brush, find_x, find_y, find_w, find_h, 10.0, edge)?;
            fill_round_rect(
                target,
                &brush,
                find_x + 1.0,
                find_y + 1.0,
                find_w - 2.0,
                find_h - 2.0,
                9.0,
                raised,
            )?;
            self.icon(
                target,
                &brush,
                Icon::Search,
                find_x + 16.0,
                find_y + row_h / 2.0,
                14.0,
                if query_focus { ink } else { ink_3 },
                tokens_stroke(&self.tokens),
            )?;

            // Row 1: query input.
            let (query_x, query_y, query_w, query_h) = layout.query_input;
            let (query_label, query_color) = if find_query.is_empty() {
                ("查找", ink_3)
            } else {
                (find_query, ink)
            };
            self.text_ellipsis_weight(
                target,
                &brush,
                query_label,
                query_x,
                query_y,
                query_w,
                query_h,
                12.0,
                query_color,
                false,
                TextAlign::Leading,
                400,
            )?;
            if query_focus {
                self.draw_find_input_focus(
                    target,
                    &brush,
                    layout.query_input,
                    find_query,
                    find_composition,
                    brand,
                    hair,
                )?;
            }

            // Row 1: match count. An empty query is neutral, not an error.
            let find_count = document
                .map(|document| document.find_count.as_str())
                .unwrap_or("0/0");
            let count_color = if !find_query.is_empty()
                && (find_count.starts_with("0/")
                    || matches!(find_count, "无结果" | "正则错误" | "行号无效"))
            {
                self.tokens.color("danger", model.dark)
            } else {
                ink_3
            };
            let (count_x, count_y, count_w, count_h) = layout.count_rect;
            self.text(
                target,
                &brush,
                find_count,
                count_x,
                count_y,
                count_w,
                count_h,
                10.0,
                count_color,
                true,
                TextAlign::Trailing,
            )?;

            // Row 1: option toggles.
            let (find_case, find_word, find_regex) = document
                .map(|document| (document.find_case, document.find_word, document.find_regex))
                .unwrap_or((false, false, false));
            for (rect, label, active, option) in [
                (
                    layout.toggle_case,
                    "Aa",
                    find_case,
                    FindBarTarget::ToggleCase,
                ),
                (
                    layout.toggle_word,
                    "W",
                    find_word,
                    FindBarTarget::ToggleWord,
                ),
                (
                    layout.toggle_regex,
                    ".*",
                    find_regex,
                    FindBarTarget::ToggleRegex,
                ),
            ] {
                let pressed = find_pressed == Some(option);
                let hovered = find_hover == Some(option);
                let (x, y, w, h) = rect;
                self.chip(
                    target,
                    &brush,
                    x,
                    y + if pressed { 1.0 } else { 0.0 },
                    w,
                    h,
                    label,
                    active,
                    if pressed {
                        select
                    } else if hovered {
                        hover
                    } else {
                        raised
                    },
                    select,
                    edge,
                    brand,
                    if pressed || hovered { ink } else { ink_3 },
                )?;
            }
            hairline_v(
                target,
                &brush,
                layout.divider_x,
                find_y + 10.0,
                row_h - 20.0,
                hair,
                edge_soft,
            )?;

            // Row 1: navigation and close buttons.
            for (rect, icon, size, action) in [
                (
                    layout.previous,
                    Icon::ChevronUp,
                    10.0,
                    FindBarTarget::Previous,
                ),
                (layout.next, Icon::ChevronDown, 10.0, FindBarTarget::Next),
                (layout.close, Icon::Close, 8.0, FindBarTarget::Close),
            ] {
                let pressed = find_pressed == Some(action);
                let hovered = find_hover == Some(action);
                let (x, y, w, h) = rect;
                if pressed || hovered {
                    fill_round_rect(
                        target,
                        &brush,
                        x + 1.0,
                        y + 1.0,
                        w - 2.0,
                        h - 2.0,
                        5.0,
                        if pressed { select } else { hover },
                    )?;
                }
                self.icon(
                    target,
                    &brush,
                    icon,
                    x + w / 2.0,
                    y + h / 2.0 + if pressed { 1.0 } else { 0.0 },
                    size,
                    if pressed || hovered { ink } else { ink_3 },
                    tokens_stroke(&self.tokens),
                )?;
            }

            // Row 2: replace input and actions.
            if let (Some(replace_input), Some(replace_one), Some(replace_all)) =
                (layout.replace_input, layout.replace_one, layout.replace_all)
            {
                let replace_y = find_y + row_h;
                let replace_h = layout.replace_row_height;
                hairline_h(
                    target,
                    &brush,
                    find_x + 1.0,
                    replace_y,
                    find_w - 2.0,
                    hair,
                    edge_soft,
                )?;
                self.text(
                    target,
                    &brush,
                    "替换",
                    find_x + 12.0,
                    replace_y,
                    30.0,
                    replace_h,
                    10.0,
                    if replace_focus { ink } else { ink_3 },
                    false,
                    TextAlign::Leading,
                )?;
                let (input_x, input_y, input_w, input_h) = replace_input;
                let (replace_label, replace_color) = if replace_text.is_empty() {
                    ("替换为", ink_3)
                } else {
                    (replace_text, ink)
                };
                self.text_ellipsis_weight(
                    target,
                    &brush,
                    replace_label,
                    input_x,
                    input_y,
                    input_w,
                    input_h,
                    12.0,
                    replace_color,
                    false,
                    TextAlign::Leading,
                    400,
                )?;
                if replace_focus {
                    self.draw_find_input_focus(
                        target,
                        &brush,
                        replace_input,
                        replace_text,
                        find_composition,
                        brand,
                        hair,
                    )?;
                }
                let hint_x = input_x + input_w + 4.0;
                let hint_w = replace_one.0 - 6.0 - hint_x;
                if hint_w >= 40.0 {
                    self.text(
                        target,
                        &brush,
                        "Ctrl+Enter",
                        hint_x,
                        replace_y,
                        hint_w,
                        replace_h,
                        10.0,
                        ink_3,
                        true,
                        TextAlign::Trailing,
                    )?;
                }
                for (rect, label, action) in [
                    (replace_one, "替换", FindBarTarget::ReplaceOne),
                    (replace_all, "全部", FindBarTarget::ReplaceAll),
                ] {
                    let pressed = find_pressed == Some(action);
                    let hovered = find_hover == Some(action);
                    let (x, y, w, h) = rect;
                    self.chip(
                        target,
                        &brush,
                        x,
                        y + if pressed { 1.0 } else { 0.0 },
                        w,
                        h,
                        label,
                        false,
                        if pressed {
                            select
                        } else if hovered {
                            hover
                        } else {
                            raised
                        },
                        select,
                        edge,
                        brand,
                        if pressed || hovered { ink } else { ink_3 },
                    )?;
                }
            }
        }

        // Status bar.
        hairline_h(target, &brush, 0.0, status_top, width, hair, edge)?;
        fill_rect(
            target,
            &brush,
            0.0,
            status_top + hair,
            width,
            status_h - hair,
            panel,
        )?;
        let (current_line, current_column, selection_len) = model
            .document
            .as_ref()
            .map(|document| {
                (
                    document.cursor.0 + 1,
                    document.cursor.1 + 1,
                    document.selection_len,
                )
            })
            .unwrap_or_else(|| {
                (
                    model
                        .active_line
                        .map(|line| line + 1)
                        .unwrap_or(model.top_line + 1),
                    1,
                    0,
                )
            });
        let position_hover = model.status_hover == Some(StatusTarget::Position);
        if position_hover {
            fill_round_rect(
                target,
                &brush,
                7.0,
                status_top + 3.0,
                91.0,
                status_h - 6.0,
                4.0,
                hover,
            )?;
        }
        self.text_weight(
            target,
            &brush,
            &format!("行 {current_line}，列 {current_column}"),
            12.0,
            status_top,
            82.0,
            status_h,
            11.0,
            if position_hover { ink } else { ink_2 },
            false,
            TextAlign::Leading,
            500,
        )?;
        hairline_v(
            target,
            &brush,
            100.0,
            status_top + 7.0,
            status_h - 14.0,
            hair,
            edge_soft,
        )?;
        let selection_text = if selection_len == 0 {
            "无选区".to_string()
        } else {
            format!("已选 {selection_len}")
        };
        let selection_hover = model.status_hover == Some(StatusTarget::Selection);
        if selection_hover {
            fill_round_rect(
                target,
                &brush,
                104.0,
                status_top + 3.0,
                84.0,
                status_h - 6.0,
                4.0,
                hover,
            )?;
        }
        self.text(
            target,
            &brush,
            &selection_text,
            110.0,
            status_top,
            80.0,
            status_h,
            11.0,
            if selection_hover { ink_2 } else { ink_3 },
            false,
            TextAlign::Leading,
        )?;
        if let Some(badge) = &model.update_badge {
            let badge_w = (self.measure(badge, 10.5, false)? + 22.0).clamp(72.0, 180.0);
            let update_hover = model.status_hover == Some(StatusTarget::Update);
            if update_hover {
                fill_round_rect(
                    target,
                    &brush,
                    194.0,
                    status_top + 3.0,
                    badge_w,
                    status_h - 6.0,
                    4.0,
                    hover,
                )?;
            }
            fill_round_rect(
                target,
                &brush,
                202.0,
                status_top + status_h / 2.0 - 2.5,
                5.0,
                5.0,
                2.5,
                brand,
            )?;
            self.text_weight(
                target,
                &brush,
                badge,
                212.0,
                status_top,
                (badge_w - 20.0).max(1.0),
                status_h,
                10.5,
                if update_hover { ink } else { ink_2 },
                false,
                TextAlign::Leading,
                500,
            )?;
        }
        if let Some(document) = &model.document {
            let mut item_right = width - 62.0;
            for (index, label) in document.status_items.iter().enumerate().rev() {
                let item_width = self.measure(label, 11.0, false)? + 16.0;
                let item_x = item_right - item_width;
                let item_hover = model.status_hover == Some(StatusTarget::Info(index));
                if item_hover {
                    fill_round_rect(
                        target,
                        &brush,
                        item_x,
                        status_top + 3.0,
                        item_width,
                        status_h - 6.0,
                        4.0,
                        hover,
                    )?;
                }
                self.text(
                    target,
                    &brush,
                    label,
                    item_x,
                    status_top,
                    item_width,
                    status_h,
                    11.0,
                    if item_hover { ink_2 } else { ink_3 },
                    false,
                    TextAlign::Center,
                )?;
                item_right = item_x - 4.0;
            }
        }
        let settings_hover = model.status_hover == Some(StatusTarget::Settings);
        if settings_hover {
            fill_round_rect(
                target,
                &brush,
                width - 58.0,
                status_top + 3.0,
                28.0,
                status_h - 6.0,
                4.0,
                hover,
            )?;
        }
        self.icon(
            target,
            &brush,
            Icon::Settings,
            width - 42.0,
            status_top + status_h / 2.0,
            13.0,
            if settings_hover { ink } else { ink_3 },
            tokens_stroke(&self.tokens),
        )?;
        let theme_hover = model.status_hover == Some(StatusTarget::Theme);
        if theme_hover {
            fill_round_rect(
                target,
                &brush,
                width - 28.0,
                status_top + 3.0,
                24.0,
                status_h - 6.0,
                4.0,
                hover,
            )?;
        }
        self.icon(
            target,
            &brush,
            if model.dark { Icon::Sun } else { Icon::Moon },
            width - 18.0,
            status_top + status_h / 2.0,
            13.0,
            if theme_hover { ink } else { ink_3 },
            tokens_stroke(&self.tokens),
        )?;

        if full_frame {
            self.draw_overlays(target, width, height, model)?;
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_project_search(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        model: &Model,
        search: &ProjectSearchView,
        sidebar_x: f32,
        sidebar_w: f32,
        title_h: f32,
        status_top: f32,
    ) -> windows::core::Result<()> {
        let app = self.tokens.color("app", model.dark);
        let edge = self.tokens.color("edge", model.dark);
        let edge_soft = self.tokens.color("edge-soft", model.dark);
        let ink = self.tokens.color("ink", model.dark);
        let ink_2 = self.tokens.color("ink-2", model.dark);
        let ink_3 = self.tokens.color("ink-3", model.dark);
        let brand = self.tokens.color("brand", model.dark);
        let select = self.tokens.color("select", model.dark);
        let on_brand = self.tokens.color("on-danger", model.dark);
        let danger = self.tokens.color("danger", model.dark);
        let find_case = model
            .document
            .as_ref()
            .is_some_and(|document| document.find_case);
        let find_word = model
            .document
            .as_ref()
            .is_some_and(|document| document.find_word);
        let find_regex = model
            .document
            .as_ref()
            .is_some_and(|document| document.find_regex);
        let layout = project_search_layout(
            sidebar_x,
            sidebar_w,
            title_h,
            status_top,
            search.replace_mode,
        );
        let hair = 1.0 / (self.tokens.px("base-font") / 13.0).max(1.0);

        self.text_weight(
            target,
            brush,
            "在文件中查找",
            sidebar_x + 12.0,
            title_h,
            sidebar_w - 44.0,
            32.0,
            11.0,
            ink_2,
            false,
            TextAlign::Leading,
            600,
        )?;
        self.icon(
            target,
            brush,
            Icon::Close,
            layout.close.0 + 12.0,
            layout.close.1 + 12.0,
            9.0,
            ink_3,
            tokens_stroke(&self.tokens),
        )?;
        self.icon(
            target,
            brush,
            if search.replace_mode {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            layout.toggle_replace.0 + 12.0,
            layout.toggle_replace.1 + 12.0,
            9.0,
            ink_3,
            tokens_stroke(&self.tokens),
        )?;

        let query_text = if search.query.is_empty() {
            "搜索内容…"
        } else {
            search.query.as_str()
        };
        let include_text = if search.include.is_empty() {
            "包含: *.rs; *.toml"
        } else {
            search.include.as_str()
        };
        let exclude_text = if search.exclude.is_empty() {
            "排除: target/**; .git/**"
        } else {
            search.exclude.as_str()
        };
        let mut fields = vec![
            (
                layout.query,
                query_text,
                search.query.is_empty(),
                search.focus == ProjectSearchFocus::Query,
            ),
            (
                layout.include,
                include_text,
                search.include.is_empty(),
                search.focus == ProjectSearchFocus::Include,
            ),
            (
                layout.exclude,
                exclude_text,
                search.exclude.is_empty(),
                search.focus == ProjectSearchFocus::Exclude,
            ),
        ];
        if let Some(rect) = layout.replace {
            fields.push((
                rect,
                if search.replacement.is_empty() {
                    "替换为…"
                } else {
                    search.replacement.as_str()
                },
                search.replacement.is_empty(),
                search.focus == ProjectSearchFocus::Replace,
            ));
        }
        for (rect, text, placeholder, focused) in fields {
            fill_round_rect(
                target,
                brush,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                5.0,
                if focused { brand } else { edge },
            )?;
            fill_round_rect(
                target,
                brush,
                rect.0 + hair,
                rect.1 + hair,
                rect.2 - hair * 2.0,
                rect.3 - hair * 2.0,
                4.0,
                app,
            )?;
            self.text(
                target,
                brush,
                text,
                rect.0 + 8.0,
                rect.1,
                rect.2 - 16.0,
                rect.3,
                11.0,
                if placeholder { ink_3 } else { ink },
                false,
                TextAlign::Leading,
            )?;
        }

        fill_round_rect(
            target,
            brush,
            layout.run.0,
            layout.run.1,
            layout.run.2,
            layout.run.3,
            5.0,
            brand,
        )?;
        self.text(
            target,
            brush,
            if search.running { "停止" } else { "搜索" },
            layout.run.0,
            layout.run.1,
            layout.run.2,
            layout.run.3,
            10.0,
            on_brand,
            false,
            TextAlign::Center,
        )?;
        for (rect, label, active, color) in [
            (
                layout.toggle_case,
                "Aa",
                find_case,
                if find_case { brand } else { ink_3 },
            ),
            (
                layout.toggle_word,
                "W",
                find_word,
                if find_word { brand } else { ink_3 },
            ),
            (
                layout.toggle_regex,
                ".*",
                find_regex,
                if find_regex { brand } else { ink_3 },
            ),
        ] {
            fill_round_rect(
                target,
                brush,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                5.0,
                if active { select } else { app },
            )?;
            self.text(
                target,
                brush,
                label,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                9.5,
                color,
                true,
                TextAlign::Center,
            )?;
        }
        if search.replace_mode {
            fill_round_rect(
                target,
                brush,
                layout.replace_all.0,
                layout.replace_all.1,
                layout.replace_all.2,
                layout.replace_all.3,
                5.0,
                edge_soft,
            )?;
            self.text(
                target,
                brush,
                "替换全部",
                layout.replace_all.0,
                layout.replace_all.1,
                layout.replace_all.2,
                layout.replace_all.3,
                10.0,
                if search.can_replace { ink } else { ink_3 },
                false,
                TextAlign::Center,
            )?;
        }
        let (status, status_color) = if let Some(error) = &search.error {
            (error.as_str(), danger)
        } else {
            (search.status.as_str(), ink_3)
        };
        self.text(
            target,
            brush,
            status,
            sidebar_x + 8.0,
            layout.status_y,
            sidebar_w - 16.0,
            16.0,
            9.5,
            status_color,
            false,
            TextAlign::Leading,
        )?;

        unsafe {
            target.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: sidebar_x + 4.0,
                    top: layout.results_top,
                    right: sidebar_x + sidebar_w - 4.0,
                    bottom: status_top,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
        }
        if search.rows.is_empty() {
            self.text(
                target,
                brush,
                if search.running {
                    "扫描中…"
                } else if search.query.is_empty() {
                    "输入关键词开始搜索"
                } else {
                    "没有匹配结果"
                },
                sidebar_x + 12.0,
                layout.results_top + 6.0,
                sidebar_w - 24.0,
                22.0,
                10.5,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
        }
        for (offset, row) in search.rows.iter().enumerate() {
            let row_y = layout.results_top + offset as f32 * PROJECT_SEARCH_ROW_H;
            if row.index == search.selected {
                fill_round_rect(
                    target,
                    brush,
                    sidebar_x + 4.0,
                    row_y,
                    sidebar_w - 8.0,
                    PROJECT_SEARCH_ROW_H,
                    4.0,
                    select,
                )?;
                fill_rect(
                    target,
                    brush,
                    sidebar_x + 4.0,
                    row_y + 7.0,
                    2.0,
                    PROJECT_SEARCH_ROW_H - 14.0,
                    brand,
                )?;
            }
            self.text(
                target,
                brush,
                &row.path,
                sidebar_x + 12.0,
                row_y + 3.0,
                sidebar_w - 24.0,
                18.0,
                10.5,
                ink,
                false,
                TextAlign::Leading,
            )?;
            self.text(
                target,
                brush,
                &row.preview,
                sidebar_x + 12.0,
                row_y + 20.0,
                sidebar_w - 24.0,
                17.0,
                9.5,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
            let location_width = (self.measure(&row.location, 9.0, false)? + 8.0).max(52.0);
            let location_x = sidebar_x + sidebar_w - location_width - 10.0;
            fill_round_rect(
                target,
                brush,
                location_x,
                row_y + 3.0,
                location_width,
                16.0,
                4.0,
                edge_soft,
            )?;
            self.text(
                target,
                brush,
                &row.location,
                location_x,
                row_y + 3.0,
                location_width,
                16.0,
                8.5,
                ink_2,
                true,
                TextAlign::Center,
            )?;
        }
        unsafe { target.PopAxisAlignedClip() };
        Ok(())
    }

    fn draw_overlays(
        &mut self,
        target: &ID2D1RenderTarget,
        width: f32,
        height: f32,
        model: &Model,
    ) -> windows::core::Result<()> {
        let raised = self.tokens.color("raised", model.dark);
        let edge = self.tokens.color("edge", model.dark);
        let edge_soft = self.tokens.color("edge-soft", model.dark);
        let ink = self.tokens.color("ink", model.dark);
        let ink_2 = self.tokens.color("ink-2", model.dark);
        let ink_3 = self.tokens.color("ink-3", model.dark);
        let brand = self.tokens.color("brand", model.dark);
        let select = self.tokens.color("select", model.dark);
        let mut dpi_x = 96.0;
        let mut dpi_y = 96.0;
        unsafe { target.GetDpi(&mut dpi_x, &mut dpi_y) };
        let hair = 1.0 / (dpi_x / 96.0).max(1.0);
        let space_2 = self.tokens.px("space-2");
        let space_3 = self.tokens.px("space-3");
        let brush = self.brush(target)?;

        if let Some(completion) = &model.completion {
            if model.command_palette.is_none() && model.settings_page.is_none() {
                let shadow = self.tokens.color("shadow-pop-color", model.dark);
                fill_round_rect(
                    target,
                    &brush,
                    completion.x + 2.0,
                    completion.y + 4.0,
                    completion.width,
                    completion.height,
                    8.0,
                    shadow,
                )?;
                fill_round_rect(
                    target,
                    &brush,
                    completion.x,
                    completion.y,
                    completion.width,
                    completion.height,
                    8.0,
                    edge,
                )?;
                fill_round_rect(
                    target,
                    &brush,
                    completion.x + hair,
                    completion.y + hair,
                    completion.width - hair * 2.0,
                    completion.height - hair * 2.0,
                    8.0,
                    raised,
                )?;
                let first = completion.selected.saturating_sub(7);
                for (offset, item) in completion.items.iter().skip(first).take(8).enumerate() {
                    let index = first + offset;
                    let row_y = completion.y + 4.0 + offset as f32 * completion.row_height;
                    if index == completion.selected {
                        fill_round_rect(
                            target,
                            &brush,
                            completion.x + 4.0,
                            row_y,
                            completion.width - 8.0,
                            completion.row_height,
                            4.0,
                            select,
                        )?;
                    }
                    self.text(
                        target,
                        &brush,
                        item,
                        completion.x + 12.0,
                        row_y,
                        completion.width - 24.0,
                        completion.row_height,
                        12.0,
                        if index == completion.selected {
                            ink
                        } else {
                            ink_2
                        },
                        false,
                        TextAlign::Leading,
                    )?;
                }
            }
        }

        if let Some(palette) = &model.command_palette {
            let scrim = self.tokens.color("scrim", model.dark);
            fill_rect(target, &brush, 0.0, 0.0, width, height, scrim)?;
            let layout = self.command_layout(width, height, palette.items.len(), palette.selected);
            let shadow = self.tokens.color("shadow-pop-color", model.dark);
            for offset in [18.0, 10.0, 4.0] {
                fill_round_rect(
                    target,
                    &brush,
                    layout.x - offset / 3.0,
                    layout.y + offset / 2.0,
                    layout.width + offset * 2.0 / 3.0,
                    layout.height + offset,
                    16.0,
                    shadow,
                )?;
            }
            fill_round_rect(
                target,
                &brush,
                layout.x,
                layout.y,
                layout.width,
                layout.height,
                12.0,
                edge,
            )?;
            fill_round_rect(
                target,
                &brush,
                layout.x + hair,
                layout.y + hair,
                layout.width - hair * 2.0,
                layout.height - hair * 2.0,
                11.0,
                raised,
            )?;
            self.icon(
                target,
                &brush,
                Icon::Search,
                layout.x + space_3 + 4.0,
                layout.y + layout.query_height / 2.0,
                14.0,
                ink_3,
                tokens_stroke(&self.tokens),
            )?;
            let query = if palette.query.is_empty() {
                "输入命令…".to_string()
            } else {
                format!("{}|", palette.query)
            };
            self.text(
                target,
                &brush,
                &query,
                layout.x + space_3 + 24.0,
                layout.y,
                layout.width - space_3 * 3.0 - 24.0,
                layout.query_height,
                13.0,
                if palette.query.is_empty() { ink_3 } else { ink },
                false,
                TextAlign::Leading,
            )?;
            hairline_h(
                target,
                &brush,
                layout.x + space_2,
                layout.y + layout.query_height,
                layout.width - space_2 * 2.0,
                hair,
                edge_soft,
            )?;
            if palette.items.is_empty() {
                self.text(
                    target,
                    &brush,
                    "没有匹配的命令",
                    layout.x + space_3,
                    layout.y + layout.query_height + space_2,
                    layout.width - space_3 * 2.0,
                    layout.row_height,
                    12.0,
                    ink_3,
                    false,
                    TextAlign::Leading,
                )?;
            }
            let visible = palette.items.len().min(8);
            for (offset, item) in palette
                .items
                .iter()
                .skip(layout.first)
                .take(visible)
                .enumerate()
            {
                let index = layout.first + offset;
                let row_y = layout.row_top + offset as f32 * layout.row_height;
                if index == palette.selected {
                    fill_round_rect(
                        target,
                        &brush,
                        layout.x + space_2,
                        row_y,
                        layout.width - space_2 * 2.0,
                        layout.row_height,
                        4.0,
                        select,
                    )?;
                    fill_rect(
                        target,
                        &brush,
                        layout.x + space_2,
                        row_y + 6.0,
                        hair * 2.0,
                        layout.row_height - 12.0,
                        brand,
                    )?;
                }
                let label_x = layout.x + space_3 + 8.0;
                let label_width = layout.width - space_3 * 2.0 - 160.0;
                let query = palette.query.to_lowercase();
                let label_lower = item.label.to_lowercase();
                if !query.is_empty() {
                    if let Some(byte_start) = label_lower.find(&query) {
                        let prefix_chars = label_lower[..byte_start].chars().count();
                        let query_chars = query.chars().count();
                        let prefix = char_prefix(&item.label, prefix_chars);
                        let matched = char_prefix(&item.label[prefix.len()..], query_chars);
                        let prefix_w = self.measure(&prefix, 12.0, false)?;
                        let matched_w = self.measure(&matched, 12.0, false)?;
                        self.text(
                            target,
                            &brush,
                            &prefix,
                            label_x,
                            row_y,
                            label_width,
                            layout.row_height,
                            12.0,
                            ink,
                            false,
                            TextAlign::Leading,
                        )?;
                        self.text(
                            target,
                            &brush,
                            &matched,
                            label_x + prefix_w,
                            row_y,
                            label_width - prefix_w,
                            layout.row_height,
                            12.0,
                            brand,
                            false,
                            TextAlign::Leading,
                        )?;
                        self.text(
                            target,
                            &brush,
                            &item.label[prefix.len() + matched.len()..],
                            label_x + prefix_w + matched_w,
                            row_y,
                            label_width - prefix_w - matched_w,
                            layout.row_height,
                            12.0,
                            ink,
                            false,
                            TextAlign::Leading,
                        )?;
                    } else {
                        self.text(
                            target,
                            &brush,
                            &item.label,
                            label_x,
                            row_y,
                            label_width,
                            layout.row_height,
                            12.0,
                            ink,
                            false,
                            TextAlign::Leading,
                        )?;
                    }
                } else {
                    self.text(
                        target,
                        &brush,
                        &item.label,
                        label_x,
                        row_y,
                        label_width,
                        layout.row_height,
                        12.0,
                        ink,
                        false,
                        TextAlign::Leading,
                    )?;
                }
                let badge_width = (self.measure(&item.shortcut, 9.5, true)? + 14.0).max(34.0);
                let badge_x = layout.x + layout.width - badge_width - space_3;
                fill_round_rect(
                    target,
                    &brush,
                    badge_x,
                    row_y + (layout.row_height - 20.0) / 2.0,
                    badge_width,
                    20.0,
                    5.0,
                    edge_soft,
                )?;
                self.text(
                    target,
                    &brush,
                    &item.shortcut,
                    badge_x,
                    row_y + (layout.row_height - 20.0) / 2.0,
                    badge_width,
                    20.0,
                    9.5,
                    ink_3,
                    true,
                    TextAlign::Center,
                )?;
            }
            let footer_y = layout.y + layout.height - 28.0;
            hairline_h(
                target,
                &brush,
                layout.x + space_2,
                footer_y,
                layout.width - space_2 * 2.0,
                hair,
                edge_soft,
            )?;
            self.text(
                target,
                &brush,
                "↑↓ 选择    Enter 执行    Esc 关闭",
                layout.x + space_3,
                footer_y,
                layout.width - space_3 * 2.0,
                28.0,
                10.0,
                ink_3,
                false,
                TextAlign::Trailing,
            )?;
        }

        if let Some(settings) = &model.settings_page {
            let mut layout = self.settings_layout(width, height);
            layout.shortcut_scroll = model.settings_scroll.max(0.0);
            let scrim = self.tokens.color("scrim", model.dark);
            fill_rect(target, &brush, 0.0, 0.0, width, height, scrim)?;
            let shadow = self.tokens.color("shadow-pop-color", model.dark);
            for offset in [18.0, 10.0, 4.0] {
                fill_round_rect(
                    target,
                    &brush,
                    layout.x - offset / 3.0,
                    layout.y + offset / 2.0,
                    layout.width + offset * 2.0 / 3.0,
                    layout.height + offset,
                    16.0,
                    shadow,
                )?;
            }
            fill_round_rect(
                target,
                &brush,
                layout.x,
                layout.y,
                layout.width,
                layout.height,
                12.0,
                edge,
            )?;
            fill_round_rect(
                target,
                &brush,
                layout.x + hair,
                layout.y + hair,
                layout.width - hair * 2.0,
                layout.height - hair * 2.0,
                11.0,
                raised,
            )?;
            self.text_weight(
                target,
                &brush,
                "设置",
                layout.x + space_3,
                layout.y + space_2,
                layout.width - space_3 * 2.0,
                30.0,
                18.0,
                ink,
                false,
                TextAlign::Leading,
                600,
            )?;
            self.text(
                target,
                &brush,
                "修改立即保存到本地 settings.toml",
                layout.x + space_3,
                layout.y + space_2 + 28.0,
                layout.width - space_3 * 2.0,
                20.0,
                10.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
            let hover = self.tokens.color("hover", model.dark);
            let danger = self.tokens.color("danger", model.dark);
            let on_danger = self.tokens.color("on-danger", model.dark);
            let (cx, cy, cw, ch) = layout.close_button_rect();
            let close_hover = model.settings_hover == Some(SettingsTarget::Close);
            let close_pressed = model.settings_pressed == Some(SettingsTarget::Close);
            if close_pressed {
                fill_round_rect(target, &brush, cx, cy, cw, ch, 6.0, danger)?;
            } else if close_hover {
                fill_round_rect(target, &brush, cx, cy, cw, ch, 6.0, hover)?;
                stroke_round_rect(target, &brush, cx, cy, cw, ch, 6.0, edge)?;
            }
            self.icon(
                target,
                &brush,
                Icon::Close,
                cx + cw / 2.0,
                cy + ch / 2.0 + if close_pressed { 1.0 } else { 0.0 },
                10.0,
                if close_pressed {
                    on_danger
                } else if close_hover {
                    ink
                } else {
                    ink_3
                },
                tokens_stroke(&self.tokens),
            )?;
            hairline_h(
                target,
                &brush,
                layout.x + space_2,
                layout.y + layout.header_height - hair,
                layout.width - space_2 * 2.0,
                hair,
                edge_soft,
            )?;
            self.text_weight(
                target,
                &brush,
                "外观",
                layout.x + space_3,
                layout.theme_top - 24.0,
                160.0,
                20.0,
                10.0,
                ink_3,
                false,
                TextAlign::Leading,
                600,
            )?;
            let theme_row_y = layout.theme_top;
            if settings.rows[0].selected {
                fill_round_rect(
                    target,
                    &brush,
                    layout.x + space_2,
                    theme_row_y,
                    layout.width - space_2 * 2.0,
                    layout.row_height,
                    6.0,
                    select,
                )?;
            }
            self.text(
                target,
                &brush,
                &settings.rows[0].label,
                layout.x + space_3 + 4.0,
                theme_row_y,
                200.0,
                layout.row_height,
                11.5,
                ink,
                false,
                TextAlign::Leading,
            )?;
            let segment_width = 72.0;
            let segment_x = layout.x + layout.width - space_3 - segment_width * 2.0 - 4.0;
            for (index, label) in ["浅色", "暗色"].iter().enumerate() {
                let is_dark = index == 1;
                let active = is_dark == model.dark;
                let hovered = model.settings_hover == Some(SettingsTarget::Theme(is_dark));
                let pressed = model.settings_pressed == Some(SettingsTarget::Theme(is_dark));
                let x = segment_x + index as f32 * (segment_width + 4.0);
                let py = theme_row_y + 4.0 + if pressed { 1.0 } else { 0.0 };
                fill_round_rect(
                    target,
                    &brush,
                    x,
                    py,
                    segment_width,
                    24.0,
                    5.0,
                    if pressed || active {
                        select
                    } else if hovered {
                        hover
                    } else {
                        edge_soft
                    },
                )?;
                if active || pressed {
                    stroke_round_rect(target, &brush, x, py, segment_width, 24.0, 5.0, brand)?;
                } else if hovered {
                    stroke_round_rect(target, &brush, x, py, segment_width, 24.0, 5.0, edge)?;
                }
                self.text(
                    target,
                    &brush,
                    label,
                    x,
                    py,
                    segment_width,
                    24.0,
                    10.5,
                    if active || hovered || pressed {
                        ink
                    } else {
                        ink_3
                    },
                    false,
                    TextAlign::Center,
                )?;
            }

            self.text_weight(
                target,
                &brush,
                "编辑器",
                layout.x + space_3,
                layout.font_top - 24.0,
                160.0,
                20.0,
                10.0,
                ink_3,
                false,
                TextAlign::Leading,
                600,
            )?;
            for (index, row) in settings.rows.iter().enumerate().take(3).skip(1) {
                let row_y = if index == 1 {
                    layout.font_top
                } else {
                    layout.line_top
                };
                if row.selected {
                    fill_round_rect(
                        target,
                        &brush,
                        layout.x + space_2,
                        row_y,
                        layout.width - space_2 * 2.0,
                        layout.row_height,
                        6.0,
                        select,
                    )?;
                }
                self.text(
                    target,
                    &brush,
                    &row.label,
                    layout.x + space_3 + 4.0,
                    row_y,
                    200.0,
                    layout.row_height,
                    11.5,
                    ink,
                    false,
                    TextAlign::Leading,
                )?;
                let (values, width, active_value): ([f32; 5], f32, f32) = if index == 1 {
                    (
                        [10.0, 11.0, 12.0, 13.0, 15.0],
                        30.0,
                        row.value
                            .split_whitespace()
                            .next()
                            .and_then(|value| value.parse().ok())
                            .unwrap_or(13.0),
                    )
                } else {
                    (
                        [60.0, 80.0, 100.0, 120.0, 160.0],
                        46.0,
                        row.value
                            .split_whitespace()
                            .next()
                            .and_then(|value| value.parse().ok())
                            .unwrap_or(100.0),
                    )
                };
                let total_width = values.len() as f32 * width + (values.len() - 1) as f32 * 4.0;
                let start_x = layout.x + layout.width - space_3 - total_width;
                for (slot, value) in values.iter().enumerate() {
                    let x = start_x + slot as f32 * (width + 4.0);
                    let active = (*value - active_value).abs() < 0.5;
                    let target_kind = if index == 1 {
                        SettingsTarget::FontSize(slot)
                    } else {
                        SettingsTarget::LineWidth(slot)
                    };
                    let hovered = model.settings_hover == Some(target_kind);
                    let pressed = model.settings_pressed == Some(target_kind);
                    let py = row_y + 4.0 + if pressed { 1.0 } else { 0.0 };
                    fill_round_rect(
                        target,
                        &brush,
                        x,
                        py,
                        width,
                        24.0,
                        5.0,
                        if pressed || active {
                            select
                        } else if hovered {
                            hover
                        } else {
                            edge_soft
                        },
                    )?;
                    if active || pressed {
                        stroke_round_rect(target, &brush, x, py, width, 24.0, 5.0, brand)?;
                    } else if hovered {
                        stroke_round_rect(target, &brush, x, py, width, 24.0, 5.0, edge)?;
                    }
                    self.text(
                        target,
                        &brush,
                        &format!("{value:.0}"),
                        x,
                        py,
                        width,
                        24.0,
                        9.5,
                        if active || hovered || pressed {
                            ink
                        } else {
                            ink_3
                        },
                        false,
                        TextAlign::Center,
                    )?;
                }
            }

            self.text_weight(
                target,
                &brush,
                "关键词高亮",
                layout.x + space_3,
                layout.keyword_top,
                84.0,
                layout.row_height,
                11.5,
                ink,
                false,
                TextAlign::Leading,
                500,
            )?;
            let keyword_import = layout.keyword_import_rect();
            let keyword_summary_x = layout.x + space_3 + 86.0;
            self.text(
                target,
                &brush,
                &settings.keyword_summary,
                keyword_summary_x,
                layout.keyword_top,
                (keyword_import.0 - keyword_summary_x - 8.0).max(80.0),
                layout.row_height,
                10.0,
                if settings.keyword_error {
                    danger
                } else {
                    ink_3
                },
                false,
                TextAlign::Leading,
            )?;
            for (rect, label, target_kind) in [
                (
                    layout.keyword_import_rect(),
                    "导入",
                    SettingsTarget::KeywordImport,
                ),
                (
                    layout.keyword_export_rect(),
                    "导出",
                    SettingsTarget::KeywordExport,
                ),
                (
                    layout.keyword_edit_rect(),
                    "编辑",
                    SettingsTarget::KeywordEdit,
                ),
                (
                    layout.keyword_reload_rect(),
                    "重载",
                    SettingsTarget::KeywordReload,
                ),
            ] {
                let (x, y, width, height) = rect;
                let hovered = model.settings_hover == Some(target_kind);
                let pressed = model.settings_pressed == Some(target_kind);
                let y = y + if pressed { 1.0 } else { 0.0 };
                fill_round_rect(
                    target,
                    &brush,
                    x,
                    y,
                    width,
                    height,
                    5.0,
                    if pressed {
                        select
                    } else if hovered {
                        hover
                    } else {
                        edge_soft
                    },
                )?;
                stroke_round_rect(
                    target,
                    &brush,
                    x,
                    y,
                    width,
                    height,
                    5.0,
                    if pressed || hovered { brand } else { edge },
                )?;
                self.text(
                    target,
                    &brush,
                    label,
                    x,
                    y,
                    width,
                    height,
                    9.5,
                    if pressed || hovered { ink } else { ink_3 },
                    false,
                    TextAlign::Center,
                )?;
            }

            self.text_weight(
                target,
                &brush,
                "快捷键",
                layout.x + space_3,
                layout.shortcut_top - 26.0,
                160.0,
                20.0,
                10.0,
                ink_3,
                false,
                TextAlign::Leading,
                600,
            )?;
            let shortcut_bottom = layout.update_top - 26.0;
            unsafe {
                target.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: layout.x + space_2,
                        top: layout.shortcut_top,
                        right: layout.x + layout.width - space_2,
                        bottom: shortcut_bottom,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            for (slot, row) in settings.rows.iter().enumerate().skip(3) {
                let shortcut = slot - 3;
                let column = shortcut % 2;
                let line = shortcut / 2;
                let x = layout.x + space_3 + column as f32 * (layout.column_width + space_3);
                let y = layout.shortcut_top + line as f32 * layout.shortcut_row_height
                    - layout.shortcut_scroll;
                if y + layout.shortcut_row_height <= layout.shortcut_top {
                    continue;
                }
                if y >= shortcut_bottom {
                    break;
                }
                let row_hover = model.settings_hover == Some(SettingsTarget::Shortcut(shortcut));
                let row_pressed =
                    model.settings_pressed == Some(SettingsTarget::Shortcut(shortcut));
                if row.selected || row_hover || row_pressed {
                    fill_round_rect(
                        target,
                        &brush,
                        x - 4.0,
                        y,
                        layout.column_width + 8.0,
                        layout.shortcut_row_height,
                        5.0,
                        if row.selected || row_pressed {
                            select
                        } else {
                            hover
                        },
                    )?;
                }
                self.text(
                    target,
                    &brush,
                    &row.label,
                    x,
                    y,
                    layout.column_width - 90.0,
                    layout.shortcut_row_height,
                    11.0,
                    if row.selected || row_hover || row_pressed {
                        ink
                    } else {
                        ink_2
                    },
                    false,
                    TextAlign::Leading,
                )?;
                let value = if row.capturing {
                    "按快捷键…".to_string()
                } else {
                    row.value.clone()
                };
                let badge_width = (self.measure(&value, 9.5, true)? + 14.0).max(44.0);
                let badge_x = x + layout.column_width - badge_width;
                let badge_y = y + 4.0 + if row_pressed { 1.0 } else { 0.0 };
                fill_round_rect(
                    target,
                    &brush,
                    badge_x,
                    badge_y,
                    badge_width,
                    20.0,
                    5.0,
                    if row.capturing || row_pressed {
                        select
                    } else if row_hover {
                        hover
                    } else {
                        edge_soft
                    },
                )?;
                if row.capturing || row_pressed {
                    stroke_round_rect(
                        target,
                        &brush,
                        badge_x,
                        badge_y,
                        badge_width,
                        20.0,
                        5.0,
                        brand,
                    )?;
                } else if row_hover {
                    stroke_round_rect(
                        target,
                        &brush,
                        badge_x,
                        badge_y,
                        badge_width,
                        20.0,
                        5.0,
                        edge,
                    )?;
                }
                self.text(
                    target,
                    &brush,
                    &value,
                    badge_x,
                    badge_y,
                    badge_width,
                    20.0,
                    9.5,
                    if row.capturing {
                        brand
                    } else if row_hover || row_pressed {
                        ink
                    } else {
                        ink_3
                    },
                    true,
                    TextAlign::Center,
                )?;
            }
            unsafe { target.PopAxisAlignedClip() };
            hairline_h(
                target,
                &brush,
                layout.x + space_2,
                layout.update_top - 26.0,
                layout.width - space_2 * 2.0,
                hair,
                edge_soft,
            )?;
            self.text_weight(
                target,
                &brush,
                "更新",
                layout.x + space_3,
                layout.update_top - 22.0,
                160.0,
                18.0,
                10.0,
                ink_3,
                false,
                TextAlign::Leading,
                600,
            )?;
            let update_summary = format!(
                "Nib v{} · {}",
                settings.update.version, settings.update.status
            );
            let (toggle_x, toggle_y, toggle_w, toggle_h) = layout.update_toggle_rect();
            let (btn_x, btn_y, btn_w, btn_h) = layout.update_button_rect();
            self.text(
                target,
                &brush,
                &update_summary,
                layout.x + space_3,
                layout.update_top,
                (toggle_x - (layout.x + space_3) - 8.0).max(120.0),
                layout.row_height,
                11.0,
                if settings.update.action_primary {
                    brand
                } else {
                    ink_2
                },
                false,
                TextAlign::Leading,
            )?;
            let toggle_label = if settings.update.auto_check {
                "启动检查: 开"
            } else {
                "启动检查: 关"
            };
            let toggle_hover = model.settings_hover == Some(SettingsTarget::UpdateToggle);
            let toggle_pressed = model.settings_pressed == Some(SettingsTarget::UpdateToggle);
            let toggle_y = toggle_y + if toggle_pressed { 1.0 } else { 0.0 };
            fill_round_rect(
                target,
                &brush,
                toggle_x,
                toggle_y,
                toggle_w,
                toggle_h,
                5.0,
                if toggle_pressed || settings.update.auto_check {
                    select
                } else if toggle_hover {
                    hover
                } else {
                    edge_soft
                },
            )?;
            if settings.update.auto_check || toggle_pressed {
                stroke_round_rect(
                    target, &brush, toggle_x, toggle_y, toggle_w, toggle_h, 5.0, brand,
                )?;
            } else if toggle_hover {
                stroke_round_rect(
                    target, &brush, toggle_x, toggle_y, toggle_w, toggle_h, 5.0, edge,
                )?;
            }
            self.text(
                target,
                &brush,
                toggle_label,
                toggle_x,
                toggle_y,
                toggle_w,
                toggle_h,
                10.0,
                if settings.update.auto_check || toggle_hover || toggle_pressed {
                    ink
                } else {
                    ink_3
                },
                false,
                TextAlign::Center,
            )?;
            let btn_hover = model.settings_hover == Some(SettingsTarget::UpdateAction);
            let btn_pressed = model.settings_pressed == Some(SettingsTarget::UpdateAction);
            let btn_y = btn_y + if btn_pressed { 1.0 } else { 0.0 };
            fill_round_rect(
                target,
                &brush,
                btn_x,
                btn_y,
                btn_w,
                btn_h,
                5.0,
                if settings.update.action_primary {
                    brand
                } else if btn_pressed {
                    select
                } else if btn_hover {
                    hover
                } else {
                    edge_soft
                },
            )?;
            if !settings.update.action_primary {
                stroke_round_rect(
                    target,
                    &brush,
                    btn_x,
                    btn_y,
                    btn_w,
                    btn_h,
                    5.0,
                    if btn_pressed || btn_hover {
                        brand
                    } else {
                        edge
                    },
                )?;
            }
            self.text_weight(
                target,
                &brush,
                &settings.update.action_label,
                btn_x,
                btn_y,
                btn_w,
                btn_h,
                10.5,
                if settings.update.action_primary {
                    self.tokens.color("app", model.dark)
                } else if settings.update.busy {
                    ink_3
                } else {
                    ink
                },
                false,
                TextAlign::Center,
                if settings.update.action_primary || btn_hover || btn_pressed {
                    600
                } else {
                    500
                },
            )?;
            let capturing = settings.rows.iter().any(|row| row.capturing);
            let capture_hint = if capturing {
                "正在捕获快捷键 · 按下组合键完成 · Esc 取消"
            } else {
                "上下选择 · 左右调整 · Enter 重绑快捷键 · Esc 关闭"
            };
            self.text(
                target,
                &brush,
                capture_hint,
                layout.x + space_3,
                layout.y + layout.height - 32.0,
                layout.width - space_3 * 2.0,
                24.0,
                10.0,
                if capturing { danger } else { ink_3 },
                false,
                TextAlign::Leading,
            )?;
        }
        if let Some(view) = &model.dialog {
            let scrim = self.tokens.color("scrim", model.dark);
            fill_rect(target, &brush, 0.0, 0.0, width, height, scrim)?;
            let layout = self.dialog_layout(width, height, &view.dialog);
            let panel = layout.panel;
            let shadow = self.tokens.color("shadow-pop-color", model.dark);
            let shadow = with_alpha(shadow, if model.dark { 0x2E } else { 0x14 });
            for offset in [18.0, 9.0, 4.0] {
                let spread = offset * 0.45;
                fill_round_rect(
                    target,
                    &brush,
                    panel.x - spread,
                    panel.y - spread + offset * 0.5,
                    panel.width + spread * 2.0,
                    panel.height + spread * 2.0,
                    12.0 + spread,
                    shadow,
                )?;
            }
            fill_round_rect(
                target,
                &brush,
                panel.x,
                panel.y,
                panel.width,
                panel.height,
                12.0,
                edge,
            )?;
            fill_round_rect(
                target,
                &brush,
                panel.x + hair,
                panel.y + hair,
                panel.width - hair * 2.0,
                panel.height - hair * 2.0,
                11.0,
                raised,
            )?;
            let pad = self.tokens.px("space-6");
            let icon_size = self.tokens.px("dialog-icon");
            let warning = self.tokens.color("warning", model.dark);
            let danger = self.tokens.color("danger", model.dark);
            let on_brand = self.tokens.color("app", model.dark);
            let focus = self.tokens.color("focus-ring", model.dark);
            let hover = self.tokens.color("hover", model.dark);
            let tone = match view.dialog.tone {
                Tone::Info => brand,
                Tone::Warning => warning,
                Tone::Danger => danger,
            };
            let badge_x = panel.x + pad;
            let badge_y = panel.y + pad;
            fill_round_rect(
                target,
                &brush,
                badge_x,
                badge_y,
                icon_size,
                icon_size,
                icon_size * 0.5,
                with_alpha(tone, 0x24),
            )?;
            self.text_weight(
                target,
                &brush,
                match view.dialog.tone {
                    Tone::Info => "i",
                    Tone::Warning | Tone::Danger => "!",
                },
                badge_x,
                badge_y,
                icon_size,
                icon_size,
                15.0,
                tone,
                false,
                TextAlign::Center,
                600,
            )?;
            let title_x = badge_x + icon_size + 12.0;
            self.text_weight(
                target,
                &brush,
                &view.dialog.title,
                title_x,
                badge_y,
                (panel.x + panel.width - pad - title_x).max(60.0),
                icon_size,
                15.0,
                ink,
                false,
                TextAlign::Leading,
                600,
            )?;
            self.text_wrapped(
                target,
                &brush,
                &view.dialog.body,
                panel.x + pad,
                layout.body_top,
                (panel.width - pad * 2.0).max(80.0),
                layout.body_height,
                13.0,
                ink_2,
                400,
            )?;
            for (index, button) in view.dialog.buttons.iter().enumerate() {
                let Some(rect) = layout.buttons.get(index).copied() else {
                    continue;
                };
                let hovered = view.hover == Some(index);
                let pressed = view.pressed == Some(index) && hovered;
                let (fill, label) = match button.style {
                    ButtonStyle::Primary => (
                        if pressed {
                            mix(brand, 0xFF00_0000, 0.18)
                        } else if hovered {
                            mix(brand, 0xFF00_0000, 0.08)
                        } else {
                            brand
                        },
                        on_brand,
                    ),
                    ButtonStyle::Destructive => (
                        if pressed {
                            with_alpha(danger, 0x2E)
                        } else if hovered {
                            with_alpha(danger, 0x24)
                        } else {
                            with_alpha(danger, 0x14)
                        },
                        danger,
                    ),
                    ButtonStyle::Neutral => (
                        if pressed {
                            mix(hover, ink, 0.08)
                        } else if hovered {
                            hover
                        } else {
                            raised
                        },
                        ink,
                    ),
                };
                if fill >> 24 != 0 {
                    fill_round_rect(
                        target,
                        &brush,
                        rect.x,
                        rect.y,
                        rect.width,
                        rect.height,
                        6.0,
                        fill,
                    )?;
                }
                let border = match button.style {
                    ButtonStyle::Neutral => Some(edge),
                    ButtonStyle::Destructive => Some(with_alpha(
                        danger,
                        if hovered || pressed { 0x4A } else { 0x30 },
                    )),
                    _ => None,
                };
                if let Some(border) = border {
                    stroke_round_rect(
                        target,
                        &brush,
                        rect.x + hair * 0.5,
                        rect.y + hair * 0.5,
                        rect.width - hair,
                        rect.height - hair,
                        6.0,
                        border,
                    )?;
                }
                if view.dialog.buttons.len() > 1 && view.dialog.selected() == index {
                    stroke_round_rect(
                        target,
                        &brush,
                        rect.x - 2.0,
                        rect.y - 2.0,
                        rect.width + 4.0,
                        rect.height + 4.0,
                        8.0,
                        focus,
                    )?;
                }
                self.text_weight(
                    target,
                    &brush,
                    &button.label,
                    rect.x,
                    rect.y,
                    rect.width,
                    rect.height,
                    13.0,
                    label,
                    false,
                    TextAlign::Center,
                    500,
                )?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn code_line(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        line: &str,
        syntax: &[StyleSpan],
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        size: f32,
        advance: f32,
        ink: u32,
        palette: [u32; 8],
        terminal: [u32; 3],
    ) -> windows::core::Result<()> {
        let length = line.chars().count();
        let mut cursor = 0usize;
        let mut draw_x = x;
        for span in syntax {
            let start = span.start.max(cursor).min(length);
            let end = span.end.min(length);
            if start >= end || end <= cursor {
                continue;
            }
            if start > cursor {
                let plain = char_slice(line, cursor, start);
                self.text(
                    target,
                    brush,
                    &plain,
                    draw_x,
                    y,
                    width - (draw_x - x),
                    height,
                    size,
                    ink,
                    true,
                    TextAlign::Leading,
                )?;
                draw_x += self.mono_text_advance(&plain, size, advance)?;
            }
            let styled = char_slice(line, start, end);
            let tone = alert_tone(span.style, terminal[0], terminal[1], terminal[2]);
            let color = match span.style {
                SyntaxStyle::Comment => palette[0],
                SyntaxStyle::Keyword => palette[1],
                SyntaxStyle::String => palette[2],
                SyntaxStyle::Number => palette[3],
                SyntaxStyle::Type => palette[4],
                SyntaxStyle::Function => palette[5],
                SyntaxStyle::Property => palette[6],
                SyntaxStyle::Constant => palette[7],
                SyntaxStyle::Highlight => terminal[0],
                SyntaxStyle::Warning => terminal[1],
                SyntaxStyle::Danger => terminal[2],
                SyntaxStyle::Custom { foreground, .. } => foreground.unwrap_or(ink),
                SyntaxStyle::Plain => ink,
            };
            let styled_width = self.mono_text_advance(&styled, size, advance)?;
            if let Some(tone) = tone {
                fill_round_rect(
                    target,
                    brush,
                    draw_x - 1.0,
                    y + 2.0,
                    styled_width + 2.0,
                    (height - 4.0).max(1.0),
                    3.0,
                    tone.fill.unwrap_or_else(|| with_alpha(tone.rail, 0x38)),
                )?;
            }
            self.text(
                target,
                brush,
                &styled,
                draw_x,
                y,
                width - (draw_x - x),
                height,
                size,
                color,
                true,
                TextAlign::Leading,
            )?;
            draw_x += styled_width;
            cursor = end;
        }
        if cursor < length {
            let tail = char_slice(line, cursor, length);
            self.text(
                target,
                brush,
                &tail,
                draw_x,
                y,
                width - (draw_x - x),
                height,
                size,
                ink,
                true,
                TextAlign::Leading,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        text: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        size: f32,
        color: u32,
        mono: bool,
        align: TextAlign,
    ) -> windows::core::Result<()> {
        set_color(brush, color)?;
        let layout = self.layout(text, size, mono, align, width, height)?;
        unsafe {
            target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &layout,
                &brush.0,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn text_weight(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        text: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        size: f32,
        color: u32,
        mono: bool,
        align: TextAlign,
        weight: u16,
    ) -> windows::core::Result<()> {
        set_color(brush, color)?;
        let layout = self.layout_weight(text, size, mono, align, width, height, weight)?;
        unsafe {
            target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &layout,
                &brush.0,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn text_ellipsis_weight(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        text: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        size: f32,
        color: u32,
        mono: bool,
        align: TextAlign,
        weight: u16,
    ) -> windows::core::Result<()> {
        let clamped_w = width.max(1.0);
        set_color(brush, color)?;
        let layout =
            self.layout_ellipsis_weight(text, size, mono, align, clamped_w, height, weight)?;
        unsafe {
            target.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + clamped_w,
                    bottom: y + height.max(1.0),
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &layout,
                &brush.0,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            target.PopAxisAlignedClip();
        }
        Ok(())
    }

    fn measure(&mut self, text: &str, size: f32, mono: bool) -> windows::core::Result<f32> {
        let layout = self.layout(text, size, mono, TextAlign::Leading, 10_000.0, 100.0)?;
        let mut metrics = unsafe { std::mem::zeroed() };
        unsafe { layout.GetMetrics(&mut metrics)? };
        Ok(metrics.widthIncludingTrailingWhitespace)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_wrapped(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        text: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        size: f32,
        color: u32,
        weight: u16,
    ) -> windows::core::Result<()> {
        set_color(brush, color)?;
        let layout = self.layout_wrapped(text, size, false, width, height, weight)?;
        unsafe {
            target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &layout,
                &brush.0,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    fn wrapped_height(&mut self, text: &str, size: f32, width: f32) -> f32 {
        let Ok(layout) = self.layout_wrapped(text, size, false, width, 4_000.0, 400) else {
            return size * 1.6;
        };
        let mut metrics = unsafe { std::mem::zeroed() };
        if unsafe { layout.GetMetrics(&mut metrics) }.is_err() {
            return size * 1.6;
        }
        metrics.height.max(size * 1.4)
    }

    fn mono_text_advance(
        &mut self,
        text: &str,
        size: f32,
        advance: f32,
    ) -> windows::core::Result<f32> {
        if text
            .chars()
            .all(|character| character.is_ascii_graphic() || character == ' ')
        {
            Ok(text.len() as f32 * advance)
        } else {
            self.measure(text, size, true)
        }
    }

    /// Map a horizontal point to the nearest caret column using the same
    /// glyph metrics that draw the editor text.
    pub fn column_for_x(&mut self, text: &str, x: f32, size: f32, advance: f32) -> usize {
        let char_count = text.chars().count();
        if char_count == 0 || x <= 0.0 {
            return 0;
        }
        let width = self
            .mono_text_advance(text, size, advance)
            .unwrap_or(char_count as f32 * advance);
        if x >= width {
            return char_count;
        }

        let Ok(layout) = self.layout(text, size, true, TextAlign::Leading, 10_000.0, 100.0) else {
            return ((x / advance.max(1.0)).round() as usize).min(char_count);
        };
        let mut trailing = BOOL::default();
        let mut inside = BOOL::default();
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { layout.HitTestPoint(x, 50.0, &mut trailing, &mut inside, &mut metrics) }
            .is_err()
        {
            return ((x / advance.max(1.0)).round() as usize).min(char_count);
        }

        let cluster_start = metrics.textPosition as usize;
        let cluster_len = metrics.length.max(1) as usize;
        let caret_utf16 = if trailing.as_bool() {
            cluster_start.saturating_add(cluster_len)
        } else {
            cluster_start
        };
        let mut utf16 = 0usize;
        for (column, character) in text.chars().enumerate() {
            if utf16 >= caret_utf16 {
                return column;
            }
            utf16 += character.len_utf16();
        }
        char_count
    }

    fn format(
        &mut self,
        size: f32,
        mono: bool,
        align: TextAlign,
        weight: u16,
        wrap: bool,
        ellipsis: bool,
    ) -> windows::core::Result<IDWriteTextFormat> {
        let key = FormatKey {
            size_q: (size * 64.0).round() as u32,
            mono,
            align,
            weight,
            wrap,
            ellipsis,
        };
        if let Some(format) = self.formats.get(&key) {
            return Ok(format.clone());
        }
        let family = HSTRING::from(if mono {
            self.mono_font.as_str()
        } else {
            self.sans_font.as_str()
        });
        let locale = HSTRING::from("zh-cn");
        let format = unsafe {
            self.dwrite.CreateTextFormat(
                &family,
                None,
                DWRITE_FONT_WEIGHT(weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &locale,
            )?
        };
        unsafe {
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            })?;
            format.SetTextAlignment(match align {
                TextAlign::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            if ellipsis {
                let sign = self.dwrite.CreateEllipsisTrimmingSign(&format)?;
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                format.SetTrimming(&trimming, &sign)?;
            }
        }
        self.formats.insert(key, format.clone());
        Ok(format)
    }

    #[allow(clippy::too_many_arguments)]
    fn tab(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        title: &str,
        active: bool,
        dirty: bool,
        show_close: bool,
        close_hover: bool,
        raised: u32,
        brand: u32,
        warning: u32,
        edge: u32,
        edge_soft: u32,
        hover_bg: u32,
        ink: u32,
        ink_2: u32,
        ink_3: u32,
    ) -> windows::core::Result<()> {
        if active {
            fill_round_rect(target, brush, x, y, width, height, 6.0, edge)?;
            fill_round_rect(
                target,
                brush,
                x + 1.0,
                y + 1.0,
                (width - 2.0).max(1.0),
                (height - 2.0).max(1.0),
                5.0,
                raised,
            )?;
        } else if show_close {
            fill_round_rect(target, brush, x, y, width, height, 6.0, hover_bg)?;
        }
        if active {
            fill_round_rect(
                target,
                brush,
                x + 10.0,
                y + height / 2.0 - 2.5,
                5.0,
                5.0,
                2.5,
                if dirty { warning } else { brand },
            )?;
        } else {
            self.icon(
                target,
                brush,
                Icon::File,
                x + 13.0,
                y + height / 2.0,
                11.5,
                ink_3,
                tokens_stroke(&self.tokens),
            )?;
        }
        let text_left = if active { x + 21.0 } else { x + 24.0 };
        let show_right_dirty = dirty && !active && !show_close;
        let right_reserve = if show_close {
            24.0
        } else if show_right_dirty {
            20.0
        } else {
            10.0
        };
        let title_width = (x + width - right_reserve - text_left).max(1.0);
        self.text_ellipsis_weight(
            target,
            brush,
            title,
            text_left,
            y,
            title_width,
            height,
            11.5,
            if active { ink } else { ink_2 },
            false,
            TextAlign::Leading,
            if active { 500 } else { 400 },
        )?;
        if show_right_dirty {
            fill_round_rect(
                target,
                brush,
                x + width - 14.2,
                y + height / 2.0 - 2.2,
                4.4,
                4.4,
                2.2,
                warning,
            )?;
        }
        if show_close {
            if close_hover {
                fill_round_rect(
                    target,
                    brush,
                    x + width - 22.0,
                    y + height / 2.0 - 8.0,
                    16.0,
                    16.0,
                    4.0,
                    edge_soft,
                )?;
            }
            self.icon(
                target,
                brush,
                Icon::Close,
                x + width - 14.0,
                y + height / 2.0,
                7.0,
                if close_hover { ink } else { ink_3 },
                tokens_stroke(&self.tokens),
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn chip(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        label: &str,
        active: bool,
        raised: u32,
        select: u32,
        edge: u32,
        brand: u32,
        ink_3: u32,
    ) -> windows::core::Result<()> {
        let fill = if active { select } else { raised };
        let border = if active { brand } else { edge };
        fill_round_rect(target, brush, x, y, width, height, 4.0, border)?;
        fill_round_rect(
            target,
            brush,
            x + 1.0,
            y + 1.0,
            width - 2.0,
            height - 2.0,
            3.0,
            fill,
        )?;
        self.text(
            target,
            brush,
            label,
            x,
            y,
            width,
            height,
            10.0,
            if active { brand } else { ink_3 },
            true,
            TextAlign::Center,
        )
    }

    /// Focus underline, inline IME composition underline and text caret for a
    /// focused Find/Replace input. `rect` is the input box; text is drawn at
    /// 12px sans, leading-aligned at `rect.0`.
    #[allow(clippy::too_many_arguments)]
    fn draw_find_input_focus(
        &mut self,
        target: &ID2D1RenderTarget,
        brush: &Brush,
        rect: (f32, f32, f32, f32),
        text: &str,
        composition: Option<(usize, usize)>,
        brand: u32,
        hair: f32,
    ) -> windows::core::Result<()> {
        let (x, y, w, h) = rect;
        let limit = (w - 2.0).max(0.0);
        fill_rect(target, brush, x - 1.0, y + h - 3.0, w + 2.0, hair, brand)?;
        let text_w = if text.is_empty() {
            0.0
        } else {
            self.measure(text, 12.0, false)?.clamp(0.0, limit)
        };
        if let Some((start, end)) = composition.filter(|_| !text.is_empty()) {
            let count = text.chars().count();
            let start = start.min(count);
            let end = end.clamp(start, count);
            if end > start {
                let prefix_w = self
                    .measure(&char_prefix(text, start), 12.0, false)?
                    .clamp(0.0, limit);
                let marked_w = self
                    .measure(&char_slice(text, start, end), 12.0, false)?
                    .clamp(0.0, (limit - prefix_w).max(0.0));
                fill_rect(
                    target,
                    brush,
                    x + prefix_w,
                    y + h / 2.0 + 9.0,
                    marked_w.max(hair),
                    hair,
                    brand,
                )?;
            }
        }
        let caret_h = 14.0;
        fill_rect(
            target,
            brush,
            x + text_w,
            y + (h - caret_h) / 2.0,
            self.tokens.px("caret-width"),
            caret_h,
            brand,
        )
    }
}

fn build_icon(factory: &ID2D1Factory, icon: Icon) -> windows::core::Result<ID2D1PathGeometry> {
    let geometry = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geometry.Open()? };
    let simplified: &ID2D1SimplifiedGeometrySink = (&sink).into();
    match icon {
        Icon::Explorer => {
            figure(
                &sink,
                simplified,
                &[
                    (0.1, 0.3),
                    (0.38, 0.3),
                    (0.46, 0.38),
                    (0.9, 0.38),
                    (0.9, 0.8),
                    (0.1, 0.8),
                ],
                true,
            );
        }
        Icon::Search => {
            circle_path(&sink, simplified, 0.42, 0.42, 0.28);
            figure(&sink, simplified, &[(0.64, 0.64), (0.88, 0.88)], false);
        }
        Icon::Command => {
            figure(
                &sink,
                simplified,
                &[(0.3, 0.3), (0.7, 0.3), (0.7, 0.7), (0.3, 0.7)],
                true,
            );
            for (x, y) in [(0.22, 0.22), (0.78, 0.22), (0.22, 0.78), (0.78, 0.78)] {
                circle_path(&sink, simplified, x, y, 0.12);
            }
        }
        Icon::Settings => {
            let mut points = Vec::with_capacity(16);
            for index in 0..16 {
                let angle = index as f32 * std::f32::consts::TAU / 16.0;
                let radius = if index % 2 == 0 { 0.38 } else { 0.26 };
                points.push((0.5 + angle.cos() * radius, 0.5 + angle.sin() * radius));
            }
            figure(&sink, simplified, &points, true);
            circle_path(&sink, simplified, 0.5, 0.5, 0.11);
        }
        Icon::Panel => {
            figure(
                &sink,
                simplified,
                &[(0.12, 0.18), (0.88, 0.18), (0.88, 0.82), (0.12, 0.82)],
                true,
            );
            figure(&sink, simplified, &[(0.38, 0.18), (0.38, 0.82)], false);
        }
        Icon::NewFile => {
            figure(
                &sink,
                simplified,
                &[(0.2, 0.1), (0.58, 0.1), (0.8, 0.32), (0.8, 0.9), (0.2, 0.9)],
                true,
            );
            figure(
                &sink,
                simplified,
                &[(0.58, 0.1), (0.58, 0.32), (0.8, 0.32)],
                false,
            );
            figure(&sink, simplified, &[(0.5, 0.5), (0.5, 0.74)], false);
            figure(&sink, simplified, &[(0.38, 0.62), (0.62, 0.62)], false);
        }
        Icon::Refresh => {
            arc(&sink, simplified, 0.5, 0.5, 0.3, -0.45, 4.4);
            figure(&sink, simplified, &[(0.62, 0.14), (0.84, 0.14)], false);
            figure(&sink, simplified, &[(0.84, 0.14), (0.84, 0.36)], false);
        }
        Icon::Filter => {
            figure(&sink, simplified, &[(0.16, 0.28), (0.84, 0.28)], false);
            figure(&sink, simplified, &[(0.3, 0.5), (0.7, 0.5)], false);
            figure(&sink, simplified, &[(0.43, 0.72), (0.57, 0.72)], false);
        }
        Icon::Folder => {
            figure(
                &sink,
                simplified,
                &[
                    (0.12, 0.28),
                    (0.4, 0.28),
                    (0.48, 0.38),
                    (0.88, 0.38),
                    (0.88, 0.78),
                    (0.12, 0.78),
                ],
                true,
            );
        }
        Icon::ChevronRight => {
            figure(
                &sink,
                simplified,
                &[(0.36, 0.2), (0.64, 0.5), (0.36, 0.8)],
                false,
            );
        }
        Icon::ChevronDown => {
            figure(
                &sink,
                simplified,
                &[(0.2, 0.36), (0.5, 0.64), (0.8, 0.36)],
                false,
            );
        }
        Icon::ChevronUp => {
            figure(
                &sink,
                simplified,
                &[(0.2, 0.64), (0.5, 0.36), (0.8, 0.64)],
                false,
            );
        }
        Icon::File => {
            figure(
                &sink,
                simplified,
                &[
                    (0.22, 0.1),
                    (0.58, 0.1),
                    (0.8, 0.32),
                    (0.8, 0.9),
                    (0.22, 0.9),
                ],
                true,
            );
            figure(
                &sink,
                simplified,
                &[(0.58, 0.1), (0.58, 0.32), (0.8, 0.32)],
                false,
            );
        }
        Icon::Sun => {
            circle_path(&sink, simplified, 0.5, 0.5, 0.18);
            for index in 0..8 {
                let angle = index as f32 * std::f32::consts::TAU / 8.0;
                let inner = 0.31;
                let outer = 0.44;
                figure(
                    &sink,
                    simplified,
                    &[
                        (0.5 + angle.cos() * inner, 0.5 + angle.sin() * inner),
                        (0.5 + angle.cos() * outer, 0.5 + angle.sin() * outer),
                    ],
                    false,
                );
            }
        }
        Icon::Moon => {
            bezier_figure(
                &sink,
                simplified,
                (0.64, 0.12),
                &[
                    ((0.3, 0.18), (0.14, 0.5), (0.24, 0.74)),
                    ((0.34, 0.94), (0.66, 0.98), (0.84, 0.78)),
                    ((0.62, 0.72), (0.5, 0.4), (0.74, 0.18)),
                ],
                true,
            );
        }
        Icon::Minimize => {
            figure(&sink, simplified, &[(0.16, 0.5), (0.84, 0.5)], false);
        }
        Icon::Maximize => {
            figure(
                &sink,
                simplified,
                &[(0.18, 0.18), (0.82, 0.18), (0.82, 0.82), (0.18, 0.82)],
                true,
            );
        }
        Icon::Restore => {
            figure(
                &sink,
                simplified,
                &[(0.16, 0.3), (0.7, 0.3), (0.7, 0.84), (0.16, 0.84)],
                true,
            );
            figure(
                &sink,
                simplified,
                &[
                    (0.3, 0.3),
                    (0.3, 0.16),
                    (0.84, 0.16),
                    (0.84, 0.7),
                    (0.7, 0.7),
                ],
                false,
            );
        }
        Icon::Close => {
            figure(&sink, simplified, &[(0.2, 0.2), (0.8, 0.8)], false);
            figure(&sink, simplified, &[(0.2, 0.8), (0.8, 0.2)], false);
        }
    }
    unsafe { simplified.Close()? };
    Ok(geometry)
}

fn build_filled_polygon(
    factory: &ID2D1Factory,
    points: &[(f32, f32)],
) -> windows::core::Result<ID2D1PathGeometry> {
    let geometry = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { geometry.Open()? };
    let simplified: &ID2D1SimplifiedGeometrySink = (&sink).into();
    if let Some((x, y)) = points.first() {
        unsafe {
            simplified.BeginFigure(Vector2 { X: *x, Y: *y }, D2D1_FIGURE_BEGIN_FILLED);
            for (px, py) in &points[1..] {
                sink.AddLine(Vector2 { X: *px, Y: *py });
            }
            simplified.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
    }
    unsafe { simplified.Close()? };
    Ok(geometry)
}

fn figure(
    sink: &ID2D1GeometrySink,
    simplified: &ID2D1SimplifiedGeometrySink,
    points: &[(f32, f32)],
    closed: bool,
) {
    let Some((x, y)) = points.first() else {
        return;
    };
    unsafe {
        simplified.BeginFigure(Vector2 { X: *x, Y: *y }, D2D1_FIGURE_BEGIN_HOLLOW);
        for (x, y) in &points[1..] {
            sink.AddLine(Vector2 { X: *x, Y: *y });
        }
        simplified.EndFigure(if closed {
            D2D1_FIGURE_END_CLOSED
        } else {
            D2D1_FIGURE_END_OPEN
        });
    }
}

type CubicSegment = ((f32, f32), (f32, f32), (f32, f32));

fn bezier_figure(
    sink: &ID2D1GeometrySink,
    simplified: &ID2D1SimplifiedGeometrySink,
    start: (f32, f32),
    segments: &[CubicSegment],
    closed: bool,
) {
    unsafe {
        simplified.BeginFigure(
            Vector2 {
                X: start.0,
                Y: start.1,
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        for (control1, control2, end) in segments {
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 {
                    X: control1.0,
                    Y: control1.1,
                },
                point2: Vector2 {
                    X: control2.0,
                    Y: control2.1,
                },
                point3: Vector2 { X: end.0, Y: end.1 },
            });
        }
        simplified.EndFigure(if closed {
            D2D1_FIGURE_END_CLOSED
        } else {
            D2D1_FIGURE_END_OPEN
        });
    }
}

fn circle_path(
    sink: &ID2D1GeometrySink,
    simplified: &ID2D1SimplifiedGeometrySink,
    cx: f32,
    cy: f32,
    radius: f32,
) {
    let k = 0.552_284_8 * radius;
    bezier_figure(
        sink,
        simplified,
        (cx + radius, cy),
        &[
            (
                (cx + radius, cy + k),
                (cx + k, cy + radius),
                (cx, cy + radius),
            ),
            (
                (cx - k, cy + radius),
                (cx - radius, cy + k),
                (cx - radius, cy),
            ),
            (
                (cx - radius, cy - k),
                (cx - k, cy - radius),
                (cx, cy - radius),
            ),
            (
                (cx + k, cy - radius),
                (cx + radius, cy - k),
                (cx + radius, cy),
            ),
        ],
        true,
    );
}

fn arc(
    sink: &ID2D1GeometrySink,
    simplified: &ID2D1SimplifiedGeometrySink,
    cx: f32,
    cy: f32,
    radius: f32,
    start: f32,
    end: f32,
) {
    let steps = ((end - start).abs() / (std::f32::consts::FRAC_PI_2)).ceil() as usize;
    let steps = steps.max(1);
    let step = (end - start) / steps as f32;
    let start_point = (cx + radius * start.cos(), cy + radius * start.sin());
    unsafe {
        simplified.BeginFigure(
            Vector2 {
                X: start_point.0,
                Y: start_point.1,
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        for index in 0..steps {
            let a0 = start + step * index as f32;
            let a1 = a0 + step;
            let k = 4.0 / 3.0 * (step / 4.0).tan();
            let p0 = (cx + radius * a0.cos(), cy + radius * a0.sin());
            let p3 = (cx + radius * a1.cos(), cy + radius * a1.sin());
            let t0 = (-a0.sin(), a0.cos());
            let t1 = (-a1.sin(), a1.cos());
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: Vector2 {
                    X: p0.0 + t0.0 * radius * k,
                    Y: p0.1 + t0.1 * radius * k,
                },
                point2: Vector2 {
                    X: p3.0 - t1.0 * radius * k,
                    Y: p3.1 - t1.1 * radius * k,
                },
                point3: Vector2 { X: p3.0, Y: p3.1 },
            });
        }
        simplified.EndFigure(D2D1_FIGURE_END_OPEN);
    }
}

struct Brush(ID2D1SolidColorBrush);

fn tokens_stroke(tokens: &Tokens) -> f32 {
    tokens.px("icon-stroke")
}

fn file_icon_color(tokens: &Tokens, name: &str, dark: bool) -> u32 {
    let lower = name.to_lowercase();
    let token = if lower.ends_with(".rs") {
        "file-rust"
    } else if lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".js")
        || lower.ends_with(".jsx")
    {
        "file-script"
    } else if lower.ends_with(".py") {
        "file-python"
    } else if lower.ends_with(".json") || lower.ends_with(".toml") || lower.ends_with(".yaml") {
        "file-data"
    } else if lower.ends_with(".md") {
        "file-markdown"
    } else if lower.ends_with(".c")
        || lower.ends_with(".h")
        || lower.ends_with(".cpp")
        || lower.ends_with(".hpp")
    {
        "file-native"
    } else {
        "syntax-comment"
    };
    tokens.color(token, dark)
}

fn render_target_properties(scale: f32) -> D2D1_RENDER_TARGET_PROPERTIES {
    D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0 * scale,
        dpiY: 96.0 * scale,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    }
}

pub fn factory() -> windows::core::Result<windows::Win32::Graphics::Direct2D::ID2D1Factory> {
    unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
}

/// Resolve token-backed editor metrics for an allowed font-size preset.
pub fn editor_metrics(font_size: f32) -> (f32, f32) {
    let tokens = Tokens::load();
    match font_size.round() as i32 {
        10 => (tokens.px("editor-line-10"), tokens.px("editor-advance-10")),
        11 => (tokens.px("editor-line-11"), tokens.px("editor-advance-11")),
        12 => (tokens.px("editor-line-12"), tokens.px("editor-advance-12")),
        15 => (tokens.px("editor-line-15"), tokens.px("editor-advance-15")),
        _ => (
            tokens.px("editor-line-height"),
            tokens.px("editor-mono-advance"),
        ),
    }
}

pub fn create_dc_target(
    factory: &windows::Win32::Graphics::Direct2D::ID2D1Factory,
    scale: f32,
) -> windows::core::Result<ID2D1DCRenderTarget> {
    let mut props = render_target_properties(scale);
    props.r#type = D2D1_RENDER_TARGET_TYPE_SOFTWARE;
    unsafe { factory.CreateDCRenderTarget(&props) }
}

pub fn color(value: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((value >> 16) & 0xFF) as f32 / 255.0,
        g: ((value >> 8) & 0xFF) as f32 / 255.0,
        b: (value & 0xFF) as f32 / 255.0,
        a: ((value >> 24) & 0xFF) as f32 / 255.0,
    }
}

fn with_alpha(value: u32, alpha: u8) -> u32 {
    (value & 0x00FF_FFFF) | ((alpha as u32) << 24)
}

#[derive(Clone, Copy)]
struct AlertTone {
    rank: u8,
    rail: u32,
    line: u32,
    fill: Option<u32>,
}

fn alert_tone(style: SyntaxStyle, brand: u32, warning: u32, danger: u32) -> Option<AlertTone> {
    match style {
        SyntaxStyle::Highlight => Some(AlertTone {
            rank: 1,
            rail: brand,
            line: with_alpha(brand, 0x18),
            fill: None,
        }),
        SyntaxStyle::Warning => Some(AlertTone {
            rank: 2,
            rail: warning,
            line: with_alpha(warning, 0x18),
            fill: None,
        }),
        SyntaxStyle::Danger => Some(AlertTone {
            rank: 3,
            rail: danger,
            line: with_alpha(danger, 0x18),
            fill: None,
        }),
        SyntaxStyle::Custom {
            foreground,
            background,
        } => {
            let rail = foreground.or(background).unwrap_or(brand);
            let line = with_alpha(background.or(foreground).unwrap_or(brand), 0x20);
            Some(AlertTone {
                rank: 4,
                rail,
                line,
                fill: background,
            })
        }
        _ => None,
    }
}

fn mix(from: u32, to: u32, amount: f32) -> u32 {
    let amount = amount.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let a = ((from >> shift) & 0xFF) as f32;
        let b = ((to >> shift) & 0xFF) as f32;
        (((a + (b - a) * amount).round() as i32).clamp(0, 255) as u32) << shift
    };
    channel(0) | channel(8) | channel(16) | channel(24)
}

fn set_color(brush: &Brush, value: u32) -> windows::core::Result<()> {
    unsafe { brush.0.SetColor(&color(value)) };
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn stroke_round_rect(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    value: u32,
) -> windows::core::Result<()> {
    set_color(brush, value)?;
    let rect = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        },
        radiusX: radius,
        radiusY: radius,
    };
    unsafe { target.DrawRoundedRectangle(&rect, &brush.0, 1.0, None) };
    Ok(())
}

fn fill_rect(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    value: u32,
) -> windows::core::Result<()> {
    if width <= 0.0 || height <= 0.0 {
        return Ok(());
    }
    set_color(brush, value)?;
    let rect = D2D_RECT_F {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    unsafe { target.FillRectangle(&rect, &brush.0) };
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn fill_round_rect(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    value: u32,
) -> windows::core::Result<()> {
    set_color(brush, value)?;
    let rect = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        },
        radiusX: radius,
        radiusY: radius,
    };
    unsafe { target.FillRoundedRectangle(&rect, &brush.0) };
    Ok(())
}

fn hairline_h(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    x: f32,
    y: f32,
    width: f32,
    hair: f32,
    value: u32,
) -> windows::core::Result<()> {
    unsafe { target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED) };
    fill_rect(target, brush, x, y - hair, width, hair, value)?;
    unsafe { target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    Ok(())
}

fn hairline_v(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    x: f32,
    y: f32,
    height: f32,
    hair: f32,
    value: u32,
) -> windows::core::Result<()> {
    unsafe { target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED) };
    fill_rect(target, brush, x - hair, y, hair, height, value)?;
    unsafe { target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    Ok(())
}

fn canvas_vline(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    x: f32,
    y: f32,
    height: f32,
    hair: f32,
    value: u32,
) -> windows::core::Result<()> {
    hairline_v(target, brush, x, y, height, hair, value)
}

fn line_text(mode: Mode, index: usize) -> String {
    match mode {
        Mode::Virtual => virtual_line(index),
        Mode::Shell => shell_line(index).to_string(),
        Mode::Ime => ime_line(index).to_string(),
    }
}

fn char_prefix(text: &str, count: usize) -> String {
    text.chars().take(count).collect()
}

fn char_slice(text: &str, start: usize, end: usize) -> String {
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

fn shell_line(index: usize) -> &'static str {
    const LINES: &[&str] = &[
        "type here:",
        "",
        "Nib Win32 + Direct2D + DirectWrite probe.",
        "F12 saves the current frame; Esc closes the window.",
        "The key callback is measured until the next present.",
        "",
        "fn main() {",
        "    let mut app = App::new();",
        "    app.run();",
        "}",
    ];
    LINES.get(index).copied().unwrap_or("")
}

fn ime_line(index: usize) -> &'static str {
    const LINES: &[&str] = &[
        "Nib M0.2 — Win32 + Direct2D + TSF IME spike",
        "",
        "请用微软拼音在这一行输入；预编辑应直接出现在行内。",
        "",
        "F12 保存当前画面；Esc 关闭窗口。",
        "",
        "候选窗应跟随插入点，组合串应由本程序绘制。",
        "",
        "English / 中文 / 1234567890",
    ];
    LINES.get(index).copied().unwrap_or("")
}

fn virtual_line(index: usize) -> String {
    let n = index + 1;
    match n % 7 {
        0 => format!("// line {n:07} — Nib Win32 viewport probe"),
        1 => format!("let row_{n:07} = compute_line({n});"),
        2 => format!("    let delta = row_{n:07}.len() as i64;"),
        3 => "    if delta > 0 { total += delta; }".to_string(),
        4 => "// keep the viewport honest: only visible rows exist".to_string(),
        5 => format!("    assert_eq!(row_{n:07}, source.line({index}));"),
        _ => format!("fn generated_{n:07}() -> usize {{ {n} }}"),
    }
}

pub fn bind_rect(width: u32, height: u32) -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: width as i32,
        bottom: height as i32,
    }
}

pub const TAB_STRIP_LEFT: f32 = 96.0;
pub const TAB_STRIP_RIGHT_RESERVE: f32 = 192.0;
pub const TAB_PLUS_WIDTH: f32 = 28.0;
pub const EDITOR_PAD_TOP: f32 = 10.0;
pub const EDITOR_PAD_BOTTOM: f32 = 18.0;
pub const EDITOR_CODE_GAP: f32 = 14.0;
pub const EDITOR_PAD_RIGHT: f32 = 20.0;
pub const SCROLLOFF_ROWS: usize = 3;

pub fn gutter_width_for_lines(total_lines: usize, min_width: f32) -> f32 {
    let max_line = total_lines.max(1);
    let digits = (max_line.ilog10() as usize + 1).max(4);
    let needed = (10.0 + digits as f32 * 7.2 + 22.0).ceil();
    needed.max(min_width)
}

pub fn visible_whole_rows(rect_top: f32, rect_bottom: f32, line_h: f32) -> usize {
    let usable = (rect_bottom - EDITOR_PAD_BOTTOM) - (rect_top + EDITOR_PAD_TOP);
    (usable / line_h.max(1.0)).floor().max(1.0) as usize
}

pub fn tab_strip_bounds(window_width: f32) -> (f32, f32) {
    let left = TAB_STRIP_LEFT;
    let right = (window_width - TAB_STRIP_RIGHT_RESERVE - TAB_PLUS_WIDTH - 8.0).max(left + 96.0);
    (left, right)
}

pub fn tab_plus_x(
    strip_left: f32,
    strip_right: f32,
    count: usize,
    tab_w: f32,
    gap: f32,
    scroll: f32,
) -> f32 {
    if count == 0 {
        return strip_left;
    }
    let total = count as f32 * tab_w + (count.saturating_sub(1)) as f32 * gap;
    let natural_right = strip_left - scroll.max(0.0) + total;
    natural_right.min(strip_right) + 6.0
}

pub fn tab_width(available_width: f32, count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let fitted = (available_width - 4.0) / count as f32 - 4.0;
    fitted.clamp(112.0, 188.0)
}

pub const SIDEBAR_FILTER_Y: f32 = 80.0;
pub const SIDEBAR_FILTER_H: f32 = 28.0;
pub const SIDEBAR_TREE_Y: f32 = 116.0;
pub const SIDEBAR_ROW_H: f32 = 24.0;
pub const PROJECT_SEARCH_ROW_H: f32 = 40.0;

pub type UiRect = (f32, f32, f32, f32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectSearchTarget {
    Close,
    ToggleReplace,
    Query,
    Replace,
    Include,
    Exclude,
    Run,
    ReplaceAll,
    ToggleCase,
    ToggleWord,
    ToggleRegex,
    Result(usize),
}

#[derive(Clone, Debug)]
pub struct ProjectSearchLayout {
    pub close: UiRect,
    pub toggle_replace: UiRect,
    pub query: UiRect,
    pub replace: Option<UiRect>,
    pub include: UiRect,
    pub exclude: UiRect,
    pub run: UiRect,
    pub replace_all: UiRect,
    pub toggle_case: UiRect,
    pub toggle_word: UiRect,
    pub toggle_regex: UiRect,
    pub status_y: f32,
    pub results_top: f32,
    pub visible_rows: usize,
}

fn rect_contains(rect: UiRect, x: f32, y: f32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

pub fn project_search_layout(
    sidebar_x: f32,
    sidebar_w: f32,
    title_h: f32,
    status_top: f32,
    replace_mode: bool,
) -> ProjectSearchLayout {
    let x = sidebar_x + 8.0;
    let width = (sidebar_w - 16.0).max(80.0);
    let field_h = 26.0;
    let gap = 6.0;
    let mut y = title_h + 38.0;
    let query = (x, y, width, field_h);
    y += field_h + gap;
    let replace = if replace_mode {
        let rect = (x, y, width, field_h);
        y += field_h + gap;
        Some(rect)
    } else {
        None
    };
    let include = (x, y, width, field_h);
    y += field_h + gap;
    let exclude = (x, y, width, field_h);
    y += field_h + 8.0;
    let run = (x, y, 62.0, 24.0);
    let toggle_case = (x + 68.0, y, 28.0, 24.0);
    let toggle_word = (x + 100.0, y, 28.0, 24.0);
    let toggle_regex = (x + 132.0, y, 28.0, 24.0);
    let replace_all = (x + (width - 92.0).max(164.0), y, 92.0, 24.0);
    y += 28.0;
    let status_y = y;
    y += 18.0;
    let results_top = y;
    let visible_rows =
        (((status_top - results_top - 4.0) / PROJECT_SEARCH_ROW_H).floor()).max(0.0) as usize;
    ProjectSearchLayout {
        close: (sidebar_x + sidebar_w - 32.0, title_h + 4.0, 24.0, 24.0),
        toggle_replace: (sidebar_x + sidebar_w - 58.0, title_h + 4.0, 24.0, 24.0),
        query,
        replace,
        include,
        exclude,
        run,
        replace_all,
        toggle_case,
        toggle_word,
        toggle_regex,
        status_y,
        results_top,
        visible_rows,
    }
}

impl ProjectSearchLayout {
    pub fn target_at(&self, x: f32, y: f32, first: usize) -> Option<ProjectSearchTarget> {
        if rect_contains(self.close, x, y) {
            return Some(ProjectSearchTarget::Close);
        }
        if rect_contains(self.toggle_replace, x, y) {
            return Some(ProjectSearchTarget::ToggleReplace);
        }
        if rect_contains(self.query, x, y) {
            return Some(ProjectSearchTarget::Query);
        }
        if self.replace.is_some_and(|rect| rect_contains(rect, x, y)) {
            return Some(ProjectSearchTarget::Replace);
        }
        if rect_contains(self.include, x, y) {
            return Some(ProjectSearchTarget::Include);
        }
        if rect_contains(self.exclude, x, y) {
            return Some(ProjectSearchTarget::Exclude);
        }
        if rect_contains(self.run, x, y) {
            return Some(ProjectSearchTarget::Run);
        }
        if rect_contains(self.replace_all, x, y) {
            return Some(ProjectSearchTarget::ReplaceAll);
        }
        if rect_contains(self.toggle_case, x, y) {
            return Some(ProjectSearchTarget::ToggleCase);
        }
        if rect_contains(self.toggle_word, x, y) {
            return Some(ProjectSearchTarget::ToggleWord);
        }
        if rect_contains(self.toggle_regex, x, y) {
            return Some(ProjectSearchTarget::ToggleRegex);
        }
        if y >= self.results_top
            && y < self.results_top + self.visible_rows as f32 * PROJECT_SEARCH_ROW_H
        {
            let row = ((y - self.results_top) / PROJECT_SEARCH_ROW_H) as usize;
            if row < self.visible_rows {
                return Some(ProjectSearchTarget::Result(first + row));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{
        find_bar_layout, gutter_width_for_lines, tab_plus_x, tab_strip_bounds, title_action_at,
        title_action_rect, ui_button_at, visible_whole_rows, FindBarTarget, Renderer,
        SettingsTarget, TitleAction, UiButton, EDITOR_PAD_BOTTOM, EDITOR_PAD_TOP,
    };

    fn center((x, y, w, h): (f32, f32, f32, f32)) -> (f32, f32) {
        (x + w / 2.0, y + h / 2.0)
    }

    #[test]
    fn find_bar_button_centers_hit_their_targets() {
        let layout = find_bar_layout(1280.0, 40.0, 480.0, 44.0, 84.0, true);
        let mut cases = vec![
            (center(layout.query_input), FindBarTarget::Query),
            (center(layout.toggle_case), FindBarTarget::ToggleCase),
            (center(layout.toggle_word), FindBarTarget::ToggleWord),
            (center(layout.toggle_regex), FindBarTarget::ToggleRegex),
            (center(layout.previous), FindBarTarget::Previous),
            (center(layout.next), FindBarTarget::Next),
            (center(layout.close), FindBarTarget::Close),
        ];
        for (rect, target) in [
            (layout.replace_input, FindBarTarget::Replace),
            (layout.replace_one, FindBarTarget::ReplaceOne),
            (layout.replace_all, FindBarTarget::ReplaceAll),
        ] {
            let rect = rect.expect("replace-mode rect");
            cases.push((center(rect), target));
        }
        for ((x, y), target) in cases {
            assert!(layout.contains(x, y), "{target:?} center outside bar");
            assert_eq!(layout.target_at(x, y), Some(target), "at ({x}, {y})");
        }
        // Row 2 stays inside the 84px container.
        let (_, ry, _, rh) = layout.replace_input.expect("replace input");
        assert!((ry + rh - (layout.y + layout.height)).abs() < 0.001);
        assert!((layout.replace_row_height - 40.0).abs() < 0.001);
        let (_, by, _, bh) = layout.replace_all.expect("replace all");
        assert!(by + bh <= layout.y + layout.height);

        let single = find_bar_layout(1280.0, 40.0, 480.0, 44.0, 84.0, false);
        assert!(single.replace_input.is_none());
        assert_eq!(single.height, 44.0);
        let (x, y) = center(single.next);
        assert_eq!(single.target_at(x, y), Some(FindBarTarget::Next));
    }

    #[test]
    fn find_bar_smoke_click_points_hit_expected_targets() {
        let renderer = Renderer::new().expect("DirectWrite factory");
        let layout = renderer.find_bar_layout(1280.0, true);
        assert_eq!(layout.width, 480.0);
        assert_eq!(
            layout.target_at(layout.x + 380.0, layout.y + 22.0),
            Some(FindBarTarget::ToggleRegex)
        );
        assert_eq!(
            layout.target_at(layout.x + 389.0, layout.y + 64.0),
            Some(FindBarTarget::ReplaceAll)
        );
    }

    #[test]
    fn find_bar_gaps_are_consumed_and_outside_is_not() {
        let layout = find_bar_layout(1280.0, 40.0, 480.0, 44.0, 84.0, true);
        // Match-count area focuses the query input.
        let (count_x, count_y) = center(layout.count_rect);
        assert!(layout.contains(count_x, count_y));
        assert_eq!(
            layout.target_at(count_x, count_y),
            Some(FindBarTarget::Query)
        );
        // Gap between query input and count.
        let gap_x = layout.x + 238.0;
        assert_eq!(
            layout.target_at(gap_x, layout.y + 22.0),
            Some(FindBarTarget::Query)
        );
        // Divider gap between `.*` and `^`: inside the bar but no target.
        let divider_x = layout.divider_x;
        assert!(layout.contains(divider_x, layout.y + 22.0));
        assert_eq!(layout.target_at(divider_x, layout.y + 22.0), None);
        // Row-1 vertical padding above a button.
        let (close_x, _) = center(layout.close);
        assert!(layout.contains(close_x, layout.y + 2.0));
        assert_eq!(layout.target_at(close_x, layout.y + 2.0), None);
        // Row-2 gap between the two replace buttons.
        let replace_all = layout.replace_all.expect("replace all");
        let gap = (replace_all.0 - 3.0, replace_all.1 + 12.0);
        assert!(layout.contains(gap.0, gap.1));
        assert_eq!(layout.target_at(gap.0, gap.1), None);
        // Outside points.
        for (x, y) in [
            (layout.x - 1.0, layout.y + 10.0),
            (layout.x + layout.width, layout.y + 10.0),
            (layout.x + 100.0, layout.y - 1.0),
            (layout.x + 100.0, layout.y + layout.height),
        ] {
            assert!(!layout.contains(x, y));
            assert_eq!(layout.target_at(x, y), None);
        }
    }

    #[test]
    fn find_bar_clamps_to_narrow_viewports() {
        for viewport in [320.0_f32, 344.0, 360.0, 400.0, 504.0, 800.0] {
            let layout = find_bar_layout(viewport, 40.0, 480.0, 44.0, 84.0, true);
            assert!(layout.x >= 12.0, "viewport={viewport} x={}", layout.x);
            assert!((320.0..=480.0).contains(&layout.width));
            if viewport >= 344.0 {
                assert!(
                    layout.x + layout.width <= viewport - 12.0 + 0.001,
                    "viewport={viewport} right={}",
                    layout.x + layout.width
                );
            }
            let (x, y) = center(layout.close);
            assert_eq!(layout.target_at(x, y), Some(FindBarTarget::Close));
        }
    }

    #[test]
    fn target_generation_invalidates_cached_brush() {
        let mut renderer = Renderer::new().expect("DirectWrite factory");
        let generation = renderer.target_generation;
        renderer.brush_generation = generation;

        renderer.release_target_resources();

        assert_ne!(renderer.target_generation, generation);
        assert_ne!(renderer.brush_generation, renderer.target_generation);
        assert!(renderer.brush.is_none());
    }

    #[test]
    fn hit_testing_mixed_cjk_line_end_reaches_the_last_character() {
        let mut renderer = Renderer::new().expect("renderer");
        let text = "read_registers函数需要三个参数：modbus句柄、寄存器地址、寄存器个数";
        let size = 13.0;
        let advance = 7.8;
        let width = renderer
            .mono_text_advance(text, size, advance)
            .expect("text width");
        assert_eq!(
            renderer.column_for_x(text, width - 0.5, size, advance),
            text.chars().count()
        );
        assert_eq!(
            renderer.column_for_x(text, width + 80.0, size, advance),
            text.chars().count()
        );
    }

    #[test]
    fn title_actions_cover_disjoint_window_control_regions() {
        let width = 1280.0;
        let title_height = 40.0;
        let actions = [
            TitleAction::Theme,
            TitleAction::Search,
            TitleAction::Minimize,
            TitleAction::Maximize,
            TitleAction::Close,
        ];
        for action in actions {
            let (left, _, button_width, _) = title_action_rect(action, width, title_height);
            assert_eq!(
                title_action_at(width, title_height, left + button_width / 2.0, 20.0),
                Some(action)
            );
        }
        assert_eq!(
            title_action_at(width, title_height, width - 204.0, 20.0),
            None
        );
        let (close_x, _, close_width, _) =
            title_action_rect(TitleAction::Close, width, title_height);
        assert_eq!(close_x + close_width, width);
        assert_eq!(
            title_action_at(width, title_height, close_x - 1.0, 20.0),
            Some(TitleAction::Maximize)
        );
    }

    #[test]
    fn settings_keyword_buttons_are_hit_testable() {
        let renderer = Renderer::new().expect("DirectWrite factory");
        let layout = renderer.settings_layout(1280.0, 720.0);
        for (rect, target) in [
            (layout.keyword_import_rect(), SettingsTarget::KeywordImport),
            (layout.keyword_export_rect(), SettingsTarget::KeywordExport),
            (layout.keyword_edit_rect(), SettingsTarget::KeywordEdit),
            (layout.keyword_reload_rect(), SettingsTarget::KeywordReload),
        ] {
            let (x, y, width, height) = rect;
            assert_eq!(
                layout.target_at(
                    x + width / 2.0,
                    y + height / 2.0,
                    crate::settings::ACTION_COUNT
                ),
                Some(target)
            );
        }
        assert!(layout.keyword_top > layout.line_top);
        assert!(layout.shortcut_top > layout.keyword_top + layout.row_height);
    }

    #[test]
    fn activity_rail_maps_explorer_command_panel_and_settings() {
        let title_h = 40.0;
        let activity_w = 44.0;
        let status_top = 694.0;
        assert_eq!(
            ui_button_at(
                22.0,
                title_h + 24.0,
                title_h,
                activity_w,
                false,
                248.0,
                status_top
            ),
            Some(UiButton::Activity(0))
        );
        assert_eq!(
            ui_button_at(
                22.0,
                title_h + 58.0,
                title_h,
                activity_w,
                false,
                248.0,
                status_top
            ),
            Some(UiButton::Activity(1))
        );
        assert_eq!(
            ui_button_at(
                22.0,
                title_h + 92.0,
                title_h,
                activity_w,
                false,
                248.0,
                status_top
            ),
            Some(UiButton::Activity(2))
        );
        assert_eq!(
            ui_button_at(
                22.0,
                title_h + 126.0,
                title_h,
                activity_w,
                false,
                248.0,
                status_top
            ),
            None
        );
        assert_eq!(
            ui_button_at(
                22.0,
                status_top - 24.0,
                title_h,
                activity_w,
                false,
                248.0,
                status_top
            ),
            Some(UiButton::Activity(3))
        );
    }

    #[test]
    fn visible_whole_rows_never_clips_partial_bottom_line() {
        for height in [400.0_f32, 613.0, 720.0, 901.5] {
            for line_h in [17.0_f32, 20.0, 23.0, 25.0] {
                let top = 40.0;
                let bottom = height - 26.0;
                let rows = visible_whole_rows(top, bottom, line_h);
                assert!(rows >= 1);
                let last_bottom = top + EDITOR_PAD_TOP + rows as f32 * line_h;
                assert!(
                    last_bottom <= bottom - EDITOR_PAD_BOTTOM + 0.001,
                    "height={height} line_h={line_h} rows={rows} last_bottom={last_bottom} limit={}",
                    bottom - EDITOR_PAD_BOTTOM
                );
            }
        }
        let (strip_left, strip_right) = tab_strip_bounds(1280.0);
        let plus_x = tab_plus_x(strip_left, strip_right, 2, 188.0, 4.0, 0.0);
        assert!((plus_x - (strip_left + 188.0 * 2.0 + 4.0 + 6.0)).abs() < 0.01);
    }

    #[test]
    fn gutter_width_expands_for_large_line_counts() {
        let w4 = gutter_width_for_lines(9_999, 48.0);
        let w5 = gutter_width_for_lines(16_281, 48.0);
        let w6 = gutter_width_for_lines(144_851, 48.0);
        let w7 = gutter_width_for_lines(1_000_000, 48.0);
        assert!(w4 < w5 && w5 < w6 && w6 < w7);
        for (digits, width) in [(4, w4), (5, w5), (6, w6), (7, w7)] {
            assert!(
                width - 28.0 >= digits as f32 * 6.8,
                "digits={digits} width={width} text_box={}",
                width - 28.0
            );
        }
    }
}
