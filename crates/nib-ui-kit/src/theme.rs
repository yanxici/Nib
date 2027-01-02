use std::sync::Arc;

use nib_app_core::{NibSettings, TextRendering};

use crate::ui_kit::*;

mod presets;
pub mod tokens;

pub use presets::ThemeId;
pub use tokens::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmbientGlow {
    pub left: Hsla,
    pub right: Hsla,
    pub stage_alpha: f32,
    pub glass_welcome_alpha: f32,
    pub backdrop_left_alpha: f32,
    pub backdrop_right_alpha: f32,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub chrome: Hsla,
    pub surface: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub border: Hsla,
    pub soft: Hsla,
    pub text: Hsla,
    pub body: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub brand: Hsla,
    pub on_brand: Hsla,
    pub danger: Hsla,
    pub on_danger: Hsla,
    pub danger_soft: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub warning_soft: Hsla,
    pub info: Hsla,
    pub overlay: Hsla,
    pub glass: bool,
    pub glass_frame: bool,
    pub glass_chrome: Hsla,
    pub glass_rail: Hsla,
    pub glass_card: Hsla,
    pub glass_edge: Hsla,
    pub glass_hi: Hsla,
    pub ambient_from: Hsla,
    pub ambient_to: Hsla,
    pub glow: AmbientGlow,
}

#[derive(Clone)]
struct ThemeChoice {
    id: ThemeId,
    glass: bool,
    glass_frame: bool,
    mono_font: SharedString,
    ui_font: Option<SharedString>,
    text_rendering: TextRendering,
}

impl Default for ThemeChoice {
    fn default() -> Self {
        Self {
            id: ThemeId::default(),
            glass: true,
            glass_frame: true,
            mono_font: SharedString::new_static(FONT_MONO),
            ui_font: None,
            text_rendering: TextRendering::Grayscale,
        }
    }
}

impl Global for ThemeChoice {}

pub fn alpha(color: Hsla, a: f32) -> Hsla {
    Hsla {
        a: a.clamp(0., 1.),
        ..color
    }
}

pub fn mix_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0., 1.);
    let (ar, br) = (a.to_rgb(), b.to_rgb());
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    let mut mixed = ar;
    mixed.r = lerp(ar.r, br.r);
    mixed.g = lerp(ar.g, br.g);
    mixed.b = lerp(ar.b, br.b);
    mixed.a = lerp(a.a, b.a);
    Hsla::from(mixed)
}

pub fn mono_font_family(cx: &App) -> SharedString {
    Palette::mono_font(cx)
}

