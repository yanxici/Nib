//! Per-tab soft wrapping. Keep the editor in identity layout until the first
//! large wrap is ready. Only gpui-base owns the rope, layout tree and anchor.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
    },
    time::Duration,
};

use gpui::{AsyncApp, BackgroundExecutor};
use gpui_base::input::{AsyncWrapSnapshot, PrecomputedWrap, WrapBuildError};
use gpui_component::spinner::Spinner;
use nib_app_core::NibSettings;
use nib_ui_kit::{
    i18n::{Key, Locale, t},
    icons::{Ico, glyph},
    theme::{ICON_SM, Palette, TEXT_2XS},
    ui_kit::*,
};

use crate::{WorkspaceView, doc_tab::DocTab};

const DEBOUNCE: Duration = Duration::from_millis(120);
// Keep UI fallback slices under the 120Hz/144Hz frame budget while yielding
// between slices for responsive input and painting.
const UI_SLICE: Duration = Duration::from_millis(5);
const YIELD: Duration = Duration::from_millis(4);

/// Match gpui-base's synchronous wrap cutoffs; larger documents build off-thread
/// with prewarmed character widths and visible progress UI.
fn small(bytes: usize, lines: usize) -> bool {
    bytes <= 32 * 1024 && lines <= 500
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PrewarmKey {
    family: SharedString,
    size_bits: u32,
    scale_bits: u32,
    weight_bits: u32,
    style: FontStyle,
}

const PREWARM_CACHE_CAP: usize = 16;

thread_local! {
    static PREWARM_CACHE: RefCell<Vec<(PrewarmKey, HashMap<char, f64>)>> =
        const { RefCell::new(Vec::new()) };
}

fn cache_get(
    cache: &mut Vec<(PrewarmKey, HashMap<char, f64>)>,
    key: &PrewarmKey,
) -> Option<HashMap<char, f64>> {
    let pos = cache.iter().position(|(k, _)| k == key)?;
    let entry = cache.remove(pos);
    let map = entry.1.clone();
    cache.push(entry);
    Some(map)
}

fn cache_insert(
    cache: &mut Vec<(PrewarmKey, HashMap<char, f64>)>,
    key: PrewarmKey,
    map: HashMap<char, f64>,
) {
    if let Some(pos) = cache.iter().position(|(k, _)| k == &key) {
        cache.remove(pos);
    } else if cache.len() >= PREWARM_CACHE_CAP {
        cache.remove(0);
    }
    cache.push((key, map));
}

/// Common characters outside gpui-base's narrow ASCII/fullwidth CJK fast ranges
/// (curly quotes, em/en dashes, ellipsis, middle dot, bullets, arrows, symbols,
/// Greek and Latin accents). Without prewarming these land on the UI-thread
/// DirectWrite fallback path on the first wrap of any Chinese document.
const PREWARM_CHARS: &str = "“”‘’—–‒―…‥·•‧′″℃℉№§¶†‡※©®™°±×÷≠≈≤≥∞∑∏∫√π→←↑↓↔↗↘↙↖★☆✓✔✕✖✗■□▪▫●○◆◇€£¥₹₽₩₫₴฿αβγδεζηθικλμνξοπρστυφχψωΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩéèêëàáâäåãçìíîïòóôöõúùûüñýÿÉÈÊËÀÁÂÄÅÃÇÌÍÎÏÒÓÔÖÕÚÙÛÜÑß\u{3000}\u{00A0}\u{30FB}«»−ẞ￥￠￡￦";

fn prewarm_snapshot(
    snapshot: &mut AsyncWrapSnapshot,
    font: Font,
    font_size: Pixels,
    scale_bits: u32,
    ts: std::sync::Arc<gpui::TextSystem>,
) {
    let map = prewarm_char_map(font, font_size, scale_bits, ts);
    snapshot.extend_known_chars(&map);
}

fn prewarm_char_map(
    font: Font,
    font_size: Pixels,
    scale_bits: u32,
    ts: std::sync::Arc<gpui::TextSystem>,
) -> HashMap<char, f64> {
    let ts = gpui::WindowTextSystem::new(ts);
    let key = PrewarmKey {
        family: font.family.clone(),
        size_bits: f32::from(font_size).to_bits(),
        scale_bits,
        weight_bits: font.weight.0.to_bits(),
        style: font.style,
    };
    if let Some(cached) = PREWARM_CACHE.with(|c| cache_get(&mut c.borrow_mut(), &key)) {
        return cached;
    }
    let mut map = HashMap::with_capacity(PREWARM_CHARS.chars().count());
    for ch in PREWARM_CHARS.chars() {
        if ch.is_control() {
            continue;
        }
        let mut buf = [0u8; 4];
        let slice = ch.encode_utf8(&mut buf);
        let run = TextRun {
            len: slice.len(),
            font: font.clone(),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let layout = ts.layout_line(slice, font_size, &[run], None);
        let w = f64::from(f32::from(layout.width));
        let has_glyph = layout
            .runs
            .iter()
            .any(|r| r.glyphs.iter().any(|g| g.id.0 != 0));
        if w.is_finite() && w > 0. && has_glyph {
            map.insert(ch, w);
        }
    }
    PREWARM_CACHE.with(|c| cache_insert(&mut c.borrow_mut(), key, map.clone()));
    map
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Off,
    Auto,
    Prompt,
    Manual,
    Budget,
}

impl Mode {
    fn request(self, enabled: bool, bytes: usize) -> Self {
        if !enabled {
            return Self::Off;
        }
        match self {
            Self::Manual | Self::Budget => self,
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
    stage: AtomicU8,
}

impl Request {
    fn new(total: usize) -> Self {
        Self {
            cancel: AtomicBool::new(false),
            lines: AtomicUsize::new(0),
            total: total.max(1),
            shaped: AtomicUsize::new(0),
            stage: AtomicU8::new(0),
        }
    }

    // The fast pass reports physical lines. Reserve the final 20% for
    // platform shaping and merge. Proportional fonts skip the fast pass.
    fn percent(&self) -> usize {
        let lines = self.lines.load(Ordering::Relaxed).min(self.total);
        (lines.saturating_mul(80) / self.total).max(self.shaped.load(Ordering::Relaxed))
    }

    fn stage(&self) -> u8 {
        self.stage.load(Ordering::Relaxed)
    }

    fn shaping(&self, start: usize, done: usize, total: usize) {
        self.stage.store(1, Ordering::Relaxed);
        let span = 97usize.saturating_sub(start);
        let pct = start.saturating_add(done.min(total).saturating_mul(span) / total.max(1));
        self.shaped.store(pct, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct WrapJob {
    revision: Cell<Option<u64>>,
    mode: Cell<Mode>,
    running: RefCell<Option<Running>>,
    sticky_off: Cell<bool>,
    last_global: Cell<Option<bool>>,
}

struct Running {
    request: Arc<Request>,
    percent: Cell<Option<usize>>,
    stage: Cell<u8>,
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
    if tab.wrap_job.last_global.replace(Some(settings.word_wrap)) != Some(settings.word_wrap) {
        tab.wrap_job.sticky_off.set(false);
    }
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

/// State shown on the 自动换行 toggle button — matches exactly what toggle()
/// treats as "currently on" (installed or building).
pub(crate) fn wrap_button_on(tab: &DocTab) -> bool {
    let job = &tab.wrap_job;
    tab.soft_wrap_flag.get()
        || (matches!(job.mode.get(), Mode::Auto | Mode::Manual) && job.running.borrow().is_some())
}

/// Toggle word wrap for one tab (used by the status-bar and toolbar buttons).
/// Turning off is sticky per tab until toggled on again or global word_wrap is
/// explicitly changed; turning on overrides the >16 MiB default prompt.
pub(crate) fn toggle(tab: &DocTab, window: &mut Window, cx: &mut Context<WorkspaceView>) {
    let job = &tab.wrap_job;
    let active_or_running = tab.soft_wrap_flag.get()
        || (matches!(job.mode.get(), Mode::Auto | Mode::Manual) && job.running.borrow().is_some());
    if active_or_running {
        job.sticky_off.set(true);
        disable(tab, Mode::Off, cx);
    } else {
        job.sticky_off.set(false);
        job.mode.set(Mode::Manual);
        reconcile(tab, true, Some(window), cx);
    }
    cx.notify();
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
    let enabled =
        enabled && !job.sticky_off.get() && !tab.is_read_only_surface() && !tab.is_streaming();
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
    let percent = Cell::new(Some(0));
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
            let _ = ws.update(cx, |ws, cx| {
                if let Some(tab) = find_tab(ws, id)
                    && !token.cancel.load(Ordering::Relaxed)
                {
                    tab.wrap_job.running.borrow_mut().take();
                    tab.wrap_job.revision.set(None);
                    cx.notify();
                }
            });
            return;
        };
        let progress_view = ws.clone();
        let poll_token = token.clone();
        let poll = cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                if poll_token.cancel.load(Ordering::Relaxed) {
                    break;
                }
                let keep_going = progress_view.update(cx, |ws, cx| {
                    let Some(tab) = find_tab(ws, id) else {
                        return false;
                    };
                    let running = tab.wrap_job.running.borrow();
                    let Some(run) = running.as_ref() else {
                        return false;
                    };
                    let pct = run.request.percent();
                    let stage = run.request.stage();
                    let pct_changed = run.percent.replace(Some(pct)) != Some(pct);
                    let stage_changed = run.stage.replace(stage) != stage;
                    if pct_changed || stage_changed {
                        cx.notify();
                    }
                    true
                });
                if !matches!(keep_going, Ok(true)) {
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
        stage: Cell::new(0),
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
        .update(cx, |ed, cx| {
            let mut snap = ed.prepare_async_wrap(width, cx);
            if snap.is_fast_monospace() {
                let (font, font_size) = ed.wrap_font_and_size();
                let scale_bits = ed.last_scale_factor_bits();
                prewarm_snapshot(
                    &mut snap,
                    font,
                    font_size,
                    scale_bits,
                    cx.text_system().clone(),
                );
            }
            snap
        })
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
    request.stage.store(2, Ordering::Relaxed);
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
    if job.revision.get() != Some(tab.editor_state.read(cx).document_revision()) {
        on_edit(tab, cx);
    }
    let mode = job.mode.get();

    // Active build: always show an animated spinner + real progress bar + percentage.
    if matches!(mode, Mode::Auto | Mode::Manual)
        && let Some(run) = job.running.borrow().as_ref()
    {
        let pct = run.percent.get().unwrap_or(0);
        let label = format!("{} {pct}%", t(lang, Key::WordWrapBuilding));
        let id = tab.editor_state.entity_id();
        return Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_1p5()
                .min_h(px(34.))
                .bg(p.panel)
                .border_b_1()
                .border_color(p.hairline())
                .text_size(px(TEXT_2XS))
                .text_color(p.text)
                .child(
                    div()
                        .flex_none()
                        .when(!cx.reduce_motion(), |d| {
                            d.child(Spinner::new().small().color(p.accent))
                        })
                        .when(cx.reduce_motion(), |d| {
                            d.child(glyph(Ico::LoaderCircle, ICON_SM, p.accent))
                        }),
                )
                .child(div().flex_none().child(label))
                .child(
                    div()
                        .flex_1()
                        .max_w(px(360.))
                        .child(Progress::new(("nib-wrap-progress", tab.id)).value(pct as f32)),
                )
                .child(div().flex_1())
                .child(
                    Button::new(("nib-wrap-cancel", tab.id))
                        .ghost()
                        .small()
                        .label(t(lang, Key::CommonCancel))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            if let Some(tab) = find_tab(ws, id)
                                && tab.wrap_job.running.borrow().is_some()
                            {
                                tab.wrap_job.sticky_off.set(true);
                                disable(tab, Mode::Off, cx);
                                cx.notify();
                            }
                        })),
                )
                .into_any_element(),
        );
    }

    let (label, action) = match mode {
        Mode::Prompt => (
            t(lang, Key::WrapPromptOverLimit).to_owned(),
            t(lang, Key::WordWrapEnable).to_owned(),
        ),
        Mode::Budget => (
            t(lang, Key::WrapBudgetExceeded).to_owned(),
            t(lang, Key::WordWrapLabel).to_owned(),
        ),
        _ => return None,
    };
    let id = tab.editor_state.entity_id();
    Some(
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(32.))
            .bg(p.panel)
            .border_b_1()
            .border_color(p.hairline())
            .text_size(px(TEXT_2XS))
            .text_color(p.muted)
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                Button::new(("nib-wrap-action", tab.id))
                    .ghost()
                    .small()
                    .label(action)
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        if let Some(tab) = find_tab(ws, id) {
                            toggle(tab, window, cx);
                        }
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
        let paused = Mode::Budget;
        assert_eq!(paused.request(true, LIMIT), paused);
        assert_eq!(paused.request(false, LIMIT), Mode::Off);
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
                disable(tab, Mode::Off, cx);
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

    #[test]
    fn request_progress_saturates_on_extreme_values() {
        let request = Request::new(usize::MAX);
        request.lines.store(usize::MAX, Ordering::Relaxed);
        let _ = request.percent();
        request.shaping(100, usize::MAX, usize::MAX);
        assert_eq!(request.shaped.load(Ordering::Relaxed), 100);
    }

    #[test]
    fn prewarm_cache_evicts_single_lru_entry_and_includes_symbols() {
        let key = |i: u32| PrewarmKey {
            family: "Mono".into(),
            size_bits: i,
            scale_bits: 1,
            weight_bits: 400.0f32.to_bits(),
            style: FontStyle::Normal,
        };
        let mut cache = Vec::new();
        for i in 0..PREWARM_CACHE_CAP as u32 {
            cache_insert(&mut cache, key(i), HashMap::new());
        }
        // Touch key 0 so key 1 becomes least recently used.
        assert!(cache_get(&mut cache, &key(0)).is_some());
        cache_insert(&mut cache, key(99), HashMap::new());
        assert_eq!(cache.len(), PREWARM_CACHE_CAP);
        assert!(cache_get(&mut cache, &key(0)).is_some());
        assert!(cache_get(&mut cache, &key(1)).is_none());
        assert!(cache_get(&mut cache, &key(99)).is_some());

        for ch in [
            '\u{3000}', '\u{00A0}', '\u{30FB}', '«', '»', '−', 'ẞ', '￥', '￠', '￡', '￦',
        ] {
            assert!(PREWARM_CHARS.contains(ch), "missing prewarm char {ch:?}");
        }
    }
    #[gpui::test]
    fn prewarmed_common_punctuation_stays_on_background_fast_pass(cx: &mut gpui::TestAppContext) {
        let (ws, vcx) = crate::tests::open_workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.new_document(window, cx);
                let ed = ws.tabs[0].editor_state.clone();
                ed.update(cx, |ed, cx| {
                    let (font, font_size) = ed.wrap_font_and_size();
                    let scale_bits = ed.last_scale_factor_bits();
                    let map = prewarm_char_map(
                        font.clone(),
                        font_size,
                        scale_bits,
                        cx.text_system().clone(),
                    );
                    for ch in ['“', '”', '—', '…', '·'] {
                        assert!(
                            map.get(&ch).is_some_and(|w| *w > 0.),
                            "prewarm must measure {ch}"
                        );
                    }
                    let text =
                        "段落包含“中文引号”——破折号……省略号与间隔号·测试换行效果\n".repeat(300);
                    ed.set_value(text, window, cx);
                    let mut snap = ed.prepare_async_wrap(px(320.), cx);
                    prewarm_snapshot(
                        &mut snap,
                        font,
                        font_size,
                        scale_bits,
                        cx.text_system().clone(),
                    );
                    let progress = AtomicUsize::new(0);
                    let cancel = AtomicBool::new(false);
                    let built = snap.build_checked(&progress, &cancel).ok().unwrap();
                    assert_eq!(
                        built.fallback_remaining(),
                        0,
                        "prewarmed quotes/dashes must not go to UI fallback"
                    );
                });
            })
        });
    }

    #[gpui::test]
    fn wrap_toggle_button_and_progress_banner_for_small_files(cx: &mut gpui::TestAppContext) {
        let (ws, vcx) = crate::tests::open_workspace(cx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.settings.word_wrap = true;
                ws.new_document(window, cx);
                ws.set_active_view_mode(nib_app_core::ViewMode::Source, window, cx);
                let text = "中文换行测试内容 padding padding padding\n".repeat(12_000); // ~450 KB -> async queue
                ws.tabs[0].set_content(text, true, window, cx);
                let tab = &ws.tabs[0];
                wrap_job_set_for_test(tab, false, window, cx);
                assert!(!tab.editor_state.read(cx).is_soft_wrap());
                // Toggle ON via the same entry point as the 自动换行 button.
                toggle(tab, &mut *window, cx);
                assert!(
                    tab.wrap_job.running.borrow().is_some(),
                    "async wrap should be running for >sync-threshold doc"
                );
                let p = nib_ui_kit::theme::Palette::current(cx);
                let lang = nib_ui_kit::i18n::Locale::ZhCn;
                assert!(
                    banner(tab, p, lang, cx).is_some(),
                    "progress banner (spinner + progress bar) must be visible for <4 MiB jobs too"
                );
                // Toggling OFF cancels the job and disables wrap; subsequent edits must not re-enable.
                toggle(tab, &mut *window, cx);
                assert!(tab.wrap_job.running.borrow().is_none());
                assert!(!tab.soft_wrap_flag.get());
                assert!(!tab.editor_state.read(cx).is_soft_wrap());
                on_edit(tab, cx);
                assert!(
                    !tab.soft_wrap_flag.get(),
                    "per-tab off choice must survive edits"
                );
            })
        });
    }

    fn wrap_job_set_for_test(
        tab: &DocTab,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<WorkspaceView>,
    ) {
        let settings = NibSettings {
            word_wrap: enabled,
            ..Default::default()
        };
        apply(tab, &settings, window, cx);
    }

    #[gpui::test]
    fn bench_prewarmed_chinese_wrap_realistic_prose(cx: &mut gpui::TestAppContext) {
        if std::env::var_os("NIB_BENCH_WRAP").is_none() {
            return;
        }
        let (ws, vcx) = crate::tests::open_workspace(cx);
        let line = "2026-12-30T18:00:00 INFO 用户“张三”登录系统——会话建立成功……本次请求耗时 42 ms，状态码 200 · 正常\n";
        let mut text = String::new();
        while text.len() < 8 * 1024 * 1024 {
            text.push_str(line);
        }
        let (old_fallback, pre_fallback, build_ms) = vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.new_document(window, cx);
                let ed = ws.tabs[0].editor_state.clone();
                ed.update(cx, |ed, cx| {
                    ed.set_value(text.clone(), window, cx);
                    let (font, font_size) = ed.wrap_font_and_size();
                    let ts = cx.text_system().clone();
                    let p1 = AtomicUsize::new(0);
                    let c1 = AtomicBool::new(false);
                    let old_built = ed
                        .prepare_async_wrap(px(700.), cx)
                        .build_checked(&p1, &c1)
                        .ok()
                        .unwrap();
                    let old_fb = old_built.fallback_remaining();
                    drop(old_built);
                    let mut snap = ed.prepare_async_wrap(px(700.), cx);
                    prewarm_snapshot(&mut snap, font, font_size, ed.last_scale_factor_bits(), ts);
                    let t0 = std::time::Instant::now();
                    let built = snap
                        .build_checked(&AtomicUsize::new(0), &AtomicBool::new(false))
                        .ok()
                        .unwrap();
                    let ms = t0.elapsed().as_secs_f64() * 1000.0;
                    let new_fb = built.fallback_remaining();
                    (old_fb, new_fb, ms)
                })
            })
        });
        eprintln!(
            "8 MiB CJK prose ({} lines): old fallback rows = {}, prewarmed fallback rows = {}, prewarmed bg build = {:.1} ms",
            text.lines().count(),
            old_fallback,
            pre_fallback,
            build_ms
        );

        // End-to-end through toggle -> queue -> background build + slices -> install
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.settings.word_wrap = false;
                ws.tabs[0].set_rope_content(Rope::from(text.as_str()), window, cx);
                ws.tabs[0].view_mode = nib_app_core::ViewMode::Source;
                ws.left_panel = None;
                apply(&ws.tabs[0], &ws.settings, window, cx);
                assert!(!ws.tabs[0].soft_wrap_flag.get());
            });
            window.draw(cx).clear(cx);
        });
        let t1 = std::time::Instant::now();
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                crate::wrap_job::toggle(&ws.tabs[0], window, cx)
            });
        });
        for _ in 0..500 {
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            if ws.read_with(vcx, |ws, _| ws.tabs[0].soft_wrap_flag.get()) {
                break;
            }
            vcx.background_executor
                .advance_clock(Duration::from_millis(5));
        }
        let e2e = t1.elapsed().as_secs_f64() * 1000.0;
        let installed = ws.read_with(vcx, |ws, _| ws.tabs[0].soft_wrap_flag.get());
        eprintln!(
            "8 MiB end-to-end toggle->installed wrap = {:.1} ms (installed={installed})",
            e2e
        );
    }
}

