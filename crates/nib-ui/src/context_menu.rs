use std::path::PathBuf;

use nib_ui_kit::{
    i18n::{Key, Locale, fill, t},
    icons::{Ico, glyph},
    motion,
    primitives::surface_card,
    theme::{
        ICON_MD, ICON_SM, LINE_XS, Palette, RADIUS_MD, RADIUS_XL, TEXT_2XS, TEXT_SM, TEXT_XS,
        WEIGHT_SEMIBOLD, alpha,
    },
    ui_kit::*,
};

use crate::{doc_tab::DocTab, workspace::WorkspaceView};

pub(crate) const CONTEXT_MENU_W: f32 = 224.;
pub(crate) const CONTEXT_MENU_ITEM_H: f32 = 30.;
pub(crate) const CONTEXT_MENU_SEP_H: f32 = 9.;
pub(crate) const CONTEXT_MENU_PAD: f32 = 5.;
pub(crate) const CONTEXT_MENU_MARGIN: f32 = 8.;

/// Target that triggered the floating context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextMenuTarget {
    File(PathBuf),
    Folder(PathBuf),
    WorkspaceRoot(PathBuf),
    Tab { tab_id: u64, path: Option<PathBuf> },
    TabBar,
}

/// Snapshot of tab-strip state used to enable/disable relative tab menu actions.
#[derive(Clone, Debug, Default)]
pub(crate) struct TabBarCaps {
    pub tab_count: usize,
    pub tab_index: Option<usize>,
    pub has_saved: bool,
    pub title: String,
}

impl TabBarCaps {
    pub(crate) fn from_tabs(tabs: &[DocTab], target: &ContextMenuTarget) -> Self {
        let tab_count = tabs.len();
        let has_saved = tabs.iter().any(|t| !t.dirty);
        let (tab_index, title) = match target {
            ContextMenuTarget::Tab { tab_id, .. } => {
                if let Some((idx, tab)) = tabs.iter().enumerate().find(|(_, t)| t.id == *tab_id) {
                    (Some(idx), tab.title.clone())
                } else {
                    (None, String::new())
                }
            }
            _ => (None, String::new()),
        };
        Self {
            tab_count,
            tab_index,
            has_saved,
            title,
        }
    }
}

/// Active floating context menu state.
#[derive(Clone, Debug)]
pub struct ContextMenuState {
    pub target: ContextMenuTarget,
    pub position: Point<Pixels>,
    pub seq: u64,
}

