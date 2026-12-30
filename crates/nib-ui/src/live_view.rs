use std::sync::Arc;

use nib_app_core::ViewMode;
use nib_markdown::{BlockKind, insert_table_template};
use nib_ui_kit::{
    i18n::{Key, Locale, fill, t},
    icons::{Ico, glyph, icon_button},
    motion,
    primitives::{BadgeTone, badge_pill, surface_card},
    shortcuts::{ActionId, effective},
    theme::{
        FONT_MONO, ICON_BTN, ICON_SM, ICON_XS, LINE_2XS, LINE_XS, Palette, RADIUS_LG, RADIUS_MD,
        RADIUS_SM, TEXT_2XS, TEXT_3XS, TEXT_XS, TOOLBAR_H, WEIGHT_SEMIBOLD, WEIGHT_UI_LABEL, alpha,
    },
    ui_kit::*,
};

use crate::{
    doc_tab::{DocTab, ExtractedSourceMeta, TabSpecialState, resolve_markdown_image},
    file_views::{format_bytes, render_hex_stage, render_loading_stage, render_unsupported_stage},
    hscroll,
    workspace::WorkspaceView,
};

pub fn render_editor_stage(
    view: &WorkspaceView,
    tab_idx: usize,
    p: Palette,
    lang: Locale,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let tab = &view.tabs[tab_idx];
    let is_large = tab.is_large_read_only();
    let is_special = tab.is_read_only_surface();
    let is_md = tab.is_markdown();
    let mode = tab.view_mode;

    let show_toolbar = !view.focus_mode && !is_special && is_md && mode != ViewMode::Read;
    let show_lossy_banner = !is_special && tab.decode_lossy;

    let body: AnyElement = match &tab.special_state {
        TabSpecialState::Loading { byte_len, progress } => {
            render_loading_stage(tab, *byte_len, progress, p, lang, window, cx).into_any_element()
        }
        TabSpecialState::Unsupported(info) => {
            render_unsupported_stage(tab, info, p, lang, window, cx).into_any_element()
        }
        TabSpecialState::HexInspect { info, hex, scroll } => {
            render_hex_stage(tab, info, hex, scroll, p, lang, cx).into_any_element()
        }
        TabSpecialState::None | TabSpecialState::ExtractedText(_) => {
            if is_large {
                render_large_file_view(tab, p, lang, window).into_any_element()
            } else {
                match mode {
                    ViewMode::Live if is_md => {
                        render_live_markdown(view, tab_idx, p, lang, cx).into_any_element()
                    }
                    ViewMode::Split if is_md => {
                        render_split_markdown(view, tab_idx, p, cx).into_any_element()
                    }
                    ViewMode::Read if is_md => {
                        render_read_markdown(view, tab_idx, p, cx).into_any_element()
                    }
                    _ => render_source_editor(tab, p, view.settings.editor_font_size)
                        .into_any_element(),
                }
            }
        }
    };

    // Opaque reading paper card inside the outer Portix stage (even when Liquid Glass is on!)
    let mut stage = div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .bg(p.surface)
        .overflow_hidden();

    if !view.focus_mode {
        stage = stage
            .rounded(px(if p.glass && p.glass_frame { 10. } else { 8. }))
            .border_1()
            .border_color(if p.glass && p.glass_frame {
                p.glass_edge
            } else {
                p.hairline()
            });
    }

    let state_key: u64 = match &tab.special_state {
        TabSpecialState::None => 0,
        TabSpecialState::Loading { .. } => 1,
        TabSpecialState::Unsupported(_) => 2,
        TabSpecialState::HexInspect { .. } => 3,
        TabSpecialState::ExtractedText(_) => 4,
    };
    let mode_key: u64 = match mode {
        ViewMode::Live => 0,
        ViewMode::Split => 1,
        ViewMode::Read => 2,
        ViewMode::Source => 3,
    };
    let fade_key = tab
        .id
        .wrapping_mul(32)
        .wrapping_add(mode_key * 8 + state_key);
    let (stage_opacity, stage_dy) =
        motion::fade_in_on_key("nib-stage-fade", fade_key, 3.0, window, cx);
    let find_presence = motion::reveal_presence(
        format!("nib-find-presence-{}", tab.id),
        view.find_open && !view.go_to_open,
        window,
        cx,
    );
    let go_to_presence = motion::reveal_presence(
        format!("nib-go-to-presence-{}", tab.id),
        view.go_to_open,
        window,
        cx,
    );
    let extracted_banner = match &tab.special_state {
        TabSpecialState::ExtractedText(meta) => {
            Some(render_extracted_banner(tab, meta, p, lang, cx))
        }
        _ => None,
    };
    let stream_bar = tab
        .stream
        .as_ref()
        .filter(|s| s.active || s.partial)
        .map(|_| render_stream_bar(tab, p, lang, window, cx));

    stage
        .when(show_toolbar, |d| {
            d.child(render_markdown_toolbar(
                tab,
                &view.settings.shortcuts,
                p,
                lang,
                cx,
            ))
        })
        .when(!is_special && find_presence.should_render(), |d| {
            d.child(MotionReveal::new(
                ("nib-find-reveal", tab.id),
                find_presence.progress,
                render_find_bar(view, tab, p, lang, cx).into_any_element(),
            ))
        })
        .when(go_to_presence.should_render(), |d| {
            d.child(MotionReveal::new(
                ("nib-go-to-reveal", tab.id),
                go_to_presence.progress,
                render_go_to_bar(view, p, lang, cx).into_any_element(),
            ))
        })
        .when(show_lossy_banner, |d| {
            d.child(render_lossy_banner(tab, p, lang))
        })
        .when_some(extracted_banner, |d, banner| d.child(banner))
        .when_some(stream_bar, |d, bar| d.child(bar))
        .when_some(crate::wrap_job::banner(tab, p, lang, cx), |d, bar| {
            d.child(bar)
        })
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .top(stage_dy)
                .opacity(0.45 + 0.55 * stage_opacity)
                .child(body),
        )
}

