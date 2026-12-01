use crate::canvas::Canvas;
use crate::text::TextRenderer;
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
    pub scale: f32,
    pub top_line: usize,
    pub active_line: Option<usize>,
    pub active_text: String,
    pub preedit: String,
    pub find_open: bool,
}

pub struct Renderer {
    tokens: Tokens,
    text: TextRenderer,
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            tokens: Tokens::load(),
            text: TextRenderer::new()?,
        })
    }

    pub fn render(&mut self, pixels: &mut [u32], width: u32, height: u32, model: &Model) {
        let mut canvas = Canvas::new(pixels, width, height);
        let scale = model.scale;
        let s = |value: f32| (value * scale).round() as i32;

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

        let title_h = s(self.tokens.px("titlebar-height"));
        let activity_w = s(self.tokens.px("activity-width"));
        let sidebar_w = s(self.tokens.px("sidebar-width"));
        let tabbar_h = s(self.tokens.px("tabbar-height"));
        let status_h = s(self.tokens.px("status-height"));
        let gutter_w = s(self.tokens.px("gutter-width"));
        let line_h = s(self.tokens.px("editor-line-height"));
        let editor_font = self.tokens.px("editor-font-size") * scale;
        let line_number_font = self.tokens.px("line-number-size") * scale;
        let text_10 = self.tokens.px("text-10") * scale;
        let text_11 = self.tokens.px("text-11") * scale;
        let text_12 = self.tokens.px("text-12") * scale;
        let text_13 = self.tokens.px("text-13") * scale;

        let status_top = height as i32 - status_h;
        let editor_top = title_h + tabbar_h;
        let editor_x = activity_w + sidebar_w;
        let sidebar_x = activity_w;
        let content_bottom = status_top;

        canvas.clear(app);

        // Title bar.
        canvas.fill_rect(0, 0, width as i32, title_h, chrome);
        let logo = s(self.tokens.px("logo-size"));
        let logo_x = s(12.0);
        let logo_y = (title_h - logo) / 2;
        canvas.fill_rounded_rect(logo_x, logo_y, logo, logo, s(4.0), ink);
        self.draw_center(
            &mut canvas,
            "N",
            logo_x,
            logo_y,
            logo,
            11.0 * scale,
            app,
            false,
        );
        let name_x = logo_x + logo + s(8.0);
        self.draw_center(&mut canvas, "Nib", name_x, 0, title_h, text_13, ink, false);
        let name_width = self.text.measure("Nib", text_13, false);
        let divider_x = name_x + name_width.round() as i32 + s(8.0);
        canvas.vline(divider_x, s(12.0), s(12.0), edge);
        let file_name = match model.mode {
            Mode::Virtual => "1M-lines.txt",
            Mode::Ime => "ime.txt",
            Mode::Shell => "main.rs",
        };
        self.draw_center(
            &mut canvas,
            file_name,
            divider_x + s(8.0),
            0,
            title_h,
            text_12,
            ink_3,
            false,
        );

        let button = s(24.0);
        let gap = s(4.0);
        let mut action_x = width as i32 - s(8.0) - button;
        let action_y = (title_h - button) / 2;
        draw_icon_close(
            &mut canvas,
            action_x + button / 2,
            action_y + button / 2,
            s(10.0),
            ink_3,
        );
        action_x -= button + gap;
        draw_icon_maximize(
            &mut canvas,
            action_x + button / 2,
            action_y + button / 2,
            s(10.0),
            ink_3,
        );
        action_x -= button + gap;
        draw_icon_minimize(
            &mut canvas,
            action_x + button / 2,
            action_y + button / 2,
            s(10.0),
            ink_3,
        );
        action_x -= s(12.0);
        canvas.vline(action_x, s(10.0), s(16.0), edge);
        action_x -= button + gap;
        draw_icon_settings(
            &mut canvas,
            action_x + button / 2,
            action_y + button / 2,
            s(14.0),
            ink_3,
        );
        action_x -= button + gap;
        draw_icon_search(
            &mut canvas,
            action_x + button / 2,
            action_y + button / 2,
            s(14.0),
            ink_3,
        );
        canvas.hline(0, title_h - 1, width as i32, edge);

        // Activity rail.
        canvas.fill_rect(0, title_h, activity_w, content_bottom - title_h, chrome);
        let item = s(self.tokens.px("button-lg"));
        let item_x = (activity_w - item) / 2;
        let item_y = title_h + s(8.0);
        canvas.fill_rounded_rect(item_x, item_y, item, item, s(6.0), select);
        draw_icon_folder(
            &mut canvas,
            item_x + item / 2,
            item_y + item / 2,
            s(16.0),
            ink,
        );
        canvas.fill_rect(0, item_y + (item - s(20.0)) / 2, 1, s(20.0), brand);
        let mut icon_y = item_y + item + s(4.0);
        draw_icon_search(
            &mut canvas,
            activity_w / 2,
            icon_y + item / 2,
            s(16.0),
            ink_3,
        );
        icon_y += item + s(4.0);
        draw_icon_outline(
            &mut canvas,
            activity_w / 2,
            icon_y + item / 2,
            s(16.0),
            ink_3,
        );
        icon_y += item + s(4.0);
        draw_icon_history(
            &mut canvas,
            activity_w / 2,
            icon_y + item / 2,
            s(16.0),
            ink_3,
        );
        let bottom_item_y = content_bottom - s(8.0) - item;
        canvas.hline(
            s(8.0),
            bottom_item_y - s(8.0),
            activity_w - s(16.0),
            edge_soft,
        );
        draw_icon_settings(
            &mut canvas,
            activity_w / 2,
            bottom_item_y + item / 2,
            s(16.0),
            ink_3,
        );
        canvas.vline(activity_w - 1, title_h, content_bottom - title_h, edge);

        // Sidebar.
        canvas.fill_rect(
            sidebar_x,
            title_h,
            sidebar_w,
            content_bottom - title_h,
            panel,
        );
        let header_y = title_h;
        self.draw_center(
            &mut canvas,
            "资源管理器",
            sidebar_x + s(12.0),
            header_y,
            s(32.0),
            text_10,
            ink_2,
            false,
        );
        let header_right = sidebar_x + sidebar_w - s(10.0);
        draw_icon_plus(
            &mut canvas,
            header_right - s(20.0),
            header_y + s(16.0),
            s(10.0),
            ink_3,
        );
        draw_icon_refresh(
            &mut canvas,
            header_right - s(44.0),
            header_y + s(16.0),
            s(11.0),
            ink_3,
        );
        draw_icon_panel(
            &mut canvas,
            header_right - s(68.0),
            header_y + s(16.0),
            s(11.0),
            ink_3,
        );

        let filter_x = sidebar_x + s(8.0);
        let filter_y = title_h + s(40.0);
        let filter_w = sidebar_w - s(16.0);
        let filter_h = s(28.0);
        canvas.fill_rounded_rect(filter_x, filter_y, filter_w, filter_h, s(4.0), edge);
        canvas.fill_rounded_rect(
            filter_x + 1,
            filter_y + 1,
            filter_w - 2,
            filter_h - 2,
            s(4.0),
            raised,
        );
        draw_icon_search(
            &mut canvas,
            filter_x + s(14.0),
            filter_y + filter_h / 2,
            s(12.0),
            ink_3,
        );
        self.draw_center(
            &mut canvas,
            "筛选文件…",
            filter_x + s(26.0),
            filter_y,
            filter_h,
            text_12,
            ink_3,
            false,
        );

        let tree_x = sidebar_x + s(10.0);
        let mut tree_y = filter_y + filter_h + s(10.0);
        let row_h = s(24.0);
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
            let x = tree_x + *depth * s(14.0);
            if *directory {
                draw_icon_chevron(&mut canvas, x + s(4.0), tree_y + row_h / 2, s(5.0), ink_3);
            }
            let icon_x = x + s(14.0);
            if *directory {
                draw_icon_folder(&mut canvas, icon_x, tree_y + row_h / 2, s(12.0), ink_3);
            } else {
                draw_icon_file(&mut canvas, icon_x, tree_y + row_h / 2, s(11.0), ink_3);
            }
            let is_selected = index == 2;
            if is_selected {
                canvas.fill_rounded_rect(
                    sidebar_x + s(4.0),
                    tree_y,
                    sidebar_w - s(8.0),
                    row_h,
                    s(4.0),
                    select,
                );
            }
            self.draw_center(
                &mut canvas,
                label,
                icon_x + s(10.0),
                tree_y,
                row_h,
                text_12,
                if is_selected { ink } else { ink_2 },
                false,
            );
            tree_y += row_h;
        }
        tree_y += s(8.0);
        self.draw_center(
            &mut canvas,
            "最近文件",
            sidebar_x + s(12.0),
            tree_y,
            s(24.0),
            text_10,
            ink_3,
            false,
        );
        tree_y += s(24.0);
        for label in ["main.rs", "m0-spike.md", "tokens.slint", "latency.txt"] {
            draw_icon_file(
                &mut canvas,
                sidebar_x + s(24.0),
                tree_y + row_h / 2,
                s(11.0),
                ink_3,
            );
            self.draw_center(
                &mut canvas,
                label,
                sidebar_x + s(36.0),
                tree_y,
                row_h,
                text_12,
                ink_2,
                false,
            );
            tree_y += row_h;
        }
        canvas.vline(
            sidebar_x + sidebar_w - 1,
            title_h,
            content_bottom - title_h,
            edge,
        );

        // Tab bar.
        canvas.fill_rect(editor_x, title_h, width as i32 - editor_x, tabbar_h, chrome);
        let tab_y = title_h + s(4.0);
        let tab_h = s(28.0);
        let tab_w = s(160.0);
        let tab_x = editor_x + s(4.0);
        self.draw_tab(
            &mut canvas,
            tab_x,
            tab_y,
            tab_w,
            tab_h,
            file_name,
            true,
            &TokensView {
                raised,
                chrome,
                edge_soft,
                brand,
                ink,
                ink_3,
            },
            text_12,
            s(6.0),
        );
        self.draw_tab(
            &mut canvas,
            tab_x + tab_w + s(4.0),
            tab_y,
            tab_w,
            tab_h,
            "1M-lines.txt",
            false,
            &TokensView {
                raised,
                chrome,
                edge_soft,
                brand,
                ink,
                ink_3,
            },
            text_12,
            s(6.0),
        );
        draw_icon_plus(
            &mut canvas,
            tab_x + 2 * tab_w + s(28.0),
            tab_y + tab_h / 2,
            s(10.0),
            ink_3,
        );
        canvas.hline(
            editor_x,
            title_h + tabbar_h - 1,
            width as i32 - editor_x,
            edge,
        );

        // Editor.
        canvas.fill_rect(
            editor_x,
            editor_top,
            width as i32 - editor_x,
            status_top - editor_top,
            app,
        );
        canvas.vline(
            editor_x + gutter_w,
            editor_top,
            status_top - editor_top,
            edge_soft,
        );
        let visible_rows = ((status_top - editor_top) / line_h + 1).max(1) as usize;
        for row in 0..visible_rows {
            let index = model.top_line + row;
            let y = editor_top + row as i32 * line_h;
            if y >= status_top {
                break;
            }
            let active = model.active_line == Some(index);
            if active {
                canvas.fill_rect(editor_x, y, width as i32 - editor_x, line_h, select);
            }
            let number = format!("{}", index + 1);
            let number_width = self.text.measure(&number, line_number_font, true);
            self.draw_center(
                &mut canvas,
                &number,
                editor_x + gutter_w - s(8.0) - number_width.round() as i32,
                y,
                line_h,
                line_number_font,
                if active { ink_2 } else { ink_3 },
                true,
            );
            let line = if active {
                model.active_text.clone()
            } else {
                line_text(model.mode, index)
            };
            canvas.set_clip(
                editor_x + gutter_w + s(8.0),
                editor_top,
                width as i32 - editor_x - gutter_w - s(16.0),
                status_top - editor_top,
            );
            let code_x = (editor_x + gutter_w + s(8.0)) as f32;
            let baseline = self
                .text
                .baseline_for_box(y as f32, line_h as f32, editor_font, true);
            let width_used =
                self.text
                    .draw(&mut canvas, &line, code_x, baseline, editor_font, ink, true);
            canvas.reset_clip();
            if active {
                let preedit_x = code_x + width_used;
                let preedit_width = self.text.measure(&model.preedit, editor_font, true);
                if !model.preedit.is_empty() {
                    canvas.set_clip(
                        editor_x + gutter_w + s(8.0),
                        editor_top,
                        width as i32 - editor_x - gutter_w - s(16.0),
                        status_top - editor_top,
                    );
                    self.text.draw(
                        &mut canvas,
                        &model.preedit,
                        preedit_x,
                        baseline,
                        editor_font,
                        brand,
                        true,
                    );
                    canvas.hline(
                        preedit_x.round() as i32,
                        y + line_h - s(3.0),
                        preedit_width.round() as i32,
                        brand,
                    );
                    canvas.reset_clip();
                }
                let caret_x =
                    (editor_x + gutter_w + s(8.0)) as f32 + width_used + preedit_width.max(0.0);
                canvas.fill_rect(
                    caret_x.round() as i32,
                    y + s(3.0),
                    (scale.max(1.0)).round() as i32,
                    line_h - s(6.0),
                    brand,
                );
            }
        }

        if model.find_open {
            let find_w = s(self.tokens.px("findbar-width"));
            let find_h = s(self.tokens.px("findbar-height"));
            let find_x = width as i32 - find_w - s(12.0);
            let find_y = editor_top + s(12.0);
            canvas.fill_rounded_rect(find_x, find_y, find_w, find_h, s(10.0), edge);
            canvas.fill_rounded_rect(
                find_x + 1,
                find_y + 1,
                find_w - 2,
                find_h - 2,
                s(9.0),
                raised,
            );
            draw_icon_search(
                &mut canvas,
                find_x + s(16.0),
                find_y + find_h / 2,
                s(14.0),
                ink_3,
            );
            self.draw_center(
                &mut canvas,
                "查找",
                find_x + s(30.0),
                find_y,
                find_h,
                text_12,
                ink_3,
                false,
            );
            canvas.vline(
                find_x + find_w - s(118.0),
                find_y + s(10.0),
                find_h - s(20.0),
                edge_soft,
            );
            self.draw_center(
                &mut canvas,
                "0/0",
                find_x + find_w - s(88.0),
                find_y,
                find_h,
                text_10,
                ink_3,
                true,
            );
            draw_icon_chevron_up(
                &mut canvas,
                find_x + find_w - s(56.0),
                find_y + find_h / 2,
                s(7.0),
                ink_3,
            );
            draw_icon_chevron_down(
                &mut canvas,
                find_x + find_w - s(36.0),
                find_y + find_h / 2,
                s(7.0),
                ink_3,
            );
            draw_icon_close(
                &mut canvas,
                find_x + find_w - s(16.0),
                find_y + find_h / 2,
                s(8.0),
                ink_3,
            );
        }

        // Status bar.
        canvas.hline(0, status_top, width as i32, edge);
        canvas.fill_rect(0, status_top + 1, width as i32, status_h - 1, panel);
        let current = model
            .active_line
            .map(|line| line + 1)
            .unwrap_or(model.top_line + 1);
        let left = format!("行 {current}，列 1");
        self.draw_center(
            &mut canvas,
            &left,
            s(12.0),
            status_top,
            status_h,
            text_11,
            ink_3,
            false,
        );
        self.draw_center(
            &mut canvas,
            "已选 0",
            s(92.0),
            status_top,
            status_h,
            text_11,
            ink_3,
            false,
        );
        let right = "Plain Text    空格: 4    UTF-8    LF    977 B".to_string();
        let right_width = self.text.measure(&right, text_11, false);
        self.draw_center(
            &mut canvas,
            &right,
            width as i32 - s(12.0) - right_width.round() as i32,
            status_top,
            status_h,
            text_11,
            ink_3,
            false,
        );
    }

    pub fn caret_rect(
        &self,
        model: &Model,
        width: u32,
        height: u32,
    ) -> Option<(i32, i32, u32, u32)> {
        let line = model.active_line?;
        if line < model.top_line {
            return None;
        }
        let scale = model.scale;
        let s = |value: f32| (value * scale).round() as i32;
        let title_h = s(self.tokens.px("titlebar-height"));
        let activity_w = s(self.tokens.px("activity-width"));
        let sidebar_w = s(self.tokens.px("sidebar-width"));
        let tabbar_h = s(self.tokens.px("tabbar-height"));
        let status_h = s(self.tokens.px("status-height"));
        let gutter_w = s(self.tokens.px("gutter-width"));
        let line_h = s(self.tokens.px("editor-line-height"));
        let editor_top = title_h + tabbar_h;
        let status_top = height as i32 - status_h;
        let row = line - model.top_line;
        let y = editor_top + row as i32 * line_h;
        if y >= status_top {
            return None;
        }
        let editor_font = self.tokens.px("editor-font-size") * scale;
        let text = format!("{}{}", model.active_text, model.preedit);
        let advance = self.text.measure(&text, editor_font, true);
        let x = (activity_w + sidebar_w + gutter_w + s(8.0)) as f32 + advance;
        let _ = width;
        Some((
            x.round() as i32,
            y + s(3.0),
            1,
            (line_h - s(6.0)).max(1) as u32,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_tab(
        &mut self,
        canvas: &mut Canvas<'_>,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        title: &str,
        active: bool,
        colors: &TokensView,
        font_size: f32,
        radius: i32,
    ) {
        let border = if active {
            colors.brand
        } else {
            colors.edge_soft
        };
        let fill = if active { colors.raised } else { colors.chrome };
        canvas.fill_rounded_rect(x, y, width, height, radius, border);
        canvas.fill_rounded_rect(
            x + 1,
            y + 1,
            width - 2,
            height - 2,
            (radius - 1).max(0),
            fill,
        );
        draw_icon_file(
            canvas,
            x + 14,
            y + height / 2,
            (height / 2).max(10),
            colors.ink_3,
        );
        self.draw_center(
            canvas,
            title,
            x + 24,
            y,
            height,
            font_size,
            if active { colors.ink } else { colors.ink_3 },
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_center(
        &mut self,
        canvas: &mut Canvas<'_>,
        text: &str,
        x: i32,
        top: i32,
        height: i32,
        size: f32,
        color: u32,
        mono: bool,
    ) -> f32 {
        let baseline = self
            .text
            .baseline_for_box(top as f32, height as f32, size, mono);
        self.text
            .draw(canvas, text, x as f32, baseline, size, color, mono)
    }
}

struct TokensView {
    raised: u32,
    chrome: u32,
    edge_soft: u32,
    brand: u32,
    ink: u32,
    ink_3: u32,
}

fn line_text(mode: Mode, index: usize) -> String {
    match mode {
        Mode::Virtual => virtual_line(index),
        Mode::Shell => shell_line(index).to_string(),
        Mode::Ime => ime_line(index).to_string(),
    }
}

fn shell_line(index: usize) -> &'static str {
    const LINES: &[&str] = &[
        "type here:",
        "",
        "Nib winit + softbuffer key-latency probe.",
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
        "Nib M0.1 — winit + softbuffer IME spike",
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
        0 => format!("// line {n:07} — Nib winit viewport probe"),
        1 => format!("let row_{n:07} = compute_line({n});"),
        2 => format!("    let delta = row_{n:07}.len() as i64;"),
        3 => "    if delta > 0 { total += delta; }".to_string(),
        4 => "// keep the viewport honest: only visible rows exist".to_string(),
        5 => format!("    assert_eq!(row_{n:07}, source.line({index}));"),
        _ => format!("fn generated_{n:07}() -> usize {{ {n} }}"),
    }
}

fn draw_icon_search(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let radius = (size / 3).max(2);
    canvas.circle(cx - 1, cy - 1, radius, color);
    canvas.line(
        cx - 1 + radius,
        cy - 1 + radius,
        cx + size / 2,
        cy + size / 2,
        color,
    );
}

fn draw_icon_settings(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let radius = (size / 4).max(2);
    canvas.circle(cx, cy, radius, color);
    for index in 0..8 {
        let angle = index as f32 * std::f32::consts::TAU / 8.0;
        let inner = radius + 1;
        let outer = size / 2;
        canvas.line(
            cx + (angle.cos() * inner as f32) as i32,
            cy + (angle.sin() * inner as f32) as i32,
            cx + (angle.cos() * outer as f32) as i32,
            cy + (angle.sin() * outer as f32) as i32,
            color,
        );
    }
}

fn draw_icon_minimize(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    canvas.hline(cx - size / 2, cy, size, color);
}

fn draw_icon_maximize(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    canvas.stroke_rect(cx - size / 2, cy - size / 2, size, size, color);
}

fn draw_icon_close(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let half = size / 2;
    canvas.line(cx - half, cy - half, cx + half, cy + half, color);
    canvas.line(cx - half, cy + half, cx + half, cy - half, color);
}

fn draw_icon_folder(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let w = size;
    let h = (size * 3) / 4;
    let x = cx - w / 2;
    let y = cy - h / 2;
    canvas.stroke_rect(x, y, w, h, color);
    canvas.line(x, y, x + w / 3, y, color);
    canvas.line(x + w / 3, y, x + w / 3, y - h / 6, color);
    canvas.line(x + w / 3, y - h / 6, x + w / 2, y - h / 6, color);
    canvas.line(x + w / 2, y - h / 6, x + w / 2, y, color);
}

fn draw_icon_outline(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let left = cx - size / 2;
    let right = cx + size / 2;
    canvas.hline(left, cy - size / 3, right - left, color);
    canvas.hline(left + size / 5, cy, right - left - size / 5, color);
    canvas.hline(left, cy + size / 3, right - left, color);
}

fn draw_icon_history(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let radius = (size / 3).max(2);
    canvas.circle(cx, cy, radius, color);
    canvas.line(cx, cy, cx, cy - radius / 2, color);
    canvas.line(cx, cy, cx + radius / 2, cy, color);
}

fn draw_icon_plus(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    canvas.hline(cx - size / 2, cy, size, color);
    canvas.vline(cx, cy - size / 2, size, color);
}

fn draw_icon_refresh(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let radius = (size / 3).max(2);
    canvas.circle(cx, cy, radius, color);
    canvas.line(
        cx + radius - 1,
        cy - radius,
        cx + radius,
        cy - radius + 3,
        color,
    );
}

fn draw_icon_panel(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let x = cx - size / 2;
    let y = cy - size / 3;
    canvas.stroke_rect(x, y, size, (size * 2) / 3, color);
    canvas.vline(x + size / 3, y, (size * 2) / 3, color);
}

fn draw_icon_chevron(canvas: &mut Canvas<'_>, cx: i32, cy: i32, radius: i32, color: u32) {
    canvas.line(cx - radius / 2, cy - radius, cx + radius / 2, cy, color);
    canvas.line(cx + radius / 2, cy, cx - radius / 2, cy + radius, color);
}

fn draw_icon_chevron_up(canvas: &mut Canvas<'_>, cx: i32, cy: i32, radius: i32, color: u32) {
    canvas.line(cx - radius / 2, cy + radius / 2, cx, cy - radius / 2, color);
    canvas.line(cx, cy - radius / 2, cx + radius / 2, cy + radius / 2, color);
}

fn draw_icon_chevron_down(canvas: &mut Canvas<'_>, cx: i32, cy: i32, radius: i32, color: u32) {
    canvas.line(cx - radius / 2, cy - radius / 2, cx, cy + radius / 2, color);
    canvas.line(cx, cy + radius / 2, cx + radius / 2, cy - radius / 2, color);
}

fn draw_icon_file(canvas: &mut Canvas<'_>, cx: i32, cy: i32, size: i32, color: u32) {
    let w = (size * 3) / 4;
    let h = size;
    let x = cx - w / 2;
    let y = cy - h / 2;
    canvas.stroke_rect(x, y, w, h, color);
    canvas.hline(x + 2, y + h / 2, w - 4, color);
}
