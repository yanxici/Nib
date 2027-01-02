use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use nib_app_core::{
    FileEntry, SearchHit, UnsupportedKind, classify_extension, is_extractable_document_kind,
};
use nib_markdown::HeadingItem;
use nib_ui_kit::{
    i18n::{Key, Locale, fill, t},
    icons::{Ico, glyph, icon_button},
    motion,
    primitives::{BadgeTone, badge_pill, drawer_header, empty_state, top_highlight},
    theme::{
        FILE_ROW_H, FILE_TREE_GAP, FILE_TREE_INDENT, ICON_XS, LINE_2XS, LINE_XS, OUTLINE_ROW_H,
        Palette, RADIUS_LG, RADIUS_MD, TEXT_2XS, TEXT_3XS, TEXT_XS, WEIGHT_UI_LABEL, alpha,
    },
    ui_kit::*,
};

use crate::{
    context_menu::ContextMenuTarget,
    workspace::{LeftPanel, WorkspaceView},
};

pub(crate) struct FlatTreeRow {
    entry: FileEntry,
    normalized_key: String,
    depth: usize,
    expanded: bool,
}

const MAX_TREE_ROWS: usize = 600;

#[derive(Default)]
struct TreeRows {
    root: Option<PathBuf>,
    revision: Option<u64>,
    filter: String,
    truncated: bool,
    canon_cache: HashMap<PathBuf, Option<PathBuf>>,
    rows: Vec<FlatTreeRow>,
}

#[allow(clippy::too_many_arguments)]
fn collect_tree_rows_cached(
    dir: &Path,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    cached_dirs: &HashMap<PathBuf, Vec<FileEntry>>,
    visited_ancestors: &mut HashSet<PathBuf>,
    canon_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
    filter_lower: &str,
    out: &mut Vec<FlatTreeRow>,
    truncated: &mut bool,
) {
    let canon = if let Some(cached) = canon_cache.get(dir) {
        cached.clone()
    } else {
        if canon_cache.len() >= 1024 {
            canon_cache.clear();
        }
        let resolved = std::fs::canonicalize(dir).ok();
        canon_cache.insert(dir.to_path_buf(), resolved.clone());
        resolved
    };
    if let Some(ref c) = canon
        && !visited_ancestors.insert(c.clone())
    {
        return;
    }
    if depth > 6 {
        if cached_dirs.get(dir).is_some_and(|entries| {
            if filter_lower.is_empty() {
                !entries.is_empty()
            } else {
                entries.iter().any(|e| {
                    e.name.to_lowercase().contains(filter_lower)
                        || (e.is_dir
                            && expanded.contains(&e.path)
                            && cached_dirs.get(&e.path).is_some_and(|c| !c.is_empty()))
                })
            }
        }) {
            *truncated = true;
        }
        if let Some(c) = canon {
            visited_ancestors.remove(&c);
        }
        return;
    }
    if let Some(entries) = cached_dirs.get(dir) {
        for entry in entries {
            let is_exp = entry.is_dir && expanded.contains(&entry.path);
            let name_matches =
                filter_lower.is_empty() || entry.name.to_lowercase().contains(filter_lower);
            if entry.is_dir {
                if filter_lower.is_empty() || name_matches {
                    if out.len() >= MAX_TREE_ROWS {
                        *truncated = true;
                        break;
                    }
                    out.push(FlatTreeRow {
                        normalized_key: crate::doc_tab::normalize_path_key(&entry.path),
                        entry: entry.clone(),
                        depth,
                        expanded: is_exp,
                    });
                    if is_exp {
                        collect_tree_rows_cached(
                            &entry.path,
                            depth + 1,
                            expanded,
                            cached_dirs,
                            visited_ancestors,
                            canon_cache,
                            filter_lower,
                            out,
                            truncated,
                        );
                    }
                } else if is_exp {
                    let mut children = Vec::new();
                    let mut child_truncated = false;
                    collect_tree_rows_cached(
                        &entry.path,
                        depth + 1,
                        expanded,
                        cached_dirs,
                        visited_ancestors,
                        canon_cache,
                        filter_lower,
                        &mut children,
                        &mut child_truncated,
                    );
                    if !children.is_empty() {
                        if out.len() >= MAX_TREE_ROWS {
                            *truncated = true;
                            break;
                        }
                        out.push(FlatTreeRow {
                            normalized_key: crate::doc_tab::normalize_path_key(&entry.path),
                            entry: entry.clone(),
                            depth,
                            expanded: is_exp,
                        });
                        let remaining = MAX_TREE_ROWS - out.len();
                        if children.len() > remaining {
                            out.extend(children.into_iter().take(remaining));
                            *truncated = true;
                            break;
                        }
                        out.extend(children);
                        *truncated |= child_truncated;
                    } else if child_truncated {
                        *truncated = true;
                    }
                }
            } else if name_matches {
                if out.len() >= MAX_TREE_ROWS {
                    *truncated = true;
                    break;
                }
                out.push(FlatTreeRow {
                    normalized_key: crate::doc_tab::normalize_path_key(&entry.path),
                    entry: entry.clone(),
                    depth,
                    expanded: false,
                });
            }
        }
    }
    if let Some(c) = canon {
        visited_ancestors.remove(&c);
    }
}

