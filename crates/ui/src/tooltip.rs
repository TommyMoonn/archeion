//! Delayed hints that name icon actions and explain unavailable controls
//! (CMP-023, CMP-024, COPY-008, INT-013, INT-014).
//!
//! Each window has one timing owner, kept with its [`FocusModality`], and
//! shows at most one tooltip. A trigger shows its hint after the pointer
//! rests on it or keyboard navigation focuses it; the hint never takes focus
//! or input, so a press passes through it to whatever lies beneath. The same
//! text is always available without the tooltip: an icon action's hint is
//! its accessible name and an unavailable control's is its description.

use std::{cell::RefCell, rc::Rc, time::Duration};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, BoxShadow, Div, FocusHandle,
    InteractiveElement, IntoElement, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point,
    Role, ScrollEvent, SharedString, Stateful, StatefulInteractiveElement, Styled, Subscription,
    Task, Window, canvas, div, point, prelude::FluentBuilder, px,
};

use crate::{
    FocusModality, Theme, TypeRole, Typography,
    layout::{BORDER, radius, reference},
    popup,
};

/// The reference opening delays (INT-013).
pub(crate) const POINTER_DELAY: Duration = Duration::from_millis(500);
pub(crate) const KEYBOARD_DELAY: Duration = Duration::from_millis(250);
/// How long the pointer may take to cross from a trigger to its tooltip
/// before an abandoned tooltip closes (INT-014).
pub(crate) const TRAVEL: Duration = Duration::from_millis(300);
/// Allow a short move across the gutter to a neighboring control.
const HANDOFF: Duration = Duration::from_millis(300);
const NEARBY: Pixels = px(48.);
/// The reference Emphasized motion role of a tooltip's entry.
const ENTRY: Duration = crate::motion::EMPHASIZED;
/// The widest a tooltip grows before its text wraps.
const MAX_WIDTH: f32 = 280.;

/// How a tooltip became eligible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Input {
    Pointer,
    Keyboard,
}

/// Where the pointer is relative to a shown tooltip and its trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// Over the trigger or the tooltip.
    Over,
    /// In the gap between them, on the way from one to the other.
    Crossing,
    Nearby,
    Away,
}

/// A timer the owner must start; when it fires, it reports its `id` to
/// [`Timing::elapsed`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Timer {
    pub id: u64,
    pub delay: Duration,
}

/// The window's tooltip timing, by trigger. It takes no clock: its owner
/// starts the timers it asks for, so tests drive it with a controlled clock.
pub(crate) struct Timing<K> {
    state: State<K>,
    /// Counts the timers asked for. Only the latest may act, so a timer that
    /// fires after its tooltip moved on does nothing.
    timer: u64,
    /// The trigger that holds focus, as last seen. Focus arriving at another
    /// trigger is a fresh event; focus that stays is not, so a dismissed
    /// keyboard tooltip does not return until focus moves (INT-013).
    focused: Option<K>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State<K> {
    Idle,
    Waiting {
        trigger: K,
        input: Input,
    },
    /// `leaving` while the pointer crosses from the trigger to the tooltip.
    Shown {
        trigger: K,
        input: Input,
        leaving: bool,
        instant: bool,
    },
    /// Hidden, but keep the previous bounds briefly for a nearby handoff.
    Recent {
        trigger: K,
    },
}

impl<K> Default for Timing<K> {
    fn default() -> Self {
        Self {
            state: State::Idle,
            timer: 0,
            focused: None,
        }
    }
}

impl<K: Clone + PartialEq> Timing<K> {
    /// The pointer entered or left `trigger`. While the pointer rests on a
    /// shown tooltip, which never blocks the pointer, the control beneath it
    /// does not take its place.
    pub fn hover(&mut self, trigger: K, entered: bool, over_tooltip: bool) -> Option<Timer> {
        match (&mut self.state, entered) {
            (
                State::Shown {
                    trigger: shown,
                    input,
                    leaving,
                    ..
                },
                true,
            ) if *shown == trigger => {
                *input = Input::Pointer;
                *leaving = false;
                None
            }
            (
                State::Shown {
                    input: Input::Pointer,
                    ..
                },
                true,
            ) if over_tooltip => None,
            (State::Recent { trigger: previous }, true) if *previous != trigger => {
                self.state = State::Shown {
                    trigger,
                    input: Input::Pointer,
                    leaving: false,
                    instant: true,
                };
                None
            }
            (_, true) => self.wait(trigger, Input::Pointer),
            (
                State::Waiting {
                    trigger: waiting,
                    input: Input::Pointer,
                },
                false,
            ) if *waiting == trigger => {
                self.state = State::Idle;
                None
            }
            _ => None,
        }
    }

