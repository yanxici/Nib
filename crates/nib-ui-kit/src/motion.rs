use std::time::{Duration, Instant};

use nib_app_core::MotionMode;

use crate::ui_kit::*;

pub const FAST_MS: u64 = 110;
pub const NORMAL_MS: u64 = 180;
pub const EXIT_MS: u64 = 130;
pub const DRAWER_FADE_MS: u64 = 120;

pub const SPRING_INDICATOR: Spring = Spring::new(Duration::from_millis(180))
    .with_damping(0.92)
    .with_epsilon(0.2);

pub const SPRING_DRAWER: Spring = Spring::new(Duration::from_millis(220))
    .with_damping(0.95)
    .with_epsilon(0.5);

/// Spring curve for modals, popovers, and control overlays (`theme.motion.spring_control`).
pub const SPRING_OVERLAY: Spring = Spring::new(Duration::from_millis(180))
    .with_damping(0.92)
    .with_epsilon(0.005);

pub fn fast_ease() -> Easing {
    Easing::cubic_bezier(0.22, 1.0, 0.36, 1.0).expect("valid fast ease")
}

pub fn enter_ease() -> Easing {
    Easing::cubic_bezier(0.16, 1.0, 0.3, 1.0).expect("valid enter ease")
}

pub fn exit_ease() -> Easing {
    Easing::cubic_bezier(0.4, 0.0, 1.0, 1.0).expect("valid exit ease")
}

pub fn move_ease() -> Easing {
    Easing::cubic_bezier(0.2, 0.0, 0.0, 1.0).expect("valid move ease")
}

pub fn transition_fast() -> Transition {
    Transition::new(Duration::from_millis(FAST_MS)).easing(fast_ease())
}

pub fn transition_enter() -> Transition {
    Transition::new(Duration::from_millis(NORMAL_MS)).easing(enter_ease())
}

pub fn transition_exit() -> Transition {
    Transition::new(Duration::from_millis(EXIT_MS)).easing(exit_ease())
}

/// One-shot entrance, with the final layout reserved from the first frame.
///
/// `gpui::AnimationExt::with_animation` enforces `App::reduce_motion()` during
/// layout (jumping oneshot animations to `delta = 1.0` with no scheduled frames).
/// Prefer [`rise_in_checked`] when `cx` is available to skip the animation wrapper altogether.
pub fn rise_in(id: impl Into<ElementId>, element: Div, delay_ms: u64) -> impl IntoElement {
    let duration = NORMAL_MS + delay_ms;
    let animation = Animation::new(Duration::from_millis(duration));
    element.with_animation(id, animation, move |el, progress| {
        let elapsed = progress * duration as f32 - delay_ms as f32;
        let t = enter_ease().sample((elapsed / NORMAL_MS as f32).clamp(0., 1.));
        el.relative()
            .top(px(7. * (1. - t)))
            .opacity(0.25 + 0.75 * t)
    })
}

/// Like [`rise_in`], but returns the element directly without wrapping an animation node when reduced motion is active.
pub fn rise_in_checked(
    id: impl Into<ElementId>,
    element: Div,
    delay_ms: u64,
    cx: &App,
) -> AnyElement {
    if cx.reduce_motion() {
        return element.into_any_element();
    }
    rise_in(id, element, delay_ms).into_any_element()
}

/// Renders `icon` spinning smoothly while `active` is true and reduced motion is off; otherwise renders it statically.
pub fn spinner_or_static(
    id: impl Into<ElementId>,
    icon: Icon,
    active: bool,
    cx: &App,
) -> AnyElement {
    if !active || cx.reduce_motion() {
        return icon.into_any_element();
    }
    icon.with_animation(
        id,
        Animation::new(Duration::from_millis(800)).repeat(),
        |el, delta| {
            el.transform(gpui::Transformation::rotate(gpui::percentage(
                delta.clamp(0.0, 1.0),
            )))
        },
    )
    .into_any_element()
}

pub fn presence_fade(
    id: impl Into<TransitionId>,
    present: bool,
    window: &mut Window,
    cx: &mut App,
) -> PresenceSample {
    let policy = if present {
        transition_enter()
    } else {
        transition_exit()
    };
    Presence::new(id, present)
        .transition(policy)
        .sample(window, cx)
}