fn render_lossy_banner(tab: &DocTab, p: Palette, lang: Locale) -> Div {
    let text = fill(
        t(lang, Key::LossyDecodeBanner),
        &[("encoding", tab.encoding.label())],
    );
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(6.))
        .bg(alpha(p.warning, if p.dark { 0.14 } else { 0.10 }))
        .border_b_1()
        .border_color(alpha(p.warning, 0.35))
        .child(glyph(Ico::TriangleAlert, ICON_XS, p.warning))
        .child(
            div()
                .text_size(px(TEXT_2XS))
                .line_height(px(LINE_2XS))
                .font_weight(WEIGHT_UI_LABEL)
                .text_color(p.text)
                .child(text),
        )
}

fn render_stream_bar(
    tab: &DocTab,
    p: Palette,
    lang: Locale,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let Some(stream) = tab.stream.as_ref() else {
        return div();
    };
    let tab_id = tab.id;
    if stream.active {
        let target = if stream.total_bytes > 0 {
            (stream.received_bytes as f64 / stream.total_bytes as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let smooth =
            motion::smooth_progress(format!("nib-stream-smooth-{}", tab.id), target, window, cx);
        let pct = (smooth * 100.0).round() as i32;
        let text = fill(
            t(lang, Key::StreamLoadingBar),
            &[
                ("received", &format_bytes(stream.received_bytes)),
                ("total", &format_bytes(stream.total_bytes)),
            ],
        );
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(4.))
            .px(px(12.))
            .py(px(6.))
            .bg(alpha(p.accent, if p.dark { 0.12 } else { 0.08 }))
            .border_b_1()
            .border_color(alpha(p.accent, 0.30))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(glyph(Ico::LoaderCircle, ICON_XS, p.accent))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(TEXT_2XS))
                            .line_height(px(LINE_2XS))
                            .font_weight(WEIGHT_UI_LABEL)
                            .text_color(p.text)
                            .child(text),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(FONT_MONO)
                            .text_size(px(TEXT_2XS))
                            .text_color(p.muted)
                            .child(format!("{pct}%")),
                    )
                    .child(
                        Button::new(("stream-cancel", tab.id))
                            .ghost()
                            .small()
                            .label(t(lang, Key::LoadingCancel))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cancel_stream(tab_id, cx);
                            })),
                    ),
            )
            .child(
                Progress::new(("nib-stream-progress", tab.id))
                    .value(smooth * 100.0)
                    .color(p.accent)
                    .small(),
            )
    } else {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .bg(alpha(p.info, if p.dark { 0.14 } else { 0.08 }))
            .border_b_1()
            .border_color(alpha(p.info, 0.30))
            .child(glyph(Ico::Info, ICON_XS, p.info))
            .child(
                div()
                    .text_size(px(TEXT_2XS))
                    .line_height(px(LINE_2XS))
                    .font_weight(WEIGHT_UI_LABEL)
                    .text_color(p.text)
                    .child(t(lang, Key::StreamPartialNotice)),
            )
    }
}

