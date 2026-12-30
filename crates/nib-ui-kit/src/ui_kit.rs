//! Thin, explicit facade over Nib v2's GPUI 1.0 stack (`gpui` 0.3 / `gpui-component` 1.0 /
//! `gpui-base` 1.0), adapted directly from Portix v3.
pub use gpui;
pub use gpui_base;
pub use gpui_component;

pub use gpui::prelude::{
    BorrowAppContext, FluentBuilder, InteractiveElement, IntoElement, ParentElement, Render,
    RenderOnce, StatefulInteractiveElement, Styled, VisualContext,
};

pub use gpui::{
    Animation, AnimationExt, AnyElement, AnyView, App, AppContext, AsyncWindowContext, Axis,
    Background, BorderStyle, Bounds, BoxShadow, ClickEvent, ClipboardItem, Context, CursorStyle,
    Div, DragMoveEvent, Edges, Element, ElementId, Empty, Entity, EntityId, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, Font, FontFeatures, FontStyle, FontWeight, Global,
    HighlightStyle, Hsla, ImageSource, KeyBinding, KeyContext, KeyDownEvent, Keymap, Keystroke,
    ListAlignment, ListHorizontalSizingBehavior, ListOffset, ListSizingBehavior, ListState,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    PathPromptOptions, Pixels, Point, RenderImage, ScrollEvent, ScrollHandle, ScrollStrategy,
    SharedString, SharedUri, Size, Stateful, Style, StyleRefinement, StyledImage, StyledText,
    Subscription, Task, TextAlign, TextRenderingMode, TextRun, TextStyle, TitlebarOptions,
    UniformListScrollHandle, WeakEntity, Window, WindowAppearance, WindowBackgroundAppearance,
    WindowBounds, WindowControlArea, WindowDecorations, WindowOptions, actions, anchored, black,
    bounds, canvas, deferred, div, fill, font, hsla, img, linear_color_stop, linear_gradient, list,
    opaque_grey, point, px, relative, rems, rgb, rgba, size, svg, transparent_black, uniform_list,
    white,
};

pub use gpui_base::input::{EditorScrollbarContext, Rope, RopeExt};
pub use gpui_base::text::{RangeHighlight, SelectionFormat, SourceHit, TaskToggleEvent};
pub use gpui_base::{
    Easing, MotionReveal, MotionStatus, Presence, PresencePhase, PresenceSample,
    ReduceMotionPreference, ReducedMotion, Spring, Transition, TransitionId,
    set_reduce_motion_preference, spring, transition, transition_with_status,
};

pub use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Root, Sizable, Theme, ThemeMode, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    input::{
        Editor, EditorState, Input, InputEvent, InputState, Position, Textarea, TextareaState,
    },
    progress::Progress,
    scroll::{Scrollbar, ScrollbarAxis, ScrollbarHandle, ScrollbarMode},
    set_locale,
    text::{FrontmatterPlugin, TextView, TextViewState, TextViewStyle},
    theme::MotionTokens,
};

pub mod base {
    pub use gpui_base::*;
}

pub mod component {
    pub use gpui_component::*;
}

pub trait InputCursorExt: Sized {
    fn default_value_at_end(self, value: impl Into<SharedString>, cx: &mut Context<Self>) -> Self;

    fn move_cursor_to_end(&mut self, cx: &mut Context<Self>);
}

impl InputCursorExt for InputState {
    fn default_value_at_end(self, value: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let mut state = self.default_value(value);
        state.move_cursor_to_end(cx);
        state
    }

    fn move_cursor_to_end(&mut self, cx: &mut Context<Self>) {
        let end = self.text().len();
        if end > 0 {
            self.set_selected_range(end..end, cx);
        }
    }
}

impl InputCursorExt for TextareaState {
    fn default_value_at_end(self, value: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let mut state = self.default_value(value);
        state.move_cursor_to_end(cx);
        state
    }

    fn move_cursor_to_end(&mut self, cx: &mut Context<Self>) {
        let end = self.text().len();
        if end > 0 {
            self.set_selected_range(end..end, cx);
        }
    }
}
