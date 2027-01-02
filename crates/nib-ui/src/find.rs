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
const SYNC_STEP_BUDGET_BYTES: usize = 256 * 1024;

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
    count_job: Option<Arc<Job>>,
    counting: bool,
    step_job: Option<Arc<StepJob>>,
    step_seq: u64,
}

impl FindIndex {
    pub(crate) fn set_open_anchor(&mut self, anchor: Option<usize>) {
        self.open_anchor = anchor;
        self.nav_range = None;
    }

    pub(crate) fn is_active(&self) -> bool {
        self.query.is_some()
            || self.catalog.is_some()
            || self.pending.is_some()
            || self.count_job.is_some()
            || self.step_job.is_some()
            || self.counting
    }

    fn cancel_step(&mut self) -> u64 {
        self.step_seq = self.step_seq.wrapping_add(1);
        if let Some(job) = self.step_job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.step_seq
    }

    pub(crate) fn cancel_pending_and_step(&mut self) {
        self.cancel_step();
        if let Some(job) = self.pending.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn cancel(&mut self) {
        self.cancel_pending_and_step();
        if let Some(job) = self.count_job.take() {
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
        let next_seq = self.find_index.step_seq.wrapping_add(1);
        let mut next = FindIndex::default();
        next.step_seq = next_seq;
        self.find_index = next;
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

    pub fn find_count_ready(&self) -> bool {
        !self.find_index.counting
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

enum Operation {
    Search {
        cached: Option<Arc<scan::Catalog>>,
        target: isize,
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

struct StepJob {
    query: Query,
    editor_revision: u64,
    seq: u64,
    forward: bool,
    from: usize,
    known_hit: Option<Range<usize>>,
    catalog: Option<Arc<scan::Catalog>>,
    reveal_on_finish: bool,
    start_count_after: bool,
    cancel: AtomicBool,
}

struct StepOutcome {
    range: Option<Range<usize>>,
    hits: Option<scan::Hits>,
}

impl StepJob {
    fn run(&self, text: &Rope) -> StepOutcome {
        if self.cancel.load(Ordering::Relaxed) {
            return StepOutcome {
                range: None,
                hits: None,
            };
        }
        let range = match self.known_hit.clone() {
            Some(hit) => Some(hit),
            None => {
                if self.forward {
                    scan::next_from(
                        text.into(),
                        &self.query.text,
                        self.query.match_case,
                        self.from,
                        &self.cancel,
                    )
                } else {
                    scan::prev_from(
                        text.into(),
                        &self.query.text,
                        self.query.match_case,
                        self.from,
                        &self.cancel,
                    )
                }
            }
        };
        let hits = if let Some(ref hit) = range
            && let Some(ref catalog) = self.catalog
            && !self.cancel.load(Ordering::Relaxed)
        {
            scan::ordinal_for_hit(
                text.into(),
                &self.query.text,
                self.query.match_case,
                catalog,
                hit,
                &self.cancel,
            )
            .and_then(|ord| {
                scan::search(
                    text.into(),
                    &self.query.text,
                    self.query.match_case,
                    Some(catalog.clone()),
                    ord as isize,
                    &self.cancel,
                )
            })
        } else {
            None
        };
        StepOutcome { range, hits }
    }
}

struct Job {
    query: Query,
    editor_revision: u64,
    operation: Operation,
    /// Select the found match in the document when a query refresh completes.
    reveal_search: bool,
    /// Background-only hit counting: updates catalog/counts without moving the
    /// caret, replacing find_matches cursor position, or being cancelled by steps.
    count_only: bool,
    cancel: AtomicBool,
}

impl Job {
    fn run(&self, text: &Rope) -> Outcome {
        let query = &self.query.text;
        let case = self.query.match_case;
        let cancel = &self.cancel;
        match &self.operation {
            Operation::Search { cached, target } => Outcome::Search(scan::search(
                text.into(),
                query,
                case,
                cached.clone(),
                *target,
                cancel,
            )),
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
                let hit = range
                    .clone()
                    .or_else(|| scan::next_from(text.into(), query, case, *fallback_from, cancel));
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
        let query = self.find_query(window.as_deref_mut(), cx);
        let Some(query) = query else { return };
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
        let text = self
            .active_tab()
            .map(|tab| tab.editor_state.read(cx).text().clone());
        let Some(text) = text else { return };

        // Small non-Rope documents finish synchronously in one scan with full window.
        if !self.active_tab().is_some_and(|t| t.rope_only()) && text.len() < BACKGROUND_BYTES {
            let no_cancel = AtomicBool::new(false);
            if let Some(hits) = scan::search_from(
                (&text).into(),
                &query.text,
                query.match_case,
                None,
                anchor,
                &no_cancel,
            ) {
                if let Some(tab) = self.active_tab_mut() {
                    tab.find_index.cancel();
                    tab.install_hits(query.clone(), hits);
                }
                if let Some(window) = window {
                    self.reveal_find_hit(window, cx);
                }
            } else if let Some(tab) = self.active_tab_mut() {
                tab.clear_find();
            }
            cx.notify();
            return;
        }

        // Large documents: jump immediately when a match is nearby, otherwise
        // hand off to a cancellable background step job; count hits off-thread.
        self.apply_step_range(&query, text.clone(), anchor, true, true, window, cx);
        if self.active_tab().is_some_and(|t| {
            !t.find_matches.is_empty()
                && t.find_index.catalog.is_none()
                && t.find_index.count_job.is_none()
        }) {
            self.start_count_job(query, text, cx);
        }
    }

    pub fn step_find_match(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if delta == 0 {
            return;
        }
        // Programmatic multi-index jumps are not used by buttons/keys; keep index path for them.
        if delta.abs() != 1 {
            let query = self.find_query(Some(window), cx);
            let Some(query) = query else { return };
            let (current, cached) = self.active_tab().map_or((0, None), |tab| {
                if tab.find_index.query.as_ref() == Some(&query) {
                    (tab.find_current as isize, tab.find_index.catalog.clone())
                } else {
                    (0, None)
                }
            });
            let target = (current + delta)
                .rem_euclid(self.active_tab().map_or(1, |t| t.find_total().max(1)) as isize);
            self.start_find_job(
                query,
                Operation::Search { cached, target },
                0,
                Some(window),
                false,
                cx,
            );
            return;
        }

        let query_text = self.find_input.read(cx).value().to_string();
        let match_case = self.find_match_case;
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let mut window = Some(window);
        if let Some(w) = window.as_deref_mut() {
            tab.commit_active_block(w, cx);
        }
        tab.pull_from_editor(cx);
        if query_text.is_empty() || tab.is_read_only_surface() {
            tab.clear_find();
            cx.notify();
            return;
        }
        let key = Query {
            tab_id: tab.id,
            revision: tab.revision,
            text: query_text,
            match_case,
        };
        // Cancel any in-flight reveal or step search (so it cannot move our cursor later), never a count job.
        if let Some(pending) = tab.find_index.pending.take() {
            pending.cancel.store(true, Ordering::Relaxed);
        }
        tab.find_index.cancel_step();
        if tab.find_index.query.as_ref() != Some(&key) {
            tab.find_index.catalog = None;
            tab.find_index.counting = false;
            if let Some(count_job) = tab.find_index.count_job.take() {
                count_job.cancel.store(true, Ordering::Relaxed);
            }
            tab.find_index.query = Some(key.clone());
        }
        let start_count_after =
            tab.find_index.catalog.is_none() && tab.find_index.count_job.is_none();
        let sel = tab.editor_state.read(cx).selected_range();
        // THE single rule for 下一个 / 上一个: always search from the current cursor/selection end.
        let from = if delta > 0 { sel.end } else { sel.start };
        let text_snapshot = tab.editor_state.read(cx).text().clone();
        let _ = tab;
        self.apply_step_range(
            &key,
            text_snapshot,
            from,
            delta > 0,
            start_count_after,
            window,
            cx,
        );
    }

    /// Always-async directional step entry point for large documents (`>= BACKGROUND_BYTES`)
    /// without running even the synchronous nearby-match probe.
    #[allow(dead_code)]
    pub(crate) fn step_find_match_async(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if delta == 0 || delta.abs() != 1 {
            self.step_find_match(delta, window, cx);
            return;
        }
        let query_text = self.find_input.read(cx).value().to_string();
        let match_case = self.find_match_case;
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        tab.commit_active_block(window, cx);
        tab.pull_from_editor(cx);
        if query_text.is_empty() || tab.is_read_only_surface() {
            tab.clear_find();
            cx.notify();
            return;
        }
        let text = tab.editor_state.read(cx).text().clone();
        if !tab.rope_only() && text.len() < BACKGROUND_BYTES {
            let _ = tab;
            self.step_find_match(delta, window, cx);
            return;
        }
        let key = Query {
            tab_id: tab.id,
            revision: tab.revision,
            text: query_text,
            match_case,
        };
        if let Some(pending) = tab.find_index.pending.take() {
            pending.cancel.store(true, Ordering::Relaxed);
        }
        tab.find_index.cancel_step();
        if tab.find_index.query.as_ref() != Some(&key) {
            tab.find_index.catalog = None;
            tab.find_index.counting = false;
            if let Some(count_job) = tab.find_index.count_job.take() {
                count_job.cancel.store(true, Ordering::Relaxed);
            }
            tab.find_index.query = Some(key.clone());
        }
        let start_count_after =
            tab.find_index.catalog.is_none() && tab.find_index.count_job.is_none();
        let sel = tab.editor_state.read(cx).selected_range();
        let from = if delta > 0 { sel.end } else { sel.start };
        let catalog = tab.find_index.catalog.clone();
        let _ = tab;
        self.start_step_job(
            key,
            text,
            from,
            delta > 0,
            None,
            catalog,
            true,
            start_count_after,
            Some(window),
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_step_range(
        &mut self,
        query: &Query,
        text: Rope,
        from: usize,
        forward: bool,
        start_count_after: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if scan::max_match_span(&query.text, query.match_case) > SYNC_STEP_BUDGET_BYTES {
            let catalog = tab.find_index.catalog.clone();
            let _ = tab;
            self.start_step_job(
                query.clone(),
                text,
                from,
                forward,
                None,
                catalog,
                true,
                start_count_after,
                window,
                cx,
            );
            return;
        }
        let is_large = tab.rope_only() || text.len() >= BACKGROUND_BYTES;
        let no_cancel = AtomicBool::new(false);
        let range = if is_large {
            let probed = if forward {
                scan::next_from_limited(
                    (&text).into(),
                    &query.text,
                    query.match_case,
                    from,
                    SYNC_STEP_BUDGET_BYTES,
                    &no_cancel,
                )
            } else {
                scan::prev_from_limited(
                    (&text).into(),
                    &query.text,
                    query.match_case,
                    from,
                    SYNC_STEP_BUDGET_BYTES,
                    &no_cancel,
                )
            };
            match probed {
                scan::StepScan::Found(range) => range,
                scan::StepScan::NotFound => {
                    tab.clear_find();
                    cx.notify();
                    return;
                }
                scan::StepScan::ExhaustedBudget => {
                    let catalog = tab.find_index.catalog.clone();
                    let _ = tab;
                    self.start_step_job(
                        query.clone(),
                        text,
                        from,
                        forward,
                        None,
                        catalog,
                        true,
                        start_count_after,
                        window,
                        cx,
                    );
                    return;
                }
            }
        } else {
            let found = if forward {
                scan::next_from(
                    (&text).into(),
                    &query.text,
                    query.match_case,
                    from,
                    &no_cancel,
                )
            } else {
                scan::prev_from(
                    (&text).into(),
                    &query.text,
                    query.match_case,
                    from,
                    &no_cancel,
                )
            };
            let Some(range) = found else {
                tab.clear_find();
                cx.notify();
                return;
            };
            range
        };

        let mut placed_with_catalog = false;
        let catalog = tab.find_index.catalog.clone();
        let has_count_job = tab.find_index.count_job.is_some();
        if !is_large {
            let resolved_catalog = match catalog.clone() {
                Some(c) => Some(c),
                None => scan::search(
                    (&text).into(),
                    &query.text,
                    query.match_case,
                    None,
                    0,
                    &no_cancel,
                )
                .map(|h| h.catalog),
            };
            if let Some(ref cat) = resolved_catalog
                && let Some(ord) = scan::ordinal_for_hit(
                    (&text).into(),
                    &query.text,
                    query.match_case,
                    cat,
                    &range,
                    &no_cancel,
                )
                && let Some(hits) = scan::search(
                    (&text).into(),
                    &query.text,
                    query.match_case,
                    Some(cat.clone()),
                    ord as isize,
                    &no_cancel,
                )
            {
                tab.install_hits(query.clone(), hits);
                placed_with_catalog = true;
            }
        } else if catalog.is_some()
            && tab.find_index.query.as_ref() == Some(query)
            && let Some(local) = tab.find_matches.iter().position(|r| r == &range)
        {
            tab.find_current = tab.find_index.start.saturating_add(local);
            tab.find_index.nav_range = Some(range.clone());
            tab.find_index.open_anchor = None;
            placed_with_catalog = true;
        }
        if !placed_with_catalog {
            tab.find_index.query = Some(query.clone());
            tab.find_index.nav_range = Some(range.clone());
            tab.find_index.start = 0;
            tab.find_current = 0;
            tab.find_matches = vec![range.clone()];
            tab.find_index.open_anchor = None;
        }
        let _ = tab;

        if let Some(window) = window {
            self.reveal_range_in_editor(range.clone(), window, cx);
        } else {
            cx.notify();
        }
        if is_large {
            if !placed_with_catalog && let Some(catalog) = catalog {
                self.start_step_job(
                    query.clone(),
                    text,
                    from,
                    forward,
                    Some(range),
                    Some(catalog),
                    false,
                    false,
                    None,
                    cx,
                );
            } else if start_count_after && catalog.is_none() && !has_count_job {
                self.start_count_job(query.clone(), text, cx);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_step_job(
        &mut self,
        query: Query,
        text: Rope,
        from: usize,
        forward: bool,
        known_hit: Option<Range<usize>>,
        catalog: Option<Arc<scan::Catalog>>,
        reveal_on_finish: bool,
        start_count_after: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == query.tab_id) else {
            return;
        };
        let editor_revision = tab.editor_state.read(cx).document_revision();
        let seq = tab.find_index.cancel_step();
        let job = Arc::new(StepJob {
            query,
            editor_revision,
            seq,
            forward,
            from,
            known_hit,
            catalog,
            reveal_on_finish,
            start_count_after,
            cancel: AtomicBool::new(false),
        });
        tab.find_index.step_job = Some(job.clone());
        let worker = job.clone();
        let task_text = text.clone();
        let task = cx
            .background_executor()
            .spawn(async move { worker.run(&task_text) });
        if let Some(window) = window {
            cx.spawn_in(window, async move |weak, cx| {
                let outcome = task.await;
                let _ = weak.update_in(cx, |this, window, cx| {
                    this.finish_step_job(&job, outcome, text, Some(window), cx)
                });
            })
            .detach();
        } else {
            cx.spawn(async move |weak, cx| {
                let outcome = task.await;
                let _ = weak.update(cx, |this, cx| {
                    this.finish_step_job(&job, outcome, text, None, cx)
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn finish_step_job(
        &mut self,
        job: &Arc<StepJob>,
        outcome: StepOutcome,
        text_snapshot: Rope,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if job.cancel.load(Ordering::Relaxed)
            || self.find_match_case != job.query.match_case
            || self.find_input.read(cx).value().as_ref() != job.query.text
        {
            return;
        }
        let Some(idx) = self.tabs.iter().position(|t| t.id == job.query.tab_id) else {
            return;
        };
        if job.reveal_on_finish && self.active_tab != Some(idx) {
            return;
        }
        let tab = &mut self.tabs[idx];
        let same_job = tab
            .find_index
            .step_job
            .as_ref()
            .is_some_and(|cur| Arc::ptr_eq(cur, job));
        if !same_job
            || tab.find_index.step_seq != job.seq
            || tab.revision != job.query.revision
            || tab.editor_state.read(cx).document_revision() != job.editor_revision
            || tab.is_read_only_surface()
        {
            return;
        }
        tab.find_index.step_job = None;
        if window.is_some() && tab.block_editor.is_some() {
            return;
        }
        let mut should_start_count = false;
        let mut resolve_catalog = None;
        if let Some(hits) = outcome.hits {
            tab.install_hits(job.query.clone(), hits);
        } else if let Some(ref range) = outcome.range {
            tab.find_index.query = Some(job.query.clone());
            tab.find_index.nav_range = Some(range.clone());
            tab.find_index.start = 0;
            tab.find_current = 0;
            tab.find_matches = vec![range.clone()];
            tab.find_index.open_anchor = None;
            if job.catalog.is_none()
                && let Some(catalog) = tab.find_index.catalog.clone()
            {
                resolve_catalog = Some((range.clone(), catalog));
            } else if job.start_count_after
                && tab.find_index.catalog.is_none()
                && tab.find_index.count_job.is_none()
            {
                should_start_count = true;
            }
        } else if job.known_hit.is_none() {
            tab.clear_find();
            cx.notify();
            return;
        }
        let _ = tab;

        if job.reveal_on_finish
            && let Some(range) = outcome.range
            && let Some(window) = window
        {
            self.reveal_range_in_editor(range, window, cx);
        } else {
            cx.notify();
        }
        if let Some((range, catalog)) = resolve_catalog {
            self.start_step_job(
                job.query.clone(),
                text_snapshot,
                job.from,
                job.forward,
                Some(range),
                Some(catalog),
                false,
                false,
                None,
                cx,
            );
        } else if should_start_count {
            self.start_count_job(job.query.clone(), text_snapshot, cx);
        }
    }

    fn scroll_live_to_offset(&mut self, byte_offset: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        tab.ensure_derived_synced(cx);
        if let Some(blk_idx) = nib_markdown::block_index_for_offset(&tab.blocks, byte_offset) {
            tab.live_scroll.scroll_to(ListOffset {
                item_ix: blk_idx,
                offset_in_item: px(0.),
            });
        }
    }

    fn reveal_range_in_editor(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = self
            .active_tab()
            .map(|t| t.view_mode)
            .unwrap_or(ViewMode::Source);
        if mode == ViewMode::Source || mode == ViewMode::Split {
            let Some(tab) = self.active_tab() else { return };
            let editor = tab.editor_state.clone();
            let focus = self.find_input.focus_handle(cx);
            let restore = focus.is_focused(window);
            let start = range.start;
            editor.update(cx, |ed, cx| ed.set_selected_range(range, cx));
            if mode == ViewMode::Split
                && let Some(tab) = self.active_tab()
            {
                reveal_preview_source_line(tab, start, cx);
            }
            if restore {
                focus.focus(window, cx);
            }
            cx.notify();
        } else if mode == ViewMode::Live {
            let focus = self.find_input.focus_handle(cx);
            let restore = focus.is_focused(window);
            self.scroll_live_to_offset(range.start, cx);
            if restore {
                focus.focus(window, cx);
            }
            cx.notify();
        } else {
            self.reveal_find_hit(window, cx);
        }
    }

    fn start_count_job(&mut self, query: Query, text: Rope, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let editor_revision = tab.editor_state.read(cx).document_revision();
        if let Some(tab_mut) = self.active_tab_mut() {
            if let Some(old) = tab_mut.find_index.count_job.take() {
                old.cancel.store(true, Ordering::Relaxed);
            }
            let job = Arc::new(Job {
                query,
                editor_revision,
                operation: Operation::Search {
                    cached: None,
                    target: 0,
                },
                reveal_search: false,
                count_only: true,
                cancel: AtomicBool::new(false),
            });
            tab_mut.find_index.count_job = Some(job.clone());
            tab_mut.find_index.counting = true;
            let worker = job.clone();
            let task = cx
                .background_executor()
                .spawn(async move { worker.run(&text) });
            cx.spawn(async move |weak, cx| {
                let outcome = task.await;
                let _ = weak.update(cx, |this, cx| this.finish_find_job(&job, outcome, None, cx));
            })
            .detach();
        }
        cx.notify();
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
        if mode == ViewMode::Live {
            self.scroll_live_to_offset(range.start, cx);
        } else if mode != ViewMode::Source {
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
        if all && query.match_case && query.text == replacement {
            return;
        }
        let len = tab.editor_state.read(cx).text().len();
        let mut estimated = len.saturating_add(replacement.len());
        if let Some(catalog) = &tab.find_index.catalog {
            if catalog.total == 0 {
                return;
            }
            if all {
                estimated = len
                    .saturating_sub(catalog.matched_bytes)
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
            count_only: false,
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
        if job.count_only {
            let tab_idx = self.tabs.iter().position(|t| t.id == job.query.tab_id);
            let Some(idx) = tab_idx else { return };
            let same_job = self.tabs[idx]
                .find_index
                .count_job
                .as_ref()
                .is_some_and(|cur| Arc::ptr_eq(cur, job));
            if !same_job
                || self.tabs[idx].revision != job.query.revision
                || self.tabs[idx].editor_state.read(cx).document_revision() != job.editor_revision
                || self.tabs[idx].is_read_only_surface()
            {
                return;
            }
            let tab = &mut self.tabs[idx];
            tab.find_index.count_job = None;
            tab.find_index.counting = false;
            if tab.find_index.query.as_ref() == Some(&job.query)
                && let Outcome::Search(Some(hits)) = outcome
            {
                let keep = tab.find_index.nav_range.clone();
                let text = tab.editor_state.read(cx).text().clone();
                let catalog = hits.catalog;
                let is_large = tab.rope_only() || text.len() >= BACKGROUND_BYTES;
                tab.find_index.catalog = Some(catalog.clone());
                if let Some(keep) = keep {
                    if is_large {
                        if tab.find_index.step_job.is_none() {
                            let _ = tab;
                            self.start_step_job(
                                job.query.clone(),
                                text,
                                keep.start,
                                true,
                                Some(keep),
                                Some(catalog),
                                false,
                                false,
                                None,
                                cx,
                            );
                        }
                    } else {
                        let no_cancel = AtomicBool::new(false);
                        if let Some(ord) = scan::ordinal_for_hit(
                            (&text).into(),
                            &job.query.text,
                            job.query.match_case,
                            &catalog,
                            &keep,
                            &no_cancel,
                        ) && let Some(page) = scan::search(
                            (&text).into(),
                            &job.query.text,
                            job.query.match_case,
                            Some(catalog),
                            ord as isize,
                            &no_cancel,
                        ) {
                            tab.install_hits(job.query.clone(), page);
                        }
                    }
                }
            }
            cx.notify();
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

fn reveal_preview_source_line(tab: &DocTab, byte_offset: usize, cx: &mut App) {
    if tab.content.is_empty() {
        return;
    }
    let mut start = byte_offset.min(tab.content.len());
    while start > 0 && !tab.content.is_char_boundary(start) {
        start -= 1;
    }
    let source_end = tab.content[start..]
        .find('\n')
        .map(|rel| start + rel)
        .unwrap_or(tab.content.len())
        .max((start + 1).min(tab.content.len()));
    let mut end = source_end.min(tab.content.len());
    while end < tab.content.len() && !tab.content.is_char_boundary(end) {
        end += 1;
    }
    tab.preview_state.update(cx, |st, cx| {
        if let Some(target) = st.rendered_text().range_for_source(start..end) {
            let _ = st.reveal_range(target, cx);
        }
    });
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
                    .update(cx, |st, cx| st.set_value("it", window, cx));
                this.refresh_find_matches(cx);
                let old = this.tabs[0].find_index.count_job.clone().unwrap();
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
    #[gpui::test]
    fn next_button_steps_immediately_on_large_rope_without_cancellation(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        let line = "needle line 0123456789\n";
        let text = Rope::from(line.repeat(150_000).as_str()); // ~2.8 MiB -> rope_only
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                prepare_source(ws, "", window, cx);
                ws.tabs[0].set_rope_content(text, window, cx);
                assert!(ws.tabs[0].rope_only());
                ws.tabs[0].view_mode = ViewMode::Source;
                ws.find_input
                    .update(cx, |st, cx| st.set_value("needle", window, cx));
                let line_len = line.len();
                // Caret collapsed at start of match #10.
                let start10 = 10 * line_len;
                ws.tabs[0]
                    .editor_state
                    .update(cx, |ed, cx| ed.set_selected_range(start10..start10, cx));
                // Three rapid clicks on "下一个" with NO event loop pumping in between.
                ws.step_find_match(1, window, cx);
                assert_eq!(
                    ws.tabs[0].editor_state.read(cx).selected_range(),
                    start10..start10 + 6,
                    "click 1 must move immediately"
                );
                ws.step_find_match(1, window, cx);
                let start11 = 11 * line_len;
                assert_eq!(
                    ws.tabs[0].editor_state.read(cx).selected_range(),
                    start11..start11 + 6,
                    "click 2 must advance from cursor, not cancel"
                );
                ws.step_find_match(1, window, cx);
                let start12 = 12 * line_len;
                assert_eq!(
                    ws.tabs[0].editor_state.read(cx).selected_range(),
                    start12..start12 + 6,
                    "click 3 must advance again"
                );

                // Manual cursor placement then Next must search down from that cursor only.
                let mid = 50 * line_len + 3;
                ws.tabs[0]
                    .editor_state
                    .update(cx, |ed, cx| ed.set_selected_range(mid..mid, cx));
                ws.step_find_match(1, window, cx);
                // Cursor at 1153 is inside match #50 (1150..1156); searching from the cursor
                // finds the next match strictly starting at/after 1153, i.e. match #51.
                let start51 = 51 * line_len;
                assert_eq!(
                    ws.tabs[0].editor_state.read(cx).selected_range(),
                    start51..start51 + 6
                );

                // Previous from match #51 goes to match #50 (cursor is selection start of 51).
                ws.step_find_match(-1, window, cx);
                let start50b = 50 * line_len;
                assert_eq!(
                    ws.tabs[0].editor_state.read(cx).selected_range(),
                    start50b..start50b + 6
                );
            })
        });
    }

    #[gpui::test]
    fn step_find_populates_count_cancels_stale_count_and_preserves_window(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        // Small doc: F3 without prior refresh must compute catalog instead of 1/0.
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                prepare_source(ws, "alpha\nbeta\nalpha\n", window, cx);
                ws.find_input
                    .update(cx, |st, cx| st.set_value("alpha", window, cx));
                ws.step_find_match(1, window, cx);
                assert_eq!(ws.tabs[0].find_total(), 2);
                assert_eq!(ws.tabs[0].find_current, 0);
            })
        });

        // Large rope (> 2 MiB, rope_only): query change in step_find_match cancels stale count job,
        // and completed count resolves real ordinal asynchronously across > 5,000 hits.
        let line = format!("hit {}\n", "x".repeat(252));
        let text = Rope::from(line.repeat(8300));
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                prepare_source(ws, "", window, cx);
                ws.tabs[0].set_rope_content(text, window, cx);
                assert!(ws.tabs[0].rope_only());
                ws.find_input
                    .update(cx, |st, cx| st.set_value("it", window, cx));
                ws.refresh_find_matches_in(Some(window), cx);
                let stale_count = ws.tabs[0].find_index.count_job.clone().unwrap();

                let at = 12 * line.len();
                ws.tabs[0]
                    .editor_state
                    .update(cx, |ed, cx| ed.set_selected_range(at..at, cx));
                ws.find_input
                    .update(cx, |st, cx| st.set_value("hit", window, cx));
                ws.step_find_match(1, window, cx);
                assert!(stale_count.cancel.load(Ordering::Relaxed));
            })
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                assert_eq!(ws.tabs[0].find_total(), 8300);
                assert_eq!(ws.tabs[0].find_current, 12);
                let loaded_len = ws.tabs[0].find_matches.len();
                assert!(loaded_len > 1);
                // Stepping inside the loaded window keeps the full window without flashing 1/N.
                ws.step_find_match(1, window, cx);
                assert_eq!(ws.tabs[0].find_current, 13);
                assert_eq!(ws.tabs[0].find_matches.len(), loaded_len);
            })
        });
    }

    #[gpui::test]
    fn replace_current_fallback_uses_next_from_and_noop_replace_all_skips_edit(
        cx: &mut TestAppContext,
    ) {
        let (ws, vcx) = open_workspace(cx);
        let rope = Rope::from("foo one\nfoo two\nfoo three\n");
        let job = Job {
            query: Query {
                tab_id: 1,
                revision: 0,
                text: "foo".into(),
                match_case: true,
            },
            editor_revision: 0,
            operation: Operation::ReplaceCurrent {
                range: None,
                fallback_from: 4,
                replacement: "bar".into(),
            },
            reveal_search: false,
            count_only: false,
            cancel: AtomicBool::new(false),
        };
        let Outcome::Replace(Ok(Some((edited, _)))) = job.run(&rope) else {
            panic!("expected ReplaceCurrent fallback edit");
        };
        assert_eq!(edited.to_string(), "foo one\nbar two\nfoo three\n");

        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                prepare_source(ws, "foo foo", window, cx);
                let rev = ws.tabs[0].revision;
                ws.find_input
                    .update(cx, |st, cx| st.set_value("foo", window, cx));
                ws.replace_input
                    .update(cx, |st, cx| st.set_value("foo", window, cx));
                ws.refresh_find_matches_in(Some(window), cx);
                ws.replace_all_matches(window, cx);
                assert_eq!(ws.tabs[0].revision, rev);
                assert!(!ws.tabs[0].dirty);
            })
        });
    }

    #[gpui::test]
    fn reveal_find_hit_in_live_mode_does_not_activate_block_editor(cx: &mut TestAppContext) {
        let (ws, vcx) = open_workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                prepare_source(ws, "# One\n\nTarget paragraph\n\n# Two\n", window, cx);
                ws.tabs[0].view_mode = ViewMode::Live;
                ws.tabs[0].ensure_derived_synced(cx);
                ws.find_input
                    .update(cx, |st, cx| st.set_value("Target", window, cx));
                ws.refresh_find_matches_in(Some(window), cx);
                assert!(ws.tabs[0].active_block.is_none());
                assert!(ws.tabs[0].block_editor.is_none());
            })
        });
    }
}
