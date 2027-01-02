//! Portix-inspired viewport-scoped dual-axis scrollbar helpers for Nib's editable editor
//! and virtualized `uniform_list` large-file / hex viewers.
mod scrollbar;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::time::{Duration, Instant};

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

const MEASURE_BYTES: usize = 16 * 1024;
const ROW_CACHE_LIMIT: usize = 4096;
const SETTLE_DELAY: Duration = Duration::from_millis(160);

type MetricsCache = HashMap<(SharedString, u32, u32), (f32, f32)>;
thread_local! {
    static METRICS: RefCell<MetricsCache> = RefCell::new(HashMap::new());
}

/// Mean and widest advance of a left-to-right probe. Glyph zero is .notdef,
/// not an advance for a character in the fallback font.
fn sample_metrics(
    width: f32,
    chars: usize,
    glyphs: impl IntoIterator<Item = (u32, f32)>,
) -> Option<(f32, f32)> {
    if !width.is_finite() || width <= 0. || chars == 0 {
        return None;
    }
    let mean = width / chars as f32;
    let mut widest = mean;
    let mut last = 0.;
    let mut count = 0;
    for (id, x) in glyphs {
        if id == 0 || !x.is_finite() || x < last || x > width {
            return None;
        }
        widest = widest.max(x - last);
        last = x;
        count += 1;
    }
    let max = if count == chars {
        widest.max(width - last)
    } else {
        mean
    };
    (count > 0).then_some((mean, max))
}

fn resolve_metrics(fallback: f32, [ascii, han, punct]: [Option<(f32, f32)>; 3]) -> (f32, f32) {
    let ascii = ascii.map_or(fallback, |(mean, _)| mean).max(1.);
    let wide = |sample: Option<(f32, f32)>| {
        sample
            .filter(|(mean, _)| *mean > ascii * 1.1)
            .map_or(ascii * 2., |(_, max)| max)
    };
    (ascii, wide(han).max(wide(punct)))
}

/// Shape through the platform's fallback chain, rather than asking the
/// primary monospace font for a glyph it often does not contain.
pub fn char_metrics(window: &Window, family: SharedString, size: Pixels) -> (f32, f32) {
    let key = (
        family.clone(),
        f32::from(size).to_bits(),
        window.scale_factor().to_bits(),
    );
    if let Some(hit) = METRICS.with_borrow(|cache| cache.get(&key).copied()) {
        return hit;
    }
    let fonts = window.text_system();
    let font = font(family);
    let samples = [
        "0000000000000000",
        "中文汉字测试日志一二三四五六七八",
        "，。（）【】；：！？、《》「」",
    ]
    .map(|text| {
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let layout = fonts.layout_line(text, size, &[run], None);
        let glyphs = layout
            .runs
            .iter()
            .flat_map(|run| &run.glyphs)
            .map(|glyph| (glyph.id.0, f32::from(glyph.position.x)));
        sample_metrics(f32::from(layout.width), text.chars().count(), glyphs)
    });
    let fallback = fonts
        .advance(fonts.resolve_font(&font), size, '0')
        .ok()
        .map(|s| f32::from(s.width))
        .filter(|w| w.is_finite() && *w > 0.)
        .unwrap_or(7.);
    let pair = resolve_metrics(fallback, samples);
    METRICS.with_borrow_mut(|cache| {
        if cache.len() >= 32 {
            cache.clear();
        }
        cache.insert(key, pair);
    });
    pair
}

/// Count columns across Rope chunks without flattening. Estimate an unlaid
/// tail from the prefix's pixels/byte, not one ASCII advance per UTF-8 byte.
fn chunks_display_px<'a>(
    chunks: impl IntoIterator<Item = &'a str>,
    total_bytes: usize,
    ascii_w: f32,
    cjk_w: f32,
    tab_size: usize,
) -> f32 {
    let tab_size = tab_size.max(1);
    let (mut cols, mut bytes, mut wide) = (0usize, 0usize, 0usize);
    for ch in chunks.into_iter().flat_map(str::chars) {
        let count = match ch {
            '\t' => tab_size - cols % tab_size,
            ch if is_forced_break(ch) => 1,
            ch => {
                let count = ch.width().unwrap_or(0);
                wide += usize::from(count == 2);
                count
            }
        };
        cols += count;
        bytes += ch.len_utf8();
        if bytes >= MEASURE_BYTES {
            break;
        }
    }
    let width = (cols - 2 * wide) as f64 * f64::from(ascii_w) + wide as f64 * f64::from(cjk_w);
    (width * total_bytes as f64 / bytes.max(1) as f64) as f32
}

