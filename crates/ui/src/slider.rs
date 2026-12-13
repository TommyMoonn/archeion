//! A preference slider with its value beside the track (CMP-017, A11Y-009).
//!
//! Reader progress seeking is a distinct control: its value, navigation and
//! readiness depend on the publication (RDR-018).

use std::{cell::Cell, rc::Rc};

use gpui::{
    AccessibleAction, App, AppContext, Bounds, Div, InteractiveElement, MouseButton, ParentElement,
    Pixels, Point, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    accesskit::ActionData, accesskit::Orientation, canvas, div, prelude::FluentBuilder, relative,
};

use crate::{
    Control, FocusModality, Theme, TypeRole, Typography,
    controls::{Base, Ring, base, faded, focus_ring},
    layout::reference,
    tooltip::Hint,
};

/// The values a slider allows: from `min` to `max` in whole steps from `min`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderRange {
    min: f64,
    max: f64,
    step: f64,
}

impl SliderRange {
    /// # Panics
    ///
    /// When the range is empty or the step is not positive: a slider's range
    /// is part of its preference's definition, never user input.
    pub const fn new(min: f64, max: f64, step: f64) -> Self {
        assert!(min < max && step > 0., "a slider needs a range and a step");
        Self { min, max, step }
    }

    /// The allowed value nearest to `value`.
    pub fn snap(self, value: f64) -> f64 {
        // The last whole step, which is `max` only when the range is a whole
        // number of steps.
        let last = ((self.max - self.min) / self.step + 1e-9).floor();
        let steps = ((value.clamp(self.min, self.max) - self.min) / self.step)
            .round()
            .min(last);
        let snapped = self.min + steps * self.step;
        // Drop binary noise such as 1.7000000000000002, so a value compares
        // and formats as its step implies.
        let scale = 10f64.powi(decimals(self.step).max(decimals(self.min)));
        (snapped * scale).round() / scale
    }

    /// Page Up and Page Down move about a tenth of the range in whole steps,
    /// and never less than one step.
    fn large_step(self) -> f64 {
        ((self.max - self.min) / 10. / self.step).round().max(1.) * self.step
    }

    fn fraction(self, value: f64) -> f32 {
        ((value - self.min) / (self.max - self.min)).clamp(0., 1.) as f32
    }
}

/// The decimal places of a value, up to six.
fn decimals(value: f64) -> i32 {
    (0..6)
        .find(|&places| {
            let scaled = value * 10f64.powi(places);
            (scaled - scaled.round()).abs() < 1e-9
        })
        .unwrap_or(6)
}

/// A slider whose name is the control's label and whose value shows beside
/// the track as `value_text`, which also names the value to assistive
/// technology.
///
/// Arrow keys change the value by one step, Page Up and Page Down by a larger
/// step, and Home and End reach the range's ends. Pressing or dragging along
/// the track chooses the nearest allowed value. `change` receives only a
/// value other than the current one; the owner commits it and passes the
/// result back as `value`. A value derived from unresolved data must not be
/// shown at all, so the caller withholds the slider until it is known.
#[allow(clippy::too_many_arguments)]
pub fn slider(
    control: Control,
    value: f64,
    range: SliderRange,
    value_text: SharedString,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    change: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> Div {
    let c = &theme.colors;
    let id = control.id;
    let large = range.large_step();
    let Base {
        element,
        unavailable,
        indicated,
        focus,
        ..
    } = base(
        control,
        Role::Slider,
        true,
        Hint::Reason,
        theme,
        modality,
        window,
        move |node| node.set_numeric_value_jump(large),
    );
    let unavailable = unavailable.is_some();
    let [track, fill, thumb] = match (unavailable, c.contrast) {
        (true, true) => [c.disabled; 3],
        (true, false) => [c.line, c.accent, c.accent].map(faded),
        (false, _) => [c.line, c.accent, c.accent],
    };
    let fraction = range.fraction(value);
    let element = element
        .flex_1()
        .min_w(reference(48.))
        .h(reference(26.))
        .flex()
        .items_center()
        .aria_numeric_value(value)
        .aria_min_numeric_value(range.min)
        .aria_max_numeric_value(range.max)
        .aria_numeric_value_step(range.step)
        .aria_value(value_text.clone())
        .aria_orientation(Orientation::Horizontal)
        .child(
            div()
                .relative()
                .w_full()
                .h(reference(4.))
                .rounded_full()
                .bg(track)
                // The thumb covers the fill's end wherever it stops.
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(fill),
                )
                // The thumb's center travels between its own half-widths
                // from the ends, so the thumb never leaves the track.
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(THUMB_RADIUS)
                        .right(THUMB_RADIUS)
                        .child(
                            div()
                                .absolute()
                                .top(reference(-6.))
                                .left(relative(fraction))
                                .ml(reference(-8.))
                                .size(THUMB_RADIUS * 2.)
                                .rounded_full()
                                .bg(thumb)
                                .when(indicated, |thumb| {
                                    thumb.child(focus_ring(Ring::Outside, c.focus).rounded_full())
                                }),
                        ),
                ),
        );
    let element = if unavailable {
        element
    } else {
        adjustable(element, id, value, range, &focus, modality, change)
    };
    div()
        .flex()
        .items_center()
        .gap(reference(12.))
        .w(reference(240.))
        .max_w_full()
        .child(
            div()
                .flex_none()
                .min_w(reference(36.))
                .text_right()
                .typography(TypeRole::Meta.style(), theme)
                .tabular_figures()
                .text_color(if unavailable && !c.contrast {
                    faded(c.text)
                } else if unavailable {
                    c.disabled
                } else {
                    c.text
                })
                .child(value_text),
        )
        .child(element)
}