fn render_extracted_banner(
    tab: &DocTab,
    meta: &ExtractedSourceMeta,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let format_label = match lang {
        Locale::ZhCn => meta.kind.format_label_zh(),
        Locale::EnUs => meta.kind.format_label_en(),
    };
    let text = fill(
        t(lang, Key::ExtractedTextBanner),
        &[("format", format_label)],
    );
    let tab_id = tab.id;
    let path = tab.path.clone().unwrap_or_default();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(6.))
        .bg(alpha(p.info, if p.dark { 0.14 } else { 0.08 }))
        .border_b_1()
        .border_color(alpha(p.info, 0.30))
        .child(glyph(Ico::Info, ICON_XS, p.info))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(TEXT_2XS))
                .line_height(px(LINE_2XS))
                .font_weight(WEIGHT_UI_LABEL)
                .text_color(p.text)
                .child(text),
        )
        .child(
            Button::new(("extracted-save-txt", tab.id))
                .primary()
                .small()
                .label(t(lang, Key::ExtractedSaveAsTxt))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.save_extracted_as_txt(tab_id, window, cx);
                })),
        )
        .child(
            Button::new(("extracted-open-default", tab.id))
                .ghost()
                .small()
                .label(t(lang, Key::UnsupportedOpenDefault))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_path_external(&path, cx);
                })),
        )
}

fn toolbar_btn(id: &'static str, ico: Ico, tip: String, color: Hsla) -> Button {
    let tip: SharedString = tip.into();
    Button::new(id)
        .ghost()
        .size(px(ICON_BTN))
        .p_0()
        .child(glyph(ico, ICON_SM, color))
        .accessibility_label(tip.clone())
        .tooltip(tip)
}

fn shortcut_tip(
    lang: Locale,
    label: Key,
    shortcuts: &std::collections::BTreeMap<String, String>,
    id: ActionId,
) -> String {
    format!("{}  {}", t(lang, label), effective(shortcuts, id))
}

fn render_markdown_toolbar(
    tab: &DocTab,
    shortcuts: &std::collections::BTreeMap<String, String>,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let hint = if let Some(idx) = tab.active_block {
        fill(
            t(lang, Key::LiveEditingBlock),
            &[("line", &tab.live_block_line(idx).to_string())],
        )
    } else {
        t(lang, Key::LiveHintClickEdit).to_owned()
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(px(TOOLBAR_H))
        .px(px(10.))
        .bg(if p.dark {
            alpha(p.chrome, 0.92)
        } else {
            p.chrome
        })
        .border_b_1()
        .border_color(p.hairline())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(
                    toolbar_btn(
                        "fmt-h1",
                        Ico::Heading1,
                        shortcut_tip(lang, Key::FmtH1, shortcuts, ActionId::MdHeading1),
                        p.muted,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_markdown_heading(1, window, cx);
                    })),
                )
                .child(
                    toolbar_btn(
                        "fmt-h2",
                        Ico::Heading2,
                        shortcut_tip(lang, Key::FmtH2, shortcuts, ActionId::MdHeading2),
                        p.muted,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_markdown_heading(2, window, cx);
                    })),
                )
                .child(
                    toolbar_btn(
                        "fmt-h3",
                        Ico::Heading3,
                        shortcut_tip(lang, Key::FmtH3, shortcuts, ActionId::MdHeading3),
                        p.muted,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_markdown_heading(3, window, cx);
                    })),
                )
                .child(div().w(px(1.)).h(px(14.)).mx(px(4.)).bg(p.hairline()))
                .child(
                    toolbar_btn(
                        "fmt-bold",
                        Ico::Bold,
                        shortcut_tip(lang, Key::FmtBold, shortcuts, ActionId::MdBold),
                        p.muted,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_markdown_wrap("**", "**", window, cx);
                    })),
                )
                .child(
                    toolbar_btn(
                        "fmt-italic",
                        Ico::Italic,
                        shortcut_tip(lang, Key::FmtItalic, shortcuts, ActionId::MdItalic),
                        p.muted,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_markdown_wrap("*", "*", window, cx);
                    })),
                )
                .child(
                    icon_button("fmt-code", Ico::Code, t(lang, Key::FmtCode), p.muted).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.apply_markdown_wrap("`", "`", window, cx);
                        }),
                    ),
                )
                .child(div().w(px(1.)).h(px(14.)).mx(px(4.)).bg(p.hairline()))
                .child(
                    icon_button("fmt-quote", Ico::Quote, t(lang, Key::FmtQuote), p.muted).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.insert_markdown_snippet("> ", window, cx);
                        }),
                    ),
                )
                .child(
                    icon_button("fmt-task", Ico::ListTodo, t(lang, Key::FmtTask), p.muted)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.insert_markdown_snippet("- [ ] ", window, cx);
                        })),
                )
                .child(
                    icon_button("fmt-table", Ico::Table, t(lang, Key::FmtTable), p.muted).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.insert_markdown_snippet(insert_table_template(), window, cx);
                        }),
                    ),
                )
                .child(
                    icon_button(
                        "fmt-fence",
                        Ico::FileCode,
                        t(lang, Key::FmtCodeBlock),
                        p.muted,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.insert_markdown_snippet("```rust\n\n```", window, cx);
                    })),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .when(tab.view_mode == ViewMode::Live, |d| {
                    d.child(
                        div()
                            .text_size(px(TEXT_2XS))
                            .text_color(p.muted)
                            .child(hint),
                    )
                })
                .when(tab.view_mode != ViewMode::Live, |d| {
                    let wrap_on = crate::wrap_job::wrap_button_on(tab);
                    let btn = Button::new("tb-word-wrap")
                        .small()
                        .label(t(
                            lang,
                            if wrap_on {
                                Key::WordWrapOn
                            } else {
                                Key::WordWrapOff
                            },
                        ))
                        .tooltip(t(lang, Key::WordWrapTip));
                    let btn = if wrap_on { btn.primary() } else { btn.ghost() };
                    d.child(btn.on_click(cx.listener(|this, _, window, cx| {
                        if let Some(tab) = this.active_tab()
                            && !tab.is_read_only_surface()
                        {
                            crate::wrap_job::toggle(tab, window, cx);
                            cx.notify();
                        }
                    })))
                })
                .child(
                    toolbar_btn(
                        "tb-find-inline",
                        Ico::Search,
                        shortcut_tip(lang, Key::TipFind, shortcuts, ActionId::Find),
                        p.muted,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_find_bar(window, cx);
                    })),
                ),
        )
}

