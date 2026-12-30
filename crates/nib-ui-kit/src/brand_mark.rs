//! Nib brand mark (#01 Ivory Sheet & Ink — unified with `scripts/gen_icon.py` 64-unit geometry).
use crate::{theme::Palette, ui_kit::*};

pub const PAPER_TOP: u32 = 0xfcf9f2;
pub const PAPER_BOTTOM: u32 = 0xede5d5;
pub const PAPER_BORDER: u32 = 0xcfc4ae;
pub const INK_BODY: u32 = 0x17202e;
pub const VERMILION_DOT: u32 = 0xd94f36;

// Single watertight nib perimeter path (traces left tine -> slit -> breather arc -> right tine)
// so the slit and breather hole are genuinely transparent on both light and dark surfaces.
const NIB_BODY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><g transform="rotate(218 34 30.5)"><path d="M 35.25 11.35 L 46.5 32.5 L 41.5 46 L 26.5 46 L 21.5 32.5 L 32.75 11.35 L 32.75 27.45 A 3.3 3.3 0 1 0 35.25 27.45 Z" fill="currentColor"/><rect x="25.5" y="48" width="17" height="4.4" rx="2.2" fill="currentColor" opacity="0.86"/></g></svg>"#;

const NIB_ACCENT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><circle cx="15.8" cy="51.2" r="4.4" fill="currentColor"/></svg>"#;

// Tightly framed viewBox for borderless titlebar mark (~90% vertical fill, >= 2.4 units bottom clearance).
const NIB_SUBTLE_BODY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="6 6 52 52"><g transform="rotate(218 34 30.5)"><path d="M 35.25 11.35 L 46.5 32.5 L 41.5 46 L 26.5 46 L 21.5 32.5 L 32.75 11.35 L 32.75 27.45 A 3.3 3.3 0 1 0 35.25 27.45 Z" fill="currentColor"/><rect x="25.5" y="48" width="17" height="4.4" rx="2.2" fill="currentColor" opacity="0.86"/></g></svg>"#;

const NIB_SUBTLE_ACCENT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="6 6 52 52"><circle cx="15.8" cy="51.2" r="4.4" fill="currentColor"/></svg>"#;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BrandVariant {
    Solid,
    Subtle,
}

pub fn brand_mark(p: Palette, size_px: f32, variant: BrandVariant) -> Div {
    let hex = |value: u32| Hsla::from(rgb(value));
    let vermilion = hex(VERMILION_DOT);

    let mark = div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size_px));

    match variant {
        BrandVariant::Solid => mark
            .rounded(px(15. * size_px / 64.))
            .border_1()
            .border_color(hex(PAPER_BORDER))
            .bg(linear_gradient(
                180.,
                linear_color_stop(hex(PAPER_TOP), 0.),
                linear_color_stop(hex(PAPER_BOTTOM), 1.),
            ))
            .shadow(p.shadow_brand())
            .child(
                svg()
                    .data(NIB_BODY_SVG)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .text_color(hex(INK_BODY)),
            )
            .child(
                svg()
                    .data(NIB_ACCENT_SVG)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .text_color(vermilion),
            ),
        BrandVariant::Subtle => mark
            .child(
                svg()
                    .data(NIB_SUBTLE_BODY_SVG)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .text_color(p.text),
            )
            .child(
                svg()
                    .data(NIB_SUBTLE_ACCENT_SVG)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .text_color(vermilion),
            ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ivory_ink_palette_matches_spec() {
        assert_eq!(PAPER_TOP, 0xfcf9f2);
        assert_eq!(PAPER_BOTTOM, 0xede5d5);
        assert_eq!(PAPER_BORDER, 0xcfc4ae);
        assert_eq!(INK_BODY, 0x17202e);
        assert_eq!(VERMILION_DOT, 0xd94f36);
    }

    #[test]
    fn brand_svgs_share_64_unit_geometry_and_hollow_slit() {
        let body = std::str::from_utf8(NIB_BODY_SVG).expect("valid utf8 body svg");
        let accent = std::str::from_utf8(NIB_ACCENT_SVG).expect("valid utf8 accent svg");
        let subtle_body =
            std::str::from_utf8(NIB_SUBTLE_BODY_SVG).expect("valid utf8 subtle body svg");
        let subtle_accent =
            std::str::from_utf8(NIB_SUBTLE_ACCENT_SVG).expect("valid utf8 subtle accent svg");

        assert!(body.starts_with("<svg") && body.contains(r#"viewBox="0 0 64 64""#));
        assert!(accent.starts_with("<svg") && accent.contains(r#"viewBox="0 0 64 64""#));
        // Subtle viewBox must leave >= 2 SVG units bottom clearance below the vermilion drop (51.2 + 4.4 = 55.6).
        assert!(subtle_body.starts_with("<svg") && subtle_body.contains(r#"viewBox="6 6 52 52""#));
        assert!(
            subtle_accent.starts_with("<svg") && subtle_accent.contains(r#"viewBox="6 6 52 52""#)
        );
        // Single watertight nib path traces the slit & breather hole arc natively (transparent on any bg).
        assert!(body.contains("A 3.3 3.3 0 1 0 35.25 27.45"));
        assert!(subtle_body.contains("A 3.3 3.3 0 1 0 35.25 27.45"));
        // Single vermilion ink drop at (15.8, 51.2) — no bottom bar.
        assert!(accent.contains(r#"cx="15.8" cy="51.2" r="4.4""#));
        assert!(subtle_accent.contains(r#"cx="15.8" cy="51.2" r="4.4""#));
        assert!(!accent.contains("<rect"));
        assert!(!subtle_accent.contains("<rect"));
    }
}
