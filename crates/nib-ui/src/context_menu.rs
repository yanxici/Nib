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
        let has_saved = tabs.iter().any(|t| !t.dirty && !t.is_loading());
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
            let has_others = caps.tab_index.is_some() && caps.tab_count > 1;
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

#[allow(clippy::too_many_arguments)]
pub fn render_context_menu(
    view: &WorkspaceView,
    menu: &ContextMenuState,
    p: Palette,
    lang: Locale,
    progress: f32,
    interactive: bool,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let caps = TabBarCaps::from_tabs(&view.tabs, &menu.target);
    let entries = context_menu_entries(&menu.target, lang, &caps);
    let viewport = window.viewport_size();
    let max_h = (f32::from(viewport.height) - CONTEXT_MENU_MARGIN * 2.).max(80.);
    let opacity = progress.clamp(0.0, 1.0);
    let offset_y = px((1.0 - opacity) * 4.0);

    let mut card = surface_card(p, RADIUS_MD + 2.)
        .bg(p.raised)
        .id("nib-context-menu")
        .relative()
        .top(offset_y)
        .opacity(opacity)
        .flex()
        .flex_col()
        .min_w(px(216.))
        .max_w(px(280.))
        .max_h(px(max_h))
        .overflow_y_scroll()
        .p(px(CONTEXT_MENU_PAD))
        .shadow(p.shadow_pop());

    for (idx, entry) in entries.into_iter().enumerate() {
        match entry {
            MenuEntry::Separator => {
                card = card.child(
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
                if !disabled && interactive {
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
                            let weak = cx.entity().downgrade();
                            let action = action.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.run_menu_action(action, window, cx);
                                });
                            });
                        }));
                }
                card = card.child(row.child(glyph(ico, 13., ico_color)).child(label));
            }
        }
    }

    if interactive {
        card = card
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    }

    deferred(
        anchored()
            .position(menu.position)
            .snap_to_window()
            .child(card),
    )
    .with_priority(3)
    .into_any_element()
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
    interactive: bool,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let confirm_btn = if confirm_danger {
        Button::new("file-dialog-confirm")
            .danger()
            .small()
            .disabled(!interactive)
            .label(t(lang, confirm_label))
            .on_click(on_confirm)
    } else {
        Button::new("file-dialog-confirm")
            .primary()
            .small()
            .disabled(!interactive)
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
                .disabled(!interactive)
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
    let clamped = progress.clamp(0.0, 1.0);
    let backdrop_opacity = (clamped * 1.35).clamp(0.0, 1.0);
    let card_opacity = motion::enter_ease().sample(clamped);
    let lift = px((1.0 - card_opacity) * 6.0);
    let mono_font = Palette::mono_font(cx);

    let card: Div = match dialog {
        FileDialogState::CreateFile { input, error, .. } => {
            let mut card = surface_card(p, RADIUS_XL)
                .bg(p.raised)
                .flex()
                .flex_col()
                .w(px(420.))
                .max_w(relative(0.92))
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
                interactive,
                cx.listener(|this, _, window, cx| this.submit_file_dialog(window, cx)),
                cx,
            ))
        }
        FileDialogState::CreateFolder { input, error, .. } => {
            let mut card = surface_card(p, RADIUS_XL)
                .bg(p.raised)
                .flex()
                .flex_col()
                .w(px(420.))
                .max_w(relative(0.92))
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
                interactive,
                cx.listener(|this, _, window, cx| this.submit_file_dialog(window, cx)),
                cx,
            ))
        }
        FileDialogState::Rename { input, error, .. } => {
            let mut card = surface_card(p, RADIUS_XL)
                .bg(p.raised)
                .flex()
                .flex_col()
                .w(px(420.))
                .max_w(relative(0.92))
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
                interactive,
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
                .bg(p.raised)
                .flex()
                .flex_col()
                .w(px(420.))
                .max_w(relative(0.92))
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
                        .font_family(mono_font)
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
                interactive,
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
        .bg(alpha(p.overlay, p.overlay.a * backdrop_opacity));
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
    backdrop.child(card.relative().top(lift).opacity(card_opacity))
}