    /// Reports whether `trigger` holds focus, and whether keyboard
    /// navigation put it there. Focus from a pointer press never opens a
    /// tooltip.
    pub fn focus(&mut self, trigger: K, focused: bool, keyboard: bool) -> Option<Timer> {
        if focused {
            if self.focused.as_ref() == Some(&trigger) {
                return None;
            }
            self.focused = Some(trigger.clone());
            if !keyboard || self.shown().is_some_and(|(shown, _)| *shown == trigger) {
                return None;
            }
            return self.wait(trigger, Input::Keyboard);
        }
        if self.focused.as_ref() != Some(&trigger) {
            return None;
        }
        self.focused = None;
        if self.target() == Some(&trigger) && self.input() == Some(Input::Keyboard) {
            self.state = State::Idle;
        }
        None
    }

    /// The pointer moved while a pointer tooltip is shown. Crossing the gap
    /// keeps it for at most [`TRAVEL`]; anywhere else it closes.
    pub fn pointer(&mut self, place: Place) -> Option<Timer> {
        if matches!(self.state, State::Recent { .. }) && place == Place::Away {
            self.dismiss();
        }
        let State::Shown {
            input: Input::Pointer,
            leaving,
            trigger,
            ..
        } = &mut self.state
        else {
            return None;
        };
        match place {
            Place::Over => {
                *leaving = false;
                None
            }
            Place::Crossing if *leaving => None,
            Place::Crossing => {
                *leaving = true;
                self.timer += 1;
                Some(Timer {
                    id: self.timer,
                    delay: TRAVEL,
                })
            }
            Place::Nearby => {
                self.state = State::Recent {
                    trigger: trigger.clone(),
                };
                self.timer += 1;
                Some(Timer {
                    id: self.timer,
                    delay: HANDOFF,
                })
            }
            Place::Away => {
                self.state = State::Idle;
                None
            }
        }
    }

    /// The timer `id` fired: a waiting tooltip opens, and one the pointer
    /// abandoned on its way closes.
    pub fn elapsed(&mut self, id: u64) {
        if id != self.timer {
            return;
        }
        self.state = match &self.state {
            State::Waiting { trigger, input } => State::Shown {
                trigger: trigger.clone(),
                input: *input,
                leaving: false,
                instant: false,
            },
            State::Shown { leaving: true, .. } | State::Recent { .. } => State::Idle,
            state => state.clone(),
        };
    }

    /// Closes the tooltip or stops it from opening (INT-014). It opens
    /// again only on a fresh hover or focus.
    pub fn dismiss(&mut self) {
        self.state = State::Idle;
    }

    pub fn shown(&self) -> Option<(&K, Input)> {
        match &self.state {
            State::Shown { trigger, input, .. } => Some((trigger, *input)),
            _ => None,
        }
    }

    fn instant(&self) -> bool {
        matches!(self.state, State::Shown { instant: true, .. })
    }

    /// The trigger whose bounds and input listeners we still need.
    pub fn target(&self) -> Option<&K> {
        match &self.state {
            State::Idle => None,
            State::Waiting { trigger, .. }
            | State::Shown { trigger, .. }
            | State::Recent { trigger } => Some(trigger),
        }
    }

