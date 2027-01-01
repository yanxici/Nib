use crate::{
    icons::{Ico, glyph},
    theme::{
        FONT_MONO, ICON_SM, LINE_3XS, LINE_XS, PANEL_HEAD_H, Palette, RADIUS_MD, RADIUS_SM,
        SEGMENT_H, SPACE_3, TEXT_3XS, TEXT_XS, WEIGHT_UI_LABEL, alpha,
    },
    ui_kit::*,
};

pub fn surface_card(p: Palette, radius: f32) -> Div {
    div()
        .rounded(px(radius))
        .border_1()
        .border_color(alpha(p.border, if p.dark { 0.88 } else { 0.82 }))
        .bg(if p.glass { p.glass_card } else { p.raised })
        .shadow(p.shadow_card())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Kbd,
    Accent,
    Subtle,
    VersionPill,
}

pub fn badge_pill(p: Palette, tone: BadgeTone, text: impl Into<SharedString>) -> Div {
    let (px_h, py_v, rounded_full, tactile, border, bg, fg) = match tone {
        BadgeTone::Kbd => (
            6.,
            1.5,
            false,
            true,
            alpha(p.border, if p.dark { 0.92 } else { 0.85 }),
            if p.dark {
                alpha(p.raised, 0.95)
            } else {
                p.surface
            },
            p.body,
        ),
        BadgeTone::Accent => (
            6.,
            1.5,
            false,
            true,
            alpha(p.accent, if p.dark { 0.34 } else { 0.28 }),
            alpha(p.accent, if p.dark { 0.16 } else { 0.10 }),
            p.accent,
        ),
        BadgeTone::Subtle => (
            6.,
            1.,
            false,
            false,
            alpha(p.border, 0.72),
            alpha(p.soft, if p.dark { 0.72 } else { 0.65 }),
            p.muted,
        ),
        BadgeTone::VersionPill => (
            7.,
            1.,
            true,
            false,
            alpha(p.border, 0.78),
            alpha(p.soft, if p.dark { 0.65 } else { 0.72 }),
            p.muted,
        ),
    };
    let mut base = div()
        .flex_none()
        .px(px(px_h))
        .py(px(py_v))
        .border_1()
        .border_color(border)
        .bg(bg)
        .font_family(FONT_MONO)
        .text_size(px(TEXT_3XS))
        .line_height(px(LINE_3XS))
        .text_color(fg)
        .child(text.into());
    if tactile {
        base = base.shadow(p.shadow_kbd());
    }
    if rounded_full {
        base.rounded_full()
    } else {
        base.rounded(px(RADIUS_SM))
    }
}

pub fn count_pill(p: Palette, count: usize) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded_full()
        .bg(alpha(p.soft, if p.dark { 0.85 } else { 0.90 }))
        .font_family(FONT_MONO)
        .text_size(px(TEXT_3XS))
        .line_height(px(LINE_3XS))
        .text_color(p.muted)
        .child(count.to_string())
}

pub fn seg_track(p: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(RADIUS_MD + 1.))
        .border_1()
        .border_color(alpha(p.border, if p.dark { 0.72 } else { 0.78 }))
        .bg(if p.dark {
            alpha(p.chrome, 0.90)
        } else {
            alpha(p.soft, 0.85)
        })
}

pub fn seg_item(
    id: impl Into<ElementId>,
    p: Palette,
    active: bool,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    seg_label(id, p, active, label).when(active, |d| seg_highlight(d, p))
}

pub fn seg_highlight<T: Styled>(element: T, p: Palette) -> T {
    element
        .rounded(px(RADIUS_SM))
        .bg(if p.dark { p.raised } else { p.surface })
        .border_1()
        .border_color(alpha(p.border, if p.dark { 0.88 } else { 0.82 }))
        .shadow(p.shadow_card())
}

pub fn seg_label(
    id: impl Into<ElementId>,
    p: Palette,
    active: bool,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(SEGMENT_H - 2.))
        .px(px(8.))
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .text_size(px(TEXT_XS))
        .line_height(px(LINE_XS))
        .whitespace_nowrap()
        .font_weight(if active {
            WEIGHT_UI_LABEL
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active { p.text } else { p.muted })
        .when(!active, |d| {
            d.hover(move |s| s.text_color(p.body).bg(alpha(p.hover, 0.7)))
        })
        .child(label.into())
}

/// 1px specular top highlight for Liquid Glass chrome/rail surfaces.
pub fn top_highlight(p: Palette) -> Div {
    div()
        .absolute()
        .top_0()
        .left(px(8.))
        .right(px(8.))
        .h(px(1.))
        .bg(p.glass_hi)
}

