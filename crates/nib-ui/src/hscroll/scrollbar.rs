//! Keep the editor's vertical offset in f64 all the way from track to setter.
//! The standard ScrollbarHandle round-trips both axes through Point<Pixels>.
use super::*;
use gpui::{Along, HitboxBehavior};

const TRACK: f32 = 16.;
const MIN_THUMB: f64 = 48.;

#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub axis: Axis,
    grab: f64,
}

#[derive(Clone, Copy)]
struct Bar {
    axis: Axis,
    track: Bounds<Pixels>,
    start: f64,
    len: f64,
    travel: f64,
    max_scroll: f64,
}

impl Bar {
    fn new(
        axis: Axis,
        track: Bounds<Pixels>,
        viewport: Pixels,
        content: f64,
        offset: f64,
    ) -> Option<Self> {
        let viewport = f64::from(f32::from(viewport));
        let track_len = f64::from(f32::from(track.size.along(axis)));
        let max_scroll = content - viewport;
        if !max_scroll.is_finite() || max_scroll <= 0.5 || viewport <= 0. || track_len <= 0. {
            return None;
        }
        let len = (viewport / content * track_len).clamp(MIN_THUMB.min(track_len), track_len);
        let travel = track_len - len;
        let offset = if offset.is_finite() { offset } else { 0. };
        let start = (-offset / max_scroll).clamp(0., 1.) * travel;
        Some(Self {
            axis,
            track,
            start,
            len,
            travel,
            max_scroll,
        })
    }

    fn local(&self, pos: Point<Pixels>) -> f64 {
        f64::from(f32::from(pos.along(self.axis)))
            - f64::from(f32::from(self.track.origin.along(self.axis)))
    }

    fn thumb(&self, active: bool) -> Bounds<Pixels> {
        let inset = if active { 4. } else { 5. };
        let origin = self
            .track
            .origin
            .apply_along(self.axis, |p| p + px(self.start as f32))
            .apply_along(self.axis.invert(), |p| p + px(inset));
        let size = self
            .track
            .size
            .apply_along(self.axis, |_| px(self.len as f32))
            .apply_along(self.axis.invert(), |_| px(TRACK - inset * 2.));
        Bounds::new(origin, size)
    }

    fn scroll(
        &self,
        pointer: Point<Pixels>,
        grab: f64,
        ctx: &EditorScrollbarContext,
        editor: &WeakEntity<EditorState>,
        cx: &mut App,
    ) {
        if self.travel <= 0. {
            return;
        }
        let progress = ((self.local(pointer) - grab) / self.travel).clamp(0., 1.);
        let offset = -progress * self.max_scroll;
        match self.axis {
            Axis::Vertical => {
                let _ = editor.update(cx, |ed, cx| ed.set_scroll_y_f64(offset, cx));
            }
            Axis::Horizontal => {
                ctx.set_offset(point(px(offset as f32), ctx.offset().y));
                cx.notify(editor.entity_id());
            }
        }
    }
}

fn bars(ctx: &EditorScrollbarContext, width: Pixels) -> [Option<Bar>; 2] {
    let bounds = ctx.viewport_bounds();
    let vp = bounds.size;
    let height = ctx.content_height_f64();
    let vertical = ctx.axis().has_vertical() && height > f64::from(f32::from(vp.height)) + 0.5;
    let horizontal = ctx.axis().has_horizontal() && width > vp.width + px(0.5);
    let gap = if vertical && horizontal {
        px(TRACK)
    } else {
        px(0.)
    };
    let left = ctx.placement().is_left();
    let top = ctx.placement().is_top();
    let x = if left {
        bounds.left()
    } else {
        bounds.right() - px(TRACK)
    };
    let y = if top {
        bounds.top()
    } else {
        bounds.bottom() - px(TRACK)
    };
    let v = Bounds::new(
        point(
            x,
            if top {
                bounds.top() + gap
            } else {
                bounds.top()
            },
        ),
        size(px(TRACK), vp.height - gap),
    );
    let h = Bounds::new(
        point(
            if left {
                bounds.left() + gap
            } else {
                bounds.left()
            },
            y,
        ),
        size(vp.width - gap, px(TRACK)),
    );
    [
        if vertical {
            Bar::new(Axis::Vertical, v, vp.height, height, ctx.scroll_y_f64())
        } else {
            None
        },
        if horizontal {
            Bar::new(
                Axis::Horizontal,
                h,
                vp.width,
                f64::from(f32::from(width)),
                f64::from(f32::from(ctx.offset().x)),
            )
        } else {
            None
        },
    ]
}

pub(super) fn render(
    ctx: EditorScrollbarContext,
    editor: WeakEntity<EditorState>,
    width: Pixels,
    drag: Rc<Cell<Option<Drag>>>,
) -> AnyElement {
    let bars = bars(&ctx, width);
    if let Some(d) = drag.get()
        && !bars.iter().flatten().any(|bar| bar.axis == d.axis)
    {
        drag.set(None);
    }
    canvas(
        move |_, window, _| {
            bars.map(|bar| bar.map(|b| (b, window.insert_hitbox(b.track, HitboxBehavior::Normal))))
        },
        move |_, bars, window, cx| {
            let editor_id = editor.entity_id();
            if drag.get().is_some() {
                window.set_window_cursor_style(CursorStyle::Arrow);
            }
            for (bar, hitbox) in bars.into_iter().flatten() {
                let axis = bar.axis;
                let active =
                    hitbox.is_hovered(window) || drag.get().is_some_and(|d| d.axis == axis);
                let color = if active {
                    cx.theme().scrollbar_thumb_hover
                } else {
                    cx.theme().scrollbar_thumb
                };
                let inset = if active { 4. } else { 5. };
                let radius = (TRACK - inset * 2.) * 0.5;
                window.paint_quad(fill(bar.thumb(active), color).corner_radii(px(radius)));
                window.set_cursor_style(CursorStyle::Arrow, &hitbox);

                let (handle, weak, state) = (ctx.clone(), editor.clone(), drag.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if !phase.bubble()
                        || e.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    let local = bar.local(e.position) - bar.start;
                    let grabbed = (0.0..=bar.len).contains(&local);
                    let grab = if grabbed { local } else { bar.len * 0.5 };
                    state.set(Some(Drag { axis, grab }));
                    if grabbed {
                        cx.notify(editor_id);
                    } else {
                        bar.scroll(e.position, grab, &handle, &weak, cx);
                    }
                });

                // Capture outside the track too, and recover from a missed mouse-up.
                let (handle, weak, state) = (ctx.clone(), editor.clone(), drag.clone());
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    let Some(d) = state.get() else {
                        return;
                    };
                    if !phase.capture() || d.axis != axis {
                        return;
                    }
                    cx.stop_propagation();
                    if e.pressed_button == Some(MouseButton::Left) {
                        bar.scroll(e.position, d.grab, &handle, &weak, cx);
                    } else {
                        state.set(None);
                        cx.notify(editor_id);
                    }
                });
            }
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase.capture() && e.button == MouseButton::Left && drag.take().is_some() {
                    cx.notify(editor_id);
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_new_guards_non_finite_offset() {
        let track = Bounds::new(point(px(0.), px(0.)), size(px(TRACK), px(400.)));
        let bar = Bar::new(Axis::Vertical, track, px(200.), 1000., f64::NAN).unwrap();
        assert_eq!(bar.start, 0.);
        let bar_inf = Bar::new(Axis::Vertical, track, px(200.), 1000., f64::INFINITY).unwrap();
        assert_eq!(bar_inf.start, 0.);
    }
}
