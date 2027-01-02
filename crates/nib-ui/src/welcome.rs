use std::cell::RefCell;
use std::collections::HashMap;

use nib_ui_kit::{
    brand_mark::{BrandVariant, brand_mark},
    i18n::{Key, Locale, t},
    icons::{Ico, glyph},
    motion,
    primitives::{BadgeTone, badge_pill, stage_glow, surface_card},
    shortcuts::{ActionId, effective},
    theme::{
        ICON_MD, LINE_2XS, LINE_LG, LINE_SM, LINE_XS, Palette, RADIUS_XL, TEXT_2XS, TEXT_LG,
        TEXT_SM, TEXT_XS, WEIGHT_SEMIBOLD, WEIGHT_UI_LABEL, WELCOME_BRAND, WELCOME_COLUMN_MAX,
        WELCOME_RECENT_H, alpha,
    },
    ui_kit::*,
};

use crate::workspace::WorkspaceView;

fn welcome_scroll_handle(entity_id: EntityId) -> ScrollHandle {
    thread_local! {
        static HANDLES: RefCell<HashMap<EntityId, ScrollHandle>> = RefCell::new(HashMap::new());
    }
    HANDLES.with_borrow_mut(|map| {
        if let Some(handle) = map.get(&entity_id) {
            return handle.clone();
        }
        if map.len() >= 8 {
            map.clear();
        }
        let handle = ScrollHandle::new();
        map.insert(entity_id, handle.clone());
        handle
    })
}

fn recent_file_badge(path: &std::path::Path, is_md: bool) -> String {
    if is_md {
        return "MD".to_owned();
    }
    if let Some(kind) = nib_app_core::classify_extension(path) {
        return kind.badge().to_owned();
    }
    path.extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| !ext.is_empty())
        .map(|ext| ext.to_ascii_uppercase())
        .unwrap_or_else(|| "FILE".to_owned())
}

fn quick_card(
    id: &'static str,
    p: Palette,
    ico: Ico,
    title: &'static str,
    desc: &'static str,
    kbd: &str,
    primary: bool,
) -> Stateful<Div> {
    let kbd: SharedString = kbd.to_owned().into();
    surface_card(p, RADIUS_XL)
        .id(id)
        .flex()
        .flex_1()
        .min_w(px(220.))
        .items_center()
        .gap(px(12.))
        .p(px(14.))
        .cursor_pointer()
        .when(primary, |d| {
            d.border_color(alpha(p.accent, if p.dark { 0.40 } else { 0.32 }))
        })
        .hover(move |s| {
            s.border_color(alpha(p.accent, 0.55))
                .bg(if p.dark { alpha(p.hover, 0.9) } else { p.hover })
                .shadow(p.shadow_soft())
        })
        .active(move |s| s.bg(p.selected).border_color(p.accent))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(34.))
                .rounded(px(9.))
                .bg(alpha(
                    if primary { p.brand } else { p.accent },
                    if p.dark { 0.14 } else { 0.10 },
                ))
                .child(glyph(
                    ico,
                    ICON_MD,
                    if primary { p.brand } else { p.accent },
                )),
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
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(TEXT_SM))
                                .line_height(px(LINE_SM))
                                .font_weight(if primary {
                                    WEIGHT_SEMIBOLD
                                } else {
                                    WEIGHT_UI_LABEL
                                })
                                .text_color(p.text)
                                .child(title),
                        )
                        .when(!kbd.is_empty(), |d| {
                            d.child(badge_pill(p, BadgeTone::Kbd, kbd.clone()))
                        }),
                )
                .child(
                    div()
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .text_color(p.muted)
                        .child(desc),
                ),
        )
}

