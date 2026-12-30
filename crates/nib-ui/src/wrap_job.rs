//! Per-tab soft wrapping. Keep the editor in identity layout until the first
//! large wrap is ready. Only gpui-base owns the rope, layout tree and anchor.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use gpui::{AsyncApp, BackgroundExecutor};
use gpui_base::input::{PrecomputedWrap, WrapBuildError};
use nib_app_core::NibSettings;
use nib_ui_kit::{
    i18n::{Key, Locale},
    theme::Palette,
    ui_kit::*,
};

use crate::{WorkspaceView, doc_tab::DocTab};

const DEBOUNCE: Duration = Duration::from_millis(120);
const UI_SLICE: Duration = Duration::from_millis(5);
const YIELD: Duration = Duration::from_millis(4);

// Match gpui-base's prepaint and incremental edit cutoffs.
fn small(bytes: usize, lines: usize) -> bool {
    bytes <= 32 * 1024 && lines <= 500
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Off,
    Auto,
    Prompt,
    Manual,
    Cancelled,
    Budget,
}

impl Mode {
    fn request(self, enabled: bool, bytes: usize) -> Self {
        if !enabled {
            return Self::Off;
        }
        match self {
            Self::Manual | Self::Cancelled | Self::Budget => self,
            _ if bytes > 16 * 1024 * 1024 => Self::Prompt,
            _ => Self::Auto,
        }
    }
}

struct Request {
    cancel: AtomicBool,
    lines: AtomicUsize,
    total: usize,
    shaped: AtomicUsize,
}

impl Request {
    fn new(total: usize) -> Self {
        Self {
            cancel: AtomicBool::new(false),
            lines: AtomicUsize::new(0),
            total: total.max(1),
            shaped: AtomicUsize::new(0),
        }
    }

    // The fast pass reports physical lines. Reserve the final 20% for
    // platform shaping and merge. Proportional fonts skip the fast pass.
    fn percent(&self) -> usize {
        let lines = self.lines.load(Ordering::Relaxed).min(self.total);
        (lines * 80 / self.total).max(self.shaped.load(Ordering::Relaxed))
    }

    fn shaping(&self, start: usize, done: usize, total: usize) {
        let pct = start + done.min(total) * (95 - start) / total.max(1);
        self.shaped.store(pct, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct WrapJob {
    revision: Cell<Option<u64>>,
    mode: Cell<Mode>,
    running: RefCell<Option<Running>>,
}

struct Running {
    request: Arc<Request>,
    percent: Cell<Option<usize>>,
    _task: Task<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Dropping the task stops UI slices, but a worker can still be building.
        self.request.cancel.store(true, Ordering::Relaxed);
    }
}

fn release<T: Send + 'static>(executor: &BackgroundExecutor, value: T) {
    executor.spawn(async move { drop(value) }).detach();
}

// A cancelled foreground task may own a partially built tree across an await.
// Its destructor must not walk millions of nodes on the window thread.
struct WorkerDrop<T: Send + 'static>(Option<T>, BackgroundExecutor);

impl<T: Send + 'static> WorkerDrop<T> {
    fn get(&mut self) -> &mut T {
        self.0.as_mut().unwrap()
    }

    fn take(mut self) -> T {
        self.0.take().unwrap()
    }
}

impl<T: Send + 'static> Drop for WorkerDrop<T> {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            release(&self.1, value);
        }
    }
}

// Match the editor rather than just the tab id: reload can replace a tab in place.
fn find_tab(ws: &WorkspaceView, id: EntityId) -> Option<&DocTab> {
    ws.tabs
        .iter()
        .find(|tab| tab.editor_state.entity_id() == id)
}

