use std::collections::HashMap;

use windows::core::HSTRING;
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
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Vector2;

use crate::tokens::Tokens;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Shell,
    Virtual,
    Ime,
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
}

impl Renderer {
    pub fn new() -> windows::core::Result<Self> {
        let dwrite = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        Ok(Self {
            tokens: Tokens::load(),
            dwrite,
            formats: HashMap::new(),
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

    pub fn create_dc_target(
        &self,
        factory: &windows::Win32::Graphics::Direct2D::ID2D1Factory,
        scale: f32,
    ) -> windows::core::Result<ID2D1DCRenderTarget> {
        create_dc_target(factory, scale)
    }

    pub fn draw(&mut self, target: &ID2D1RenderTarget, width: f32, height: f32, model: &Model) {
        let _ = self.draw_inner(target, width, height, model);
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

        let brush = Brush::new(target, color(chrome))?;
        unsafe {
            target.SetTransform(&windows_numerics::Matrix3x2::identity());
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        fill_rect(target, &brush, 0.0, 0.0, width, height, app)?;

        let title_h = self.tokens.px("titlebar-height");
        let activity_w = self.tokens.px("activity-width");
        let sidebar_w = self.tokens.px("sidebar-width");
        let tabbar_h = self.tokens.px("tabbar-height");
        let status_h = self.tokens.px("status-height");
        let gutter_w = self.tokens.px("gutter-width");
        let line_h = self.tokens.px("editor-line-height");
        let status_top = height - status_h;
        let editor_top = title_h + tabbar_h;
        let editor_x = activity_w + sidebar_w;
        let sidebar_x = activity_w;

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
        let file_name = match model.mode {
            Mode::Virtual => "1M-lines.txt",
            Mode::Ime => "ime.txt",
            Mode::Shell => "main.rs",
        };
        self.text(
            target,
            &brush,
            file_name,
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
        for label in ["main.rs", "m0-spike.md", "tokens.slint", "latency.txt"] {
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
        let tab_w = 160.0;
        let tab_h = 28.0;
        self.tab(
            target,
            &brush,
            editor_x + 4.0,
            tab_y,
            tab_w,
            tab_h,
            file_name,
            true,
            raised,
            brand,
            chrome,
            edge_soft,
            ink,
            ink_3,
        )?;
        self.tab(
            target,
            &brush,
            editor_x + tab_w + 8.0,
            tab_y,
            tab_w,
            tab_h,
            "1M-lines.txt",
            false,
            raised,
            brand,
            chrome,
            edge_soft,
            ink,
            ink_3,
        )?;
        icon_plus(
            target,
            &brush,
            editor_x + 2.0 * tab_w + 28.0,
            tab_y + 14.0,
            10.0,
            ink_3,
        )?;
        hairline_h(
            target,
            &brush,
            editor_x,
            title_h + tabbar_h,
            width - editor_x,
            hair,
            edge,
        )?;

        // Editor.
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
        let visible_rows = ((status_top - editor_top) / line_h).ceil() as usize + 1;
        for row in 0..visible_rows {
            let index = model.top_line + row;
            let y = editor_top + row as f32 * line_h;
            if y >= status_top {
                break;
            }
            let active = model.active_line == Some(index);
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
            let line = if active {
                model.active_text.clone()
            } else {
                line_text(model.mode, index)
            };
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
            self.text(
                target,
                &brush,
                &line,
                code_x,
                y,
                code_w,
                line_h,
                13.0,
                ink,
                true,
                TextAlign::Leading,
            )?;
            if active {
                let line_w = self.measure(&line, 13.0, true)?;
                let mut caret_x = code_x + line_w;
                if let Some((start, end)) = model.composition {
                    let utf16: Vec<u16> = line.encode_utf16().collect();
                    let start = start.min(utf16.len());
                    let end = end.clamp(start, utf16.len());
                    let prefix = String::from_utf16_lossy(&utf16[..start]);
                    let marked = String::from_utf16_lossy(&utf16[start..end]);
                    let prefix_w = self.measure(&prefix, 13.0, true)?;
                    let marked_w = self.measure(&marked, 13.0, true)?;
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
                        code_w - line_w,
                        line_h,
                        13.0,
                        brand,
                        true,
                        TextAlign::Leading,
                    )?;
                    let preedit_w = self.measure(&model.preedit, 13.0, true)?;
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
            unsafe { target.PopAxisAlignedClip() };
        }

        if model.find_open {
            let find_w = self.tokens.px("findbar-width");
            let find_h = self.tokens.px("findbar-height");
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
                find_y + find_h / 2.0,
                14.0,
                ink_3,
            )?;
            self.text(
                target,
                &brush,
                "查找",
                find_x + 30.0,
                find_y,
                60.0,
                find_h,
                12.0,
                ink_3,
                false,
                TextAlign::Leading,
            )?;
            hairline_v(
                target,
                &brush,
                find_x + find_w - 118.0,
                find_y + 10.0,
                find_h - 20.0,
                hair,
                edge_soft,
            )?;
            self.text(
                target,
                &brush,
                "0/0",
                find_x + find_w - 106.0,
                find_y,
                34.0,
                find_h,
                10.0,
                ink_3,
                true,
                TextAlign::Trailing,
            )?;
            icon_chevron_up(
                target,
                &brush,
                find_x + find_w - 56.0,
                find_y + find_h / 2.0,
                7.0,
                ink_3,
            )?;
            icon_chevron_down(
                target,
                &brush,
                find_x + find_w - 36.0,
                find_y + find_h / 2.0,
                7.0,
                ink_3,
            )?;
            icon_close(
                target,
                &brush,
                find_x + find_w - 16.0,
                find_y + find_h / 2.0,
                8.0,
                ink_3,
            )?;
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
        let current = model
            .active_line
            .map(|line| line + 1)
            .unwrap_or(model.top_line + 1);
        self.text(
            target,
            &brush,
            &format!("行 {current}，列 1"),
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
            "已选 0",
            92.0,
            status_top,
            60.0,
            status_h,
            11.0,
            ink_3,
            false,
            TextAlign::Leading,
        )?;
        self.text(
            target,
            &brush,
            "Plain Text    空格: 4    UTF-8    LF    977 B",
            width - 370.0,
            status_top,
            358.0,
            status_h,
            11.0,
            ink_3,
            false,
            TextAlign::Trailing,
        )?;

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
        let format = self.format(size, mono, align)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + width.max(1.0),
            bottom: y + height,
        };
        unsafe {
            target.DrawText(
                &wide,
                &format,
                &rect,
                &brush.0,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }

    fn measure(&mut self, text: &str, size: f32, mono: bool) -> windows::core::Result<f32> {
        let format = self.format(size, mono, TextAlign::Leading)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite
                .CreateTextLayout(&wide, &format, 10_000.0, 100.0)?
        };
        let mut metrics = unsafe { std::mem::zeroed() };
        unsafe { layout.GetMetrics(&mut metrics)? };
        Ok(metrics.widthIncludingTrailingWhitespace)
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
        self.text(
            target,
            brush,
            title,
            x + 24.0,
            y,
            width - 32.0,
            height,
            12.0,
            if active { ink } else { ink_3 },
            false,
            TextAlign::Leading,
        )
    }
}

struct Brush(ID2D1SolidColorBrush);

impl Brush {
    fn new(target: &ID2D1RenderTarget, color: D2D1_COLOR_F) -> windows::core::Result<Self> {
        Ok(Self(unsafe { target.CreateSolidColorBrush(&color, None)? }))
    }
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

pub fn line_text_for(mode: Mode, index: usize) -> String {
    line_text(mode, index)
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