/// Active file-management dialog state (Rename, New File, New Folder, Delete Confirm).
#[derive(Clone)]
pub enum FileDialogState {
    CreateFile {
        dir: PathBuf,
        input: Entity<InputState>,
        error: Option<String>,
    },
    CreateFolder {
        dir: PathBuf,
        input: Entity<InputState>,
        error: Option<String>,
    },
    Rename {
        path: PathBuf,
        is_dir: bool,
        input: Entity<InputState>,
        error: Option<String>,
    },
    ConfirmDelete {
        path: PathBuf,
        name: String,
        is_dir: bool,
        has_dirty_tabs: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    OpenFile(PathBuf),
    OpenDefault(PathBuf),
    Reveal(PathBuf),
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Refresh,
    Rename(PathBuf, bool),
    CopyPath(PathBuf),
    CopyText(String),
    Delete(PathBuf, bool),
    CloseTab(u64),
    CloseOtherTabs(u64),
    CloseTabsLeft(u64),
    CloseTabsRight(u64),
    CloseSavedTabs,
    CloseAllTabs,
    NewDoc,
    OpenFileDialog,
}

struct MenuItemDef {
    label: String,
    ico: Ico,
    danger: bool,
    disabled: bool,
    action: MenuAction,
}

enum MenuEntry {
    Item(MenuItemDef),
    Separator,
}

fn item(label: Key, ico: Ico, lang: Locale, action: MenuAction) -> MenuEntry {
    MenuEntry::Item(MenuItemDef {
        label: t(lang, label).to_owned(),
        ico,
        danger: false,
        disabled: false,
        action,
    })
}

fn item_if(label: Key, ico: Ico, lang: Locale, enabled: bool, action: MenuAction) -> MenuEntry {
    MenuEntry::Item(MenuItemDef {
        label: t(lang, label).to_owned(),
        ico,
        danger: false,
        disabled: !enabled,
        action,
    })
}

fn danger_item(label: Key, ico: Ico, lang: Locale, action: MenuAction) -> MenuEntry {
    MenuEntry::Item(MenuItemDef {
        label: t(lang, label).to_owned(),
        ico,
        danger: true,
        disabled: false,
        action,
    })
}

fn context_menu_entries(
    target: &ContextMenuTarget,
    lang: Locale,
    caps: &TabBarCaps,
) -> Vec<MenuEntry> {
    match target {
        ContextMenuTarget::File(path) => vec![
            item(
                Key::CtxOpen,
                Ico::FileText,
                lang,
                MenuAction::OpenFile(path.clone()),
            ),
            item(
                Key::CtxOpenDefault,
                Ico::ExternalLink,
                lang,
                MenuAction::OpenDefault(path.clone()),
            ),
            item(
                Key::CtxRevealInExplorer,
                Ico::FolderOpen,
                lang,
                MenuAction::Reveal(path.clone()),
            ),
            MenuEntry::Separator,
            item(
                Key::CtxRename,
                Ico::Pencil,
                lang,
                MenuAction::Rename(path.clone(), false),
            ),
            item(
                Key::CtxCopyPath,
                Ico::Copy,
                lang,
                MenuAction::CopyPath(path.clone()),
            ),
            MenuEntry::Separator,
            danger_item(
                Key::CtxDelete,
                Ico::Trash,
                lang,
                MenuAction::Delete(path.clone(), false),
            ),
        ],
        ContextMenuTarget::Folder(path) => vec![
            item(
                Key::CtxNewFile,
                Ico::FilePlus,
                lang,
                MenuAction::NewFile(path.clone()),
            ),
            item(
                Key::CtxNewFolder,
                Ico::FolderPlus,
                lang,
                MenuAction::NewFolder(path.clone()),
            ),
            item(
                Key::CtxRevealInExplorer,
                Ico::FolderOpen,
                lang,
                MenuAction::Reveal(path.clone()),
            ),
            MenuEntry::Separator,
            item(
                Key::CtxRename,
                Ico::Pencil,
                lang,
                MenuAction::Rename(path.clone(), true),
            ),
            item(
                Key::CtxCopyPath,
                Ico::Copy,
                lang,
                MenuAction::CopyPath(path.clone()),
            ),
            MenuEntry::Separator,
            danger_item(
                Key::CtxDelete,
                Ico::Trash,
                lang,
                MenuAction::Delete(path.clone(), true),
            ),
        ],
        ContextMenuTarget::WorkspaceRoot(root) => vec![
            item(
                Key::CtxNewFile,
                Ico::FilePlus,
                lang,
                MenuAction::NewFile(root.clone()),
            ),
            item(
                Key::CtxNewFolder,
                Ico::FolderPlus,
                lang,
                MenuAction::NewFolder(root.clone()),
            ),
            item(Key::CtxRefresh, Ico::RefreshCw, lang, MenuAction::Refresh),
            item(
                Key::CtxRevealInExplorer,
                Ico::FolderOpen,
                lang,
                MenuAction::Reveal(root.clone()),
            ),
        ],
        ContextMenuTarget::Tab { tab_id, path } => {
            let has_left = caps.tab_index.is_some_and(|i| i > 0);
            let has_right = caps.tab_index.is_some_and(|i| i + 1 < caps.tab_count);
            let has_others = caps.tab_count > 1;
            let file_name = path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| caps.title.clone());

            let mut entries = vec![
                item(
                    Key::CtxCloseTab,
                    Ico::X,
                    lang,
                    MenuAction::CloseTab(*tab_id),
                ),
                item_if(
                    Key::CtxCloseOtherTabs,
                    Ico::X,
                    lang,
                    has_others,
                    MenuAction::CloseOtherTabs(*tab_id),
                ),
                item_if(
                    Key::CtxCloseTabsLeft,
                    Ico::X,
                    lang,
                    has_left,
                    MenuAction::CloseTabsLeft(*tab_id),
                ),
                item_if(
                    Key::CtxCloseTabsRight,
                    Ico::X,
                    lang,
                    has_right,
                    MenuAction::CloseTabsRight(*tab_id),
                ),
                item_if(
                    Key::CtxCloseSavedTabs,
                    Ico::Check,
                    lang,
                    caps.has_saved,
                    MenuAction::CloseSavedTabs,
                ),
                item_if(
                    Key::CtxCloseAllTabs,
                    Ico::Trash,
                    lang,
                    caps.tab_count > 0,
                    MenuAction::CloseAllTabs,
                ),
            ];
            if let Some(path) = path {
                entries.push(MenuEntry::Separator);
                entries.push(item(
                    Key::CtxOpenDefault,
                    Ico::ExternalLink,
                    lang,
                    MenuAction::OpenDefault(path.clone()),
                ));
                entries.push(item(
                    Key::CtxRevealInExplorer,
                    Ico::FolderOpen,
                    lang,
                    MenuAction::Reveal(path.clone()),
                ));
                entries.push(item(
                    Key::CtxCopyPath,
                    Ico::Copy,
                    lang,
                    MenuAction::CopyPath(path.clone()),
                ));
            }
            if !file_name.is_empty() {
                if path.is_none() {
                    entries.push(MenuEntry::Separator);
                }
                entries.push(item(
                    Key::CtxCopyFileName,
                    Ico::Copy,
                    lang,
                    MenuAction::CopyText(file_name),
                ));
            }
            entries
        }
        ContextMenuTarget::TabBar => {
            let mut entries = vec![
                item(Key::CtxNewDoc, Ico::FilePlus, lang, MenuAction::NewDoc),
                item(
                    Key::CtxOpenFile,
                    Ico::FolderOpen,
                    lang,
                    MenuAction::OpenFileDialog,
                ),
            ];
            if caps.tab_count > 0 {
                entries.push(MenuEntry::Separator);
                entries.push(item_if(
                    Key::CtxCloseSavedTabs,
                    Ico::Check,
                    lang,
                    caps.has_saved,
                    MenuAction::CloseSavedTabs,
                ));
                entries.push(item(
                    Key::CtxCloseAllTabs,
                    Ico::Trash,
                    lang,
                    MenuAction::CloseAllTabs,
                ));
            }
            entries
        }
    }
}