pub(crate) fn apply(
    tab: &DocTab,
    settings: &NibSettings,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) {
    let workspace = cx.weak_entity();
    let id = tab.editor_state.entity_id();
    tab.editor_state.update(cx, |ed, ecx| {
        ed.set_line_number(settings.show_line_numbers, window, ecx);
        if tab.wrap_job.revision.get().is_none() {
            ed.set_defer_wrap_recompute(true);
            ed.set_wrap_width_observer(Some(Rc::new(move |_, _, cx| {
                let _ = workspace.update(cx, |ws, cx| {
                    if let Some(tab) = find_tab(ws, id) {
                        refresh(tab, cx);
                        cx.notify();
                    }
                });
            })));
            ecx.on_release(|ed, cx| {
                let mut trees = ed.take_pending_dropped_wrap_trees();
                trees.extend(ed.take_wrap_tree_for_drop());
                if !trees.is_empty() {
                    release(cx.background_executor(), trees);
                }
            })
            .detach();
        }
    });
    reconcile(tab, settings.word_wrap, Some(window), cx);
}

fn disable(tab: &DocTab, mode: Mode, cx: &mut Context<WorkspaceView>) {
    tab.wrap_job.running.borrow_mut().take();
    tab.wrap_job.mode.set(mode);
    tab.soft_wrap_flag.set(false);
    tab.editor_state.update(cx, |ed, cx| {
        if ed.is_soft_wrap()
            && let Some(tree) = ed.disable_soft_wrap_preserving_anchor(cx)
        {
            release(cx.background_executor(), tree);
        }
    });
}

pub(crate) fn on_edit(tab: &DocTab, cx: &mut Context<WorkspaceView>) {
    if tab.wrap_job.mode.get() != Mode::Off {
        reconcile(tab, true, None, cx);
    }
}

fn reconcile(
    tab: &DocTab,
    enabled: bool,
    window: Option<&mut Window>,
    cx: &mut Context<WorkspaceView>,
) {
    let job = &tab.wrap_job;
    let enabled = enabled && !tab.is_read_only_surface() && !tab.is_streaming();
    let (mode, tiny) = tab.editor_state.update(cx, |ed, cx| {
        job.revision.set(Some(ed.document_revision()));
        let dropped = ed.take_pending_dropped_wrap_trees();
        if !dropped.is_empty() {
            release(cx.background_executor(), dropped);
        }
        let mode = if ed.take_wrap_budget_error().is_some() && enabled {
            Mode::Budget
        } else {
            job.mode.get().request(enabled, ed.text().len())
        };
        (mode, small(ed.text().len(), ed.text().lines_len()))
    });
    job.mode.set(mode);
    if !matches!(mode, Mode::Auto | Mode::Manual) {
        disable(tab, mode, cx);
    } else if tiny && let Some(window) = window {
        job.running.borrow_mut().take();
        tab.editor_state.update(cx, |ed, cx| {
            if !ed.is_soft_wrap() || ed.wrap_metrics_dirty() {
                ed.set_soft_wrap(true, window, cx);
            }
        });
        tab.soft_wrap_flag.set(true);
    } else {
        refresh(tab, cx);
    }
}

fn refresh(tab: &DocTab, cx: &mut Context<WorkspaceView>) {
    let mode = tab.wrap_job.mode.get();
    if !matches!(mode, Mode::Auto | Mode::Manual) {
        return;
    }
    let ed = tab.editor_state.read(cx);
    if ed.is_soft_wrap() {
        let active = ed.active_wrap_width();
        let fits = active
            .zip(ed.desired_wrap_width())
            .is_some_and(|(a, b)| (a - b).abs() <= px(0.5));
        if !ed.wrap_metrics_dirty() && (fits || small(ed.text().len(), ed.text().lines_len())) {
            // Incremental edits are already reflected, or a resize returned to the installed width.
            tab.wrap_job.running.borrow_mut().take();
            tab.soft_wrap_flag.set(true);
            return;
        }
        if active.is_none() {
            // Initial layout or an oversized edit: the widget still has soft_wrap set,
            // but its tree is gone. Let it scroll horizontally until commit.
            disable(tab, mode, cx);
        }
    }
    queue(tab, cx);
}

