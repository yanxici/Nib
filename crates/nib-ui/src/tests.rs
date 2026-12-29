use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{EntityInputHandler, Resource, TestAppContext, VisualTestContext};
use nib_app_core::{FileEntry, ViewMode};
use nib_ui_kit::{
    i18n::{Key, t},
    shortcuts::SHORTCUTS,
    ui_kit::*,
};

use crate::doc_tab::resolve_markdown_image;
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

fn open_workspace(cx: &mut TestAppContext) -> (Entity<WorkspaceView>, &mut VisualTestContext) {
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
                size: 0,
            },
            FileEntry {
                name: "note.md".into(),
                path: sub.join("note.md"),
                is_dir: false,
                is_markdown: true,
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
    ws.read_with(vcx, |this, _| {
        assert!(
            this.tabs[0].read_scroll.offset().y < px(-50.),
            "Read mode scroll offset did not advance: {:?}",
            this.tabs[0].read_scroll.offset()
        );
    });

    // Split mode updates both editor cursor and split_scroll.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.set_active_view_mode(ViewMode::Split, window, cx);
            this.tabs[0].split_scroll.set_offset(point(px(0.), px(0.)));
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
        assert!(
            this.tabs[0].split_scroll.offset().y < px(-50.),
            "Split preview scroll offset did not advance: {:?}",
            this.tabs[0].split_scroll.offset()
        );
    });

    // Live mode activates the heading block.
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.set_active_view_mode(ViewMode::Live, window, cx);
        });
    });
    draw(vcx);
    vcx.update(|window, cx| {
        ws.update(cx, |this, cx| {
            this.jump_to_heading(heading_offset, heading_line, window, cx);
        });
    });
    draw(vcx);
    ws.read_with(vcx, |this, _| {
        assert_eq!(this.tabs[0].active_block, Some(80));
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

    let rel: SharedUri = "assets/my%20pic.png".into();
    match resolve_markdown_image(Some(dir.path.clone()), &rel) {
        ImageSource::Resource(Resource::Path(p)) => assert_eq!(*p, pic),
        _ => panic!("expected local Path ImageSource for relative %20 URI"),
    }

    let file_uri: SharedUri = "file:///C:/Users/Test/my%20pic.png".into();
    match resolve_markdown_image(None, &file_uri) {
        ImageSource::Resource(Resource::Path(p)) => {
            assert_eq!(*p, PathBuf::from(r"C:\Users\Test\my pic.png"));
        }
        _ => panic!("expected local Path ImageSource for file:// URI"),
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

    // Switching to Live flushes blocks & preview synchronously.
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
