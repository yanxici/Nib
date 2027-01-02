use std::sync::OnceLock;

use nib_app_core::{CURRENT_VERSION, MotionMode, PreparedUpdate, TextRendering, ViewMode};
use nib_ui_kit::{
    i18n::{Key, Locale, fill, t},
    icons::{Ico, glyph, icon_button},
    motion,
    primitives::{seg_item, seg_track, surface_card},
    shortcuts::{Chord, SHORTCUTS, ShortcutError, effective},
    theme::{
        ICON_MD, ICON_SM, LINE_2XS, LINE_SM, LINE_XS, Palette, RADIUS_MD, RADIUS_XL, TEXT_2XS,
        TEXT_SM, TEXT_XS, ThemeId, WEIGHT_SEMIBOLD, WEIGHT_UI_LABEL, alpha,
    },
    ui_kit::*,
};

use crate::{
    shortcuts_state::shortcut_error_text,
    updater_ui::update_settings_presentation,
    workspace::{SettingsTab, WorkspaceView},
};

fn cached_install_dir() -> Option<&'static str> {
    static INSTALL_DIR: OnceLock<Option<String>> = OnceLock::new();
    INSTALL_DIR
        .get_or_init(|| {
            nib_app_core::current_install_dir()
                .ok()
                .map(|dir| dir.display().to_string())
        })
        .as_deref()
}

fn overlay_motion(progress: f32) -> (f32, f32, Pixels) {
    let clamped = progress.clamp(0.0, 1.0);
    let backdrop_opacity = (clamped * 1.35).clamp(0.0, 1.0);
    let card_t = motion::enter_ease().sample(clamped);
    (backdrop_opacity, card_t, px((1.0 - card_t) * 6.0))
}

fn settings_scrollbar(scroll: &ScrollHandle, p: Palette) -> Scrollbar {
    let thumb_idle = alpha(p.muted, if p.dark { 0.42 } else { 0.36 });
    let thumb_hover = alpha(p.text, if p.dark { 0.58 } else { 0.48 });
    let thumb_active = alpha(p.accent, 0.85);
    let track_hover = alpha(p.border, if p.dark { 0.32 } else { 0.38 });
    Scrollbar::vertical(scroll)
        .id("nib-settings-scrollbar")
        .mode(ScrollbarMode::Always)
        .styles(move |s| {
            s.track(|t| t.bg(transparent_black()).width(px(8.)))
                .track_hover(move |t| t.bg(track_hover).width(px(8.)))
                .track_active(move |t| t.bg(track_hover).width(px(8.)))
                .thumb(move |t| {
                    t.bg(thumb_idle)
                        .width(px(4.))
                        .inset(px(2.))
                        .radius(px(999.))
                        .min_length(px(36.))
                })
                .thumb_hover(move |t| {
                    t.bg(thumb_hover)
                        .width(px(4.))
                        .inset(px(2.))
                        .radius(px(999.))
                        .min_length(px(36.))
                })
                .thumb_active(move |t| {
                    t.bg(thumb_active)
                        .width(px(4.))
                        .inset(px(2.))
                        .radius(px(999.))
                        .min_length(px(36.))
                })
        })
}

fn settings_card(p: Palette) -> Div {
    surface_card(p, 11.)
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(14.))
        .bg(p.raised)
}

fn card_with_rows(p: Palette, rows: Vec<Div>) -> Div {
    let mut card = settings_card(p);
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            card = card.child(div().flex_none().w_full().h(px(1.)).bg(p.soft));
        }
        card = card.child(row);
    }
    card
}

