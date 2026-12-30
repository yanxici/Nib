use nib_app_core::ViewMode;
use nib_ui_kit::{
    i18n::{Key, Locale, fill, t},
    icons::{Ico, glyph},
    theme::{
        FONT_MONO, ICON_2XS, LINE_2XS, Palette, RADIUS_SM, STATUS_BAR_H, TEXT_2XS, TEXT_3XS,
        WEIGHT_UI_LABEL, alpha,
    },
    ui_kit::*,
};

use crate::{
    doc_tab::TabSpecialState,
    updater_ui::{UpdateState, update_badge_text},
    workspace::{StatusPicker, WorkspaceView},
};

pub fn render_status_picker(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Option<AnyElement> {
    let picker = view.status_picker?;
    let (title, position) = match picker {
        StatusPicker::Encoding(pos) => (t(lang, Key::EncodingMenuTitle), pos),
        StatusPicker::LineEnding(pos) => (t(lang, Key::LineEndingMenuTitle), pos),
    };
    let current_encoding = view.active_tab().map(|t| t.encoding);
    let current_ending = view.active_tab().map(|t| t.line_ending);

    let mut card = div()
        .id("nib-status-picker-menu")
        .flex()
        .flex_col()
        .min_w(px(168.))
        .p(px(5.))
        .gap(px(2.))
        .rounded(px(RADIUS_SM + 2.))
        .bg(p.surface)
        .border_1()
        .border_color(p.hairline())
        .shadow(p.shadow_pop())
        .occlude()
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.status_picker = None;
            cx.notify();
        }))
        .child(
            div()
                .px(px(8.))
                .py(px(4.))
                .text_size(px(TEXT_3XS))
                .line_height(px(LINE_2XS))
                .text_color(p.muted)
                .child(title),
        );

    match picker {
        StatusPicker::Encoding(_) => {
            for enc in nib_app_core::Encoding::PICKER_ALL {
                let active = current_encoding == Some(enc);
                card = card.child(
                    div()
                        .id(("status-encoding-opt", enc as usize))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .h(px(26.))
                        .px(px(8.))
                        .rounded(px(RADIUS_SM))
                        .cursor_pointer()
                        .bg(if active {
                            alpha(p.accent, if p.dark { 0.16 } else { 0.10 })
                        } else {
                            transparent_black()
                        })
                        .hover(move |st| st.bg(alpha(p.accent, 0.14)))
                        .font_family(FONT_MONO)
                        .text_size(px(TEXT_2XS))
                        .text_color(if active { p.accent } else { p.body })
                        .child(enc.label())
                        .child(if active {
                            glyph(Ico::CircleCheck, ICON_2XS, p.accent)
                        } else {
                            glyph(Ico::CircleCheck, ICON_2XS, transparent_black())
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_active_encoding(enc, window, cx);
                        })),
                );
            }
        }
        StatusPicker::LineEnding(_) => {
            for (ending, label) in [
                (nib_app_core::LineEnding::CrLf, "CRLF (Windows)"),
                (nib_app_core::LineEnding::Lf, "LF (Unix / Linux)"),
            ] {
                let active = current_ending == Some(ending);
                card = card.child(
                    div()
                        .id(("status-eol-opt", ending as usize))
                        .flex()
                        .items_center()
                        .justify_between()
                        .h(px(26.))
                        .px(px(8.))
                        .rounded(px(RADIUS_SM))
                        .cursor_pointer()
                        .bg(if active {
                            alpha(p.accent, if p.dark { 0.16 } else { 0.10 })
                        } else {
                            transparent_black()
                        })
                        .hover(move |st| st.bg(alpha(p.accent, 0.14)))
                        .font_family(FONT_MONO)
                        .text_size(px(TEXT_2XS))
                        .text_color(if active { p.accent } else { p.body })
                        .child(label)
                        .child(if active {
                            glyph(Ico::CircleCheck, ICON_2XS, p.accent)
                        } else {
                            glyph(Ico::CircleCheck, ICON_2XS, transparent_black())
                        })
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.set_active_line_ending(ending, cx);
                        })),
                );
            }
        }
    }

    // Position menu above the clicked badge and keep it inside the window.
    let above = Point {
        x: position.x,
        y: px((f32::from(position.y) - 30.).max(0.)),
    };
    Some(
        deferred(
            anchored()
                .anchor(gpui::Anchor::BottomLeft)
                .position(above)
                .snap_to_window()
                .child(card),
        )
        .with_priority(4)
        .into_any_element(),
    )
}