    fn input(&self) -> Option<Input> {
        match &self.state {
            State::Idle | State::Recent { .. } => None,
            State::Waiting { input, .. } | State::Shown { input, .. } => Some(*input),
        }
    }

    fn wait(&mut self, trigger: K, input: Input) -> Option<Timer> {
        self.state = State::Waiting { trigger, input };
        self.timer += 1;
        Some(Timer {
            id: self.timer,
            delay: match input {
                Input::Pointer => POINTER_DELAY,
                Input::Keyboard => KEYBOARD_DELAY,
            },
        })
    }
}

/// A window's tooltip owner: the timing, the timer it runs and where the
/// tooltip and its trigger were last painted.
#[derive(Default)]
pub(crate) struct Tooltips {
    timing: Timing<FocusHandle>,
    task: Option<Task<()>>,
    /// Dismisses the tooltip on any key, before key bindings can consume
    /// the key, as a text field's Escape would.
    keys: Option<Subscription>,
    trigger: Option<Bounds<Pixels>>,
    tooltip: Option<Bounds<Pixels>>,
    /// The window's size and activation when the tooltip opened. Resizing
    /// or deactivating the window closes it.
    opened_in: Option<(gpui::Size<Pixels>, bool)>,
    /// Frames the window has drawn, counted by [`FocusModality::track`], and
    /// the last one in which the current trigger drew itself. A trigger that
    /// misses a frame is gone, and so is its tooltip, even when no input
    /// follows (INT-014).
    frame: u64,
    seen: u64,
}

type Owner = Rc<RefCell<Tooltips>>;

impl Tooltips {
    /// Counts a frame the window renders; called before its triggers paint.
    /// Controls may be built before or after it in the same render.
    pub(crate) fn frame(&mut self) {
        self.frame += 1;
    }

    /// Whether the current trigger missed the last complete frame. While a
    /// frame is `drawing`, the trigger may not have drawn itself yet.
    fn retired(&self, drawing: bool) -> bool {
        // A window that does not count its frames never retires a trigger.
        if self.frame < 2 || self.timing.target().is_none() {
            return false;
        }
        let last = if drawing { self.frame - 1 } else { self.frame };
        self.seen < last
    }

    fn forget(&mut self) {
        self.timing.dismiss();
        self.opened_in = None;
        self.task = None;
        self.trigger = None;
        self.tooltip = None;
    }

