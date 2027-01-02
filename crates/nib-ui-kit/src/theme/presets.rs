//! Portix 4×2 colour presets (`vscode` Emerald / `mono` / `solarized` / `dracula`),
//! preserving identical chrome/panel/app/raised luminance ladders and calibrated ambient glows.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeId {
    #[default]
    Vscode,
    Mono,
    Solarized,
    Dracula,
}

impl ThemeId {
    pub const ALL: [Self; 4] = [Self::Vscode, Self::Mono, Self::Solarized, Self::Dracula];

    pub fn parse(code: &str) -> Self {
        match code.trim() {
            "mono" => Self::Mono,
            "solarized" => Self::Solarized,
            "dracula" => Self::Dracula,
            _ => Self::Vscode,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Vscode => "vscode",
            Self::Mono => "mono",
            Self::Solarized => "solarized",
            Self::Dracula => "dracula",
        }
    }

    pub fn variant(self, dark: bool) -> &'static Variant {
        match (self, dark) {
            (Self::Vscode, false) => &VSCODE_LIGHT,
            (Self::Vscode, true) => &VSCODE_DARK,
            (Self::Mono, false) => &MONO_LIGHT,
            (Self::Mono, true) => &MONO_DARK,
            (Self::Solarized, false) => &SOLARIZED_LIGHT,
            (Self::Solarized, true) => &SOLARIZED_DARK,
            (Self::Dracula, false) => &DRACULA_LIGHT,
            (Self::Dracula, true) => &DRACULA_DARK,
        }
    }
}

pub struct GlowPreset {
    pub left: u32,
    pub right: u32,
    pub stage_a: f32,
    pub glass_welcome_a: f32,
    pub backdrop_left_a: f32,
    pub backdrop_right_a: f32,
}

pub struct Variant {
    pub chrome: u32,
    pub app: u32,
    pub panel: u32,
    pub raised: u32,
    pub hover: u32,
    pub edge: u32,
    pub edge_soft: u32,
    pub ink: u32,
    pub ink2: u32,
    pub ink3: u32,
    pub faint: Option<u32>,
    pub brand: u32,
    pub on_brand: u32,
    pub select: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub on_danger: u32,
    pub info: u32,
    pub glow: GlowPreset,
}

#[rustfmt::skip]
const VSCODE_LIGHT: Variant = Variant {
    chrome: 0xf7f8fa, app: 0xffffff, panel: 0xedf1f6, raised: 0xffffff, hover: 0xecf7f3,
    edge: 0xdde3eb, edge_soft: 0xe9eef4, ink: 0x0f172a, ink2: 0x334155, ink3: 0x4a586c,
    faint: Some(0x5e6c80), brand: 0x04694c, on_brand: 0xffffff, select: 0xe6f7f0,
    accent: 0x046649, on_accent: 0xffffff, success: 0x04694c, warning: 0x92400e, danger: 0xb31919,
    on_danger: 0xffffff, info: 0x1e40af,
    glow: GlowPreset {
        left: 0x059669, right: 0x0d9488,
        stage_a: 0.044, glass_welcome_a: 0.026, backdrop_left_a: 0.048, backdrop_right_a: 0.038,
    },
};

#[rustfmt::skip]
const VSCODE_DARK: Variant = Variant {
    chrome: 0x0c0e12, app: 0x090b0f, panel: 0x101318, raised: 0x161b22, hover: 0x182621,
    edge: 0x262d38, edge_soft: 0x1d232c, ink: 0xf1f5f9, ink2: 0xcbd5e1, ink3: 0x9ca8ba,
    faint: Some(0x8896a9), brand: 0x2ed39a, on_brand: 0x031912, select: 0x0e3327,
    accent: 0x2ed39a, on_accent: 0x031912, success: 0x2ed39a, warning: 0xfacc15, danger: 0xf87171,
    on_danger: 0x090b0f, info: 0x60a5fa,
    glow: GlowPreset {
        left: 0x2ed39a, right: 0x14b8a6,
        stage_a: 0.095, glass_welcome_a: 0.048, backdrop_left_a: 0.13, backdrop_right_a: 0.095,
    },
};

