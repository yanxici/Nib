use std::cell::RefCell;
use std::collections::HashMap;

use nib_app_core::ViewMode;
use nib_ui_kit::{
    i18n::{Key, Locale, fill, t},
    icons::{Ico, glyph},
    motion,
    shortcuts::{ActionId, effective},
    theme::{
        ICON_2XS, LINE_2XS, Palette, RADIUS_SM, STATUS_BAR_H, TEXT_2XS, TEXT_3XS, WEIGHT_UI_LABEL,
        alpha,
    },
    ui_kit::*,
};

#[derive(Clone, Copy, Default)]
struct StatusBadgeBounds {
    encoding: Option<Bounds<Pixels>>,
    line_ending: Option<Bounds<Pixels>>,
}

thread_local! {
    static STATUS_BADGE_BOUNDS: RefCell<HashMap<EntityId, StatusBadgeBounds>> =
        RefCell::new(HashMap::new());
}

fn record_badge_bounds(entity_id: EntityId, is_encoding: bool, bounds: Bounds<Pixels>) {
    STATUS_BADGE_BOUNDS.with_borrow_mut(|map| {
        if map.len() >= 8 && !map.contains_key(&entity_id) {
            map.clear();
        }
        let entry = map.entry(entity_id).or_default();
        if is_encoding {
            entry.encoding = Some(bounds);
        } else {
            entry.line_ending = Some(bounds);
        }
    });
}

fn clear_badge_bounds(entity_id: EntityId) {
    STATUS_BADGE_BOUNDS.with_borrow_mut(|map| {
        if let Some(entry) = map.get_mut(&entity_id) {
            *entry = StatusBadgeBounds::default();
        }
    });
}

use crate::{
    doc_tab::TabSpecialState,
    updater_ui::{UpdateState, update_badge_text},
    workspace::{StatusPicker, WorkspaceView},
};

fn status_spinner_or_glyph(color: Hsla, reduce_motion: bool) -> AnyElement {
    if reduce_motion {
        glyph(Ico::LoaderCircle, ICON_2XS, color).into_any_element()
    } else {
        component::spinner::Spinner::new()
            .small()
            .color(color)
            .into_any_element()
    }
}