/// Estimated menu footprint used for viewport clamping (and render sizing).
pub(crate) fn context_menu_size(
    target: &ContextMenuTarget,
    lang: Locale,
    caps: &TabBarCaps,
) -> (f32, f32) {
    let entries = context_menu_entries(target, lang, caps);
    let mut height = CONTEXT_MENU_PAD * 2.;
    for entry in &entries {
        height += match entry {
            MenuEntry::Item(_) => CONTEXT_MENU_ITEM_H,
            MenuEntry::Separator => CONTEXT_MENU_SEP_H,
        };
    }
    (CONTEXT_MENU_W, height)
}

/// Clamps the requested anchor point so the menu stays fully inside the viewport.
pub(crate) fn clamp_menu_position(
    position: Point<Pixels>,
    menu_w: f32,
    menu_h: f32,
    viewport: Size<Pixels>,
) -> Point<Pixels> {
    let vw = f32::from(viewport.width);
    let vh = f32::from(viewport.height);
    let max_x = (vw - menu_w - CONTEXT_MENU_MARGIN).max(CONTEXT_MENU_MARGIN);
    let max_y = (vh - menu_h - CONTEXT_MENU_MARGIN).max(CONTEXT_MENU_MARGIN);
    let x = f32::from(position.x).clamp(CONTEXT_MENU_MARGIN, max_x);
    let y = f32::from(position.y).clamp(CONTEXT_MENU_MARGIN, max_y);
    point(px(x), px(y))
}

#[cfg(test)]
pub(crate) fn context_menu_actions(
    target: &ContextMenuTarget,
    lang: Locale,
    caps: &TabBarCaps,
) -> Vec<(MenuAction, bool)> {
    context_menu_entries(target, lang, caps)
        .into_iter()
        .filter_map(|e| match e {
            MenuEntry::Item(def) => Some((def.action, !def.disabled)),
            MenuEntry::Separator => None,
        })
        .collect()
}

