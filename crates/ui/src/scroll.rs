//! Vertical scroll regions and their shared scrollbar (INT-018, INT-019,
//! LAY-013), and keeping keyboard focus in view (A11Y-003).
//!
//! A region reserves a stable gutter at its right edge whether or not its
//! content overflows, so content never moves when scrollability changes. A
//! popup's list reserves none: its rows span the list and the scrollbar is
//! drawn over their right edge, where the list's inset keeps it clear of
//! their content. The scrollbar shows a thumb proportional to the visible
//! part of the actual content: dragging it follows the pointer, a press on the
//! track pages toward the pointer, and neither moves focus nor reaches the
//! content beneath. Wheel and touchpad input move the region under the
//! pointer with smooth, accelerated wheel movement and direct pixel input.
//! Input passes to the containing region only at the scroll boundary. Arrow keys,
//! Page Up, Page Down, Home and End scroll the region holding focus unless
//! the focused control uses them.
//!
//! Library and Reader views reuse the region for panels and lists; the
//! publication's own continuous document keeps its geometry in `renderer`
//! and its gestures in `views` (RF-019).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AccessibleAction, Bounds, Div, FocusHandle, Hitbox, HitboxBehavior, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    ScrollDelta, ScrollEvent, ScrollHandle, Stateful, StatefulInteractiveElement, Styled, Window,
    canvas, fill, point, px, size,
};

use crate::{FocusModality, Theme, layout::reference, text_input::text_entry_focused};

pub(crate) use crate::layout::SCROLL_GUTTER as GUTTER;

/// Inset at both ends of the thumb, also used to keep overlay thumbs
/// clear of the edges of their content.
const THUMB_INSET: gpui::Rems = reference(3.);
/// The shortest thumb, so a long document keeps a usable target.
const MIN_THUMB: gpui::Rems = reference(40.);
/// Space kept around a control scrolled into view, so its outside focus
/// indicator, drawn up to 4 pixels beyond the control or a field's frame,
/// is not clipped.
const REVEAL_MARGIN: Pixels = px(6.);

/// The scroll position and scrollbar state of one region. Its owner keeps it
/// for as long as the region is drawn.
#[derive(Clone, Default)]
pub struct Scroll {
    pub(crate) handle: ScrollHandle,
    bar: Rc<Bar>,
}

#[derive(Default)]
struct Bar {
    /// While the thumb is dragged: where it was grabbed, from its top.
    grab: Cell<Option<Pixels>>,
    hovered: Cell<bool>,
    /// The region's line height when it was last drawn. Input arrives
    /// outside drawing, where the region's text style is not in effect.
    line: Cell<Pixels>,
    motion: Cell<Option<WheelMotion>>,
    frame_pending: Cell<bool>,
    /// Last presented position, synchronized after native layout and explicit jumps.
    shown: Cell<Pixels>,
    owner: Cell<Option<gpui::EntityId>>,
}

/// A single accumulated wheel destination. Pixel input, scrollbar drags and
/// programmatic navigation bypass this motion.
#[derive(Clone, Copy)]
struct WheelMotion {
    target: Pixels,
    updated: Instant,
    shown: Pixels,
}

impl WheelMotion {
    fn target(current: Pixels, pending: Option<Self>, delta: Pixels, max: Pixels) -> Pixels {
        let base = pending
            .filter(|motion| (motion.target - current > Pixels::ZERO) == (delta > Pixels::ZERO))
            .map_or(current, |motion| motion.target);
        (base + delta).clamp(-max, Pixels::ZERO)
    }

    fn retarget(
        current: Pixels,
        pending: Option<Self>,
        delta: Pixels,
        max: Pixels,
        now: Instant,
    ) -> Option<Self> {
        let pending = pending.filter(|motion| motion.shown == current);
        let target = Self::target(current, pending, delta, max);
        (target != current).then(|| Self {
            target,
            shown: current,
            updated: pending.map_or(now, |motion| motion.updated),
        })
    }