pub fn render_status_picker(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Option<AnyElement> {
    let picker = view.status_picker?;
    let mono_font = Palette::mono_font(cx);
    let (title, position) = match picker {
        StatusPicker::Encoding(pos) => (t(lang, Key::EncodingMenuTitle), pos),
        StatusPicker::LineEnding(pos) => (t(lang, Key::LineEndingMenuTitle), pos),
    };
    let current_encoding = view.active_tab().map(|t| t.encoding);
    let current_ending = view.active_tab().map(|t| t.line_ending);

    let entity_id = cx.entity_id();
    let is_encoding = matches!(picker, StatusPicker::Encoding(_));

    let mut card = div()
        .id("nib-status-picker-menu")
        .flex()
        .flex_col()
        .min_w(px(168.))
        .p(px(5.))
        .gap(px(2.))
        .rounded(px(RADIUS_SM + 2.))
        .bg(p.raised)
        .border_1()
        .border_color(p.hairline())
        .shadow(p.shadow_pop())
        .occlude()
        .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
            let on_active_badge = STATUS_BADGE_BOUNDS.with_borrow(|map| {
                map.get(&entity_id).is_some_and(|b| {
                    let target = if is_encoding {
                        b.encoding
                    } else {
                        b.line_ending
                    };
                    target.is_some_and(|bounds| bounds.contains(&ev.position))
                })
            });
            if on_active_badge {
                return;
            }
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
                        .font_family(mono_font.clone())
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
                        .font_family(mono_font.clone())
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

    let animated_card =
        motion::rise_in_checked("nib-status-picker-enter", div().child(card), 0, cx);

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
                .child(animated_card),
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
    let mono_font = Palette::mono_font(cx);
    let reduce_motion = cx.reduce_motion();
    let entity_id = cx.entity_id();
    clear_badge_bounds(entity_id);
    let tab = view.active_tab();
    let update_pill = update_badge_text(lang, &view.update_state).map(|label| {
        let downloading = matches!(view.update_state, UpdateState::Downloading { .. });
        let lead_icon = if downloading {
            status_spinner_or_glyph(p.accent, reduce_motion)
        } else {
            glyph(Ico::Download, ICON_2XS, p.accent).into_any_element()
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
            .font_family(mono_font.clone())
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
            .child(lead_icon)
            .child(label)
    });

    let left = if let Some(tab) = tab {
        let (dot_color, label_color, pill_bg, status_label) = if tab.saving {
            (
                p.info,
                p.info,
                alpha(p.info, if p.dark { 0.14 } else { 0.10 }),
                t(lang, Key::SavingDocument),
            )
        } else if tab.is_loading() || tab.is_streaming() {
            (
                p.info,
                p.info,
                alpha(p.info, if p.dark { 0.14 } else { 0.10 }),
                t(lang, Key::StatusLoading),
            )
        } else if tab.is_unsupported() {
            (
                p.warning,
                p.warning,
                alpha(p.warning, if p.dark { 0.14 } else { 0.10 }),
                t(lang, Key::StatusUnsupported),
            )
        } else if tab.is_hex_inspect() {
            (
                p.info,
                p.info,
                alpha(p.info, if p.dark { 0.14 } else { 0.10 }),
                t(lang, Key::StatusHex),
            )
        } else if tab.is_large_read_only() {
            (
                p.info,
                p.info,
                alpha(p.info, if p.dark { 0.14 } else { 0.10 }),
                t(lang, Key::StatusReadOnly),
            )
        } else if tab.is_extracted_text() {
            (
                p.info,
                p.info,
                alpha(p.info, if p.dark { 0.14 } else { 0.10 }),
                t(lang, Key::StatusExtracted),
            )
        } else if tab.dirty {
            (
                p.warning,
                p.warning,
                alpha(p.warning, if p.dark { 0.14 } else { 0.10 }),
                t(lang, Key::StatusUnsaved),
            )
        } else {
            (
                alpha(p.muted, 0.55),
                p.muted,
                alpha(p.chrome, 0.9),
                t(lang, Key::StatusSaved),
            )
        };
        let path_str = tab
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| tab.title.clone());
        let left_icon = if tab.is_loading() || tab.is_streaming() {
            status_spinner_or_glyph(p.info, reduce_motion)
        } else {
            let ico = if tab.is_unsupported() {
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
            glyph(ico, ICON_2XS, p.muted).into_any_element()
        };

        div()
            .flex()
            .flex_1()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .overflow_hidden()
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
                    .bg(pill_bg)
                    .child(div().size(px(6.)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .text_size(px(TEXT_2XS))
                            .line_height(px(LINE_2XS))
                            .font_weight(WEIGHT_UI_LABEL)
                            .text_color(label_color)
                            .whitespace_nowrap()
                            .child(status_label),
                    ),
            )
            .child(div().w(px(1.)).h(px(10.)).bg(p.hairline()))
            .child(left_icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font.clone())
                    .text_size(px(TEXT_2XS))
                    .line_height(px(LINE_2XS))
                    .text_color(p.muted)
                    .child(path_str),
            )
    } else {
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(6.))
            .text_size(px(TEXT_2XS))
            .line_height(px(LINE_2XS))
            .text_color(p.muted)
            .whitespace_nowrap()
            .child(fill(
                t(lang, Key::StatusNoDoc),
                &[
                    (
                        "new",
                        &effective(&view.settings.shortcuts, ActionId::NewDoc),
                    ),
                    (
                        "open",
                        &effective(&view.settings.shortcuts, ActionId::OpenFile),
                    ),
                ],
            ))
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
        let show_cursor = is_plain
            && !tab.is_read_only_surface()
            && !tab.is_streaming()
            && tab.view_mode != ViewMode::Read
            && !(tab.is_markdown() && tab.view_mode == ViewMode::Live);
        let cursor_pill = show_cursor.then(|| {
            let (line, col) = {
                let ed = tab.editor_state.read(cx);
                let offset = ed.cursor();
                let text = ed.text();
                let pt = text.offset_to_point(offset);
                let col = if pt.column <= 4096 {
                    let line_slice = text.slice_line(pt.row);
                    let end = pt.column.min(line_slice.len());
                    line_slice.slice(..end).chars().count() + 1
                } else {
                    pt.column + 1
                };
                (pt.row + 1, col)
            };
            let cursor_label = fill(
                t(lang, Key::StatusCursor),
                &[("line", &line.to_string()), ("col", &col.to_string())],
            );
            let go_to_tip: SharedString = fill(
                t(lang, Key::StatusGoToTip),
                &[(
                    "chord",
                    &effective(&view.settings.shortcuts, ActionId::GoToLine),
                )],
            )
            .into();
            div()
                .id(("status-cursor-pos", tab.id))
                .flex_none()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(RADIUS_SM - 1.))
                .bg(alpha(p.chrome, 0.9))
                .border_1()
                .border_color(p.hairline())
                .font_family(mono_font.clone())
                .text_size(px(TEXT_3XS))
                .line_height(px(LINE_2XS))
                .text_color(p.body)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |st| {
                    st.bg(p.hover)
                        .border_color(alpha(p.border, 1.0))
                        .text_color(p.text)
                })
                .tooltip(move |window, cx| {
                    component::tooltip::Tooltip::new(go_to_tip.clone()).build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_go_to_bar(window, cx);
                }))
                .child(cursor_label)
        });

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

        let mono_for_badge = mono_font.clone();
        let badge = move |text: String, accent: bool| {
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
                .font_family(mono_for_badge.clone())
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
            .relative()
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
            .font_family(mono_font.clone())
            .text_size(px(TEXT_3XS))
            .line_height(px(LINE_2XS))
            .text_color(if can_change_format { p.body } else { p.muted })
            .whitespace_nowrap()
            .when(can_change_format, |d| {
                d.cursor_pointer()
                    .hover(move |st| {
                        st.bg(p.hover)
                            .border_color(alpha(p.border, 1.0))
                            .text_color(p.text)
                    })
                    .child(
                        canvas(
                            move |bounds, _, _| record_badge_bounds(entity_id, true, bounds),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.context_menu = None;
                        this.find_open = false;
                        this.find_debounce_task = None;
                        this.go_to_open = false;
                        this.go_to_error = None;
                        let pos = ev.position();
                        let next = Some(StatusPicker::Encoding(pos));
                        this.status_picker =
                            if matches!(this.status_picker, Some(StatusPicker::Encoding(_))) {
                                None
                            } else {
                                next
                            };
                        cx.notify();
                    }))
            })
            .child(tab.encoding.label());
        let line_ending_badge = div()
            .id(("status-eol-badge", eol_tab_id))
            .relative()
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
            .font_family(mono_font.clone())
            .text_size(px(TEXT_3XS))
            .line_height(px(LINE_2XS))
            .text_color(if can_change_format { p.body } else { p.muted })
            .whitespace_nowrap()
            .when(can_change_format, |d| {
                d.cursor_pointer()
                    .hover(move |st| {
                        st.bg(p.hover)
                            .border_color(alpha(p.border, 1.0))
                            .text_color(p.text)
                    })
                    .child(
                        canvas(
                            move |bounds, _, _| record_badge_bounds(entity_id, false, bounds),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.context_menu = None;
                        this.find_open = false;
                        this.find_debounce_task = None;
                        this.go_to_open = false;
                        this.go_to_error = None;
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
        let wrap_tip: SharedString = t(lang, Key::StatusWrapTip).into();
        let wrap_pill = div()
            .id(("status-word-wrap", wrap_tab_id))
            .flex_none()
            .px(px(7.))
            .py(px(1.))
            .rounded(px(RADIUS_SM - 1.))
            .bg(if wrap_on {
                alpha(p.text, if p.dark { 0.10 } else { 0.06 })
            } else {
                alpha(p.chrome, 0.9)
            })
            .border_1()
            .border_color(if wrap_on {
                alpha(p.border, if p.dark { 0.95 } else { 0.9 })
            } else {
                p.hairline()
            })
            .font_family(mono_font.clone())
            .text_size(px(TEXT_3XS))
            .line_height(px(LINE_2XS))
            .text_color(if wrap_on { p.body } else { p.muted })
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |st| {
                st.bg(p.hover)
                    .border_color(alpha(p.border, 1.0))
                    .text_color(p.text)
            })
            .tooltip(move |window, cx| {
                component::tooltip::Tooltip::new(wrap_tip.clone()).build(window, cx)
            })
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
            .flex_initial()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(8.))
            .font_family(mono_font)
            .text_size(px(TEXT_2XS))
            .line_height(px(LINE_2XS))
            .text_color(p.muted)
            .whitespace_nowrap()
            .when(is_plain, |d| {
                d.when(!tab.is_large_read_only() && !tab.rope_only(), |d| {
                    d.child(words)
                        .when(tab.is_markdown() && tab.stats.reading_minutes > 0, |d| {
                            d.child(read_min)
                        })
                })
                .child(lines)
                .when_some(cursor_pill, |d, pill| d.child(pill))
                .when(wrap_available, |d| d.child(wrap_pill))
                .child(encoding_badge)
                .child(line_ending_badge)
                .when(!tab.is_large_read_only(), |d| {
                    d.when(tab.fast_mode, |d| {
                        d.child(badge(t(lang, Key::LargeFilePerfHint).into(), false))
                    })
                })
                .child(badge(mode_label.into(), false))
            })
            .when_some(special_badge, |d, (label, accent)| {
                d.child(badge(label, accent))
            })
            .when_some(update_pill, |d, pill| d.child(pill))
    } else {
        div()
            .flex()
            .flex_initial()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(8.))
            .font_family(mono_font)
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
        .gap(px(16.))
        .w_full()
        .h(px(STATUS_BAR_H))
        .px(px(12.))
        .bg(p.glass_rail)
        .border_t_1()
        .border_color(p.hairline())
        .child(left)
        .child(right)
}