pub fn render_status_bar(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let tab = view.active_tab();
    let update_pill = update_badge_text(lang, &view.update_state).map(|label| {
        let downloading = matches!(view.update_state, UpdateState::Downloading { .. });
        let ico = if downloading {
            Ico::LoaderCircle
        } else {
            Ico::Download
        };
        div()
            .id("nib-status-update-pill")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(7.))
            .py(px(1.))
            .rounded(px(RADIUS_SM))
            .bg(alpha(p.accent, if p.dark { 0.18 } else { 0.12 }))
            .border_1()
            .border_color(alpha(p.accent, 0.35))
            .font_family(FONT_MONO)
            .text_size(px(TEXT_3XS))
            .line_height(px(LINE_2XS))
            .font_weight(WEIGHT_UI_LABEL)
            .text_color(p.accent)
            .whitespace_nowrap()
            .when(!downloading, |d| {
                d.cursor_pointer()
                    .hover(move |st| st.bg(alpha(p.accent, if p.dark { 0.28 } else { 0.18 })))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.trigger_update_action(window, cx);
                    }))
            })
            .child(glyph(ico, ICON_2XS, p.accent))
            .child(label)
    });

    let left = if let Some(tab) = tab {
        let (dot_color, status_label) = if tab.saving {
            (p.info, t(lang, Key::SavingDocument))
        } else if tab.is_loading() || tab.is_streaming() {
            (p.info, t(lang, Key::StatusLoading))
        } else if tab.is_unsupported() {
            (p.warning, t(lang, Key::StatusUnsupported))
        } else if tab.is_hex_inspect() {
            (p.info, t(lang, Key::StatusHex))
        } else if tab.is_large_read_only() {
            (p.info, t(lang, Key::StatusReadOnly))
        } else if tab.is_extracted_text() {
            (p.info, t(lang, Key::StatusExtracted))
        } else if tab.dirty {
            (p.warning, t(lang, Key::StatusUnsaved))
        } else {
            (p.success, t(lang, Key::StatusSaved))
        };
        let path_str = tab
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| tab.title.clone());
        let left_ico = if tab.is_loading() || tab.is_streaming() {
            Ico::LoaderCircle
        } else if tab.is_unsupported() {
            Ico::FileExclamationPoint
        } else if tab.is_hex_inspect() {
            Ico::Binary
        } else if tab.is_extracted_text() {
            Ico::FileText
        } else if tab.is_markdown() {
            Ico::BookOpen
        } else {
            Ico::FileText
        };

        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .whitespace_nowrap()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(5.))
                    .px(px(7.))
                    .py(px(1.5))
                    .rounded_full()
                    .bg(alpha(dot_color, if p.dark { 0.14 } else { 0.10 }))
                    .child(div().size(px(6.)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .text_size(px(TEXT_2XS))
                            .line_height(px(LINE_2XS))
                            .font_weight(WEIGHT_UI_LABEL)
                            .text_color(dot_color)
                            .whitespace_nowrap()
                            .child(status_label),
                    ),
            )
            .child(div().w(px(1.)).h(px(10.)).bg(p.hairline()))
            .child(glyph(left_ico, ICON_2XS, p.muted))
            .child(
                div()
                    .min_w_0()
                    .max_w(px(420.))
                    .truncate()
                    .font_family(FONT_MONO)
                    .text_size(px(TEXT_2XS))
                    .line_height(px(LINE_2XS))
                    .text_color(p.muted)
                    .child(path_str),
            )
    } else {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(TEXT_2XS))
            .line_height(px(LINE_2XS))
            .text_color(p.muted)
            .whitespace_nowrap()
            .child(t(lang, Key::StatusNoDoc))
    };

    let right = if let Some(tab) = tab {
        let mode_label = match tab.view_mode {
            ViewMode::Live => t(lang, Key::ModeLive),
            ViewMode::Split => t(lang, Key::ModeSplit),
            ViewMode::Read => t(lang, Key::ModeRead),
            ViewMode::Source => t(lang, Key::ModeSource),
        };
        let words = fill(
            t(lang, Key::StatusWords),
            &[("n", &tab.stats.total_words().to_string())],
        );
        let read_min = fill(
            t(lang, Key::StatusReadMin),
            &[("n", &tab.stats.reading_minutes.to_string())],
        );
        let lines = fill(
            t(lang, Key::StatusLines),
            &[("n", &tab.stats.lines.to_string())],
        );
        let is_plain = matches!(tab.special_state, TabSpecialState::None);
        let special_badge: Option<(String, bool)> = if tab.is_loading() {
            let pct = match &tab.special_state {
                TabSpecialState::Loading { progress, .. } => {
                    format!("{}%", (progress.fraction() * 100.0).round() as i32)
                }
                _ => String::new(),
            };
            Some((format!("{} {}", t(lang, Key::StatusLoading), pct), true))
        } else if tab.is_streaming() {
            let pct = tab
                .stream
                .as_ref()
                .map(|s| {
                    if s.total_bytes > 0 {
                        (s.received_bytes as f64 / s.total_bytes as f64 * 100.0).round() as i32
                    } else {
                        0
                    }
                })
                .unwrap_or(0);
            Some((format!("{} {}%", t(lang, Key::StatusLoading), pct), true))
        } else if tab.is_extracted_text() {
            Some((t(lang, Key::StatusExtracted).to_owned(), true))
        } else if tab.is_unsupported() {
            Some((t(lang, Key::StatusUnsupported).to_owned(), false))
        } else if tab.is_hex_inspect() {
            Some((t(lang, Key::StatusHex).to_owned(), true))
        } else {
            None
        };

        let badge = |text: String, accent: bool| {
            div()
                .flex_none()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(RADIUS_SM - 1.))
                .bg(if accent {
                    alpha(p.accent, if p.dark { 0.16 } else { 0.10 })
                } else {
                    alpha(p.chrome, 0.9)
                })
                .border_1()
                .border_color(if accent {
                    alpha(p.accent, 0.30)
                } else {
                    p.hairline()
                })
                .font_family(FONT_MONO)
                .text_size(px(TEXT_3XS))
                .line_height(px(LINE_2XS))
                .text_color(if accent { p.accent } else { p.muted })
                .whitespace_nowrap()
                .child(text)
        };

        let can_change_format =
            !tab.is_read_only_surface() && !tab.is_streaming() && tab.large_file.is_none();
        let enc_tab_id = tab.id;
        let eol_tab_id = tab.id;
        let encoding_badge = div()
            .id(("status-encoding-badge", enc_tab_id))
            .flex_none()
            .px(px(6.))
            .py(px(1.))
            .rounded(px(RADIUS_SM - 1.))
            .bg(alpha(p.chrome, 0.9))
            .border_1()
            .border_color(
                if matches!(view.status_picker, Some(StatusPicker::Encoding(_))) {
                    alpha(p.accent, 0.45)
                } else {
                    p.hairline()
                },
            )
            .font_family(FONT_MONO)
            .text_size(px(TEXT_3XS))
            .line_height(px(LINE_2XS))
            .text_color(if can_change_format { p.body } else { p.muted })
            .whitespace_nowrap()
            .when(can_change_format, |d| {
                d.cursor_pointer()
                    .hover(move |st| st.bg(alpha(p.accent, 0.14)))
                    .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                        this.context_menu = None;
                        this.find_open = false;
                        let pos = ev.position();
                        let next = Some(StatusPicker::Encoding(pos));
                        this.status_picker =
                            if matches!(this.status_picker, Some(StatusPicker::Encoding(_))) {
                                None
                            } else {
                                next
                            };
                        let _ = window;
                        cx.notify();
                    }))
            })
            .child(tab.encoding.label());
        let line_ending_badge = div()
            .id(("status-eol-badge", eol_tab_id))
            .flex_none()
            .px(px(6.))
            .py(px(1.))
            .rounded(px(RADIUS_SM - 1.))
            .bg(alpha(p.chrome, 0.9))
            .border_1()
            .border_color(
                if matches!(view.status_picker, Some(StatusPicker::LineEnding(_))) {
                    alpha(p.accent, 0.45)
                } else {
                    p.hairline()
                },
            )
            .font_family(FONT_MONO)
            .text_size(px(TEXT_3XS))
            .line_height(px(LINE_2XS))
            .text_color(if can_change_format { p.body } else { p.muted })
            .whitespace_nowrap()
            .when(can_change_format, |d| {
                d.cursor_pointer()
                    .hover(move |st| st.bg(alpha(p.accent, 0.14)))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.context_menu = None;
                        this.find_open = false;
                        let pos = ev.position();
                        let next = Some(StatusPicker::LineEnding(pos));
                        this.status_picker =
                            if matches!(this.status_picker, Some(StatusPicker::LineEnding(_))) {
                                None
                            } else {
                                next
                            };
                        cx.notify();
                    }))
            })
            .child(tab.line_ending.label());

        let wrap_available = !tab.is_large_read_only()
            && !tab.is_streaming()
            && (tab.view_mode != ViewMode::Live && tab.view_mode != ViewMode::Read
                || !tab.is_markdown());
        let wrap_on = crate::wrap_job::wrap_button_on(tab);
        let wrap_tab_id = tab.id;
        let wrap_pill = div()
            .id(("status-word-wrap", wrap_tab_id))
            .flex_none()
            .px(px(7.))
            .py(px(1.))
            .rounded(px(RADIUS_SM - 1.))
            .bg(if wrap_on {
                alpha(p.accent, if p.dark { 0.20 } else { 0.13 })
            } else {
                alpha(p.chrome, 0.9)
            })
            .border_1()
            .border_color(if wrap_on {
                alpha(p.accent, 0.45)
            } else {
                p.hairline()
            })
            .font_family(FONT_MONO)
            .text_size(px(TEXT_3XS))
            .line_height(px(LINE_2XS))
            .text_color(if wrap_on { p.accent } else { p.muted })
            .whitespace_nowrap()
            .cursor_pointer()
            .child(t(
                lang,
                if wrap_on {
                    Key::WordWrapOn
                } else {
                    Key::WordWrapOff
                },
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(tab) = this.tabs.iter().find(|t| t.id == wrap_tab_id)
                    && !tab.is_read_only_surface()
                    && !tab.is_streaming()
                {
                    crate::wrap_job::toggle(tab, window, cx);
                    cx.notify();
                }
            }));

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .font_family(FONT_MONO)
            .text_size(px(TEXT_2XS))
            .line_height(px(LINE_2XS))
            .text_color(p.muted)
            .whitespace_nowrap()
            .when(is_plain, |d| {
                d.when(!tab.is_large_read_only() && !tab.rope_only(), |d| {
                    d.child(words)
                        .when(tab.stats.reading_minutes > 0, |d| d.child(read_min))
                })
                .child(lines)
                .when(wrap_available, |d| d.child(wrap_pill))
                .child(encoding_badge)
                .child(line_ending_badge)
                .when(!tab.is_large_read_only(), |d| {
                    d.when(tab.fast_mode, |d| {
                        d.child(badge(t(lang, Key::LargeFilePerfHint).into(), true))
                    })
                })
                .child(badge(mode_label.into(), true))
            })
            .when_some(special_badge, |d, (label, accent)| {
                d.child(badge(label, accent))
            })
            .when_some(update_pill, |d, pill| d.child(pill))
    } else {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .font_family(FONT_MONO)
            .text_size(px(TEXT_3XS))
            .line_height(px(LINE_2XS))
            .text_color(p.faint)
            .whitespace_nowrap()
            .child(concat!("Nib v", env!("CARGO_PKG_VERSION"), " · GPUI"))
            .when_some(update_pill, |d, pill| d.child(pill))
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(STATUS_BAR_H))
        .px(px(12.))
        .bg(p.glass_rail)
        .border_t_1()
        .border_color(p.hairline())
        .child(left)
        .child(right)
}
