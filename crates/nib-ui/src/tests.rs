use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{EntityInputHandler, Resource, TestAppContext, VisualTestContext};
use nib_app_core::{ASYNC_LOAD_THRESHOLD_BYTES, FileEntry, ViewMode};
use nib_ui_kit::{
    i18n::{Key, t},
    shortcuts::SHORTCUTS,
    ui_kit::*,
};

use crate::context_menu::{
    ContextMenuTarget, FileDialogState, MenuAction, TabBarCaps, context_menu_actions,
};
use crate::doc_tab::{TabSpecialState, resolve_markdown_image};
use crate::shortcuts_state::commit_override;
use crate::sidebar::collect_tree_rows;
use crate::workspace::{LeftPanel, WorkspaceView};

static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "nib_ui_test_{prefix}_{}_{}",
            std::process::id(),
            TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub(crate) fn open_workspace(
    cx: &mut TestAppContext,
) -> (Entity<WorkspaceView>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
    });
    let mut captured = None;
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        let ws = cx.new(|cx| {
            let mut view = WorkspaceView::new(vec![], false, true, window, cx);
            view.settings.default_md_mode = ViewMode::Live;
            view.settings.shortcuts.clear();
            view
        });
        captured = Some(ws.clone());
        Root::new(ws, window, cx)
    });
    vcx.run_until_parked();
    let ws = captured.expect("WorkspaceView must be created");
    (ws, vcx)
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui::test]
fn p0_2_window_close_flushes_live_block_and_prompts_sequentially(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);

    let (id1, id2) = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            let id1 = this.tabs[0].id;
            this.tabs[0].activate_block(0, window, cx);
            if let Some(ta) = this.tabs[0].block_editor.clone() {
                ta.update(cx, |st, cx| st.set_value("# Uncommitted Live", window, cx));
            }
            this.new_document(window, cx);
            let id2 = this.tabs[1].id;
            this.tabs[1].set_content("# Dirty Second".into(), true, window, cx);
            (id1, id2)
        })
    });
    vcx.run_until_parked();

    assert!(!vcx.simulate_close(), "dirty tabs must block window close");
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.pending_close_tab_id, Some(id1));
        assert!(this.pending_close_window);
        assert_eq!(this.active_tab, Some(0));
        assert!(this.tabs[0].dirty);
        assert_eq!(this.tabs[0].content, "# Uncommitted Live");
    });

    vcx.update(|_, cx| {
        ws.update(cx, |this, cx| this.cancel_pending_close(cx));
    });
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.pending_close_tab_id, None);
        assert!(!this.pending_close_window);
        assert_eq!(this.tabs.len(), 2);
    });

    assert!(!vcx.simulate_close());
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| this.discard_pending_close(id1, window, cx));
    });
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.tabs.len(), 1);
        assert_eq!(this.pending_close_tab_id, Some(id2));
        assert!(this.pending_close_window);
    });

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| this.discard_pending_close(id2, window, cx));
    });
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| {
        assert!(this.tabs.is_empty());
        assert!(this.closing_confirmed);
    });
}

#[gpui::test]
fn p0_3_find_replace_handles_stale_offsets_and_live_edits(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("你好 hello 世界\n\nhello 🚀".into(), true, window, cx);
            this.find_input
                .update(cx, |st, cx| st.set_value("hello", window, cx));
            this.replace_input
                .update(cx, |st, cx| st.set_value("hi", window, cx));
            this.refresh_find_matches(cx);
            assert_eq!(this.tabs[0].find_matches.len(), 2);

            // Editing active block without refreshing find_matches first must not panic
            // on replace or step.
            this.tabs[0].activate_block(0, window, cx);
            if let Some(ta) = this.tabs[0].block_editor.clone() {
                ta.update(cx, |st, cx| st.set_value("你好", window, cx));
            }
            this.step_find_match(1, window, cx);
            this.replace_current_match(window, cx);
            assert_eq!(this.tabs[0].content, "你好\n\nhi 🚀");

            this.find_input
                .update(cx, |st, cx| st.set_value("hi", window, cx));
            this.replace_input
                .update(cx, |st, cx| st.set_value("hey", window, cx));
            this.refresh_find_matches(cx);
            this.replace_all_matches(window, cx);
            assert_eq!(this.tabs[0].content, "你好\n\nhey 🚀");
        });
    });
}

#[gpui::test]
fn p0_4_move_active_block_does_not_panic_when_commit_empties_last_block(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("# Heading\n\nLast block".into(), true, window, cx);
            assert_eq!(this.tabs[0].blocks.len(), 2);
            this.tabs[0].activate_block(1, window, cx);
            if let Some(ta) = this.tabs[0].block_editor.clone() {
                ta.update(cx, |st, cx| st.set_value("", window, cx));
            }
            this.tabs[0].move_active_block(-1, window, cx);
            assert_eq!(this.tabs[0].blocks.len(), 1);
        });
    });
}

#[gpui::test]
fn p1_3_lossy_decode_blocks_silent_overwrite(cx: &mut TestAppContext) {
    let dir = TempDir::new("lossy");
    let file_path = dir.path.join("odd_utf16.txt");
    // UTF-16 LE BOM + "ab" + trailing odd byte -> lossy = true
    let raw = [0xFF, 0xFE, b'a', 0x00, b'b', 0x00, 0x41];
    fs::write(&file_path, raw).unwrap();

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert!(this.open_file_path(file_path.clone(), window, cx));
            assert!(this.tabs[0].decode_lossy);
            this.tabs[0].set_content("edited".into(), true, window, cx);
            this.save_active_document(false, window, cx);
            assert!(this.tabs[0].dirty, "silent overwrite must be blocked");
            assert!(this.toast.as_ref().is_some_and(|t| t.1));
        });
    });
    assert_eq!(fs::read(&file_path).unwrap(), raw);
}

#[gpui::test]
fn p1_4_sidebar_tree_cycle_guard_and_cached_dirs(cx: &mut TestAppContext) {
    let dir = TempDir::new("tree");
    let sub = dir.path.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("note.md"), "# Note").unwrap();

    let mut cached = HashMap::new();
    cached.insert(
        dir.path.clone(),
        vec![FileEntry {
            name: "sub".into(),
            path: sub.clone(),
            is_dir: true,
            is_markdown: false,
            is_unsupported: false,
            size: 0,
        }],
    );
    // Deliberate ancestor cycle back to `dir.path`
    cached.insert(
        sub.clone(),
        vec![
            FileEntry {
                name: "loop".into(),
                path: dir.path.clone(),
                is_dir: true,
                is_markdown: false,
                is_unsupported: false,
                size: 0,
            },
            FileEntry {
                name: "note.md".into(),
                path: sub.join("note.md"),
                is_dir: false,
                is_markdown: true,
                is_unsupported: false,
                size: 6,
            },
        ],
    );

    let expanded = HashSet::from([sub.clone(), dir.path.clone()]);
    let mut visited = HashSet::new();
    let mut rows = Vec::new();
    collect_tree_rows(
        &dir.path,
        0,
        &expanded,
        &cached,
        &mut visited,
        "",
        &mut rows,
    );
    assert_eq!(rows.len(), 3, "ancestor cycle must stop immediately");

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.session.workspace_folder = Some(dir.path.clone());
            this.refresh_dir_cache(cx);
            assert!(this.cached_dirs.contains_key(&dir.path));
            this.toggle_dir_expanded(sub.clone(), cx);
            assert!(this.cached_dirs.contains_key(&sub));
            let _ = window;
        });
    });
}

#[gpui::test]
fn p1_9_markdown_formatting_guards_and_source_heading_toggle(cx: &mut TestAppContext) {
    let dir = TempDir::new("md_guard");
    let rs_path = dir.path.join("main.rs");
    fs::write(&rs_path, "fn main() {}").unwrap();

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            // Non-markdown (.rs): formatting actions are no-ops.
            assert!(this.open_file_path(rs_path, window, cx));
            this.apply_markdown_heading(1, window, cx);
            this.apply_markdown_wrap("**", "**", window, cx);
            this.insert_markdown_snippet("> quote", window, cx);
            assert_eq!(this.tabs[0].content, "fn main() {}");

            // Markdown in ViewMode::Read: formatting actions are no-ops.
            this.new_document(window, cx);
            this.tabs[1].set_content("hello".into(), false, window, cx);
            this.set_active_view_mode(ViewMode::Read, window, cx);
            this.apply_markdown_heading(2, window, cx);
            this.apply_markdown_wrap("**", "**", window, cx);
            this.insert_markdown_snippet("> quote", window, cx);
            assert_eq!(this.tabs[1].content, "hello");

            // Markdown in ViewMode::Source: toggles heading on current cursor line.
            this.set_active_view_mode(ViewMode::Source, window, cx);
            this.tabs[1].set_content("first line\nsecond line".into(), false, window, cx);
            this.tabs[1].editor_state.update(cx, |ed, cx| {
                ed.set_cursor_position(Position::new(0, 2), window, cx);
            });
            this.apply_markdown_heading(2, window, cx);
            assert_eq!(this.tabs[1].content, "## first line\nsecond line");
            this.apply_markdown_heading(2, window, cx);
            assert_eq!(this.tabs[1].content, "first line\nsecond line");
        });
    });
}

#[gpui::test]
fn p1_10_force_close_tab_preserves_active_tab(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.new_document(window, cx);
            this.new_document(window, cx);
            let id2 = this.tabs[2].id;
            this.active_tab = Some(2);
            this.force_close_tab(0, window, cx);
            assert_eq!(this.active_tab, Some(1));
            assert_eq!(this.active_tab().map(|t| t.id), Some(id2));

            this.active_tab = Some(0);
            this.force_close_tab(1, window, cx);
            assert_eq!(this.active_tab, Some(0));

            this.active_tab = None;
            this.force_close_tab(0, window, cx);
            assert_eq!(this.active_tab, None);
        });
    });
}

#[gpui::test]
fn p1_11_modal_occludes_and_save_as_closes_by_tab_id(cx: &mut TestAppContext) {
    let dir = TempDir::new("modal_save_as");
    let save_target = dir.path.join("saved.md");
    let (ws, vcx) = open_workspace(cx);

    let (id1, id2) = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            let id1 = this.tabs[0].id;
            this.tabs[0].set_content("# Untitled Dirty".into(), true, window, cx);
            this.new_document(window, cx);
            let id2 = this.tabs[1].id;
            this.active_tab = Some(1);
            this.pending_close_tab_id = Some(id1);
            (id1, id2)
        })
    });
    draw(vcx);

    // Clicking on the backdrop area outside the centered 400px dialog must not switch tabs.
    vcx.simulate_click(point(px(20.), px(20.)), Modifiers::default());
    draw(vcx);
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.active_tab, Some(1));
        assert_eq!(this.pending_close_tab_id, Some(id1));
    });

    // Save-As on tab1 while tab2 is closed before picker completes still closes tab1 by id1.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.save_pending_close(id1, window, cx);
            this.force_close_tab_by_id(id2, window, cx);
        });
    });
    vcx.simulate_new_path_selection(move |_| Some(save_target.clone()));
    vcx.run_until_parked();

    ws.read_with(vcx, |this, _| {
        assert!(
            this.tabs.iter().all(|t| t.id != id1),
            "saved tab must be closed by tab_id"
        );
    });
    assert_eq!(
        fs::read_to_string(dir.path.join("saved.md")).unwrap(),
        "# Untitled Dirty"
    );
}