#[cfg(test)]
pub(crate) fn collect_tree_rows(
    dir: &Path,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    cached_dirs: &HashMap<PathBuf, Vec<FileEntry>>,
    visited_ancestors: &mut HashSet<PathBuf>,
    filter_lower: &str,
    out: &mut Vec<FlatTreeRow>,
) {
    let mut canon_cache = HashMap::new();
    let mut truncated = false;
    collect_tree_rows_cached(
        dir,
        depth,
        expanded,
        cached_dirs,
        visited_ancestors,
        &mut canon_cache,
        filter_lower,
        out,
        &mut truncated,
    );
}

pub fn render_sidebar(
    view: &WorkspaceView,
    panel: LeftPanel,
    p: Palette,
    lang: Locale,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let panel_key = match panel {
        LeftPanel::Files => 0u64,
        LeftPanel::Outline => 1,
        LeftPanel::Search => 2,
    };
    let (opacity, dy) =
        motion::fade_in_on_key("nib-sidebar-panel-fade", panel_key, 3.0, window, cx);
    let files_scroll = window
        .use_keyed_state("nib-file-tree-scroll-handle", cx, |_, _| {
            UniformListScrollHandle::new()
        })
        .read(cx)
        .clone();
    let outline_scroll = window
        .use_keyed_state("nib-outline-scroll-handle", cx, |_, _| {
            UniformListScrollHandle::new()
        })
        .read(cx)
        .clone();
    let search_scroll = window
        .use_keyed_state("nib-folder-search-scroll-handle", cx, |_, _| {
            UniformListScrollHandle::new()
        })
        .read(cx)
        .clone();
    let inner = match panel {
        LeftPanel::Files => render_files_panel(view, p, lang, &files_scroll, window, cx),
        LeftPanel::Outline => render_outline_panel(view, p, lang, &outline_scroll, cx),
        LeftPanel::Search => render_search_panel(view, p, lang, &search_scroll, cx),
    };

    let mut shell = div()
        .relative()
        .flex()
        .flex_col()
        .w_full()
        .h_full()
        .min_h_0()
        .bg(p.glass_rail);

    if p.glass {
        shell = shell
            .rounded(px(RADIUS_LG + 2.))
            .border_1()
            .border_color(p.glass_edge)
            .shadow(p.shadow_card())
            .overflow_hidden()
            .child(top_highlight(p));
    } else {
        shell = shell.border_r_1().border_color(p.hairline());
    }

    shell.child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .relative()
            .top(dy)
            .opacity(opacity)
            .child(inner),
    )
}

