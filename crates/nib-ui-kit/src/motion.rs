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
