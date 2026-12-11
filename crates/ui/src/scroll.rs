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
//! pointer by the distance the platform reports, without a multiplier, and
//! pass to the containing region only when this one cannot move. Arrow keys,
//! Page Up, Page Down, Home and End scroll the region holding focus unless
//! the focused control uses them.
//!
//! Library and Reader views reuse the region for panels and lists; the
//! publication's own continuous document keeps its geometry in `renderer`
//! and its gestures in `views` (RF-019).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{
    AccessibleAction, Bounds, Div, FocusHandle, Hitbox, HitboxBehavior, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    ScrollDelta, ScrollEvent, ScrollHandle, Stateful, StatefulInteractiveElement, Styled, Window,
    canvas, fill, point, px, size,
};

use crate::{FocusModality, Theme, layout::reference, text_input::text_entry_focused};

/// The width of the scrollbar, which a region reserves as a gutter.
pub(crate) const GUTTER: gpui::Rems = reference(10.);
/// The clear space around the drawn thumb inside the scrollbar.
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
}

impl Scroll {
    /// Identifies this region among those containing a control.
    fn key(&self) -> usize {
        Rc::as_ptr(&self.bar) as usize
    }

    /// Moves the content to `y`, a non-positive offset, within its extent.
    /// Returns whether it moved.
    fn move_to(&self, y: Pixels) -> bool {
        let offset = self.handle.offset();
        let y = y.clamp(-self.handle.max_offset().y, Pixels::ZERO);
        if y == offset.y {
            return false;
        }
        self.handle.set_offset(point(offset.x, y));
        true
    }

    fn move_by(&self, delta: Pixels) -> bool {
        self.move_to(self.handle.offset().y + delta)
    }

    /// How far the content is scrolled below its top.
    pub fn offset(&self) -> Pixels {
        -self.handle.offset().y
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
        let current = self.handle.offset();
        self.handle
            .set_offset(point(current.x, -offset.max(Pixels::ZERO)));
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
    let leave = (scroll.clone(), modality.reveals());
    let measured = scroll.clone();
    let painted = (scroll.clone(), modality.clone());
    element
        .overflow_y_scroll()
        .track_scroll(&scroll.handle)
        // Horizontal wheel input would otherwise move the content vertically.
        .restrict_scroll_to_axis()
        .scrollbar_width(match placement {
            Placement::Gutter => GUTTER,
            Placement::Overlay => gpui::rems(0.),
        })
        .child(
            canvas(
                move |_, window, _| {
                    let (scroll, reveals) = &enter;
                    reveals.borrow_mut().open.push(scroll.key());
                    window.insert_hitbox(scroll.handle.bounds(), HitboxBehavior::Normal)
                },
                move |_, region, window, _| listen_for_wheel(&wheel, region, window),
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
                    if scroll.move_by(reveal(scroll.handle.bounds(), *target)) {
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
                    let shown = placement == Placement::Gutter
                        || scroll.handle.max_offset().y > Pixels::ZERO;
                    shown.then(|| (window.insert_hitbox(bar, HitboxBehavior::Normal), bar))
                },
                move |_, shown, window, _| {
                    let (scroll, modality) = &painted;
                    if let Some((hitbox, bar)) = shown {
                        paint(scroll, modality, hitbox, bar, [rest, active], window);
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
/// platform reports them, lines at the region's line height, or pages when
/// Windows is set to scroll one screen at a time.
fn wheel_distance(delta: ScrollDelta, line: Pixels, page: Pixels) -> Pixels {
    match delta {
        ScrollDelta::Pixels(delta) => delta.y,
        ScrollDelta::Lines(delta) if delta.y.abs() >= 1e6 => page * (delta.y / PAGE_PER_NOTCH),
        ScrollDelta::Lines(delta) => line * delta.y,
    }
}

/// Where the thumb is drawn along a track of `track` length, as its top and
/// length, or none when nothing overflows.
fn thumb(track: Pixels, max: Pixels, offset: Pixels, min: Pixels) -> Option<(Pixels, Pixels)> {
    if max <= Pixels::ZERO || track <= Pixels::ZERO {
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

/// Moves the region under the pointer by wheel and touchpad input.
///
/// It listens before the region's content is drawn, so it runs after the
/// listeners of nested regions and before the region's own, which it
/// replaces when it moves the content.
fn listen_for_wheel(scroll: &Scroll, region: Hitbox, window: &mut Window) {
    scroll.bar.line.set(window.line_height());
    let wheel = scroll.clone();
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if !phase.bubble() || !region.should_handle_scroll(window) {
            return;
        }
        let distance = wheel_distance(event.delta, wheel.bar.line.get(), page(&wheel));
        // At its end the region leaves the input to the one containing it.
        if wheel.move_by(distance) {
            cx.stop_propagation();
            window.refresh();
        }
    });
}

/// Paints the scrollbar in `bar` and listens for the presses and drags on
/// it.
fn paint(
    scroll: &Scroll,
    modality: &FocusModality,
    bar_hitbox: Hitbox,
    bar: Bounds<Pixels>,
    [rest, active]: [gpui::Hsla; 2],
    window: &mut Window,
) {
    let rem = window.rem_size();
    let inset = THUMB_INSET.to_pixels(rem);
    let min = MIN_THUMB.to_pixels(rem);
    let track = bar.size.height;
    let max = scroll.handle.max_offset().y;
    let geometry = thumb(track, max, scroll.handle.offset().y, min);
    let dragging = scroll.bar.grab.get().is_some();
    if let Some((top, length)) = geometry {
        let drawn = Bounds::new(
            point(bar.left() + inset, bar.top() + top + inset),
            size(
                bar.size.width - inset * 2.,
                (length - inset * 2.).max(px(1.)),
            ),
        );
        let color = if dragging || scroll.bar.hovered.get() {
            active
        } else {
            rest
        };
        window.paint_quad(fill(drawn, color).corner_radii(drawn.size.width / 2.));
    }

    let pressed = scroll.clone();
    let modality = modality.clone();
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
        modality.ignore_press(window);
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
        window.refresh();
    });

    let moved = scroll.clone();
    let hover = bar_hitbox;
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        let Some(grab) = moved.bar.grab.get() else {
            let y = event.position.y - bar.top();
            let hovered = hover.is_hovered(window)
                && geometry.is_some_and(|(top, length)| (top..top + length).contains(&y));
            if phase.bubble() && moved.bar.hovered.replace(hovered) != hovered {
                window.refresh();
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
            window.refresh();
            return;
        }
        if let Some((_, length)) = geometry {
            let top = event.position.y - bar.top() - grab;
            moved.move_to(offset_at(top, track, length, max));
        }
        window.refresh();
    });

    let released = scroll.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase.capture()
            && event.button == MouseButton::Left
            && released.bar.grab.take().is_some()
        {
            cx.stop_propagation();
            window.refresh();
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
    fn the_wheel_moves_what_the_platform_reports() {
        let (line, page) = (px(20.), px(380.));
        // Three lines per notch, as Windows sets by default.
        assert_eq!(
            wheel_distance(ScrollDelta::Lines(point(0., -3.)), line, page),
            px(-60.)
        );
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
