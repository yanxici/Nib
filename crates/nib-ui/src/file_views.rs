use std::sync::Arc;

use nib_app_core::{
    HexInspector, LoadPhase, LoadProgress, UnsupportedFileInfo, UnsupportedKind, classify_extension,
};
use nib_ui_kit::{
    i18n::{Key, Locale, fill, t},
    icons::{Ico, glyph},
    motion,
    primitives::{BadgeTone, badge_pill, empty_state, surface_card},
    theme::{
        ICON_SM, LINE_2XS, LINE_XS, Palette, RADIUS_MD, RADIUS_XL, TEXT_2XS, TEXT_3XS, TEXT_SM,
        TEXT_XS, WEIGHT_SEMIBOLD, WEIGHT_UI_LABEL, alpha,
    },
    ui_kit::*,
};

use crate::{doc_tab::DocTab, hscroll, workspace::WorkspaceView};

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.;
    const MB: f64 = 1024. * 1024.;
    const GB: f64 = 1024. * 1024. * 1024.;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn kind_icon(kind: UnsupportedKind) -> Ico {
    match kind {
        UnsupportedKind::WpsSpreadsheet | UnsupportedKind::OfficeExcel => Ico::FileSpreadsheet,
        UnsupportedKind::Image => Ico::FileImage,
        UnsupportedKind::Archive => Ico::FileArchive,
        UnsupportedKind::Executable | UnsupportedKind::Binary => Ico::Binary,
        _ => Ico::FileExclamationPoint,
    }
}

fn phase_label(lang: Locale, phase: LoadPhase) -> &'static str {
    match phase {
        LoadPhase::Inspecting => t(lang, Key::LoadingPhaseInspecting),
        LoadPhase::Reading => t(lang, Key::LoadingPhaseReading),
        LoadPhase::Decoding => t(lang, Key::LoadingPhaseDecoding),
        LoadPhase::Indexing => t(lang, Key::LoadingPhaseIndexing),
        LoadPhase::Done => t(lang, Key::LoadingTitle),
    }
}

pub fn render_loading_stage(
    tab: &DocTab,
    byte_len: u64,
    progress: &Arc<LoadProgress>,
    p: Palette,
    lang: Locale,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let mono_font = Palette::mono_font(cx);
    let target = progress.fraction();
    let smooth = motion::smooth_progress(format!("nib-load-smooth-{}", tab.id), target, window, cx);
    let shimmer = motion::loading_phase("nib-load-shimmer", true, window, cx);
    let reduce_motion = cx.reduce_motion();
    let phase = progress.phase();
    let total = progress.total().max(byte_len);
    let processed = progress.processed().min(total);
    let percent = (smooth * 100.0).round() as i32;
    let tab_id = tab.id;
    let icon = tab
        .path
        .as_deref()
        .and_then(classify_extension)
        .map(kind_icon)
        .unwrap_or(Ico::LoaderCircle);
    let pulse = if reduce_motion {
        1.0
    } else {
        0.55 + 0.45 * (shimmer * std::f32::consts::PI).sin()
    };
    let sheen_left = (shimmer * 1.12 - 0.12).clamp(0.0, 1.0);

    // Top edge 3px progress bar with smooth interpolation + sweeping sheen.
    let top_bar = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(3.))
        .bg(alpha(p.accent, 0.12))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(smooth.clamp(0.0, 1.0)))
                .bg(p.accent),
        )
        .when(!reduce_motion, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left(relative(sheen_left))
                    .h_full()
                    .w(px(72.))
                    .rounded_full()
                    .bg(alpha(white(), if p.dark { 0.32 } else { 0.38 })),
            )
        });

    let icon_el: AnyElement = if icon == Ico::LoaderCircle && !reduce_motion {
        component::spinner::Spinner::new()
            .small()
            .color(p.accent)
            .into_any_element()
    } else {
        glyph(icon, 20., p.accent).into_any_element()
    };

    let card = surface_card(p, RADIUS_XL)
        .flex()
        .flex_col()
        .w(px(440.))
        .max_w(relative(0.92))
        .p(px(22.))
        .gap(px(14.))
        .shadow(p.shadow_elevated())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(42.))
                        .rounded(px(RADIUS_MD + 2.))
                        .border_1()
                        .border_color(alpha(p.accent, 0.28))
                        .bg(alpha(p.accent, if p.dark { 0.14 } else { 0.08 }))
                        .opacity(pulse)
                        .child(icon_el),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(TEXT_SM))
                                .line_height(px(LINE_XS))
                                .font_weight(WEIGHT_SEMIBOLD)
                                .text_color(p.text)
                                .child(t(lang, Key::LoadingTitle)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(mono_font.clone())
                                .text_size(px(TEXT_2XS))
                                .line_height(px(LINE_2XS))
                                .text_color(p.muted)
                                .child(format!("{} · {}", tab.title, format_bytes(total))),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(TEXT_XS))
                .line_height(px(LINE_XS))
                .text_color(p.body)
                .child(phase_label(lang, phase)),
        )
        .child(
            Progress::new(("nib-load-progress", tab.id))
                .value(smooth * 100.0)
                .color(p.accent)
                .small(),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .font_family(mono_font)
                .text_size(px(TEXT_2XS))
                .line_height(px(LINE_2XS))
                .text_color(p.muted)
                .child(format!("{percent}%"))
                .child(format!(
                    "{} / {}",
                    format_bytes(processed),
                    format_bytes(total)
                )),
        )
        .child(
            div().flex().justify_end().child(
                Button::new(("nib-load-cancel", tab.id))
                    .ghost()
                    .small()
                    .label(t(lang, Key::LoadingCancel))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.cancel_loading_tab(tab_id, window, cx);
                    })),
            ),
        );

    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_h_0()
        .items_center()
        .justify_center()
        .child(top_bar)
        .child(card)
}