fn mix_u32(fg: u32, bg: u32, fg_weight: f32) -> u32 {
    let ch = |shift: u32| -> u32 {
        let a = ((fg >> shift) & 0xff) as f32;
        let b = ((bg >> shift) & 0xff) as f32;
        ((a * fg_weight + b * (1.0 - fg_weight)).round() as u32).min(255)
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

impl Palette {
    pub fn hairline(&self) -> Hsla {
        if self.glass {
            self.glass_edge
        } else {
            alpha(self.border, if self.dark { 0.85 } else { 0.78 })
        }
    }

    pub fn shadow_card(&self) -> Vec<BoxShadow> {
        let (a1, a2) = if self.dark {
            (0.36, 0.22)
        } else {
            (0.045, 0.025)
        };
        vec![
            BoxShadow {
                color: hsla(0., 0., 0., a1),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.5),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., a2),
                offset: point(px(0.), px(0.5)),
                blur_radius: px(1.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }

    pub fn shadow_soft(&self) -> Vec<BoxShadow> {
        let (a1, a2) = if self.dark {
            (0.42, 0.24)
        } else {
            (0.055, 0.03)
        };
        vec![
            BoxShadow {
                color: hsla(0., 0., 0., a1),
                offset: point(px(0.), px(4.)),
                blur_radius: px(12.),
                spread_radius: px(-3.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., a2),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.5),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }

    pub fn shadow_elevated(&self) -> Vec<BoxShadow> {
        let (a1, a2) = if self.dark {
            (0.50, 0.28)
        } else {
            (0.07, 0.035)
        };
        vec![
            BoxShadow {
                color: hsla(0., 0., 0., a1),
                offset: point(px(0.), px(8.)),
                blur_radius: px(22.),
                spread_radius: px(-6.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., a2),
                offset: point(px(0.), px(2.)),
                blur_radius: px(5.),
                spread_radius: px(-1.),
                inset: false,
            },
        ]
    }

    pub fn shadow_kbd(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: hsla(0., 0., 0., if self.dark { 0.35 } else { 0.06 }),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    pub fn shadow_brand(&self) -> Vec<BoxShadow> {
        let (drop_a, contact_a) = if self.dark {
            (0.42, 0.24)
        } else {
            (0.11, 0.06)
        };
        vec![
            BoxShadow {
                color: hsla(0., 0., 0., drop_a),
                offset: point(px(0.), px(4.)),
                blur_radius: px(12.),
                spread_radius: px(-2.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., contact_a),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }

    pub fn shadow_pop(&self) -> Vec<BoxShadow> {
        let (a1, a2) = if self.dark {
            (0.55, 0.40)
        } else {
            (0.14, 0.08)
        };
        vec![
            BoxShadow {
                color: hsla(0., 0., 0., a1),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(-8.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., a2),
                offset: point(px(0.), px(2.)),
                blur_radius: px(6.),
                spread_radius: px(-2.),
                inset: false,
            },
        ]
    }

    pub fn resolve(id: ThemeId, dark: bool, glass: bool, glass_frame: bool) -> Self {
        let v = id.variant(dark);
        let c = |value: u32| Hsla::from(rgb(value));
        let soft = |tone: u32| c(mix_u32(tone, v.app, if dark { 0.16 } else { 0.06 }));
        let chrome = c(v.chrome);
        let panel = c(v.panel);
        let raised = c(v.raised);
        let border = c(v.edge);

        let mut p = Self {
            dark,
            chrome,
            surface: c(v.app),
            panel,
            raised,
            hover: c(v.hover),
            selected: c(v.select),
            border,
            soft: c(v.edge_soft),
            text: c(v.ink),
            body: c(v.ink2),
            muted: c(v.ink3),
            faint: c(v.faint.unwrap_or_else(|| mix_u32(v.ink3, v.app, 0.6))),
            accent: c(v.accent),
            on_accent: c(v.on_accent),
            brand: c(v.brand),
            on_brand: c(v.on_brand),
            danger: c(v.danger),
            on_danger: c(v.on_danger),
            danger_soft: soft(v.danger),
            success: c(v.success),
            warning: c(v.warning),
            warning_soft: soft(v.warning),
            info: c(v.info),
            overlay: hsla(0., 0., 0., 0.55),
            glass: false,
            glass_frame: false,
            glass_chrome: chrome,
            glass_rail: panel,
            glass_card: raised,
            glass_edge: border,
            glass_hi: hsla(0., 0., 1., 0.),
            ambient_from: c(v.app),
            ambient_to: c(v.app),
            glow: AmbientGlow {
                left: c(v.glow.left),
                right: c(v.glow.right),
                stage_alpha: v.glow.stage_a,
                glass_welcome_alpha: v.glow.glass_welcome_a,
                backdrop_left_alpha: v.glow.backdrop_left_a,
                backdrop_right_alpha: v.glow.backdrop_right_a,
            },
        };
        if glass {
            p.glass = true;
            p.glass_frame = glass_frame;
            p.glass_chrome = alpha(chrome, if dark { 0.70 } else { 0.72 });
            p.glass_rail = alpha(panel, if dark { 0.62 } else { 0.66 });
            p.glass_card = alpha(raised, if dark { 0.95 } else { 0.97 });
            p.glass_edge = if dark {
                hsla(0., 0., 1., 0.09)
            } else {
                hsla(0., 0., 0., 0.07)
            };
            p.glass_hi = hsla(0., 0., 1., if dark { 0.06 } else { 0.85 });
            if dark {
                p.ambient_from = c(mix_u32(v.glow.left, v.app, 0.22));
                p.ambient_to = c(mix_u32(v.glow.right, v.app, 0.14));
            } else {
                p.ambient_from = c(mix_u32(v.glow.left, v.app, 0.10));
                p.ambient_to = c(mix_u32(v.glow.right, v.app, 0.08));
            }
        }
        p
    }

    pub fn current(cx: &App) -> Self {
        let choice = cx.try_global::<ThemeChoice>().cloned().unwrap_or_default();
        Self::resolve(
            choice.id,
            Theme::global(cx).is_dark(),
            choice.glass,
            choice.glass_frame,
        )
    }

    pub fn mono_font(cx: &App) -> SharedString {
        let family = Theme::global(cx).mono_font_family.clone();
        if family.is_empty() {
            SharedString::new_static(FONT_MONO)
        } else {
            family
        }
    }

    /// Portix-tuned Typora Markdown typography style for `gpui_component::text::TextView`.
    pub fn markdown_style(&self, base_px: f32, cx: &App) -> TextViewStyle {
        TextViewStyle {
            paragraph_gap: rems(0.88),
            heading_base_font_size: px(base_px),
            heading_font_size: Some(Arc::new(|level, base| {
                let mult = match level {
                    1 => 1.86,
                    2 => 1.48,
                    3 => 1.24,
                    4 => 1.08,
                    _ => 1.00,
                };
                base * mult
            })),
            is_dark: self.dark,
            highlight_theme: Theme::global(cx).highlight_theme.clone(),
            inline_code: HighlightStyle {
                color: Some(self.accent),
                background_color: Some(alpha(self.accent, if self.dark { 0.14 } else { 0.09 })),
                ..Default::default()
            },
            code_block: StyleRefinement::default()
                .bg(if self.dark { self.raised } else { self.chrome })
                .border_1()
                .border_color(alpha(self.border, if self.dark { 0.90 } else { 0.92 }))
                .rounded(px(RADIUS_LG))
                .p(px(14.)),
            table: StyleRefinement::default()
                .border_1()
                .border_color(alpha(self.border, if self.dark { 0.90 } else { 0.92 }))
                .rounded(px(RADIUS_MD)),
            table_head: StyleRefinement::default()
                .bg(if self.dark { self.raised } else { self.chrome })
                .text_color(self.text),
            ..Default::default()
        }
    }

    /// Accent-tinted blockquote container style matching live and read views.
    pub fn blockquote_style(&self) -> StyleRefinement {
        StyleRefinement::default()
            .border_l(px(3.))
            .border_color(self.brand)
            .pl(px(14.))
            .py(px(4.))
            .bg(alpha(self.brand, if self.dark { 0.08 } else { 0.05 }))
            .rounded_r(px(RADIUS_MD))
    }

    pub fn apply(settings: &NibSettings, window: &mut Window, cx: &mut App) {
        let installed = window.text_system().all_font_names();
        let mono_font: SharedString =
            crate::font::resolve_mono_font(&settings.mono_font_family, &installed).into();
        let ui_font = Self::resolve_ui_font_family(&settings.ui_font_family, &installed);
        cx.set_global(ThemeChoice {
            id: ThemeId::parse(&settings.color_theme),
            glass: settings.glass_enabled,
            glass_frame: settings.glass_editor_frame,
            mono_font,
            ui_font,
            text_rendering: settings.text_rendering,
        });
        crate::motion::apply_motion_mode(settings.motion_mode, cx);
        set_locale(&settings.locale);
        Self::select(settings.dark, window, cx);
    }

    pub fn resolve_ui_font_family(raw: &str, installed: &[String]) -> Option<SharedString> {
        let find_installed = |target: &str| -> Option<SharedString> {
            installed
                .iter()
                .find(|name| name.eq_ignore_ascii_case(target))
                .cloned()
                .map(SharedString::from)
        };
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && let Some(found) = find_installed(trimmed)
        {
            return Some(found);
        }
        #[cfg(target_os = "windows")]
        {
            for candidate in [
                "PingFang SC",
                "HarmonyOS Sans SC",
                "MiSans",
                "Noto Sans SC",
                "Source Han Sans SC",
                "Source Han Sans CN",
                "Segoe UI Variable",
                "Segoe UI Variable Text",
                "Segoe UI",
            ] {
                if let Some(found) = find_installed(candidate) {
                    return Some(found);
                }
            }
            Some(SharedString::new_static("Segoe UI"))
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = find_installed;
            None
        }
    }

    pub fn select(dark: bool, window: &mut Window, cx: &mut App) {
        let choice = cx.try_global::<ThemeChoice>().cloned().unwrap_or_default();
        cx.set_text_rendering_mode(match choice.text_rendering {
            TextRendering::Grayscale => TextRenderingMode::Grayscale,
            TextRendering::Subpixel => TextRenderingMode::Subpixel,
        });
        Theme::change(
            if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            Some(window),
            cx,
        );
        let p = Self::resolve(choice.id, dark, choice.glass, choice.glass_frame);
        let mono_font = if choice.mono_font.is_empty() {
            SharedString::new_static(FONT_MONO)
        } else {
            choice.mono_font
        };
        let ui_font = choice.ui_font.or_else(|| {
            #[cfg(target_os = "windows")]
            {
                Some(SharedString::new_static("Segoe UI"))
            }
            #[cfg(not(target_os = "windows"))]
            {
                None
            }
        });

        Theme::update(cx, |theme| {
            theme.radius = px(RADIUS_MD);
            theme.font_size = px(13.);
            if let Some(ui_font) = ui_font {
                theme.font_family = ui_font;
            }
            theme.mono_font_family = mono_font;
            crate::motion::sync_theme_motion(theme);
            let active_line = alpha(p.hover, if dark { 0.68 } else { 0.78 });
            if theme.highlight_theme.style.editor_active_line != Some(active_line) {
                Arc::make_mut(&mut theme.highlight_theme)
                    .style
                    .editor_active_line = Some(active_line);
            }
            let c = &mut theme.colors;
            c.background = p.surface;
            c.sidebar = p.glass_rail;
            c.border = p.border;
            c.input = p.border;
            c.foreground = p.text;
            c.muted = p.soft;
            c.muted_foreground = p.muted;
            c.primary = p.accent;
            c.primary_hover = alpha(p.accent, 0.9);
            c.primary_active = p.accent;
            c.primary_foreground = p.on_accent;
            c.button_primary = p.accent;
            c.button_primary_hover = alpha(p.accent, 0.9);
            c.button_primary_active = p.accent;
            c.button_primary_foreground = p.on_accent;
            c.button = p.raised;
            c.button_hover = p.hover;
            c.button_active = p.selected;
            c.button_foreground = p.text;
            c.button_secondary = p.raised;
            c.button_secondary_hover = p.hover;
            c.button_secondary_active = p.selected;
            c.button_secondary_foreground = p.text;
            c.button_danger = p.danger;
            c.button_danger_hover = alpha(p.danger, 0.9);
            c.button_danger_active = p.danger;
            c.button_danger_foreground = p.on_danger;
            c.ring = p.accent;
            c.accent = p.hover;
            c.accent_foreground = p.text;
            c.link = p.accent;
            c.link_hover = alpha(p.accent, 0.82);
            c.link_active = p.accent;
            c.list_hover = p.hover;
            c.list_active = p.selected;
            c.selection = alpha(p.accent, if dark { 0.24 } else { 0.16 });
            c.popover = p.glass_card;
            c.popover_foreground = p.text;
            c.secondary = p.raised;
            c.secondary_hover = p.hover;
            c.overlay = p.overlay;
            c.drag_border = alpha(p.accent, 0.65);
            c.scrollbar = transparent_black();
            c.scrollbar_thumb = alpha(p.muted, if dark { 0.42 } else { 0.36 });
            c.scrollbar_thumb_hover = alpha(p.text, if dark { 0.58 } else { 0.48 });
            c.danger = p.danger;
            c.danger_hover = alpha(p.danger, 0.9);
            c.danger_active = p.danger;
            c.danger_foreground = p.on_danger;
            c.warning = p.warning;
            c.success = p.success;
            c.info = p.info;
            c.tab_bar = p.glass_chrome;
            c.table_head = if dark { p.raised } else { p.chrome };
            c.table_head_foreground = p.text;
            c.table_hover = p.hover;
            c.title_bar = p.glass_chrome;
            c.title_bar_border = if p.glass {
                p.glass_edge
            } else {
                alpha(p.border, 0.72)
            };
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Rgba;

    #[test]
    fn mix_hsla_interpolates_rgb_and_alpha_with_clamping() {
        let a = Hsla::from(Rgba {
            r: 0.0,
            g: 0.2,
            b: 1.0,
            a: 0.2,
        });
        let b = Hsla::from(Rgba {
            r: 1.0,
            g: 0.6,
            b: 0.0,
            a: 0.8,
        });

        let start = mix_hsla(a, b, -0.5);
        assert!((start.a - 0.2).abs() < 1e-5);
        assert!((start.to_rgb().b - 1.0).abs() < 1e-5);

        let mid = mix_hsla(a, b, 0.5);
        let mid_rgb = mid.to_rgb();
        assert!((mid_rgb.r - 0.5).abs() < 1e-5);
        assert!((mid_rgb.g - 0.4).abs() < 1e-5);
        assert!((mid_rgb.b - 0.5).abs() < 1e-5);
        assert!((mid.a - 0.5).abs() < 1e-5);

        let end = mix_hsla(a, b, 1.5);
        assert!((end.a - 0.8).abs() < 1e-5);
        assert!((end.to_rgb().r - 1.0).abs() < 1e-5);
    }
}
