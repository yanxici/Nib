use nib_app_core::ViewMode;
use nib_ui_kit::{
    brand_mark::{BrandVariant, brand_mark},
    i18n::{Key, Locale, t},
    icons::{Ico, glyph},
    motion,
    primitives::{seg_highlight, seg_label, seg_track, top_highlight},
    shortcuts::{ActionId, effective},
    theme::{
        ICON_LG, ICON_XS, LINE_XS, Palette, RADIUS_MD, TAB_H, TAB_MAX_W, TAB_MIN_W, TEXT_SM,
        TEXT_XS, TITLE_BAR_H, TITLEBAR_BTN, WEIGHT_SEMIBOLD, WEIGHT_UI_LABEL, alpha, mix_hsla,
    },
    ui_kit::*,
};

use crate::{context_menu::ContextMenuTarget, doc_tab::TabSpecialState, workspace::WorkspaceView};

/// Left inset applied on non-macOS so the brand aligns with the 48px activity rail's
/// 36px active block at x = 6px without touching the window edge. macOS keeps the
/// system traffic-light inset from `TitleBar`.
#[cfg(not(target_os = "macos"))]
pub(crate) const TITLE_BAR_LEFT_INSET: f32 = 6.0;

fn controls() -> Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
}

fn title_btn(id: &'static str, ico: Ico, tip: impl Into<SharedString>, color: Hsla) -> Button {
    let tip = tip.into();
    Button::new(id)
        .ghost()
        .size(px(TITLEBAR_BTN))
        .p_0()
        .child(glyph(ico, ICON_LG, color))
        .accessibility_label(tip.clone())
        .tooltip(tip)
}

fn shortcut_tip(
    lang: Locale,
    label: Key,
    overrides: &std::collections::BTreeMap<String, String>,
    id: ActionId,
) -> String {
    format!("{}  {}", t(lang, label), effective(overrides, id))
}

fn tab_scrollbar(scroll: &ScrollHandle, p: Palette) -> Scrollbar {
    let thumb_idle = alpha(p.muted, if p.dark { 0.50 } else { 0.44 });
    let thumb_hover = alpha(p.text, if p.dark { 0.62 } else { 0.52 });
    let thumb_active = alpha(p.accent, 0.85);
    let track_hover = alpha(p.border, if p.dark { 0.36 } else { 0.42 });
    let track_active = alpha(p.border, if p.dark { 0.46 } else { 0.52 });
    // Title bar is 38px and tab chips are 28px centered (y = 5..33). Keep the
    // track in the bottom 5px band and the resting thumb 3px tall so it stays
    // visible while overflowing without overlapping tab labels.
    Scrollbar::horizontal(scroll)
        .id("tb-tabs-scrollbar")
        .mode(ScrollbarMode::Always)
        .styles(move |s| {
            s.track(|t| t.bg(transparent_black()).width(px(5.)))
                .track_hover(move |t| t.bg(track_hover).width(px(5.)))
                .track_active(move |t| t.bg(track_active).width(px(5.)))
                .thumb(move |t| {
                    t.bg(thumb_idle)
                        .width(px(3.))
                        .inset(px(1.))
                        .radius(px(999.))
                        .min_length(px(36.))
                })
                .thumb_hover(move |t| {
                    t.bg(thumb_hover)
                        .width(px(4.))
                        .inset(px(1.))
                        .radius(px(999.))
                        .min_length(px(36.))
                })
                .thumb_active(move |t| {
                    t.bg(thumb_active)
                        .width(px(4.))
                        .inset(px(1.))
                        .radius(px(999.))
                        .min_length(px(36.))
                })
        })
}

fn build_title_bar() -> TitleBar {
    let bar = TitleBar::new();
    #[cfg(not(target_os = "macos"))]
    let bar = bar.pl(px(TITLE_BAR_LEFT_INSET));
    bar
}