pub fn line_display_px(line: &str, ascii_w: f32, cjk_w: f32) -> f32 {
    chunks_display_px([line], line.len(), ascii_w, cjk_w, TAB_SIZE)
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
    let last = (((top + vp_h) / line_h).ceil() as usize)
        .saturating_add(pad_lines)
        .min(total - 1);
    first.min(last)..=last
}

pub fn clamp_scroll_x(x: Pixels, visible_width: Pixels, viewport_width: Pixels) -> Pixels {
    if !f32::from(x).is_finite() {
        return px(0.);
    }
    let max_scroll = (visible_width - viewport_width).max(px(0.));
    if !f32::from(max_scroll).is_finite() {
        return px(0.);
    }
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
    let cur = base.offset();
    if vp_w.is_finite() && vp_w > 0.0 {
        let clamped_x = clamp_scroll_x(cur.x, content.width, px(vp_w));
        let cur_x = f32::from(cur.x);
        if !cur_x.is_finite() || (cur_x - f32::from(clamped_x)).abs() > 0.5 {
            base.set_offset(point(clamped_x, cur.y));
        }
    }
    Scrollbar::new(&LogHandle { base, content })
        .axis(ScrollbarAxis::Both)
        .mode(ScrollbarMode::Always)
        .into_any_element()
}

#[derive(Clone, Copy, Default, PartialEq)]
struct WidthKey {
    revision: u64,
    layout: u64,
    display_version: usize,
    tab_size: usize,
    advances: (f32, f32),
}

/// Per editor. A viewport hit skips even the row lookups. Never carry row
/// widths across a silent append, same-length edit, font change or fold.
#[derive(Default)]
struct WidthCache {
    key: Option<WidthKey>,
    viewport: Option<(RangeInclusive<usize>, f32)>,
    rows: HashMap<usize, (f32, u64)>,
    access_tick: u64,
}

impl WidthCache {
    fn evict_oldest_half(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        let mut ticks: Vec<u64> = self.rows.values().map(|&(_, tick)| tick).collect();
        let mid = ticks.len() / 2;
        let (_, &mut cutoff, _) = ticks.select_nth_unstable(mid);
        self.rows.retain(|_, &mut (_, tick)| tick > cutoff);
        if self.rows.len() >= ROW_CACHE_LIMIT {
            self.rows.clear();
        }
    }

    fn max_width(
        &mut self,
        key: WidthKey,
        range: RangeInclusive<usize>,
        mut measure: impl FnMut(usize) -> f32,
    ) -> f32 {
        if self.key != Some(key) {
            self.key = Some(key);
            self.rows.clear();
            self.access_tick = 0;
            self.viewport = None;
        }
        if let Some((cached, width)) = &self.viewport
            && *cached == range
        {
            return *width;
        }
        let mut widest = 0.0_f32;
        for row in range.clone() {
            self.access_tick = self.access_tick.wrapping_add(1);
            let width = if let Some(entry) = self.rows.get_mut(&row) {
                entry.1 = self.access_tick;
                entry.0
            } else {
                if self.rows.len() >= ROW_CACHE_LIMIT {
                    self.evict_oldest_half();
                }
                let measured = measure(row);
                self.rows.insert(row, (measured, self.access_tick));
                measured
            };
            widest = widest.max(width);
        }
        self.viewport = Some((range, widest));
        widest
    }

