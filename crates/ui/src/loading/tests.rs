use std::time::{Duration, Instant};

use super::{DELAY, Episodes, Shown, Wait};

type Keys = Episodes<&'static str>;

/// A pending owner of `layer` inside the pending owners `within`.
fn wait(
    owner: &'static str,
    layer: Option<&'static str>,
    within: &[&'static str],
) -> Wait<&'static str> {
    Wait {
        owner,
        layer,
        within: within.to_vec(),
    }
}

fn shows<'a>(owner: &'a &'static str, revealed: Instant) -> Shown<'a, &'static str> {
    Shown::Indicator { owner, revealed }
}

struct Clock(Instant);

impl Clock {
    fn at(&self, ms: u64) -> Instant {
        self.0 + Duration::from_millis(ms)
    }
}

#[test]
fn fast_work_never_shows_the_indicator() {
    let clock = Clock(Instant::now());
    let mut episodes = Keys::default();
    episodes.settle(&[], &[wait("window", None, &[])], clock.at(0));
    assert_eq!(
        episodes.shown(clock.at(0)),
        Shown::Waiting(clock.at(0) + DELAY)
    );
    assert_eq!(episodes.shown(clock.at(179)), Shown::Waiting(clock.at(180)));
    // Ready before the delay: the episode ends with its timer.
    episodes.settle(&[], &[], clock.at(150));
    assert_eq!(episodes.shown(clock.at(150)), Shown::Nothing);
    assert_eq!(episodes.shown(clock.at(1_000)), Shown::Nothing);
    assert!(!episodes.active());
}

#[test]
fn one_owner_keeps_the_indicator_through_partial_completion() {
    let clock = Clock(Instant::now());
    let mut episodes = Keys::default();
    // The window waits for two dependencies and a panel inside it waits
    // too: only the outermost owner may show.
    let both = [wait("window", None, &[]), wait("panel", None, &["window"])];
    episodes.settle(&[], &both, clock.at(0));
    episodes.settle(&[], &both, clock.at(200));
    assert_eq!(
        episodes.shown(clock.at(200)),
        shows(&"window", clock.at(180))
    );
    // The panel finishing does not move or restart the shown indicator
    // while the window waits.
    episodes.settle(&[], &both[..1], clock.at(300));
    assert_eq!(
        episodes.shown(clock.at(300)),
        shows(&"window", clock.at(180))
    );
    // The terminal state ends the episode.
    episodes.settle(&[], &[], clock.at(400));
    assert_eq!(episodes.shown(clock.at(400)), Shown::Nothing);
}

#[test]
fn an_enclosing_owner_takes_over_only_an_episode_not_yet_shown() {
    let clock = Clock(Instant::now());
    let mut episodes = Keys::default();
    episodes.settle(&[], &[wait("panel", None, &[])], clock.at(0));
    // The window starts waiting before the panel's indicator appears: the
    // window owns the wait, on the panel's timing.
    let both = [wait("window", None, &[]), wait("panel", None, &["window"])];
    episodes.settle(&[], &both, clock.at(100));
    assert_eq!(
        episodes.shown(clock.at(180)),
        shows(&"window", clock.at(180))
    );

    // Once shown, an enclosing wait that starts does not take it over.
    let mut episodes = Keys::default();
    episodes.settle(&[], &[wait("panel", None, &[])], clock.at(0));
    episodes.settle(&[], &both, clock.at(200));
    assert_eq!(
        episodes.shown(clock.at(200)),
        shows(&"panel", clock.at(180))
    );
    // When the panel is ready, the window's wait starts its own episode,
    // with its own delay: no indicator jumps between owners at once.
    let window = [wait("window", None, &[])];
    episodes.settle(&[], &window, clock.at(300));
    assert_eq!(episodes.shown(clock.at(300)), Shown::Waiting(clock.at(480)));
    episodes.settle(&[], &window, clock.at(480));
    assert_eq!(
        episodes.shown(clock.at(480)),
        shows(&"window", clock.at(480))
    );
}

#[test]
fn sibling_waits_show_one_indicator_in_drawing_order() {
    let clock = Clock(Instant::now());
    let mut episodes = Keys::default();
    let siblings = [wait("list", None, &[]), wait("details", None, &[])];
    episodes.settle(&[], &siblings, clock.at(0));
    assert_eq!(episodes.shown(clock.at(200)), shows(&"list", clock.at(180)));
    // A wait that starts later never takes the shown episode.
    let reordered = [wait("details", None, &[]), wait("list", None, &[])];
    episodes.settle(&[], &reordered, clock.at(250));
    assert_eq!(episodes.shown(clock.at(250)), shows(&"list", clock.at(180)));
    // An owner that is no longer drawn ends its episode.
    episodes.settle(&[], &reordered[..1], clock.at(300));
    assert_eq!(episodes.shown(clock.at(300)), Shown::Waiting(clock.at(480)));
}