    fn step(self, current: Pixels, now: Instant) -> Pixels {
        let elapsed = now
            .saturating_duration_since(self.updated)
            .min(Duration::from_millis(64))
            .as_secs_f32();
        let remaining = self.target - current;
        // Like Sonora’s shared glide, approach the destination using elapsed
        // time rather than a fixed distance per frame. Limit catch-up after
        // a missed frame so the viewport does not lurch toward the target. End exactly at
        // the destination rather than scheduling subpixel tail frames.
        let ease = 1. - (1.0_f32 - 0.12).powf(elapsed * 180.);
        let next = current + remaining * ease;
        if (self.target - next).abs() <= px(0.5) || (elapsed > 0. && next == current) {
            self.target
        } else {
            next
        }
    }
}

impl Scroll {
    /// Identifies this region among those containing a control.
    fn key(&self) -> usize {
        Rc::as_ptr(&self.bar) as usize
    }

    /// Moves the content to `y`, a non-positive offset, within its extent.
    /// Returns whether it moved.
    fn move_to(&self, y: Pixels) -> bool {
        self.bar.motion.set(None);
        self.set_position(y)
    }

    fn set_position(&self, y: Pixels) -> bool {
        let offset = self.handle.offset();
        let y = y.clamp(-self.handle.max_offset().y, Pixels::ZERO);
        self.bar.shown.set(y);
        if y == offset.y {
            return false;
        }
        self.handle.set_offset(point(offset.x, y));
        true
    }

    // Input changes the destination; display callbacks advance the position.
    // Re-arm directly rather than relying on the region being painted again.
    fn schedule_frame(&self, owner: gpui::EntityId, window: &Window) {
        if self.bar.frame_pending.replace(true) {
            return;
        }
        let bar = Rc::downgrade(&self.bar);
        let handle = self.handle.clone();
        window.on_next_frame(move |window, cx| {
            let Some(bar) = bar.upgrade() else { return };
            let scroll = Self { handle, bar };
            scroll.bar.frame_pending.set(false);
            let Some(mut motion) = scroll.bar.motion.get() else {
                return;
            };
            let current = scroll.handle.offset().y;
            if current != motion.shown {
                scroll.bar.motion.set(None);
                return;
            }
            let now = cx.background_executor().now();
            motion.target = motion
                .target
                .clamp(-scroll.handle.max_offset().y, Pixels::ZERO);
            let next = if !cx.reduce_motion() {
                motion.step(current, now)
            } else {
                motion.target
            };
            motion.updated = now;
            motion.shown = next;
            scroll
                .bar
                .motion
                .set((next != motion.target).then_some(motion));
            if scroll.set_position(next) {
                cx.notify(owner);
            }
            if scroll.bar.motion.get().is_some() {
                scroll.schedule_frame(owner, window);
            }
        });
    }

    fn move_by(&self, delta: Pixels) -> bool {
        self.move_to(self.handle.offset().y + delta)
    }

    /// How far the content is scrolled below its top.
    pub fn offset(&self) -> Pixels {
        -self.handle.offset().y
    }

    /// Destination of the current wheel glide, or the current position.
    pub fn destination(&self) -> Pixels {
        -self
            .bar
            .motion
            .get()
            .map_or(self.handle.offset().y, |motion| motion.target)
    }

    /// The region's bounds, scrollbar included, when it was last laid out;
    /// empty before its first layout.
    pub fn viewport(&self) -> Bounds<Pixels> {
        self.handle.bounds()
    }

    /// Scrolls the content to `offset` below its top. Layout keeps it within
    /// the content's extent, so a caller that changes the content in the same
    /// frame can anchor to the new geometry.
    pub fn scroll_to(&self, offset: Pixels) {
        self.bar.motion.set(None);
        let current = self.handle.offset();
        let y = -offset.max(Pixels::ZERO);
        self.bar.shown.set(y);
        self.handle.set_offset(point(current.x, y));
    }
}