pub fn render_context_menu(
    view: &WorkspaceView,
    menu: &ContextMenuState,
    p: Palette,
    lang: Locale,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let caps = TabBarCaps::from_tabs(&view.tabs, &menu.target);
    let entries = context_menu_entries(&menu.target, lang, &caps);
    let viewport = window.viewport_size();
    let (menu_w, menu_h) = context_menu_size(&menu.target, lang, &caps);
    let clamped = clamp_menu_position(menu.position, menu_w, menu_h, viewport);
    let max_h = (f32::from(viewport.height) - CONTEXT_MENU_MARGIN * 2.).max(80.);
    let max_w = (f32::from(viewport.width) - CONTEXT_MENU_MARGIN * 2.).max(140.);
    let (opacity, dy) = motion::fade_in_on_key("nib-ctx-menu-fade", menu.seq, 4.0, window, cx);

    let mut panel = surface_card(p, RADIUS_MD + 2.)
        .id(("nib-ctx-menu-panel", menu.seq))
        .flex()
        .flex_col()
        .w(px(CONTEXT_MENU_W.min(max_w)))
        .max_h(px(max_h))
        .overflow_y_scroll()
        .p(px(CONTEXT_MENU_PAD))
        .shadow(p.shadow_elevated())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation());

    for (idx, entry) in entries.into_iter().enumerate() {
        match entry {
            MenuEntry::Separator => {
                panel = panel.child(
                    div()
                        .flex_none()
                        .h(px(1.))
                        .mx(px(6.))
                        .my(px((CONTEXT_MENU_SEP_H - 1.) / 2.))
                        .bg(alpha(p.border, 0.55)),
                );
            }
            MenuEntry::Item(MenuItemDef {
                label,
                ico,
                danger,
                disabled,
                action,
            }) => {
                let item_id = menu.seq.wrapping_mul(64).wrapping_add(idx as u64);
                let fg = if disabled {
                    p.faint
                } else if danger {
                    p.danger
                } else {
                    p.body
                };
                let ico_color = if disabled {
                    p.faint
                } else if danger {
                    p.danger
                } else {
                    p.muted
                };
                let mut row = div()
                    .id(("ctx-menu-item", item_id))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(CONTEXT_MENU_ITEM_H))
                    .px(px(9.))
                    .rounded(px(RADIUS_MD))
                    .text_size(px(TEXT_XS))
                    .line_height(px(LINE_XS))
                    .text_color(fg);
                if !disabled {
                    row = row
                        .cursor_pointer()
                        .hover(move |s| {
                            let s = s.bg(if danger {
                                alpha(p.danger, 0.14)
                            } else {
                                p.hover
                            });
                            if danger {
                                s.text_color(p.danger)
                            } else {
                                s.text_color(p.text)
                            }
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_context_menu(cx);
                            this.run_menu_action(action.clone(), window, cx);
                        }));
                }
                panel = panel.child(row.child(glyph(ico, 13., ico_color)).child(label));
            }
        }
    }

    let backdrop = div()
        .id("nib-ctx-menu-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.close_context_menu(cx)),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| this.close_context_menu(cx)),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(|this, _, _, cx| this.close_context_menu(cx)),
        );

    div().child(backdrop).child(
        div()
            .absolute()
            .left(px(f32::from(clamped.x)))
            .top(px(f32::from(clamped.y) + f32::from(dy)))
            .opacity(opacity)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(panel),
    )
}

fn dialog_error_row(p: Palette, msg: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(glyph(Ico::CircleAlert, ICON_SM, p.danger))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(TEXT_2XS))
                .text_color(p.danger)
                .child(msg),
        )
}

fn dialog_buttons(
    _p: Palette,
    lang: Locale,
    confirm_label: Key,
    confirm_danger: bool,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let confirm_btn = if confirm_danger {
        Button::new("file-dialog-confirm")
            .danger()
            .small()
            .label(t(lang, confirm_label))
            .on_click(on_confirm)
    } else {
        Button::new("file-dialog-confirm")
            .primary()
            .small()
            .label(t(lang, confirm_label))
            .on_click(on_confirm)
    };
    div()
        .flex()
        .justify_end()
        .gap(px(8.))
        .child(
            Button::new("file-dialog-cancel")
                .ghost()
                .small()
                .label(t(lang, Key::UnsavedCancel))
                .on_click(cx.listener(|this, _, _, cx| this.close_file_dialog(cx))),
        )
        .child(confirm_btn)
}