#[rustfmt::skip]
const MONO_LIGHT: Variant = Variant {
    chrome: 0xf8f9fa, app: 0xffffff, panel: 0xeeeff2, raised: 0xffffff, hover: 0xf1f2f5,
    edge: 0xe0e2e7, edge_soft: 0xecedf0, ink: 0x09090b, ink2: 0x27272a, ink3: 0x4a4a53,
    faint: Some(0x62626c), brand: 0x000000, on_brand: 0xffffff, select: 0xeaecef,
    accent: 0x000000, on_accent: 0xffffff, success: 0x116d33, warning: 0x92400e, danger: 0xb31919,
    on_danger: 0xffffff, info: 0x1e40af,
    glow: GlowPreset {
        left: 0x18181b, right: 0x52525b,
        stage_a: 0.060, glass_welcome_a: 0.036, backdrop_left_a: 0.056, backdrop_right_a: 0.044,
    },
};

#[rustfmt::skip]
const MONO_DARK: Variant = Variant {
    chrome: 0x0b0b0d, app: 0x08080a, panel: 0x111114, raised: 0x18181c, hover: 0x202026,
    edge: 0x28282f, edge_soft: 0x1d1d22, ink: 0xfafafa, ink2: 0xd4d4d8, ink3: 0xa1a1ab,
    faint: Some(0x8b8b96), brand: 0xffffff, on_brand: 0x000000, select: 0x24242b,
    accent: 0xffffff, on_accent: 0x000000, success: 0x4ade80, warning: 0xfacc15, danger: 0xf87171,
    on_danger: 0x08080a, info: 0x60a5fa,
    glow: GlowPreset {
        left: 0xe4e4e7, right: 0xa1a1aa,
        stage_a: 0.10, glass_welcome_a: 0.052, backdrop_left_a: 0.13, backdrop_right_a: 0.095,
    },
};

#[rustfmt::skip]
const SOLARIZED_LIGHT: Variant = Variant {
    chrome: 0xe7e0cb, app: 0xfdf6e3, panel: 0xf0ead8, raised: 0xfbf7ea, hover: 0xe9e2cd,
    edge: 0xd3cbb5, edge_soft: 0xe4ddc8, ink: 0x002b36, ink2: 0x2c474f, ink3: 0x3f585e,
    faint: Some(0x506569), brand: 0x14655f, on_brand: 0xffffff, select: 0xdee9e7,
    accent: 0x0d5282, on_accent: 0xffffff, success: 0x465600, warning: 0x735200, danger: 0xa31f1c,
    on_danger: 0xffffff, info: 0x10598f,
    glow: GlowPreset {
        left: 0x2aa198, right: 0x2589e5,
        stage_a: 0.115, glass_welcome_a: 0.060, backdrop_left_a: 0.105, backdrop_right_a: 0.090,
    },
};

#[rustfmt::skip]
const SOLARIZED_DARK: Variant = Variant {
    chrome: 0x00222c, app: 0x002b36, panel: 0x073642, raised: 0x0e3f4c, hover: 0x114553,
    edge: 0x235866, edge_soft: 0x0e3f4c, ink: 0xfdf6e3, ink2: 0xc8d2cf, ink3: 0xb4c2c0,
    faint: Some(0xa2b3b2), brand: 0x59d2c8, on_brand: 0x001e1c, select: 0x0f4956,
    accent: 0x86c5f5, on_accent: 0x001c2a, success: 0xaecc34, warning: 0xe5b82e, danger: 0xfd9f9c,
    on_danger: 0x240606, info: 0x80c5f5,
    glow: GlowPreset {
        left: 0x4fc2b8, right: 0x60a8e3,
        stage_a: 0.18, glass_welcome_a: 0.090, backdrop_left_a: 0.22, backdrop_right_a: 0.18,
    },
};