#[allow(deprecated)]
pub fn render_title_bar(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> impl IntoElement {
    let active_tab_id = view.active_tab().map(|t| t.id);
    let active_is_md = view.active_tab().is_some_and(|t| t.is_markdown());
    let active_mode = view.active_tab().map(|t| t.view_mode);
    let active_dirty = view.active_tab().is_some_and(|t| t.dirty);
    let active_can_save = view.active_tab().is_some_and(|t| !t.is_read_only_surface());
    let has_doc = view.active_tab().is_some();
    let shortcuts = &view.settings.shortcuts;

    // Brand mark, app name and separator: never shrink or truncate.
    let brand = controls()
        .gap(px(7.))
        .child(
            div()
                .id("nib-brand-home")
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(4.))
                .py(px(2.))
                .rounded(px(RADIUS_MD))
                .cursor_pointer()
                .hover(move |s| s.bg(alpha(p.hover, 0.72)))
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(tab) = this.active_tab_mut() {
                        tab.commit_active_block(window, cx);
                    }
                    this.active_tab = None;
                    cx.notify();
                }))
                .child(brand_mark(p, 20., BrandVariant::Subtle))
                .child(
                    div()
                        .text_size(px(TEXT_SM))
                        .line_height(px(20.))
                        .font_weight(WEIGHT_SEMIBOLD)
                        .text_color(p.text)
                        .whitespace_nowrap()
                        .child(t(lang, Key::AppName)),
                ),
        )
        .child(div().flex_none().w(px(1.)).h(px(14.)).bg(p.hairline()));

    // Tab strip + bottom horizontal scrollbar. Omit the strip entirely when
    // there are no tabs: an empty `overflow_x_scroll` div with horizontal
    // padding triggers GPUI's padding double-count and paints a stray
    // scrollbar dot on Welcome.
    let strip = (!view.tabs.is_empty()).then(|| {
        let mut tab_strip = div()
            .id("nib-tab-strip")
            .track_scroll(&view.tab_scroll)
            .flex_initial()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(2.))
            .overflow_x_scroll()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_context_menu(ContextMenuTarget::TabBar, ev.position, window, cx);
                }),
            );

        let middle_down_tab = window.use_keyed_state("nib-tab-middle-down", cx, |_, _| None::<u64>);
        for tab in view.tabs.iter() {
            let is_active = Some(tab.id) == active_tab_id;
            let tab_id = tab.id;
            let middle_down_for_down = middle_down_tab.clone();
            let middle_down_for_up = middle_down_tab.clone();
            let selection = motion::transition_f32(
                ElementId::from(("nib-tab-selection", tab_id)),
                if is_active { 1. } else { 0. },
                motion::transition_fast(),
                window,
                cx,
            );
            let is_loading = tab.is_loading();
            let is_streaming = tab.is_streaming();
            let is_extracted = tab.is_extracted_text();
            let loading_frac = match &tab.special_state {
                TabSpecialState::Loading { progress, .. } => Some(progress.fraction()),
                _ => tab.stream.as_ref().filter(|s| s.active).map(|s| {
                    if s.total_bytes > 0 {
                        (s.received_bytes as f64 / s.total_bytes as f64).clamp(0.0, 1.0) as f32
                    } else {
                        0.0
                    }
                }),
            };
            let reduce_motion = cx.reduce_motion();
            let status_dot_tone = if is_loading
                || is_streaming
                || tab.is_large_read_only()
                || tab.is_hex_inspect()
                || (is_extracted && !tab.dirty)
            {
                Some(p.info)
            } else if tab.is_unsupported() || tab.dirty {
                Some(p.warning)
            } else {
                None
            };
            let ico_color = mix_hsla(p.muted, p.accent, selection);
            let tab_icon: AnyElement = if is_loading || is_streaming {
                if reduce_motion {
                    glyph(Ico::LoaderCircle, ICON_XS, ico_color).into_any_element()
                } else {
                    component::spinner::Spinner::new()
                        .small()
                        .color(ico_color)
                        .into_any_element()
                }
            } else {
                let ico = if tab.is_unsupported() {
                    Ico::FileExclamationPoint
                } else if tab.is_hex_inspect() {
                    Ico::Binary
                } else if tab.is_large_read_only() {
                    Ico::Scroll
                } else if is_extracted {
                    Ico::FileText
                } else if tab.is_markdown() {
                    Ico::BookOpen
                } else {
                    Ico::FileCode
                };
                glyph(ico, ICON_XS, ico_color).into_any_element()
            };
            let close_tip: SharedString = t(lang, Key::TipCloseTab).into();
            let show_tooltips = view.context_menu.is_none();
            let tip: SharedString = tab
                .path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| tab.title.clone())
                .into();
            let menu_path = tab.path.clone();

            let chip = div()
                .id(("nib-tab", tab_id))
                .group("tab")
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(TAB_H))
                .min_w(px(TAB_MIN_W))
                .max_w(px(TAB_MAX_W))
                .px(px(8.))
                .rounded(px(RADIUS_MD))
                .cursor_pointer()
                .text_size(px(TEXT_XS))
                .line_height(px(LINE_XS))
                .font_weight(if is_active {
                    WEIGHT_UI_LABEL
                } else {
                    FontWeight::NORMAL
                })
                .text_color(mix_hsla(p.muted, p.text, selection))
                .border_1()
                .border_color(alpha(p.border, 0.85 * selection))
                .bg(alpha(p.surface, selection))
                .when(is_active, |d| d.shadow(p.shadow_card()))
                .when(!is_active, |d| {
                    d.hover(move |s| s.bg(alpha(p.hover, 0.72)).text_color(p.body))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(i) = this.tabs.iter().position(|t| t.id == tab_id) {
                        this.select_tab(i, window, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.open_context_menu(
                            ContextMenuTarget::Tab {
                                tab_id,
                                path: menu_path.clone(),
                            },
                            ev.position,
                            window,
                            cx,
                        );
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |_, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        middle_down_for_down.update(cx, |slot, _| *slot = Some(tab_id));
                    }),
                )
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| {
                        let started = middle_down_for_up.update(cx, |slot, _| slot.take());
                        if started == Some(tab_id)
                            && let Some(i) = this.tabs.iter().position(|t| t.id == tab_id)
                        {
                            this.request_close_tab(i, window, cx);
                        }
                    }),
                )
                .when(show_tooltips, |d| {
                    d.tooltip(move |window, cx| {
                        nib_ui_kit::ui_kit::gpui_component::tooltip::Tooltip::new(tip.clone())
                            .build(window, cx)
                    })
                })
                .when(selection > 0., |d| {
                    let height = 14. * selection;
                    d.child(
                        div()
                            .absolute()
                            .left(px(2.))
                            .top(px((TAB_H - 2. - height) / 2.))
                            .w(px(2.))
                            .h(px(height))
                            .rounded_full()
                            .bg(alpha(p.brand, selection)),
                    )
                })
                .when_some(loading_frac, |d, frac| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(6.))
                            .right(px(6.))
                            .bottom(px(1.))
                            .h(px(2.))
                            .rounded_full()
                            .bg(alpha(p.accent, 0.18))
                            .child(div().h_full().w(relative(frac)).rounded_full().bg(p.accent)),
                    )
                })
                .when_some(status_dot_tone, |d, tone| {
                    d.child(div().flex_none().size(px(6.)).rounded_full().bg(tone))
                })
                .child(tab_icon)
                .child(div().min_w_0().flex_1().truncate().child(tab.title.clone()))
                .child(
                    div()
                        .id(("nib-tab-close", tab_id))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(20.))
                        .rounded(px(4.))
                        .when(!is_active, |d| {
                            d.opacity(0.).group_hover("tab", |s| s.opacity(1.))
                        })
                        .hover(move |s| s.bg(p.hover))
                        .when(show_tooltips, |d| {
                            d.tooltip(move |window, cx| {
                                nib_ui_kit::ui_kit::gpui_component::tooltip::Tooltip::new(
                                    close_tip.clone(),
                                )
                                .build(window, cx)
                            })
                        })
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(i) = this.tabs.iter().position(|t| t.id == tab_id) {
                                this.request_close_tab(i, window, cx);
                            }
                        }))
                        .child(glyph(Ico::X, 11.5, p.muted)),
                );

            tab_strip = tab_strip.child(chip);
        }

        // Keep the scrollbar inside an `occlude()`d wrapper matching the
        // strip's width so dragging the thumb never triggers window dragging.
        div()
            .relative()
            .flex_initial()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .occlude()
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let delta = ev.delta.pixel_delta(px(40.));
                let dx = f32::from(delta.x);
                let dy = f32::from(delta.y);
                let max_x = f32::from(this.tab_scroll.max_offset().x);
                if dx.abs() < 0.01 && dy.abs() > 0.01 && max_x > 0.0 {
                    let cur = this.tab_scroll.offset();
                    let next_x = (f32::from(cur.x) + dy).clamp(-max_x, 0.0);
                    this.tab_scroll.set_offset(point(px(next_x), cur.y));
                    cx.stop_propagation();
                }
            }))
            .child(tab_strip)
            .child(tab_scrollbar(&view.tab_scroll, p))
    });

    // New / open tools: fixed, never compressed.
    let tools = controls()
        .gap(px(2.))
        .child(
            title_btn(
                "tb-new",
                Ico::Plus,
                shortcut_tip(lang, Key::TipNewDoc, shortcuts, ActionId::NewDoc),
                p.muted,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.new_document(window, cx);
            })),
        )
        .child(
            title_btn(
                "tb-open",
                Ico::FolderOpen,
                shortcut_tip(lang, Key::TipOpenFile, shortcuts, ActionId::OpenFile),
                p.muted,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.prompt_open_file(window, cx);
            })),
        );

    let lead = div()
        .flex_1()
        .flex_basis(px(0.))
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .gap(px(4.))
        .overflow_hidden()
        .child(brand)
        .children(strip)
        .child(tools)
        .child(div().flex_1().min_w(px(8.)).h_full().on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                this.open_context_menu(ContextMenuTarget::TabBar, ev.position, window, cx);
            }),
        ));

    let mode_switcher = active_is_md.then(|| {
        let choices = [
            (ViewMode::Live, "mode-live", Key::ModeLive),
            (ViewMode::Split, "mode-split", Key::ModeSplit),
            (ViewMode::Read, "mode-read", Key::ModeRead),
            (ViewMode::Source, "mode-source", Key::ModeSource),
        ];
        let selected = choices
            .iter()
            .position(|(mode, _, _)| Some(*mode) == active_mode)
            .unwrap_or(0);
        let width = if lang == Locale::EnUs { 64. } else { 48. };
        let gap = 2.;
        let x = motion::slide_px(
            "nib-mode-indicator",
            selected as f32 * (width + gap),
            motion::SPRING_INDICATOR,
            true,
            window,
            cx,
        );
        let track = div()
            .relative()
            .flex()
            .gap(px(gap))
            .child(
                seg_highlight(div(), p)
                    .absolute()
                    .left(x)
                    .top_0()
                    .bottom_0()
                    .w(px(width)),
            )
            .children(choices.into_iter().map(|(mode, id, key)| {
                let tip: SharedString = t(lang, key).into();
                seg_label(id, p, Some(mode) == active_mode, t(lang, key))
                    .w(px(width))
                    .px_0()
                    .tooltip(move |window, cx| {
                        nib_ui_kit::ui_kit::gpui_component::tooltip::Tooltip::new(tip.clone())
                            .build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_active_view_mode(mode, window, cx);
                    }))
            }));
        controls().mr(px(6.)).child(seg_track(p).child(track))
    });

    let right_cluster = div()
        .flex()
        .items_center()
        .flex_none()
        .gap(px(2.))
        .pr(px(6.))
        .when_some(mode_switcher, |d, sw| d.child(sw))
        .when(has_doc, |d| {
            d.child(
                controls().child(
                    title_btn(
                        "tb-save",
                        Ico::Save,
                        shortcut_tip(lang, Key::TipSave, shortcuts, ActionId::Save),
                        if active_dirty && active_can_save {
                            p.accent
                        } else {
                            p.muted
                        },
                    )
                    .disabled(!active_can_save)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_active_document(false, window, cx);
                    })),
                ),
            )
            .when(active_is_md, |d| {
                d.child(
                    controls().child(
                        title_btn(
                            "tb-export",
                            Ico::Download,
                            shortcut_tip(lang, Key::TipExportHtml, shortcuts, ActionId::ExportHtml),
                            p.muted,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.export_active_html(window, cx);
                        })),
                    ),
                )
            })
        })
        .child(
            controls().child(
                title_btn(
                    "tb-theme",
                    if p.dark { Ico::Sun } else { Ico::Moon },
                    shortcut_tip(lang, Key::TipToggleTheme, shortcuts, ActionId::ToggleTheme),
                    p.muted,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_dark_mode(window, cx);
                })),
            ),
        )
        .child(
            controls().child(
                title_btn(
                    "tb-focus",
                    if view.focus_mode {
                        Ico::Minimize2
                    } else {
                        Ico::Maximize2
                    },
                    shortcut_tip(lang, Key::TipFocusMode, shortcuts, ActionId::ToggleFocus),
                    if view.focus_mode { p.accent } else { p.muted },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.focus_mode = !this.focus_mode;
                    cx.notify();
                })),
            ),
        )
        .child(
            div()
                .flex_none()
                .w(px(1.))
                .h(px(14.))
                .mx(px(4.))
                .bg(p.hairline()),
        );

    div()
        .relative()
        .flex_none()
        .w_full()
        .h(px(TITLE_BAR_H))
        .bg(p.glass_chrome)
        .border_b_1()
        .border_color(if p.glass {
            p.glass_edge
        } else {
            alpha(p.border, 0.72)
        })
        .when(p.glass, |d| d.child(top_highlight(p)))
        .child(
            build_title_bar()
                .w_full()
                .h(px(TITLE_BAR_H))
                .bg(transparent_black())
                .border_b_0()
                .child(lead)
                .child(right_cluster),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn title_bar_has_no_inline_glass_button() {
        let src = include_str!("title_bar.rs");
        let forbidden = concat!("tb-", "glass");
        assert!(
            !src.contains(forbidden),
            "liquid glass toggle must stay in settings and command palette only"
        );
    }

    #[test]
    fn title_bar_has_no_command_palette_button() {
        let src = include_str!("title_bar.rs");
        let forbidden = concat!("tb-", "palette");
        assert!(
            !src.contains(forbidden),
            "command palette entry was removed from the title bar"
        );
    }

    #[test]
    fn left_cluster_does_not_double_titlebar_padding() {
        let src = include_str!("title_bar.rs");
        let doubled = concat!(".pl(px(12.", "))");
        assert!(
            !src.contains(doubled),
            "left cluster must not add its own 12px padding on top of TitleBar's inset"
        );
    }

    #[test]
    fn lead_uses_zero_flex_basis_and_hidden_overflow() {
        let src = include_str!("title_bar.rs");
        assert!(
            src.contains(".flex_basis(px(0.))"),
            "lead must use a definite zero flex basis so tabs cannot push right controls off-screen"
        );
        assert!(
            src.contains(".overflow_hidden()"),
            "lead must clip overflowing tabs instead of truncating the brand"
        );
    }

    #[test]
    fn title_bar_has_horizontal_scrollbar_and_wheel_scroll() {
        let src = include_str!("title_bar.rs");
        assert!(src.contains(concat!("tb-tabs-", "scrollbar")));
        assert!(src.contains("on_scroll_wheel"));
        assert!(src.contains("set_offset"));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn non_macos_title_bar_aligns_brand_to_activity_rail() {
        use nib_ui_kit::ui_kit::gpui::{AbsoluteLength, DefiniteLength};
        use nib_ui_kit::ui_kit::{Styled, px};

        assert_eq!(super::TITLE_BAR_LEFT_INSET, 6.0);
        let mut bar = super::build_title_bar();
        let style = bar.style();
        assert_eq!(
            style.padding.left,
            Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(px(6.0)))),
            "build_title_bar must apply .pl(px(TITLE_BAR_LEFT_INSET)) on non-macOS"
        );
    }
}