pub fn render_welcome(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Stateful<Div> {
    let mono_font = Palette::mono_font(cx);
    let scroll = welcome_scroll_handle(cx.entity_id());
    let recent = &view.session.recent_files;

    let hero = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .text_center()
        .child(brand_mark(p, WELCOME_BRAND, BrandVariant::Solid))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(TEXT_LG))
                        .line_height(px(LINE_LG))
                        .font_weight(WEIGHT_SEMIBOLD)
                        .text_color(p.text)
                        .child(t(lang, Key::AppName)),
                )
                .child(badge_pill(
                    p,
                    BadgeTone::VersionPill,
                    concat!("v", env!("CARGO_PKG_VERSION")),
                )),
        )
        .child(
            div()
                .max_w(px(560.))
                .text_size(px(TEXT_XS))
                .line_height(px(LINE_XS + 2.))
                .text_color(p.muted)
                .child(t(lang, Key::WelcomeHeroDesc)),
        );

    let new_kbd = effective(&view.settings.shortcuts, ActionId::NewDoc);
    let open_kbd = effective(&view.settings.shortcuts, ActionId::OpenFile);

    let bento_row1 = div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap(px(10.))
        .child(
            quick_card(
                "w-new",
                p,
                Ico::FilePlus,
                t(lang, Key::WelcomeQuickNew),
                t(lang, Key::WelcomeQuickNewDesc),
                &new_kbd,
                true,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.new_document(window, cx);
            })),
        )
        .child(
            quick_card(
                "w-sample",
                p,
                Ico::BookOpen,
                t(lang, Key::WelcomeQuickSample),
                t(lang, Key::WelcomeQuickSampleDesc),
                "",
                false,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_sample_guide(window, cx);
            })),
        );

    let bento_row2 = div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap(px(10.))
        .child(
            quick_card(
                "w-open",
                p,
                Ico::FileText,
                t(lang, Key::WelcomeQuickOpen),
                t(lang, Key::WelcomeQuickOpenDesc),
                &open_kbd,
                false,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.prompt_open_file(window, cx);
            })),
        )
        .child(
            quick_card(
                "w-folder",
                p,
                Ico::FolderOpen,
                t(lang, Key::WelcomeQuickFolder),
                t(lang, Key::WelcomeQuickFolderDesc),
                "",
                false,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.prompt_open_folder(window, cx);
            })),
        );

    let recent_section = {
        let mut card = surface_card(p, RADIUS_XL)
            .flex()
            .flex_col()
            .w_full()
            .overflow_hidden();

        if recent.is_empty() {
            card = card.child(
                div()
                    .px_4()
                    .py_5()
                    .text_center()
                    .text_size(px(TEXT_XS))
                    .line_height(px(LINE_XS))
                    .text_color(p.muted)
                    .child(t(lang, Key::WelcomeRecentEmpty)),
            );
        } else {
            for (idx, path) in recent.iter().take(6).enumerate() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let full = path.display().to_string();
                let is_md = nib_app_core::is_markdown_path(Some(path));
                let open_path = path.clone();

                card = card.child(
                    div()
                        .id(("welcome-recent", idx))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(WELCOME_RECENT_H))
                        .px(px(12.))
                        .when(idx > 0, |d| d.border_t_1().border_color(p.soft))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_file_path(open_path.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(px(26.))
                                .rounded(px(7.))
                                .bg(alpha(
                                    if is_md { p.brand } else { p.muted },
                                    if p.dark { 0.14 } else { 0.10 },
                                ))
                                .child(glyph(
                                    if is_md { Ico::BookOpen } else { Ico::FileText },
                                    13.,
                                    if is_md { p.brand } else { p.muted },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(TEXT_SM))
                                        .line_height(px(LINE_SM))
                                        .font_weight(WEIGHT_UI_LABEL)
                                        .text_color(p.text)
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(mono_font.clone())
                                        .text_size(px(TEXT_2XS))
                                        .line_height(px(LINE_2XS))
                                        .text_color(p.muted)
                                        .child(full),
                                ),
                        )
                        .child(badge_pill(
                            p,
                            if is_md {
                                BadgeTone::Accent
                            } else {
                                BadgeTone::Subtle
                            },
                            recent_file_badge(path, is_md),
                        )),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(2.))
                    .child(glyph(Ico::Clock3, 13., p.muted))
                    .child(
                        div()
                            .text_size(px(TEXT_XS))
                            .line_height(px(LINE_XS))
                            .font_weight(WEIGHT_UI_LABEL)
                            .text_color(p.muted)
                            .child(t(lang, Key::WelcomeRecentTitle)),
                    ),
            )
            .child(card)
    };

    div()
        .id("nib-welcome-root")
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .bg(p.surface)
        .child(
            div()
                .id("nib-welcome-scroll")
                .track_scroll(&scroll)
                .relative()
                .flex()
                .flex_col()
                .items_center()
                .flex_1()
                .w_full()
                .h_full()
                .overflow_y_scroll()
                .child(stage_glow(p))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .items_center()
                        .w_full()
                        .max_w(px(WELCOME_COLUMN_MAX))
                        .px(px(24.))
                        .py(px(44.))
                        .gap(px(20.))
                        .child(motion::rise_in_checked("welcome-hero", hero, 0, cx))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .gap(px(10.))
                                .child(motion::rise_in_checked(
                                    "welcome-actions",
                                    bento_row1,
                                    25,
                                    cx,
                                ))
                                .child(motion::rise_in_checked("welcome-open", bento_row2, 50, cx)),
                        )
                        .child(motion::rise_in_checked(
                            "welcome-recent",
                            recent_section,
                            75,
                            cx,
                        )),
                ),
        )
        .child(
            div().absolute().inset_0().child(
                Scrollbar::vertical(&scroll)
                    .id("nib-welcome-scrollbar")
                    .mode(ScrollbarMode::Always),
            ),
        )
}