#[cfg(test)]
mod wrap_visual_model_tests {
    use super::*;

    #[gpui::test]
    fn toggle_wrap_visually_expands_display_rows_on_long_lines(cx: &mut gpui::TestAppContext) {
        let (ws, vcx) = crate::tests::open_workspace(cx);
        let line = "0123456789 abcdefghijklmnopqrstuvwxyz ABCDEFGHIJKLMNOPQRSTUVWXYZ “中文引号测试内容” —— breakable words for wrapping\n";
        let mut text = String::new();
        for _ in 0..400 {
            text.push_str(line);
        } // ~52 KB -> async wrap path
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.settings.word_wrap = false;
                ws.new_document(window, cx);
                ws.tabs[0].view_mode = nib_app_core::ViewMode::Source;
                ws.tabs[0].set_rope_content(Rope::from(text.as_str()), window, cx);
                apply(&ws.tabs[0], &ws.settings, window, cx);
                assert!(!ws.tabs[0].editor_state.read(cx).is_soft_wrap());
            });
            window.draw(cx).clear(cx);
        });
        // Make viewport narrow so 119-char lines must wrap.
        vcx.simulate_resize(size(px(560.), px(600.)));
        vcx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let before_rows = vcx.update(|_window, cx| {
            ws.read_with(cx, |ws, cx| {
                let ed = ws.tabs[0].editor_state.read(cx);
                (
                    ed.display_map().display_row_count(),
                    ed.text().lines_len(),
                    ed.desired_wrap_width(),
                    ed.active_wrap_width(),
                )
            })
        });
        eprintln!(
            "BEFORE wrap: display_rows={} lines={} desired_w={:?} active_w={:?}",
            before_rows.0, before_rows.1, before_rows.2, before_rows.3
        );
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| toggle(&ws.tabs[0], window, cx));
        });
        for _ in 0..300 {
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            if ws.read_with(vcx, |ws, _| ws.tabs[0].soft_wrap_flag.get()) {
                break;
            }
            vcx.background_executor
                .advance_clock(Duration::from_millis(10));
        }
        vcx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let after = vcx.update(|_window, cx| {
            ws.read_with(cx, |ws, cx| {
                let ed = ws.tabs[0].editor_state.read(cx);
                (
                    ed.is_soft_wrap(),
                    ed.display_map().display_row_count(),
                    ed.text().lines_len(),
                    ed.desired_wrap_width(),
                    ed.active_wrap_width(),
                )
            })
        });
        eprintln!(
            "AFTER wrap: soft_wrap={} display_rows={} lines={} desired_w={:?} active_w={:?}",
            after.0, after.1, after.2, after.3, after.4
        );
        assert!(
            after.0 && after.1 > after.2 * 2,
            "wrap must produce multiple visual rows per line, got {after:?}"
        );
    }
}