#[gpui::test]
fn p1_12_jump_to_heading_scrolls_read_split_and_live(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let mut doc = String::new();
    for i in 0..80 {
        doc.push_str(&format!("Paragraph {i} with enough text to scroll.\n\n"));
    }
    let heading_offset = doc.len();
    let heading_line = doc.bytes().filter(|&b| b == b'\n').count() + 1;
    doc.push_str("## Target Heading\n\nTail paragraph.\n");

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content(doc, false, window, cx);
            this.set_active_view_mode(ViewMode::Read, window, cx);
        });
    });
    draw(vcx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.jump_to_heading(heading_offset, heading_line, window, cx);
        });
    });
    for _ in 0..4 {
        draw(vcx);
    }
    ws.read_with(vcx, |this, cx| {
        let preview_offset = this.tabs[0]
            .preview_state
            .read(cx)
            .list_state()
            .scroll_px_offset_for_scrollbar();
        assert!(
            preview_offset.y < px(-50.),
            "Read mode scroll offset did not advance: {preview_offset:?}"
        );
    });

    // Split mode updates both editor cursor and preview_state scroll.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.set_active_view_mode(ViewMode::Split, window, cx);
            this.tabs[0]
                .preview_state
                .read(cx)
                .list_state()
                .scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
        });
    });
    draw(vcx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.jump_to_heading(heading_offset, heading_line, window, cx);
        });
    });
    for _ in 0..4 {
        draw(vcx);
    }
    ws.read_with(vcx, |this, cx| {
        assert_eq!(
            this.tabs[0].editor_state.read(cx).cursor_position().line as usize,
            heading_line - 1
        );
        let preview_offset = this.tabs[0]
            .preview_state
            .read(cx)
            .list_state()
            .scroll_px_offset_for_scrollbar();
        assert!(
            preview_offset.y < px(-50.),
            "Split preview scroll offset did not advance: {preview_offset:?}"
        );
    });

    // Live mode activates the heading block.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.set_active_view_mode(ViewMode::Live, window, cx);
        });
    });
    draw(vcx);
    let list = ws.read_with(vcx, |this, _| this.tabs[0].live_scroll.clone());
    assert_eq!(list.item_count(), 83, "82 blocks and the add-block row");
    assert!(list.bounds_for_item(0).is_some());
    assert!(
        list.bounds_for_item(80).is_none(),
        "distant blocks should be unmeasured"
    );
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.jump_to_heading(heading_offset, heading_line, window, cx);
        });
    });
    draw(vcx);
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.tabs[0].active_block, Some(80));
    });
    let heading = list.bounds_for_item(80).unwrap();
    assert!(list.viewport_bounds().contains(&heading.center()));

    // Scrolling the editor out of view must preserve keyboard focus and the pending edit.
    list.scroll_to(ListOffset::default());
    draw(vcx);
    vcx.simulate_input(" updated");
    vcx.simulate_keystrokes("escape");
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert!(this.tabs[0].content.contains("Target Heading updated"));
            this.set_active_view_mode(ViewMode::Read, window, cx);
            let tab = &this.tabs[0];
            assert_eq!(
                tab.preview_state.read(cx).rendered_text().source(),
                tab.content
            );
        });
    });
}

#[gpui::test]
fn drawer_closes_progressively_and_reduced_motion_snaps(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let list = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx);
            this.left_panel = Some(LeftPanel::Outline);
            this.open_sample_guide(window, cx);
            this.tabs[0].live_scroll.clone()
        })
    });
    draw(vcx);
    let open = list.viewport_bounds().left();
    vcx.update(|_, cx| {
        set_reduce_motion_preference(ReduceMotionPreference::Allow, cx);
        ws.update(cx, |this, cx| {
            this.left_panel = None;
            cx.notify();
        });
    });
    draw(vcx);
    vcx.background_executor
        .advance_clock(Duration::from_millis(48));
    draw(vcx);
    let closing = list.viewport_bounds().left();
    vcx.update(|_, cx| set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx));
    draw(vcx);
    let closed = list.viewport_bounds().left();
    assert!(
        closed < closing && closing < open,
        "{closed:?} < {closing:?} < {open:?}"
    );
    vcx.update(|_, cx| {
        ws.update(cx, |this, cx| {
            this.left_panel = Some(LeftPanel::Files);
            cx.notify();
        });
    });
    draw(vcx);
    assert_eq!(list.viewport_bounds().left(), open);
}

#[gpui::test]
fn live_footer_draft_preserves_last_block_and_only_commits_typed_content(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let original = "# Notes\n\n- First\n- Second\n";
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            let tab = &mut this.tabs[0];
            tab.set_content(original.into(), false, window, cx);
            tab.append_new_block("", window, cx);
            assert_eq!(tab.active_block, Some(tab.blocks.len()));
            assert!(!tab.commit_active_block(window, cx));
            assert_eq!(tab.content, original);
            assert!(!tab.dirty);
            tab.append_new_block("", window, cx);
        });
    });
    draw(vcx);
    vcx.simulate_input("Next");
    vcx.simulate_keystrokes("escape");
    ws.read_with(vcx, |this, _| {
        let tab = &this.tabs[0];
        assert_eq!(tab.content, format!("{original}\nNext"));
        assert!(tab.dirty);
        assert_eq!(tab.live_scroll.item_count(), tab.blocks.len() + 1);
    });
}

#[gpui::test]
fn folder_search_coalesces_typing_and_discards_superseded_queries(cx: &mut TestAppContext) {
    let dir = TempDir::new("folder_search");
    fs::write(dir.path.join("notes.md"), "test\ntesting\n").unwrap();
    let (ws, vcx) = open_workspace(cx);
    let input = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx);
            this.session.workspace_folder = Some(dir.path.clone());
            this.refresh_dir_cache(cx);
            this.left_panel = Some(LeftPanel::Search);
            this.folder_search_input
                .update(cx, |st, cx| st.focus(window, cx));
            this.folder_search_input.clone()
        })
    });
    draw(vcx);
    vcx.simulate_input("test");
    vcx.background_executor
        .advance_clock(Duration::from_millis(100));
    vcx.simulate_input("ing");
    vcx.background_executor
        .advance_clock(Duration::from_millis(60));
    vcx.run_until_parked();
    ws.read_with(vcx, |this, cx| {
        assert_eq!(input.read(cx).value(), "testing");
        assert!(this.folder_search_pending());
        assert!(this.folder_search_hits.is_empty());
    });
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    ws.read_with(vcx, |this, cx| {
        assert_eq!(input.read(cx).value(), "testing");
        assert!(!this.folder_search_pending());
        assert_eq!(this.folder_search_hits.len(), 1);
        assert_eq!(this.folder_search_hits[0].line, 2);
    });
    vcx.update(|window, cx| {
        input.update(cx, |st, cx| {
            st.set_selected_range(0..st.text().len(), cx);
            st.replace("test", window, cx);
        });
    });
    vcx.run_until_parked();
    vcx.background_executor
        .advance_clock(Duration::from_millis(200));
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| assert_eq!(this.folder_search_hits.len(), 2));

    vcx.simulate_input("x");
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.background_executor
        .advance_clock(Duration::from_millis(200));
    vcx.run_until_parked();
    ws.read_with(vcx, |this, cx| {
        assert!(input.read(cx).value().is_empty());
        assert!(!this.folder_search_pending());
        assert!(this.folder_search_hits.is_empty());
    });
}

#[gpui::test]
fn p1_13_recompute_find_unicode_case_folding(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let content = "İ alpha ẞ beta K gamma";
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content(content.into(), false, window, cx);

            for (needle, expected) in [
                ("ALPHA", "alpha"),
                ("ß", "ẞ"),
                ("k", "K"),
                ("GAMMA", "gamma"),
                ("İ", "İ"),
            ] {
                this.tabs[0].recompute_find(needle, false);
                assert_eq!(this.tabs[0].find_matches.len(), 1, "needle={needle}");
                let r = &this.tabs[0].find_matches[0];
                assert_eq!(&this.tabs[0].content[r.clone()], expected);
            }
        });
    });
}

#[gpui::test]
fn p1_14_apply_markdown_wrap_uses_selected_range(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.set_active_view_mode(ViewMode::Source, window, cx);
            this.tabs[0].set_content("foo bar foo".into(), false, window, cx);
            this.tabs[0]
                .editor_state
                .update(cx, |ed, cx| ed.set_selected_range(8..11, cx));
            this.apply_markdown_wrap("**", "**", window, cx);
            assert_eq!(this.tabs[0].content, "foo bar **foo**");

            // Empty selection in Live block editor inserts localized placeholder.
            this.set_active_view_mode(ViewMode::Live, window, cx);
            this.tabs[0].set_content("hi ".into(), false, window, cx);
            this.tabs[0].activate_block(0, window, cx);
            this.apply_markdown_wrap("*", "*", window, cx);
            this.tabs[0].commit_active_block(window, cx);
            let placeholder = t(this.locale(), Key::MdWrapPlaceholder);
            assert!(this.tabs[0].content.contains(&format!("*{placeholder}*")));
        });
    });
}

#[gpui::test]
fn p1_15_shortcuts_validation_altgr_and_settings_reset(cx: &mut TestAppContext) {
    let save_def = SHORTCUTS.iter().find(|d| d.code == "save").unwrap();
    let mut overrides = BTreeMap::new();
    // Invalid chord must error without falling back to default.
    assert!(commit_override(&mut overrides, save_def, "Shift+S").is_err());
    assert!(overrides.is_empty());

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.commit_shortcut_text("save", "Shift+S", window, cx);
            assert!(this.settings_ui.error.is_some());
            assert_eq!(
                this.settings_ui.inputs["save"].read(cx).value().to_string(),
                "Ctrl+S"
            );

            // Simulate stale error + dirty text, then toggle settings open -> resets inputs & error.
            this.settings_open = false;
            this.settings_ui.inputs["save"].update(cx, |st, cx| st.set_value("BAD", window, cx));
            this.toggle_settings(window, cx);
            assert!(this.settings_open);
            assert!(this.settings_ui.error.is_none());
            assert_eq!(
                this.settings_ui.inputs["save"].read(cx).value().to_string(),
                "Ctrl+S"
            );
            this.toggle_settings(window, cx);
        });
    });

    // AltGr (prefer_character_input = true) must not trigger Ctrl+N new_document.
    vcx.simulate_event(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                ..Default::default()
            },
            key: "n".into(),
            key_char: Some("ń".into()),
        },
        is_held: false,
        prefer_character_input: true,
    });
    ws.read_with(vcx, |this, _| {
        assert!(this.tabs.is_empty());
    });
}

#[test]
fn p1_16_resolve_markdown_image_file_uri_and_percent_decoding() {
    let dir = TempDir::new("img_uri");
    let assets = dir.path.join("assets");
    fs::create_dir_all(&assets).unwrap();
    let pic = assets.join("my pic.png");
    fs::write(&pic, b"png").unwrap();
    let outside_dir = TempDir::new("img_uri_outside");
    let outside_pic = outside_dir.path.join("secret.png");
    fs::write(&outside_pic, b"png").unwrap();

    let rel: SharedUri = "assets/my%20pic.png".into();
    match resolve_markdown_image(Some(dir.path.clone()), &rel) {
        ImageSource::Resource(Resource::Path(p)) => {
            assert_eq!(
                crate::doc_tab::normalize_path_key(&p),
                crate::doc_tab::normalize_path_key(&pic)
            );
        }
        _ => panic!("expected local Path ImageSource for relative %20 URI"),
    }

    let with_query: SharedUri = "assets/my%20pic.png?w=200#hero".into();
    match resolve_markdown_image(Some(dir.path.clone()), &with_query) {
        ImageSource::Resource(Resource::Path(p)) => {
            assert_eq!(
                crate::doc_tab::normalize_path_key(&p),
                crate::doc_tab::normalize_path_key(&pic)
            );
        }
        _ => panic!("expected query/fragment to be stripped for local image"),
    }

    let pic_url_path = pic.to_string_lossy().replace('\\', "/").replace(' ', "%20");
    let inside_uri: SharedUri = if cfg!(windows) {
        format!("file:///{pic_url_path}?v=1#top").into()
    } else {
        format!("file://{pic_url_path}?v=1#top").into()
    };
    match resolve_markdown_image(Some(dir.path.clone()), &inside_uri) {
        ImageSource::Resource(Resource::Path(p)) => {
            assert_eq!(
                crate::doc_tab::normalize_path_key(&p),
                crate::doc_tab::normalize_path_key(&pic)
            );
        }
        _ => panic!("expected contained file:// URI inside base_dir to resolve"),
    }

    // Without base_dir, outside base_dir, traversal, remote host, and UNC must all be blocked.
    let outside_url_path = outside_pic
        .to_string_lossy()
        .replace('\\', "/")
        .replace(' ', "%20");
    let outside_uri: SharedUri = if cfg!(windows) {
        format!("file:///{outside_url_path}").into()
    } else {
        format!("file://{outside_url_path}").into()
    };
    let traversal: SharedUri = format!(
        "../{}/secret.png",
        outside_dir.path.file_name().unwrap().to_string_lossy()
    )
    .into();
    let abs_outside: SharedUri = outside_pic.to_string_lossy().into_owned().into();
    for blocked in [
        inside_uri,
        outside_uri.clone(),
        "file://evil.example/share/a.png".into(),
        r"\\evil.example\share\a.png".into(),
        "//evil.example/share/a.png".into(),
        "file:////evil.example/share/a.png".into(),
    ] {
        assert!(
            !matches!(
                resolve_markdown_image(None, &blocked),
                ImageSource::Resource(Resource::Path(_))
            ),
            "expected blocked image URI without base_dir: {blocked}"
        );
    }
    for blocked in [
        outside_uri,
        traversal,
        abs_outside,
        "file://evil.example/share/a.png".into(),
        r"\\evil.example\share\a.png".into(),
        "//evil.example/share/a.png".into(),
    ] {
        assert!(
            !matches!(
                resolve_markdown_image(Some(dir.path.clone()), &blocked),
                ImageSource::Resource(Resource::Path(_))
            ),
            "expected blocked image URI with base_dir: {blocked}"
        );
    }
}