const THUMB_RADIUS: gpui::Rems = reference(8.);

/// The drag that began on the slider with this id.
struct SliderDrag(&'static str);

/// Keyboard, pointer and assistive-technology adjustment of an available
/// slider. Every path snaps to the range and reports only a changed value.
fn adjustable(
    element: Stateful<Div>,
    id: &'static str,
    value: f64,
    range: SliderRange,
    focus: &gpui::FocusHandle,
    modality: &FocusModality,
    change: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let owner = modality.clone();
    let change = Rc::new(move |target: f64, window: &mut Window, cx: &mut App| {
        let target = range.snap(target);
        if target != value {
            change(target, window, cx)
        }
    });
    let at = move |position: Point<Pixels>, bounds: Bounds<Pixels>, window: &Window| {
        let thumb = (THUMB_RADIUS * 2.).to_pixels(window.rem_size());
        let travel = (bounds.size.width - thumb).max(Pixels::ZERO);
        let offset = position.x - bounds.origin.x - thumb / 2.;
        let fraction = if travel > Pixels::ZERO {
            (offset / travel).clamp(0., 1.)
        } else {
            0.
        };
        range.min + f64::from(fraction) * (range.max - range.min)
    };
    // Bounds measured during this frame's layout, for the press that starts
    // a drag; a drag reports the bounds itself.
    let measured = Rc::new(Cell::new(Bounds::default()));
    let measure = Rc::clone(&measured);
    let modality = modality.clone();
    let press = Rc::clone(&change);
    let drag = Rc::clone(&change);
    let key = Rc::clone(&change);
    let element = element
        .cursor_pointer()
        .child(
            canvas(move |bounds, _, _| measure.set(bounds), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            press(at(event.position, measured.get(), window), window, cx)
        })
        .on_drag(SliderDrag(id), |_, _, _, cx| cx.new(|_| gpui::EmptyView))
        .on_drag_move::<SliderDrag>(move |event, window, cx| {
            if event.drag(cx).0 == id {
                drag(at(event.event.position, event.bounds, window), window, cx)
            }
        })
        .on_key_down(move |event, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let target = match event.keystroke.key.as_str() {
                "left" | "down" => value - range.step,
                "right" | "up" => value + range.step,
                "pagedown" => value - range.large_step(),
                "pageup" => value + range.large_step(),
                "home" => range.min,
                "end" => range.max,
                _ => return,
            };
            cx.stop_propagation();
            modality.keyboard_input(window);
            key(target, window, cx)
        });
    numeric_actions(element, &owner, focus, value, range.step, change)
}