pub fn render_unsupported_stage(
    tab: &DocTab,
    info: &UnsupportedFileInfo,
    p: Palette,
    lang: Locale,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let mono_font = Palette::mono_font(cx);
    let (opacity, dy) = motion::fade_in_on_key("nib-unsupported-fade", tab.id, 3.0, window, cx);
    let kind = info.kind;
    let format_label = match lang {
        Locale::ZhCn => kind.format_label_zh(),
        Locale::EnUs => kind.format_label_en(),
    };
    let ext_display = if info.extension.is_empty() {
        kind.badge().to_owned()
    } else {
        format!(".{}", info.extension)
    };
    let desc = if kind.is_wps() {
        fill(
            t(lang, Key::UnsupportedWpsDesc),
            &[("format", format_label), ("ext", &ext_display)],
        )
    } else {
        fill(
            t(lang, Key::UnsupportedGenericDesc),
            &[("format", format_label)],
        )
    };
    let container_label = match lang {
        Locale::ZhCn => info.container.label_zh(),
        Locale::EnUs => info.container.label_en(),
    };
    let tab_id = tab.id;
    let path = tab.path.clone().unwrap_or_default();
    let path_open = path.clone();
    let path_reveal = path;

    let meta_cell = |label: &'static str, value: String, mono: bool| {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_w_0()
            .flex_1()
            .child(
                div()
                    .text_size(px(TEXT_3XS))
                    .line_height(px(LINE_2XS))
                    .text_color(p.faint)
                    .child(label),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(TEXT_2XS))
                    .line_height(px(LINE_2XS))
                    .text_color(p.text)
                    .when(mono, |d| d.font_family(mono_font.clone()))
                    .child(value),
            )
    };

    let card = surface_card(p, RADIUS_XL)
        .flex()
        .flex_col()
        .w(px(560.))
        .max_w_full()
        .p(px(22.))
        .gap(px(14.))
        .shadow(p.shadow_elevated())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(46.))
                        .rounded(px(RADIUS_MD + 3.))
                        .border_1()
                        .border_color(alpha(p.warning, 0.30))
                        .bg(alpha(p.warning, if p.dark { 0.14 } else { 0.08 }))
                        .child(glyph(kind_icon(kind), 22., p.warning)),
                )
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
                                        .text_size(px(TEXT_SM))
                                        .line_height(px(LINE_XS))
                                        .font_weight(WEIGHT_SEMIBOLD)
                                        .text_color(p.text)
                                        .child(t(lang, Key::UnsupportedTitle)),
                                )
                                .child(badge_pill(p, BadgeTone::Accent, kind.badge())),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(mono_font.clone())
                                .text_size(px(TEXT_2XS))
                                .line_height(px(LINE_2XS))
                                .text_color(p.muted)
                                .child(tab.title.clone()),
                        ),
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
                .items_start()
                .gap(px(12.))
                .p(px(12.))
                .rounded(px(RADIUS_MD))
                .border_1()
                .border_color(p.hairline())
                .bg(if p.dark {
                    alpha(p.chrome, 0.55)
                } else {
                    alpha(p.soft, 0.55)
                })
                .child(meta_cell(
                    t(lang, Key::UnsupportedMetaSize),
                    format_bytes(info.byte_len),
                    false,
                ))
                .child(meta_cell(
                    t(lang, Key::UnsupportedMetaContainer),
                    container_label.to_owned(),
                    false,
                ))
                .child(meta_cell(
                    t(lang, Key::UnsupportedMetaHeader),
                    if info.header_hex.is_empty() {
                        "—".to_owned()
                    } else {
                        info.header_hex.clone()
                    },
                    true,
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    Button::new(("unsupported-open-default", tab.id))
                        .primary()
                        .small()
                        .label(t(lang, Key::UnsupportedOpenDefault))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_path_external(&path_open, cx);
                        })),
                )
                .child(
                    Button::new(("unsupported-reveal", tab.id))
                        .outline()
                        .small()
                        .label(t(lang, Key::UnsupportedReveal))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reveal_path_in_explorer(&path_reveal, cx);
                        })),
                )
                .child(
                    Button::new(("unsupported-hex", tab.id))
                        .ghost()
                        .small()
                        .label(t(lang, Key::UnsupportedInspectHex))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.enter_hex_inspect(tab_id, cx);
                        })),
                ),
        );

    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(20.))
        .child(div().relative().top(dy).opacity(opacity).child(card))
}

