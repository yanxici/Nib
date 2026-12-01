use std::collections::HashMap;

use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Vector2;

use nib_syntax::{Style as SyntaxStyle, StyleSpan};

use crate::tokens::Tokens;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Shell,
    Virtual,
    Ime,
}

pub struct DocumentView {
    pub title: String,
    pub lines: Vec<String>,
    pub cursor: (usize, usize),
    pub selection: Option<((usize, usize), (usize, usize))>,
    pub composition: Option<(usize, usize)>,
    pub selection_len: usize,
    pub status_right: String,
    pub find_query: String,
    pub find_count: String,
    pub replace_text: String,
    pub find_replace: bool,
    pub find_case: bool,
    pub find_word: bool,
    pub find_regex: bool,
    pub find_replace_focus: bool,
    pub extra_cursors: Vec<(usize, usize)>,
    pub syntax: Vec<Vec<StyleSpan>>,
}

pub struct TabView {
    pub title: String,
    pub dirty: bool,
    pub active: bool,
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

pub struct SettingsRowView {
    pub label: String,
    pub value: String,
    pub selected: bool,
    pub capturing: bool,
}

pub struct SettingsView {
    pub rows: Vec<SettingsRowView>,
}

pub struct Model {
    pub mode: Mode,
    pub dark: bool,
    pub top_line: usize,
    pub active_line: Option<usize>,
    pub active_text: String,
    pub composition: Option<(usize, usize)>,
    pub preedit: String,
    pub find_open: bool,
    pub document: Option<DocumentView>,
    pub tabs: Vec<TabView>,
    pub hover_tab: Option<usize>,
    pub recent_files: Vec<String>,
    pub bracket_match: Option<((usize, usize), (usize, usize))>,
    pub column_selection: Option<((usize, usize), (usize, usize))>,
    pub font_size: f32,
    pub line_width: usize,
    pub sidebar_width: f32,
    pub command_palette: Option<CommandPaletteView>,
    pub settings_page: Option<SettingsView>,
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
}

pub struct Renderer {
    tokens: Tokens,
    dwrite: IDWriteFactory,
    formats: HashMap<FormatKey, IDWriteTextFormat>,
    brush_target: isize,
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
    width_q: u32,
    height_q: u32,
}

struct LayoutEntry {
    text: String,
    layout: IDWriteTextLayout,
    used: u64,
}

impl Renderer {
    pub fn new() -> windows::core::Result<Self> {
        let dwrite = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        Ok(Self {
            tokens: Tokens::load(),
            dwrite,
            formats: HashMap::new(),
            brush_target: 0,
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
        self.brush_target = 0;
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
        let key = target.as_raw() as isize;
        if self.brush_target != key || self.brush.is_none() {
            self.brush = Some(unsafe { target.CreateSolidColorBrush(&color(0x000000), None)? });
            self.brush_target = key;
        }
        Ok(Brush(
            self.brush.clone().expect("brush cache populated above"),
        ))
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
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut hasher);
        let key = LayoutKey {
            hash: hasher.finish(),
            len: text.len(),
            size_q: (size * 64.0).round() as u32,
            mono,
            align,
            width_q: (width.max(1.0) * 16.0).round() as u32,
            height_q: (height.max(1.0) * 16.0).round() as u32,
        };
        self.layout_clock = self.layout_clock.wrapping_add(1);
        let clock = self.layout_clock;
        if let Some(entry) = self.layouts.get_mut(&key) {
            if entry.text == text {
                entry.used = clock;
                return Ok(entry.layout.clone());
            }
        }
        let format = self.format(size, mono, align)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite
                .CreateTextLayout(&wide, &format, width.max(1.0), height.max(1.0))?
        };
        if self.layouts.len() >= 1024 {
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
            + self.tokens.px("space-2");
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
        }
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
        let edge = self.tokens.color("edge", model.dark);
        let edge_soft = self.tokens.color("edge-soft", model.dark);
        let ink = self.tokens.color("ink", model.dark);
        let ink_2 = self.tokens.color("ink-2", model.dark);
        let ink_3 = self.tokens.color("ink-3", model.dark);
        let brand = self.tokens.color("brand", model.dark);
        let select = self.tokens.color("select", model.dark);
        let syntax_comment = self.tokens.color("syntax-comment", model.dark);
        let syntax_keyword = self.tokens.color("syntax-keyword", model.dark);
        let syntax_string = self.tokens.color("syntax-string", model.dark);
        let syntax_number = self.tokens.color("syntax-number", model.dark);
        let syntax_type = self.tokens.color("syntax-type", model.dark);
        let syntax_function = self.tokens.color("syntax-function", model.dark);
        let syntax_property = self.tokens.color("syntax-property", model.dark);
        let syntax_constant = self.tokens.color("syntax-constant", model.dark);

        let brush = self.brush(target)?;
        unsafe {
            target.SetTransform(&windows_numerics::Matrix3x2::identity());
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        let title_h = self.tokens.px("titlebar-height");
        let activity_w = self.tokens.px("activity-width");
        let sidebar_w = model.sidebar_width.clamp(160.0, 420.0);
        let tabbar_h = self.tokens.px("tabbar-height");
        let status_h = self.tokens.px("status-height");
        let gutter_w = self.tokens.px("gutter-width");
        let line_h = self.tokens.px("editor-line-height");
        let status_top = height - status_h;
        let editor_top = title_h + tabbar_h;
        let editor_x = activity_w + sidebar_w;
        let sidebar_x = activity_w;

        let full_frame = self.damage_rows.is_none();
        if full_frame {
            fill_rect(target, &brush, 0.0, 0.0, width, height, app)?;

            // Title bar.
            fill_rect(target, &brush, 0.0, 0.0, width, title_h, chrome)?;
            set_color(&brush, ink)?;
            fill_round_rect(target, &brush, 12.0, 8.0, 20.0, 20.0, 4.0, ink)?;
            self.text(
                target,
                &brush,
                "N",
                12.0,
                8.0,
                20.0,
                20.0,
                11.0,
                app,
                false,
                TextAlign::Center,
            )?;
            self.text(
                target,
                &brush,
                "Nib",
                40.0,
                0.0,
                70.0,
                title_h,
                13.0,
                ink,
                false,
                TextAlign::Leading,
            )?;
            set_color(&brush, edge)?;
            fill_rect(target, &brush, 76.0, 12.0, hair, 12.0, edge)?;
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
            self.text(
                target,
                &brush,
                &file_name,
                84.0,
                0.0,
                220.0,
                title_h,
                12.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;

            let close_x = width - 32.0;
            let action_y = (title_h - 24.0) / 2.0;
            icon_close(target, &brush, close_x + 12.0, action_y + 12.0, 10.0, ink_3)?;
            icon_maximize(target, &brush, close_x - 16.0, action_y + 12.0, 10.0, ink_3)?;
            icon_minimize(target, &brush, close_x - 44.0, action_y + 12.0, 10.0, ink_3)?;
            set_color(&brush, edge)?;
            canvas_vline(target, &brush, close_x - 66.0, 10.0, 16.0, hair, edge)?;
            icon_settings(target, &brush, close_x - 88.0, action_y + 12.0, 14.0, ink_3)?;
            icon_search(
                target,
                &brush,
                close_x - 116.0,
                action_y + 12.0,
                14.0,
                ink_3,
            )?;
            hairline_h(target, &brush, 0.0, title_h, width, hair, edge)?;

            // Activity rail.
            fill_rect(
                target,
                &brush,
                0.0,
                title_h,
                activity_w,
                status_top - title_h,
                chrome,
            )?;
            let item = 32.0;
            let item_x = (activity_w - item) / 2.0;
            let item_y = title_h + 8.0;
            fill_round_rect(target, &brush, item_x, item_y, item, item, 6.0, select)?;
            icon_folder(
                target,
                &brush,
                item_x + item / 2.0,
                item_y + item / 2.0,
                16.0,
                ink,
            )?;
            set_color(&brush, brand)?;
            fill_rect(target, &brush, 0.0, item_y + 6.0, hair, 20.0, brand)?;
            icon_search(
                target,
                &brush,
                activity_w / 2.0,
                item_y + item + 20.0,
                16.0,
                ink_3,
            )?;
            icon_outline(
                target,
                &brush,
                activity_w / 2.0,
                item_y + 2.0 * item + 24.0,
                16.0,
                ink_3,
            )?;
            icon_history(
                target,
                &brush,
                activity_w / 2.0,
                item_y + 3.0 * item + 28.0,
                16.0,
                ink_3,
            )?;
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
            icon_settings(
                target,
                &brush,
                activity_w / 2.0,
                bottom_item_y + 16.0,
                16.0,
                ink_3,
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
            fill_rect(
                target,
                &brush,
                sidebar_x,
                title_h,
                sidebar_w,
                status_top - title_h,
                panel,
            )?;
            self.text(
                target,
                &brush,
                "资源管理器",
                sidebar_x + 12.0,
                title_h,
                110.0,
                32.0,
                10.0,
                ink_2,
                false,
                TextAlign::Leading,
            )?;
            icon_panel(
                target,
                &brush,
                sidebar_x + sidebar_w - 72.0,
                title_h + 16.0,
                11.0,
                ink_3,
            )?;
            icon_refresh(
                target,
                &brush,
                sidebar_x + sidebar_w - 48.0,
                title_h + 16.0,
                11.0,
                ink_3,
            )?;
            icon_plus(
                target,
                &brush,
                sidebar_x + sidebar_w - 24.0,
                title_h + 16.0,
                10.0,
                ink_3,
            )?;

            let filter_x = sidebar_x + 8.0;
            let filter_y = title_h + 40.0;
            let filter_w = sidebar_w - 16.0;
            let filter_h = 28.0;
            fill_round_rect(
                target, &brush, filter_x, filter_y, filter_w, filter_h, 4.0, edge,
            )?;
            fill_round_rect(
                target,
                &brush,
                filter_x + 1.0,
                filter_y + 1.0,
                filter_w - 2.0,
                filter_h - 2.0,
                3.0,
                raised,
            )?;
            icon_search(
                target,
                &brush,
                filter_x + 14.0,
                filter_y + 14.0,
                12.0,
                ink_3,
            )?;
            self.text(
                target,
                &brush,
                "筛选文件…",
                filter_x + 26.0,
                filter_y,
                filter_w - 34.0,
                filter_h,
                12.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;

            let tree_x = sidebar_x + 10.0;
            let mut tree_y = filter_y + filter_h + 10.0;
            let tree_rows = [
                (0, "Nib", true),
                (1, "src", true),
                (2, "main.rs", false),
                (2, "lib.rs", false),
                (1, "ui", true),
                (2, "tokens.slint", false),
                (1, "docs", true),
                (2, "m0-spike.md", false),
                (0, "Cargo.toml", false),
                (0, "README.md", false),
            ];
            for (index, (depth, label, directory)) in tree_rows.iter().enumerate() {
                let x = tree_x + *depth as f32 * 14.0;
                if *directory {
                    icon_chevron(target, &brush, x + 4.0, tree_y + 12.0, 5.0, ink_3)?;
                }
                let icon_x = x + 14.0;
                if *directory {
                    icon_folder(target, &brush, icon_x, tree_y + 12.0, 12.0, ink_3)?;
                } else {
                    icon_file(target, &brush, icon_x, tree_y + 12.0, 11.0, ink_3)?;
                }
                if index == 2 {
                    fill_round_rect(
                        target,
                        &brush,
                        sidebar_x + 4.0,
                        tree_y,
                        sidebar_w - 8.0,
                        24.0,
                        4.0,
                        select,
                    )?;
                }
                self.text(
                    target,
                    &brush,
                    label,
                    icon_x + 10.0,
                    tree_y,
                    sidebar_w - (icon_x - sidebar_x) - 18.0,
                    24.0,
                    12.0,
                    if index == 2 { ink } else { ink_2 },
                    false,
                    TextAlign::Leading,
                )?;
                tree_y += 24.0;
            }
            tree_y += 8.0;
            self.text(
                target,
                &brush,
                "最近文件",
                sidebar_x + 12.0,
                tree_y,
                100.0,
                24.0,
                10.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
            tree_y += 24.0;
            let fallback_recent = ["main.rs", "m0-spike.md", "tokens.slint", "latency.txt"];
            let recent_files: Vec<&str> = if model.recent_files.is_empty() {
                fallback_recent.to_vec()
            } else {
                model.recent_files.iter().map(String::as_str).collect()
            };
            for label in recent_files.iter().take(8) {
                icon_file(target, &brush, sidebar_x + 24.0, tree_y + 12.0, 11.0, ink_3)?;
                self.text(
                    target,
                    &brush,
                    label,
                    sidebar_x + 36.0,
                    tree_y,
                    sidebar_w - 46.0,
                    24.0,
                    12.0,
                    ink_2,
                    false,
                    TextAlign::Leading,
                )?;
                tree_y += 24.0;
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

            // Tabs.
            fill_rect(
                target,
                &brush,
                editor_x,
                title_h,
                width - editor_x,
                tabbar_h,
                chrome,
            )?;
            let tab_y = title_h + 4.0;
            let tab_h = 28.0;
            let mut next_tab_x = editor_x + 4.0;
            if model.tabs.is_empty() {
                let tab_w = self.tokens.px("tab-width");
                self.tab(
                    target,
                    &brush,
                    editor_x + 4.0,
                    tab_y,
                    tab_w,
                    tab_h,
                    &file_name,
                    true,
                    false,
                    false,
                    raised,
                    brand,
                    chrome,
                    edge_soft,
                    ink,
                    ink_3,
                )?;
                next_tab_x = editor_x + tab_w + 4.0;
            } else {
                let tab_w = tab_width(width - editor_x - 44.0, model.tabs.len());
                let gap = self.tokens.px("space-1");
                for (index, tab) in model.tabs.iter().enumerate() {
                    if next_tab_x + tab_w > width - 28.0 {
                        break;
                    }
                    let hovered = model.hover_tab == Some(index);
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
                        tab.active || hovered,
                        raised,
                        brand,
                        chrome,
                        edge_soft,
                        ink,
                        ink_3,
                    )?;
                    next_tab_x += tab_w + gap;
                }
            }
            icon_plus(target, &brush, next_tab_x + 12.0, tab_y + 14.0, 10.0, ink_3)?;
            hairline_h(
                target,
                &brush,
                editor_x,
                title_h + tabbar_h,
                width - editor_x,
                hair,
                edge,
            )?;
        }

        // Editor.
        let visible_rows = ((status_top - editor_top) / line_h).ceil() as usize + 1;
        if let Some((first, last)) = self.damage_rows {
            let first_row = first.saturating_sub(model.top_line).min(visible_rows);
            let last_row = (last.saturating_sub(model.top_line) + 1).min(visible_rows);
            let band_top = editor_top + first_row as f32 * line_h;
            let band_bottom = (editor_top + last_row as f32 * line_h).min(status_top);
            fill_rect(
                target,
                &brush,
                editor_x,
                band_top,
                width - editor_x,
                (band_bottom - band_top).max(0.0),
                app,
            )?;
            hairline_v(
                target,
                &brush,
                editor_x + gutter_w,
                band_top,
                (band_bottom - band_top).max(0.0),
                hair,
                edge_soft,
            )?;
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
            hairline_v(
                target,
                &brush,
                editor_x + gutter_w,
                editor_top,
                status_top - editor_top,
                hair,
                edge_soft,
            )?;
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
        let code_left = editor_x + gutter_w + 8.0;
        if model.line_width > 0 && code_left + guide_offset < width - 8.0 {
            let (guide_top, guide_bottom) = if let Some((first, last)) = self.damage_rows {
                let first_row = first.saturating_sub(model.top_line).min(visible_rows);
                let last_row = (last.saturating_sub(model.top_line) + 1).min(visible_rows);
                (
                    editor_top + first_row as f32 * line_h,
                    (editor_top + last_row as f32 * line_h).min(status_top),
                )
            } else {
                (editor_top, status_top)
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
            fill_rect(
                target,
                &brush,
                code_left + guide_offset,
                guide_top,
                hair,
                (guide_bottom - guide_top).max(0.0),
                edge_soft,
            )?;
            unsafe { target.PopAxisAlignedClip() };
        }
        for row in 0..visible_rows {
            let index = model.top_line + row;
            if let Some((first, last)) = self.damage_rows {
                if index < first || index > last {
                    continue;
                }
            }
            let y = editor_top + row as f32 * line_h;
            if y >= status_top {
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
            let active = model
                .document
                .as_ref()
                .map(|document| document.cursor.0 == index)
                .unwrap_or(model.active_line == Some(index));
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
            if let Some(document) = &model.document {
                if let Some(((start_line, start_col), (end_line, end_col))) = document.selection {
                    if index >= start_line && index <= end_line {
                        let start = if index == start_line { start_col } else { 0 };
                        let end = if index == end_line {
                            end_col
                        } else {
                            line.chars().count()
                        };
                        if start < end {
                            let prefix = char_prefix(&line, start);
                            let selected = char_slice(&line, start, end);
                            let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                            let selected_w =
                                self.mono_text_advance(&selected, font_size, advance)?;
                            let code_x = editor_x + gutter_w + 8.0;
                            fill_rect(
                                target,
                                &brush,
                                code_x + prefix_w,
                                y,
                                selected_w.max(hair),
                                line_h,
                                select,
                            )?;
                        }
                    }
                }
            }
            if let Some(((start_line, start_col), (end_line, end_col))) = model.column_selection {
                let first_line = start_line.min(end_line);
                let last_line = start_line.max(end_line);
                if index >= first_line && index <= last_line {
                    let length = line.chars().count();
                    let start = start_col.min(end_col).min(length);
                    let end = start_col.max(end_col).min(length);
                    if start < end {
                        let prefix = char_prefix(&line, start);
                        let selected = char_slice(&line, start, end);
                        let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                        let selected_w = self.mono_text_advance(&selected, font_size, advance)?;
                        let code_x = editor_x + gutter_w + 8.0;
                        fill_rect(
                            target,
                            &brush,
                            code_x + prefix_w,
                            y,
                            selected_w.max(hair),
                            line_h,
                            select,
                        )?;
                    }
                }
            }
            self.text(
                target,
                &brush,
                &format!("{}", index + 1),
                editor_x,
                y,
                gutter_w - 8.0,
                line_h,
                10.0,
                if active { ink_2 } else { ink_3 },
                true,
                TextAlign::Trailing,
            )?;
            let code_x = editor_x + gutter_w + 8.0;
            let code_w = width - code_x - 16.0;
            unsafe {
                target.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: code_x,
                        top: editor_top,
                        right: code_x + code_w,
                        bottom: status_top,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            let syntax = model
                .document
                .as_ref()
                .and_then(|document| document.syntax.get(row))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            self.code_line(
                target,
                &brush,
                &line,
                syntax,
                code_x,
                y,
                code_w,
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
            )?;
            if let Some(((start_line, start_column), (end_line, end_column))) = model.bracket_match
            {
                for (column, line_index) in [(start_column, start_line), (end_column, end_line)] {
                    if line_index != index {
                        continue;
                    }
                    let prefix = char_prefix(&line, column);
                    let bracket = char_slice(&line, column, column.saturating_add(1));
                    let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                    let bracket_w = self.mono_text_advance(&bracket, font_size, advance)?;
                    set_color(&brush, brand)?;
                    fill_rect(
                        target,
                        &brush,
                        code_x + prefix_w,
                        y + line_h - 2.0,
                        bracket_w.max(hair),
                        2.0,
                        brand,
                    )?;
                }
            }
            if active {
                let caret_column = model
                    .document
                    .as_ref()
                    .map(|document| document.cursor.1)
                    .unwrap_or_else(|| line.chars().count());
                let prefix = char_prefix(&line, caret_column);
                let prefix_w = self.mono_text_advance(&prefix, font_size, advance)?;
                let mut caret_x = code_x + prefix_w;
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
                if let Some((start, end)) = composition {
                    let start = start.min(line.chars().count());
                    let end = end.clamp(start, line.chars().count());
                    let prefix = char_prefix(&line, start);
                    let marked = char_slice(&line, start, end);
                    let prefix_w = self.measure(&prefix, font_size, true)?;
                    let marked_w = self.measure(&marked, font_size, true)?;
                    set_color(&brush, brand)?;
                    fill_rect(
                        target,
                        &brush,
                        code_x + prefix_w,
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
                        (code_w - prefix_w).max(1.0),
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
                fill_rect(target, &brush, caret_x, y + 3.0, hair, line_h - 6.0, brand)?;
            }
            if let Some(document) = &model.document {
                for (extra_line, extra_column) in &document.extra_cursors {
                    if *extra_line != index {
                        continue;
                    }
                    let prefix = char_prefix(&line, *extra_column);
                    let prefix_w = self.measure(&prefix, font_size, true)?;
                    set_color(&brush, brand)?;
                    fill_rect(
                        target,
                        &brush,
                        code_x + prefix_w,
                        y + 3.0,
                        hair,
                        line_h - 6.0,
                        brand,
                    )?;
                }
            }
            unsafe { target.PopAxisAlignedClip() };
        }

        if full_frame && model.find_open {
            let find_w = self.tokens.px("findbar-width");
            let row_h = self.tokens.px("findbar-height");
            let replace_mode = model
                .document
                .as_ref()
                .map(|document| document.find_replace)
                .unwrap_or(false);
            let find_h = if replace_mode {
                self.tokens.px("findbar-replace-height")
            } else {
                row_h
            };
            let find_x = width - find_w - 12.0;
            let find_y = editor_top + 12.0;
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
            icon_search(
                target,
                &brush,
                find_x + 16.0,
                find_y + row_h / 2.0,
                14.0,
                ink_3,
            )?;
            let find_text = model
                .document
                .as_ref()
                .map(|document| {
                    if document.find_query.is_empty() {
                        "查找"
                    } else {
                        document.find_query.as_str()
                    }
                })
                .unwrap_or("查找");
            self.text(
                target,
                &brush,
                find_text,
                find_x + 30.0,
                find_y,
                200.0,
                row_h,
                12.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
            hairline_v(
                target,
                &brush,
                find_x + find_w - 78.0,
                find_y + 10.0,
                row_h - 20.0,
                hair,
                edge_soft,
            )?;
            let find_count = model
                .document
                .as_ref()
                .map(|document| document.find_count.as_str())
                .unwrap_or("0/0");
            self.text(
                target,
                &brush,
                find_count,
                find_x + 232.0,
                find_y,
                64.0,
                row_h,
                10.0,
                ink_3,
                true,
                TextAlign::Trailing,
            )?;
            let option_y = find_y + (row_h - 24.0) / 2.0;
            let (find_case, find_word, find_regex) = model
                .document
                .as_ref()
                .map(|document| (document.find_case, document.find_word, document.find_regex))
                .unwrap_or((false, false, false));
            let option_x = find_x + find_w - 168.0;
            self.chip(
                target, &brush, option_x, option_y, 24.0, 24.0, "Aa", find_case, raised, select,
                edge, brand, ink_3,
            )?;
            self.chip(
                target,
                &brush,
                option_x + 28.0,
                option_y,
                24.0,
                24.0,
                "W",
                find_word,
                raised,
                select,
                edge,
                brand,
                ink_3,
            )?;
            self.chip(
                target,
                &brush,
                option_x + 56.0,
                option_y,
                24.0,
                24.0,
                ".*",
                find_regex,
                raised,
                select,
                edge,
                brand,
                ink_3,
            )?;
            icon_chevron_up(
                target,
                &brush,
                find_x + find_w - 56.0,
                find_y + row_h / 2.0,
                7.0,
                ink_3,
            )?;
            icon_chevron_down(
                target,
                &brush,
                find_x + find_w - 36.0,
                find_y + row_h / 2.0,
                7.0,
                ink_3,
            )?;
            icon_close(
                target,
                &brush,
                find_x + find_w - 16.0,
                find_y + row_h / 2.0,
                8.0,
                ink_3,
            )?;
            let query_focus = !replace_mode
                || !model
                    .document
                    .as_ref()
                    .map(|document| document.find_replace_focus)
                    .unwrap_or(false);
            if query_focus {
                set_color(&brush, brand)?;
                fill_rect(
                    target,
                    &brush,
                    find_x + 28.0,
                    find_y + row_h - 2.0,
                    202.0,
                    hair,
                    brand,
                )?;
            }
            if replace_mode {
                hairline_h(
                    target,
                    &brush,
                    find_x + 1.0,
                    find_y + row_h,
                    find_w - 2.0,
                    hair,
                    edge_soft,
                )?;
                let replace_y = find_y + row_h;
                self.text(
                    target,
                    &brush,
                    "替换",
                    find_x + 12.0,
                    replace_y,
                    30.0,
                    row_h,
                    10.0,
                    ink_3,
                    false,
                    TextAlign::Leading,
                )?;
                let replace_text = model
                    .document
                    .as_ref()
                    .map(|document| document.replace_text.as_str())
                    .filter(|text| !text.is_empty())
                    .unwrap_or("替换为");
                self.text(
                    target,
                    &brush,
                    replace_text,
                    find_x + 46.0,
                    replace_y,
                    200.0,
                    row_h,
                    12.0,
                    ink_3,
                    false,
                    TextAlign::Leading,
                )?;
                self.text(
                    target,
                    &brush,
                    "Ctrl+Enter",
                    find_x + find_w - 218.0,
                    replace_y,
                    40.0,
                    row_h,
                    10.0,
                    ink_3,
                    true,
                    TextAlign::Trailing,
                )?;
                self.chip(
                    target,
                    &brush,
                    find_x + find_w - 172.0,
                    replace_y + 10.0,
                    50.0,
                    24.0,
                    "替换",
                    false,
                    raised,
                    select,
                    edge,
                    brand,
                    ink_3,
                )?;
                self.chip(
                    target,
                    &brush,
                    find_x + find_w - 116.0,
                    replace_y + 10.0,
                    50.0,
                    24.0,
                    "全部",
                    false,
                    raised,
                    select,
                    edge,
                    brand,
                    ink_3,
                )?;
                let replace_focus = model
                    .document
                    .as_ref()
                    .map(|document| document.find_replace_focus)
                    .unwrap_or(false);
                if replace_focus {
                    set_color(&brush, brand)?;
                    fill_rect(
                        target,
                        &brush,
                        find_x + 44.0,
                        replace_y + row_h - 2.0,
                        204.0,
                        hair,
                        brand,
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
        self.text(
            target,
            &brush,
            &format!("行 {current_line}，列 {current_column}"),
            12.0,
            status_top,
            74.0,
            status_h,
            11.0,
            ink_3,
            false,
            TextAlign::Leading,
        )?;
        self.text(
            target,
            &brush,
            &format!("已选 {selection_len}"),
            92.0,
            status_top,
            60.0,
            status_h,
            11.0,
            ink_3,
            false,
            TextAlign::Leading,
        )?;
        let status_right = model
            .document
            .as_ref()
            .map(|document| document.status_right.as_str())
            .unwrap_or("Plain Text    空格: 4    UTF-8    LF    977 B");
        self.text(
            target,
            &brush,
            status_right,
            width - 420.0,
            status_top,
            408.0,
            status_h,
            11.0,
            ink_3,
            false,
            TextAlign::Trailing,
        )?;

        if full_frame {
            self.draw_overlays(target, width, height, model)?;
        }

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

        if let Some(palette) = &model.command_palette {
            let layout = self.command_layout(width, height, palette.items.len(), palette.selected);
            fill_round_rect(
                target,
                &brush,
                layout.x,
                layout.y,
                layout.width,
                layout.height,
                10.0,
                edge,
            )?;
            fill_round_rect(
                target,
                &brush,
                layout.x + hair,
                layout.y + hair,
                layout.width - hair * 2.0,
                layout.height - hair * 2.0,
                9.0,
                raised,
            )?;
            icon_search(
                target,
                &brush,
                layout.x + space_3 + 4.0,
                layout.y + layout.query_height / 2.0,
                14.0,
                ink_3,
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
                self.text(
                    target,
                    &brush,
                    &item.label,
                    layout.x + space_3 + 8.0,
                    row_y,
                    layout.width - space_3 * 2.0 - 150.0,
                    layout.row_height,
                    12.0,
                    ink,
                    false,
                    TextAlign::Leading,
                )?;
                self.text(
                    target,
                    &brush,
                    &item.shortcut,
                    layout.x + layout.width - 156.0,
                    row_y,
                    132.0,
                    layout.row_height,
                    10.0,
                    ink_3,
                    true,
                    TextAlign::Trailing,
                )?;
            }
        }

        if let Some(settings) = &model.settings_page {
            let layout = self.settings_layout(width, height);
            fill_round_rect(
                target,
                &brush,
                layout.x,
                layout.y,
                layout.width,
                layout.height,
                10.0,
                edge,
            )?;
            fill_round_rect(
                target,
                &brush,
                layout.x + hair,
                layout.y + hair,
                layout.width - hair * 2.0,
                layout.height - hair * 2.0,
                9.0,
                raised,
            )?;
            self.text(
                target,
                &brush,
                "设置",
                layout.x + space_3,
                layout.y + space_2,
                layout.width - space_3 * 2.0,
                30.0,
                15.0,
                ink,
                false,
                TextAlign::Leading,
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
            hairline_h(
                target,
                &brush,
                layout.x + space_2,
                layout.y + layout.header_height - hair,
                layout.width - space_2 * 2.0,
                hair,
                edge_soft,
            )?;
            for (index, row) in settings.rows.iter().enumerate() {
                let row_y = layout.y + layout.header_height + index as f32 * layout.row_height;
                if row_y + layout.row_height > layout.y + layout.height - 32.0 {
                    break;
                }
                if index == 3 {
                    hairline_h(
                        target,
                        &brush,
                        layout.x + space_3,
                        row_y,
                        layout.width - space_3 * 2.0,
                        hair,
                        edge_soft,
                    )?;
                }
                if row.selected {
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
                self.text(
                    target,
                    &brush,
                    &row.label,
                    layout.x + space_3 + 8.0,
                    row_y,
                    280.0,
                    layout.row_height,
                    12.0,
                    if row.selected { ink } else { ink_3 },
                    false,
                    TextAlign::Leading,
                )?;
                self.text(
                    target,
                    &brush,
                    if row.capturing {
                        "按快捷键… (Esc 取消)"
                    } else {
                        &row.value
                    },
                    layout.x + layout.width - 290.0,
                    row_y,
                    266.0,
                    layout.row_height,
                    11.0,
                    if row.capturing { brand } else { ink },
                    true,
                    TextAlign::Trailing,
                )?;
            }
            self.text(
                target,
                &brush,
                "上下选择 · 左右调整 · Enter 重绑快捷键 · Esc 关闭",
                layout.x + space_3,
                layout.y + layout.height - 32.0,
                layout.width - space_3 * 2.0,
                24.0,
                10.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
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
    ) -> windows::core::Result<()> {
        let length = line.chars().count();
        let mut cursor = 0usize;
        let mut draw_x = x;
        for span in syntax {
            let start = span.start.min(length);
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
            let color = match span.style {
                SyntaxStyle::Comment => palette[0],
                SyntaxStyle::Keyword => palette[1],
                SyntaxStyle::String => palette[2],
                SyntaxStyle::Number => palette[3],
                SyntaxStyle::Type => palette[4],
                SyntaxStyle::Function => palette[5],
                SyntaxStyle::Property => palette[6],
                SyntaxStyle::Constant => palette[7],
                SyntaxStyle::Plain => ink,
            };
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
            draw_x += self.mono_text_advance(&styled, size, advance)?;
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

    fn measure(&mut self, text: &str, size: f32, mono: bool) -> windows::core::Result<f32> {
        let layout = self.layout(text, size, mono, TextAlign::Leading, 10_000.0, 100.0)?;
        let mut metrics = unsafe { std::mem::zeroed() };
        unsafe { layout.GetMetrics(&mut metrics)? };
        Ok(metrics.widthIncludingTrailingWhitespace)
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

    fn format(
        &mut self,
        size: f32,
        mono: bool,
        align: TextAlign,
    ) -> windows::core::Result<IDWriteTextFormat> {
        let key = FormatKey {
            size_q: (size * 64.0).round() as u32,
            mono,
            align,
        };
        if let Some(format) = self.formats.get(&key) {
            return Ok(format.clone());
        }
        let family = HSTRING::from(if mono { "Consolas" } else { "Segoe UI" });
        let locale = HSTRING::from("zh-cn");
        let format = unsafe {
            self.dwrite.CreateTextFormat(
                &family,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &locale,
            )?
        };
        unsafe {
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetTextAlignment(match align {
                TextAlign::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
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
        raised: u32,
        brand: u32,
        chrome: u32,
        edge_soft: u32,
        ink: u32,
        ink_3: u32,
    ) -> windows::core::Result<()> {
        let border = if active { brand } else { edge_soft };
        let fill = if active { raised } else { chrome };
        fill_round_rect(target, brush, x, y, width, height, 6.0, border)?;
        fill_round_rect(
            target,
            brush,
            x + 1.0,
            y + 1.0,
            width - 2.0,
            height - 2.0,
            5.0,
            fill,
        )?;
        icon_file(target, brush, x + 14.0, y + height / 2.0, 12.0, ink_3)?;
        let title_width = if show_close {
            width - 48.0
        } else {
            width - 34.0
        };
        self.text(
            target,
            brush,
            title,
            x + 24.0,
            y,
            title_width,
            height,
            12.0,
            if active { ink } else { ink_3 },
            false,
            TextAlign::Leading,
        )?;
        if dirty {
            let dot_x = if show_close {
                x + width - 24.0
            } else {
                x + width - 12.0
            };
            circle(target, brush, dot_x, y + height / 2.0, 2.2, brand)?;
        }
        if show_close {
            icon_close(
                target,
                brush,
                x + width - 13.0,
                y + height / 2.0,
                6.0,
                ink_3,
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
}

struct Brush(ID2D1SolidColorBrush);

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
        a: 1.0,
    }
}

fn set_color(brush: &Brush, value: u32) -> windows::core::Result<()> {
    unsafe { brush.0.SetColor(&color(value)) };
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

fn line(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    set_color(brush, color_value)?;
    unsafe {
        target.DrawLine(
            Vector2::new(x1, y1),
            Vector2::new(x2, y2),
            &brush.0,
            1.5,
            None,
        );
    }
    Ok(())
}

fn stroke_rect(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    set_color(brush, color_value)?;
    let rect = D2D_RECT_F {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    unsafe { target.DrawRectangle(&rect, &brush.0, 1.5, None) };
    Ok(())
}

fn circle(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    radius: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    set_color(brush, color_value)?;
    let ellipse = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: radius,
        radiusY: radius,
    };
    unsafe { target.DrawEllipse(&ellipse, &brush.0, 1.5, None) };
    Ok(())
}

fn icon_search(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let radius = (size / 3.0).max(2.0);
    circle(target, brush, cx - 1.0, cy - 1.0, radius, color_value)?;
    line(
        target,
        brush,
        cx - 1.0 + radius,
        cy - 1.0 + radius,
        cx + size / 2.0,
        cy + size / 2.0,
        color_value,
    )
}

fn icon_settings(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let radius = (size / 4.0).max(2.0);
    circle(target, brush, cx, cy, radius, color_value)?;
    for index in 0..8 {
        let angle = index as f32 * std::f32::consts::TAU / 8.0;
        line(
            target,
            brush,
            cx + angle.cos() * (radius + 1.0),
            cy + angle.sin() * (radius + 1.0),
            cx + angle.cos() * (size / 2.0),
            cy + angle.sin() * (size / 2.0),
            color_value,
        )?;
    }
    Ok(())
}

fn icon_minimize(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    line(
        target,
        brush,
        cx - size / 2.0,
        cy,
        cx + size / 2.0,
        cy,
        color_value,
    )
}

fn icon_maximize(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    stroke_rect(
        target,
        brush,
        cx - size / 2.0,
        cy - size / 2.0,
        size,
        size,
        color_value,
    )
}

fn icon_close(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let half = size / 2.0;
    line(
        target,
        brush,
        cx - half,
        cy - half,
        cx + half,
        cy + half,
        color_value,
    )?;
    line(
        target,
        brush,
        cx - half,
        cy + half,
        cx + half,
        cy - half,
        color_value,
    )
}

fn icon_folder(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let width = size;
    let height = size * 0.75;
    let x = cx - width / 2.0;
    let y = cy - height / 2.0;
    stroke_rect(target, brush, x, y, width, height, color_value)
}

fn icon_outline(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let left = cx - size / 2.0;
    let right = cx + size / 2.0;
    line(
        target,
        brush,
        left,
        cy - size / 3.0,
        right,
        cy - size / 3.0,
        color_value,
    )?;
    line(
        target,
        brush,
        left + size / 5.0,
        cy,
        right - size / 5.0,
        cy,
        color_value,
    )?;
    line(
        target,
        brush,
        left,
        cy + size / 3.0,
        right,
        cy + size / 3.0,
        color_value,
    )
}

fn icon_history(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let radius = (size / 3.0).max(2.0);
    circle(target, brush, cx, cy, radius, color_value)?;
    line(target, brush, cx, cy, cx, cy - radius / 2.0, color_value)?;
    line(target, brush, cx, cy, cx + radius / 2.0, cy, color_value)
}

fn icon_plus(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    line(
        target,
        brush,
        cx - size / 2.0,
        cy,
        cx + size / 2.0,
        cy,
        color_value,
    )?;
    line(
        target,
        brush,
        cx,
        cy - size / 2.0,
        cx,
        cy + size / 2.0,
        color_value,
    )
}

fn icon_refresh(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let radius = (size / 3.0).max(2.0);
    circle(target, brush, cx, cy, radius, color_value)?;
    line(
        target,
        brush,
        cx + radius - 1.0,
        cy - radius,
        cx + radius,
        cy - radius + 3.0,
        color_value,
    )
}

fn icon_panel(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let x = cx - size / 2.0;
    let y = cy - size / 3.0;
    stroke_rect(target, brush, x, y, size, size * 2.0 / 3.0, color_value)?;
    line(
        target,
        brush,
        x + size / 3.0,
        y,
        x + size / 3.0,
        y + size * 2.0 / 3.0,
        color_value,
    )
}

fn icon_chevron(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    radius: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    line(
        target,
        brush,
        cx - radius / 2.0,
        cy - radius,
        cx + radius / 2.0,
        cy,
        color_value,
    )?;
    line(
        target,
        brush,
        cx + radius / 2.0,
        cy,
        cx - radius / 2.0,
        cy + radius,
        color_value,
    )
}

fn icon_chevron_up(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    radius: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    line(
        target,
        brush,
        cx - radius / 2.0,
        cy + radius / 2.0,
        cx,
        cy - radius / 2.0,
        color_value,
    )?;
    line(
        target,
        brush,
        cx,
        cy - radius / 2.0,
        cx + radius / 2.0,
        cy + radius / 2.0,
        color_value,
    )
}

fn icon_chevron_down(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    radius: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    line(
        target,
        brush,
        cx - radius / 2.0,
        cy - radius / 2.0,
        cx,
        cy + radius / 2.0,
        color_value,
    )?;
    line(
        target,
        brush,
        cx,
        cy + radius / 2.0,
        cx + radius / 2.0,
        cy - radius / 2.0,
        color_value,
    )
}

fn icon_file(
    target: &ID2D1RenderTarget,
    brush: &Brush,
    cx: f32,
    cy: f32,
    size: f32,
    color_value: u32,
) -> windows::core::Result<()> {
    let width = size * 0.75;
    let height = size;
    let x = cx - width / 2.0;
    let y = cy - height / 2.0;
    stroke_rect(target, brush, x, y, width, height, color_value)?;
    line(
        target,
        brush,
        x + 2.0,
        y + height / 2.0,
        x + width - 2.0,
        y + height / 2.0,
        color_value,
    )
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

pub fn tab_width(available_width: f32, count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let fitted = (available_width - 4.0) / count as f32 - 4.0;
    fitted.clamp(96.0, 160.0)
}
