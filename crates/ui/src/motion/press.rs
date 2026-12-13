//! Pointer feedback follows Sonora's press and release springs. GPUI 0.3
//! has no layer transform, so only the face or artwork moves inside the
//! original target. Text measurement and focus geometry stay unchanged.

use std::{cell::RefCell, f32::consts::TAU, rc::Rc, time::Instant};

use gpui::{
    Div, FocusHandle, InteractiveElement, MouseButton, MouseMoveEvent, ParentElement, Pixels, Size,
    Stateful, Styled, Window, canvas, px,
};

use crate::{FocusModality, Theme};

/// How far a control's face shrinks at full press, before the reach cap.
pub(crate) const CONTROL_PRESS: f32 = 0.04;
/// How far a card's artwork shrinks at full press. Covers are drawn on
/// whole device pixels, so a shallower press shows as a one-pixel blink
/// rather than travel.
const CARD_PRESS: f32 = 0.05;

/// A lone glyph shrinks with the face it sits on. GPUI 0.3 can transform
/// an SVG but not a control's subtree, so text stays put and only
/// icon-only controls use this.
pub(crate) fn pressed_glyph(glyph: gpui::Svg, depth: f32) -> gpui::Svg {
    let scale = 1. - CONTROL_PRESS * depth;
    glyph.with_transformation(gpui::Transformation::scale(gpui::size(scale, scale)))
}

#[derive(Clone, Copy)]
struct Spring {
    start: Instant,
    from: f32,
    released: Option<Instant>,
}

impl Spring {
    fn depth(self, now: Instant) -> f32 {
        // Critically damped 100 ms press. Even a tap between frames
        // travels 85% of the way down before returning.
        let down = |at: Instant| {
            let t = at.saturating_duration_since(self.start).as_secs_f32() * TAU / 0.1;
            1. - (1. - self.from) * (1. + t) * (-t).exp()
        };
        let Some(up) = self.released else {
            return down(now);
        };
        let landed = self.start + std::time::Duration::from_secs_f32(0.054);
        let turn = up.max(landed);
        if now < turn {
            return down(now);
        }
        // 250 ms release, bounce 0.15 (damping ratio 0.85).
        let t = (now - turn).as_secs_f32() * TAU / 0.25;
        let w = (1. - 0.85_f32.powi(2)).sqrt();
        down(turn) * (-0.85 * t).exp() * ((w * t).cos() + 0.85 / w * (w * t).sin())
    }
}

struct Press {
    focus: FocusHandle,
    spring: Spring,
    seen: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Presses(Rc<RefCell<Option<Press>>>);

impl Presses {
    pub fn frame(&self) {
        let mut state = self.0.borrow_mut();
        if let Some(press) = state.as_mut()
            && !std::mem::take(&mut press.seen)
        {
            *state = None;
        }
    }

    pub fn down(&self, focus: &FocusHandle, window: &mut Window) {
        let now = Instant::now();
        let mut state = self.0.borrow_mut();
        let from = state
            .as_ref()
            .filter(|p| &p.focus == focus)
            .map_or(0., |p| p.spring.depth(now));
        *state = Some(Press {
            focus: focus.clone(),
            spring: Spring {
                start: now,
                from,
                released: None,
            },
            seen: true,
        });
        window.refresh();
    }

    fn release(&self, window: &mut Window) {
        if let Some(p) = self.0.borrow_mut().as_mut()
            && p.spring.released.is_none()
        {
            p.spring.released = Some(Instant::now());
            window.refresh();
        }
    }

    // Capture release once for the window, even if a popup or nested
    // action consumes the event before it reaches the original control.
    pub fn listen(&self, root: Stateful<Div>) -> Stateful<Div> {
        let inside = self.clone();
        let outside = self.clone();
        root.capture_any_mouse_up(move |event, window, _| {
            if event.button == MouseButton::Left {
                inside.release(window);
            }
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, _| {
            outside.release(window)
        })
    }

    pub fn track(&self, element: Stateful<Div>, focus: &FocusHandle) -> Stateful<Div> {
        if !self
            .0
            .borrow()
            .as_ref()
            .is_some_and(|p| &p.focus == focus && p.spring.released.is_none())
        {
            return element;
        }
        let presses = self.clone();
        element.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                        if phase.capture()
                            && (cx.has_active_drag()
                                || !bounds.contains(&e.position)
                                || e.pressed_button != Some(MouseButton::Left))
                        {
                            presses.release(window);
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    pub fn held(&self) -> bool {
        self.0
            .borrow()
            .as_ref()
            .is_some_and(|p| p.spring.released.is_none())
    }

    pub fn depth(&self, focus: &FocusHandle, enabled: bool, window: &Window) -> f32 {
        let mut state = self.0.borrow_mut();
        let Some(p) = state.as_mut().filter(|p| &p.focus == focus) else {
            return 0.;
        };
        let now = Instant::now();
        if !enabled
            || !window.is_window_active()
            || p.spring
                .released
                .is_some_and(|up| now.duration_since(up).as_millis() >= 350)
        {
            *state = None;
            return 0.;
        }
        p.seen = true;
        let depth = p.spring.depth(now);
        if p.spring.released.is_some() || depth < 0.999 {
            window.request_animation_frame();
        }
        depth
    }
}

pub(crate) fn inset(bounds: Size<Pixels>, depth: f32, shrink: f32) -> Size<Pixels> {
    let longest = bounds.width.max(bounds.height).max(px(120.));
    bounds.map(|edge| edge * (depth * shrink * 0.5 * (px(120.) / longest)))
}

impl FocusModality {
    /// Symmetric travel for the artwork inside a fixed card slot.
    pub fn card_inset(
        &self,
        focus: &FocusHandle,
        theme: &Theme,
        window: &Window,
        bounds: Size<Pixels>,
    ) -> Size<Pixels> {
        inset(
            bounds,
            self.presses.depth(focus, theme.animate, window),
            CARD_PRESS,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_quick_tap_lands_then_returns_with_only_a_small_rebound() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let tap = Spring {
            start,
            from: 0.,
            released: Some(at(8)),
        };
        assert_eq!(tap.depth(start), 0.);
        assert!(tap.depth(at(30)) > tap.depth(at(8)));
        assert!((0.85..0.86).contains(&tap.depth(at(54))));
        assert!(tap.depth(at(130)) < 0.4);
        assert!((-0.01..0.).contains(&tap.depth(at(290))));
        assert!(tap.depth(at(350)).abs() < 0.003);
    }

    #[test]
    fn holding_and_repressing_continue_from_the_visible_depth() {
        let start = Instant::now();
        let up = start + Duration::from_secs(1);
        let held = Spring {
            start,
            from: 0.,
            released: Some(up),
        };
        assert_eq!(held.depth(up), 1.);
        let again = up + Duration::from_millis(60);
        let next = Spring {
            start: again,
            from: held.depth(again),
            released: None,
        };
        assert!((next.depth(again) - held.depth(again)).abs() < 1e-6);
        assert!(next.depth(again + Duration::from_millis(30)) > held.depth(again));
    }

    #[test]
    fn wide_tabs_and_tall_cards_cap_edge_travel_without_distortion() {
        let tab = inset(gpui::size(px(240.), px(40.)), 1., 0.04);
        assert!((tab.width - px(2.4)).abs() < px(0.001));
        assert!((tab.height - px(0.4)).abs() < px(0.001));
        let cover = inset(gpui::size(px(160.), px(240.)), 1., 0.025);
        assert_eq!(cover, gpui::size(px(1.), px(1.5)));
    }
}