/// Makes `element` a vertical scroll region showing `content`, with the
/// shared scrollbar at its right edge. The region needs a bounded height
/// from its container, and draws no border of its own: the scrollbar fills
/// the right edge of its bounds.
pub fn scroll_area(
    element: Stateful<Div>,
    scroll: &Scroll,
    theme: &Theme,
    modality: &FocusModality,
    content: impl IntoElement,
) -> Stateful<Div> {
    let keys = scroll.clone();
    let region = scrollable(element, scroll, theme, modality, Placement::Gutter, content);
    region.on_key_down(move |event, window, cx| {
        if text_entry_focused(window) {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let page = page(&keys);
        let moved = match event.keystroke.key.as_str() {
            _ if modifiers.alt || modifiers.shift || modifiers.platform => return,
            "home" => keys.move_to(Pixels::ZERO),
            "end" => keys.move_to(-keys.handle.max_offset().y),
            _ if modifiers.control => return,
            "up" => keys.move_by(keys.bar.line.get()),
            "down" => keys.move_by(-keys.bar.line.get()),
            "pageup" => keys.move_by(page),
            "pagedown" => keys.move_by(-page),
            _ => return,
        };
        if moved {
            cx.stop_propagation();
            window.refresh();
        }
    })
}

/// A scroll region whose keys belong to the list it shows, such as a popup
/// whose arrow keys move between its items: moving focus shows the item, so
/// the region itself takes no keys. Its scrollbar overlays the list's edge.
pub(crate) fn region(
    element: Stateful<Div>,
    scroll: &Scroll,
    theme: &Theme,
    modality: &FocusModality,
    content: impl IntoElement,
) -> Stateful<Div> {
    scrollable(
        element,
        scroll,
        theme,
        modality,
        Placement::Overlay,
        content,
    )
}

/// Where a region draws its scrollbar.
#[derive(Clone, Copy, PartialEq)]
enum Placement {
    /// In a gutter beside the content.
    Gutter,
    /// Over the content's right edge.
    Overlay,
}

fn scrollable(
    element: Stateful<Div>,
    scroll: &Scroll,
    theme: &Theme,
    modality: &FocusModality,
    placement: Placement,
    content: impl IntoElement,
) -> Stateful<Div> {
    let c = &theme.colors;
    let rest = c.line;
    // The thumb under the pointer or dragged: under a contrast theme the
    // highlight color, as for other active controls.
    let active = if c.contrast { c.selected } else { c.box_line };
    let enter = (scroll.clone(), modality.reveals());
    let wheel = scroll.clone();
    let sync = scroll.clone();
    let leave = (scroll.clone(), modality.reveals());
    let measured = scroll.clone();
    let painted = scroll.clone();
    element
        .overflow_y_scroll()
        .track_scroll(&scroll.handle)
        // Horizontal wheel input would otherwise move the content vertically.
        .restrict_scroll_to_axis()
        // GPUI applies its native scroll listener before this bubble listener.
        // As in Apollo and Sonora, replace that provisional position with a
        // frame-clocked glide for discrete wheel input only.
        .on_scroll(move |event, window, cx| scroll_wheel(&wheel, event, window, cx))
        .scrollbar_width(match placement {
            Placement::Gutter => GUTTER,
            Placement::Overlay => gpui::rems(0.),
        })
        .child(
            canvas(
                move |_, _, _| {
                    let (scroll, reveals) = &enter;
                    reveals.borrow_mut().open.push(scroll.key());
                },
                move |_, _, window, _| sync_wheel(&sync, window),
            )
            .absolute()
            .size_0(),
        )
        .child(content)
        .child(
            canvas(
                move |_, window, cx| {
                    let (scroll, reveals) = &leave;
                    let mut reveals = reveals.borrow_mut();
                    reveals.open.pop();
                    let Some((target, containing)) = &mut reveals.target else {
                        return;
                    };
                    if !containing.contains(&scroll.key()) {
                        return;
                    }
                    let before = scroll.handle.offset().y;
                    let distance = reveal(scroll.handle.bounds(), *target);
                    if distance != Pixels::ZERO && scroll.move_by(distance) {
                        // Regions that contain this one show it where it
                        // will be drawn next.
                        target.origin.y += scroll.handle.offset().y - before;
                        window.defer(cx, |window, _| window.refresh());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
        // The scrollbar follows the content, so it is drawn over an
        // overlaid list and its press listener runs before the rows'. Its
        // hitbox blocks nothing: the window root observes every press.
        .child(
            canvas(
                move |_, window, _| {
                    let scroll = &measured;
                    let viewport = scroll.handle.bounds();
                    let width = GUTTER.to_pixels(window.rem_size());
                    let bar = Bounds::new(
                        point(viewport.right() - width, viewport.top()),
                        size(width, viewport.size.height),
                    );
                    // An overlaid scrollbar with nothing to scroll leaves the
                    // rows beneath it their presses.
                    let shown =
                        placement == Placement::Gutter || scroll.handle.max_offset().y >= OVERFLOW;
                    shown.then(|| (window.insert_hitbox(bar, HitboxBehavior::Normal), bar))
                },
                move |_, shown, window, _| {
                    if let Some((hitbox, bar)) = shown {
                        paint(&painted, hitbox, bar, [rest, active], placement, window);
                    }
                },
            )
            .absolute()
            .size_0(),
        )
}

/// The distance one page moves: the region's height less one line, so the
/// line at the edge stays in view.
fn page(scroll: &Scroll) -> Pixels {
    let line = scroll.bar.line.get();
    (scroll.handle.bounds().size.height - line).max(line)
}

/// Lines per notch that mean Windows scrolls one page per notch. GPUI
/// multiplies the notch by `WHEEL_PAGESCROLL` (`u32::MAX`) as the line count;
/// the most Windows otherwise allows is 100 lines per notch.
const PAGE_PER_NOTCH: f32 = u32::MAX as f32;

/// The distance a wheel or touchpad event moves the content: pixels as the
/// platform reports them, wheel lines at a comfortable logical-pixel stride, or pages when
/// Windows is set to scroll one screen at a time.
fn wheel_distance(delta: ScrollDelta, line: Pixels, page: Pixels) -> Pixels {
    match delta {
        ScrollDelta::Pixels(delta) => delta.y,
        ScrollDelta::Lines(delta) if delta.y.abs() >= 1e6 => page * (delta.y / PAGE_PER_NOTCH),
        ScrollDelta::Lines(delta) => (line * 3.).max(px(72.)) * delta.y,
    }
}

/// The least overflow that counts as something to scroll. Rounding layout to
/// device pixels can leave content about a pixel taller than a region that
/// fits it, which must not show a scrollbar.
const OVERFLOW: Pixels = px(2.);

/// Where the thumb is drawn along a track of `track` length, as its top and
/// length, or none when nothing overflows.
fn thumb(track: Pixels, max: Pixels, offset: Pixels, min: Pixels) -> Option<(Pixels, Pixels)> {
    if max < OVERFLOW || track <= Pixels::ZERO {
        return None;
    }
    let length = (track * (track / (track + max))).max(min).min(track);
    let travel = track - length;
    Some((travel * (-offset / max).clamp(0., 1.), length))
}

/// The offset that puts the thumb's top at `top` along the track.
fn offset_at(top: Pixels, track: Pixels, length: Pixels, max: Pixels) -> Pixels {
    let travel = track - length;
    if travel <= Pixels::ZERO {
        return Pixels::ZERO;
    }
    -max * (top / travel).clamp(0., 1.)
}

/// How far to move content so `target` lies inside `viewport`, preferring
/// its top when it is taller than the viewport.
fn reveal(viewport: Bounds<Pixels>, target: Bounds<Pixels>) -> Pixels {
    let target = target.dilate(REVEAL_MARGIN);
    if target.top() < viewport.top() || target.size.height > viewport.size.height {
        viewport.top() - target.top()
    } else if target.bottom() > viewport.bottom() {
        viewport.bottom() - target.bottom()
    } else {
        Pixels::ZERO
    }
}

/// Synchronize after layout, like Apollo's native scroll surface. A native
/// clamp or focus reveal takes precedence over an outstanding wheel target.
fn sync_wheel(scroll: &Scroll, window: &mut Window) {
    scroll.bar.line.set(window.line_height());
    scroll.bar.owner.set(Some(window.current_view()));
    let position = scroll.handle.offset().y;
    if scroll.bar.shown.replace(position) != position {
        scroll.bar.motion.set(None);
    }
}

/// The native scroll listener has already applied the event. Retain precise
/// platform movement, but turn wheel lines into an accumulated destination
/// before the next frame can paint the provisional offset.
fn scroll_wheel(scroll: &Scroll, event: &ScrollEvent, window: &mut Window, cx: &mut gpui::App) {
    let Some(owner) = scroll.bar.owner.get() else {
        return;
    };
    let before = scroll.bar.shown.get();
    let landed = scroll.handle.offset().y;
    let native_delta = landed - before;
    let max = scroll.handle.max_offset().y;
    if event.delta.precise() {
        // Respect native axis filtering and touchpad momentum. Cancel any
        // outstanding wheel glide, including a zero-delta gesture start.
        scroll.bar.motion.set(None);
        let position = landed.clamp(-max, Pixels::ZERO);
        scroll.set_position(position);
        if position != before {
            cx.stop_propagation();
            cx.notify(owner);
        }
        return;
    }
    if native_delta == Pixels::ZERO {
        return;
    }
    let distance = wheel_distance(event.delta, scroll.bar.line.get(), page(scroll));
    scroll.set_position(before);
    if distance == Pixels::ZERO {
        return;
    }
    if cx.reduce_motion() {
        if scroll.move_by(distance) {
            cx.stop_propagation();
            cx.notify(owner);
        }
        return;
    }
    let current = scroll.handle.offset().y;
    let pending = scroll.bar.motion.get();
    let motion = WheelMotion::retarget(
        current,
        pending,
        distance,
        max,
        cx.background_executor().now(),
    );
    scroll.bar.motion.set(motion);
    if motion.is_some() {
        scroll.schedule_frame(owner, window);
        cx.stop_propagation();
    } else if pending.is_some_and(|motion| motion.shown == current) {
        // An opposing notch may cancel a glide exactly at its current position.
        cx.stop_propagation();
    }
}

/// Paints the scrollbar in `bar` and listens for the presses and drags on
/// it.
fn paint(
    scroll: &Scroll,
    bar_hitbox: Hitbox,
    bar: Bounds<Pixels>,
    [rest, active]: [gpui::Hsla; 2],
    placement: Placement,
    window: &mut Window,
) {
    let owner = window.current_view();
    let rem = window.rem_size();
    let inset = THUMB_INSET.to_pixels(rem);
    let min = MIN_THUMB.to_pixels(rem);
    let track = bar.size.height;
    let max = scroll.handle.max_offset().y;
    let geometry = thumb(track, max, scroll.handle.offset().y, min);
    let dragging = scroll.bar.grab.get().is_some();
    if let Some((top, length)) = geometry {
        let width = bar.size.width - inset * 2.;
        let right = match placement {
            Placement::Gutter => bar.right(),
            Placement::Overlay => bar.right() - inset,
        };
        let drawn = Bounds::new(
            point(right - width, bar.top() + top + inset),
            size(width, (length - inset * 2.).max(px(1.))),
        );
        let color = if dragging || scroll.bar.hovered.get() {
            active
        } else {
            rest
        };
        window.paint_quad(fill(drawn, color).corner_radii(drawn.size.width / 2.));
    }

    let pressed = scroll.clone();
    let hitbox = bar_hitbox.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        // Every press starts without a drag, even when a drag ended where
        // the window could not see it, or its region stopped being drawn.
        if phase.capture() {
            pressed.bar.grab.set(None);
            return;
        }
        if event.button != MouseButton::Left || !hitbox.is_hovered(window) {
            return;
        }
        // The press belongs to the scrollbar alone: no focus change, text
        // selection or activation beneath it.
        cx.stop_propagation();
        window.prevent_default();
        pressed.bar.motion.set(None);
        let Some((top, length)) = geometry else {
            return;
        };
        let at = event.position.y - bar.top();
        if at < top {
            pressed.move_by(page(&pressed));
        } else if at >= top + length {
            pressed.move_by(-page(&pressed));
        } else if length < track {
            pressed.bar.grab.set(Some(at - top));
        }
        cx.notify(owner);
    });

    let moved = scroll.clone();
    let hover = bar_hitbox;
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        let Some(grab) = moved.bar.grab.get() else {
            let y = event.position.y - bar.top();
            let hovered = hover.is_hovered(window)
                && geometry.is_some_and(|(top, length)| (top..top + length).contains(&y));
            if phase.bubble() && moved.bar.hovered.replace(hovered) != hovered {
                cx.notify(owner);
            }
            return;
        };
        if !phase.capture() {
            return;
        }
        // While dragging, the pointer moves only the thumb.
        cx.stop_propagation();
        if event.pressed_button != Some(MouseButton::Left) {
            // The release happened where the window could not see it.
            moved.bar.grab.set(None);
            cx.notify(owner);
            return;
        }
        if let Some((_, length)) = geometry {
            let top = event.position.y - bar.top() - grab;
            moved.move_to(offset_at(top, track, length, max));
        }
        cx.notify(owner);
    });

    let released = scroll.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
        if phase.capture()
            && event.button == MouseButton::Left
            && released.bar.grab.take().is_some()
        {
            cx.stop_propagation();
            cx.notify(owner);
        }
    });
}