#[rustfmt::skip]
const DRACULA_LIGHT: Variant = Variant {
    chrome: 0xece9f5, app: 0xf9f8fc, panel: 0xf4f2fa, raised: 0xffffff, hover: 0xeae7f5,
    edge: 0xd8d4e8, edge_soft: 0xe9e6f3, ink: 0x282a36, ink2: 0x444658, ink3: 0x515467,
    faint: Some(0x5f6275), brand: 0x6b3fc0, on_brand: 0xffffff, select: 0xe8e2f8,
    accent: 0x961c69, on_accent: 0xffffff, success: 0x0d6a30, warning: 0x765600, danger: 0xad1e28,
    on_danger: 0xffffff, info: 0x5d34a8,
    glow: GlowPreset {
        left: 0x7c4dc7, right: 0xd9468f,
        stage_a: 0.095, glass_welcome_a: 0.052, backdrop_left_a: 0.095, backdrop_right_a: 0.082,
    },
};

#[rustfmt::skip]
const DRACULA_DARK: Variant = Variant {
    chrome: 0x181922, app: 0x1e1f29, panel: 0x282a36, raised: 0x343646, hover: 0x3c3e50,
    edge: 0x44475a, edge_soft: 0x343746, ink: 0xf8f8f2, ink2: 0xd2d5e3, ink3: 0xb6bacd,
    faint: Some(0xa6abc1), brand: 0xcaa9fc, on_brand: 0x200e38, select: 0x3e2c60,
    accent: 0xff96d4, on_accent: 0x240a1c, success: 0x50fa7b, warning: 0xf1fa8c, danger: 0xff9e9e,
    on_danger: 0x1a0404, info: 0x8be9fd,
    glow: GlowPreset {
        left: 0xbd93f9, right: 0xff79c6,
        stage_a: 0.17, glass_welcome_a: 0.085, backdrop_left_a: 0.20, backdrop_right_a: 0.16,
    },
};

#[cfg(test)]
mod tests {
    use super::*;

    fn mix_rgb(fg: u32, bg: u32, fg_weight: f32) -> u32 {
        let ch = |shift: u32| -> u32 {
            let a = ((fg >> shift) & 0xff) as f32;
            let b = ((bg >> shift) & 0xff) as f32;
            ((a * fg_weight + b * (1.0 - fg_weight)).round() as u32).min(255)
        };
        (ch(16) << 16) | (ch(8) << 8) | ch(0)
    }