fn unsupported_icon(kind: UnsupportedKind) -> Ico {
    match kind {
        UnsupportedKind::WpsSpreadsheet | UnsupportedKind::OfficeExcel => Ico::FileSpreadsheet,
        UnsupportedKind::Image => Ico::FileImage,
        UnsupportedKind::Archive => Ico::FileArchive,
        UnsupportedKind::Executable | UnsupportedKind::Binary => Ico::Binary,
        _ => Ico::FileExclamationPoint,
    }
}

fn render_files_panel(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    scroll: &UniformListScrollHandle,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let root_opt = view.session.workspace_folder.clone();
    let header = drawer_header(p, Ico::FolderTree, t(lang, Key::NavFiles), None).child(
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .when_some(root_opt.clone(), |d, root| {
                let root_new_file = root.clone();
                let root_new_folder = root;
                d.child(
                    icon_button(
                        "files-new-file",
                        Ico::FilePlus,
                        t(lang, Key::CtxNewFile),
                        p.muted,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_create_file_dialog(root_new_file.clone(), window, cx);
                    })),
                )
                .child(
                    icon_button(
                        "files-new-folder",
                        Ico::FolderPlus,
                        t(lang, Key::CtxNewFolder),
                        p.muted,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_create_folder_dialog(root_new_folder.clone(), window, cx);
                    })),
                )
            })
            .child(
                icon_button(
                    "files-open-folder",
                    Ico::FolderOpen,
                    t(lang, Key::TipOpenFolder),
                    p.muted,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.prompt_open_folder(window, cx);
                })),
            )
            .child(
                icon_button(
                    "files-refresh",
                    Ico::RefreshCw,
                    t(lang, Key::TipRefreshTree),
                    p.muted,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.refresh_dir_cache(cx);
                })),
            ),
    );

    let Some(root) = root_opt else {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(empty_state(
                        p,
                        Ico::FolderOpen,
                        t(lang, Key::FilesEmptyTitle),
                        t(lang, Key::FilesEmptyDesc),
                    ))
                    .child(
                        Button::new("files-empty-pick")
                            .primary()
                            .small()
                            .label(t(lang, Key::FilesOpenFolderBtn))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_open_folder(window, cx);
                            })),
                    ),
            );
    };

    let folder_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    let filter_text = view.file_filter_input.read(cx).value().to_lowercase();
    // Flattening follows directory links. Reuse cached canonical paths across filter edits.
    let tree = window.use_keyed_state("nib-tree-rows", cx, |_, _| TreeRows::default());
    let needs_rebuild = {
        let cached = tree.read(cx);
        cached.root.as_ref() != Some(&root)
            || cached.revision != Some(view.tree_revision)
            || cached.filter != filter_text
    };
    if needs_rebuild {
        tree.update(cx, |cache, _| {
            if cache.root.as_ref() != Some(&root) || cache.revision != Some(view.tree_revision) {
                cache.canon_cache.clear();
                cache.root = Some(root.clone());
            }
            cache.rows.clear();
            cache.truncated = false;
            collect_tree_rows_cached(
                &root,
                0,
                &view.expanded_dirs,
                &view.cached_dirs,
                &mut HashSet::new(),
                &mut cache.canon_cache,
                &filter_text,
                &mut cache.rows,
                &mut cache.truncated,
            );
            cache.revision = Some(view.tree_revision);
            cache.filter = filter_text;
        });
    }
    let (row_count, truncated) = {
        let cached = tree.read(cx);
        (cached.rows.len(), cached.truncated)
    };
    let root_for_row_menu = root.clone();
    let root_for_blank_menu = root;

    let list_body = uniform_list(
        "nib-file-tree-scroll",
        row_count,
        cx.processor(move |view, range: Range<usize>, _, cx| {
            let active_key = view
                .active_tab()
                .and_then(|t| t.normalized_path_key.as_deref());
            let show_tooltips = view.context_menu.is_none();
            let rows = &tree.read(cx).rows;
            range
                .map(|i| {
                    let row = &rows[i];
                    let selected = active_key == Some(row.normalized_key.as_str());
                    file_row(i, row, selected, show_tooltips, p, cx)
                })
                .collect()
        }),
    )
    .track_scroll(scroll)
    .size_full()
    .px(px(8.))
    .py(px(6.))
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            this.open_context_menu(
                ContextMenuTarget::WorkspaceRoot(root_for_blank_menu.clone()),
                ev.position,
                window,
                cx,
            );
        }),
    );

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .pt(px(8.))
                .pb(px(4.))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.open_context_menu(
                            ContextMenuTarget::WorkspaceRoot(root_for_row_menu.clone()),
                            ev.position,
                            window,
                            cx,
                        );
                    }),
                )
                .child(glyph(Ico::FolderOpen, 12., p.accent))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(TEXT_2XS))
                        .font_weight(WEIGHT_UI_LABEL)
                        .text_color(p.muted)
                        .child(folder_name),
                ),
        )
        .child(
            div()
                .flex_none()
                .px(px(8.))
                .pb(px(4.))
                .child(Input::new(&view.file_filter_input).small()),
        )
        .child(sidebar_list(list_body, scroll, "nib-file-tree-scrollbar"))
        .when(truncated, |d| {
            d.child(
                div()
                    .flex_none()
                    .px(px(10.))
                    .py(px(5.))
                    .border_t_1()
                    .border_color(p.soft)
                    .text_size(px(TEXT_3XS))
                    .line_height(px(LINE_2XS))
                    .text_color(p.faint)
                    .child(fill(
                        t(lang, Key::TreeTruncatedHint),
                        &[("count", &row_count.to_string())],
                    )),
            )
        })
}