pub fn render_settings_modal(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    progress: f32,
    interactive: bool,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Stateful<Div> {
    let tab = view.settings_tab;
    let s = &view.settings;
    let mono_font = Palette::mono_font(cx);
    let (backdrop_opacity, card_opacity, lift) = overlay_motion(progress);
    let tab_key: u64 = match tab {
        SettingsTab::Appearance => 0,
        SettingsTab::Typography => 1,
        SettingsTab::Shortcuts => 2,
        SettingsTab::General => 3,
    };
    let (tab_opacity, tab_dy) =
        motion::fade_in_on_key("nib-settings-tab-fade", tab_key, 3.0, window, cx);

    let nav_item = |id: &'static str, target: SettingsTab, ico: Ico, label: &'static str| {
        let active = tab == target;
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(34.))
            .px(px(10.))
            .rounded(px(RADIUS_MD))
            .text_size(px(TEXT_XS))
            .line_height(px(LINE_XS))
            .font_weight(if active {
                WEIGHT_UI_LABEL
            } else {
                FontWeight::NORMAL
            })
            .text_color(if active { p.text } else { p.muted })
            .whitespace_nowrap()
            .when(active, |d| {
                d.bg(p.selected)
                    .border_1()
                    .border_color(alpha(p.accent, 0.30))
            })
            .when(!active && interactive, |d| {
                d.hover(move |st| st.bg(p.hover).text_color(p.body))
            })
            .when(interactive, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_tab = target;
                        this.settings_ui.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }))
            })
            .child(glyph(ico, ICON_SM, if active { p.accent } else { p.muted }))
            .child(label)
    };

    let (tab_label, tab_desc, page) = match tab {
        SettingsTab::Appearance => {
            let cur_theme = ThemeId::parse(&s.color_theme);
            let theme_card =
                |id: &'static str, tid: ThemeId, label: &'static str, desc: &'static str| {
                    let active = cur_theme == tid;
                    let tp = Palette::resolve(tid, p.dark, false, false);
                    // Keep the two preview dots distinguishable for every theme,
                    // including Mono where brand/text/accent collapse to one color.
                    let dot1 = if tp.brand == tp.text {
                        tp.muted
                    } else {
                        tp.brand
                    };
                    let dot2 = if tp.brand == tp.accent {
                        tp.text
                    } else {
                        tp.accent
                    };
                    div()
                        .id(id)
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(if active { p.accent } else { p.hairline() })
                        .bg(if active {
                            alpha(p.accent, if p.dark { 0.14 } else { 0.08 })
                        } else {
                            p.surface
                        })
                        .when(!active, |d| d.hover(move |st| st.bg(p.hover)))
                        .when(interactive, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.settings.color_theme = tid.code().into();
                                    this.apply_and_save_settings(window, cx);
                                }))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .w_full()
                                .h(px(22.))
                                .px(px(7.))
                                .rounded(px(6.))
                                .bg(tp.surface)
                                .border_1()
                                .border_color(tp.border)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .child(div().size(px(10.)).rounded_full().bg(dot1))
                                        .child(div().size(px(10.)).rounded_full().bg(dot2)),
                                )
                                .child(div().w(px(18.)).h(px(7.)).rounded_full().bg(tp.brand)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .w_full()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(TEXT_XS))
                                        .line_height(px(LINE_XS))
                                        .font_weight(WEIGHT_UI_LABEL)
                                        .text_color(p.text)
                                        .child(label),
                                )
                                .when(active, |d| d.child(glyph(Ico::Check, ICON_SM, p.accent))),
                        )
                        .child(
                            div()
                                .text_size(px(TEXT_2XS))
                                .line_height(px(LINE_2XS))
                                .text_color(p.muted)
                                .child(desc),
                        )
                };

            let theme_grid = settings_card(p)
                .child(
                    div()
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .font_weight(WEIGHT_UI_LABEL)
                        .text_color(p.text)
                        .child(t(lang, Key::SettingsTheme)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex()
                                .w_full()
                                .gap(px(10.))
                                .child(theme_card(
                                    "st-th-em",
                                    ThemeId::Vscode,
                                    t(lang, Key::SettingsThemeEmerald),
                                    t(lang, Key::SettingsThemeEmeraldDesc),
                                ))
                                .child(theme_card(
                                    "st-th-mo",
                                    ThemeId::Mono,
                                    t(lang, Key::SettingsThemeMono),
                                    t(lang, Key::SettingsThemeMonoDesc),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .w_full()
                                .gap(px(10.))
                                .child(theme_card(
                                    "st-th-so",
                                    ThemeId::Solarized,
                                    t(lang, Key::SettingsThemeSolarized),
                                    t(lang, Key::SettingsThemeSolarizedDesc),
                                ))
                                .child(theme_card(
                                    "st-th-dr",
                                    ThemeId::Dracula,
                                    t(lang, Key::SettingsThemeDracula),
                                    t(lang, Key::SettingsThemeDraculaDesc),
                                )),
                        ),
                );

            let appearance_rows =
                card_with_rows(
                    p,
                    vec![
                        setting_row(
                            p,
                            t(lang, Key::SettingsAppearance),
                            None,
                            seg_track(p)
                                .child(
                                    seg_item("st-light", p, !s.dark, t(lang, Key::SettingsLight))
                                        .when(interactive, |d| {
                                            d.on_click(cx.listener(|this, _, window, cx| {
                                                this.settings.dark = false;
                                                this.apply_and_save_settings(window, cx);
                                            }))
                                        }),
                                )
                                .child(
                                    seg_item("st-dark", p, s.dark, t(lang, Key::SettingsDark))
                                        .when(interactive, |d| {
                                            d.on_click(cx.listener(|this, _, window, cx| {
                                                this.settings.dark = true;
                                                this.apply_and_save_settings(window, cx);
                                            }))
                                        }),
                                ),
                        ),
                        setting_row(
                            p,
                            t(lang, Key::SettingsGlass),
                            Some(t(lang, Key::SettingsGlassDesc)),
                            seg_track(p)
                                .child(
                                    seg_item(
                                        "st-glass-off",
                                        p,
                                        !s.glass_enabled,
                                        t(lang, Key::SettingsOff),
                                    )
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.glass_enabled = false;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                                )
                                .child(
                                    seg_item(
                                        "st-glass-on",
                                        p,
                                        s.glass_enabled,
                                        t(lang, Key::SettingsOn),
                                    )
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.glass_enabled = true;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                                ),
                        ),
                        setting_row(
                            p,
                            t(lang, Key::SettingsTextRendering),
                            None,
                            seg_track(p)
                                .child(
                                    seg_item(
                                        "st-gray",
                                        p,
                                        s.text_rendering == TextRendering::Grayscale,
                                        t(lang, Key::SettingsGrayscale),
                                    )
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.text_rendering = TextRendering::Grayscale;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                                )
                                .child(
                                    seg_item(
                                        "st-subp",
                                        p,
                                        s.text_rendering == TextRendering::Subpixel,
                                        t(lang, Key::SettingsSubpixel),
                                    )
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.text_rendering = TextRendering::Subpixel;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                                ),
                        ),
                        setting_row(
                            p,
                            t(lang, Key::SettingsMotion),
                            None,
                            seg_track(p)
                                .child(
                                    seg_item(
                                        "st-m-sys",
                                        p,
                                        s.motion_mode == MotionMode::System,
                                        t(lang, Key::SettingsMotionSystem),
                                    )
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.motion_mode = MotionMode::System;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                                )
                                .child(
                                    seg_item(
                                        "st-m-allow",
                                        p,
                                        s.motion_mode == MotionMode::Allow,
                                        t(lang, Key::SettingsMotionAllow),
                                    )
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.motion_mode = MotionMode::Allow;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                                )
                                .child(
                                    seg_item(
                                        "st-m-red",
                                        p,
                                        s.motion_mode == MotionMode::Reduce,
                                        t(lang, Key::SettingsMotionReduce),
                                    )
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.motion_mode = MotionMode::Reduce;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                                ),
                        ),
                    ],
                );

            let appearance_page = div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(14.))
                .child(theme_grid)
                .child(appearance_rows);
            (
                Key::SettingsTabAppearance,
                Key::SettingsTabAppearanceDesc,
                appearance_page,
            )
        }
        SettingsTab::Typography => {
            let typography_page = card_with_rows(
                p,
                vec![
                    setting_row(
                        p,
                        t(lang, Key::SettingsReadingFontSize),
                        None,
                        stepper(
                            "read-fs",
                            p,
                            mono_font.clone(),
                            format!("{:.0} px", s.reading_font_size),
                            interactive,
                            cx.listener(|this, _, window, cx| {
                                this.settings.reading_font_size =
                                    (this.settings.reading_font_size - 1.0).clamp(12.0, 24.0);
                                this.apply_and_save_settings(window, cx);
                            }),
                            cx.listener(|this, _, window, cx| {
                                this.settings.reading_font_size =
                                    (this.settings.reading_font_size + 1.0).clamp(12.0, 24.0);
                                this.apply_and_save_settings(window, cx);
                            }),
                        ),
                    ),
                    setting_row(
                        p,
                        t(lang, Key::SettingsEditorFontSize),
                        None,
                        stepper(
                            "edit-fs",
                            p,
                            mono_font.clone(),
                            format!("{:.1} px", s.editor_font_size),
                            interactive,
                            cx.listener(|this, _, window, cx| {
                                this.settings.editor_font_size =
                                    (this.settings.editor_font_size - 0.5).clamp(11.0, 26.0);
                                this.apply_and_save_settings(window, cx);
                            }),
                            cx.listener(|this, _, window, cx| {
                                this.settings.editor_font_size =
                                    (this.settings.editor_font_size + 0.5).clamp(11.0, 26.0);
                                this.apply_and_save_settings(window, cx);
                            }),
                        ),
                    ),
                    setting_row(
                        p,
                        t(lang, Key::SettingsReadingWidth),
                        None,
                        stepper(
                            "read-w",
                            p,
                            mono_font.clone(),
                            format!("{:.0} px", s.reading_max_width),
                            interactive,
                            cx.listener(|this, _, window, cx| {
                                this.settings.reading_max_width =
                                    (this.settings.reading_max_width - 40.0).clamp(580.0, 1200.0);
                                this.apply_and_save_settings(window, cx);
                            }),
                            cx.listener(|this, _, window, cx| {
                                this.settings.reading_max_width =
                                    (this.settings.reading_max_width + 40.0).clamp(580.0, 1200.0);
                                this.apply_and_save_settings(window, cx);
                            }),
                        ),
                    ),
                    setting_row(
                        p,
                        t(lang, Key::SettingsDefaultMdMode),
                        None,
                        seg_track(p)
                            .child(
                                seg_item(
                                    "st-md-live",
                                    p,
                                    s.default_md_mode == ViewMode::Live,
                                    t(lang, Key::ModeLive),
                                )
                                .when(interactive, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.default_md_mode = ViewMode::Live;
                                        this.apply_and_save_settings(window, cx);
                                    }))
                                }),
                            )
                            .child(
                                seg_item(
                                    "st-md-split",
                                    p,
                                    s.default_md_mode == ViewMode::Split,
                                    t(lang, Key::ModeSplit),
                                )
                                .when(interactive, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.default_md_mode = ViewMode::Split;
                                        this.apply_and_save_settings(window, cx);
                                    }))
                                }),
                            )
                            .child(
                                seg_item(
                                    "st-md-read",
                                    p,
                                    s.default_md_mode == ViewMode::Read,
                                    t(lang, Key::ModeRead),
                                )
                                .when(interactive, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.default_md_mode = ViewMode::Read;
                                        this.apply_and_save_settings(window, cx);
                                    }))
                                }),
                            )
                            .child(
                                seg_item(
                                    "st-md-src",
                                    p,
                                    s.default_md_mode == ViewMode::Source,
                                    t(lang, Key::ModeSource),
                                )
                                .when(interactive, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.default_md_mode = ViewMode::Source;
                                        this.apply_and_save_settings(window, cx);
                                    }))
                                }),
                            ),
                    ),
                    setting_row(
                        p,
                        t(lang, Key::SettingsWordWrap),
                        None,
                        seg_track(p)
                            .child(
                                seg_item("st-wrap-off", p, !s.word_wrap, t(lang, Key::SettingsOff))
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.word_wrap = false;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                            )
                            .child(
                                seg_item("st-wrap-on", p, s.word_wrap, t(lang, Key::SettingsOn))
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.settings.word_wrap = true;
                                            this.apply_and_save_settings(window, cx);
                                        }))
                                    }),
                            ),
                    ),
                    setting_row(
                        p,
                        t(lang, Key::SettingsLineNumbers),
                        None,
                        seg_track(p)
                            .child(
                                seg_item(
                                    "st-lineno-off",
                                    p,
                                    !s.show_line_numbers,
                                    t(lang, Key::SettingsOff),
                                )
                                .when(interactive, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.show_line_numbers = false;
                                        this.apply_and_save_settings(window, cx);
                                    }))
                                }),
                            )
                            .child(
                                seg_item(
                                    "st-lineno-on",
                                    p,
                                    s.show_line_numbers,
                                    t(lang, Key::SettingsOn),
                                )
                                .when(interactive, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.show_line_numbers = true;
                                        this.apply_and_save_settings(window, cx);
                                    }))
                                }),
                            ),
                    ),
                ],
            );
            (
                Key::SettingsTabTypography,
                Key::SettingsTabTypographyDesc,
                typography_page,
            )
        }
        SettingsTab::Shortcuts => {
            let mut rows: Vec<Div> = Vec::with_capacity(SHORTCUTS.len());
            for (idx, def) in SHORTCUTS.iter().enumerate() {
                let Some(input) = view.settings_ui.inputs.get(def.code).cloned() else {
                    continue;
                };
                let code = def.code;
                let action_id = def.id;
                let action_label = def.label;
                let overridden = s.shortcuts.contains_key(code);
                let row = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap()
                            .text_size(px(TEXT_XS))
                            .line_height(px(LINE_XS))
                            .font_weight(WEIGHT_UI_LABEL)
                            .text_color(p.text)
                            .child(t(lang, def.label)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .when(overridden, |d| {
                                d.child(
                                    Button::new(("st-sh-reset", idx))
                                        .ghost()
                                        .xsmall()
                                        .disabled(!interactive)
                                        .label(t(lang, Key::SettingsResetOne))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.reset_shortcut(code, window, cx);
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .w(px(164.))
                                    .font_family(mono_font.clone())
                                    .capture_key_down(cx.listener(
                                        move |this, ev: &KeyDownEvent, window, cx| {
                                            if !interactive || ev.prefer_character_input {
                                                return;
                                            }
                                            let m = ev.keystroke.modifiers;
                                            let composing = this
                                                .settings_ui
                                                .inputs
                                                .get(code)
                                                .is_some_and(|st| st.read(cx).is_composing());
                                            if !composing
                                                && ev.keystroke.key.eq_ignore_ascii_case("escape")
                                                && !m.control
                                                && !m.platform
                                                && !m.alt
                                                && !m.shift
                                            {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                                if let Some(input) =
                                                    this.settings_ui.inputs.get(code).cloned()
                                                {
                                                    let current = effective(
                                                        &this.settings.shortcuts,
                                                        action_id,
                                                    );
                                                    input.update(cx, |st, cx| {
                                                        st.set_value(current, window, cx)
                                                    });
                                                }
                                                this.focus_handle.focus(window, cx);
                                                cx.notify();
                                                return;
                                            }
                                            let is_fn_key =
                                                Chord::new(false, false, false, &ev.keystroke.key)
                                                    .recorded()
                                                    .is_some();
                                            if m.control || m.platform || m.alt || is_fn_key {
                                                let chord = Chord::new(
                                                    m.control || m.platform,
                                                    m.shift,
                                                    m.alt,
                                                    &ev.keystroke.key,
                                                );
                                                if chord.reserved() {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    let reserved_chord =
                                                        chord.recorded().unwrap_or_else(|| {
                                                            ev.keystroke.key.clone()
                                                        });
                                                    this.settings_ui.error =
                                                        Some(shortcut_error_text(
                                                            this.locale(),
                                                            ShortcutError::Reserved {
                                                                action: action_label,
                                                                chord: reserved_chord,
                                                            },
                                                        ));
                                                    cx.notify();
                                                    return;
                                                }
                                                window.prevent_default();
                                                cx.stop_propagation();
                                                if let Some(recorded) = chord.recorded() {
                                                    this.record_shortcut(
                                                        code, recorded, window, cx,
                                                    );
                                                }
                                            }
                                        },
                                    ))
                                    .child(Input::new(&input).small()),
                            ),
                    );
                rows.push(row);
            }

            let shortcuts_page = div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(12.))
                .child(card_with_rows(p, rows))
                .child(
                    div().flex().justify_end().w_full().child(
                        Button::new("st-shortcuts-restore")
                            .ghost()
                            .small()
                            .disabled(!interactive)
                            .label(t(lang, Key::SettingsRestoreDefaults))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.restore_default_shortcuts(window, cx);
                            })),
                    ),
                );
            (
                Key::SettingsTabShortcuts,
                Key::ShortcutCaptureHint,
                shortcuts_page,
            )
        }
        SettingsTab::General => {
            let lang_card = card_with_rows(
                p,
                vec![setting_row(
                    p,
                    t(lang, Key::SettingsLanguage),
                    None,
                    seg_track(p)
                        .child(
                            seg_item("st-lang-zh", p, lang == Locale::ZhCn, "简体中文").when(
                                interactive,
                                |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.locale = "zh-CN".into();
                                        this.apply_and_save_settings(window, cx);
                                    }))
                                },
                            ),
                        )
                        .child(
                            seg_item("st-lang-en", p, lang == Locale::EnUs, "English").when(
                                interactive,
                                |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.locale = "en-US".into();
                                        this.apply_and_save_settings(window, cx);
                                    }))
                                },
                            ),
                        ),
                )],
            );

            let upd = update_settings_presentation(lang, &view.update_state);
            let status_color = if upd.is_error {
                p.danger
            } else if upd.action_primary {
                p.accent
            } else {
                p.muted
            };
            let action_btn = {
                let btn = Button::new("st-update-action")
                    .small()
                    .disabled(!interactive || upd.busy)
                    .label(upd.action_label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.trigger_update_action(window, cx);
                    }));
                if upd.action_primary {
                    btn.primary()
                } else {
                    btn.ghost()
                }
            };

            let update_status_row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(TEXT_XS))
                                        .line_height(px(LINE_XS))
                                        .font_weight(WEIGHT_UI_LABEL)
                                        .text_color(p.text)
                                        .child(t(lang, Key::SettingsUpdateSection)),
                                )
                                .child(
                                    div()
                                        .font_family(mono_font.clone())
                                        .text_size(px(TEXT_2XS))
                                        .line_height(px(LINE_2XS))
                                        .text_color(p.muted)
                                        .child(format!(
                                            "{} v{CURRENT_VERSION}",
                                            t(lang, Key::SettingsUpdateCurrentVersion)
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(TEXT_2XS))
                                .line_height(px(LINE_2XS))
                                .text_color(status_color)
                                .child(upd.status),
                        ),
                )
                .child(div().flex_none().child(action_btn));

            let auto_check_row = setting_row(
                p,
                t(lang, Key::SettingsUpdateAutoCheck),
                Some(t(lang, Key::SettingsUpdateAutoCheckDesc)),
                seg_track(p)
                    .child(
                        seg_item(
                            "st-auto-update-off",
                            p,
                            !s.auto_check_updates,
                            t(lang, Key::SettingsOff),
                        )
                        .when(interactive, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_auto_check_updates(false, window, cx);
                            }))
                        }),
                    )
                    .child(
                        seg_item(
                            "st-auto-update-on",
                            p,
                            s.auto_check_updates,
                            t(lang, Key::SettingsOn),
                        )
                        .when(interactive, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_auto_check_updates(true, window, cx);
                            }))
                        }),
                    ),
            );

            let update_card = card_with_rows(p, vec![update_status_row, auto_check_row]);

            let shell_on = view.shell_integration_enabled();
            let shell_card =
                settings_card(p)
                    .child(
                        div()
                            .text_size(px(TEXT_XS))
                            .line_height(px(LINE_XS))
                            .font_weight(WEIGHT_UI_LABEL)
                            .text_color(p.text)
                            .child(t(lang, Key::SettingsShellSection)),
                    )
                    .child(setting_row(
                        p,
                        t(lang, Key::SettingsShellContextMenu),
                        Some(t(lang, Key::SettingsShellContextMenuDesc)),
                        seg_track(p)
                            .child(
                                seg_item("st-shell-off", p, !shell_on, t(lang, Key::SettingsOff))
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_shell_integration(false, cx);
                                        }))
                                    }),
                            )
                            .child(
                                seg_item("st-shell-on", p, shell_on, t(lang, Key::SettingsOn))
                                    .when(interactive, |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_shell_integration(true, cx);
                                        }))
                                    }),
                            ),
                    ))
                    .child(div().flex_none().w_full().h(px(1.)).bg(p.soft))
                    .child(
                        div()
                            .text_size(px(TEXT_2XS))
                            .line_height(px(LINE_2XS + 2.))
                            .text_color(if shell_on { p.accent } else { p.muted })
                            .child(t(
                                lang,
                                if shell_on {
                                    Key::SettingsShellStatusOn
                                } else {
                                    Key::SettingsShellStatusOff
                                },
                            )),
                    );

            let general_page = div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(14.))
                .child(lang_card)
                .child(update_card)
                .child(shell_card);
            (
                Key::SettingsTabGeneral,
                Key::SettingsTabGeneralDesc,
                general_page,
            )
        }
    };

    let content = div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(14.))
        .relative()
        .top(tab_dy)
        .opacity(tab_opacity)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(TEXT_SM))
                        .line_height(px(LINE_SM))
                        .font_weight(WEIGHT_SEMIBOLD)
                        .text_color(p.text)
                        .child(t(lang, tab_label)),
                )
                .child(
                    div()
                        .text_size(px(TEXT_2XS))
                        .line_height(px(LINE_2XS))
                        .text_color(p.muted)
                        .child(t(lang, tab_desc)),
                ),
        )
        .child(page);

    let error_banner = (tab == SettingsTab::Shortcuts)
        .then(|| view.settings_ui.error.clone())
        .flatten()
        .map(|msg| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .w_full()
                .px(px(16.))
                .py(px(8.))
                .bg(p.danger_soft)
                .border_b_1()
                .border_color(alpha(p.danger, 0.45))
                .child(glyph(Ico::CircleAlert, ICON_SM, p.danger))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .text_color(p.text)
                        .child(msg),
                )
        });

    div()
        .id("nib-settings-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(alpha(p.overlay, p.overlay.a * backdrop_opacity))
        .when(interactive, |d| {
            d.occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.settings_open = false;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
        })
        .child(
            surface_card(p, RADIUS_XL)
                .bg(p.raised)
                .flex()
                .flex_col()
                .w(px(740.))
                .max_w(relative(0.92))
                .h(px(540.))
                .max_h(relative(0.88))
                .relative()
                .top(lift)
                .opacity(card_opacity)
                .shadow(p.shadow_elevated())
                .overflow_hidden()
                .when(interactive, |d| {
                    d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                })
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .h(px(46.))
                        .px(px(16.))
                        .border_b_1()
                        .border_color(p.hairline())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(glyph(Ico::Settings, ICON_MD, p.accent))
                                .child(
                                    div()
                                        .text_size(px(TEXT_SM))
                                        .line_height(px(LINE_SM))
                                        .font_weight(WEIGHT_SEMIBOLD)
                                        .text_color(p.text)
                                        .child(t(lang, Key::SettingsTitle)),
                                ),
                        )
                        .child(
                            icon_button(
                                "st-close-x",
                                Ico::X,
                                t(lang, Key::SettingsDismiss),
                                p.muted,
                            )
                            .disabled(!interactive)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_open = false;
                                cx.notify();
                            })),
                        ),
                )
                .when_some(error_banner, |d, banner| d.child(banner))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_none()
                                .w(px(176.))
                                .p(px(10.))
                                .gap(px(4.))
                                .bg(alpha(p.panel, 0.7))
                                .border_r_1()
                                .border_color(p.hairline())
                                .child(nav_item(
                                    "st-nav-app",
                                    SettingsTab::Appearance,
                                    Ico::Palette,
                                    t(lang, Key::SettingsTabAppearance),
                                ))
                                .child(nav_item(
                                    "st-nav-typo",
                                    SettingsTab::Typography,
                                    Ico::BookOpen,
                                    t(lang, Key::SettingsTabTypography),
                                ))
                                .child(nav_item(
                                    "st-nav-shortcuts",
                                    SettingsTab::Shortcuts,
                                    Ico::Keyboard,
                                    t(lang, Key::SettingsTabShortcuts),
                                ))
                                .child(nav_item(
                                    "st-nav-gen",
                                    SettingsTab::General,
                                    Ico::Globe,
                                    t(lang, Key::SettingsTabGeneral),
                                )),
                        )
                        .child(
                            div()
                                .relative()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .id("nib-settings-body")
                                        .size_full()
                                        .track_scroll(&view.settings_ui.scroll)
                                        .overflow_y_scroll()
                                        .px(px(18.))
                                        .pt(px(16.))
                                        .pb(px(18.))
                                        .pr(px(14.))
                                        .child(content),
                                )
                                .child(settings_scrollbar(&view.settings_ui.scroll, p)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_end()
                        .px(px(16.))
                        .py(px(10.))
                        .border_t_1()
                        .border_color(p.hairline())
                        .child(
                            Button::new("st-done-btn")
                                .primary()
                                .small()
                                .disabled(!interactive)
                                .label(t(lang, Key::SettingsClose))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_open = false;
                                    cx.notify();
                                })),
                        ),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
