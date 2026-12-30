//! Per-tab, revision-bound literal find and replace. Only the current page of
//! ranges lives on the UI thread; large scans and edits use a cheap Rope snapshot.
mod scan;

use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use nib_app_core::{DISABLE_SYNTAX_HIGHLIGHT_BYTES, LARGE_FILE_READ_ONLY_BYTES, ViewMode};
use nib_ui_kit::{
    i18n::{Key, t},
    ui_kit::*,
};

use crate::{doc_tab::DocTab, workspace::WorkspaceView};

const BACKGROUND_BYTES: usize = 1024 * 1024;

fn target_is_step(target: &SearchTarget) -> bool {
    matches!(target, SearchTarget::Step { .. })
}

fn range_start_for_selection(op: &Operation, end: usize) -> usize {
    if let Operation::ReplaceCurrent { replacement, .. } = op {
        return end.saturating_sub(replacement.len());
    }
    end
}

#[derive(Clone, Eq, PartialEq)]
struct Query {
    tab_id: u64,
    revision: u64,
    text: String,
    match_case: bool,
}

#[derive(Default)]
pub struct FindIndex {
    query: Option<Query>,
    catalog: Option<Arc<scan::Catalog>>,
    start: usize,
    pending: Option<Arc<Job>>,
    /// Last match range selected by find navigation (not by the user clicking).
    nav_range: Option<Range<usize>>,
    /// Cursor/selection end captured when the find bar opened, consumed by the
    /// first search so the initial jump starts downward from the cursor.
    open_anchor: Option<usize>,
}

impl FindIndex {
    pub(crate) fn set_open_anchor(&mut self, anchor: Option<usize>) {
        self.open_anchor = anchor;
        self.nav_range = None;
    }