fn sidebar_list(
    body: impl IntoElement,
    scroll: &UniformListScrollHandle,
    scrollbar_id: &'static str,
) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(body)
        .child(
            Scrollbar::vertical(scroll)
                .id(scrollbar_id)
                .mode(ScrollbarMode::Always),
        )
}

fn file_row(
    i: usize,
    row: &FlatTreeRow,
    is_selected: bool,
    show_tooltips: bool,
    p: Palette,
    cx: &Context<WorkspaceView>,
) -> Div {
    let path_click = row.entry.path.clone();
    let path_menu = row.entry.path.clone();
    let is_dir = row.entry.is_dir;
    let depth = row.depth;
    let indent = (depth as f32) * FILE_TREE_INDENT;
    let is_unsupported = row.entry.is_unsupported;
    let kind = if is_unsupported {
        classify_extension(&row.entry.path)
    } else {
        None
    };
    let extractable = kind.is_some_and(is_extractable_document_kind);
    let row_tip: SharedString = row.entry.path.display().to_string().into();

    let item = div()
        .id(("tree-row", i))
        .relative()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(FILE_ROW_H))
        .pl(px(8. + indent))
        .pr(px(8.))
        .rounded(px(RADIUS_MD))
        .cursor_pointer()
        .text_size(px(TEXT_XS))
        .line_height(px(LINE_XS))
        .font_weight(if is_selected {
            WEIGHT_UI_LABEL
        } else {
            FontWeight::NORMAL
        })
        .text_color(if is_selected { p.text } else { p.body })
        .when(show_tooltips, |d| {
            d.tooltip(move |window, cx| {
                component::tooltip::Tooltip::new(row_tip.clone()).build(window, cx)
            })
        })
        .when(is_selected, |d| {
            d.bg(p.selected)
                .border_1()
                .border_color(alpha(p.accent, 0.28))
        })
        .when(!is_selected, |d| {
            d.hover(move |s| s.bg(p.hover).text_color(p.text))
        })
        .when(depth > 0, |mut d| {
            for level in 0..depth {
                let guide_x = 14. + (level as f32) * FILE_TREE_INDENT;
                d = d.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(guide_x))
                        .w(px(1.))
                        .bg(alpha(p.border, 0.42)),
                );
            }
            d
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                let target = if is_dir {
                    ContextMenuTarget::Folder(path_menu.clone())
                } else {
                    ContextMenuTarget::File(path_menu.clone())
                };
                this.open_context_menu(target, ev.position, window, cx);
            }),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            if is_dir {
                this.toggle_dir_expanded(path_click.clone(), cx);
            } else {
                this.open_file_path(path_click.clone(), window, cx);
            }
        }))
        .when(is_dir, |d| {
            d.child(glyph(
                if row.expanded {
                    Ico::ChevronDown
                } else {
                    Ico::ChevronRight
                },
                11.5,
                p.muted,
            ))
            .child(glyph(
                if row.expanded {
                    Ico::FolderOpen
                } else {
                    Ico::Folder
                },
                ICON_XS,
                p.accent,
            ))
        })
        .when(!is_dir, |d| {
            let (ico, color) = if row.entry.is_markdown {
                (Ico::BookOpen, p.brand)
            } else if let Some(kind) = kind {
                (
                    unsupported_icon(kind),
                    if extractable { p.info } else { p.muted },
                )
            } else {
                (Ico::FileText, p.muted)
            };
            d.child(div().w(px(11.5)).flex_none())
                .child(glyph(ico, ICON_XS, color))
        })
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .child(row.entry.name.clone()),
        )
        .when_some(kind, |d, kind| {
            let tone = if extractable {
                BadgeTone::Accent
            } else {
                BadgeTone::Subtle
            };
            d.child(badge_pill(p, tone, kind.badge()))
        });

    div().w_full().pb(px(FILE_TREE_GAP)).child(item)
}