#[gpui::test]
fn p2_7_and_followup_item4_ime_esc_dedup_subs_and_deferred_sync(cx: &mut TestAppContext) {
    let dir = TempDir::new("perf_and_p2_7");
    let md_path = dir.path.join("Note.md");
    fs::write(&md_path, "# Initial Heading\n\nBody text").unwrap();

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert!(this.open_file_path(md_path.clone(), window, cx));
            // Windows case-insensitive dedup
            #[cfg(windows)]
            {
                let upper = dir.path.join("NOTE.MD");
                assert!(this.open_file_path(upper, window, cx));
                assert_eq!(this.tabs.len(), 1);
            }

            // Switch to Source mode and edit through EditorState -> triggers InputEvent::Change.
            this.set_active_view_mode(ViewMode::Source, window, cx);
        });
    });

    let editor = ws.read_with(vcx, |this, _| this.tabs[0].editor_state.clone());
    vcx.update(|window, cx| {
        editor.update(cx, |ed, cx| {
            let end = ed.text().len();
            ed.set_selected_range(end..end, cx);
            ed.replace("\n\n## Added Heading", window, cx);
        });
    });

    ws.read_with(vcx, |this, _| {
        // Immediately after pull_from_editor, derived metadata and blocks are deferred.
        assert!(this.tabs[0].revision > this.tabs[0].derived_revision);
        assert!(this.tabs[0].revision > this.tabs[0].blocks_synced_revision);
        assert_eq!(this.tabs[0].outline.len(), 1);
    });

    // Advance past the 150ms debounce window.
    vcx.background_executor
        .advance_clock(Duration::from_millis(200));
    vcx.run_until_parked();

    ws.read_with(vcx, |this, _| {
        assert_eq!(this.tabs[0].derived_revision, this.tabs[0].revision);
        assert_eq!(this.tabs[0].outline.len(), 2);
        // Source mode skips blocks + preview_state until mode switch!
        assert!(this.tabs[0].blocks_synced_revision < this.tabs[0].revision);
    });

    // Switching to Live flushes the block list synchronously.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.set_active_view_mode(ViewMode::Live, window, cx);
            assert_eq!(this.tabs[0].blocks_synced_revision, this.tabs[0].revision);
            assert_eq!(this.tabs[0].blocks.len(), 3);
        });
    });

    // Esc respects IME composition and closes find_bar when not composing.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.open_find_bar(window, cx);
        });
    });
    draw(vcx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.find_input.update(cx, |st, cx| {
                st.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            });
            assert!(this.find_input.read(cx).is_composing());
        });
    });
    vcx.simulate_keystrokes("escape");
    ws.read_with(vcx, |this, _| {
        assert!(
            this.find_open,
            "Esc during IME composition must not close find bar"
        );
    });

    // Clear composition and press Esc -> closes find bar.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.find_input.update(cx, |st, cx| {
                st.unmark_text(window, cx);
            });
        });
    });
    vcx.simulate_keystrokes("escape");
    ws.read_with(vcx, |this, _| {
        assert!(!this.find_open);
    });

    // Toggle Outline panel ensures derived sync.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            let subs_before = this.subscription_count();
            this.force_close_tab(0, window, cx);
            assert!(
                this.subscription_count() < subs_before,
                "closing a tab must prune its subscription"
            );
            let _ = LeftPanel::Outline;
        });
    });
}

#[gpui::test]
fn p1_17_workspace_honors_initial_paths_with_sample_and_toasts_missing(cx: &mut TestAppContext) {
    let dir = TempDir::new("cli_init");
    let existing = dir.path.join("cli.md");
    fs::write(&existing, "# From CLI").unwrap();
    let missing = dir.path.join("does_not_exist.md");

    cx.update(|cx| {
        gpui_component::init(cx);
    });
    let mut captured = None;
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        let ws = cx
            .new(|cx| WorkspaceView::new(vec![existing.clone(), missing], true, false, window, cx));
        captured = Some(ws.clone());
        Root::new(ws, window, cx)
    });
    vcx.run_until_parked();
    let ws = captured.unwrap();

    ws.read_with(vcx, |this, _| {
        // Both `cli.md` and the sample guide are open, and missing file produced an error toast.
        assert_eq!(this.tabs.len(), 2);
        assert_eq!(this.tabs[0].path.as_ref(), Some(&existing));
        assert!(this.toast.as_ref().is_some_and(|t| t.1));
    });
}

#[gpui::test]
fn track_b_wps_opens_unsupported_and_hex_round_trip(cx: &mut TestAppContext) {
    let dir = TempDir::new("wps_guard");
    let wps = dir.path.join("report.wps");
    let mut bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    bytes.extend_from_slice(b"WPS Document payload\0\0binary bytes");
    fs::write(&wps, &bytes).unwrap();

    let (ws, vcx) = open_workspace(cx);
    let tab_id = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert!(this.open_file_path(wps.clone(), window, cx));
            let tab = &this.tabs[0];
            assert!(
                matches!(tab.special_state, TabSpecialState::Unsupported(_)),
                ".wps must open into the Unsupported strategy card, never Editable"
            );
            assert!(
                tab.content.is_empty(),
                "WPS bytes must never be decoded into EditorState"
            );
            assert!(!tab.is_markdown());
            assert!(tab.is_read_only_surface());
            assert!(!tab.is_large_read_only());
            this.apply_markdown_heading(1, window, cx);
            assert!(this.tabs[0].content.is_empty());
            this.tabs[0].id
        })
    });
    // Renders the strategy card without panicking.
    draw(vcx);

    vcx.update(|_, cx| {
        ws.update(cx, |this, cx| {
            this.enter_hex_inspect(tab_id, cx);
            assert!(this.tabs[0].is_hex_inspect());
            assert!(this.tabs[0].is_read_only_surface());
        });
    });
    // Renders the virtualized hex + ASCII viewer without panicking.
    draw(vcx);

    vcx.update(|_, cx| {
        ws.update(cx, |this, cx| {
            this.exit_hex_inspect(tab_id, cx);
            assert!(this.tabs[0].is_unsupported());
            assert!(matches!(
                this.tabs[0].special_state,
                TabSpecialState::Unsupported(_)
            ));
        });
    });
    draw(vcx);
}

#[gpui::test]
fn track_b_context_menu_clamps_esc_and_file_dialogs(cx: &mut TestAppContext) {
    let dir = TempDir::new("ctx_file_ops");
    let notes = dir.path.join("notes.md");
    let renamed = dir.path.join("renamed.md");

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.session.workspace_folder = Some(dir.path.clone());
            this.refresh_dir_cache(cx);

            // Raw click anchor is preserved; `anchored().snap_to_window()` keeps the
            // floating menu inside the viewport at render time.
            this.open_context_menu(
                ContextMenuTarget::Folder(dir.path.clone()),
                point(px(320.), px(240.)),
                window,
                cx,
            );
            let menu = this.context_menu.as_ref().expect("menu must open");
            assert_eq!(f32::from(menu.position.x), 320.0);
            assert_eq!(f32::from(menu.position.y), 240.0);
            let vp = window.viewport_size();
            assert!(f32::from(menu.position.x) < f32::from(vp.width));
            assert!(f32::from(menu.position.y) < f32::from(vp.height));
        });
    });
    draw(vcx);
    vcx.simulate_keystrokes("escape");
    ws.read_with(vcx, |this, _| {
        assert!(
            this.context_menu.is_none(),
            "Esc must dismiss the context menu"
        );
    });

    // New file dialog: invalid names must be rejected with localized errors.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.open_create_file_dialog(dir.path.clone(), window, cx);
            let input = match this.file_dialog.as_ref().unwrap() {
                FileDialogState::CreateFile { input, .. } => input.clone(),
                _ => panic!("expected CreateFile dialog"),
            };
            input.update(cx, |st, cx| st.set_value("bad/name.md", window, cx));
            this.submit_file_dialog(window, cx);
            assert!(!dir.path.join("bad").exists());
            match this
                .file_dialog
                .as_ref()
                .expect("dialog stays open on error")
            {
                FileDialogState::CreateFile { error, .. } => {
                    assert_eq!(
                        error.as_deref(),
                        Some(t(this.locale(), Key::NameErrSeparator))
                    );
                }
                _ => panic!("expected CreateFile dialog"),
            }

            input.update(cx, |st, cx| st.set_value("CON", window, cx));
            this.submit_file_dialog(window, cx);
            assert!(!dir.path.join("CON").exists());
            match this
                .file_dialog
                .as_ref()
                .expect("dialog stays open on error")
            {
                FileDialogState::CreateFile { error, .. } => {
                    assert_eq!(
                        error.as_deref(),
                        Some(t(this.locale(), Key::NameErrReserved))
                    );
                }
                _ => panic!("expected CreateFile dialog"),
            }

            input.update(cx, |st, cx| st.set_value("notes.md", window, cx));
            this.submit_file_dialog(window, cx);
            assert!(this.file_dialog.is_none());
            assert!(notes.is_file());
            assert!(
                this.cached_dirs[&dir.path]
                    .iter()
                    .any(|e| e.name == "notes.md")
            );
            assert_eq!(this.tabs.len(), 1);
            assert_eq!(this.tabs[0].path.as_deref(), Some(notes.as_path()));

            // New folder expands its parent and refreshes the cache.
            this.open_create_folder_dialog(dir.path.clone(), window, cx);
            let input = match this.file_dialog.as_ref().unwrap() {
                FileDialogState::CreateFolder { input, .. } => input.clone(),
                _ => panic!("expected CreateFolder dialog"),
            };
            input.update(cx, |st, cx| st.set_value("sub", window, cx));
            this.submit_file_dialog(window, cx);
            assert!(this.file_dialog.is_none());
            assert!(dir.path.join("sub").is_dir());
            assert!(this.expanded_dirs.contains(&dir.path));
            assert!(
                this.cached_dirs[&dir.path]
                    .iter()
                    .any(|e| e.name == "sub" && e.is_dir)
            );

            // Rename rejects illegal characters, then renames and retargets the open tab.
            this.open_rename_dialog(notes.clone(), false, window, cx);
            let input = match this.file_dialog.as_ref().unwrap() {
                FileDialogState::Rename { input, .. } => input.clone(),
                _ => panic!("expected Rename dialog"),
            };
            input.update(cx, |st, cx| st.set_value("a:b.md", window, cx));
            this.submit_file_dialog(window, cx);
            assert!(notes.is_file(), "invalid rename must not touch disk");
            match this
                .file_dialog
                .as_ref()
                .expect("dialog stays open on error")
            {
                FileDialogState::Rename { error, .. } => {
                    assert_eq!(
                        error.as_deref(),
                        Some(t(this.locale(), Key::NameErrInvalidChars))
                    );
                }
                _ => panic!("expected Rename dialog"),
            }

            input.update(cx, |st, cx| st.set_value("renamed.md", window, cx));
            this.submit_file_dialog(window, cx);
            assert!(this.file_dialog.is_none());
            assert!(!notes.exists());
            assert!(renamed.is_file());
            assert_eq!(this.tabs[0].path.as_deref(), Some(renamed.as_path()));
            assert_eq!(this.tabs[0].title, "renamed.md");
            assert!(
                this.cached_dirs[&dir.path]
                    .iter()
                    .any(|e| e.name == "renamed.md")
            );
            assert!(
                this.cached_dirs[&dir.path]
                    .iter()
                    .all(|e| e.name != "notes.md")
            );

            // Dirty open tab triggers the delete warning; delete releases tabs and refreshes cache.
            this.tabs[0].set_content("changed".into(), true, window, cx);
            this.open_delete_dialog(renamed.clone(), false, cx);
            match this.file_dialog.as_ref().unwrap() {
                FileDialogState::ConfirmDelete { has_dirty_tabs, .. } => assert!(*has_dirty_tabs),
                _ => panic!("expected ConfirmDelete dialog"),
            }
            this.confirm_delete_from_dialog(&renamed, window, cx);
            assert!(this.file_dialog.is_none());
            assert!(
                !renamed.exists(),
                "confirmed delete must move the file to trash"
            );
            assert!(
                this.tabs.is_empty(),
                "tabs holding the deleted path must be closed before deleting"
            );
            assert!(
                this.cached_dirs[&dir.path]
                    .iter()
                    .all(|e| e.name != "renamed.md")
            );
        });
    });
}

