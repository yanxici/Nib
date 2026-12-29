//! Nib brand mark in Portix's emerald studio aesthetic (48-unit viewBox).
use crate::{
    icons::{Ico, glyph},
    theme::{Palette, alpha},
    ui_kit::*,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BrandVariant {
    Solid,
    Subtle,
}

pub fn brand_mark(p: Palette, size_px: f32, variant: BrandVariant) -> Div {
    let solid = variant == BrandVariant::Solid;
    let unit = size_px / 48.;
    let hex = |value: u32| Hsla::from(rgb(value));
    let (emerald, signal) = match (solid, p.dark) {
        (true, _) => (hex(0x2ed39a), hex(0x6ee7b7)),
        (false, true) => (hex(0x2ed39a), hex(0x5ce5b5)),
        (false, false) => (hex(0x059669), hex(0x047857)),
    };

    let mut mark = div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size_px));

    if solid {
        let top = hex(if p.dark { 0x1e293b } else { 0x1a2433 });
        let bottom = hex(if p.dark { 0x0b0f16 } else { 0x0f172a });
        mark = mark
            .rounded(px(12. * unit))
            .border_1()
            .border_color(alpha(emerald, 0.34))
            .bg(linear_gradient(
                180.,
                linear_color_stop(top, 0.),
                linear_color_stop(bottom, 1.),
            ))
            .shadow(p.shadow_brand())
            .child(glyph(Ico::Feather, size_px * 0.52, emerald))
            .child(
                div()
                    .absolute()
                    .bottom(px(8. * unit))
                    .left(px(12. * unit))
                    .right(px(12. * unit))
                    .h(px(2.4 * unit))
                    .rounded_full()
                    .bg(alpha(signal, 0.72)),
            );
    } else {
        mark = mark.child(glyph(Ico::Feather, size_px * 0.88, emerald));
    }

    mark
}