fn render_go_to_bar(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let mut bar = div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(6.))
        .bg(if p.dark { p.raised } else { p.chrome })
        .border_b_1()
        .border_color(p.hairline())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .text_size(px(TEXT_XS))
                .line_height(px(LINE_XS))
                .font_weight(WEIGHT_SEMIBOLD)
                .text_color(p.text)
                .child(t(lang, Key::GoToBarTitle)),
        )
        .child(
            div()
                .w(px(240.))
                .child(Input::new(&view.go_to_input).small()),
        )
        .child(
            Button::new("go-to-submit")
                .primary()
                .small()
                .label(t(lang, Key::DialogConfirmCreate))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.submit_go_to_line(window, cx);
                })),
        )
        .child(
            div()
                .text_size(px(TEXT_2XS))
                .line_height(px(LINE_2XS))
                .text_color(p.muted)
                .child(t(lang, Key::GoToHint)),
        );
    if let Some(err) = &view.go_to_error {
        bar = bar.child(
            div()
                .text_size(px(TEXT_2XS))
                .text_color(p.danger)
                .child(err.clone()),
        );
    }
    bar
}

fn render_find_bar(
    view: &WorkspaceView,
    tab: &DocTab,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let count_label = if tab.find_matches.is_empty() {
        t(lang, Key::FindNoResult).to_owned()
    } else if !tab.find_count_ready() {
        t(lang, Key::FindSearching).to_owned()
    } else {
        fill(
            t(lang, Key::FindMatchesCount),
            &[
                ("current", &(tab.find_current + 1).to_string()),
                ("total", &tab.find_total().to_string()),
            ],
        )
    };

    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .bg(if p.dark { p.raised } else { p.chrome })
        .border_b_1()
        .border_color(p.hairline())
        .child(
            div()
                .w(px(210.))
                .child(Input::new(&view.find_input).small()),
        )
        .child(
            div()
                .w(px(170.))
                .child(Input::new(&view.replace_input).small()),
        )
        .child(
            div()
                .id("find-case-toggle")
                .flex()
                .items_center()
                .justify_center()
                .h(px(24.))
                .px(px(7.))
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .font_family(FONT_MONO)
                .text_size(px(TEXT_2XS))
                .border_1()
                .border_color(if view.find_match_case {
                    p.accent
                } else {
                    p.hairline()
                })
                .bg(if view.find_match_case {
                    alpha(p.accent, 0.16)
                } else {
                    p.surface
                })
                .text_color(if view.find_match_case {
                    p.accent
                } else {
                    p.muted
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.find_match_case = !this.find_match_case;
                    this.refresh_find_matches(cx);
                }))
                .child("Aa"),
        )
        .child(
            div()
                .min_w(px(62.))
                .font_family(FONT_MONO)
                .text_size(px(TEXT_2XS))
                .text_color(p.muted)
                .child(count_label),
        )
        .child(
            icon_button("find-prev", Ico::ArrowUp, t(lang, Key::FindPrev), p.body).on_click(
                cx.listener(|this, _, window, cx| {
                    this.step_find_match(-1, window, cx);
                }),
            ),
        )
        .child(
            icon_button("find-next", Ico::ArrowDown, t(lang, Key::FindNext), p.body).on_click(
                cx.listener(|this, _, window, cx| {
                    this.step_find_match(1, window, cx);
                }),
            ),
        )
        .child(
            Button::new("find-replace-one")
                .ghost()
                .small()
                .label(t(lang, Key::ReplaceOne))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.replace_current_match(window, cx);
                })),
        )
        .child(
            Button::new("find-replace-all")
                .ghost()
                .small()
                .label(t(lang, Key::ReplaceAll))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.replace_all_matches(window, cx);
                })),
        )
        .child(div().flex_1())
        .child(
            icon_button("find-close", Ico::X, t(lang, Key::SettingsClose), p.muted).on_click(
                cx.listener(|this, _, _, cx| {
                    this.find_open = false;
                    cx.notify();
                }),
            ),
        )
}