fn render_outline_panel(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    scroll: &UniformListScrollHandle,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let heading_count = view.active_tab().map_or(0, |tab| tab.outline.len());
    let header = drawer_header(
        p,
        Ico::ListTree,
        t(lang, Key::NavOutline),
        Some(heading_count),
    );

    if heading_count == 0 {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(empty_state(
                p,
                Ico::ListTree,
                t(lang, Key::OutlineEmptyTitle),
                t(lang, Key::OutlineEmptyDesc),
            ));
    }

    let mono_font = Palette::mono_font(cx);
    let body = uniform_list(
        "nib-outline-scroll",
        heading_count,
        cx.processor(move |view, range: Range<usize>, _, cx| {
            let Some(tab) = view.active_tab() else {
                return Vec::new();
            };
            range
                .map(|idx| outline_row(idx, &tab.outline[idx], &mono_font, p, cx))
                .collect()
        }),
    )
    .track_scroll(scroll)
    .size_full()
    .px(px(8.))
    .py(px(6.));

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(sidebar_list(body, scroll, "nib-outline-scrollbar"))
}

fn outline_row(
    idx: usize,
    h: &HeadingItem,
    mono_font: &SharedString,
    p: Palette,
    cx: &Context<WorkspaceView>,
) -> Div {
    let indent = (h.level.saturating_sub(1) as f32) * 12.;
    let byte_start = h.byte_start;
    let line_no = h.line;
    let badge = format!("H{}", h.level);

    div().w_full().pb(px(3.)).child(
        div()
            .id(("outline-h", idx))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(OUTLINE_ROW_H))
            .pl(px(8. + indent))
            .pr(px(8.))
            .rounded(px(RADIUS_MD))
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.jump_to_heading(byte_start, line_no, window, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .font_family(mono_font.clone())
                    .text_size(px(TEXT_3XS))
                    .text_color(if h.level == 1 { p.brand } else { p.faint })
                    .child(badge),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(TEXT_XS))
                    .line_height(px(LINE_XS))
                    .font_weight(if h.level <= 2 {
                        WEIGHT_UI_LABEL
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if h.level == 1 { p.text } else { p.body })
                    .child(h.title.clone()),
            ),
    )
}