fn queue(tab: &DocTab, cx: &mut Context<WorkspaceView>) {
    let editor = tab.editor_state.downgrade();
    let id = tab.editor_state.entity_id();
    let text = tab.editor_state.read(cx).text();
    let request = Arc::new(Request::new(text.lines_len()));
    let percent = Cell::new((text.len() >= 4 * 1024 * 1024).then_some(0));
    let token = request.clone();
    let timer = cx.background_executor().timer(DEBOUNCE);
    let task = cx.spawn(async move |ws, cx| {
        timer.await;
        let width = editor
            .read_with(cx, |ed, _| ed.desired_wrap_width())
            .ok()
            .flatten();
        let Some(width) = width else {
            // An inactive tab may never have been laid out. Its first visible
            // banner render will re-arm this job; do not spin or guess a width.
            let _ = ws.update(cx, |ws, _| {
                if let Some(tab) = find_tab(ws, id)
                    && !token.cancel.load(Ordering::Relaxed)
                {
                    tab.wrap_job.running.borrow_mut().take();
                }
            });
            return;
        };
        let progress_view = ws.clone();
        let poll = cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                if progress_view
                    .update(cx, |ws, cx| {
                        if let Some(tab) = find_tab(ws, id)
                            && let Some(run) = tab.wrap_job.running.borrow().as_ref()
                        {
                            let pct = Some(run.request.percent());
                            if run.percent.replace(pct) != pct {
                                cx.notify();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let result = build(editor, width, token.clone(), cx).await;
        drop(poll);
        let _ = ws.update(cx, |ws, cx| {
            if let Some(tab) = find_tab(ws, id)
                && !token.cancel.load(Ordering::Relaxed)
            {
                finish(tab, result, cx);
            }
        });
    });
    tab.wrap_job.running.replace(Some(Running {
        request,
        percent,
        _task: task,
    }));
}

type BuildResult = Result<WorkerDrop<PrecomputedWrap>, WrapBuildError>;

async fn build(
    editor: WeakEntity<EditorState>,
    width: Pixels,
    request: Arc<Request>,
    cx: &mut AsyncApp,
) -> BuildResult {
    use WrapBuildError::Canceled;
    let bg = cx.background_executor().clone();
    let snapshot = editor
        .update(cx, |ed, cx| ed.prepare_async_wrap(width, cx))
        .map_err(|_| Canceled)?;
    let worker = bg.clone();
    if !snapshot.is_fast_monospace() {
        drop(snapshot);
        let job = editor
            .update(cx, |ed, cx| ed.begin_sync_wrap_job(width, cx))
            .map_err(|_| Canceled)??;
        let mut guard = WorkerDrop(Some(job), bg.clone());
        while !guard.get().is_complete() {
            if !editor
                .update(cx, |ed, cx| {
                    ed.step_sync_wrap_job(guard.get(), UI_SLICE, cx)
                })
                .map_err(|_| Canceled)??
            {
                return Err(Canceled);
            }
            request.shaping(0, guard.get().done_lines(), request.total);
            if !guard.get().is_complete() {
                bg.timer(YIELD).await;
            }
        }
        return bg
            .spawn(async move {
                let built = guard
                    .take()
                    .build_precomputed(&request.cancel)
                    .ok_or(Canceled)?;
                Ok(WorkerDrop(Some(built), worker))
            })
            .await;
    }

    let token = request.clone();
    let mut guard = bg
        .spawn(async move {
            let built = snapshot.build_checked(&token.lines, &token.cancel)?;
            Ok::<_, WrapBuildError>(WorkerDrop(Some(built), worker))
        })
        .await?;
    while guard.get().fallback_remaining() > 0 {
        let built = guard.get();
        if !editor
            .update(cx, |ed, cx| {
                ed.step_precomputed_fallback(built, UI_SLICE, cx)
            })
            .map_err(|_| Canceled)??
        {
            return Err(Canceled);
        }
        request.shaping(80, built.fallback_done_count(), built.fallback_row_count());
        if built.fallback_remaining() > 0 {
            bg.timer(YIELD).await;
        }
    }
    if !guard.get().needs_background_merge() {
        return Ok(guard);
    }
    let worker = bg.clone();
    bg.spawn(async move {
        let built = guard
            .take()
            .merge_resolved_fallbacks(&request.cancel)
            .ok_or(Canceled)?;
        Ok(WorkerDrop(Some(built), worker))
    })
    .await
}

fn finish(tab: &DocTab, result: BuildResult, cx: &mut Context<WorkspaceView>) {
    tab.wrap_job.running.borrow_mut().take();
    if tab.is_streaming() || tab.is_read_only_surface() {
        disable(tab, Mode::Off, cx);
    } else {
        match result {
            Ok(built) => {
                // gpui-base validates revision, width, layout version and DPI, then
                // swaps the tree and restores the exact visible byte anchor.
                let installed = tab.editor_state.update(cx, |ed, cx| {
                    ed.install_precomputed_wrap(built.take(), cx)
                        .map_err(Box::new)
                });
                match installed {
                    Ok(old) => {
                        if let Some(tree) = old {
                            release(cx.background_executor(), tree);
                        }
                        tab.soft_wrap_flag.set(true);
                    }
                    Err(stale) => {
                        release(cx.background_executor(), *stale);
                        refresh(tab, cx);
                    }
                }
            }
            // User cancellation already removed the task; false from a UI
            // slice means the document or its metrics changed underneath us.
            Err(WrapBuildError::Canceled) => refresh(tab, cx),
            Err(_) => disable(tab, Mode::Budget, cx),
        }
    }
    cx.notify();
}

pub(crate) fn banner(
    tab: &DocTab,
    p: Palette,
    lang: Locale,
    cx: &mut Context<WorkspaceView>,
) -> Option<AnyElement> {
    use nib_app_core::ViewMode;
    if tab.is_streaming()
        || tab.is_read_only_surface()
        || (tab.is_markdown() && matches!(tab.view_mode, ViewMode::Read | ViewMode::Live))
    {
        return None;
    }
    let job = &tab.wrap_job;
    // Programmatic replacements can bypass the InputEvent::Change subscriber.
    if job.revision.get() != Some(tab.editor_state.read(cx).document_revision()) {
        on_edit(tab, cx);
    }
    let mode = job.mode.get();
    let active = matches!(mode, Mode::Auto | Mode::Manual);
    if active && !tab.soft_wrap_flag.get() && job.running.borrow().is_none() {
        queue(tab, cx);
    }
    let (label, action) = match mode {
        Mode::Off => return None,
        Mode::Auto | Mode::Manual => {
            let pct = job.running.borrow().as_ref()?.percent.get()?;
            (
                format!("{} · {pct}%", lang.text(Key::SettingsWordWrap)),
                lang.text(Key::UnsavedCancel),
            )
        }
        Mode::Prompt | Mode::Cancelled | Mode::Budget => {
            let label = match (mode, lang) {
                (Mode::Prompt, Locale::ZhCn) => "文件超过 16 MiB，默认不自动换行。",
                (Mode::Prompt, Locale::EnUs) => {
                    "Word wrap is off by default for files over 16 MiB."
                }
                (Mode::Cancelled, Locale::ZhCn) => "已取消自动换行。",
                (Mode::Cancelled, Locale::EnUs) => "Word wrap cancelled.",
                (_, Locale::ZhCn) => "换行所需内存不足，已恢复横向滚动。",
                (_, Locale::EnUs) => "Not enough memory to wrap. Horizontal scrolling restored.",
            };
            let action = match lang {
                Locale::ZhCn => "仅此标签开启",
                Locale::EnUs => "Wrap this tab",
            };
            (label.to_owned(), action)
        }
    };
    let id = tab.editor_state.entity_id();
    Some(
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(30.))
            .bg(p.panel)
            .border_b_1()
            .border_color(p.hairline())
            .text_size(px(12.))
            .text_color(p.muted)
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                Button::new(("nib-wrap-action", tab.id))
                    .ghost()
                    .small()
                    .label(action)
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        let Some(tab) = find_tab(ws, id) else {
                            return;
                        };
                        if tab.wrap_job.mode.get() != mode || tab.is_streaming() {
                            return;
                        }
                        if active {
                            if tab.wrap_job.running.borrow().is_some() {
                                disable(tab, Mode::Cancelled, cx);
                            }
                        } else {
                            tab.wrap_job.mode.set(Mode::Manual);
                            queue(tab, cx);
                        }
                        cx.notify();
                    })),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_limits_match_gpui_deferred_layout_thresholds() {
        assert!(small(0, 1));
        assert!(small(32 * 1024, 500));
        assert!(!small(32 * 1024 + 1, 1));
        assert!(!small(500, 501));
    }

    #[test]
    fn manual_override_and_cancel_are_per_tab_and_survive_unrelated_preferences() {
        const LIMIT: usize = 16 * 1024 * 1024;
        assert_eq!(Mode::Off.request(true, LIMIT), Mode::Auto);
        assert_eq!(Mode::Auto.request(true, LIMIT + 1), Mode::Prompt);
        assert_eq!(Mode::Prompt.request(true, LIMIT), Mode::Auto);
        assert_eq!(Mode::Manual.request(true, LIMIT + 1), Mode::Manual);
        assert_eq!(Mode::Off.request(true, LIMIT + 1), Mode::Prompt);
        for paused in [Mode::Cancelled, Mode::Budget] {
            assert_eq!(paused.request(true, LIMIT), paused);
            assert_eq!(paused.request(false, LIMIT), Mode::Off);
        }
        assert_eq!(Mode::Manual.request(false, LIMIT + 1), Mode::Off);
    }

    fn workspace(
        cx: &mut gpui::TestAppContext,
    ) -> (Entity<WorkspaceView>, &mut gpui::VisualTestContext) {
        cx.update(gpui_component::init);
        let mut view = None;
        let (_, vcx) = cx.add_window_view(|window, cx| {
            let ws = cx.new(|cx| {
                let mut ws = WorkspaceView::new(vec![], false, true, window, cx);
                ws.settings.word_wrap = true;
                let tab = DocTab::new_empty(
                    1,
                    "test.txt".into(),
                    "a\tb\n".repeat(501),
                    nib_app_core::ViewMode::Source,
                    window,
                    cx,
                );
                // Production also applies preferences before inserting the tab.
                apply(&tab, &ws.settings, window, cx);
                assert!(!tab.soft_wrap_flag.get());
                assert!(!tab.editor_state.read(cx).is_soft_wrap());
                ws.tabs.push(tab);
                ws.active_tab = Some(0);
                ws
            });
            view = Some(ws.clone());
            Root::new(ws, window, cx)
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        (view.unwrap(), vcx)
    }

    #[gpui::test]
    fn installed_reflow_can_be_cancelled_after_narrowing(cx: &mut gpui::TestAppContext) {
        let (ws, vcx) = workspace(cx);
        for _ in 0..50 {
            vcx.background_executor
                .advance_clock(Duration::from_millis(150));
            vcx.run_until_parked();
            if ws.read_with(vcx, |ws, _| ws.tabs[0].soft_wrap_flag.get()) {
                break;
            }
        }
        ws.read_with(vcx, |ws, cx| {
            let tab = &ws.tabs[0];
            assert!(tab.soft_wrap_flag.get());
            assert!(tab.editor_state.read(cx).active_wrap_width().is_some());
        });
        vcx.simulate_resize(size(px(480.), px(500.)));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        let token = vcx.update(|_, cx| {
            ws.update(cx, |ws, cx| {
                let tab = &ws.tabs[0];
                let token = tab
                    .wrap_job
                    .running
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .request
                    .clone();
                disable(tab, Mode::Cancelled, cx);
                assert!(!tab.editor_state.read(cx).is_soft_wrap());
                assert!(!tab.soft_wrap_flag.get());
                token
            })
        });
        vcx.background_executor
            .advance_clock(Duration::from_millis(250));
        vcx.run_until_parked();
        assert!(token.cancel.load(Ordering::Relaxed));
        ws.read_with(vcx, |ws, _| assert!(!ws.tabs[0].soft_wrap_flag.get()));
    }

    #[gpui::test]
    fn edit_invalidates_pending_job_and_budget_failure_does_not_retry(
        cx: &mut gpui::TestAppContext,
    ) {
        let (ws, vcx) = workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let tab = &ws.tabs[0];
                let first = tab
                    .wrap_job
                    .running
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .request
                    .clone();
                tab.editor_state
                    .update(cx, |ed, cx| ed.insert("x", window, cx));
                on_edit(tab, cx);
                assert!(first.cancel.load(Ordering::Relaxed));
                assert!(tab.wrap_job.running.borrow().is_some());
                finish(tab, Err(WrapBuildError::AllocationFailed), cx);
                apply(tab, &ws.settings, window, cx);
                assert_eq!(tab.wrap_job.mode.get(), Mode::Budget);
                assert!(banner(tab, Palette::current(cx), Locale::ZhCn, cx).is_some());
                assert!(tab.wrap_job.running.borrow().is_none());
                assert!(!tab.editor_state.read(cx).is_soft_wrap());
                assert!(!tab.soft_wrap_flag.get());
            })
        });
    }

    #[gpui::test]
    fn stale_tree_cannot_replace_an_edited_document(cx: &mut gpui::TestAppContext) {
        let (ws, vcx) = workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let tab = &ws.tabs[0];
                let built = tab.editor_state.update(cx, |ed, cx| {
                    let width = ed.desired_wrap_width().unwrap();
                    let mut job = ed.begin_sync_wrap_job(width, cx).unwrap();
                    while !job.is_complete() {
                        assert!(ed.step_sync_wrap_job(&mut job, UI_SLICE, cx).unwrap());
                    }
                    let built = job.build_precomputed(&AtomicBool::new(false)).unwrap();
                    ed.insert("x", window, cx);
                    WorkerDrop(Some(built), cx.background_executor().clone())
                });
                finish(tab, Ok(built), cx);
                assert!(!tab.soft_wrap_flag.get());
                assert!(
                    tab.wrap_job.running.borrow().is_some(),
                    "retry at the new revision"
                );
            })
        });
    }

    #[gpui::test]
    fn stream_waits_for_completion_and_silent_large_paste_rearms_wrap(
        cx: &mut gpui::TestAppContext,
    ) {
        let (ws, vcx) = workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let tab = &mut ws.tabs[0];
                tab.stream = Some(crate::doc_tab::TabStreamState {
                    active: true,
                    partial: false,
                    total_bytes: 10,
                    received_bytes: 3,
                    progress: nib_app_core::LoadProgress::new(10),
                });
                tab.editor_state
                    .update(cx, |ed, cx| ed.set_value("abc", window, cx));
                apply(tab, &ws.settings, window, cx);
                assert!(!tab.soft_wrap_flag.get());
                assert!(tab.wrap_job.running.borrow().is_none());
                tab.stream = None;
                apply(tab, &ws.settings, window, cx);
                assert!(tab.soft_wrap_flag.get());
                assert!(tab.wrap_job.running.borrow().is_none());
                // Programmatic input doesn't necessarily emit InputEvent::Change.
                tab.editor_state
                    .update(cx, |ed, cx| ed.insert("x\n".repeat(520), window, cx));
                let _ = banner(tab, Palette::current(cx), Locale::EnUs, cx);
                assert!(!tab.soft_wrap_flag.get());
                assert!(tab.wrap_job.running.borrow().is_some());
            })
        });
    }

    #[test]
    fn progress_leaves_room_for_shaping_and_commit() {
        let request = Request::new(100);
        request.lines.store(50, Ordering::Relaxed);
        assert_eq!(request.percent(), 40);
        request.lines.store(100, Ordering::Relaxed);
        assert_eq!(request.percent(), 80);
        request.shaping(80, 0, 10);
        assert_eq!(request.percent(), 80);
        request.shaping(80, 10, 10);
        assert!((90..100).contains(&request.percent()));
        let proportional = Request::new(500);
        proportional.shaping(0, 250, 500);
        assert!((40..50).contains(&proportional.percent()));
    }
}