/// Typora-inspired block live preview:
/// - Unfocused blocks render as rich Markdown (`TextView`) with clickable checkboxes & local images.
/// - Frontmatter renders as a quiet Portix properties card.
/// - The focused block expands seamlessly in place as an auto-growing styled textarea.
fn render_live_markdown(
    view: &WorkspaceView,
    tab_idx: usize,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Stateful<Div> {
    let tab = &view.tabs[tab_idx];
    let max_w = view.settings.reading_max_width;
    let base_fs = view.settings.reading_font_size;
    let md_style = p.markdown_style(base_fs, cx);
    let base_dir = tab.base_dir();
    let entity_handle = cx.entity().downgrade();

    let render_row = cx.processor(move |view, block_idx: usize, _, cx| {
        let tab = &view.tabs[tab_idx];
        let row = div().flex().flex_col().w_full().items_center();
        let block = tab.blocks.get(block_idx);
        let is_active = tab.active_block == Some(block_idx);

        let block_el: AnyElement = if is_active && let Some(ta) = tab.block_editor.clone() {
            let kind = block.map_or(&BlockKind::Paragraph, |block| &block.kind);
            let (font_size, is_mono, is_bold) = match kind {
                BlockKind::Heading(1) => (base_fs * 1.45, false, true),
                BlockKind::Heading(2) => (base_fs * 1.25, false, true),
                BlockKind::Heading(_) => (base_fs * 1.10, false, true),
                BlockKind::CodeFence { .. } | BlockKind::Table | BlockKind::Frontmatter => {
                    (view.settings.editor_font_size, true, false)
                }
                _ => (base_fs, false, false),
            };

            let editor = surface_card(p, RADIUS_LG)
                .flex()
                .flex_col()
                .w_full()
                .border_color(alpha(p.accent, if p.dark { 0.55 } else { 0.45 }))
                .shadow(p.shadow_soft())
                .p(px(10.))
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(badge_pill(p, BadgeTone::Accent, block_kind_tag(kind)))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(TEXT_3XS))
                                        .text_color(p.muted)
                                        .child(format!("L{}", tab.live_block_line(block_idx))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    icon_button(
                                        "blk-up",
                                        Ico::ArrowUp,
                                        t(lang, Key::LiveMoveUp),
                                        p.muted,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            if let Some(tab) = this.active_tab_mut() {
                                                tab.move_active_block(-1, window, cx);
                                            }
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    icon_button(
                                        "blk-down",
                                        Ico::ArrowDown,
                                        t(lang, Key::LiveMoveDown),
                                        p.muted,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            if let Some(tab) = this.active_tab_mut() {
                                                tab.move_active_block(1, window, cx);
                                            }
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    icon_button(
                                        "blk-del",
                                        Ico::Trash,
                                        t(lang, Key::LiveDeleteBlock),
                                        p.danger,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            if let Some(tab) = this.active_tab_mut() {
                                                tab.delete_active_block(window, cx);
                                            }
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    Button::new("blk-done")
                                        .primary()
                                        .xsmall()
                                        .label(t(lang, Key::LiveDoneBlock))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if let Some(tab) = this.active_tab_mut() {
                                                tab.commit_active_block(window, cx);
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(font_size))
                        .when(is_mono, |d| d.font_family(FONT_MONO))
                        .when(is_bold, |d| d.font_weight(WEIGHT_SEMIBOLD))
                        .child(Textarea::new(&ta).appearance(false).w_full()),
                );
            motion::rise_in(("nib-live-edit", block_idx), editor, 0).into_any_element()
        } else if let Some(block) = block
            && matches!(block.kind, BlockKind::Frontmatter)
        {
            let meta_lines: Vec<String> = block
                .raw
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && *l != "---" && *l != "...")
                .map(str::to_owned)
                .collect();

            let mut card = div()
                .id(("nib-live-blk", block_idx))
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(RADIUS_MD))
                .border_1()
                .border_color(alpha(p.border, 0.72))
                .bg(if p.dark {
                    alpha(p.raised, 0.65)
                } else {
                    alpha(p.chrome, 0.85)
                })
                .cursor_text()
                .hover(move |s| s.border_color(alpha(p.brand, 0.55)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(tab) = this.active_tab_mut() {
                        tab.activate_block(block_idx, window, cx);
                    }
                    cx.notify();
                }))
                .child(div().flex().items_center().gap(px(6.)).child(badge_pill(
                    p,
                    BadgeTone::Subtle,
                    "YAML",
                )));

            for line in meta_lines {
                if let Some((k, v)) = line.split_once(':') {
                    card = card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .font_family(FONT_MONO)
                            .text_size(px(TEXT_2XS))
                            .line_height(px(LINE_2XS))
                            .child(div().text_color(p.muted).child(format!("{}:", k.trim())))
                            .child(div().text_color(p.body).child(v.trim().to_owned())),
                    );
                } else {
                    card = card.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(TEXT_2XS))
                            .text_color(p.muted)
                            .child(line),
                    );
                }
            }

            card.into_any_element()
        } else if let Some(block) = block {
            let block_start = block.byte_range.start;
            let weak = entity_handle.clone();
            let dir_for_img = base_dir.clone();

            let mut tv = TextView::markdown(
                ("nib-md-blk", tab.id * 100_000 + block_idx as u64),
                block.raw.clone(),
            )
            .style(md_style.clone())
            .selectable(false)
            .image_source(move |uri| resolve_markdown_image(dir_for_img.clone(), uri))
            .on_task_toggle(move |ev, window, cx| {
                let ev_clone = ev.clone();
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        if let Some(tab) = this.active_tab_mut() {
                            tab.toggle_task_checkbox(block_start, &ev_clone, window, cx);
                        }
                        cx.notify();
                    });
                }
            });

            if matches!(block.kind, BlockKind::Blockquote) {
                tv = tv.blockquote_style(
                    StyleRefinement::default()
                        .border_l(px(3.))
                        .border_color(p.brand)
                        .pl(px(14.))
                        .py(px(4.))
                        .bg(alpha(p.brand, if p.dark { 0.06 } else { 0.04 }))
                        .rounded_r(px(RADIUS_MD)),
                );
            }

            div()
                .id(("nib-live-blk", block_idx))
                .w_full()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(RADIUS_MD))
                .border_l(px(2.))
                .border_color(transparent_black())
                .cursor_text()
                .text_size(px(base_fs))
                .line_height(relative(1.68))
                .text_color(p.text)
                .hover(move |s| {
                    s.border_color(alpha(p.brand, 0.55))
                        .bg(alpha(p.hover, if p.dark { 0.35 } else { 0.55 }))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(tab) = this.active_tab_mut() {
                        tab.activate_block(block_idx, window, cx);
                    }
                    cx.notify();
                }))
                .child(tv)
                .into_any_element()
        } else {
            return row
                .child(render_add_block(max_w, p, lang, cx))
                .into_any_element();
        };

        row.child(
            div()
                .w_full()
                .max_w(px(max_w))
                .px(px(36.))
                .when(block_idx == 0, |d| d.pt(px(26.)))
                .pb(px(10.))
                .child(block_el),
        )
        .into_any_element()
    });

    div()
        .id(("nib-live-scroll", tab.id))
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_h_0()
        .overflow_hidden()
        .child(list(tab.live_scroll.clone(), render_row).size_full())
}