/// The scroll regions being drawn and the control each frame must show:
/// one owner per window, held by its [`FocusModality`].
#[derive(Default)]
pub(crate) struct Reveals {
    /// The regions whose content is being drawn, innermost last.
    open: Vec<usize>,
    /// The control focused in the previous frame and in this one.
    previous: Option<FocusHandle>,
    current: Option<FocusHandle>,
    /// A control to show whatever moved focus, as asked during the previous
    /// frame's input, and the one this frame shows.
    requested: Option<FocusHandle>,
    asked: Option<FocusHandle>,
    /// What this frame shows, and the regions that contain it.
    target: Option<(Bounds<Pixels>, Vec<usize>)>,
}

impl Reveals {
    /// Shows the control `focus` tracks in the next frame, such as an
    /// item focused when its popup opens, or one assistive technology asks
    /// to show.
    pub(crate) fn request(&mut self, focus: &FocusHandle) {
        self.requested = Some(focus.clone());
    }

    /// Starts a frame.
    pub(crate) fn frame(&mut self) {
        self.previous = self.current.take();
        self.asked = self.requested.take();
        self.open.clear();
        self.target = None;
    }
}

/// Keeps the control focused by `focus` in view when keyboard navigation or
/// assistive technology moves focus to it, or when asked to show it, by
/// scrolling each region that contains it (A11Y-003, LAY-014).
/// A pointer press, which focuses a control the user can already see, and
/// focus that stays put while the user scrolls away move nothing.
pub(crate) fn revealable(
    element: Stateful<Div>,
    focus: &FocusHandle,
    modality: &FocusModality,
) -> Stateful<Div> {
    let reveals = modality.reveals();
    let keyboard = modality.clone();
    let handle = focus.clone();
    let request = modality.reveals();
    let requested = focus.clone();
    element
        .child(
            canvas(
                move |bounds, window, _| {
                    let mut reveals = reveals.borrow_mut();
                    let focused = handle.is_focused(window);
                    let arrived = focused
                        && keyboard.keyboard()
                        && reveals.previous.as_ref() != Some(&handle);
                    if focused {
                        reveals.current = Some(handle.clone());
                    }
                    let asked = reveals.asked.as_ref() == Some(&handle);
                    if arrived || asked {
                        reveals.target = Some((bounds, reveals.open.clone()));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .on_a11y_action(
            AccessibleAction::ScrollIntoView,
            modality.guard(focus, move |_, window, _| {
                request.borrow_mut().request(&requested);
                window.refresh();
            }),
        )
}

pub(crate) type Owner = Rc<RefCell<Reveals>>;

#[cfg(test)]
mod tests {
    use gpui::{Bounds, point, px, size};

    use super::*;

    #[test]
    fn the_thumb_is_proportional_and_reaches_both_ends() {
        // A 100-pixel region showing a third of its content.
        let (top, length) = thumb(px(100.), px(200.), px(0.), px(10.)).unwrap();
        assert_eq!(top, px(0.));
        assert!((length - px(100. / 3.)).abs() < px(0.01));
        let (top, length) = thumb(px(100.), px(200.), px(-200.), px(10.)).unwrap();
        assert!((top + length - px(100.)).abs() < px(0.01));
        // A long document keeps a usable thumb.
        assert_eq!(
            thumb(px(100.), px(100_000.), px(0.), px(40.)).unwrap().1,
            px(40.)
        );
        // Nothing overflows: no thumb.
        assert_eq!(thumb(px(100.), px(0.), px(0.), px(40.)), None);
    }

    #[test]
    fn dragging_the_thumb_past_either_end_reaches_that_end() {
        let (track, length, max) = (px(100.), px(40.), px(500.));
        assert_eq!(offset_at(px(-30.), track, length, max), px(0.));
        assert_eq!(offset_at(px(60.), track, length, max), px(-500.));
        assert_eq!(offset_at(px(90.), track, length, max), px(-500.));
        assert_eq!(offset_at(px(30.), track, length, max), px(-250.));
    }

    #[test]
    fn wheel_accelerates_lines_but_preserves_pixels_and_pages() {
        let (line, page) = (px(20.), px(380.));
        // Wheel input must move farther than the equivalent text lines,
        // without prescribing the acceleration multiplier.
        let notch = wheel_distance(ScrollDelta::Lines(point(0., -3.)), line, page);
        assert!(notch < -line * 3.);
        let partial = wheel_distance(ScrollDelta::Lines(point(0., -1.)), line, page);
        assert!(partial < Pixels::ZERO && partial > notch);
        assert_eq!(
            wheel_distance(ScrollDelta::Pixels(point(px(0.), px(7.5))), line, page),
            px(7.5)
        );
        // One screen per notch, and a high-resolution wheel's partial notch.
        assert_eq!(
            wheel_distance(ScrollDelta::Lines(point(0., -PAGE_PER_NOTCH)), line, page),
            px(-380.)
        );
        assert_eq!(
            wheel_distance(
                ScrollDelta::Lines(point(0., PAGE_PER_NOTCH / 4.)),
                line,
                page
            ),
            px(95.)
        );
    }

    #[test]
    fn repeated_wheel_input_accumulates_and_reversal_respects_the_bounds() {
        let now = Instant::now();
        let start = px(-100.);
        let max = px(500.);
        let first = WheelMotion::retarget(start, None, px(-120.), max, now).unwrap();
        let second = WheelMotion::retarget(start, Some(first), px(-120.), max, now).unwrap();
        assert_eq!(second.target, px(-340.));
        let current = first.step(start, now + Duration::from_millis(16));
        let reversed = WheelMotion::retarget(
            current,
            Some(WheelMotion {
                shown: current,
                ..second
            }),
            px(20.),
            max,
            now + Duration::from_millis(16),
        )
        .unwrap();
        assert!(reversed.target > current);
        assert_eq!(
            WheelMotion::retarget(current, None, px(-1000.), max, now)
                .unwrap()
                .target,
            -max
        );
        assert_eq!(
            WheelMotion::retarget(current, None, px(1000.), max, now)
                .unwrap()
                .target,
            Pixels::ZERO
        );
    }

    #[test]
    fn wheel_bursts_do_not_defer_motion_and_external_placement_wins() {
        let now = Instant::now();
        let start = px(-100.);
        let max = px(1000.);
        let first = WheelMotion::retarget(start, None, px(-120.), max, now).unwrap();
        let after_input = now + Duration::from_millis(8);
        let second =
            WheelMotion::retarget(start, Some(first), px(-120.), max, after_input).unwrap();
        // Even if another input arrives at the frame boundary, elapsed time
        // still produces movement; a burst cannot postpone the first frame.
        assert!(second.step(start, after_input) < start);

        let placed = px(-800.);
        let next = WheelMotion::retarget(placed, Some(second), px(100.), max, after_input).unwrap();
        assert_eq!(next.target, px(-700.));
    }

    #[test]
    fn wheel_motion_advances_without_overshoot_and_settles_at_the_destination() {
        let now = Instant::now();
        let start = px(-42.);
        let goal = px(-162.);
        let motion = WheelMotion::retarget(start, None, px(-120.), px(500.), now).unwrap();
        // A faster and a slower display must both advance, not overshoot,
        // and settle at the same destination. No fixed frame-count or curve.
        for frame_interval in [8, 17] {
            let mut motion = motion;
            let mut current = start;
            let mut at = now;
            for _ in 0..(2000 / frame_interval) {
                at += Duration::from_millis(frame_interval);
                let next = motion.step(current, at);
                assert!(next <= current && next >= goal);
                if current != goal {
                    assert!(next < current);
                }
                current = next;
                motion.updated = at;
                if current == goal {
                    break;
                }
            }
            assert_eq!(current, goal, "wheel input never settled");
        }
    }

    #[test]
    fn revealing_moves_only_as_far_as_needed() {
        let viewport = Bounds::new(point(px(0.), px(100.)), size(px(200.), px(300.)));
        let at =
            |top: f32, height: f32| Bounds::new(point(px(10.), px(top)), size(px(50.), px(height)));
        assert_eq!(reveal(viewport, at(150., 36.)), px(0.));
        let margin = REVEAL_MARGIN;
        // Below the bottom: up until its indicator clears the bottom edge.
        assert_eq!(reveal(viewport, at(420., 36.)), px(-56.) - margin);
        // Above the top, or taller than the region: its top at the top.
        assert_eq!(reveal(viewport, at(40., 36.)), px(60.) + margin);
        assert_eq!(reveal(viewport, at(300., 400.)), px(-200.) + margin);
    }
}