#[gpui::test]
fn track_b_large_file_async_load_and_cancel_counterexample(cx: &mut TestAppContext) {
    let dir = TempDir::new("async_large");
    let mut content = String::new();
    for i in 0..12_000 {
        content.push_str(&format!(
            "line {i} padding padding padding padding padding padding\n"
        ));
    }
    let content_len = content.len();
    assert!(content_len > ASYNC_LOAD_THRESHOLD_BYTES);
    let big = dir.path.join("big.log");
    fs::write(&big, &content).unwrap();

    let (ws, vcx) = open_workspace(cx);
    let tab_id = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert!(this.open_file_path(big.clone(), window, cx));
            let tab = &this.tabs[0];
            assert!(
                tab.is_loading(),
                ">512 KB files must open a Loading placeholder"
            );
            assert!(matches!(tab.special_state, TabSpecialState::Loading { .. }));
            tab.id
        })
    });
    // Renders the animated loading stage without panicking, then pumps all streaming chunks.
    draw(vcx);
    for _ in 0..100 {
        vcx.run_until_parked();
        let done = ws.read_with(vcx, |this, _| {
            this.tabs
                .iter()
                .find(|t| t.id == tab_id)
                .is_some_and(|t| !t.is_loading() && !t.is_streaming())
        });
        if done {
            break;
        }
        vcx.background_executor
            .advance_clock(Duration::from_millis(20));
    }
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.tabs.len(), 1);
        let tab = &this.tabs[0];
        assert_eq!(
            tab.id, tab_id,
            "background result must replace the tab in place"
        );
        assert!(!tab.is_loading());
        assert!(!tab.is_streaming());
        assert!(matches!(tab.special_state, TabSpecialState::None));
        assert!(!tab.is_large_read_only());
        assert_eq!(tab.content.len(), content_len);
    });

    // Counterexample: cancelling mid-flight removes the placeholder and aborts the load.
    let big2 = dir.path.join("big2.log");
    fs::write(&big2, &content).unwrap();
    let cancelled_id = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert!(this.open_file_path(big2.clone(), window, cx));
            let id = this
                .tabs
                .iter()
                .find(|t| t.path.as_deref() == Some(big2.as_path()))
                .expect("loading placeholder must exist")
                .id;
            assert!(this.tabs.iter().find(|t| t.id == id).unwrap().is_loading());
            this.cancel_loading_tab(id, window, cx);
            assert!(this.tabs.iter().all(|t| t.id != id));
            id
        })
    });
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| {
        assert!(
            this.tabs.iter().all(|t| t.id != cancelled_id),
            "cancelled loading tab must never be resurrected"
        );
        assert_eq!(this.tabs.len(), 1);
    });
}

#[gpui::test]
fn track_b_sidebar_uses_roomy_tokens_and_marks_wps_unsupported(cx: &mut TestAppContext) {
    let dir = TempDir::new("sidebar_tokens");
    fs::write(dir.path.join("report.wps"), [0xD0, 0xCF, 0x11, 0xE0]).unwrap();
    fs::write(dir.path.join("note.md"), "# hi").unwrap();

    let entries = nib_app_core::list_directory(&dir.path);
    let wps = entries.iter().find(|e| e.name == "report.wps").unwrap();
    assert!(wps.is_unsupported, ".wps must be flagged is_unsupported");
    let md = entries.iter().find(|e| e.name == "note.md").unwrap();
    assert!(!md.is_unsupported);

    let sidebar_src = include_str!("sidebar.rs");
    assert!(sidebar_src.contains("FILE_TREE_GAP"));
    assert!(sidebar_src.contains("FILE_TREE_INDENT"));
    assert!(sidebar_src.contains("FILE_ROW_H"));
    assert!(sidebar_src.contains("alpha(p.border, 0.42)"));
    assert!(sidebar_src.contains("classify_extension"));
    assert!(sidebar_src.contains("Ico::FileSpreadsheet"));
    assert!(sidebar_src.contains("Ico::FileImage"));
    assert!(sidebar_src.contains("Ico::FileArchive"));
    assert!(sidebar_src.contains("Ico::FileExclamationPoint"));
    assert!(sidebar_src.contains("Key::CtxNewFile"));
    assert!(sidebar_src.contains("Key::CtxNewFolder"));

    let menu_src = include_str!("context_menu.rs");
    for key in [
        "Key::CtxOpen",
        "Key::CtxOpenDefault",
        "Key::CtxRevealInExplorer",
        "Key::CtxNewFile",
        "Key::CtxNewFolder",
        "Key::CtxRename",
        "Key::CtxCopyPath",
        "Key::CtxDelete",
        "Key::CtxRefresh",
        "Key::CtxCloseTab",
        "Key::CtxCloseOtherTabs",
        "Key::CtxCloseSavedTabs",
    ] {
        assert!(
            menu_src.contains(key),
            "context menu must use localized {key}"
        );
    }

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.session.workspace_folder = Some(dir.path.clone());
            this.refresh_dir_cache(cx);
            this.left_panel = Some(LeftPanel::Files);
            let _ = window;
        });
    });
    draw(vcx);
}

#[gpui::test]
fn tab_bar_context_menu_close_left_right_others_all_and_disabled_states(cx: &mut TestAppContext) {
    let dir = TempDir::new("tab_ctx_menu");
    let f1 = dir.path.join("a.md");
    let f2 = dir.path.join("b.md");
    let f3 = dir.path.join("c.md");
    let f4 = dir.path.join("d.md");
    for f in [&f1, &f2, &f3, &f4] {
        fs::write(f, "# doc").unwrap();
    }

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            for f in [&f1, &f2, &f3, &f4] {
                assert!(this.open_file_path(f.clone(), window, cx));
            }
            assert_eq!(this.tabs.len(), 4);
            let ids: Vec<u64> = this.tabs.iter().map(|t| t.id).collect();

            // Leftmost tab disables CloseTabsLeft and enables CloseTabsRight.
            let t0 = ContextMenuTarget::Tab {
                tab_id: ids[0],
                path: Some(f1.clone()),
            };
            let caps0 = TabBarCaps::from_tabs(&this.tabs, &t0);
            let acts0 = context_menu_actions(&t0, this.locale(), &caps0);
            assert!(acts0.contains(&(MenuAction::CloseTabsLeft(ids[0]), false)));
            assert!(acts0.contains(&(MenuAction::CloseTabsRight(ids[0]), true)));
            assert!(acts0.contains(&(MenuAction::CloseOtherTabs(ids[0]), true)));
            assert!(acts0.contains(&(MenuAction::CloseAllTabs, true)));
            assert!(acts0.contains(&(MenuAction::CopyText("a.md".into()), true)));
            assert!(acts0.contains(&(MenuAction::OpenDefault(f1.clone()), true)));

            // Rightmost tab disables CloseTabsRight and enables CloseTabsLeft.
            let t3 = ContextMenuTarget::Tab {
                tab_id: ids[3],
                path: Some(f4.clone()),
            };
            let caps3 = TabBarCaps::from_tabs(&this.tabs, &t3);
            let acts3 = context_menu_actions(&t3, this.locale(), &caps3);
            assert!(acts3.contains(&(MenuAction::CloseTabsLeft(ids[3]), true)));
            assert!(acts3.contains(&(MenuAction::CloseTabsRight(ids[3]), false)));

            // TabBar empty-area menu offers NewDoc / OpenFileDialog / CloseSaved / CloseAll.
            let caps_bar = TabBarCaps::from_tabs(&this.tabs, &ContextMenuTarget::TabBar);
            let acts_bar =
                context_menu_actions(&ContextMenuTarget::TabBar, this.locale(), &caps_bar);
            assert!(acts_bar.contains(&(MenuAction::NewDoc, true)));
            assert!(acts_bar.contains(&(MenuAction::OpenFileDialog, true)));
            assert!(acts_bar.contains(&(MenuAction::CloseSavedTabs, true)));
            assert!(acts_bar.contains(&(MenuAction::CloseAllTabs, true)));

            // Close tabs to the left of tab[2] while tab[0] is dirty:
            // tab[1] (clean) closes, tab[0] (dirty) stays open & prompts!
            this.tabs[0].set_content("dirty edit".into(), true, window, cx);
            this.close_tabs_left(ids[2], window, cx);
            assert_eq!(
                this.tabs.len(),
                3,
                "clean left tab[1] must close while dirty tab[0] stays"
            );
            assert_eq!(this.pending_close_tab_id, Some(ids[0]));
            this.cancel_pending_close(cx);

            // Close tabs to the right of tab[2] (now at index 1): closes tab[3] (clean).
            this.close_tabs_right(ids[2], window, cx);
            assert_eq!(this.tabs.len(), 2);
            assert!(this.tabs.iter().all(|t| t.id != ids[3]));

            // Close all tabs: closes clean tab[2], prompts on dirty tab[0].
            this.close_all_tabs(window, cx);
            assert_eq!(this.tabs.len(), 1);
            assert_eq!(this.tabs[0].id, ids[0]);
            assert_eq!(this.pending_close_tab_id, Some(ids[0]));
        });
    });
    draw(vcx);
}

#[gpui::test]
fn review_counterexamples_delete_failure_stale_load_and_exiting_dialog_guards(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new("review_guards");
    let keep = dir.path.join("keep.md");
    fs::write(&keep, "initial").unwrap();

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            // 1. Delete failure counterexample: dirty tab must NOT be lost if trash fails.
            assert!(this.open_file_path(keep.clone(), window, cx));
            this.tabs[0].set_content("unsaved precious work".into(), true, window, cx);
            // Remove the file underneath so delete_entry_to_trash fails with "does not exist".
            fs::remove_file(&keep).unwrap();
            this.open_delete_dialog(keep.clone(), false, cx);
            this.confirm_delete_from_dialog(&keep, window, cx);
            assert_eq!(
                this.tabs.len(),
                1,
                "failed delete must keep open dirty tab intact"
            );
            assert_eq!(this.tabs[0].content, "unsaved precious work");
            assert!(this.toast.as_ref().is_some_and(|t| t.1));

            // 2. Successful delete prunes session.recent_files.
            let doomed = dir.path.join("doomed.md");
            fs::write(&doomed, "bye").unwrap();
            assert!(this.open_file_path(doomed.clone(), window, cx));
            assert!(this.session.recent_files.iter().any(|p| p == &doomed));
            this.open_delete_dialog(doomed.clone(), false, cx);
            this.confirm_delete_from_dialog(&doomed, window, cx);
            assert!(
                this.session.recent_files.iter().all(|p| p != &doomed),
                "successful delete must prune deleted path from recent_files"
            );

            // 3. Exiting unsaved-dialog guard: discard after cancel is a no-op.
            let tab_id = this.tabs[0].id;
            this.pending_close_tab_id = Some(tab_id);
            this.cancel_pending_close(cx);
            this.discard_pending_close(tab_id, window, cx);
            assert_eq!(
                this.tabs.len(),
                1,
                "discard_pending_close after cancel must not close the tab"
            );

            // 4. Stale async load generation guard: old LoadProgress must not clobber newer load.
            let old_prog = nib_app_core::LoadProgress::new(100);
            let new_prog = nib_app_core::LoadProgress::new(100);
            let load_path = dir.path.join("restarted.log");
            let load_id = 9999u64;
            let loading_tab = crate::doc_tab::DocTab::new_loading(
                load_id,
                load_path.clone(),
                100,
                new_prog.clone(),
                window,
                cx,
            );
            this.tabs.push(loading_tab);
            // Deliver a stale Cancelled result with old_prog: must be ignored!
            this.apply_stream_events(
                load_id,
                &old_prog,
                vec![nib_app_core::StreamEvent::Cancelled],
                window,
                cx,
            );
            assert!(
                this.tabs.iter().any(|t| t.id == load_id && t.is_loading()),
                "stale async load completion must not close a restarted loading tab"
            );
        });
    });
}