pub fn render_update_confirm_dialog(
    prepared: &PreparedUpdate,
    p: Palette,
    lang: Locale,
    progress: f32,
    interactive: bool,
    _window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Stateful<Div> {
    let ready_line = fill(
        t(lang, Key::UpdateDialogReady),
        &[("version", &prepared.version)],
    );
    let verify_key = if prepared.sha256_verified {
        Key::UpdateDialogShaVerified
    } else {
        Key::UpdateDialogShaUnverified
    };
    let mode_key = if prepared.portable {
        Key::UpdateDialogModePortable
    } else {
        Key::UpdateDialogModeInstaller
    };
    let current_dir_line = if !prepared.portable {
        cached_install_dir().map(|dir| fill(t(lang, Key::UpdateDialogCurrentDir), &[("dir", dir)]))
    } else {
        None
    };
    let (backdrop_opacity, card_opacity, lift) = overlay_motion(progress);

    div()
        .id("nib-update-confirm-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(alpha(p.overlay, p.overlay.a * backdrop_opacity))
        .when(interactive, |d| {
            d.occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.dismiss_update_confirm(cx);
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
        })
        .child(
            surface_card(p, RADIUS_XL)
                .bg(p.raised)
                .flex()
                .flex_col()
                .w(px(430.))
                .max_w(relative(0.92))
                .p(px(18.))
                .gap(px(14.))
                .relative()
                .top(lift)
                .opacity(card_opacity)
                .shadow(p.shadow_elevated())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(glyph(Ico::Download, ICON_MD, p.accent))
                        .child(
                            div()
                                .text_size(px(TEXT_SM))
                                .line_height(px(LINE_SM))
                                .font_weight(WEIGHT_SEMIBOLD)
                                .text_color(p.text)
                                .child(t(lang, Key::UpdateDialogTitle)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(TEXT_XS))
                                .line_height(px(LINE_XS + 2.))
                                .font_weight(WEIGHT_UI_LABEL)
                                .text_color(p.text)
                                .child(ready_line),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(9.))
                                .py(px(6.))
                                .rounded(px(RADIUS_MD))
                                .bg(alpha(
                                    if prepared.sha256_verified {
                                        p.success
                                    } else {
                                        p.warning
                                    },
                                    if p.dark { 0.14 } else { 0.10 },
                                ))
                                .child(glyph(
                                    if prepared.sha256_verified {
                                        Ico::CircleCheck
                                    } else {
                                        Ico::TriangleAlert
                                    },
                                    ICON_SM,
                                    if prepared.sha256_verified {
                                        p.success
                                    } else {
                                        p.warning
                                    },
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(TEXT_2XS))
                                        .line_height(px(LINE_2XS + 2.))
                                        .text_color(p.body)
                                        .child(t(lang, verify_key)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(TEXT_XS))
                                .line_height(px(LINE_XS + 2.))
                                .text_color(p.body)
                                .child(t(lang, mode_key)),
                        )
                        .when_some(current_dir_line, |d, dir_line| {
                            d.child(
                                div()
                                    .min_w_0()
                                    .px(px(9.))
                                    .py(px(6.))
                                    .rounded(px(RADIUS_MD))
                                    .bg(alpha(p.accent, if p.dark { 0.12 } else { 0.08 }))
                                    .text_size(px(TEXT_XS))
                                    .line_height(px(LINE_XS + 2.))
                                    .text_color(p.text)
                                    .truncate()
                                    .child(dir_line),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(TEXT_XS))
                                .line_height(px(LINE_XS + 2.))
                                .text_color(p.muted)
                                .child(t(lang, Key::UpdateDialogPrompt)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            Button::new("update-confirm-later")
                                .ghost()
                                .small()
                                .disabled(!interactive)
                                .label(t(lang, Key::UpdateDialogLater))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dismiss_update_confirm(cx);
                                })),
                        )
                        .child(
                            Button::new("update-confirm-install")
                                .primary()
                                .small()
                                .disabled(!interactive)
                                .label(t(lang, Key::UpdateDialogConfirm))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_install_update(window, cx);
                                })),
                        ),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