fn render_add_block(max_w: f32, p: Palette, lang: Locale, cx: &Context<WorkspaceView>) -> Div {
    div()
        .w_full()
        .max_w(px(max_w))
        .px(px(36.))
        .pt(px(12.))
        .pb(px(64.))
        .child(
            div()
                .id("nib-live-add-block")
                .flex()
                .items_center()
                .justify_center()
                .w_full()
                .h(px(34.))
                .rounded(px(RADIUS_MD))
                .border_1()
                .border_color(alpha(p.border, 0.55))
                .cursor_pointer()
                .text_size(px(TEXT_XS))
                .text_color(p.muted)
                .hover(move |s| {
                    s.border_color(alpha(p.accent, 0.5))
                        .bg(alpha(p.hover, 0.5))
                        .text_color(p.accent)
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(tab) = this.active_tab_mut() {
                        tab.append_new_block("", window, cx);
                    }
                    cx.notify();
                }))
                .child(t(lang, Key::LiveAddBlock)),
        )
}

fn render_read_markdown(
    view: &WorkspaceView,
    tab_idx: usize,
    p: Palette,
    cx: &mut Context<WorkspaceView>,
) -> Stateful<Div> {
    let tab = &view.tabs[tab_idx];
    let max_w = view.settings.reading_max_width;
    let base_fs = view.settings.reading_font_size;
    let md_style = p.markdown_style(base_fs, cx);
    let base_dir = tab.base_dir();
    let weak = cx.entity().downgrade();

    let read_scroll = tab.read_scroll.clone();
    let tv = TextView::new(&tab.preview_state)
        .style(md_style)
        .selectable(true)
        .markdown_extensions(base::text::MarkdownExtensions::default().frontmatter())
        .plugin(FrontmatterPlugin)
        .image_source(move |uri| resolve_markdown_image(base_dir.clone(), uri))
        .on_reveal(move |line, _, _| {
            let viewport = read_scroll.bounds();
            let mut offset = read_scroll.offset();
            if line.bottom() > viewport.bottom() {
                offset.y -= line.bottom() - viewport.bottom();
            } else if line.top() < viewport.top() {
                offset.y += viewport.top() - line.top();
            }
            read_scroll.set_offset(offset);
        })
        .blockquote_style(
            StyleRefinement::default()
                .border_l(px(3.))
                .border_color(p.brand)
                .pl(px(14.))
                .py(px(4.))
                .bg(alpha(p.brand, if p.dark { 0.06 } else { 0.04 }))
                .rounded_r(px(RADIUS_MD)),
        )
        .on_task_toggle(move |ev, window, cx| {
            let ev_clone = ev.clone();
            if let Some(view) = weak.upgrade() {
                view.update(cx, |this, cx| {
                    if let Some(tab) = this.active_tab_mut() {
                        tab.toggle_task_checkbox(0, &ev_clone, window, cx);
                    }
                    cx.notify();
                });
            }
        });

    div()
        .id(("nib-read-scroll", tab.id))
        .track_scroll(&tab.read_scroll)
        .flex()
        .flex_col()
        .items_center()
        .flex_1()
        .w_full()
        .min_h_0()
        .overflow_y_scroll()
        .child(
            div()
                .w_full()
                .max_w(px(max_w))
                .px(px(40.))
                .py(px(32.))
                .text_size(px(base_fs))
                .line_height(relative(1.72))
                .text_color(p.text)
                .child(tv),
        )
}

