//! Portix-inspired viewport-scoped dual-axis scrollbar helpers for Nib's editable editor
//! and virtualized `uniform_list` large-file / hex viewers.
use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::rc::Rc;

use nib_ui_kit::ui_kit::*;
use unicode_width::UnicodeWidthChar;

pub const TAB_SIZE: usize = 4;
pub const H_PADDING_PX: f32 = 24.;
pub const VIS_PAD_LINES: usize = 2;

/// In-line control characters that DirectWrite treats as forced line breaks.
pub fn is_forced_break(ch: char) -> bool {
    matches!(ch, '\r' | '\u{0B}' | '\u{0C}' | '\u{85}')
}

/// Replaces inline forced-break controls with ASCII spaces so a single `uniform_list` row
/// never paints over itself.
pub fn sanitize_display_line(raw: &str) -> String {
    if !raw.chars().any(is_forced_break) {
        return raw.to_owned();
    }
    raw.chars()
        .map(|ch| if is_forced_break(ch) { ' ' } else { ch })
        .collect()
}

/// Real `(ascii_w, cjk_w)` advance pair for `family` at `size`.
pub fn char_metrics(window: &Window, family: SharedString, size: Pixels) -> (f32, f32) {
    let fonts = window.text_system();
    let id = fonts.resolve_font(&font(family));
    let ascii = fonts
        .advance(id, size, '0')
        .map(|s| f32::from(s.width))
        .unwrap_or(7.0)
        .max(1.0);
    let cjk = fonts
        .advance(id, size, '中')
        .map(|s| f32::from(s.width))
        .unwrap_or(ascii * 2.0)
        .max(ascii);
    (ascii, cjk)
}

pub fn line_display_px(line: &str, ascii_w: f32, cjk_w: f32) -> f32 {
    let mut cols = 0usize;
    let mut px_w = 0.0f32;
    for ch in line.chars() {
        if ch == '\n' {
            continue;
        }
        if ch == '\t' {
            let step = TAB_SIZE - cols % TAB_SIZE;
            cols += step;
            px_w += step as f32 * ascii_w;
        } else if is_forced_break(ch) {
            cols += 1;
            px_w += ascii_w;
        } else {
            let w = ch.width().unwrap_or(0);
            cols += w;
            px_w += match w {
                0 => 0.0,
                1 => ascii_w,
                2 => cjk_w,
                n => n as f32 * ascii_w,
            };
        }
    }
    px_w
}

pub fn visible_line_range(
    scroll_top: f64,
    viewport_h: f64,
    content_h: f64,
    padding_y: f64,
    scroll_beyond_last_line: bool,
    total_lines: usize,
    pad_lines: usize,
) -> RangeInclusive<usize> {
    let total = total_lines.max(1);
    let vp_h = viewport_h.max(0.0);
    let scroll_h = (content_h - padding_y.max(0.0)).max(0.0);
    if scroll_h <= vp_h + 1.0 {
        return 0..=(total - 1);
    }
    let empty_bottom = if scroll_beyond_last_line {
        vp_h * 0.5
    } else {
        0.0
    };
    let pure_lines_h = (scroll_h - empty_bottom).max(1.0);
    let line_h = (pure_lines_h / total as f64).max(1.0);
    let top = scroll_top.max(0.0);
    let first = ((top / line_h).floor() as usize).saturating_sub(pad_lines);
    let last = (((top + vp_h) / line_h).ceil() as usize + pad_lines).min(total - 1);
    first.min(last)..=last
}

pub fn clamp_scroll_x(x: Pixels, visible_width: Pixels, viewport_width: Pixels) -> Pixels {
    let max_scroll = (visible_width - viewport_width).max(px(0.));
    x.clamp(-max_scroll, px(0.))
}

#[derive(Clone)]
struct LogHandle {
    base: ScrollHandle,
    content: Size<Pixels>,
}

impl ScrollbarHandle for LogHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.base.bounds()
    }
    fn content_size(&self) -> Size<Pixels> {
        let viewport = self.base.bounds().size;
        size(
            self.content.width.max(viewport.width),
            self.content.height.max(viewport.height),
        )
    }
    fn offset(&self) -> Point<Pixels> {
        self.base.offset()
    }
    fn set_offset(&self, mut offset: Point<Pixels>) {
        let vp_w = self.base.bounds().size.width;
        offset.x = clamp_scroll_x(offset.x, self.content.width, vp_w);
        self.base.set_offset(offset);
    }
}

/// Portix-style dual-axis scrollbar for `uniform_list` large-file and hex viewers.
pub fn uniform_list_scrollbar(list: &UniformListScrollHandle, content: Size<Pixels>) -> AnyElement {
    let base = list.0.borrow().base_handle.clone();
    let vp_w = f32::from(base.bounds().size.width);
    let max_scroll = (f32::from(content.width) - vp_w).max(0.0);
    let cur = base.offset();
    if f32::from(cur.x) < -max_scroll - 0.5 {
        base.set_offset(point(px(-max_scroll), cur.y));
    }
    Scrollbar::new(&LogHandle { base, content })
        .axis(ScrollbarAxis::Both)
        .mode(ScrollbarMode::Always)
        .into_any_element()
}

/// Hysteresis guard that keeps the editor's scrollbar extents stable across frames so
/// sub-pixel layout jitter never makes the horizontal/vertical thumb wobble while scrolling.
#[derive(Clone, Copy, Debug)]
pub struct ExtentSettler {
    extent: Size<Pixels>,
}

impl Default for ExtentSettler {
    fn default() -> Self {
        Self {
            extent: size(px(0.), px(0.)),
        }
    }
}

impl ExtentSettler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn settle(&mut self, ctx: &EditorScrollbarContext) -> Size<Pixels> {
        let content = ctx.content_size();
        let viewport = ctx.scroll_viewport_size();
        let w = content.width.max(viewport.width);
        let h = content.height.max(viewport.height);
        let changed = (f32::from(w) - f32::from(self.extent.width)).abs() > 0.5
            || (f32::from(h) - f32::from(self.extent.height)).abs() > 0.5;
        if changed {
            self.extent = size(w, h);
        }
        self.extent
    }
}

/// Shared soft-wrap flag kept in sync by `apply_editor_prefs` so the scrollbar renderer can
/// hide the horizontal bar when wrapping is active.
pub type SoftWrapFlag = Rc<Cell<bool>>;

pub fn new_soft_wrap_flag() -> SoftWrapFlag {
    Rc::new(Cell::new(false))
}

/// Installs a viewport-scoped dual-axis scrollbar renderer on an editor.
pub fn install_editor_scrollbar(
    editor: &Entity<EditorState>,
    soft_wrap_flag: SoftWrapFlag,
    cx: &mut App,
) {
    let settler = Rc::new(RefCell::new(ExtentSettler::new()));
    editor.update(cx, |ed, _cx| {
        ed.set_scrollbar_renderer(Some(Rc::new(
            move |ctx: EditorScrollbarContext, _window, _cx| -> AnyElement {
                let axis = ctx.axis();
                let settled = settler.borrow_mut().settle(&ctx);
                let viewport = ctx.scroll_viewport_size();
                if matches!(axis, ScrollbarAxis::Horizontal)
                    && (soft_wrap_flag.get()
                        || f32::from(settled.width) <= f32::from(viewport.width) + 0.5)
                {
                    return div().into_any_element();
                }
                Scrollbar::new(&ctx)
                    .axis(axis)
                    .mode(ScrollbarMode::Always)
                    .into_any_element()
            },
        )));
    });
}