pub fn render_unsaved_dialog(
    view: &WorkspaceView,
    tab_id: u64,
    p: Palette,
    lang: Locale,
    progress: f32,
    interactive: bool,
    _window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Stateful<Div> {
    let name = view
        .tabs
        .iter()
        .find(|t| t.id == tab_id)
        .map(|t| t.title.clone())
        .unwrap_or_default();
    let desc = fill(t(lang, Key::UnsavedDesc), &[("name", &name)]);
    let (backdrop_opacity, card_opacity, lift) = overlay_motion(progress);

    div()
        .id("nib-unsaved-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(alpha(p.overlay, p.overlay.a * backdrop_opacity))
        .when(interactive, |d| {
            d.occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
        })
        .child(
            surface_card(p, RADIUS_XL)
                .bg(p.raised)
                .flex()
                .flex_col()
                .w(px(400.))
                .max_w(relative(0.92))
                .p(px(18.))
                .gap(px(14.))
                .relative()
                .top(lift)
                .opacity(card_opacity)
                .shadow(p.shadow_elevated())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(glyph(Ico::TriangleAlert, ICON_MD, p.warning))
                        .child(
                            div()
                                .text_size(px(TEXT_SM))
                                .line_height(px(LINE_SM))
                                .font_weight(WEIGHT_SEMIBOLD)
                                .text_color(p.text)
                                .child(t(lang, Key::UnsavedTitle)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS + 2.))
                        .text_color(p.body)
                        .child(desc),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            Button::new("unsaved-cancel")
                                .ghost()
                                .small()
                                .disabled(!interactive)
                                .label(t(lang, Key::UnsavedCancel))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_pending_close(cx);
                                })),
                        )
                        .child(
                            Button::new("unsaved-discard")
                                .danger()
                                .small()
                                .disabled(!interactive)
                                .label(t(lang, Key::UnsavedDiscard))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.discard_pending_close(tab_id, window, cx);
                                })),
                        )
                        .child(
                            Button::new("unsaved-save")
                                .primary()
                                .small()
                                .disabled(!interactive)
                                .label(t(lang, Key::UnsavedSave))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.save_pending_close(tab_id, window, cx);
                                })),
                        ),
                ),
        )
}