    fn place(&self, at: Point<Pixels>) -> Place {
        let Some(trigger) = self.trigger else {
            return Place::Away;
        };
        if trigger.contains(&at) {
            return Place::Over;
        }
        let outside = if trigger.dilate(NEARBY).contains(&at) {
            Place::Nearby
        } else {
            Place::Away
        };
        let Some(tooltip) = self.tooltip else {
            return outside;
        };
        if tooltip.contains(&at) {
            return Place::Over;
        }
        // The band between them, as wide as both share.
        let left = trigger.left().max(tooltip.left());
        let right = trigger.right().min(tooltip.right());
        let (top, bottom) = if tooltip.top() >= trigger.bottom() {
            (trigger.bottom(), tooltip.top())
        } else {
            (tooltip.bottom(), trigger.top())
        };
        if (left..=right).contains(&at.x) && (top..=bottom).contains(&at.y) {
            Place::Crossing
        } else {
            outside
        }
    }
}

/// Applies `change` to the timing, starts the timer it asks for and redraws
/// the window when the shown tooltip changes.
///
/// `drawing` is true while the window draws a frame, when a redraw must wait
/// for the next one.
fn update(
    owner: &Owner,
    drawing: bool,
    window: &mut Window,
    cx: &mut App,
    change: &mut dyn FnMut(&mut Timing<FocusHandle>) -> Option<Timer>,
) {
    let mut tooltips = owner.borrow_mut();
    if tooltips.retired(drawing) {
        tooltips.forget();
    }
    let before = shown(&tooltips.timing);
    let target = tooltips.timing.target().cloned();
    let timer = change(&mut tooltips.timing);
    let after = shown(&tooltips.timing);
    if tooltips.timing.target().is_none() {
        tooltips.task = None;
    }
    if tooltips.timing.target() != target.as_ref() {
        // A new trigger measures itself in the next frame, even if nothing
        // else would draw one.
        tooltips.opened_in = None;
        tooltips.trigger = None;
        tooltips.seen = tooltips.frame;
        redraw(drawing, window);
    }
    if let Some(timer) = timer {
        let weak = Rc::downgrade(owner);
        tooltips.task = Some(window.spawn(cx, async move |cx| {
            cx.background_executor().timer(timer.delay).await;
            let Some(owner) = weak.upgrade() else {
                return;
            };
            cx.update(|window, cx| {
                update(&owner, false, window, cx, &mut |timing| {
                    timing.elapsed(timer.id);
                    None
                })
            })
            .ok();
        }));
        if tooltips.keys.is_none() {
            let weak = Rc::downgrade(owner);
            let handle = window.window_handle();
            tooltips.keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() != handle || event.keystroke.is_modifier_key() {
                    return;
                }
                if let Some(owner) = weak.upgrade() {
                    update(&owner, false, window, cx, &mut |timing| {
                        timing.dismiss();
                        None
                    });
                }
            }));
        }
    }
    if before != after {
        tooltips.tooltip = None;
        if after.is_some() {
            tooltips.opened_in = Some((window.viewport_size(), window.is_window_active()));
        }
        redraw(drawing, window);
    }
}

/// Draws the window again: now, or after the frame being drawn, in which a
/// refresh does nothing.
fn redraw(drawing: bool, window: &mut Window) {
    if drawing {
        window.on_next_frame(|window, _| window.refresh());
    } else {
        window.refresh();
    }
}

fn shown(timing: &Timing<FocusHandle>) -> Option<(FocusHandle, Input)> {
    timing
        .shown()
        .map(|(trigger, input)| (trigger.clone(), input))
}

/// What a control's tooltip says.
#[derive(Clone)]
pub(crate) enum Hint {
    /// The reason an unavailable control cannot be used, if it has one.
    Reason,
    /// The full text of content the control shows clipped, and the reason
    /// it is unavailable, if it is (CMP-023).
    Clipped(Vec<SharedString>),
    /// An icon action's name, and the reason it is unavailable, if it is.
    Name,
    /// [`Self::Name`], held back while the control's own popup is open, so
    /// no hint covers it. Focus is still followed, so focus returning from
    /// the popup shows the hint as any arriving focus would.
    Held,
}