fn numeric_actions(
    element: Stateful<Div>,
    owner: &FocusModality,
    focus: &gpui::FocusHandle,
    value: f64,
    step: f64,
    change: Rc<impl Fn(f64, &mut Window, &mut App) + 'static>,
) -> Stateful<Div> {
    let increment = Rc::clone(&change);
    let decrement = Rc::clone(&change);
    element
        .on_a11y_action(
            AccessibleAction::Increment,
            owner.guard(focus, move |_, window, cx| {
                increment(value + step, window, cx)
            }),
        )
        .on_a11y_action(
            AccessibleAction::Decrement,
            owner.guard(focus, move |_, window, cx| {
                decrement(value - step, window, cx)
            }),
        )
        .on_a11y_action(
            AccessibleAction::SetValue,
            owner.guard(focus, move |data, window, cx| {
                // RangeValue sends a number; the Value pattern sends text.
                let target = match data {
                    Some(&ActionData::NumericValue(target)) => Some(target),
                    Some(ActionData::Value(text)) => text.trim().parse().ok(),
                    _ => None,
                };
                if let Some(target) = target.filter(|target: &f64| target.is_finite()) {
                    change(target, window, cx)
                }
            }),
        )
}

/// A vertical separator with keyboard and assistive range adjustment.
/// The owning pane handles pointer capture, preview and commit.
#[allow(clippy::too_many_arguments)]
pub fn splitter(
    control: Control,
    value: f64,
    range: SliderRange,
    grow_left: bool,
    dragging: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    change: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let Base {
        element,
        focus,
        indicated,
        ..
    } = base(
        control,
        Role::Splitter,
        true,
        Hint::Name,
        theme,
        modality,
        window,
        |_| {},
    );
    let change = Rc::new(move |target: f64, window: &mut Window, cx: &mut App| {
        change(target.round().clamp(range.min, range.max), window, cx);
    });
    let key = change.clone();
    let input = modality.clone();
    let line = theme.colors.line;
    let highlighted = indicated || dragging;
    let element = element
        .cursor(gpui::CursorStyle::ResizeColumn)
        .aria_numeric_value(value)
        .aria_min_numeric_value(range.min)
        .aria_max_numeric_value(range.max)
        .aria_numeric_value_step(range.step)
        .aria_value(format!("{value} pixels"))
        .aria_orientation(Orientation::Vertical)
        .when(grow_left, |e| e.border_l(gpui::px(2.)))
        .when(!grow_left, |e| e.border_r(gpui::px(2.)))
        .border_color(if highlighted {
            theme.colors.focus
        } else {
            crate::controls::transparent()
        })
        .when(!highlighted, |e| e.hover(move |e| e.border_color(line)))
        .on_key_down(move |event, window, cx| {
            let mods = event.keystroke.modifiers;
            if mods.control || mods.alt || mods.platform || mods.function {
                return;
            }
            let step = if mods.shift {
                range.step * 3.
            } else {
                range.step
            };
            let step = if grow_left { -step } else { step };
            let target = match event.keystroke.key.as_str() {
                "left" => value - step,
                "right" => value + step,
                "home" => range.min,
                "end" => range.max,
                _ => return,
            };
            cx.stop_propagation();
            input.keyboard_input(window);
            key(target, window, cx);
        });
    numeric_actions(element, modality, &focus, value, range.step, change)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_snap_to_whole_steps_inside_the_range() {
        let size = SliderRange::new(14., 28., 1.);
        assert_eq!(size.snap(16.4), 16.);
        assert_eq!(size.snap(16.5), 17.);
        assert_eq!(size.snap(3.), 14.);
        assert_eq!(size.snap(40.), 28.);

        let height = SliderRange::new(1.4, 2., 0.1);
        // Repeated steps land exactly on the values the step names.
        let mut value = 1.4;
        for expected in [1.5, 1.6, 1.7, 1.8, 1.9, 2.0, 2.0] {
            value = height.snap(value + 0.1);
            assert_eq!(value, expected);
        }
        assert_eq!(height.snap(1.649), 1.6);
    }

    #[test]
    fn the_end_of_a_range_off_the_step_grid_is_the_last_whole_step() {
        let range = SliderRange::new(0., 10., 3.);
        assert_eq!(range.snap(10.), 9.);
        assert_eq!(range.snap(-1.), 0.);
        // Rounding up past the end still lands on the last whole step.
        let range = SliderRange::new(0., 10., 4.);
        assert_eq!(range.snap(10.), 8.);
        assert_eq!(range.snap(9.9), 8.);
    }

    #[test]
    fn large_steps_are_about_a_tenth_of_the_range_and_at_least_one_step() {
        assert_eq!(SliderRange::new(14., 28., 1.).large_step(), 1.);
        assert_eq!(SliderRange::new(0., 100., 1.).large_step(), 10.);
        assert!((SliderRange::new(1.4, 2., 0.1).large_step() - 0.1).abs() < 1e-12);
    }
}