#[gpui::test]
fn track_b_context_menu_real_right_click_visible_and_dismiss(cx: &mut TestAppContext) {
    let dir = TempDir::new("ctx_real_click");
    let file = dir.path.join("note.md");
    fs::write(&file, "# note").unwrap();

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.session.workspace_folder = Some(dir.path.clone());
            this.refresh_dir_cache(cx);
            this.left_panel = Some(LeftPanel::Files);
            this.settings.sidebar_open = true;
            this.focus_mode = false;
            assert!(this.open_file_path(file.clone(), window, cx));
        });
    });
    // Let the sidebar slide-in spring settle regardless of initial sidebar_open setting.
    for _ in 0..40 {
        vcx.background_executor
            .advance_clock(Duration::from_millis(30));
        draw(vcx);
        vcx.run_until_parked();
    }
    let vp = vcx.update(|window, _| window.viewport_size());

    // Real right mouse-down on the first file tree row in the sidebar.
    let mut opened = false;
    for y in [150.0f32, 160.0, 170.0, 180.0, 190.0, 200.0, 210.0, 220.0] {
        vcx.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position: point(px(110.), px(y)),
            ..Default::default()
        });
        let has = ws.read_with(vcx, |this, _| {
            matches!(
                this.context_menu.as_ref().map(|m| &m.target),
                Some(ContextMenuTarget::File(_))
            )
        });
        if has {
            opened = true;
            break;
        }
        vcx.update(|_, cx| {
            ws.update(cx, |this, cx| this.close_context_menu(cx));
        });
    }
    assert!(
        opened,
        "real right-click on a tree row must open the file context menu"
    );
    draw(vcx);
    ws.read_with(vcx, |this, _| {
        let menu = this
            .context_menu
            .as_ref()
            .expect("context menu must stay open");
        let mx = f32::from(menu.position.x);
        let my = f32::from(menu.position.y);
        assert!(
            (0.0..=f32::from(vp.width)).contains(&mx),
            "menu x {mx} out of viewport"
        );
        assert!(
            (0.0..=f32::from(vp.height)).contains(&my),
            "menu y {my} out of viewport"
        );
    });
    let menu_src = include_str!("context_menu.rs");
    assert!(menu_src.contains("deferred("));
    assert!(menu_src.contains("anchored()"));
    assert!(menu_src.contains("snap_to_window()"));
    assert!(menu_src.contains("on_mouse_down_out"));

    // Clicking outside the floating card dismisses it.
    vcx.simulate_click(
        point(
            px(f32::from(vp.width) - 24.),
            px(f32::from(vp.height) - 48.),
        ),
        Modifiers::default(),
    );
    draw(vcx);
    ws.read_with(vcx, |this, _| {
        assert!(
            this.context_menu.is_none(),
            "outside click must dismiss the menu"
        );
    });

    // Real right mouse-down on the first tab chip in the title bar.
    let mut tab_opened = false;
    for x in [90.0f32, 110.0, 130.0, 150.0, 170.0, 190.0, 210.0] {
        vcx.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position: point(px(x), px(19.)),
            ..Default::default()
        });
        let is_tab = ws.read_with(vcx, |this, _| {
            matches!(
                this.context_menu.as_ref().map(|m| &m.target),
                Some(ContextMenuTarget::Tab { .. })
            )
        });
        if is_tab {
            tab_opened = true;
            break;
        }
        vcx.update(|_, cx| {
            ws.update(cx, |this, cx| this.close_context_menu(cx));
        });
    }
    assert!(
        tab_opened,
        "real right-click on a tab chip must open the tab context menu"
    );
    draw(vcx);
    draw(vcx);
    // Actually click the FIRST menu item ("Close Tab") at the anchored card coordinates
    // to prove the menu is truly painted on-screen and interactive (not swallowed by card/titlebar)!
    let menu_anchor = ws.read_with(vcx, |this, _| {
        this.context_menu
            .as_ref()
            .expect("tab context menu open")
            .position
    });
    let first_item_click = point(menu_anchor.x + px(40.), menu_anchor.y + px(20.));
    vcx.simulate_click(first_item_click, Modifiers::default());
    draw(vcx);
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| {
        assert!(
            this.context_menu.is_none(),
            "clicking Close Tab menu item must dismiss the menu"
        );
        assert!(
            this.tabs.is_empty(),
            "clicking Close Tab in the painted context menu must actually close the tab!"
        );
    });
}

#[gpui::test]
fn track_b_large_file_vertical_wheel_scrolls_down_without_horizontal_drift(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new("large_mmap_wheel");
    let path = dir.path.join("wide.log");
    let long_line = "x".repeat(300);
    let mut content = String::new();
    for i in 0..400 {
        content.push_str(&format!("{i:04} {long_line}\n"));
    }
    fs::write(&path, &content).unwrap();
    let mmap = nib_app_core::LargeMmapFile::open(&path).unwrap();

    let (ws, vcx) = open_workspace(cx);
    let vp = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.left_panel = None;
            this.focus_mode = false;
            let tab = crate::doc_tab::DocTab::from_loaded(
                777,
                path.clone(),
                nib_app_core::LoadedFile::LargeReadOnly(mmap),
                ViewMode::Source,
                window,
                cx,
            );
            this.tabs.push(tab);
            this.active_tab = Some(0);
            window.viewport_size()
        })
    });
    draw(vcx);
    draw(vcx);
    vcx.update(|_, cx| {
        ws.update(cx, |this, cx| {
            this.tabs[0].large_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        });
    });
    draw(vcx);
    let wheel_at = point(
        px(f32::from(vp.width) * 0.72),
        px(f32::from(vp.height) * 0.55),
    );
    vcx.simulate_event(ScrollEvent {
        position: wheel_at,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-240.))),
        ..Default::default()
    });
    draw(vcx);
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| {
        let offset = this.tabs[0].large_scroll.0.borrow().base_handle.offset();
        assert!(
            offset.y < px(-20.),
            "vertical wheel must scroll the large-file view downward, got {offset:?}"
        );
        assert_eq!(
            offset.x,
            px(0.),
            "vertical wheel must never drift horizontally: {offset:?}"
        );
    });
}

fn start_test_stream(
    ws: &mut WorkspaceView,
    path: PathBuf,
    total: u64,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> std::sync::Arc<nib_app_core::LoadProgress> {
    let progress = nib_app_core::LoadProgress::new(total);
    ws.new_document(window, cx);
    let tab = ws.active_tab_mut().unwrap();
    let id = tab.id;
    tab.path = Some(path);
    tab.special_state = TabSpecialState::Loading {
        byte_len: total,
        progress: progress.clone(),
    };
    let start = nib_app_core::StreamEvent::Start {
        total_bytes: total,
        encoding: nib_app_core::Encoding::Utf8,
        line_ending: nib_app_core::LineEnding::Lf,
        lossy: false,
        text: "abc".into(),
        received_bytes: 3,
        done: false,
    };
    assert!(!ws.apply_stream_events(id, &progress, vec![start], window, cx));
    progress
}

fn last_test_chunk() -> nib_app_core::StreamEvent {
    nib_app_core::StreamEvent::Chunk {
        encoding: nib_app_core::Encoding::Utf8,
        text: "中文".into(),
        received_bytes: 9,
        lossy: false,
        done: true,
    }
}

#[gpui::test]
fn editor_local_external_change_is_not_overwritten(cx: &mut TestAppContext) {
    let dir = TempDir::new("external_edit");
    let path = dir.path.join("notes.txt");
    fs::write(&path, "old").unwrap();
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_file_path(path.clone(), window, cx);
            ws.tabs[0].set_content("mine".into(), true, window, cx);
            fs::write(&path, "changed on disk").unwrap();
            ws.save_active_document(false, window, cx);
            assert!(ws.tabs[0].dirty);
            assert!(ws.toast.as_ref().is_some_and(|t| t.1));
        })
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), "changed on disk");
}

#[gpui::test]
fn editor_stream_edit_keeps_tail_and_selection(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let progress = start_test_stream(ws, "stream.txt".into(), 9, window, cx);
            let tab = &mut ws.tabs[0];
            let id = tab.id;
            tab.editor_state.update(cx, |ed, cx| {
                ed.set_selected_range(1..2, cx);
                ed.replace("B", window, cx);
                ed.set_selected_range(1..2, cx);
            });
            assert!(tab.pull_from_editor(cx));
            assert!(ws.apply_stream_events(id, &progress, vec![last_test_chunk()], window, cx));
            let tab = &ws.tabs[0];
            assert_eq!(tab.content, "aBc中文");
            assert_eq!(tab.editor_state.read(cx).text().to_string(), tab.content);
            assert_eq!(tab.editor_state.read(cx).selected_range(), 1..2);
            assert!(tab.dirty && tab.stream.is_none());
        })
    });
}

#[gpui::test]
fn editor_stream_partial_does_not_overwrite_original(cx: &mut TestAppContext) {
    let dir = TempDir::new("partial");
    let path = dir.path.join("original.txt");
    fs::write(&path, "abc中文").unwrap();
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let progress = start_test_stream(ws, path.clone(), 9, window, cx);
            let id = ws.tabs[0].id;
            ws.tabs[0].set_content("edit".into(), true, window, cx);
            ws.save_active_document(false, window, cx);
            assert_eq!(fs::read_to_string(&path).unwrap(), "abc中文");
            ws.cancel_stream(id, cx);
            ws.apply_stream_events(id, &progress, vec![last_test_chunk()], window, cx);
            assert!(ws.tabs[0].stream.as_ref().is_some_and(|s| s.partial));
            ws.save_active_document(false, window, cx);
            assert_eq!(fs::read_to_string(&path).unwrap(), "abc中文");
            assert!(ws.tabs[0].dirty);
        })
    });
}

#[gpui::test]
fn editor_budget_reserves_loading_tabs_and_falls_back_to_mmap(cx: &mut TestAppContext) {
    let dir = TempDir::new("budget");
    let path = dir.path.join("third.log");
    fs::write(&path, "text\n".repeat(500_000)).unwrap();
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let total = 256 * 1024 * 1024;
            start_test_stream(ws, "first.log".into(), total, window, cx);
            ws.tabs.push(crate::doc_tab::DocTab::new_loading(
                500,
                "second.log".into(),
                total,
                nib_app_core::LoadProgress::new(total),
                window,
                cx,
            ));
            ws.open_file_path(path.clone(), window, cx);
            assert!(ws.tabs[2].budget_read_only);
        })
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            assert!(ws.tabs[2].is_large_read_only());
            ws.force_close_tab(2, window, cx);
            ws.force_close_tab(1, window, cx);
            ws.open_file_path(path, window, cx);
            assert!(!ws.tabs[1].budget_read_only);
            ws.force_close_tab(1, window, cx);
        })
    });
}

#[gpui::test]
fn editor_local_rope_save_retains_edits_made_during_write(cx: &mut TestAppContext) {
    let dir = TempDir::new("snapshot");
    let path = dir.path.join("large.log");
    fs::write(&path, "old").unwrap();
    let (ws, vcx) = open_workspace(cx);
    let content = "1234567890 中文\n".repeat(130_000);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_file_path(path.clone(), window, cx);
            ws.tabs[0].set_rope_content(Rope::from(content.as_str()), window, cx);
            assert!(ws.tabs[0].rope_only() && ws.tabs[0].content.is_empty());
            assert_eq!(ws.tabs[0].stats.lines, 130_001);
            ws.save_active_document(false, window, cx);
            assert!(ws.tabs[0].saving);
            ws.tabs[0].editor_state.update(cx, |ed, cx| {
                ed.set_selected_range(0..1, cx);
                ed.replace("A", window, cx);
            });
            assert!(!ws.handle_window_should_close(window, cx));
        })
    });
    vcx.run_until_parked();
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            assert!(!ws.tabs[0].saving && ws.tabs[0].dirty);
            assert!(ws.tabs[0].content.is_empty());
            ws.save_active_document(false, window, cx);
        })
    });
    vcx.run_until_parked();
    ws.read_with(vcx, |ws, _| assert!(!ws.tabs[0].dirty));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("A{}", &content[1..])
    );
}