/// Gives `element`, the control that `focus` focuses, the tooltip `lines`.
/// It opens after the pointer rests on the control or keyboard navigation
/// focuses it, and closes on Escape or any other key, a press, a wheel turn,
/// a resize or deactivation of the window, when the pointer leaves both the
/// control and the tooltip, or when keyboard focus leaves the control. A
/// control that is no longer drawn takes its tooltip with it.
///
/// A `held` control follows focus but neither opens nor shows its tooltip,
/// so a hint it gains later, as when it becomes unavailable while focused,
/// waits for a fresh hover or focus.
pub(crate) fn attach(
    element: Stateful<Div>,
    lines: Vec<SharedString>,
    held: bool,
    focus: &FocusHandle,
    modality: &FocusModality,
    theme: &Theme,
    window: &Window,
) -> Stateful<Div> {
    let owner = modality.tooltips();
    {
        let mut tooltips = owner.borrow_mut();
        let own = tooltips.timing.target() == Some(focus);
        // Built before the root counts this frame, the check lags by one
        // frame; the trigger's prepaint enforces retirement exactly.
        let resized = own
            && tooltips.opened_in.is_some_and(|(size, active)| {
                size != window.viewport_size() || (active && !window.is_window_active())
            });
        if tooltips.retired(true) || (own && held) || resized {
            tooltips.forget();
        }
    }
    let tooltip = visible(&owner, focus, window).map(|trigger| {
        let placed = popup::below(trigger, true);
        popup::in_front(
            placed,
            popup::TOOLTIP_LAYER,
            modality,
            tip(lines, &owner, theme, window),
        )
    });
    let hover = {
        let owner = owner.clone();
        let focus = focus.clone();
        move |&entered: &bool, window: &mut Window, cx: &mut App| {
            let place = {
                let mut tooltips = owner.borrow_mut();
                // A retired trigger's bounds must not hold the pointer.
                if tooltips.retired(false) {
                    tooltips.forget();
                }
                tooltips.place(window.mouse_position())
            };
            update(&owner, false, window, cx, &mut |timing| {
                let timer = timing.hover(focus.clone(), entered, place == Place::Over);
                // The pointer left the trigger without a move the tooltip
                // saw, as when the layout moved the trigger away.
                if !entered && timing.target() == Some(&focus) {
                    return timing.pointer(place).or(timer);
                }
                timer
            });
        }
    };
    let focus = focus.clone();
    let modality = modality.clone();
    let watch = canvas(
        {
            let owner = owner.clone();
            move |bounds, window, cx| {
                let focused = focus.is_focused(window);
                let keyboard = modality.keyboard() && !held;
                update(&owner, true, window, cx, &mut |timing| {
                    timing.focus(focus.clone(), focused, keyboard)
                });
                let mut tooltips = owner.borrow_mut();
                let target = tooltips.timing.target() == Some(&focus);
                if target {
                    tooltips.seen = tooltips.frame;
                    let moved = tooltips.trigger.replace(bounds) != Some(bounds);
                    if moved && tooltips.timing.shown().is_some() {
                        redraw(true, window);
                    }
                }
                target
            }
        },
        move |_, target, window, _| {
            if target {
                listen(&owner, window);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    element
        .when(!held, |element| element.on_hover(hover))
        .child(watch)
        .children(tooltip)
}

/// The trigger bounds to show `focus`'s tooltip against, if it is shown and
/// still belongs where it was opened.
fn visible(owner: &Owner, focus: &FocusHandle, window: &Window) -> Option<Bounds<Pixels>> {
    let mut tooltips = owner.borrow_mut();
    let (trigger, input) = tooltips.timing.shown()?;
    if trigger != focus {
        return None;
    }
    let current = match input {
        Input::Keyboard => focus.is_focused(window),
        Input::Pointer => matches!(
            tooltips.place(window.mouse_position()),
            Place::Over | Place::Crossing
        ),
    };
    // The trigger has not been measured yet: it will be in this frame.
    tooltips.trigger?;
    if !current {
        // Closed as it is drawn, so nothing else needs this frame.
        tooltips.forget();
        return None;
    }
    tooltips.trigger
}

/// Window input that closes the shown or waiting tooltip: a press, a wheel
/// turn, or a pointer leaving it. Registered only for the current trigger.
fn listen(owner: &Owner, window: &mut Window) {
    let pressed = owner.clone();
    window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
        if phase.capture() {
            update(&pressed, false, window, cx, &mut |timing| {
                timing.dismiss();
                None
            });
        }
    });
    let scrolled = owner.clone();
    window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
        if phase.capture() {
            update(&scrolled, false, window, cx, &mut |timing| {
                timing.dismiss();
                None
            });
        }
    });
    let moved = owner.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.capture() && moved.borrow().trigger.is_some() {
            let place = moved.borrow().place(event.position);
            update(&moved, false, window, cx, &mut |timing| {
                timing.pointer(place)
            });
        }
    });
}

