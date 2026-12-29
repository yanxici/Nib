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
    edge: 0xdde3eb, edge_soft: 0xe9eef4, ink: 0x0f172a, ink2: 0x334155, ink3: 0x566478,
    faint: Some(0x78869a), brand: 0x059669, on_brand: 0xffffff, select: 0xe6f7f0,
    accent: 0x047857, on_accent: 0xffffff, success: 0x059669, warning: 0xb45309, danger: 0xdc2626,
    on_danger: 0xffffff, info: 0x1d4ed8,
    glow: GlowPreset {
        left: 0x059669, right: 0x0d9488,
        stage_a: 0.044, glass_welcome_a: 0.026, backdrop_left_a: 0.048, backdrop_right_a: 0.038,
    },
};

#[rustfmt::skip]
const VSCODE_DARK: Variant = Variant {
    chrome: 0x0c0e12, app: 0x090b0f, panel: 0x101318, raised: 0x161b22, hover: 0x182621,
    edge: 0x262d38, edge_soft: 0x1d232c, ink: 0xf1f5f9, ink2: 0xcbd5e1, ink3: 0x8d99ab,
    faint: Some(0x647082), brand: 0x2ed39a, on_brand: 0x031912, select: 0x0e3327,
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
    edge: 0xe0e2e7, edge_soft: 0xecedf0, ink: 0x09090b, ink2: 0x27272a, ink3: 0x52525b,
    faint: Some(0x71717a), brand: 0x000000, on_brand: 0xffffff, select: 0xeaecef,
    accent: 0x000000, on_accent: 0xffffff, success: 0x16a34a, warning: 0xb45309, danger: 0xdc2626,
    on_danger: 0xffffff, info: 0x1d4ed8,
    glow: GlowPreset {
        left: 0x18181b, right: 0x52525b,
        stage_a: 0.060, glass_welcome_a: 0.036, backdrop_left_a: 0.056, backdrop_right_a: 0.044,
    },
};

#[rustfmt::skip]
const MONO_DARK: Variant = Variant {
    chrome: 0x0b0b0d, app: 0x08080a, panel: 0x111114, raised: 0x18181c, hover: 0x202026,
    edge: 0x28282f, edge_soft: 0x1d1d22, ink: 0xfafafa, ink2: 0xd4d4d8, ink3: 0x8f8f99,
    faint: Some(0x63636e), brand: 0xffffff, on_brand: 0x000000, select: 0x24242b,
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
    edge: 0xd3cbb5, edge_soft: 0xe4ddc8, ink: 0x002b36, ink2: 0x4d6269, ink3: 0x51666b,
    faint: None, brand: 0x2aa198, on_brand: 0x001e1c, select: 0xdee9e7,
    accent: 0x126299, on_accent: 0xffffff, success: 0x657b00, warning: 0x967100, danger: 0xcb2b28,
    on_danger: 0xffffff, info: 0x268bd2,
    glow: GlowPreset {
        left: 0x2aa198, right: 0x2589e5,
        stage_a: 0.115, glass_welcome_a: 0.060, backdrop_left_a: 0.105, backdrop_right_a: 0.090,
    },
};

#[rustfmt::skip]
const SOLARIZED_DARK: Variant = Variant {
    chrome: 0x00222c, app: 0x002b36, panel: 0x073642, raised: 0x0e3f4c, hover: 0x144a58,
    edge: 0x235866, edge_soft: 0x0e3f4c, ink: 0xfdf6e3, ink2: 0xa0acac, ink3: 0x95a8a8,
    faint: None, brand: 0x2aa198, on_brand: 0x001e1c, select: 0x125460,
    accent: 0x63abe5, on_accent: 0x001c2a, success: 0x859900, warning: 0xb58900, danger: 0xdc322f,
    on_danger: 0xffffff, info: 0x268bd2,
    glow: GlowPreset {
        left: 0x4fc2b8, right: 0x60a8e3,
        stage_a: 0.18, glass_welcome_a: 0.090, backdrop_left_a: 0.22, backdrop_right_a: 0.18,
    },
};

#[rustfmt::skip]
const DRACULA_LIGHT: Variant = Variant {
    chrome: 0xece9f5, app: 0xf9f8fc, panel: 0xf4f2fa, raised: 0xffffff, hover: 0xeae7f5,
    edge: 0xd8d4e8, edge_soft: 0xe9e6f3, ink: 0x282a36, ink2: 0x626476, ink3: 0x65677a,
    faint: None, brand: 0xbd93f9, on_brand: 0x200e38, select: 0xe8e2f8,
    accent: 0xa82878, on_accent: 0xffffff, success: 0x148c3e, warning: 0x9c7400, danger: 0xc82832,
    on_danger: 0xffffff, info: 0x7c4dc7,
    glow: GlowPreset {
        left: 0x7c4dc7, right: 0xd9468f,
        stage_a: 0.095, glass_welcome_a: 0.052, backdrop_left_a: 0.095, backdrop_right_a: 0.082,
    },
};

#[rustfmt::skip]
const DRACULA_DARK: Variant = Variant {
    chrome: 0x181922, app: 0x1e1f29, panel: 0x282a36, raised: 0x343646, hover: 0x3c3e50,
    edge: 0x44475a, edge_soft: 0x343746, ink: 0xf8f8f2, ink2: 0xb1b4c4, ink3: 0x9ca0b6,
    faint: None, brand: 0xbd93f9, on_brand: 0x200e38, select: 0x3e2c60,
    accent: 0xff79c6, on_accent: 0x240a1c, success: 0x50fa7b, warning: 0xf1fa8c, danger: 0xff5555,
    on_danger: 0x000000, info: 0x8be9fd,
    glow: GlowPreset {
        left: 0xbd93f9, right: 0xff79c6,
        stage_a: 0.17, glass_welcome_a: 0.085, backdrop_left_a: 0.20, backdrop_right_a: 0.16,
    },
};

#[cfg(test)]
mod tests {
    use super::*;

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
                let surfaces = [
                    ("chrome", v.chrome),
                    ("panel", v.panel),
                    ("app", v.app),
                    ("raised", v.raised),
                ];
                let foregrounds = [
                    ("ink", v.ink),
                    ("ink2", v.ink2),
                    ("ink3", v.ink3),
                    ("accent", v.accent),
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
                let on_accent_ratio = contrast_ratio(v.on_accent, v.accent);
                assert!(
                    on_accent_ratio >= 4.5,
                    "{:?} (dark={dark}) on_accent (#{:06x}) on accent (#{:06x}) has contrast {on_accent_ratio:.2}:1 (< 4.5:1)",
                    id,
                    v.on_accent,
                    v.accent,
                );
            }
        }
    }
}
