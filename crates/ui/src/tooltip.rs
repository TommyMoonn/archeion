//! Delayed hints that name icon actions and explain unavailable controls
//! (CMP-023, CMP-024, COPY-008, INT-013, INT-014).
//!
//! Each window has one timing owner, kept with its [`FocusModality`], and
//! shows at most one tooltip. A trigger shows its hint after the pointer
//! rests on it or keyboard navigation focuses it; the hint never takes focus
//! or input, so a press passes through it to whatever lies beneath. The same
//! text is always available without the tooltip: an icon action's hint is
//! its accessible name and an unavailable control's is its description.
//!
//! Only the first hint waits. While one is shown, or shortly after one
//! closed on its own, hovering another trigger shows that trigger's hint at
//! once; a hint still on screen glides to the new trigger instead of
//! fading in again.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, BoxShadow, Display, Div, Edges, Element, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, MouseDownEvent, MouseMoveEvent,
    ParentElement, Pixels, Point, Position, Role, ScrollEvent, SharedString, Size, Stateful,
    StatefulInteractiveElement, Style, Styled, Subscription, Task, Window, canvas, deferred, div,
    point, prelude::FluentBuilder, px,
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
/// How long a hint stays up while the pointer crosses the gutter toward a
/// neighboring control, so the next hint can take its place.
const LINGER: Duration = Duration::from_millis(150);
/// How long after a hint closes on its own the next one opens at once.
const WARM: Duration = Duration::from_millis(500);
const NEARBY: Pixels = px(48.);
/// The reference Emphasized motion role of a tooltip's entry and glide.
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
    /// `instant` when it opened without a delay, taking over from another.
    Shown {
        trigger: K,
        input: Input,
        leaving: bool,
        instant: bool,
    },
    /// Still shown for [`LINGER`] while the pointer heads to a neighbor.
    Lingering {
        trigger: K,
    },
    /// Hidden after closing on its own; the next hint skips its delay
    /// until [`WARM`] passes.
    Warm,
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
    /// The pointer entered or left `trigger`. Once a hint is shown, or one
    /// closed on its own moments ago, another trigger's hint opens at once.
    /// While the pointer rests on a shown tooltip, which never blocks the
    /// pointer, the control beneath it does not take its place.
    pub fn hover(&mut self, trigger: K, entered: bool, over_tooltip: bool) -> Option<Timer> {
        if !entered {
            if matches!(
                &self.state,
                State::Waiting { trigger: waiting, input: Input::Pointer } if *waiting == trigger
            ) {
                self.state = State::Idle;
            }
            return None;
        }
        match &mut self.state {
            State::Shown {
                trigger: shown,
                input,
                leaving,
                ..
            } if *shown == trigger => {
                *input = Input::Pointer;
                *leaving = false;
                None
            }
            State::Shown {
                input: Input::Pointer,
                ..
            } if over_tooltip => None,
            State::Shown { .. } | State::Lingering { .. } | State::Warm => {
                self.state = State::Shown {
                    trigger,
                    input: Input::Pointer,
                    leaving: false,
                    instant: true,
                };
                None
            }
            State::Idle | State::Waiting { .. } => self.wait(trigger, Input::Pointer),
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
    /// keeps it for at most [`TRAVEL`], and heading to a neighbor for at most
    /// [`LINGER`]; anywhere else it closes.
    pub fn pointer(&mut self, place: Place) -> Option<Timer> {
        match (&mut self.state, place) {
            (State::Lingering { trigger }, Place::Over) => {
                self.state = State::Shown {
                    trigger: trigger.clone(),
                    input: Input::Pointer,
                    leaving: false,
                    instant: true,
                };
                None
            }
            (State::Lingering { .. }, Place::Away) => self.warm(),
            (
                State::Shown {
                    input: Input::Pointer,
                    leaving,
                    trigger,
                    ..
                },
                place,
            ) => match place {
                Place::Over => {
                    *leaving = false;
                    None
                }
                Place::Crossing if *leaving => None,
                Place::Crossing => {
                    *leaving = true;
                    self.start(TRAVEL)
                }
                Place::Nearby => {
                    self.state = State::Lingering {
                        trigger: trigger.clone(),
                    };
                    self.start(LINGER)
                }
                Place::Away => self.warm(),
            },
            _ => None,
        }
    }

    /// The timer `id` fired: a waiting tooltip opens, one the pointer
    /// abandoned on its way closes, and a closed one cools down.
    pub fn elapsed(&mut self, id: u64) -> Option<Timer> {
        if id != self.timer {
            return None;
        }
        match &self.state {
            State::Waiting { trigger, input } => {
                self.state = State::Shown {
                    trigger: trigger.clone(),
                    input: *input,
                    leaving: false,
                    instant: false,
                };
                None
            }
            State::Shown { leaving: true, .. } | State::Lingering { .. } => self.warm(),
            State::Warm => {
                self.state = State::Idle;
                None
            }
            State::Idle | State::Shown { .. } => None,
        }
    }

    /// Closes the tooltip or stops it from opening (INT-014). It opens
    /// again only on a fresh hover or focus, after its full delay.
    pub fn dismiss(&mut self) {
        self.state = State::Idle;
    }

    pub fn shown(&self) -> Option<(&K, Input)> {
        match &self.state {
            State::Shown { trigger, input, .. } => Some((trigger, *input)),
            State::Lingering { trigger } => Some((trigger, Input::Pointer)),
            _ => None,
        }
    }

    fn idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    fn lingering(&self) -> bool {
        matches!(self.state, State::Lingering { .. })
    }

    fn instant(&self) -> bool {
        matches!(self.state, State::Shown { instant: true, .. })
    }

    /// The trigger whose bounds and input listeners we still need.
    pub fn target(&self) -> Option<&K> {
        match &self.state {
            State::Idle | State::Warm => None,
            State::Waiting { trigger, .. }
            | State::Shown { trigger, .. }
            | State::Lingering { trigger } => Some(trigger),
        }
    }

    fn input(&self) -> Option<Input> {
        match &self.state {
            State::Idle | State::Warm => None,
            State::Lingering { .. } => Some(Input::Pointer),
            State::Waiting { input, .. } | State::Shown { input, .. } => Some(*input),
        }
    }

    fn wait(&mut self, trigger: K, input: Input) -> Option<Timer> {
        self.state = State::Waiting { trigger, input };
        self.start(match input {
            Input::Pointer => POINTER_DELAY,
            Input::Keyboard => KEYBOARD_DELAY,
        })
    }

    fn warm(&mut self) -> Option<Timer> {
        self.state = State::Warm;
        self.start(WARM)
    }

    fn start(&mut self, delay: Duration) -> Option<Timer> {
        self.timer += 1;
        Some(Timer {
            id: self.timer,
            delay,
        })
    }
}

/// A window's tooltip owner: the timing, the timer it runs and where the
/// tooltip and its trigger were last painted.
#[derive(Default)]
pub(crate) struct Tooltips {
    timing: Timing<FocusHandle>,
    entry: crate::motion::Entry,
    task: Option<Task<()>>,
    /// Dismisses the tooltip on any key, before key bindings can consume
    /// the key, as a text field's Escape would.
    keys: Option<Subscription>,
    trigger: Option<Bounds<Pixels>>,
    /// Where the tooltip was last painted, and on which side of its trigger.
    tooltip: Option<Bounds<Pixels>>,
    side: Side,
    glide: Option<Glide>,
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
        self.glide = None;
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
    // Every frame reports focus through here, so only a timing with nothing
    // pending may drop its timer: a warm one still has to cool down.
    if tooltips.timing.idle() {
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
                    timing.elapsed(timer.id)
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
        // A hint taking over from one still on screen moves from where that
        // one was painted; any other appears in place.
        tooltips.glide = match tooltips.tooltip.take() {
            Some(from) if after.is_some() && tooltips.timing.instant() => Some(Glide {
                from,
                side: tooltips.side,
                start: Instant::now(),
            }),
            _ => None,
        };
        if after.is_some() {
            tooltips.entry = crate::motion::Entry::start();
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
    let tooltip = visible(&owner, focus, window).then(|| {
        deferred(Placed {
            owner: owner.clone(),
            margins: popup::margins(modality),
            animate: theme.animate,
            child: tip(lines, &owner, theme, window),
        })
        .with_priority(popup::TOOLTIP_LAYER)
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

/// Whether `focus`'s tooltip is shown and still belongs where it was opened.
fn visible(owner: &Owner, focus: &FocusHandle, window: &Window) -> bool {
    let mut tooltips = owner.borrow_mut();
    let Some((trigger, input)) = tooltips.timing.shown() else {
        return false;
    };
    if trigger != focus {
        return false;
    }
    let current = match input {
        Input::Keyboard => focus.is_focused(window),
        // A trigger that took over measures itself in this frame, before its
        // tooltip is placed, and the pointer has just entered it.
        Input::Pointer if tooltips.trigger.is_none() => true,
        Input::Pointer => match tooltips.place(window.mouse_position()) {
            Place::Over | Place::Crossing => true,
            Place::Nearby => tooltips.timing.lingering(),
            Place::Away => false,
        },
    };
    if !current {
        // Closed as it is drawn, so nothing else needs this frame.
        tooltips.forget();
    }
    current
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
        .debug_selector(|| "tooltip".into());
    let owner = owner.borrow();
    let shown = owner
        .entry
        .shown(ENTRY, theme.animate && !owner.timing.instant(), window);
    tip.relative()
        .top(px(-2. * (1. - shown)))
        .opacity(shown)
        .into_any_element()
}

/// Which side of its trigger a tooltip sits on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Side {
    #[default]
    Below,
    Above,
}

/// Where a tooltip of `size` goes against `trigger` in a window of
/// `viewport`, kept inside `margins` (LAY-019, CMP-024). It sits centered
/// below the trigger, or above it when only that side has room, and moves
/// along the edge rather than past it. When neither side has room it takes
/// the roomier one.
fn spot(
    trigger: Bounds<Pixels>,
    size: Size<Pixels>,
    viewport: Size<Pixels>,
    margins: Edges<Pixels>,
) -> (Point<Pixels>, Side) {
    let below = trigger.bottom() + popup::GAP;
    let above = trigger.top() - popup::GAP;
    let room_below = viewport.height - margins.bottom - below;
    let room_above = above - margins.top;
    let side = if size.height <= room_below || room_below >= room_above {
        Side::Below
    } else {
        Side::Above
    };
    let y = match side {
        Side::Below => below,
        Side::Above => above - size.height,
    };
    let origin = point(trigger.center().x - size.width / 2., y);
    (contain(origin, size, viewport, margins), side)
}

/// Moves a box of `size` at `origin` inside `margins`, keeping its top-left
/// corner visible when it is too big to fit.
fn contain(
    origin: Point<Pixels>,
    size: Size<Pixels>,
    viewport: Size<Pixels>,
    margins: Edges<Pixels>,
) -> Point<Pixels> {
    let x = origin
        .x
        .min(viewport.width - margins.right - size.width)
        .max(margins.left);
    let y = origin
        .y
        .min(viewport.height - margins.bottom - size.height)
        .max(margins.top);
    point(x, y)
}

/// A shown tooltip's move from `from`, where the hint it replaced was
/// painted, to its own place (INT-025, INT-028).
#[derive(Clone, Copy, Debug)]
struct Glide {
    from: Bounds<Pixels>,
    side: Side,
    start: Instant,
}

impl Glide {
    /// Where a tooltip bound for `to` is drawn at `now`, or `None` once it
    /// has arrived. A hint on the other side of its trigger, or with motion
    /// off, appears in place, since a glide would cross the trigger.
    fn at(
        &self,
        to: Bounds<Pixels>,
        side: Side,
        animate: bool,
        now: Instant,
    ) -> Option<Point<Pixels>> {
        if !animate || side != self.side {
            return None;
        }
        let progress =
            now.saturating_duration_since(self.start).as_secs_f32() / ENTRY.as_secs_f32();
        if progress >= 1. {
            return None;
        }
        let eased = crate::motion::ease(progress);
        let lerp = |from: Pixels, to: Pixels| from + (to - from) * eased;
        // The center and the edge facing the trigger travel, so a hint of
        // another size stays attached as it moves.
        let x = lerp(self.from.center().x, to.center().x) - to.size.width / 2.;
        let y = match side {
            Side::Below => lerp(self.from.top(), to.top()),
            Side::Above => lerp(self.from.bottom(), to.bottom()) - to.size.height,
        };
        Some(point(x, y))
    }
}

/// Places the tooltip against its trigger's bounds as measured in this
/// frame, after the rest of the window, and records where it was painted.
struct Placed {
    owner: Owner,
    margins: Edges<Pixels>,
    animate: bool,
    child: AnyElement,
}

impl Element for Placed {
    type RequestLayoutState = LayoutId;
    /// Whether the tooltip was placed, which needs a measured trigger.
    type PrepaintState = bool;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let child = self.child.request_layout(window, cx);
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            ..Style::default()
        };
        (window.request_layout(style, [child], cx), child)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let origin = {
            let mut tooltips = self.owner.borrow_mut();
            let Some(trigger) = tooltips.trigger else {
                return false;
            };
            let size = window.layout_bounds(*child).size;
            let viewport = window.viewport_size();
            let inset = window.client_inset().unwrap_or_default();
            let margins = self.margins.map(|edge| *edge + inset);
            let (mut origin, side) = spot(trigger, size, viewport, margins);
            let gliding = tooltips.glide.and_then(|glide| {
                glide.at(
                    Bounds::new(origin, size),
                    side,
                    self.animate,
                    Instant::now(),
                )
            });
            match gliding {
                Some(at) => {
                    origin = contain(at, size, viewport, margins);
                    window.request_animation_frame();
                }
                None => tooltips.glide = None,
            }
            // Whole device pixels keep the caption crisp while it moves.
            let scale = window.scale_factor();
            let snap = |value: Pixels| px((value.as_f32() * scale).round() / scale);
            let origin = point(snap(origin.x), snap(origin.y));
            tooltips.tooltip = Some(Bounds::new(origin, size));
            tooltips.side = side;
            origin
        };
        window.with_element_offset(origin - bounds.origin, |window| {
            self.child.prepaint(window, cx)
        });
        true
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _child: &mut Self::RequestLayoutState,
        placed: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *placed {
            self.child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use gpui::{Bounds, Edges, Pixels, Point, point, px, size};

    use super::{
        ENTRY, Glide, Input, KEYBOARD_DELAY, LINGER, POINTER_DELAY, Place, Side, TRAVEL, Timer,
        Timing, WARM, spot,
    };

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
    fn after_one_hint_opens_the_next_opens_at_once_until_hints_go_cold() {
        let mut timing = Timing::default();
        assert_eq!(timing.hover(1, true, false), timer(1, POINTER_DELAY));
        timing.elapsed(1);
        assert_eq!(timing.shown(), Some((&1, Input::Pointer)));
        assert!(!timing.instant());

        // Moving straight onto an adjacent control takes over at once.
        assert_eq!(timing.hover(2, true, false), None);
        assert_eq!(timing.shown(), Some((&2, Input::Pointer)));
        assert!(timing.instant());

        // Heading for a neighbor keeps the hint up for a bounded moment, so
        // the neighbor takes it over rather than opening a new one.
        assert_eq!(timing.pointer(Place::Nearby), timer(2, LINGER));
        assert_eq!(timing.shown(), Some((&2, Input::Pointer)));
        assert_eq!(timing.hover(3, true, false), None);
        assert_eq!(timing.shown(), Some((&3, Input::Pointer)));

        // Returning to its own trigger keeps it past that bound.
        assert_eq!(timing.pointer(Place::Nearby), timer(3, LINGER));
        assert_eq!(timing.pointer(Place::Over), None);
        assert_eq!(timing.elapsed(3), None);
        assert_eq!(timing.shown(), Some((&3, Input::Pointer)));

        // Left near its trigger, it closes once the bound passes, and the
        // next hint still opens at once.
        assert_eq!(timing.pointer(Place::Nearby), timer(4, LINGER));
        assert_eq!(timing.elapsed(4), timer(5, WARM));
        assert_eq!(timing.shown(), None);
        assert_eq!(timing.hover(4, true, false), None);
        assert_eq!(timing.shown(), Some((&4, Input::Pointer)));

        // Leaving for elsewhere closes it at once, but warm as well.
        assert_eq!(timing.pointer(Place::Away), timer(6, WARM));
        assert_eq!(timing.shown(), None);
        // A stale cool-down does nothing; the current one ends the run.
        assert_eq!(timing.elapsed(5), None);
        assert_eq!(timing.elapsed(6), None);
        assert_eq!(timing.hover(5, true, false), timer(7, POINTER_DELAY));
        assert_eq!(timing.shown(), None);
        timing.elapsed(7);
        assert!(!timing.instant());

        // An explicit dismissal is no natural close: the next hint waits.
        timing.dismiss();
        assert_eq!(timing.hover(6, true, false), timer(8, POINTER_DELAY));
        assert_eq!(timing.shown(), None);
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
        assert_eq!(timing.elapsed(3), timer(4, WARM));
        assert_eq!(timing.shown(), None);

        timing.hover(1, true, false);
        assert_eq!(timing.shown(), Some((&1, Input::Pointer)));
        assert_eq!(timing.pointer(Place::Away), timer(5, WARM));
        assert_eq!(timing.shown(), None);
        // A keyboard tooltip ignores the pointer.
        timing.focus(2, true, true);
        timing.elapsed(6);
        assert_eq!(timing.pointer(Place::Away), None);
        assert_eq!(timing.shown(), Some((&2, Input::Keyboard)));
    }

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    /// A 400 by 300 window whose title bar takes the top 32 pixels, beyond
    /// which a tooltip keeps 8 pixels from every edge.
    const VIEWPORT: (f32, f32) = (400., 300.);

    fn margins() -> Edges<Pixels> {
        Edges {
            top: px(40.),
            ..Edges::all(px(8.))
        }
    }

    fn placed(trigger: Bounds<Pixels>, width: f32, height: f32) -> (Bounds<Pixels>, Side) {
        let tip = size(px(width), px(height));
        let (origin, side) = spot(
            trigger,
            tip,
            size(px(VIEWPORT.0), px(VIEWPORT.1)),
            margins(),
        );
        (Bounds::new(origin, tip), side)
    }

    fn inside_margins(tip: Bounds<Pixels>) -> bool {
        tip.left() >= px(8.)
            && tip.top() >= px(40.)
            && tip.right() <= px(VIEWPORT.0 - 8.)
            && tip.bottom() <= px(VIEWPORT.1 - 8.)
    }

    #[test]
    fn tooltips_sit_beside_their_trigger_inside_the_margins_and_flip_only_for_room() {
        // Room below: it opens below, clear of the trigger.
        let trigger = bounds(180., 100., 24., 24.);
        let (tip, side) = placed(trigger, 80., 20.);
        assert_eq!(side, Side::Below);
        assert!(
            tip.top() >= trigger.bottom() && inside_margins(tip),
            "{tip:?}"
        );

        // Fitting inside the window below but not inside its margin, it
        // flips above.
        let trigger = bounds(180., 246., 24., 24.);
        let (tip, side) = placed(trigger, 80., 20.);
        assert_eq!(side, Side::Above);
        assert!(
            tip.bottom() <= trigger.top() && inside_margins(tip),
            "{tip:?}"
        );

        // Against a side edge it moves along the edge, still below.
        let trigger = bounds(0., 100., 24., 24.);
        let (tip, side) = placed(trigger, 120., 20.);
        assert_eq!(side, Side::Below);
        assert!(
            tip.top() >= trigger.bottom() && inside_margins(tip),
            "{tip:?}"
        );

        // When neither side has room, room under the title bar does not
        // count: without it, above would be the roomier side here.
        let trigger = bounds(180., 150., 24., 24.);
        let (tip, side) = placed(trigger, 80., 140.);
        assert_eq!(side, Side::Below);
        assert!(inside_margins(tip), "{tip:?}");

        // With room on neither side it takes the roomier one and stays in
        // the window.
        let trigger = bounds(180., 200., 24., 24.);
        let (tip, side) = placed(trigger, 80., 200.);
        assert_eq!(side, Side::Above);
        assert!(inside_margins(tip), "{tip:?}");
    }

    #[test]
    fn a_hint_that_takes_over_glides_from_the_last_one_and_settles_in_its_place() {
        let start = Instant::now();
        let from = bounds(10., 50., 60., 20.);
        let to = bounds(200., 50., 100., 20.);
        let glide = Glide {
            from,
            side: Side::Below,
            start,
        };
        let center = |at: Point<Pixels>| at.x + to.size.width / 2.;

        // It starts where the last hint was, centered as that one was.
        let at = glide.at(to, Side::Below, true, start).expect("gliding");
        assert_eq!((center(at), at.y), (from.center().x, from.top()));
        // Partway, it is between the two, moving the right way.
        let at = glide
            .at(to, Side::Below, true, start + ENTRY / 2)
            .expect("gliding");
        assert!(center(at) > from.center().x && center(at) < to.center().x);
        // Then it settles in its own place and stops asking for frames.
        assert_eq!(glide.at(to, Side::Below, true, start + ENTRY), None);

        // Above its trigger, the edge facing the trigger is what travels.
        let above = Glide {
            side: Side::Above,
            ..glide
        };
        let tall = bounds(200., 10., 100., 40.);
        let at = above.at(tall, Side::Above, true, start).expect("gliding");
        assert_eq!(at.y + tall.size.height, from.bottom());

        // Changing sides would sweep across the trigger, and with motion off
        // nothing moves: both appear in place.
        assert_eq!(glide.at(to, Side::Above, true, start), None);
        assert_eq!(glide.at(to, Side::Below, false, start), None);
    }
}
