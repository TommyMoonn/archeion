//! The shared motion vocabulary and its one timing rule (INT-024–INT-028).
//!
//! Motion plays only when [`Theme::animate`](crate::Theme::animate) allows
//! it; otherwise every transition resolves at once. It is used only for
//! meaningful entry and geometry changes, never delays input, focus or
//! dismissal, and is never the only sign of a state change.

mod press;
pub(crate) use press::{CONTROL_PRESS, Presses, inset, pressed_glyph};

use std::time::{Duration, Instant};

use gpui::{App, Div, ElementId, Styled, Window, px};

use crate::Theme;

/// Fast control and surface transitions, such as a popup's entry.
pub(crate) const FAST: Duration = Duration::from_millis(120);
/// Control geometry, such as a switch's thumb.
pub const STANDARD: Duration = Duration::from_millis(150);
/// Dialog entry, the shared backdrop and tooltips.
pub const EMPHASIZED: Duration = Duration::from_millis(180);
/// One page of a task replacing another.
const PAGE: Duration = Duration::from_millis(160);
/// A Library collection's entrance.
const VIEW: Duration = Duration::from_millis(200);
/// How far a collection rises as it enters.
const RISE: f32 = 8.;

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

/// A one-shot entrance. Once a surface has been shown in full, enabling
/// motion again must not fade it back out.
#[derive(Default)]
pub(crate) struct Entry(std::cell::Cell<Option<Instant>>);

impl Entry {
    pub fn start() -> Self {
        Self(std::cell::Cell::new(Some(Instant::now())))
    }

    fn sample(&self, now: Instant, duration: Duration, animate: bool) -> f32 {
        let Some(start) = self.0.get() else { return 1. };
        let tween = Tween {
            from: 0.,
            to: 1.,
            start,
            duration,
        };
        if !animate || tween.settled(now) {
            self.0.set(None);
            return 1.;
        }
        tween.value(now)
    }

    pub fn shown(&self, duration: Duration, animate: bool, window: &Window) -> f32 {
        let shown = self.sample(Instant::now(), duration, animate);
        if shown < 1. {
            window.request_animation_frame();
        }
        shown
    }
}

/// Replacement pages share one entrance. A second navigation swaps content
/// immediately and finishes the remaining travel without resetting opacity.
#[derive(Default)]
pub struct PageEntry {
    entry: Entry,
    forward: bool,
}

impl PageEntry {
    pub fn turn(&mut self, forward: bool) {
        self.turn_at(forward, Instant::now());
    }

    fn turn_at(&mut self, forward: bool, now: Instant) {
        if self.entry.sample(now, PAGE, true) == 1. {
            self.entry.0.set(Some(now));
            self.forward = forward;
        }
    }

    pub fn render(&self, page: Div, theme: &Theme, window: &Window) -> Div {
        let shown = self.entry.shown(PAGE, theme.animate, window);
        let rest = (1. - shown) * if self.forward { 6. } else { -6. };
        page.relative().left(px(rest)).opacity(shown)
    }
}

/// A collection that rises and fades in once on intentional entry. Its
/// owner starts it; data updates, filtering and sorting do not. An entry
/// during one still running continues it rather than fading the content
/// out again (INT-025, INT-028).
#[derive(Default)]
pub struct ViewEntry(Entry);

impl ViewEntry {
    pub fn start(&self) {
        self.start_at(Instant::now());
    }

    fn start_at(&self, now: Instant) {
        if self.0.sample(now, VIEW, true) == 1. {
            self.0.0.set(Some(now));
        }
    }

    pub fn render(&self, view: Div, theme: &Theme, window: &Window) -> Div {
        let shown = self.0.shown(VIEW, theme.animate, window);
        view.relative().top(px(RISE * (1. - shown))).opacity(shown)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Entry, PAGE, PageEntry, STANDARD, Tween, VIEW, ViewEntry};

    #[test]
    fn a_second_entry_continues_the_running_entrance() {
        let entry = ViewEntry::default();
        let start = Instant::now();
        entry.start_at(start);
        let now = start + VIEW / 2;
        let shown = entry.0.sample(now, VIEW, true);
        assert!(shown > 0. && shown < 1., "{shown}");
        entry.start_at(now);
        assert_eq!(entry.0.sample(now, VIEW, true), shown);
        assert_eq!(entry.0.sample(start + VIEW, VIEW, true), 1.);
        // Once settled, the next entry plays again from the start.
        let later = start + VIEW * 2;
        entry.start_at(later);
        assert_eq!(entry.0.sample(later, VIEW, true), 0.);
    }

    #[test]
    fn enabling_motion_does_not_replay_a_visible_surface() {
        let entry = Entry::start();
        let now = Instant::now();
        assert_eq!(entry.sample(now, STANDARD, false), 1.);
        assert_eq!(entry.sample(now, STANDARD, true), 1.);
    }

    #[test]
    fn rapid_page_changes_keep_the_visible_offset_and_opacity() {
        let mut page = PageEntry::default();
        let start = Instant::now();
        page.turn_at(true, start);
        let now = start + PAGE / 2;
        let shown = page.entry.sample(now, PAGE, true);
        assert!(shown > 0. && shown < 1.);
        page.turn_at(false, now);
        assert!(page.forward);
        assert_eq!(page.entry.sample(now, PAGE, true), shown);
        assert_eq!(page.entry.sample(now + PAGE, PAGE, true), 1.);
        page.turn_at(false, now + PAGE);
        assert!(!page.forward);
    }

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