#[gpui::test]
fn editor_large_stream_round_trip(cx: &mut TestAppContext) {
    // Set NIB_TEST_FULL_FILE=1 to exercise the exact 256 MiB boundary locally.
    let full = std::env::var_os("NIB_TEST_FULL_FILE").is_some();
    let mib = if full { 256 } else { 3 };
    let dir = TempDir::new("stream_round_trip");
    let path = dir.path.join("large.log");
    let line = format!("{}中文\t\n", "a".repeat(56));
    assert_eq!(line.len(), 64);
    let block = line.repeat(16_384);
    {
        use std::io::Write;
        let mut output = fs::File::create(&path).unwrap();
        for _ in 0..mib {
            output.write_all(block.as_bytes()).unwrap();
        }
    }
    let (ws, vcx) = open_workspace(cx);
    let start = std::time::Instant::now();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.settings.word_wrap = false;
            assert!(ws.open_file_path(path.clone(), window, cx));
        })
    });
    let mut first = None;
    for _ in 0..(mib * 6 + 20) {
        vcx.run_until_parked();
        let done = ws.read_with(vcx, |ws, _| {
            let tab = &ws.tabs[0];
            if !tab.is_loading() {
                first.get_or_insert(start.elapsed());
            }
            !tab.is_loading() && !tab.is_streaming()
        });
        if done {
            break;
        }
        vcx.background_executor
            .advance_clock(Duration::from_millis(5));
    }
    let loaded = start.elapsed();
    draw(vcx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let tab = &ws.tabs[0];
            assert!(tab.stream.is_none() && tab.rope_only() && !tab.dirty);
            assert_eq!(tab.editor_state.read(cx).text().len(), mib * block.len());
            assert!(tab.content.is_empty());
            assert_eq!(tab.stats.lines, mib * 16_384 + 1);
            tab.editor_state.update(cx, |ed, cx| {
                let end = ed.text().len();
                ed.set_selected_range(end - 8..end - 2, cx);
                ed.replace("结尾", window, cx);
            });
            ws.save_active_document(false, window, cx);
        })
    });
    vcx.run_until_parked();
    let saved = start.elapsed();
    ws.read_with(vcx, |ws, _| {
        assert!(!ws.tabs[0].dirty && !ws.tabs[0].saving)
    });
    use std::io::Read;
    let mut f = fs::File::open(path).unwrap();
    let mut bytes = vec![0; block.len()];
    for i in 0..mib {
        f.read_exact(&mut bytes).unwrap();
        if i + 1 == mib {
            assert!(bytes.ends_with("结尾\t\n".as_bytes()));
            assert_eq!(
                &bytes[..bytes.len() - 8],
                &block.as_bytes()[..bytes.len() - 8]
            );
        } else {
            assert!(bytes == block.as_bytes());
        }
    }
    assert_eq!(f.read(&mut bytes).unwrap(), 0);
    eprintln!(
        "{mib} MiB: first chunk {first:?}, load {loaded:?}, draw+edit+save {:?}",
        saved - loaded
    );
    #[cfg(windows)]
    {
        // Kernel-maintained peaks, read once at exit (no external sampling race).
        #[repr(C)]
        #[derive(Default, Clone, Copy)]
        struct Pmc {
            cb: u32,
            page_fault: u32,
            peak_ws: usize,
            ws: usize,
            q_peak_pool: usize,
            q_pool: usize,
            q_peak_np: usize,
            q_np: usize,
            pagefile: usize,
            peak_pagefile: usize,
        }
        #[link(name = "psapi")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn GetProcessMemoryInfo(p: *mut std::ffi::c_void, c: *mut Pmc, size: u32) -> i32;
        }
        let mut pmc = Pmc {
            cb: std::mem::size_of::<Pmc>() as u32,
            ..Default::default()
        };
        if unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) } != 0 {
            eprintln!(
                "PEAK_MEMORY_MiB ws={:.1} private_commit={:.1}",
                pmc.peak_ws as f64 / 1048576.0,
                pmc.peak_pagefile as f64 / 1048576.0
            );
        }
    }
}

#[gpui::test]
fn track_b_streaming_editor_loads_large_text_cleanly(cx: &mut TestAppContext) {
    let dir = TempDir::new("stream_editor");
    let mut content = String::new();
    for i in 0..20_000 {
        content.push_str(&format!("stream line {i} 中文 padding padding\n"));
    }
    assert!(content.len() > 600 * 1024);
    let path = dir.path.join("stream.txt");
    fs::write(&path, &content).unwrap();

    let (ws, vcx) = open_workspace(cx);
    let tab_id = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert!(this.open_file_path(path.clone(), window, cx));
            assert!(this.tabs[0].is_loading());
            this.tabs[0].id
        })
    });
    for _ in 0..100 {
        vcx.run_until_parked();
        let done = ws.read_with(vcx, |this, _| {
            this.tabs
                .iter()
                .find(|t| t.id == tab_id)
                .is_some_and(|t| !t.is_loading() && !t.is_streaming())
        });
        if done {
            break;
        }
        vcx.background_executor
            .advance_clock(Duration::from_millis(20));
    }
    vcx.run_until_parked();
    let src = include_str!("workspace.rs");
    assert!(src.contains("spawn_file_stream"));
    ws.read_with(vcx, |this, cx| {
        let tab = this
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .expect("streamed tab must stay open");
        assert!(matches!(tab.special_state, TabSpecialState::None));
        assert!(!tab.is_loading());
        assert!(!tab.is_streaming());
        assert!(tab.stream.is_none(), "stream state must finish cleanly");
        assert!(!tab.dirty, "streaming load must never mark the tab dirty");
        assert_eq!(tab.content.len(), content.len());
        assert_eq!(tab.content, content);
        assert_eq!(tab.editor_state.read(cx).value().to_string(), content);
    });
}

#[gpui::test]
fn track_b_extracted_text_notepad_saves_as_txt_and_pdf_stays_unsupported(cx: &mut TestAppContext) {
    let dir = TempDir::new("extracted_mode");
    let wps = dir.path.join("report.wps");
    let original_bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, b'x'];
    fs::write(&wps, &original_bytes).unwrap();
    let txt_target = dir.path.join("report.txt");
    let pdf = dir.path.join("spec.pdf");
    fs::write(&pdf, b"%PDF-1.4\nbinary-ish payload").unwrap();

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            let doc = nib_app_core::ExtractedDocument {
                text: "WPS 标题\n正文内容".into(),
                source_kind: nib_app_core::UnsupportedKind::WpsWriter,
                container: nib_app_core::ContainerHint::Ole2Compound,
                extension: "wps".into(),
                byte_len: original_bytes.len() as u64,
            };
            let tab = crate::doc_tab::DocTab::from_loaded(
                501,
                wps.clone(),
                nib_app_core::LoadedFile::ExtractedText(doc),
                ViewMode::Source,
                window,
                cx,
            );
            this.tabs.push(tab);
            this.active_tab = Some(0);
            let tab = &this.tabs[0];
            assert!(matches!(
                tab.special_state,
                TabSpecialState::ExtractedText(_)
            ));
            assert!(!tab.is_read_only_surface());
            assert!(!tab.is_markdown());
            assert!(!tab.dirty);
            assert_eq!(tab.content, "WPS 标题\n正文内容");

            // PDF stays on the unsupported strategy card.
            assert!(this.open_file_path(pdf.clone(), window, cx));
            let pdf_tab = this
                .tabs
                .iter()
                .find(|t| t.path.as_deref() == Some(pdf.as_path()))
                .expect("pdf tab");
            assert!(
                matches!(
                    &pdf_tab.special_state,
                    TabSpecialState::Unsupported(info)
                        if info.kind == nib_app_core::UnsupportedKind::Pdf
                ),
                "PDF must stay Unsupported(Pdf), never extracted text"
            );
            this.active_tab = Some(0);
        });
    });
    let live_src = include_str!("live_view.rs");
    assert!(live_src.contains("Key::ExtractedTextBanner"));
    assert!(live_src.contains("Key::ExtractedSaveAsTxt"));
    draw(vcx);

    // Editing + Ctrl+S must route through Save-As and write a `.txt` copy.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.active_tab = Some(0);
            this.tabs[0].set_content("WPS 标题\n正文内容\n新增一行".into(), true, window, cx);
            this.save_active_document(false, window, cx);
        });
    });
    let txt_target_for_picker = txt_target.clone();
    vcx.simulate_new_path_selection(move |_| Some(txt_target_for_picker.clone()));
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| {
        let tab = &this.tabs[0];
        assert!(
            matches!(tab.special_state, TabSpecialState::None),
            "saved extracted text must become a normal editable .txt tab"
        );
        assert_eq!(tab.path.as_deref(), Some(txt_target.as_path()));
        assert_eq!(tab.title, "report.txt");
        assert!(!tab.dirty);
    });
    assert_eq!(
        fs::read(&wps).unwrap(),
        original_bytes,
        "original .wps bytes must never be overwritten"
    );
    assert_eq!(
        fs::read_to_string(&txt_target).unwrap(),
        "WPS 标题\n正文内容\n新增一行"
    );
}

#[gpui::test]
fn updater_check_download_and_confirm_flow_with_locale_switch(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let release = nib_app_core::ReleaseInfo {
        tag: "v0.2.4".into(),
        version: "0.2.4".into(),
        html_url: "https://github.com/yanxici/Nib/releases/tag/v0.2.4".into(),
        assets: Vec::new(),
        synthesized_from_redirect: true,
    };
    let prepared = nib_app_core::PreparedUpdate {
        version: "0.2.4".into(),
        asset_path: PathBuf::from(r"C:\Temp\Nib-Setup-0.2.4.exe"),
        portable: false,
        sha256_verified: true,
    };

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert_eq!(this.update_state, crate::updater_ui::UpdateState::Idle);
            assert!(!this.update_confirm_open);

            // Simulate silent check finding an update.
            this.apply_check_outcome(
                Ok(nib_app_core::CheckOutcome::Available(release.clone())),
                true,
                cx,
            );
            assert_eq!(
                this.update_state,
                crate::updater_ui::UpdateState::Available(release.clone())
            );
            assert!(this.toast.is_none(), "silent check must not pop a toast");

            // Simulate download progress; busy state ignores re-check triggers.
            this.update_state = crate::updater_ui::UpdateState::Downloading {
                release: release.clone(),
                percent: 10,
            };
            this.start_update_check(false, cx);
            assert!(matches!(
                this.update_state,
                crate::updater_ui::UpdateState::Downloading { percent: 10, .. }
            ));

            this.apply_download_progress(64, cx);
            assert!(matches!(
                this.update_state,
                crate::updater_ui::UpdateState::Downloading { percent: 64, .. }
            ));

            // Download completes -> opens in-app install confirmation modal.
            this.apply_download_result(Ok(prepared.clone()), cx);
            assert_eq!(
                this.update_state,
                crate::updater_ui::UpdateState::ReadyToInstall(prepared.clone())
            );
            assert!(this.update_confirm_open);

            // Locale switch updates localized presentation dynamically.
            this.settings.locale = "en-US".into();
            this.apply_and_save_settings(window, cx);
            let en =
                crate::updater_ui::update_settings_presentation(this.locale(), &this.update_state);
            assert!(en.status.contains("0.2.4") && en.status.contains("ready"));

            this.settings.locale = "zh-CN".into();
            this.apply_and_save_settings(window, cx);
            let zh =
                crate::updater_ui::update_settings_presentation(this.locale(), &this.update_state);
            assert!(zh.status.contains("0.2.4") && zh.status.contains("就绪"));

            this.dismiss_update_confirm(cx);
            assert!(!this.update_confirm_open);
        });
    });
    draw(vcx);
}

#[gpui::test]
fn updater_install_prompts_unsaved_tabs_and_clears_pending_on_cancel(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let prepared = nib_app_core::PreparedUpdate {
        version: "0.2.4".into(),
        asset_path: PathBuf::from(r"C:\Temp\Nib-Setup-0.2.4.exe"),
        portable: false,
        sha256_verified: true,
    };

    let dirty_id = vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            let id = this.tabs[0].id;
            this.tabs[0].set_content("# Unsaved draft".into(), true, window, cx);
            this.apply_download_result(Ok(prepared.clone()), cx);
            assert!(this.update_confirm_open);

            // Confirming install with a dirty tab must prompt unsaved changes first.
            this.confirm_install_update(window, cx);
            assert!(!this.update_confirm_open);
            assert!(this.pending_close_window);
            assert_eq!(this.pending_close_tab_id, Some(id));
            assert_eq!(this.pending_install_update.as_ref(), Some(&prepared));
            id
        })
    });
    draw(vcx);

    // Cancelling the unsaved prompt must also clear pending_install_update so
    // a later normal close does not launch an installer.
    vcx.update(|_, cx| {
        ws.update(cx, |this, cx| {
            assert_eq!(this.pending_close_tab_id, Some(dirty_id));
            this.cancel_pending_close(cx);
            assert!(!this.pending_close_window);
            assert_eq!(this.pending_close_tab_id, None);
            assert_eq!(this.pending_install_update, None);
        });
    });
}