/// The tooltip itself: caption text on the popup surface, which takes no
/// focus or input and records where it was drawn.
fn tip(lines: Vec<SharedString>, owner: &Owner, theme: &Theme, window: &Window) -> AnyElement {
    let c = &theme.colors;
    let shadow = if c.contrast {
        Vec::new()
    } else {
        vec![BoxShadow {
            color: gpui::black().opacity(if theme.dark { 0.28 } else { 0.14 }),
            offset: point(px(0.), px(6.)),
            blur_radius: px(18.),
            spread_radius: px(0.),
            inset: false,
        }]
    };
    let width = reference(MAX_WIDTH)
        .to_pixels(window.rem_size())
        .min(window.viewport_size().width - popup::MARGIN * 2.);
    let label = lines
        .iter()
        .map(SharedString::as_ref)
        .collect::<Vec<_>>()
        .join(" ");
    let recorded = owner.clone();
    let tip = div()
        .id("tooltip")
        .role(Role::Tooltip)
        .aria_label(label)
        .flex()
        .flex_col()
        .items_center()
        .max_w(width)
        .px(reference(8.))
        .py(reference(6.))
        .border(BORDER)
        .border_color(c.divider)
        .rounded(radius::SMALL)
        .bg(c.popup)
        .text_color(c.text_strong)
        .typography(TypeRole::Caption.style(), theme)
        .text_center()
        .shadow(shadow)
        .children(lines.into_iter().map(|line| div().child(line)))
        .child(
            canvas(
                move |bounds, _, _| recorded.borrow_mut().tooltip = Some(bounds),
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
    if theme.animate && !owner.borrow().timing.instant() {
        tip.with_animation(
            "entry",
            Animation::new(ENTRY).with_easing(crate::motion::ease),
            |tip, delta| tip.relative().top(px(-2. * (1. - delta))).opacity(delta),
        )
        .into_any_element()
    } else {
        tip.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Input, KEYBOARD_DELAY, POINTER_DELAY, Place, TRAVEL, Timer, Timing};

    fn timer(id: u64, delay: std::time::Duration) -> Option<Timer> {
        Some(Timer { id, delay })
    }

    #[test]
    fn hover_and_keyboard_focus_open_after_their_delays_and_stale_timers_do_nothing() {
        let mut timing = Timing::default();
        assert_eq!(timing.hover(1, true, false), timer(1, POINTER_DELAY));
        assert_eq!(timing.shown(), None);
        // Leaving before the delay cancels it; its timer then does nothing.
        assert_eq!(timing.hover(1, false, false), None);
        timing.elapsed(1);
        assert_eq!(timing.shown(), None);

        assert_eq!(timing.hover(1, true, false), timer(2, POINTER_DELAY));
        // Another trigger takes over; the first one's timer is stale.
        assert_eq!(timing.hover(2, true, false), timer(3, POINTER_DELAY));
        timing.elapsed(2);
        assert_eq!(timing.shown(), None);
        timing.elapsed(3);
        assert_eq!(timing.shown(), Some((&2, Input::Pointer)));

        // Keyboard focus replaces the pointer tooltip after its own delay.
        assert_eq!(timing.focus(3, true, true), timer(4, KEYBOARD_DELAY));
        assert_eq!(timing.shown(), None);
        timing.elapsed(4);
        assert_eq!(timing.shown(), Some((&3, Input::Keyboard)));
        // Focus leaving ends a keyboard tooltip.
        assert_eq!(timing.focus(3, false, true), None);
        assert_eq!(timing.shown(), None);
    }

    #[test]
    fn only_a_recent_neighbor_skips_both_delay_and_animation() {
        let mut timing = Timing::default();
        timing.hover(1, true, false);
        timing.elapsed(1);
        assert!(!timing.instant());
        assert_eq!(timing.pointer(Place::Nearby), timer(2, super::HANDOFF));
        assert_eq!(timing.shown(), None);
        assert_eq!(timing.hover(2, true, false), None);
        timing.elapsed(2);
        assert_eq!(timing.shown(), Some((&2, Input::Pointer)));
        assert!(timing.instant());
        timing.pointer(Place::Nearby);
        timing.hover(3, true, false);
        assert_eq!(timing.shown(), Some((&3, Input::Pointer)));
        assert!(timing.instant());

        timing.pointer(Place::Nearby);
        timing.elapsed(4);
        assert_eq!(timing.hover(4, true, false), timer(5, POINTER_DELAY));
        timing.elapsed(5);
        assert!(!timing.instant());
        timing.pointer(Place::Nearby);
        timing.pointer(Place::Away);
        assert_eq!(timing.hover(5, true, false), timer(7, POINTER_DELAY));
        timing.elapsed(7);
        timing.pointer(Place::Nearby);
        timing.dismiss();
        assert_eq!(timing.hover(6, true, false), timer(9, POINTER_DELAY));
    }

    #[test]
    fn pointer_focus_and_unchanged_focus_after_dismissal_open_nothing() {
        let mut timing = Timing::default();
        // A press focused the trigger.
        assert_eq!(timing.focus(1, true, false), None);
        // Keyboard input later, with focus unchanged, is no fresh event.
        assert_eq!(timing.focus(1, true, true), None);

        assert_eq!(timing.focus(2, true, true), timer(1, KEYBOARD_DELAY));
        timing.elapsed(1);
        timing.dismiss();
        assert_eq!(timing.shown(), None);
        assert_eq!(timing.focus(2, true, true), None);
        timing.elapsed(1);
        assert_eq!(timing.shown(), None);
        // Focus leaving and returning is fresh.
        assert_eq!(timing.focus(2, false, true), None);
        assert_eq!(timing.focus(2, true, true), timer(2, KEYBOARD_DELAY));

        // A dismissed pointer tooltip stays closed until the pointer enters
        // again, which needs it to leave first.
        assert_eq!(timing.hover(3, true, false), timer(3, POINTER_DELAY));
        timing.elapsed(3);
        timing.dismiss();
        assert_eq!(timing.pointer(Place::Over), None);
        assert_eq!(timing.shown(), None);
        assert_eq!(timing.hover(3, false, false), None);
        assert_eq!(timing.hover(3, true, false), timer(4, POINTER_DELAY));
    }

    #[test]
    fn the_pointer_may_cross_to_the_tooltip_but_not_abandon_it() {
        let mut timing = Timing::default();
        timing.hover(1, true, false);
        timing.elapsed(1);
        assert_eq!(timing.pointer(Place::Crossing), timer(2, TRAVEL));
        // Further moves in the gap keep the one bound.
        assert_eq!(timing.pointer(Place::Crossing), None);
        assert_eq!(timing.pointer(Place::Over), None);
        // Reaching the tooltip in time keeps it, whatever the timer says.
        timing.elapsed(2);
        assert_eq!(timing.shown(), Some((&1, Input::Pointer)));
        // A control under the tooltip does not take over while the pointer
        // rests on the tooltip.
        assert_eq!(timing.hover(2, true, true), None);
        assert_eq!(timing.shown(), Some((&1, Input::Pointer)));

        // Stopping in the gap closes it once the bound passes.
        assert_eq!(timing.pointer(Place::Crossing), timer(3, TRAVEL));
        timing.elapsed(3);
        assert_eq!(timing.shown(), None);

        timing.hover(1, true, false);
        timing.elapsed(4);
        assert_eq!(timing.pointer(Place::Away), None);
        assert_eq!(timing.shown(), None);
        // A keyboard tooltip ignores the pointer.
        timing.focus(2, true, true);
        timing.elapsed(5);
        assert_eq!(timing.pointer(Place::Away), None);
        assert_eq!(timing.shown(), Some((&2, Input::Keyboard)));
    }
}