    fn cancel(&mut self) {
        if let Some(job) = self.pending.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

// Closing the tab, editing, or appending to a stream drops the old generation.
impl Drop for FindIndex {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl DocTab {
    fn clear_find(&mut self) {
        self.find_index = FindIndex::default();
        self.find_matches.clear();
        self.find_current = 0;
    }

    fn install_hits(&mut self, query: Query, hits: scan::Hits) {
        self.find_index.query = Some(query);
        self.find_index.catalog = Some(hits.catalog);
        self.find_index.start = hits.start;
        self.find_matches = hits.ranges;
        self.find_current = hits.current;
        self.find_index.nav_range = self.find_range(self.find_current);
        self.find_index.open_anchor = None;
    }

    fn find_range(&self, absolute: usize) -> Option<Range<usize>> {
        let local = absolute.checked_sub(self.find_index.start)?;
        self.find_matches.get(local).cloned()
    }

    pub fn find_total(&self) -> usize {
        self.find_index
            .catalog
            .as_ref()
            .map_or(0, |index| index.total)
    }

    /// Synchronous entry point for small documents with a contiguous mirror.
    pub fn recompute_find(&mut self, query: &str, match_case: bool) {
        self.clear_find();
        if query.is_empty() || self.is_read_only_surface() || self.rope_only() {
            return;
        }
        let key = Query {
            tab_id: self.id,
            revision: self.revision,
            text: query.to_owned(),
            match_case,
        };
        if let Some(hits) = scan::search(
            self.content.as_str().into(),
            query,
            match_case,
            None,
            0,
            &AtomicBool::new(false),
        ) {
            self.install_hits(key, hits);
        }
    }
}

enum SearchTarget {
    Index(isize),
    From { byte: usize },
    Step { byte: usize, forward: bool },
}

enum Operation {
    Search {
        cached: Option<Arc<scan::Catalog>>,
        target: SearchTarget,
    },
    ReplaceCurrent {
        range: Option<Range<usize>>,
        fallback_from: usize,
        replacement: String,
    },
    ReplaceAll {
        replacement: String,
    },
}

enum Outcome {
    Search(Option<scan::Hits>),
    Replace(Result<Option<(Rope, usize)>, scan::TooLarge>),
}

struct Job {
    query: Query,
    editor_revision: u64,
    operation: Operation,
    /// Select the found match in the document when a query refresh completes.
    reveal_search: bool,
    cancel: AtomicBool,
}

impl Job {
    fn run(&self, text: &Rope) -> Outcome {
        let query = &self.query.text;
        let case = self.query.match_case;
        let cancel = &self.cancel;
        match &self.operation {
            Operation::Search { cached, target } => Outcome::Search(match target {
                SearchTarget::Index(target) => {
                    scan::search(text.into(), query, case, cached.clone(), *target, cancel)
                }
                SearchTarget::From { byte } => {
                    scan::search_from(text.into(), query, case, cached.clone(), *byte, cancel)
                }
                SearchTarget::Step { byte, forward } => scan::search_anchored(
                    text.into(),
                    query,
                    case,
                    cached.clone(),
                    *byte,
                    *forward,
                    cancel,
                ),
            }),
            Operation::ReplaceAll { replacement } => Outcome::Replace(
                scan::replace_all(
                    text.into(),
                    query,
                    case,
                    replacement,
                    cancel,
                    LARGE_FILE_READ_ONLY_BYTES,
                )
                .map(|opt| {
                    opt.map(|rope| {
                        let len = rope.len();
                        (rope, len)
                    })
                }),
            ),
            Operation::ReplaceCurrent {
                range,
                fallback_from,
                replacement,
            } => {
                let hit = range.clone().or_else(|| {
                    scan::search_from(text.into(), query, case, None, *fallback_from, cancel)
                        .and_then(|h| h.ranges.into_iter().next())
                });
                let Some(range) = hit else {
                    return Outcome::Replace(Ok(None));
                };
                if cancel.load(Ordering::Relaxed) || text.try_slice(range.clone()).is_err() {
                    return Outcome::Replace(Ok(None));
                }
                if (text.len() - range.len()).saturating_add(replacement.len())
                    > LARGE_FILE_READ_ONLY_BYTES
                {
                    return Outcome::Replace(Err(scan::TooLarge));
                }
                let inserted_end = range.start.saturating_add(replacement.len());
                // Rope edits share the untouched subtrees with the snapshot.
                let mut edited = text.clone();
                edited.replace(range, replacement);
                Outcome::Replace(Ok(Some((edited, inserted_end))))
            }
        }
    }
}

impl WorkspaceView {
    pub fn refresh_find_matches(&mut self, cx: &mut Context<Self>) {
        self.refresh_find_matches_in(None, cx);
    }

    pub(crate) fn refresh_find_matches_in(
        &mut self,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        // Commit a live block edit without re-borrowing window inside find_query.
        let query = self.find_query(window.as_deref_mut(), cx);
        let Some(query) = query else { return };
        // Fresh query: start from the cursor (or from the current match when
        // refining it in place), never from byte zero / match #0 unconditionally.
        let anchor = self
            .active_tab()
            .map(|tab| {
                if let Some(anchor) = tab.find_index.open_anchor {
                    anchor.min(tab.editor_state.read(cx).text().len())
                } else {
                    tab.editor_state.read(cx).selected_range().start
                }
            })
            .unwrap_or(0);
        let cached = self.active_tab().and_then(|tab| {
            tab.find_index
                .query
                .as_ref()
                .filter(|q| q.text == query.text && q.match_case == query.match_case)
                .and_then(|_| tab.find_index.catalog.clone())
        });
        self.start_search(
            query,
            cached,
            SearchTarget::From { byte: anchor },
            window,
            true,
            cx,
        );
    }

    pub fn step_find_match(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if delta == 0 {
            return;
        }
        let query = self.find_query(Some(window), cx);
        let Some(query) = query else { return };
        let Some(tab) = self.active_tab() else { return };
        let editor = tab.editor_state.read(cx);
        let sel = editor.selected_range();
        let from = if tab.view_mode == ViewMode::Source || tab.view_mode == ViewMode::Split {
            // If the user clicked elsewhere since the last jump, respect the new
            // cursor; otherwise move strictly past/before the current match.
            if let Some(nav) = &tab.find_index.nav_range
                && *nav == sel
            {
                if delta > 0 { nav.end } else { nav.start }
            } else if delta > 0 {
                sel.end
            } else {
                sel.start
            }
        } else if let Some(nav) = &tab.find_index.nav_range {
            if delta > 0 { nav.end } else { nav.start }
        } else if delta > 0 {
            sel.end
        } else {
            sel.start
        };
        let target = if delta.abs() == 1 {
            SearchTarget::Step {
                byte: from,
                forward: delta > 0,
            }
        } else {
            let current = tab
                .find_index
                .query
                .as_ref()
                .filter(|q| q.text == query.text && q.match_case == query.match_case)
                .map_or(0, |_| tab.find_current as isize);
            SearchTarget::Index((current + delta).rem_euclid(tab.find_total().max(1) as isize))
        };
        let cached = tab
            .find_index
            .query
            .as_ref()
            .filter(|q| q.text == query.text && q.match_case == query.match_case)
            .and_then(|_| tab.find_index.catalog.clone());
        self.start_search(query, cached, target, Some(window), false, cx);
    }

    fn find_query(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) -> Option<Query> {
        let text = self.find_input.read(cx).value().to_string();
        let match_case = self.find_match_case;
        let tab = self.active_tab_mut()?;
        if let Some(window) = window {
            tab.commit_active_block(window, cx);
        }
        // InputEvent::Change may still be queued behind this command.
        tab.pull_from_editor(cx);
        tab.find_index.cancel();
        let query = Query {
            tab_id: tab.id,
            revision: tab.revision,
            text,
            match_case,
        };
        if query.text.is_empty() || tab.is_read_only_surface() {
            tab.clear_find();
            cx.notify();
            return None;
        }
        if tab.find_index.query.as_ref() != Some(&query) {
            let open_anchor = tab.find_index.open_anchor;
            tab.clear_find();
            tab.find_index.open_anchor = open_anchor;
        }
        Some(query)
    }

    fn start_search(
        &mut self,
        query: Query,
        cached: Option<Arc<scan::Catalog>>,
        target: SearchTarget,
        window: Option<&mut Window>,
        is_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        if self
            .active_tab()
            .and_then(|tab| tab.find_index.catalog.as_ref())
            .is_some_and(|cat| cat.total == 0)
            && target_is_step(&target)
        {
            return;
        }
        self.start_find_job(
            query,
            Operation::Search { cached, target },
            0,
            window,
            is_refresh,
            cx,
        );
    }

    fn reveal_find_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let Some(range) = tab.find_range(tab.find_current) else {
            return;
        };
        let mode = tab.view_mode;
        let editor = tab.editor_state.clone();
        let focus = self.find_input.focus_handle(cx);
        let restore_focus = focus.is_focused(window);
        if mode != ViewMode::Source {
            let line = editor.read(cx).text().offset_to_point(range.start).row + 1;
            self.jump_to_heading(range.start, line, window, cx);
        }
        if matches!(mode, ViewMode::Source | ViewMode::Split) {
            editor.update(cx, |ed, cx| ed.set_selected_range(range, cx));
        }
        if restore_focus {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    pub fn replace_current_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_matches(false, window, cx);
    }

    pub fn replace_all_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_matches(true, window, cx);
    }

    fn replace_matches(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.find_query(Some(window), cx) else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let replacement = self.replace_input.read(cx).value().to_string();
        let len = tab.editor_state.read(cx).text().len();
        let mut estimated = len.saturating_add(replacement.len());
        if let Some(catalog) = &tab.find_index.catalog {
            if catalog.total == 0 {
                return;
            }
            if all {
                estimated = (len - catalog.matched_bytes)
                    .saturating_add(catalog.total.saturating_mul(replacement.len()));
                if estimated > LARGE_FILE_READ_ONLY_BYTES {
                    self.show_toast(t(self.locale(), Key::ToastReplaceTooLarge).into(), true, cx);
                    return;
                }
            }
        } else if all {
            // No index yet: use a conservative bound only for scheduling. The
            // streaming writer enforces the actual limit before each append.
            estimated = len.saturating_mul(replacement.len().max(1));
        }
        let (selection_range, fallback_from) = if all {
            (None, 0)
        } else if let Some(tab) = self.active_tab() {
            let sel = tab.editor_state.read(cx).selected_range();
            let cur = tab.find_range(tab.find_current);
            let cur_matches_selection = cur.as_ref() == Some(&sel)
                || (tab.view_mode != ViewMode::Source && tab.view_mode != ViewMode::Split);
            (if cur_matches_selection { cur } else { None }, sel.end)
        } else {
            (None, 0)
        };
        let operation = if all {
            Operation::ReplaceAll { replacement }
        } else {
            Operation::ReplaceCurrent {
                range: selection_range,
                fallback_from,
                replacement,
            }
        };
        self.start_find_job(query, operation, estimated, Some(window), false, cx);
    }

    fn start_find_job(
        &mut self,
        query: Query,
        operation: Operation,
        estimated: usize,
        window: Option<&mut Window>,
        reveal_search: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let editor = tab.editor_state.read(cx);
        let text = editor.text().clone();
        let background =
            tab.rope_only() || text.len().max(estimated).max(query.text.len()) >= BACKGROUND_BYTES;
        let job = Arc::new(Job {
            query,
            editor_revision: editor.document_revision(),
            operation,
            reveal_search,
            cancel: AtomicBool::new(false),
        });
        tab.find_index.pending = Some(job.clone());
        if !background {
            self.finish_find_job(&job, job.run(&text), window, cx);
            return;
        }
        let worker = job.clone();
        let task = cx
            .background_executor()
            .spawn(async move { worker.run(&text) });
        if let Some(window) = window {
            cx.spawn_in(window, async move |weak, cx| {
                let outcome = task.await;
                let _ = weak.update_in(cx, |this, window, cx| {
                    this.finish_find_job(&job, outcome, Some(window), cx)
                });
            })
            .detach();
        } else {
            cx.spawn(async move |weak, cx| {
                let outcome = task.await;
                let _ = weak.update(cx, |this, cx| this.finish_find_job(&job, outcome, None, cx));
            })
            .detach();
        }
        cx.notify();
    }

    fn finish_find_job(
        &mut self,
        job: &Arc<Job>,
        outcome: Outcome,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if job.cancel.load(Ordering::Relaxed)
            || self.find_match_case != job.query.match_case
            || self.find_input.read(cx).value().as_ref() != job.query.text
        {
            return;
        }
        if let Operation::ReplaceAll { replacement } | Operation::ReplaceCurrent { replacement, .. } =
            &job.operation
            && self.replace_input.read(cx).value().as_ref() != replacement
        {
            return;
        }
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.id != job.query.tab_id
            || tab.revision != job.query.revision
            || tab.is_read_only_surface()
            || tab.editor_state.read(cx).document_revision() != job.editor_revision
            || !tab
                .find_index
                .pending
                .as_ref()
                .is_some_and(|pending| Arc::ptr_eq(pending, job))
        {
            return;
        }
        tab.find_index.pending = None;
        // A new, as-yet uncommitted Live edit must win over a background action.
        if window.is_some() && tab.block_editor.is_some() {
            return;
        }
        match outcome {
            Outcome::Search(Some(hits)) => {
                let empty = hits.catalog.total == 0;
                tab.install_hits(job.query.clone(), hits);
                if !empty && let Some(window) = window {
                    let mode = tab.view_mode;
                    let refine = job.reveal_search;
                    if refine && mode != ViewMode::Source && mode != ViewMode::Split {
                        // Do not open live blocks on every keystroke in the find box.
                    } else if refine {
                        if let Some(range) = tab.find_range(tab.find_current) {
                            let editor = tab.editor_state.clone();
                            let focus = self.find_input.focus_handle(cx);
                            let restore = focus.is_focused(window);
                            editor.update(cx, |ed, cx| ed.set_selected_range(range, cx));
                            if restore {
                                focus.focus(window, cx);
                            }
                        }
                    } else {
                        self.reveal_find_hit(window, cx);
                    }
                }
            }
            Outcome::Replace(Ok(Some((text, inserted_end)))) => {
                let Some(window) = window else { return };
                let is_one = matches!(job.operation, Operation::ReplaceCurrent { .. });
                if text.len() > DISABLE_SYNTAX_HIGHLIGHT_BYTES {
                    tab.set_rope_content(text, window, cx);
                } else {
                    tab.set_content(text.to_string(), true, window, cx);
                }
                crate::wrap_job::on_edit(tab, cx);
                if is_one {
                    let end = inserted_end.min(tab.editor_state.read(cx).text().len());
                    let start = range_start_for_selection(&job.operation, end);
                    tab.editor_state
                        .update(cx, |ed, cx| ed.set_selected_range(start..end, cx));
                    tab.find_index.nav_range = None;
                    tab.find_index.open_anchor = Some(end);
                }
                self.refresh_find_matches_in(Some(window), cx);
            }
            Outcome::Replace(Err(_)) => {
                self.show_toast(t(self.locale(), Key::ToastReplaceTooLarge).into(), true, cx)
            }
            Outcome::Search(None) | Outcome::Replace(Ok(None)) => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::open_workspace;
    use gpui::TestAppContext;

    #[test]
    fn find_rope_boundaries_literal_folded_and_overlapping() {
        let pad = "a".repeat(scan::CHUNK_BYTES - 1);
        let data = format!("{pad}XİςK\n中XİςK");
        let rope = Rope::from(data.as_str());
        for (needle, case) in [("XİςK", true), ("xi\u{307}Σk", false)] {
            let hits = scan::search(
                (&rope).into(),
                needle,
                case,
                None,
                0,
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(hits.catalog.total, 2);
            for range in hits.ranges {
                assert_eq!(&data[range], "XİςK");
            }
        }
        let needle = "a".repeat(scan::CHUNK_BYTES + 3);
        let input = needle.repeat(2) + "a";
        let hits = scan::search(
            input.as_str().into(),
            &needle,
            true,
            None,
            0,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            hits.ranges,
            [0..needle.len(), needle.len()..2 * needle.len()]
        );
    }

    #[test]
    fn find_sparse_refill_and_replace_are_not_limited_to_5000_hits() {
        let rope = Rope::from("Σ.ς.σ.".repeat(4242).as_str());
        let cancel = AtomicBool::new(false);
        let first = scan::search((&rope).into(), "Σ", false, None, 0, &cancel).unwrap();
        assert_eq!(first.catalog.total, 12_726);
        assert_eq!(first.ranges.len(), 5000);
        assert_eq!(first.catalog.checkpoints.len(), 6);
        let last =
            scan::search((&rope).into(), "Σ", false, Some(first.catalog), -1, &cancel).unwrap();
        assert_eq!(last.current, 12_725);
        assert_eq!(
            last.ranges[last.current - last.start],
            rope.len() - 3..rope.len() - 1
        );
        let out = scan::replace_all((&rope).into(), "σ", false, "ΣΣ", &cancel, 100_000)
            .unwrap()
            .unwrap();
        assert_eq!(out.to_string(), "ΣΣ.".repeat(12_726));
    }

    #[test]
    fn find_replace_limit_and_cancellation_never_return_partial_output() {
        let cancel = AtomicBool::new(false);
        let run = |limit| scan::replace_all("ababa!".into(), "ab", true, "123", &cancel, limit);
        assert_eq!(run(8).unwrap().unwrap().to_string(), "123123a!");
        assert!(run(7).is_err());
        assert!(
            scan::replace_all("abc".into(), "", true, "x", &cancel, 8)
                .unwrap()
                .is_none()
        );
        cancel.store(true, Ordering::Relaxed);
        assert!(run(8).unwrap().is_none());
        assert!(scan::search("ab".into(), "ab", true, None, 0, &cancel).is_none());
    }

    #[gpui::test]
    fn find_background_rope_search_and_replace_reject_stale_results(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        let line = format!("hit {}\n", "x".repeat(252));
        let text = Rope::from(line.repeat(8300));
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                this.settings.word_wrap = false;
                this.new_document(window, cx);
                this.tabs[0].set_rope_content(text, window, cx);
                assert!(this.tabs[0].rope_only());
                this.find_input
                    .update(cx, |st, cx| st.set_value("old", window, cx));
                this.refresh_find_matches(cx);
                let old = this.tabs[0].find_index.pending.clone().unwrap();
                this.find_input
                    .update(cx, |st, cx| st.set_value("hit", window, cx));
                this.replace_input
                    .update(cx, |st, cx| st.set_value("new", window, cx));
                this.refresh_find_matches(cx);
                assert!(old.cancel.load(Ordering::Relaxed));
            });
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                assert_eq!(this.tabs[0].find_total(), 8300);
                this.step_find_match(-1, window, cx);
            });
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                assert_eq!(this.tabs[0].find_current, 8299);
                let start = 8299 * line.len();
                assert_eq!(
                    this.tabs[0].editor_state.read(cx).selected_range(),
                    start..start + 3
                );
                this.replace_all_matches(window, cx);
                // Same byte length, different bytes. Even before Change is delivered,
                // the editor's document revision invalidates the worker snapshot.
                this.tabs[0].editor_state.update(cx, |ed, cx| {
                    ed.set_selected_range(0..3, cx);
                    ed.replace("win", window, cx);
                });
            });
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                let text = this.tabs[0].editor_state.read(cx).text();
                assert_eq!(text.slice(..3).to_string(), "win");
                assert_eq!(text.slice(line.len()..line.len() + 3).to_string(), "hit");
                this.replace_all_matches(window, cx);
                this.new_document(window, cx);
            });
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                assert_eq!(this.tabs[1].content, "# ");
                let text = this.tabs[0].editor_state.read(cx).text();
                assert_eq!(text.slice(line.len()..line.len() + 3).to_string(), "hit");
                this.select_tab(0, window, cx);
                this.replace_all_matches(window, cx);
            });
        });
        vcx.run_until_parked();
        ws.read_with(vcx, |this, cx| {
            let tab = &this.tabs[0];
            assert!(tab.rope_only() && tab.content.is_empty());
            let text = tab.editor_state.read(cx).text();
            assert_eq!(text.slice(..3).to_string(), "win");
            assert_eq!(text.slice(line.len()..line.len() + 3).to_string(), "new");
            assert_eq!(tab.find_total(), 0);
        });
    }

    #[gpui::test]
    fn find_replace_too_large_shows_error_without_editing(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                this.new_document(window, cx);
                let tab = &mut this.tabs[0];
                tab.view_mode = ViewMode::Source;
                tab.set_content("x".repeat(16_385), false, window, cx);
                let revision = tab.revision;
                this.find_input
                    .update(cx, |st, cx| st.set_value("x", window, cx));
                this.replace_input
                    .update(cx, |st, cx| st.set_value("y".repeat(16_384), window, cx));
                this.refresh_find_matches(cx);
                this.replace_all_matches(window, cx);
                assert_eq!(this.tabs[0].revision, revision);
                assert_eq!(this.tabs[0].content, "x".repeat(16_385));
                assert!(matches!(this.toast, Some((_, true, _))));
            });
        });
    }

    fn assert_sigma_matches(tab: &mut DocTab) {
        for query in ["ΟΣ", "ος", "οσ"] {
            tab.recompute_find(query, false);
            assert_eq!(tab.find_matches, [0..4, 5..9, 10..14], "{query}");
        }
    }

    #[gpui::test]
    fn find_unicode_sigma_and_partial_expansion(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                this.new_document(window, cx);
                let tab = &mut this.tabs[0];
                tab.set_content("ΟΣ ος οσ İ i\u{307}".into(), false, window, cx);
                assert_sigma_matches(tab);
                tab.recompute_find("i", false);
                assert_eq!(tab.find_matches, vec![18..19]);
                tab.recompute_find("İ", false);
                assert_eq!(tab.find_matches, [15..17, 18..21]);
                tab.recompute_find("ΟΣ", true);
                assert_eq!(tab.find_matches, vec![0..4]);
            });
        });
    }

    #[gpui::test]
    fn find_navigation_and_replacement_beyond_first_window(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |this, cx| {
                this.new_document(window, cx);
                let tab = &mut this.tabs[0];
                tab.view_mode = ViewMode::Source;
                tab.set_content("K ".repeat(10_003), false, window, cx);
                this.find_input
                    .update(cx, |st, cx| st.set_value("k", window, cx));
                this.replace_input
                    .update(cx, |st, cx| st.set_value("Q", window, cx));
                this.refresh_find_matches(cx);
                assert_eq!(this.tabs[0].find_matches.len(), 5000);
                this.step_find_match(-1, window, cx);
                assert_eq!(this.tabs[0].find_current, 10_002);
                this.step_find_match(1, window, cx);
                assert_eq!(this.tabs[0].find_current, 0);
                this.step_find_match(5000, window, cx);
                assert_eq!(this.tabs[0].find_current, 5000);
                this.replace_current_match(window, cx);
                assert_eq!(
                    this.tabs[0].content,
                    format!("{}Q {}", "K ".repeat(5000), "K ".repeat(5002))
                );
                this.replace_all_matches(window, cx);
                assert_eq!(this.tabs[0].content, "Q ".repeat(10_003));
            });
        });
    }
}