fn render_split_markdown(
    view: &WorkspaceView,
    tab_idx: usize,
    p: Palette,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let tab = &view.tabs[tab_idx];
    let base_fs = view.settings.reading_font_size;
    let md_style = p.markdown_style(base_fs, cx);
    let base_dir = tab.base_dir();
    let weak = cx.entity().downgrade();

    let split_scroll = tab.split_scroll.clone();
    let preview = TextView::new(&tab.preview_state)
        .style(md_style)
        .selectable(true)
        .markdown_extensions(base::text::MarkdownExtensions::default().frontmatter())
        .plugin(FrontmatterPlugin)
        .image_source(move |uri| resolve_markdown_image(base_dir.clone(), uri))
        .on_reveal(move |line, _, _| {
            let viewport = split_scroll.bounds();
            let mut offset = split_scroll.offset();
            if line.bottom() > viewport.bottom() {
                offset.y -= line.bottom() - viewport.bottom();
            } else if line.top() < viewport.top() {
                offset.y += viewport.top() - line.top();
            }
            split_scroll.set_offset(offset);
        })
        .blockquote_style(
            StyleRefinement::default()
                .border_l(px(3.))
                .border_color(p.brand)
                .pl(px(14.))
                .py(px(4.))
                .bg(alpha(p.brand, if p.dark { 0.06 } else { 0.04 }))
                .rounded_r(px(RADIUS_MD)),
        )
        .on_task_toggle(move |ev, window, cx| {
            let ev_clone = ev.clone();
            if let Some(view) = weak.upgrade() {
                view.update(cx, |this, cx| {
                    if let Some(tab) = this.active_tab_mut() {
                        tab.toggle_task_checkbox(0, &ev_clone, window, cx);
                    }
                    cx.notify();
                });
            }
        });

    div()
        .flex()
        .flex_1()
        .w_full()
        .min_w_0()
        .min_h_0()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .border_r_1()
                .border_color(p.hairline())
                .child(
                    Editor::new(&tab.editor_state)
                        .appearance(false)
                        .bordered(false)
                        .text_size(px(view.settings.editor_font_size))
                        .h_full(),
                ),
        )
        .child(
            div()
                .id(("nib-split-preview", tab.id))
                .track_scroll(&tab.split_scroll)
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .px(px(28.))
                .py(px(24.))
                .text_size(px(base_fs))
                .line_height(relative(1.7))
                .text_color(p.text)
                .child(preview),
        )
}

fn render_source_editor(tab: &DocTab, _p: Palette, editor_font_size: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_w_0()
        .min_h_0()
        .child(
            Editor::new(&tab.editor_state)
                .appearance(false)
                .bordered(false)
                .text_size(px(editor_font_size))
                .h_full(),
        )
}