pub fn render_toast(
    view: &WorkspaceView,
    p: Palette,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Option<Div> {
    let presence = motion::presence_fade("nib-toast-presence", view.toast.is_some(), window, cx);
    let last = window.use_keyed_state("nib-toast-last", cx, |_, _| (String::new(), false));
    if let Some((msg, is_error, _)) = view.toast.as_ref()
        && (last.read(cx).0 != *msg || last.read(cx).1 != *is_error)
    {
        last.update(cx, |slot, _| *slot = (msg.clone(), *is_error));
    }
    if !presence.should_render() {
        return None;
    }
    let (msg, is_error) = match view.toast.as_ref() {
        Some((msg, is_error, _)) => (msg.clone(), *is_error),
        None => last.read(cx).clone(),
    };
    if msg.is_empty() {
        return None;
    }
    let progress = presence.progress;
    let tone = if is_error { p.danger } else { p.success };
    Some(
        div()
            .absolute()
            .top(px(48.))
            .right(px(16. + (1.0 - progress) * 12.))
            .opacity(progress)
            .child(
                surface_card(p, RADIUS_MD + 2.)
                    .bg(p.raised)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .border_color(alpha(tone, 0.45))
                    .shadow(p.shadow_pop())
                    .child(glyph(
                        if is_error {
                            Ico::CircleAlert
                        } else {
                            Ico::CircleCheck
                        },
                        14.,
                        tone,
                    ))
                    .child(
                        div()
                            .max_w(px(360.))
                            .text_size(px(TEXT_XS))
                            .line_height(px(LINE_XS))
                            .text_color(p.text)
                            .child(msg),
                    ),
            ),
    )
}

fn setting_row(
    p: Palette,
    title: &'static str,
    desc: Option<&'static str>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w(px(140.))
                .flex_1()
                .child(
                    div()
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .font_weight(WEIGHT_UI_LABEL)
                        .text_color(p.text)
                        .child(title),
                )
                .when_some(desc, |d, text| {
                    d.child(
                        div()
                            .text_size(px(TEXT_2XS))
                            .line_height(px(LINE_2XS))
                            .text_color(p.muted)
                            .child(text),
                    )
                }),
        )
        .child(div().flex_none().child(control))
}