#[gpui::test]
fn updater_settings_toggle_and_render_smoke(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let release = nib_app_core::ReleaseInfo {
        tag: "v0.2.4".into(),
        version: "0.2.4".into(),
        html_url: "https://github.com/yanxici/Nib/releases/tag/v0.2.4".into(),
        assets: Vec::new(),
        synthesized_from_redirect: true,
    };

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.settings_open = true;
            this.settings_tab = crate::workspace::SettingsTab::General;
            assert!(this.settings.auto_check_updates);
            this.toggle_auto_check_updates(false, window, cx);
            assert!(!this.settings.auto_check_updates);
            this.toggle_auto_check_updates(true, window, cx);
            assert!(this.settings.auto_check_updates);
        });
    });
    draw(vcx);

    for state in [
        crate::updater_ui::UpdateState::Available(release.clone()),
        crate::updater_ui::UpdateState::Downloading {
            release,
            percent: 55,
        },
        crate::updater_ui::UpdateState::ReadyToInstall(nib_app_core::PreparedUpdate {
            version: "0.2.4".into(),
            asset_path: PathBuf::from(r"C:\Temp\Nib-0.2.4-portable.zip"),
            portable: true,
            sha256_verified: false,
        }),
        crate::updater_ui::UpdateState::Error {
            error: nib_app_core::UpdateError::RateLimited,
            retry_release: None,
        },
    ] {
        vcx.update(|_, cx| {
            ws.update(cx, |this, cx| {
                this.update_confirm_open =
                    matches!(state, crate::updater_ui::UpdateState::ReadyToInstall(_));
                this.update_state = state;
                cx.notify();
            });
        });
        draw(vcx);
    }
}

#[gpui::test]
fn updater_direct_window_close_clears_pending_install_update(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let prepared = nib_app_core::PreparedUpdate {
        version: "0.2.4".into(),
        asset_path: PathBuf::from(r"C:\Temp\Nib-Setup-0.2.4.exe"),
        portable: false,
        sha256_verified: true,
    };

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("# Unsaved".into(), true, window, cx);
            this.apply_download_result(Ok(prepared.clone()), cx);
            this.confirm_install_update(window, cx);
            assert_eq!(this.pending_install_update.as_ref(), Some(&prepared));
        });
    });

    // A direct window close (X button / Alt+F4) must cancel any pending update install
    // even while dirty tabs still block immediate close.
    assert!(!vcx.simulate_close());
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.pending_install_update, None);
        assert!(!this.update_confirm_open);
    });
}

#[gpui::test]
fn updater_confirm_modal_blocks_keys_and_esc_dismisses_topmost_modal(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let dir = TempDir::new("modal_esc");
    let prepared = nib_app_core::PreparedUpdate {
        version: "0.2.4".into(),
        asset_path: PathBuf::from(r"C:\Temp\Nib-Setup-0.2.4.exe"),
        portable: false,
        sha256_verified: true,
    };

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("original".into(), false, window, cx);
            this.tabs[0].view_mode = ViewMode::Source;
            this.tabs[0]
                .editor_state
                .update(cx, |ed, cx| ed.focus(window, cx));
            this.open_create_file_dialog(dir.path.clone(), window, cx);
            assert!(this.file_dialog.is_some());

            this.apply_download_result(Ok(prepared), cx);
            assert!(
                !this.update_confirm_open,
                "download completion must not steal focus while a file dialog is open"
            );
            assert!(this.toast.is_some());
            this.open_update_confirm(cx);
            assert!(this.update_confirm_open);
        });
    });
    draw(vcx);

    // Keystrokes must not leak into hidden editor or file dialog while confirm modal is open.
    vcx.simulate_keystrokes("x enter");
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.tabs[0].content, "original");
        assert!(this.update_confirm_open);
        assert!(this.file_dialog.is_some());
    });

    // Esc must dismiss the topmost visible update_confirm modal first, keeping file_dialog underneath.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    ws.read_with(vcx, |this, _| {
        assert!(!this.update_confirm_open);
        assert!(this.file_dialog.is_some());
    });
}

#[gpui::test]
fn updater_manual_trigger_promotes_silent_check_and_download_error_retains_retry_release(
    cx: &mut TestAppContext,
) {
    let (ws, vcx) = open_workspace(cx);
    let release = nib_app_core::ReleaseInfo {
        tag: "v0.2.4".into(),
        version: "0.2.4".into(),
        html_url: "https://github.com/yanxici/Nib/releases/tag/v0.2.4".into(),
        assets: Vec::new(),
        synthesized_from_redirect: true,
    };

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            // Simulate an in-flight silent startup check while user is on Settings -> Appearance.
            this.settings_open = true;
            this.settings_tab = crate::workspace::SettingsTab::Appearance;
            this.update_state = crate::updater_ui::UpdateState::Checking { silent: true };

            // Manual trigger promotes silent check to interactive so user gets feedback.
            this.trigger_update_action(window, cx);
            assert_eq!(
                this.update_state,
                crate::updater_ui::UpdateState::Checking { silent: false }
            );

            // Even though the background task originally passed silent=true, promoted state
            // surfaces feedback (and shows toast because Settings is not on the General tab).
            this.apply_check_outcome(
                Ok(nib_app_core::CheckOutcome::UpToDate {
                    latest: "0.2.3".into(),
                }),
                true,
                cx,
            );
            assert!(this.toast.is_some());

            // Download failure must retain ReleaseInfo so Retry can retry downloading directly.
            this.update_state = crate::updater_ui::UpdateState::Downloading {
                release: release.clone(),
                percent: 30,
            };
            this.apply_download_result(Err(nib_app_core::UpdateError::Network("reset".into())), cx);
            assert_eq!(
                this.update_state,
                crate::updater_ui::UpdateState::Error {
                    error: nib_app_core::UpdateError::Network("reset".into()),
                    retry_release: Some(release.clone()),
                }
            );
        });
    });
}

#[gpui::test]
fn alt_z_toggles_word_wrap_button_state(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.settings.word_wrap = true;
            ws.new_document(window, cx);
            ws.tabs[0].view_mode = ViewMode::Source;
            crate::wrap_job::apply(&ws.tabs[0], &ws.settings, window, cx);
            assert!(ws.tabs[0].soft_wrap_flag.get());
            ws.focus_handle.focus(window, cx);
        })
    });
    draw(vcx);
    vcx.simulate_keystrokes("alt-z");
    ws.read_with(vcx, |ws, _| {
        assert!(!ws.tabs[0].soft_wrap_flag.get(), "Alt+Z must turn wrap off");
    });
    vcx.simulate_keystrokes("alt-z");
    ws.read_with(vcx, |ws, _| {
        assert!(
            ws.tabs[0].soft_wrap_flag.get(),
            "second Alt+Z must turn wrap back on"
        );
    });
}

#[gpui::test]
fn editor_focused_ctrl_f_opens_nib_find_bar_not_engine_panel(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    let line = "motor line padding padding padding\n";
    let text = line.repeat(70_000);
    let cursor_line = 60_000usize;
    let cursor_byte = line.len() * cursor_line;
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.settings.word_wrap = false;
            ws.new_document(window, cx);
            ws.tabs[0].view_mode = ViewMode::Source;
            ws.tabs[0].set_rope_content(Rope::from(text.as_str()), window, cx);
            ws.tabs[0].editor_state.update(cx, |ed, cx| {
                ed.focus(window, cx);
                ed.set_selected_range(cursor_byte..cursor_byte, cx);
            });
        });
    });
    draw(vcx);
    // Editor itself has focus -> Ctrl+F must open Nib's find bar, never engine's built-in panel.
    vcx.simulate_keystrokes("ctrl-f");
    vcx.run_until_parked();
    draw(vcx);
    ws.read_with(vcx, |ws, cx| {
        let ed = ws.tabs[0].editor_state.read(cx);
        assert!(
            ws.find_open,
            "Ctrl+F with editor focused must open Nib find bar"
        );
        assert!(
            !ed.search_session().open && !ed.search_session().is_active(),
            "engine built-in search panel must stay closed"
        );
    });

    // Type query into the focused Nib find input via real key events, then step down with Enter.
    vcx.simulate_keystrokes("m o t o r");
    vcx.run_until_parked();
    // Move caret manually to line 60,000 and click 下一个 via step_find_match to test button semantics too.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.tabs[0].editor_state.update(cx, |ed, cx| {
                ed.set_selected_range(cursor_byte..cursor_byte, cx);
            });
            ws.step_find_match(1, window, cx);
        });
    });
    draw(vcx);
    let first = ws.read_with(vcx, |ws, cx| {
        ws.tabs[0].editor_state.read(cx).selected_range()
    });
    assert!(
        first.start >= cursor_byte - line.len() && first.start < cursor_byte + 3 * line.len(),
        "first Next from line 60,000 must land near line 60,000 (match near {cursor_byte}), got {first:?}"
    );

    // Rapid repeated Next clicks must keep walking forward near line 60k, never jump to match #25.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            for _ in 0..10 {
                ws.step_find_match(1, window, cx);
            }
        });
    });
    let after = ws.read_with(vcx, |ws, cx| {
        ws.tabs[0].editor_state.read(cx).selected_range()
    });
    assert!(
        after.start > first.end && after.start < cursor_byte + 20 * line.len(),
        "11 Next steps from line 60,000 should advance ~11 matches, got {after:?}"
    );
    draw(vcx);
}

#[gpui::test]
fn notepad_timestamp_go_to_and_encoding_controls_work_end_to_end(cx: &mut TestAppContext) {
    use nib_app_core::{Encoding, LineEnding};

    let dir = TempDir::new("notepad_features");
    let note_path = dir.path.join("note.txt");
    fs::write(&note_path, "第一行\r\n第二行\r\n第三行 中文 abc\r\n").unwrap();

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            // Use Source mode so cursor position and edit visibility are exact.
            assert!(this.open_file_path(note_path.clone(), window, cx));
            let tab = this.active_tab_mut().unwrap();
            tab.view_mode = ViewMode::Source;
            tab.ensure_derived_synced(cx);
        });
    });
    draw(vcx);

    // 1) Go to line 3, column 5 via Ctrl+G (tested through open + submit methods).
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.open_go_to_bar(window, cx);
            assert!(this.go_to_open);
            assert!(!this.find_open);
            this.go_to_input
                .update(cx, |st, cx| st.set_value("3:5".to_owned(), window, cx));
            this.submit_go_to_line(window, cx);
            assert!(!this.go_to_open);

            let tab = this.active_tab().unwrap();
            assert!(!tab.dirty, "jumping cursor must never dirty the file");
            let pos = tab.editor_state.read(cx).cursor_position();
            assert_eq!(pos.line, 2, "line 3 is 0-based row 2");
            assert_eq!(pos.character, 4, "column 5 is 0-based character index 4");
        });
    });

    // Invalid input keeps the go-to bar open and shows an error.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.open_go_to_bar(window, cx);
            this.go_to_input
                .update(cx, |st, cx| st.set_value("0".to_owned(), window, cx));
            this.submit_go_to_line(window, cx);
            assert!(this.go_to_open);
            assert!(this.go_to_error.is_some());
            this.close_go_to_bar(window, cx);
            assert!(!this.go_to_open);
        });
    });

    // 2) F5 timestamp inserts at cursor, marks dirty, and Ctrl+Z undoes cleanly.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            let tab = this.active_tab_mut().unwrap();
            tab.editor_state.update(cx, |ed, cx| {
                ed.set_cursor_position(gpui_base::input::Position::new(2, 0), window, cx);
                // Select "第三行" (first 3 characters of row 2) so F5 replaces selection like Notepad.
                let line_start = ed.text().line_start_offset(2);
                ed.set_selected_range(line_start..line_start + 9, cx);
            });
        });
    });
    vcx.simulate_keystrokes("f5");
    vcx.update(|_, cx| {
        ws.read_with(cx, |this, cx| {
            let tab = this.active_tab().unwrap();
            assert!(tab.dirty, "F5 insertion must mark document dirty");
            let text = tab.editor_state.read(cx).text().to_string();
            assert!(
                text.contains(" 202"),
                "expected Notepad-style timestamp in {text}"
            );
        });
    });
    // Undo via keyboard returns to original text.
    vcx.simulate_keystrokes("ctrl-z");
    vcx.update(|_, cx| {
        ws.read_with(cx, |this, cx| {
            let tab = this.active_tab().unwrap();
            let text = tab.editor_state.read(cx).text().to_string();
            assert!(
                text.contains("第三行 中文"),
                "undo must restore original selected text, got {text:?}"
            );
        });
    });

    // 3) Encoding switch refuses lossy GBK conversion, allows clean ones.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            let tab = this.active_tab_mut().unwrap();
            tab.editor_state.update(cx, |ed, cx| {
                ed.set_cursor_position(gpui_base::input::Position::new(0, 0), window, cx);
                ed.insert("🚀", window, cx);
            });
            let tab = this.active_tab_mut().unwrap();
            tab.pull_from_editor(cx);
        });
    });
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.set_active_encoding(Encoding::Gbk, window, cx);
            assert_ne!(
                this.active_tab().unwrap().encoding,
                Encoding::Gbk,
                "cannot switch to GBK when emoji is present"
            );
            this.set_active_encoding(Encoding::Utf8Bom, window, cx);
            assert_eq!(this.active_tab().unwrap().encoding, Encoding::Utf8Bom);
            this.set_active_line_ending(LineEnding::Lf, cx);
            assert_eq!(this.active_tab().unwrap().line_ending, LineEnding::Lf);
        });
    });
}