#[allow(clippy::too_many_arguments)]
pub fn render_file_dialog(
    _view: &WorkspaceView,
    dialog: &FileDialogState,
    p: Palette,
    lang: Locale,
    progress: f32,
    interactive: bool,
    _window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Stateful<Div> {
    let opacity = progress;
    let lift = px((1.0 - progress) * 8.0);

    let card: Div = match dialog {
        FileDialogState::CreateFile { input, error, .. } => {
            let mut card = surface_card(p, RADIUS_XL)
                .flex()
                .flex_col()
                .w(px(420.))
                .p(px(18.))
                .gap(px(12.))
                .shadow(p.shadow_elevated())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(glyph(Ico::FilePlus, ICON_MD, p.accent))
                        .child(
                            div()
                                .text_size(px(TEXT_SM))
                                .line_height(px(LINE_XS))
                                .font_weight(WEIGHT_SEMIBOLD)
                                .text_color(p.text)
                                .child(t(lang, Key::DialogNewFileTitle)),
                        ),
                )
                .child(Input::new(input));
            if let Some(err) = error {
                card = card.child(dialog_error_row(p, err.clone()));
            }
            card.child(dialog_buttons(
                p,
                lang,
                Key::DialogConfirmCreate,
                false,
                cx.listener(|this, _, window, cx| this.submit_file_dialog(window, cx)),
                cx,
            ))
        }
        FileDialogState::CreateFolder { input, error, .. } => {
            let mut card = surface_card(p, RADIUS_XL)
                .flex()
                .flex_col()
                .w(px(420.))
                .p(px(18.))
                .gap(px(12.))
                .shadow(p.shadow_elevated())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(glyph(Ico::FolderPlus, ICON_MD, p.accent))
                        .child(
                            div()
                                .text_size(px(TEXT_SM))
                                .line_height(px(LINE_XS))
                                .font_weight(WEIGHT_SEMIBOLD)
                                .text_color(p.text)
                                .child(t(lang, Key::DialogNewFolderTitle)),
                        ),
                )
                .child(Input::new(input));
            if let Some(err) = error {
                card = card.child(dialog_error_row(p, err.clone()));
            }
            card.child(dialog_buttons(
                p,
                lang,
                Key::DialogConfirmCreate,
                false,
                cx.listener(|this, _, window, cx| this.submit_file_dialog(window, cx)),
                cx,
            ))
        }
        FileDialogState::Rename { input, error, .. } => {
            let mut card = surface_card(p, RADIUS_XL)
                .flex()
                .flex_col()
                .w(px(420.))
                .p(px(18.))
                .gap(px(12.))
                .shadow(p.shadow_elevated())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(glyph(Ico::Pencil, ICON_MD, p.accent))
                        .child(
                            div()
                                .text_size(px(TEXT_SM))
                                .line_height(px(LINE_XS))
                                .font_weight(WEIGHT_SEMIBOLD)
                                .text_color(p.text)
                                .child(t(lang, Key::DialogRenameTitle)),
                        ),
                )
                .child(Input::new(input));
            if let Some(err) = error {
                card = card.child(dialog_error_row(p, err.clone()));
            }
            card.child(dialog_buttons(
                p,
                lang,
                Key::DialogConfirmRename,
                false,
                cx.listener(|this, _, window, cx| this.submit_file_dialog(window, cx)),
                cx,
            ))
        }
        FileDialogState::ConfirmDelete {
            path,
            name,
            is_dir,
            has_dirty_tabs,
        } => {
            let desc_key = if *is_dir {
                Key::DialogDeleteFolderDesc
            } else {
                Key::DialogDeleteFileDesc
            };
            let desc = fill(t(lang, desc_key), &[("name", name)]);
            let path = path.clone();
            let mut card = surface_card(p, RADIUS_XL)
                .flex()
                .flex_col()
                .w(px(420.))
                .p(px(18.))
                .gap(px(12.))
                .shadow(p.shadow_elevated())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(glyph(Ico::Trash, ICON_MD, p.danger))
                        .child(
                            div()
                                .text_size(px(TEXT_SM))
                                .line_height(px(LINE_XS))
                                .font_weight(WEIGHT_SEMIBOLD)
                                .text_color(p.text)
                                .child(t(lang, Key::DialogDeleteTitle)),
                        ),
                )
                .child(
                    div()
                        .font_family(nib_ui_kit::theme::FONT_MONO)
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .text_color(p.text)
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_size(px(TEXT_XS))
                        .line_height(px(LINE_XS))
                        .text_color(p.body)
                        .child(desc),
                );
            if *has_dirty_tabs {
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(RADIUS_MD))
                        .bg(p.danger_soft)
                        .border_1()
                        .border_color(alpha(p.danger, 0.45))
                        .child(glyph(Ico::TriangleAlert, ICON_SM, p.danger))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(TEXT_XS))
                                .line_height(px(LINE_XS))
                                .text_color(p.text)
                                .child(t(lang, Key::UnsavedTitle)),
                        ),
                );
            }
            card.child(dialog_buttons(
                p,
                lang,
                Key::DialogDeleteConfirm,
                true,
                cx.listener(move |this, _, window, cx| {
                    this.confirm_delete_from_dialog(&path, window, cx);
                }),
                cx,
            ))
        }
    };

    let mut backdrop = div()
        .id("nib-file-dialog-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(p.overlay)
        .opacity(opacity);
    if interactive {
        backdrop = backdrop
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_file_dialog(cx)),
            )
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    backdrop.child(card.relative().top(lift))
}