    fn relative_luminance(rgb: u32) -> f64 {
        let linear = |shift: u32| -> f64 {
            let c = ((rgb >> shift) & 0xff) as f64 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
    }

    fn contrast_ratio(a: u32, b: u32) -> f64 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn all_eight_presets_meet_wcag_aa_contrast() {
        for id in ThemeId::ALL {
            for dark in [false, true] {
                let v = id.variant(dark);
                let faint = v.faint.unwrap_or_else(|| mix_rgb(v.ink3, v.app, 0.6));
                let surfaces = [
                    ("chrome", v.chrome),
                    ("panel", v.panel),
                    ("app", v.app),
                    ("raised", v.raised),
                    ("select", v.select),
                    ("hover", v.hover),
                ];
                let foregrounds = [
                    ("ink", v.ink),
                    ("ink2", v.ink2),
                    ("ink3", v.ink3),
                    ("faint", faint),
                    ("brand", v.brand),
                    ("accent", v.accent),
                    ("success", v.success),
                    ("warning", v.warning),
                    ("danger", v.danger),
                    ("info", v.info),
                ];
                for (fg_name, fg) in foregrounds {
                    for (bg_name, bg) in surfaces {
                        let ratio = contrast_ratio(fg, bg);
                        assert!(
                            ratio >= 4.5,
                            "{:?} (dark={dark}) {fg_name} (#{fg:06x}) on {bg_name} (#{bg:06x}) has contrast {ratio:.2}:1 (< 4.5:1)",
                            id,
                        );
                    }
                }
                let semantic_fgs = [
                    ("brand", v.brand),
                    ("accent", v.accent),
                    ("success", v.success),
                    ("warning", v.warning),
                    ("danger", v.danger),
                    ("info", v.info),
                ];
                let pill_bases = [("app", v.app), ("panel", v.panel), ("raised", v.raised)];
                for (fg_name, fg) in semantic_fgs {
                    for (bg_name, bg) in pill_bases {
                        for weight in [0.10_f32, 0.14_f32] {
                            let pill_bg = mix_rgb(fg, bg, weight);
                            let ratio = contrast_ratio(fg, pill_bg);
                            assert!(
                                ratio >= 4.5,
                                "{:?} (dark={dark}) {fg_name} (#{fg:06x}) on {weight:.2} pill over {bg_name} (#{pill_bg:06x}) has contrast {ratio:.2}:1 (< 4.5:1)",
                                id,
                            );
                        }
                    }
                }
                for (label, fg, bg) in [
                    ("on_brand/brand", v.on_brand, v.brand),
                    ("on_accent/accent", v.on_accent, v.accent),
                    ("on_danger/danger", v.on_danger, v.danger),
                ] {
                    let ratio = contrast_ratio(fg, bg);
                    assert!(
                        ratio >= 4.5,
                        "{:?} (dark={dark}) {label} (#{fg:06x} on #{bg:06x}) has contrast {ratio:.2}:1 (< 4.5:1)",
                        id,
                    );
                }
                let c_ink = contrast_ratio(v.ink, v.app);
                let c_ink2 = contrast_ratio(v.ink2, v.app);
                let c_ink3 = contrast_ratio(v.ink3, v.app);
                let c_faint = contrast_ratio(faint, v.app);
                assert!(
                    c_ink > c_ink2 && c_ink2 > c_ink3 && c_ink3 > c_faint,
                    "{:?} (dark={dark}) ink ladder out of order: ink={c_ink:.2}, ink2={c_ink2:.2}, ink3={c_ink3:.2}, faint={c_faint:.2}",
                    id,
                );

                let chrome_alpha = if dark { 0.70_f32 } else { 0.72_f32 };
                let rail_alpha = if dark { 0.62_f32 } else { 0.66_f32 };
                let scrim_alpha = if dark { 0.04_f32 } else { 0.015_f32 };
                for (glow_name, glow_rgb, glow_alpha) in [
                    ("left", v.glow.left, v.glow.backdrop_left_a),
                    ("right", v.glow.right, v.glow.backdrop_right_a),
                ] {
                    let backdrop_peak = mix_rgb(glow_rgb, v.app, glow_alpha);
                    let backdrop_scrim = mix_rgb(v.ink, backdrop_peak, scrim_alpha);
                    for (surface_name, base_rgb, layer_alpha) in [
                        ("glass_chrome", v.chrome, chrome_alpha),
                        ("glass_rail", v.panel, rail_alpha),
                    ] {
                        for (backdrop_name, backdrop_rgb) in
                            [("peak", backdrop_peak), ("peak+scrim", backdrop_scrim)]
                        {
                            let bg = mix_rgb(base_rgb, backdrop_rgb, layer_alpha);
                            for (fg_name, fg) in foregrounds {
                                let ratio = contrast_ratio(fg, bg);
                                assert!(
                                    ratio >= 4.5,
                                    "{:?} (dark={dark}) {fg_name} (#{fg:06x}) on {surface_name} over {glow_name} {backdrop_name} (#{bg:06x}) has contrast {ratio:.2}:1 (< 4.5:1)",
                                    id,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