#[gpui::test]
fn opening_forwarded_files_reuses_existing_window_tabs_and_skips_duplicates(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new("forward_tabs");
    let a = dir.path.join("a.txt");
    let b = dir.path.join("b.txt");
    let c = dir.path.join("c.txt");
    fs::write(&a, "alpha").unwrap();
    fs::write(&b, "beta").unwrap();
    fs::write(&c, "gamma").unwrap();

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            assert!(this.open_file_path(a.clone(), window, cx));
            assert_eq!(this.tabs.len(), 1);
        });
    });
    draw(vcx);

    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            // Simulate a second Nib.exe forwarding multiple files to this instance.
            this.open_forwarded_paths(vec![a.clone(), b.clone(), c.clone()], window, cx);
        });
    });
    for _ in 0..20 {
        vcx.executor().advance_clock(Duration::from_millis(50));
        vcx.run_until_parked();
    }

    vcx.update(|_, cx| {
        ws.read_with(cx, |this, _| {
            // Existing 'a.txt' tab reused, 'b.txt' and 'c.txt' appended -> 3 tabs total.
            assert_eq!(
                this.tabs.len(),
                3,
                "forwarded files must share one window's tabs"
            );
            assert_eq!(this.active_tab, Some(this.tabs.len() - 1));
            assert_eq!(this.tabs[this.active_tab.unwrap()].title, "c.txt");
        });
    });
}

#[gpui::test]
fn syntect_highlights_supported_languages_and_folds_braces(cx: &mut TestAppContext) {
    let dir = TempDir::new("syntect-langs");
    let cases = [
        ("a.md", "# Title\n```rust\nfn main() {}\n```\n"),
        ("a.rs", "fn main() {\n    let x = 42;\n}\n"),
        ("a.js", "function f() {\n  return 1;\n}\n"),
        ("a.ts", "export const n: number = 1;\n"),
        ("a.tsx", "export const C = () => <div>hi</div>;\n"),
        ("a.py", "def f():\n    return 1\n"),
        ("a.json", "{\n  \"k\": 1\n}\n"),
        ("a.toml", "[pkg]\nname = \"nib\"\n"),
        ("a.yaml", "key: value\n"),
        ("a.c", "int main() {\n    return 0;\n}\n"),
        ("a.cpp", "int main() {\n    return 0;\n}\n"),
        ("a.sh", "echo hello\n"),
        ("a.html", "<div>hello</div>\n"),
        ("a.css", "body {\n  color: red;\n}\n"),
        ("a.sql", "SELECT id FROM users WHERE id = 1;\n"),
        ("a.go", "package main\nfunc main() {\n}\n"),
        ("a.diff", "--- a\n+++ b\n+added\n"),
        ("a.txt", "plain {\n  text\n}\n"),
    ];

    let (ws, vcx) = open_workspace(cx);
    for (name, body) in cases {
        let path = dir.path.join(name);
        fs::write(&path, body).unwrap();
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                assert!(this.open_file_path(path.clone(), window, cx), "open {name}");
            });
        });
        vcx.run_until_parked();
        draw(vcx);

        vcx.update(|_, cx| {
            ws.read_with(cx, |this, cx| {
                let tab = &this.tabs[this.active_tab.unwrap()];
                let ed = tab.editor_state.read(cx);
                let folds = ed.fold_candidates();
                if name == "a.rs"
                    || name == "a.c"
                    || name == "a.cpp"
                    || name == "a.js"
                    || name == "a.css"
                    || name == "a.md"
                    || name == "a.py"
                    || name == "a.json"
                {
                    assert!(
                        !folds.is_empty(),
                        "expected structural fold candidates for {name}"
                    );
                }
                if name == "a.txt" {
                    assert!(folds.is_empty(), "plain text must not attach a highlighter");
                }
            });
        });
    }
}

#[gpui::test]
fn ws_1_encoding_and_line_ending_switch_bump_revision_and_use_eol_toast(cx: &mut TestAppContext) {
    use nib_app_core::{Encoding, LineEnding};

    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("hello\nworld\n".into(), false, window, cx);
            let rev0 = this.tabs[0].revision;
            this.set_active_encoding(Encoding::Utf8Bom, window, cx);
            assert_ne!(this.tabs[0].revision, rev0);
            assert!(this.tabs[0].dirty);

            let rev1 = this.tabs[0].revision;
            this.set_active_line_ending(LineEnding::CrLf, cx);
            assert_ne!(this.tabs[0].revision, rev1);
            assert!(this.tabs[0].dirty);
            let expected_msg = nib_ui_kit::i18n::fill(
                t(this.locale(), Key::LineEndingSwitchDirtyHint),
                &[("ending", LineEnding::CrLf.label())],
            );
            assert_eq!(
                this.toast.as_ref().map(|t| t.0.as_str()),
                Some(expected_msg.as_str())
            );
        });
    });
}

#[gpui::test]
fn ws_2_ui_2_close_saved_and_close_other_tabs_guards(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("clean".into(), false, window, cx);
            this.new_document(window, cx);
            this.tabs[1].set_content("edited".into(), false, window, cx);
            this.tabs[1].view_mode = ViewMode::Source;
            this.tabs[1].editor_state.update(cx, |ed, cx| {
                ed.set_selected_range(0..0, cx);
                ed.insert("!", window, cx);
            });
            let dirty_id = this.tabs[1].id;

            let load_prog = nib_app_core::LoadProgress::new(100);
            let loading_id = 8888;
            this.tabs.push(crate::doc_tab::DocTab::new_loading(
                loading_id,
                PathBuf::from("loading.log"),
                100,
                load_prog,
                window,
                cx,
            ));

            // Stale tab id must never close all open tabs.
            this.close_other_tabs(999_999, window, cx);
            assert_eq!(this.tabs.len(), 3);

            // close_saved_tabs pulls pending editor edits and keeps dirty + loading tabs.
            this.close_saved_tabs(window, cx);
            assert_eq!(this.tabs.len(), 2);
            assert!(this.tabs.iter().any(|t| t.id == dirty_id && t.dirty));
            assert!(
                this.tabs
                    .iter()
                    .any(|t| t.id == loading_id && t.is_loading())
            );
        });
    });
}

#[gpui::test]
fn ui_3_ui_4_settings_modal_blocks_keys_and_blur_noop_preserves_error(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.set_active_view_mode(ViewMode::Source, window, cx);
            this.tabs[0].set_content("orig".into(), false, window, cx);
            this.tabs[0]
                .editor_state
                .update(cx, |ed, cx| ed.focus(window, cx));
            this.toggle_settings(window, cx);
            assert!(this.settings_open);
            assert!(this.focus_handle.is_focused(window));
        });
    });
    vcx.simulate_keystrokes("x");
    ws.read_with(vcx, |this, cx| {
        assert_eq!(
            this.tabs[0].editor_state.read(cx).text().to_string(),
            "orig",
            "typing while settings modal is open must not leak into hidden editor"
        );
    });
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.settings_ui.error = Some("existing error".into());
            // Blurring an untouched shortcut value is a no-op and preserves settings_ui.error.
            this.commit_shortcut_text("save", "Ctrl+S", window, cx);
            assert_eq!(this.settings_ui.error.as_deref(), Some("existing error"));
        });
    });
}

#[gpui::test]
fn ui_7_pending_jump_line_applies_on_stream_finish(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            let prog = nib_app_core::LoadProgress::new(100);
            let tab_id = 7777;
            this.tabs.push(crate::doc_tab::DocTab::new_loading(
                tab_id,
                PathBuf::from("big.txt"),
                100,
                prog.clone(),
                window,
                cx,
            ));
            this.active_tab = Some(0);
            this.jump_to_heading(0, 3, window, cx);
            assert_eq!(this.tabs[0].pending_jump_line, Some(3));

            this.apply_stream_events(
                tab_id,
                &prog,
                vec![nib_app_core::StreamEvent::Start {
                    total_bytes: 20,
                    encoding: nib_app_core::Encoding::Utf8,
                    line_ending: nib_app_core::LineEnding::Lf,
                    lossy: false,
                    text: "l1\nl2\nl3\nl4\n".into(),
                    received_bytes: 12,
                    done: true,
                }],
                window,
                cx,
            );
            assert_eq!(this.tabs[0].pending_jump_line, None);
            assert_eq!(this.tabs[0].editor_state.read(cx).cursor_position().line, 2);
        });
    });
}

#[gpui::test]
fn live_3_6_delete_preserves_trailing_newline_and_invalidate_clears_active_block(
    cx: &mut TestAppContext,
) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("# First\r\n\r\n# Second\r\n".into(), false, window, cx);
            this.tabs[0].activate_block(1, window, cx);
            this.tabs[0].delete_active_block(window, cx);
            assert_eq!(this.tabs[0].content, "# First\r\n");

            this.tabs[0].set_content("# Only\n\n# Two  ".into(), false, window, cx);
            this.tabs[0].activate_block(0, window, cx);
            this.tabs[0].delete_active_block(window, cx);
            assert_eq!(this.tabs[0].content, "# Two  ");

            // External set_content unsplices active_block safely.
            this.tabs[0].activate_block(0, window, cx);
            assert!(this.tabs[0].active_block.is_some());
            this.tabs[0].set_content("# Replaced\n".into(), true, window, cx);
            assert!(this.tabs[0].active_block.is_none());
            assert!(this.tabs[0].block_editor.is_none());
        });
    });
}

#[gpui::test]
fn ws_7_on_path_changed_resets_mode_and_clears_md_state(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("# Heading\n\nBody".into(), false, window, cx);
            this.tabs[0].view_mode = ViewMode::Live;
            this.tabs[0].ensure_derived_synced(cx);
            assert!(!this.tabs[0].outline.is_empty());
            assert!(!this.tabs[0].blocks.is_empty());

            this.tabs[0].set_path(Some(PathBuf::from("renamed.txt")));
            this.tabs[0].on_path_changed(window, cx);
            assert_eq!(this.tabs[0].view_mode, ViewMode::Source);
            assert!(this.tabs[0].outline.is_empty());
            assert!(this.tabs[0].blocks.is_empty());
        });
    });
}

#[gpui::test]
fn ws_15_ws_18_ws_20_readonly_f3_close_pull_and_settings_composing(cx: &mut TestAppContext) {
    let (ws, vcx) = open_workspace(cx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            // Read-only loading tab ignores F3 without opening find bar.
            let prog = nib_app_core::LoadProgress::new(100);
            this.tabs.push(crate::doc_tab::DocTab::new_loading(
                6666,
                PathBuf::from("ro.log"),
                100,
                prog,
                window,
                cx,
            ));
            this.active_tab = Some(0);
            this.focus_handle.focus(window, cx);
        });
    });
    vcx.simulate_keystrokes("f3");
    ws.read_with(vcx, |this, _| {
        assert!(
            !this.find_open,
            "F3 on read-only tab must not open find bar"
        );
    });

    // request_close_tab pulls unpulled EditorState edits before deciding clean vs dirty.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.force_close_tab(0, window, cx);
            this.new_document(window, cx);
            this.tabs[0].view_mode = ViewMode::Source;
            this.tabs[0].set_content("clean".into(), false, window, cx);
            this.tabs[0].editor_state.update(cx, |ed, cx| {
                ed.set_selected_range(0..0, cx);
                ed.insert("dirty ", window, cx);
            });
            let id = this.tabs[0].id;
            this.request_close_tab(0, window, cx);
            assert_eq!(this.pending_close_tab_id, Some(id));
            assert!(this.tabs[0].dirty);

            // force_close_tab clears pending_close_tab_id when closing that tab.
            this.force_close_tab(0, window, cx);
            assert_eq!(this.pending_close_tab_id, None);
        });
    });

    // WS-5 / WS-6: F5 in Read mode is a no-op and closing Go-To in Read mode keeps focus off hidden editor.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.new_document(window, cx);
            this.tabs[0].set_content("# ReadOnly".into(), false, window, cx);
            this.set_active_view_mode(ViewMode::Read, window, cx);
            this.insert_timestamp_now(window, cx);
            assert_eq!(this.tabs[0].content, "# ReadOnly");
            assert!(!this.tabs[0].dirty);

            this.open_go_to_bar(window, cx);
            this.close_go_to_bar(window, cx);
            assert!(this.focus_handle.is_focused(window));
        });
    });
}