pub fn reveal_presence(
    id: impl Into<TransitionId>,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> PresenceSample {
    let policy = if open {
        Transition::new(Duration::from_millis(160)).easing(enter_ease())
    } else {
        Transition::new(Duration::from_millis(120)).easing(exit_ease())
    };
    Presence::new(id, open)
        .transition(policy)
        .sample(window, cx)
}

pub fn smooth_progress(
    id: impl Into<TransitionId>,
    target: f32,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition(
        id,
        target.clamp(0.0, 1.0),
        Transition::new(Duration::from_millis(140)).easing(fast_ease()),
        window,
        cx,
    )
    .clamp(0.0, 1.0)
}

/// Returns a smooth `0.0..=1.0` looping shimmer phase while `active` is true and reduced motion is off.
pub fn loading_phase(id: &'static str, active: bool, window: &mut Window, cx: &mut App) -> f32 {
    let state = window.use_keyed_state(id, cx, |_, _| None::<Instant>);
    if !active || cx.reduce_motion() {
        if state.read(cx).is_some() {
            state.update(cx, |slot, _| *slot = None);
        }
        return 0.5;
    }
    let now = cx.background_executor().now();
    let started = match *state.read(cx) {
        Some(started) => started,
        None => {
            state.update(cx, |slot, _| *slot = Some(now));
            now
        }
    };
    let elapsed_ms = now.saturating_duration_since(started).as_secs_f64() * 1000.0;
    window.request_animation_frame();
    (elapsed_ms / 1100.0).fract() as f32
}

pub const fn motion_preference(mode: MotionMode) -> ReduceMotionPreference {
    match mode {
        MotionMode::System => ReduceMotionPreference::System,
        MotionMode::Allow => ReduceMotionPreference::Allow,
        MotionMode::Reduce => ReduceMotionPreference::Reduce,
    }
}

pub fn apply_motion_mode(mode: MotionMode, cx: &mut App) {
    set_reduce_motion_preference(motion_preference(mode), cx);
}

pub fn sync_theme_motion(theme: &mut Theme) {
    theme.motion.duration_instant = Duration::ZERO;
    theme.motion.duration_fast = Duration::from_millis(FAST_MS);
    theme.motion.duration_normal = Duration::from_millis(NORMAL_MS);
    theme.motion.duration_slow = Duration::from_millis(220);
    theme.motion.easing_enter = enter_ease();
    theme.motion.easing_exit = exit_ease();
    theme.motion.easing_move = move_ease();
    theme.motion.spring_control = SPRING_OVERLAY;
    theme.motion.spring_move = SPRING_DRAWER;
    theme.motion.distance_short = rems(0.25);
    theme.motion.distance_medium = rems(0.5);
}

pub fn slide_px(
    id: &'static str,
    target: f32,
    policy: Spring,
    travel: bool,
    window: &mut Window,
    cx: &mut App,
) -> Pixels {
    spring(id, px(target), policy.with_travel(travel), window, cx)
}

pub fn transition_f32(
    id: impl Into<TransitionId>,
    target: f32,
    policy: Transition,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition(id, target, policy, window, cx)
}

pub fn remember_f32(
    id: &'static str,
    current: Option<f32>,
    fallback: f32,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let state = window.use_keyed_state(id, cx, |_, _| fallback);
    if let Some(value) = current {
        if (*state.read(cx) - value).abs() > f32::EPSILON {
            state.update(cx, |slot, _| *slot = value);
        }
        value
    } else {
        *state.read(cx)
    }
}

#[derive(Clone, Copy)]
struct KeyFadeState {
    key: u64,
    started_at: Instant,
    done: bool,
}

pub fn fade_in_on_key(
    id: &'static str,
    key: u64,
    travel_y: f32,
    window: &mut Window,
    cx: &mut App,
) -> (f32, Pixels) {
    let now = cx.background_executor().now();
    let state = window.use_keyed_state(id, cx, |_, _| KeyFadeState {
        key,
        started_at: now,
        done: true,
    });
    let mut snapshot = *state.read(cx);
    if snapshot.key != key {
        snapshot = KeyFadeState {
            key,
            started_at: now,
            done: cx.reduce_motion(),
        };
        state.update(cx, |slot, _| *slot = snapshot);
    }
    if snapshot.done || cx.reduce_motion() {
        if !snapshot.done {
            state.update(cx, |slot, _| slot.done = true);
        }
        return (1.0, px(0.0));
    }
    let total = Duration::from_millis(DRAWER_FADE_MS);
    let elapsed = now.saturating_duration_since(snapshot.started_at);
    if elapsed >= total {
        state.update(cx, |slot, _| slot.done = true);
        return (1.0, px(0.0));
    }
    let raw = elapsed.as_secs_f32() / total.as_secs_f32();
    let eased = enter_ease().sample(raw).clamp(0.0, 1.0);
    window.request_animation_frame();
    (eased, px(travel_y * (1.0 - eased)))
}