/// Dual-corner ambient glow backdrop matching Portix `DESIGN.md` §2.3.
pub fn ambient_backdrop(p: Palette) -> Div {
    if !p.glass {
        return div().absolute().inset_0().bg(p.surface);
    }
    div()
        .absolute()
        .inset_0()
        .bg(p.surface)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size(px(460.))
                .bg(linear_gradient(
                    135.,
                    linear_color_stop(alpha(p.glow.left, p.glow.backdrop_left_alpha), 0.),
                    linear_color_stop(alpha(p.glow.left, 0.), 0.56),
                )),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .size(px(460.))
                .bg(linear_gradient(
                    225.,
                    linear_color_stop(alpha(p.glow.right, p.glow.backdrop_right_alpha), 0.),
                    linear_color_stop(alpha(p.glow.right, 0.), 0.56),
                )),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(160.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(alpha(p.text, if p.dark { 0.04 } else { 0.015 }), 0.),
                    linear_color_stop(alpha(p.text, 0.), 1.),
                )),
        )
}

/// Subtle corner glow layered behind the welcome stage.
pub fn stage_glow(p: Palette) -> Div {
    let a = if p.glass {
        p.glow.glass_welcome_alpha
    } else {
        p.glow.stage_alpha
    };
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size(px(460.))
                .bg(linear_gradient(
                    135.,
                    linear_color_stop(alpha(p.glow.left, a), 0.),
                    linear_color_stop(alpha(p.glow.left, 0.), 0.48),
                )),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .size(px(460.))
                .bg(linear_gradient(
                    225.,
                    linear_color_stop(alpha(p.glow.right, a * 0.85), 0.),
                    linear_color_stop(alpha(p.glow.right, 0.), 0.48),
                )),
        )
}

pub fn drawer_header(p: Palette, ico: Ico, title: &'static str, count: Option<usize>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(px(PANEL_HEAD_H))
        .px(px(SPACE_3))
        .border_b_1()
        .border_color(p.hairline())
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(glyph(ico, ICON_SM, p.accent))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .font_weight(WEIGHT_UI_LABEL)
                        .text_color(p.text)
                        .child(title),
                )
                .when_some(count, |d, n| d.child(count_pill(p, n))),
        )
}

pub fn empty_state(
    p: Palette,
    ico: Ico,
    title: impl Into<SharedString>,
    desc: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .px_4()
        .py_8()
        .text_center()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(36.))
                .rounded(px(RADIUS_MD + 2.))
                .border_1()
                .border_color(p.hairline())
                .bg(alpha(p.raised, 0.7))
                .child(glyph(ico, 16., p.muted)),
        )
        .child(
            div()
                .text_size(px(TEXT_XS))
                .line_height(px(LINE_XS))
                .font_weight(WEIGHT_UI_LABEL)
                .text_color(p.body)
                .child(title.into()),
        )
        .child(
            div()
                .text_size(px(TEXT_XS))
                .line_height(px(LINE_XS))
                .text_color(p.muted)
                .child(desc.into()),
        )
}

/// Thin overlay scrollbar style builder shared across sidebars, tabs, and modals.
pub fn thin_scrollbar_styles(
    p: Palette,
    track_px: f32,
    thumb_px: f32,
    inset_px: f32,
    min_length_px: f32,
) -> impl FnOnce(gpui_base::ScrollbarStyles) -> gpui_base::ScrollbarStyles {
    let thumb_idle = alpha(p.muted, if p.dark { 0.42 } else { 0.36 });
    let thumb_hover = alpha(p.text, if p.dark { 0.58 } else { 0.48 });
    let thumb_active = alpha(p.accent, 0.85);
    let track_hover = alpha(p.border, if p.dark { 0.32 } else { 0.38 });
    move |s| {
        s.track(move |t| t.bg(transparent_black()).width(px(track_px)))
            .track_hover(move |t| t.bg(track_hover).width(px(track_px)))
            .track_active(move |t| t.bg(track_hover).width(px(track_px)))
            .thumb(move |t| {
                t.bg(thumb_idle)
                    .width(px(thumb_px))
                    .inset(px(inset_px))
                    .radius(px(999.))
                    .min_length(px(min_length_px))
            })
            .thumb_hover(move |t| {
                t.bg(thumb_hover)
                    .width(px(thumb_px))
                    .inset(px(inset_px))
                    .radius(px(999.))
                    .min_length(px(min_length_px))
            })
            .thumb_active(move |t| {
                t.bg(thumb_active)
                    .width(px(thumb_px))
                    .inset(px(inset_px))
                    .radius(px(999.))
                    .min_length(px(min_length_px))
            })
    }
}

/// Compact inline notice banner tinted with a WCAG-calibrated semantic tone (`info`, `warning`, `danger`, `success`).
pub fn inline_banner(p: Palette, ico: Ico, tone: Hsla, text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px(px(SPACE_3))
        .py(px(6.))
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(alpha(tone, if p.dark { 0.34 } else { 0.28 }))
        .bg(alpha(tone, if p.dark { 0.14 } else { 0.10 }))
        .text_size(px(TEXT_XS))
        .line_height(px(LINE_XS))
        .text_color(tone)
        .child(glyph(ico, ICON_SM, tone))
        .child(div().min_w_0().flex_1().child(text.into()))
}

/// Full-bleed modal scrim container centering its dialog child over `p.overlay`.
pub fn modal_backdrop(p: Palette) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(p.overlay)
}