#[test]
fn a_blocking_surface_suppresses_and_restores_the_wait_beneath() {
    let clock = Clock(Instant::now());
    let mut episodes = Keys::default();
    let panel = wait("panel", None, &[]);
    episodes.settle(&[], std::slice::from_ref(&panel), clock.at(0));
    assert_eq!(
        episodes.shown(clock.at(200)),
        shows(&"panel", clock.at(180))
    );

    // A dialog opens: the panel's indicator hides, and the dialog shows one
    // only for its own wait, after its own delay.
    episodes.settle(&["dialog"], std::slice::from_ref(&panel), clock.at(300));
    assert_eq!(episodes.shown(clock.at(300)), Shown::Nothing);
    let body = wait("body", Some("dialog"), &[]);
    episodes.settle(&["dialog"], &[panel.clone(), body.clone()], clock.at(400));
    assert_eq!(episodes.shown(clock.at(400)), Shown::Waiting(clock.at(580)));
    episodes.settle(&["dialog"], &[panel.clone(), body], clock.at(600));
    assert_eq!(episodes.shown(clock.at(600)), shows(&"body", clock.at(580)));

    // Closing the dialog ends its episode; the panel, still waiting, shows
    // again at once in its own region, as the same episode.
    episodes.settle(&[], std::slice::from_ref(&panel), clock.at(700));
    assert_eq!(
        episodes.shown(clock.at(700)),
        shows(&"panel", clock.at(180))
    );
    // Reopened, the dialog starts a new episode of its own.
    let body = wait("body", Some("dialog"), &[]);
    episodes.settle(&["dialog"], &[panel.clone(), body], clock.at(800));
    assert_eq!(episodes.shown(clock.at(800)), Shown::Waiting(clock.at(980)));
    episodes.settle(&["dialog"], &[panel], clock.at(850));
    assert_eq!(episodes.shown(clock.at(1_000)), Shown::Nothing);
    episodes.settle(&[], &[], clock.at(1_100));
    assert!(!episodes.active());
}

#[test]
fn a_wait_that_starts_beneath_a_surface_shows_once_the_surface_closes() {
    let clock = Clock(Instant::now());
    let mut episodes = Keys::default();
    episodes.settle(&["dialog"], &[wait("panel", None, &[])], clock.at(0));
    assert_eq!(episodes.shown(clock.at(500)), Shown::Nothing);
    // The delay elapsed while suppressed: it shows at once.
    episodes.settle(&[], &[wait("panel", None, &[])], clock.at(500));
    assert_eq!(
        episodes.shown(clock.at(500)),
        shows(&"panel", clock.at(180))
    );

    // Nested surfaces: closing the top one restores the one beneath it.
    let mut episodes = Keys::default();
    let outer = wait("form", Some("settings"), &[]);
    let inner = wait("preview", Some("confirm"), &[]);
    episodes.settle(&["settings"], std::slice::from_ref(&outer), clock.at(0));
    episodes.settle(
        &["settings", "confirm"],
        &[outer.clone(), inner],
        clock.at(200),
    );
    assert_eq!(episodes.shown(clock.at(200)), Shown::Waiting(clock.at(380)));
    episodes.settle(&["settings"], &[outer], clock.at(300));
    assert_eq!(episodes.shown(clock.at(300)), shows(&"form", clock.at(180)));
}

#[test]
fn an_enclosing_owner_takes_over_a_wait_that_a_surface_kept_hidden() {
    let clock = Clock(Instant::now());
    let mut episodes = Keys::default();
    // The panel waits beneath a dialog past its delay: it never showed.
    let panel = wait("panel", None, &[]);
    episodes.settle(&["dialog"], std::slice::from_ref(&panel), clock.at(0));
    episodes.settle(&["dialog"], std::slice::from_ref(&panel), clock.at(300));
    // The Library around it starts waiting while the dialog is open.
    let both = [
        wait("library", None, &[]),
        wait("panel", None, &["library"]),
    ];
    episodes.settle(&["dialog"], &both, clock.at(400));
    // Once the dialog closes, the Library owns the wait, on the panel's
    // timing.
    episodes.settle(&[], &both, clock.at(500));
    assert_eq!(
        episodes.shown(clock.at(500)),
        shows(&"library", clock.at(180))
    );
}