fn stepper(
    id: &'static str,
    p: Palette,
    mono_font: SharedString,
    value: String,
    interactive: bool,
    on_dec: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_inc: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            Button::new((id, 0usize))
                .ghost()
                .xsmall()
                .disabled(!interactive)
                .label("−")
                .on_click(on_dec),
        )
        .child(
            div()
                .min_w(px(58.))
                .text_center()
                .font_family(mono_font)
                .text_size(px(TEXT_XS))
                .line_height(px(LINE_XS))
                .text_color(p.text)
                .whitespace_nowrap()
                .child(value),
        )
        .child(
            Button::new((id, 1usize))
                .ghost()
                .xsmall()
                .disabled(!interactive)
                .label("+")
                .on_click(on_inc),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_modal_uses_localized_glass_segments_and_close_tooltip() {
        let src = include_str!("overlays.rs");
        let hardcoded_on = concat!(".label(if s.glass_enabled { ", "\"ON\"");
        assert!(
            !src.contains(hardcoded_on),
            "glass toggle must use localized segmented control, not hardcoded ON/OFF"
        );
        assert!(src.contains(concat!("st-glass-", "on")));
        assert!(src.contains(concat!("st-glass-", "off")));
        assert!(src.contains(concat!("Key::Settings", "Dismiss")));
    }

    #[test]
    fn theme_cards_only_hover_when_inactive() {
        let src = include_str!("overlays.rs");
        assert!(
            src.contains(concat!(
                ".when(!active, |d| d.hover(move |st| st.bg(p.",
                "hover)))"
            )),
            "active theme card hover must not override selected style"
        );
    }

    #[test]
    fn command_palette_is_fully_removed() {
        let src = include_str!("overlays.rs");
        assert!(!src.contains(concat!("nib-palette-", "backdrop")));
        assert!(!src.contains(concat!("render_command_", "palette")));
    }

    #[test]
    fn theme_cards_use_equal_width_two_by_two_rows() {
        let src = include_str!("overlays.rs");
        let start = src
            .find("let theme_grid =")
            .expect("missing theme_grid section");
        let end = start
            + src[start..]
                .find("let appearance_rows =")
                .expect("missing appearance_rows section");
        let grid = &src[start..end];
        assert!(
            !grid.contains(concat!("flex_", "wrap")),
            "theme cards must not wrap unevenly"
        );
        assert!(src.contains(".flex_1()"));
        assert!(src.contains("Palette::resolve(tid, p.dark, false, false)"));
    }

    #[test]
    fn settings_include_shortcut_editor_page() {
        let src = include_str!("overlays.rs");
        assert!(src.contains(concat!("SettingsTab::", "Shortcuts")));
        assert!(src.contains("SHORTCUTS"));
        assert!(src.contains("capture_key_down"));
        assert!(src.contains("SettingsRestoreDefaults"));
        assert!(src.contains("SettingsResetOne"));
        assert!(src.contains("ShortcutCaptureHint"));
    }
}