    fn editor_width(
        &mut self,
        ed: &EditorState,
        ctx: &EditorScrollbarContext,
        window: &Window,
    ) -> f32 {
        // This is the same text style as the editor's sibling TextElement,
        // including Nib's per-editor size override (not theme.mono_font_size).
        let style = window.text_style();
        let advances = char_metrics(
            window,
            style.font_family,
            style.font_size.to_pixels(window.rem_size()),
        );
        let map = ed.display_map();
        let key = WidthKey {
            revision: ed.document_revision(),
            layout: ed.wrap_layout_version(),
            display_version: map.version(),
            tab_size: ed.indent_tab_size().tab_size,
            advances,
        };
        // Soft wrap is off whenever horizontal scrolling is shown, so display
        // rows and buffer lines coincide. Do not call range_to_bounds here: on a
        // windowed long line, x_for_index returns the end of the shaped window,
        // which would collapse the scrollbar track to roughly one viewport.
        let text = ed.text();
        let total = text.lines_len().max(1);
        let scroll_top = (-ctx.scroll_y_f64()).max(0.0);
        let vp_h = f32::from(ctx.scroll_viewport_size().height) as f64;
        let padding_y = f64::from(f32::from(
            ctx.viewport_bounds().size.height - ctx.scroll_viewport_size().height,
        ));
        let range = visible_line_range(
            scroll_top,
            vp_h,
            ctx.content_height_f64(),
            padding_y,
            false,
            total,
            VIS_PAD_LINES,
        );
        let width = self.max_width(key, range, |row| {
            let line = text.slice_line(row);
            chunks_display_px(
                line.chunks(),
                line.len(),
                advances.0,
                advances.1,
                key.tab_size,
            )
        });
        // The scrollbar viewport already excludes the line-number gutter.
        width + H_PADDING_PX
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ExtentSettler {
    displayed: f32,
    last_x: f32,
    deadline: Option<Instant>,
}

impl ExtentSettler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Expand immediately. A shrink must wait for both drag release and
    /// 160 ms of horizontal stillness, including when an old timer fires early.
    fn update(&mut self, target: f32, x: f32, dragging: bool, now: Instant) -> f32 {
        let moved = (x - self.last_x).abs() > 0.5;
        self.last_x = x;
        if target >= self.displayed - 0.5 {
            self.displayed = target;
            self.deadline = None;
        } else if dragging {
            self.deadline = None;
        } else if moved || self.deadline.is_none() {
            self.deadline = Some(now + SETTLE_DELAY);
        } else if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.displayed = target;
            self.deadline = None;
        }
        self.displayed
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
    let weak = editor.downgrade();
    let cache = RefCell::new(WidthCache::default());
    let settler = RefCell::new(ExtentSettler::new());
    let timer_armed = Rc::new(Cell::new(false));
    let drag = Rc::new(Cell::new(None::<scrollbar::Drag>));
    editor.update(cx, |ed, _| {
        ed.set_scrollbar_renderer(Some(Rc::new(move |ctx, window, cx| {
            let Some(editor) = weak.upgrade() else {
                return div().into_any_element();
            };
            let vp = ctx.viewport_bounds().size.width;
            let width = if soft_wrap_flag.get() || !ctx.axis().has_horizontal() {
                *settler.borrow_mut() = ExtentSettler::default();
                vp
            } else {
                // Base invokes the renderer in scrollbar prepaint, after the
                // text layout has finished updating the entity. Only read it.
                let target = cache
                    .borrow_mut()
                    .editor_width(editor.read(cx), &ctx, window);
                let offset = ctx.offset();
                let dragging = drag.get().is_some_and(|d| d.axis == Axis::Horizontal);
                let now = cx.background_executor().now();
                let mut settle = settler.borrow_mut();
                let displayed = px(settle.update(
                    target.max(f32::from(vp)),
                    -f32::from(offset.x),
                    dragging,
                    now,
                ));
                if let Some(deadline) = settle.deadline
                    && !timer_armed.replace(true)
                {
                    let armed = timer_armed.clone();
                    let weak = weak.clone();
                    let timer = cx
                        .background_executor()
                        .timer(deadline.saturating_duration_since(now));
                    window
                        .spawn(cx, async move |cx| {
                            timer.await;
                            armed.set(false);
                            let _ = weak.update(cx, |_, cx| cx.notify());
                        })
                        .detach();
                }
                let x = clamp_scroll_x(offset.x, displayed, vp);
                if !dragging && (x - offset.x).abs() > px(0.5) {
                    ctx.set_offset(point(x, offset.y));
                    window.request_animation_frame();
                }
                displayed
            };
            scrollbar::render(ctx, weak.clone(), width, drag.clone())
        })));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn editor_track_drag_keeps_fractional_vertical_offset(cx: &mut gpui::TestAppContext) {
        struct View(Entity<EditorState>);
        impl Render for View {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w(px(640.))
                    .h(px(400.))
                    .child(Editor::new(&self.0).size_full())
            }
        }

        cx.update(gpui_component::init);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let editor = cx.new(|cx| {
                EditorState::new(window, cx)
                    .soft_wrap(false)
                    .default_value("x\n".repeat(1_000_000))
            });
            install_editor_scrollbar(&editor, new_soft_wrap_flag(), cx);
            View(editor)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let start = point(px(634.), px(145.));
        let end = point(px(480.), px(345.));
        cx.simulate_mouse_move(start, None, Modifiers::default());
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let y = cx.read(|cx| view.read(cx).0.read(cx).scroll_y_f64());
        assert!(y < -16_777_216., "drag did not reach the last quarter: {y}");
        assert_ne!(
            y,
            f64::from(y as f32),
            "lost subpixel vertical position: {y}"
        );
    }

    #[test]
    fn long_cjk_and_tabs_do_not_accumulate_pixel_drift() {
        let text = "中\t".repeat(200_000);
        let expected = 200_000.0 * (12.5 + 2.0 * 7.2);
        let measured = line_display_px(&text, 7.2, 12.5);
        assert!(
            (measured - expected).abs() <= 1.,
            "got {measured}, expected {expected}"
        );
    }

    #[test]
    fn probe_uses_widest_shaped_punctuation_and_rejects_invalid_glyphs() {
        let punct = sample_metrics(24., 2, [(5, 0.), (7, 11.5)]);
        let samples = [Some((7., 7.)), Some((12., 12.)), punct];
        assert_eq!(resolve_metrics(8., samples), (7., 12.5));
        assert_eq!(sample_metrics(28., 2, [(0, 0.), (0, 14.)]), None);
        assert_eq!(sample_metrics(f32::NAN, 1, [(1, 0.)]), None);
        assert_eq!(resolve_metrics(8., [None; 3]), (8., 16.));
        assert_eq!(resolve_metrics(8., [Some((7., 7.)); 3]), (7., 14.));
    }

    #[test]
    fn chunks_keep_tab_columns_and_do_not_traverse_the_tail() {
        let chunks = ["中文", "a\t", "\tb"];
        assert_eq!(chunks_display_px(chunks, 10, 7., 12., 4), 24. + 9. * 7.);
        assert_eq!(chunks_display_px(chunks, 10, 7., 12., 2), 24. + 5. * 7.);
        let sample = "a".repeat(MEASURE_BYTES);
        let chunks =
            std::iter::once(sample.as_str()).chain(std::iter::from_fn(|| panic!("traversed tail")));
        assert_eq!(
            chunks_display_px(chunks, 10_000_000, 7., 12., 4),
            70_000_000.
        );
    }

    #[test]
    fn both_cache_levels_invalidate_on_revision_or_layout_change() {
        let mut cache = WidthCache::default();
        let mut key = WidthKey::default();
        assert_eq!(cache.max_width(key, 0..=2, |i| i as f32), 2.);
        assert_eq!(cache.max_width(key, 0..=2, |_| panic!("miss")), 2.);
        assert_eq!(
            cache.max_width(key, 1..=3, |i| {
                assert_eq!(i, 3);
                3.
            }),
            3.
        );
        key.revision += 1;
        assert_eq!(cache.max_width(key, 1..=3, |_| 1.), 1.);
        key.layout += 1;
        assert_eq!(cache.max_width(key, 1..=3, |_| 9.), 9.);
        cache.max_width(key, 0..=ROW_CACHE_LIMIT, |_| 4.);
        assert!(cache.rows.len() <= ROW_CACHE_LIMIT);
    }

    #[test]
    fn shrink_waits_for_drag_release_and_last_horizontal_movement() {
        let mut settle = ExtentSettler::new();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        assert_eq!(settle.update(600., 0., false, t), 600.);
        assert_eq!(settle.update(5000., 0., false, t), 5000.);
        assert_eq!(settle.update(600., 800., true, at(500)), 5000.);
        assert_eq!(settle.deadline, None);
        assert_eq!(settle.update(600., 800., false, at(600)), 5000.);
        assert_eq!(settle.deadline, Some(at(760)));
        assert_eq!(settle.update(600., 650., false, at(700)), 5000.);
        assert_eq!(settle.update(600., 650., false, at(760)), 5000.);
        assert_eq!(settle.deadline, Some(at(860)));
        assert_eq!(settle.update(600., 650., false, at(860)), 600.);
        assert_eq!(clamp_scroll_x(px(-650.), px(600.), px(600.)), px(0.));
    }

    #[test]
    fn controls_are_measured_like_the_sanitized_viewer_text() {
        let raw = "a中\r\tb\u{0b}\u{0c}\u{85}";
        let width = line_display_px(raw, 7., 12.5);
        assert_eq!(width, 10. * 7. + 12.5);
        assert_eq!(
            width,
            line_display_px(&sanitize_display_line(raw), 7., 12.5)
        );
    }

    #[test]
    fn clamp_scroll_x_guards_nan_infinity_and_both_bounds() {
        assert_eq!(clamp_scroll_x(px(f32::NAN), px(1000.), px(400.)), px(0.));
        assert_eq!(
            clamp_scroll_x(px(f32::INFINITY), px(1000.), px(400.)),
            px(0.)
        );
        assert_eq!(
            clamp_scroll_x(px(f32::NEG_INFINITY), px(1000.), px(400.)),
            px(0.)
        );
        assert_eq!(clamp_scroll_x(px(42.), px(1000.), px(400.)), px(0.));
        assert_eq!(clamp_scroll_x(px(-800.), px(1000.), px(400.)), px(-600.));
        assert_eq!(clamp_scroll_x(px(-250.), px(1000.), px(400.)), px(-250.));
        assert_eq!(clamp_scroll_x(px(-50.), px(f32::NAN), px(400.)), px(0.));
        assert_eq!(clamp_scroll_x(px(-50.), px(1000.), px(f32::NAN)), px(0.));
    }

    #[test]
    fn visible_line_range_saturates_huge_padding() {
        let range = visible_line_range(100.0, 200.0, 10_000.0, 0.0, false, 500, usize::MAX);
        assert_eq!(*range.start(), 0);
        assert_eq!(*range.end(), 499);
    }
}