fn hex_layout_widths(offset_digits: usize, char_w: f32) -> (f32, f32, f32, f32) {
    let cw = if char_w.is_finite() && char_w > 0. {
        char_w
    } else {
        7.5
    };
    let offset_w = (offset_digits.max(8) as f32 * cw + 8.).ceil();
    let hex_w = (48. * cw + 12.).ceil();
    let ascii_w = (16. * cw + 8.).ceil();
    // 12px horizontal padding on each side + two 12px column gaps = 48px.
    let total_w = 48. + offset_w + hex_w + ascii_w;
    (offset_w, hex_w, ascii_w, total_w)
}

pub fn render_hex_stage(
    tab: &DocTab,
    info: &UnsupportedFileInfo,
    hex: &Arc<HexInspector>,
    scroll: &UniformListScrollHandle,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let mono_font = Palette::mono_font(cx);
    let byte_len = hex.byte_len();
    let rows = hex.row_count();
    let offset_digits = if byte_len == 0 {
        8
    } else {
        format!("{:X}", byte_len - 1).len().max(8)
    };
    let banner = fill(
        t(lang, Key::HexBanner),
        &[
            ("size", &format_bytes(byte_len as u64)),
            ("rows", &rows.to_string()),
        ],
    );
    let tab_id = tab.id;
    let path = tab.path.clone().unwrap_or_default();
    let badge = info.kind.badge();
    const ROW_H: f32 = 20.0;

    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .px(px(12.))
        .py(px(6.))
        .bg(alpha(p.info, if p.dark { 0.14 } else { 0.08 }))
        .border_b_1()
        .border_color(alpha(p.info, 0.30))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .flex_1()
                .child(glyph(Ico::Binary, ICON_SM, p.info))
                .child(badge_pill(p, BadgeTone::Accent, badge))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(TEXT_2XS))
                        .line_height(px(LINE_2XS))
                        .font_weight(WEIGHT_UI_LABEL)
                        .text_color(p.text)
                        .child(banner.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .child(
                    Button::new(("hex-back", tab.id))
                        .ghost()
                        .small()
                        .label(t(lang, Key::HexBackToCard))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.exit_hex_inspect(tab_id, cx);
                        })),
                )
                .child(
                    Button::new(("hex-open-default", tab.id))
                        .ghost()
                        .small()
                        .label(t(lang, Key::UnsupportedOpenDefault))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_path_external(&path, cx);
                        })),
                ),
        );

    let body = if rows == 0 {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(empty_state(p, Ico::Binary, format_bytes(0), banner))
    } else {
        let hex_for_list = Arc::clone(hex);
        let (_, _, _, scrollbar_w) = hex_layout_widths(offset_digits, (TEXT_XS * 0.78).max(9.0));
        let list = uniform_list(("nib-hex-list", tab.id), rows, move |range, window, _cx| {
            let (char_w, _) = hscroll::char_metrics(window, mono_font.clone(), px(TEXT_XS));
            let (offset_w, hex_w, ascii_w, row_w) = hex_layout_widths(offset_digits, char_w);
            range
                .map(|row| {
                    let r = hex_for_list.format_row(row);
                    div()
                        .flex()
                        .items_center()
                        .w(px(row_w))
                        .flex_none()
                        .h(px(ROW_H))
                        .px(px(12.))
                        .gap(px(12.))
                        .font_family(mono_font.clone())
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .child(
                            div()
                                .flex_none()
                                .w(px(offset_w))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(p.faint)
                                .child(r.offset),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(hex_w))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(p.text)
                                .child(r.hex),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(ascii_w))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(p.body)
                                .child(r.ascii),
                        )
                })
                .collect()
        })
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(scroll)
        .flex_1()
        .min_h_0();

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(hscroll::uniform_list_scrollbar(
                        scroll,
                        size(px(scrollbar_w), px(rows as f32 * ROW_H)),
                    )),
            )
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_h_0()
        .child(header)
        .child(body)
}
