use nib_ui_kit::{
    i18n::{Key, Locale, t},
    icons::{Ico, glyph},
    motion,
    shortcuts::{ActionId, effective},
    theme::{
        ACTIVITY_BAR_W, ACTIVITY_ITEM_H, ACTIVITY_TILE, ICON_ACTIVITY, Palette, RADIUS_LG, alpha,
    },
    ui_kit::*,
};

use crate::workspace::{LeftPanel, WorkspaceView};

const INDICATOR_H: f32 = 18.;
const INDICATOR_OFFSET_Y: f32 = (ACTIVITY_ITEM_H - INDICATOR_H) / 2.;

fn slot(
    id: &'static str,
    p: Palette,
    active: bool,
    button: Button,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let t_val = motion::transition_f32(
        (id, "active"),
        if active { 1.0 } else { 0.0 },
        motion::transition_fast(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let shadow: Vec<BoxShadow> = p
        .shadow_card()
        .into_iter()
        .map(|mut s| {
            s.color = alpha(s.color, s.color.a * t_val);
            s
        })
        .collect();

    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(ACTIVITY_ITEM_H))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(ACTIVITY_TILE))
                .rounded(px(RADIUS_LG - 1.))
                .border_1()
                .border_color(alpha(
                    if p.dark { p.accent } else { p.border },
                    if p.dark { 0.34 * t_val } else { 0.85 * t_val },
                ))
                .bg(if p.dark {
                    alpha(p.accent, 0.14 * t_val)
                } else {
                    alpha(p.raised, t_val)
                })
                .when(t_val > 0.05 && !p.dark, |d| d.shadow(shadow))
                .child(button),
        )
}

fn rail_button(id: &'static str, ico: Ico, tip: impl Into<SharedString>, color: Hsla) -> Button {
    let tip = tip.into();
    Button::new(id)
        .ghost()
        .w_full()
        .h_full()
        .p_0()
        .child(glyph(ico, ICON_ACTIVITY, color))
        .accessibility_label(tip.clone())
        .tooltip(tip)
}

fn indicator_bar(p: Palette, top_y: f32, opacity: f32) -> Div {
    div()
        .absolute()
        .left(px(1.))
        .top(px(top_y))
        .w(px(2.5))
        .h(px(INDICATOR_H))
        .rounded_full()
        .bg(p.brand)
        .opacity(opacity.clamp(0.0, 1.0))
}

pub fn render_activity_bar(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let active_panel = view.left_panel;
    let active_idx = match active_panel {
        Some(LeftPanel::Files) => Some(0usize),
        Some(LeftPanel::Outline) => Some(1usize),
        Some(LeftPanel::Search) => Some(2usize),
        None => None,
    };

    let target_y = active_idx.map(|i| i as f32 * ACTIVITY_ITEM_H + INDICATOR_OFFSET_Y);
    let remembered = motion::remember_f32("nib-act-y", target_y, INDICATOR_OFFSET_Y, window, cx);
    let ind_y: Pixels = motion::slide_px(
        "nib-act-slide",
        remembered,
        motion::SPRING_INDICATOR,
        true,
        window,
        cx,
    );
    let ind_op = motion::transition_f32(
        "nib-act-op",
        if active_idx.is_some() { 1.0 } else { 0.0 },
        motion::transition_fast(),
        window,
        cx,
    );

    let files_active = active_panel == Some(LeftPanel::Files);
    let outline_active = active_panel == Some(LeftPanel::Outline);
    let search_active = active_panel == Some(LeftPanel::Search);

    let btn_files = rail_button(
        "act-files",
        Ico::FolderTree,
        t(lang, Key::NavFiles),
        if files_active { p.accent } else { p.muted },
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.toggle_left_panel(LeftPanel::Files, window, cx);
    }));

    let btn_outline = rail_button(
        "act-outline",
        Ico::ListTree,
        t(lang, Key::NavOutline),
        if outline_active { p.accent } else { p.muted },
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.toggle_left_panel(LeftPanel::Outline, window, cx);
    }));

    let btn_search = rail_button(
        "act-search",
        Ico::Search,
        t(lang, Key::NavSearch),
        if search_active { p.accent } else { p.muted },
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.toggle_left_panel(LeftPanel::Search, window, cx);
    }));

    let settings_tip = format!(
        "{}  {}",
        t(lang, Key::NavSettings),
        effective(&view.settings.shortcuts, ActionId::OpenSettings)
    );
    let btn_settings = rail_button(
        "act-settings",
        Ico::Settings,
        settings_tip,
        if view.settings_open {
            p.accent
        } else {
            p.muted
        },
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.toggle_settings(window, cx);
    }));

    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(ACTIVITY_BAR_W))
        .h_full()
        .bg(p.glass_chrome)
        .border_r_1()
        .border_color(p.hairline())
        .py_1()
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .w_full()
                .when(ind_op > 0.01, |d| {
                    d.child(indicator_bar(p, f32::from(ind_y), ind_op))
                })
                .child(slot(
                    "nib-slot-files",
                    p,
                    files_active,
                    btn_files,
                    window,
                    cx,
                ))
                .child(slot(
                    "nib-slot-outline",
                    p,
                    outline_active,
                    btn_outline,
                    window,
                    cx,
                ))
                .child(slot(
                    "nib-slot-search",
                    p,
                    search_active,
                    btn_search,
                    window,
                    cx,
                )),
        )
        .child(div().flex_1())
        .child(div().flex_none().mx_3().my_1().h(px(1.)).bg(p.soft))
        .child(slot(
            "nib-slot-settings",
            p,
            view.settings_open,
            btn_settings,
            window,
            cx,
        ))
}
