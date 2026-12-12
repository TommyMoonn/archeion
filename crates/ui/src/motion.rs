//! The shared motion vocabulary and its one timing rule (INT-024–INT-028).
//!
//! Motion plays only when [`Theme::animate`](crate::Theme::animate) allows
//! it; otherwise every transition resolves at once. It is used only for
//! meaningful entry and geometry changes, never delays input, focus or
//! dismissal, and is never the only sign of a state change.

mod press;
pub(crate) use press::{Presses, inset};

use std::time::{Duration, Instant};

use gpui::{App, Div, ElementId, Styled, Window, px};

use crate::Theme;

/// Fast control and surface transitions, such as a popup's entry.
pub(crate) const FAST: Duration = Duration::from_millis(120);
/// Control geometry, such as a switch's thumb.
pub const STANDARD: Duration = Duration::from_millis(150);
/// Dialog entry, the shared backdrop and tooltips.
pub(crate) const EMPHASIZED: Duration = Duration::from_millis(180);
/// One page of a task replacing another.
const PAGE: Duration = Duration::from_millis(160);

/// A value moving toward a target over a duration. A new target starts
/// from the value currently shown, so an interrupted or reversed transition
/// never jumps to an obsolete pose or replays a finished one (INT-028).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

impl Tween {
    /// A value at rest at `value`.
    pub fn at(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            start: now,
            duration: Duration::ZERO,
        }
    }

    /// Moves toward `to` from the value shown at `now`, or settles there at
    /// once when motion is off. The same target again changes nothing.
    pub fn toward(&mut self, to: f32, duration: Duration, animate: bool, now: Instant) {
        if to == self.to {
            if !animate {
                *self = Self::at(to, now);
            }
            return;
        }
        *self = if animate {
            Self {
                from: self.value(now),
                to,
                start: now,
                duration,
            }
        } else {
            Self::at(to, now)
        };
    }

    /// The value shown at `now`, eased.
    pub fn value(&self, now: Instant) -> f32 {
        let progress = self.progress(now);
        self.from + (self.to - self.from) * ease(progress)
    }

    /// Whether the value has reached its target by `now`.
    pub fn settled(&self, now: Instant) -> bool {
        self.progress(now) >= 1.
    }

    fn progress(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 1.;
        }
        let elapsed = now.saturating_duration_since(self.start);
        (elapsed.as_secs_f32() / self.duration.as_secs_f32()).min(1.)
    }
}

/// The shared standard easing, a cubic ease-out: quick to respond, gentle
/// to settle.
pub(crate) fn ease(progress: f32) -> f32 {
    1. - (1. - progress).powi(3)
}

/// The shown value of the element `id`'s transition toward `to`, kept in
/// element state, and a request for the next frame while it moves. Nothing
/// is kept running once it settles or its element stops drawing.
pub fn tween(
    id: impl Into<ElementId>,
    to: f32,
    duration: Duration,
    animate: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let now = Instant::now();
    let state = window.use_keyed_state(id.into(), cx, |_, _| Tween::at(to, now));
    let (value, settled) = state.update(cx, |tween, _| {
        tween.toward(to, duration, animate, now);
        (tween.value(now), tween.settled(now))
    });
    if !settled {
        window.request_animation_frame();
    }
    value
}

/// The opacity of a surface that entered at `opened`: rising over
/// `duration` when motion plays, otherwise fully shown at once. Its exit is
/// immediate, so a closing surface never holds input or focus.
pub(crate) fn entry(opened: Instant, duration: Duration, animate: bool, window: &Window) -> f32 {
    let tween = Tween {
        from: 0.,
        to: 1.,
        start: opened,
        duration: if animate { duration } else { Duration::ZERO },
    };
    let now = Instant::now();
    if !tween.settled(now) {
        window.request_animation_frame();
    }
    tween.value(now)
}

/// A page that replaced another in the same region at `turned`: it fades
/// in from a small offset on the side it travels from, forward from the
/// right and back from the left. Without motion, or once settled, it simply
/// stands in place.
pub fn page_entry(
    page: Div,
    turned: Option<(Instant, bool)>,
    theme: &Theme,
    window: &Window,
) -> Div {
    const OFFSET: f32 = 6.;
    let Some((turned, forward)) = turned else {
        return page;
    };
    let shown = entry(turned, PAGE, theme.animate, window);
    let rest = (1. - shown) * if forward { OFFSET } else { -OFFSET };
    page.relative().left(px(rest)).opacity(shown)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{STANDARD, Tween};

    #[test]
    fn a_reversed_transition_continues_from_the_value_shown() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut tween = Tween::at(0., start);
        tween.toward(1., STANDARD, true, start);
        assert_eq!(tween.value(start), 0.);
        let midway = tween.value(at(50));
        assert!(midway > 0. && midway < 1., "{midway}");
        // Reversing midway starts from the pose shown, not from 1.
        tween.toward(0., STANDARD, true, at(50));
        assert_eq!(tween.value(at(50)), midway);
        assert!(!tween.settled(at(100)));
        assert!(tween.value(at(100)) < midway);
        assert!(tween.settled(at(200)));
        assert_eq!(tween.value(at(200)), 0.);
        // The same target again neither restarts nor replays it.
        tween.toward(0., STANDARD, true, at(300));
        assert!(tween.settled(at(300)));
        assert_eq!(tween.value(at(300)), 0.);
    }

    #[test]
    fn without_motion_every_change_resolves_at_once() {
        let start = Instant::now();
        let mut tween = Tween::at(0., start);
        tween.toward(1., STANDARD, false, start);
        assert!(tween.settled(start));
        assert_eq!(tween.value(start), 1.);
        // Motion turned off midway settles on the target at once.
        tween.toward(0., STANDARD, true, start);
        tween.toward(0., STANDARD, false, start + Duration::from_millis(10));
        assert!(tween.settled(start + Duration::from_millis(10)));
        assert_eq!(tween.value(start + Duration::from_millis(10)), 0.);
    }
}