/// Virtualized viewer for oversized or over-budget files backed by Nib's sparse mmap index.
/// Uses a dual-axis `uniform_list` (unconstrained horizontal sizing) with a viewport-level
/// scrollbar so vertical wheel scrolling never leaks into horizontal drift.
fn render_large_file_view(tab: &DocTab, p: Palette, lang: Locale, window: &mut Window) -> Div {
    let Some(mmap) = tab.large_file.clone() else {
        return div();
    };
    let line_count = mmap.line_count();
    let mb = mmap.byte_len() as f64 / (1024.0 * 1024.0);
    let banner_text = fill(
        t(lang, Key::LargeFileBanner),
        &[
            ("size", &format!("{mb:.1} MB")),
            ("lines", &line_count.to_string()),
        ],
    );

    const LINE_H: f32 = 20.0;
    let base = tab.large_scroll.0.borrow().base_handle.clone();
    let bounds = base.bounds();
    let vp_h = f32::from(bounds.size.height).max(1.0) as f64;
    let vp_w_raw = f32::from(bounds.size.width);
    let vp_w = if vp_w_raw > 1.0 {
        vp_w_raw
    } else {
        (f32::from(window.viewport_size().width) * 0.6).max(1.0)
    };
    let scroll_top = (-f32::from(base.offset().y)).max(0.0) as f64;
    let content_h = line_count as f64 * LINE_H as f64;
    let visible = hscroll::visible_line_range(
        scroll_top,
        vp_h,
        content_h,
        0.0,
        false,
        line_count,
        hscroll::VIS_PAD_LINES,
    );
    let (ascii_w, cjk_w) = hscroll::char_metrics(window, FONT_MONO.into(), px(TEXT_XS));
    let mut max_line_px = 0.0f32;
    for line_idx in visible {
        let raw = mmap.line_text(line_idx);
        let clean = hscroll::sanitize_display_line(&raw);
        max_line_px = max_line_px.max(hscroll::line_display_px(&clean, ascii_w, cjk_w));
    }
    let width = (max_line_px + 64.0 + 12.0 + hscroll::H_PADDING_PX + 24.0).max(vp_w);

    let mmap_for_list = Arc::clone(&mmap);
    let list_el = uniform_list(
        ("nib-large-mmap", tab.id),
        line_count,
        move |range, _window, _cx| {
            range
                .map(|line_idx| {
                    let text = hscroll::sanitize_display_line(&mmap_for_list.line_text(line_idx));
                    div()
                        .flex()
                        .items_center()
                        .w(px(width))
                        .flex_none()
                        .h(px(LINE_H))
                        .pl(px(12.))
                        .pr(px(22.))
                        .gap(px(12.))
                        .font_family(FONT_MONO)
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .child(
                            div()
                                .flex_none()
                                .w(px(64.))
                                .text_right()
                                .text_color(p.faint)
                                .child((line_idx + 1).to_string()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .whitespace_nowrap()
                                .text_color(p.text)
                                .child(text),
                        )
                })
                .collect()
        },
    )
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .track_scroll(&tab.large_scroll)
    .flex_1()
    .min_h_0();

    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_h_0()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .bg(alpha(p.info, if p.dark { 0.14 } else { 0.08 }))
                .border_b_1()
                .border_color(alpha(p.info, 0.30))
                .child(glyph(Ico::Info, ICON_XS, p.info))
                .child(
                    div()
                        .text_size(px(TEXT_2XS))
                        .line_height(px(LINE_2XS))
                        .font_weight(WEIGHT_UI_LABEL)
                        .text_color(p.text)
                        .child(banner_text),
                ),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(list_el)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(hscroll::uniform_list_scrollbar(
                            &tab.large_scroll,
                            size(px(width), px(content_h as f32)),
                        )),
                ),
        )
}

fn block_kind_tag(kind: &BlockKind) -> SharedString {
    match kind {
        BlockKind::Frontmatter => "YAML".into(),
        BlockKind::Heading(n) => format!("H{n}").into(),
        BlockKind::CodeFence { lang } => {
            if lang.is_empty() {
                "CODE".into()
            } else {
                lang.to_uppercase().into()
            }
        }
        BlockKind::Blockquote => "QUOTE".into(),
        BlockKind::List => "LIST".into(),
        BlockKind::Table => "TABLE".into(),
        BlockKind::ThematicBreak => "HR".into(),
        BlockKind::Paragraph => "TEXT".into(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn source_and_split_editors_follow_editor_font_size() {
        let src = include_str!("live_view.rs");
        assert!(
            src.contains(concat!(
                ".text_size(px(view.settings.",
                "editor_font_size))"
            )),
            "split editor must apply the editor font size setting"
        );
        assert!(
            src.contains(concat!(".text_size(px(editor_", "font_size))")),
            "source editor must apply the editor font size setting"
        );
    }
}