fn search_row(
    idx: usize,
    hit: &SearchHit,
    mono_font: &SharedString,
    show_tooltips: bool,
    p: Palette,
    cx: &Context<WorkspaceView>,
) -> Div {
    let path = hit.path.clone();
    let line = hit.line;
    let tip: SharedString = format!(
        "{}:{}\n{}",
        hit.path.display(),
        hit.line,
        hit.preview.trim()
    )
    .into();
    div().w_full().pb(px(6.)).child(
        div()
            .id(("search-hit", idx))
            .flex()
            .flex_col()
            .gap(px(3.))
            .px(px(8.))
            .py(px(7.))
            .rounded(px(RADIUS_MD))
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .when(show_tooltips, |d| {
                d.tooltip(move |window, cx| {
                    component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.open_file_path(path.clone(), window, cx) {
                    let byte_offset = this
                        .active_tab()
                        .map(|t| t.byte_offset_for_line(line, cx))
                        .unwrap_or(0);
                    this.jump_to_heading(byte_offset, line, window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .line_height(px(LINE_XS))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(TEXT_XS))
                            .font_weight(WEIGHT_UI_LABEL)
                            .text_color(p.text)
                            .child(hit.file_name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(mono_font.clone())
                            .text_size(px(TEXT_3XS))
                            .text_color(p.accent)
                            .child(format!(":{}", hit.line)),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono_font.clone())
                    .text_size(px(TEXT_2XS))
                    .line_height(px(LINE_2XS))
                    .text_color(p.muted)
                    .child(hit.preview.clone()),
            ),
    )
}

fn render_search_panel(
    view: &WorkspaceView,
    p: Palette,
    lang: Locale,
    scroll: &UniformListScrollHandle,
    cx: &mut Context<WorkspaceView>,
) -> Div {
    let query = view.folder_search_input.read(cx).value();
    let pending = view.folder_search_pending();
    let header = drawer_header(
        p,
        Ico::Search,
        t(lang, Key::NavSearch),
        if pending || query.trim().is_empty() {
            None
        } else {
            Some(view.folder_search_hits.len())
        },
    );

    let body: AnyElement = if view.session.workspace_folder.is_none() {
        empty_state(
            p,
            Ico::FolderOpen,
            t(lang, Key::FilesEmptyTitle),
            t(lang, Key::FilesEmptyDesc),
        )
        .into_any_element()
    } else if query.trim().is_empty() {
        empty_state(
            p,
            Ico::Search,
            t(lang, Key::SearchEmptyTitle),
            t(lang, Key::SearchEmptyDesc),
        )
        .into_any_element()
    } else if pending {
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .py(px(24.))
            .text_size(px(TEXT_XS))
            .text_color(p.muted)
            .when(!cx.reduce_motion(), |d| {
                d.child(component::spinner::Spinner::new().small().color(p.accent))
            })
            .child(t(lang, Key::FindSearching))
            .into_any_element()
    } else if view.folder_search_hits.is_empty() {
        empty_state(p, Ico::Search, t(lang, Key::SearchNoMatches), query).into_any_element()
    } else {
        let mono_font = Palette::mono_font(cx);
        let count = div()
            .px_2()
            .pb_1()
            .font_family(mono_font.clone())
            .text_size(px(TEXT_3XS))
            .text_color(p.muted)
            .child(fill(
                t(lang, Key::SearchHitsCount),
                &[("n", &view.folder_search_hits.len().to_string())],
            ));
        let list = uniform_list(
            "nib-folder-search-scroll",
            view.folder_search_hits.len(),
            cx.processor(move |view, range: Range<usize>, _, cx| {
                let show_tooltips = view.context_menu.is_none();
                range
                    .map(|idx| {
                        search_row(
                            idx,
                            &view.folder_search_hits[idx],
                            &mono_font,
                            show_tooltips,
                            p,
                            cx,
                        )
                    })
                    .collect()
            }),
        )
        .track_scroll(scroll)
        .size_full()
        .px(px(8.))
        .py(px(6.));

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(count)
            .child(sidebar_list(list, scroll, "nib-folder-search-scrollbar"))
            .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(
            div()
                .flex_none()
                .p_2()
                .child(Input::new(&view.folder_search_input).small()),
        )
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_entry(dir: &Path, name: &str) -> FileEntry {
        FileEntry {
            name: name.to_owned(),
            path: dir.join(name),
            is_dir: false,
            is_markdown: name.ends_with(".md"),
            is_unsupported: false,
            size: 1,
        }
    }

    fn dir_entry(dir: &Path, name: &str) -> FileEntry {
        FileEntry {
            name: name.to_owned(),
            path: dir.join(name),
            is_dir: true,
            is_markdown: false,
            is_unsupported: false,
            size: 0,
        }
    }

    #[test]
    fn tree_rows_cap_at_600_and_only_truncate_when_skipping_entries() {
        let root = PathBuf::from("nib_test_tree_cap_root");
        let exact: Vec<FileEntry> = (0..600)
            .map(|i| file_entry(&root, &format!("f{i}.txt")))
            .collect();
        let mut cached = HashMap::from([(root.clone(), exact)]);
        let mut rows = Vec::new();
        let mut truncated = false;
        collect_tree_rows_cached(
            &root,
            0,
            &HashSet::new(),
            &cached,
            &mut HashSet::new(),
            &mut HashMap::new(),
            "",
            &mut rows,
            &mut truncated,
        );
        assert_eq!(rows.len(), 600);
        assert!(!truncated);

        cached
            .get_mut(&root)
            .unwrap()
            .push(file_entry(&root, "f600.txt"));
        rows.clear();
        truncated = false;
        collect_tree_rows_cached(
            &root,
            0,
            &HashSet::new(),
            &cached,
            &mut HashSet::new(),
            &mut HashMap::new(),
            "",
            &mut rows,
            &mut truncated,
        );
        assert_eq!(rows.len(), 600);
        assert!(truncated);
    }

    #[test]
    fn empty_expanded_dir_beyond_depth_limit_does_not_truncate() {
        let mut root = PathBuf::from("nib_test_depth_root");
        let mut cached = HashMap::new();
        let mut expanded = HashSet::new();
        let start = root.clone();
        for level in 0..=6 {
            let child = root.join(format!("d{level}"));
            expanded.insert(child.clone());
            cached.insert(root.clone(), vec![dir_entry(&root, &format!("d{level}"))]);
            root = child;
        }
        cached.insert(root, Vec::new());

        let mut rows = Vec::new();
        let mut truncated = false;
        collect_tree_rows_cached(
            &start,
            0,
            &expanded,
            &cached,
            &mut HashSet::new(),
            &mut HashMap::new(),
            "",
            &mut rows,
            &mut truncated,
        );
        assert_eq!(rows.len(), 7);
        assert!(!truncated);
    }

    #[test]
    fn filter_hides_unrelated_expanded_folders_and_keeps_matching_branches() {
        let root = PathBuf::from("nib_test_filter_root");
        let empty_dir = root.join("empty_exp");
        let noise_dir = root.join("noise_exp");
        let hit_dir = root.join("parent_exp");
        let named_dir = root.join("needle_dir");

        let expanded = HashSet::from([
            empty_dir.clone(),
            noise_dir.clone(),
            hit_dir.clone(),
            named_dir.clone(),
        ]);
        let cached = HashMap::from([
            (
                root.clone(),
                vec![
                    dir_entry(&root, "empty_exp"),
                    dir_entry(&root, "noise_exp"),
                    dir_entry(&root, "parent_exp"),
                    dir_entry(&root, "needle_dir"),
                ],
            ),
            (empty_dir, Vec::new()),
            (noise_dir.clone(), vec![file_entry(&noise_dir, "other.txt")]),
            (hit_dir.clone(), vec![file_entry(&hit_dir, "needle.md")]),
            (named_dir, Vec::new()),
        ]);

        let mut rows = Vec::new();
        let mut truncated = false;
        collect_tree_rows_cached(
            &root,
            0,
            &expanded,
            &cached,
            &mut HashSet::new(),
            &mut HashMap::new(),
            "needle",
            &mut rows,
            &mut truncated,
        );
        let names: Vec<&str> = rows.iter().map(|r| r.entry.name.as_str()).collect();
        assert_eq!(names, vec!["parent_exp", "needle.md", "needle_dir"]);
        assert!(!truncated);
    }
}