#[cfg(test)]
mod wps_cursor_tests {
    use super::*;
    use crate::tests::open_workspace;
    use gpui::TestAppContext;

    fn prepare_source(
        ws: &mut WorkspaceView,
        text: &str,
        window: &mut Window,
        cx: &mut Context<WorkspaceView>,
    ) {
        ws.tabs.clear();
        ws.active_tab = None;
        ws.find_open = false;
        ws.new_document(window, cx);
        let tab = ws.active_tab_mut().unwrap();
        tab.set_content(text.to_owned(), false, window, cx);
        tab.view_mode = ViewMode::Source;
        ws.settings.word_wrap = false;
    }

    #[gpui::test]
    fn wps_find_next_starts_below_cursor_and_steps_by_key(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        // Lines are 7 bytes each ("hit aa\n"): hits at 0..3, 7..10, 14..17.
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                prepare_source(ws, "hit aa\nhit bb\nhit cc\n", window, cx);
                // Caret on line 1 before "hit" (offset 8). Put it at offset 5, after line 0.
                ws.tabs[0]
                    .editor_state
                    .update(cx, |ed, cx| ed.set_selected_range(5..5, cx));
                ws.open_find_bar(window, cx);
                ws.find_input
                    .update(cx, |st, cx| st.set_value("hit", window, cx));
                ws.refresh_find_matches_in(Some(window), cx);
                assert_eq!(
                    ws.tabs[0].find_current, 1,
                    "first match below cursor is ordinal 1, not 0"
                );
                assert_eq!(ws.tabs[0].editor_state.read(cx).selected_range(), 7..10);
            })
        });
        // Press Enter in the find input -> strictly the NEXT match after 8..11.
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, cx| {
            assert_eq!(ws.tabs[0].find_current, 2);
            assert_eq!(ws.tabs[0].editor_state.read(cx).selected_range(), 14..17);
        });
        // Enter again at end of file wraps to the very first match.
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, cx| {
            assert_eq!(ws.tabs[0].find_current, 0);
            assert_eq!(ws.tabs[0].editor_state.read(cx).selected_range(), 0..3);
        });
        // Shift+Enter from first match wraps to the last.
        vcx.simulate_keystrokes("shift-enter");
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, _| {
            assert_eq!(ws.tabs[0].find_current, 2);
        });
    }

    #[gpui::test]
    fn wps_f3_keeps_focus_in_editor_and_follows_manual_cursor_moves(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                prepare_source(ws, "hit aa\nhit bb\nhit cc\n", window, cx);
                ws.find_input
                    .update(cx, |st, cx| st.set_value("hit", window, cx));
                ws.tabs[0].editor_state.update(cx, |ed, cx| {
                    ed.focus(window, cx);
                    ed.set_selected_range(5..5, cx);
                });
                assert!(!ws.find_open);
            })
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.simulate_keystrokes("f3");
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            ws.read_with(cx, |ws, cx| {
                assert!(ws.find_open, "F3 reveals count bar");
                assert_eq!(
                    ws.tabs[0].editor_state.read(cx).selected_range(),
                    7..10,
                    "F3 finds first hit below cursor 5"
                );
                assert!(
                    ws.tabs[0]
                        .editor_state
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                );
            });
        });
        vcx.simulate_keystrokes("f3");
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, cx| {
            assert_eq!(ws.tabs[0].editor_state.read(cx).selected_range(), 14..17)
        });
        vcx.simulate_keystrokes("shift-f3");
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, cx| {
            assert_eq!(ws.tabs[0].editor_state.read(cx).selected_range(), 7..10)
        });
        // User clicks to another spot (e.g. near end of log); next F3 starts from there.
        vcx.update(|_window, cx| {
            ws.update(cx, |ws, cx| {
                ws.tabs[0]
                    .editor_state
                    .update(cx, |ed, cx| ed.set_selected_range(13..13, cx));
            })
        });
        vcx.simulate_keystrokes("f3");
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, cx| {
            assert_eq!(ws.tabs[0].editor_state.read(cx).selected_range(), 14..17)
        });
    }

    #[gpui::test]
    fn wps_open_prefills_selection_and_replace_skips_own_output(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                prepare_source(ws, "error one\nerror two\nerror three\n", window, cx);
                // Select first "error" (0..5), open Ctrl+F -> prefill and land on SECOND "error".
                ws.tabs[0]
                    .editor_state
                    .update(cx, |ed, cx| ed.set_selected_range(0..5, cx));
                ws.open_find_bar(window, cx);
                assert_eq!(ws.find_input.read(cx).value().as_str(), "error");
                assert_eq!(
                    ws.tabs[0].editor_state.read(cx).selected_range(),
                    10..15,
                    "landed on next error after selection"
                );

                // Replacement containing the query itself must not match itself next time.
                prepare_source(ws, "foo foo foo", window, cx);
                ws.tabs[0]
                    .editor_state
                    .update(cx, |ed, cx| ed.set_selected_range(0..0, cx));
                ws.open_find_bar(window, cx);
                ws.find_input
                    .update(cx, |st, cx| st.set_value("foo", window, cx));
                ws.replace_input
                    .update(cx, |st, cx| st.set_value("foo bar", window, cx));
                ws.refresh_find_matches_in(Some(window), cx);
                assert_eq!(ws.tabs[0].find_current, 0);
                ws.replace_current_match(window, cx);
                assert_eq!(ws.tabs[0].content, "foo bar foo foo");
                ws.replace_current_match(window, cx);
                assert_eq!(
                    ws.tabs[0].content, "foo bar foo bar foo",
                    "replacement did not re-match its own output"
                );
            })
        });
    }
}
