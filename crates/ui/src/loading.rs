//! The window's one routine loading indicator (STATE-005–STATE-007,
//! STATE-010, STATE-013–STATE-019, STATE-030, STATE-031, STATE-045,
//! STATE-046, STATE-049, ST-012, COPY-011).
//!
//! A loading owner is the region that waits for its required data: the
//! window at startup, a destination, a panel or a dialog. It tells the
//! window's loading owner, kept with its [`FocusModality`], whether that data
//! is pending, which it derives from its accepted results
//! ([`Readiness::Pending`](crate::Readiness::Pending)), never from how many
//! indicators its descendants would draw. The window owner decides which
//! wait, if any, shows the one shared indicator:
//!
//! - An episode starts when the outermost pending owner is found and ends
//!   when that owner's wait ends: ready, empty, failed or cancelled, or the
//!   owner is no longer drawn. Ending cancels its delay.
//! - A pending owner inside another pending owner never shows its own
//!   indicator; until the indicator could have appeared (its delay ended
//!   while no surface hid it), an enclosing owner that starts waiting takes
//!   the episode over. Once it could have shown, the episode keeps its
//!   owner and anchor until it ends, whatever else starts or finishes
//!   (STATE-007). A wait still pending when the episode ends starts its own
//!   episode, with its own delay.
//! - The indicator appears only after [`DELAY`], so fast work never flashes
//!   it, and there is no minimum visible duration that would hold ready
//!   content back (STATE-017).
//! - A blocking surface suppresses the episodes beneath it, which keep their
//!   owner and timing; only a wait inside the topmost surface may show. When
//!   the surface closes, its episodes end and a wait still pending beneath
//!   shows again in its own region (STATE-006, ST-012).
//!
//! The indicator is centered in its owner's bounds, whatever the owner's
//! children are, and follows them through resizing and DPI changes
//! (STATE-014, STATE-015). It shows no text: assistive technology finds a
//! busy progress indicator named by the owner (STATE-016, STATE-045),
//! exposed exactly while the indicator shows, so work that ends within the
//! delay is not announced and a surface that hides the indicator also
//! leaves the busy status to its own content. It
//! rotates only when [`Theme::animate`] allows motion; otherwise the same
//! glyph stands still at the same anchor (STATE-046).
//!
//! Refreshing an accepted value is not a routine initial wait: the owner
//! keeps its content and reports nothing (STATE-025).

use std::{
    cell::RefCell,
    f32::consts::TAU,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, Div, FocusHandle, InteractiveElement, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Task, TransformationMatrix, Window, canvas, div, radians,
};

use crate::{FocusModality, Theme, layout::reference};

/// How long a wait lasts before its indicator appears: the reference busy
/// delay.
pub(crate) const DELAY: Duration = Duration::from_millis(180);
/// One turn of the animated indicator (interactions.md, Indeterminate
/// activity).
const PERIOD: Duration = Duration::from_secs(1);
/// The indicator's square, in reference pixels.
const SIZE: f32 = 24.;
const GLYPH_PATH: &str = "busy/loader-circle.svg";
const GLYPH: &[u8] = include_bytes!("../assets/busy/loader-circle.svg");

/// One pending owner as the latest frame drew it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Wait<K> {
    pub owner: K,
    /// The blocking surface it belongs to; `None` for the window beneath
    /// every surface.
    pub layer: Option<K>,
    /// The pending owners of the same layer that enclose it.
    pub within: Vec<K>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Episode<K> {
    owner: K,
    since: Instant,
    /// Whether its indicator may have shown: its delay ended while its layer
    /// was the topmost one.
    revealed: bool,
}

/// What the window shows for its waits at an instant.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Shown<'a, K> {
    /// No wait may show.
    Nothing,
    /// The episode that may show has not waited for [`DELAY`]; it may show
    /// at the given instant.
    Waiting(Instant),
    /// The indicator shows in `owner`, which revealed it at `revealed`.
    Indicator { owner: &'a K, revealed: Instant },
}

/// A window's loading episodes, at most one per layer. It takes no clock:
/// its owner passes the time, so tests drive it with a controlled clock.
pub(crate) struct Episodes<K> {
    /// Bottom first; the window's own layer is `None`.
    layers: Vec<(Option<K>, Episode<K>)>,
    /// The topmost layer of the latest settle.
    top: Option<K>,
}

impl<K> Default for Episodes<K> {
    fn default() -> Self {
        Self {
            layers: Vec::new(),
            top: None,
        }
    }
}

impl<K: Clone + PartialEq> Episodes<K> {
    /// Reconciles the episodes with the latest frame: `stack` lists its
    /// blocking surfaces, bottom first, and `waits` its pending owners in
    /// drawing order.
    pub fn settle(&mut self, stack: &[K], waits: &[Wait<K>], now: Instant) {
        // The layer that could show until now.
        let shown = self.top.take();
        // A surface that closed ends the episodes inside it.
        self.layers
            .retain(|(layer, _)| layer.as_ref().is_none_or(|layer| stack.contains(layer)));
        for layer in std::iter::once(None).chain(stack.iter().cloned().map(Some)) {
            let pending: Vec<&Wait<K>> = waits.iter().filter(|wait| wait.layer == layer).collect();
            // The pending owner that encloses `wait`'s and has no pending
            // owner around it.
            let outermost = |wait: &Wait<K>| {
                wait.within
                    .iter()
                    .find(|owner| {
                        pending
                            .iter()
                            .any(|other| other.owner == **owner && other.within.is_empty())
                    })
                    .cloned()
            };
            let index = self.layers.iter().position(|(drawn, _)| *drawn == layer);
            if let Some(index) = index {
                let episode = &mut self.layers[index].1;
                match pending.iter().find(|wait| wait.owner == episode.owner) {
                    Some(wait) => {
                        if layer == shown && now >= episode.since + DELAY {
                            episode.revealed = true;
                        }
                        if !episode.revealed
                            && let Some(outer) = outermost(wait)
                        {
                            episode.owner = outer;
                        }
                        continue;
                    }
                    None => {
                        self.layers.remove(index);
                    }
                }
            }
            if let Some(first) = pending.iter().find(|wait| wait.within.is_empty()) {
                let episode = Episode {
                    owner: first.owner.clone(),
                    since: now,
                    revealed: false,
                };
                self.layers.push((layer, episode));
            }
        }
        // Keep layers in stack order, so the last is the topmost.
        self.layers.sort_by_key(|(layer, _)| {
            layer
                .as_ref()
                .and_then(|layer| stack.iter().position(|drawn| drawn == layer))
                .map_or(0, |position| position + 1)
        });
        self.top = stack.last().cloned();
    }

    /// The indicator the window shows at `now`: only the topmost layer's
    /// episode may show.
    pub fn shown(&self, now: Instant) -> Shown<'_, K> {
        let Some((_, episode)) = self.layers.iter().find(|(layer, _)| *layer == self.top) else {
            return Shown::Nothing;
        };
        let revealed = episode.since + DELAY;
        if now < revealed {
            Shown::Waiting(revealed)
        } else {
            Shown::Indicator {
                owner: &episode.owner,
                revealed,
            }
        }
    }

    fn active(&self) -> bool {
        !self.layers.is_empty()
    }
}

/// A window's loading owner: its episodes, the owners each frame drew and
/// the timer that reveals a waiting indicator.
#[derive(Default)]
pub(crate) struct Loading {
    /// Counts the frames the window renders.
    frame: u64,
    /// The pending owners the current frame drew.
    waiting: Vec<FocusHandle>,
    /// The owner whose indicator the latest frame drew.
    drew: Option<(u64, FocusHandle)>,
    episodes: Episodes<FocusHandle>,
    timer: Option<Task<()>>,
    settling: bool,
}

pub(crate) type Owner = Rc<RefCell<Loading>>;

impl Loading {
    /// Starts a frame; called while the window's root renders.
    pub(crate) fn frame(&mut self) {
        self.frame += 1;
        self.waiting.clear();
    }
}

/// Settles the episodes once the frame being drawn is complete, when its
/// owners and blocking surfaces are known.
fn schedule(modality: &FocusModality, loading: &mut Loading, window: &Window, cx: &mut App) {
    if loading.settling {
        return;
    }
    loading.settling = true;
    let modality = modality.clone();
    window.defer(cx, move |window, cx| settle(&modality, window, cx));
}

fn settle(modality: &FocusModality, window: &mut Window, cx: &mut App) {
    let stack = modality.blocking_stack();
    let owner = modality.loading();
    let mut loading = owner.borrow_mut();
    loading.settling = false;
    let frame = loading.frame;
    let pending = loading.waiting.clone();
    let waits: Vec<Wait<FocusHandle>> = pending
        .iter()
        .map(|owner| {
            let layer = layer_of(owner, &stack, window);
            let within = pending
                .iter()
                .filter(|other| {
                    *other != owner
                        && other.contains(owner, window)
                        && layer_of(other, &stack, window) == layer
                })
                .cloned()
                .collect();
            Wait {
                owner: owner.clone(),
                layer,
                within,
            }
        })
        .collect();
    let now = Instant::now();
    loading.episodes.settle(&stack, &waits, now);
    let drew = loading
        .drew
        .as_ref()
        .filter(|(drawn, _)| *drawn == frame)
        .map(|(_, owner)| owner.clone());
    let (show, reveal) = match loading.episodes.shown(now) {
        Shown::Nothing => (None, None),
        Shown::Waiting(at) => (None, Some(at)),
        Shown::Indicator { owner, .. } => (Some(owner.clone()), None),
    };
    loading.timer = reveal.map(|at| {
        window.spawn(cx, async move |cx| {
            cx.background_executor()
                .timer(at.saturating_duration_since(Instant::now()))
                .await;
            cx.update(|window, _| window.refresh()).ok();
        })
    });
    // An episode's owner is pending in the latest frame, so that frame
    // drew exactly the indicator that must show, or it is redrawn.
    let stale = drew != show;
    drop(loading);
    if stale {
        window.refresh();
    }
}

/// The topmost blocking surface that contains `owner`.
fn layer_of(owner: &FocusHandle, stack: &[FocusHandle], window: &Window) -> Option<FocusHandle> {
    stack
        .iter()
        .rev()
        .find(|surface| surface.contains(owner, window))
        .cloned()
}

/// Gives the window root the frame count and settles episodes whose owners
/// stopped drawing.
pub(crate) fn track(modality: &FocusModality, root: Stateful<Div>) -> Stateful<Div> {
    modality.loading().borrow_mut().frame();
    let modality = modality.clone();
    root.child(
        canvas(
            move |_, window, cx| {
                let owner = modality.loading();
                let mut loading = owner.borrow_mut();
                if loading.episodes.active() {
                    schedule(&modality, &mut loading, window, cx);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0(),
    )
}

/// Makes `element` a loading owner whose required data is `pending`, and
/// draws the window's routine indicator centered in it while this owner's
/// episode shows. `name` is the indicator's accessible name, such as the
/// destination's: it is never shown (STATE-016).
///
/// `focus` identifies the owner: it is tracked by `element`, and may be the
/// focus the element already tracks as a navigation region. The element
/// keeps its own layout; the indicator draws over it without taking input.
pub fn loading(
    element: Stateful<Div>,
    focus: &FocusHandle,
    pending: bool,
    name: impl Into<SharedString>,
    theme: &Theme,
    modality: &FocusModality,
) -> Stateful<Div> {
    let shows = pending
        && match modality.loading().borrow().episodes.shown(Instant::now()) {
            Shown::Indicator { owner, .. } => owner == focus,
            _ => false,
        };
    let register = {
        let modality = modality.clone();
        let focus = focus.clone();
        move |_: gpui::Bounds<gpui::Pixels>, window: &mut Window, cx: &mut App| {
            let owner = modality.loading();
            let mut loading = owner.borrow_mut();
            let frame = loading.frame;
            if shows {
                loading.drew = Some((frame, focus.clone()));
            }
            // An owner that stops waiting or drawing ends its episode
            // through the root's settle.
            if pending {
                loading.waiting.push(focus.clone());
                schedule(&modality, &mut loading, window, cx);
            }
        }
    };
    let element = element
        .track_focus(focus)
        .relative()
        .child(canvas(register, |_, _, _, _| {}).absolute().size_0());
    if !shows {
        return element;
    }
    element.child(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(indicator(focus, name.into(), theme, modality)),
    )
}

/// The shared indicator: the glyph, turning when motion is allowed.
fn indicator(
    owner: &FocusHandle,
    name: SharedString,
    theme: &Theme,
    modality: &FocusModality,
) -> Stateful<Div> {
    let color = theme.colors.muted;
    let animate = theme.animate;
    let modality = modality.clone();
    let owner = owner.clone();
    let glyph = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            // While a frame paints, the blocking surfaces are that frame's:
            // one that opens in it and leaves the owner outside hides the
            // indicator at once, before the episodes settle.
            if modality.blocks(&owner, window) {
                return;
            }
            let revealed = match modality.loading().borrow().episodes.shown(Instant::now()) {
                Shown::Indicator { revealed, .. } => revealed,
                _ => Instant::now(),
            };
            let angle = if animate {
                window.request_animation_frame();
                let turned = Instant::now().saturating_duration_since(revealed);
                (turned.as_secs_f32() % PERIOD.as_secs_f32()) / PERIOD.as_secs_f32() * TAU
            } else {
                0.
            };
            // About the glyph's center, in device pixels.
            let scale = window.scale_factor();
            let rotation = TransformationMatrix::unit()
                .translate(bounds.center().scale(scale))
                .rotate(radians(angle))
                .translate(bounds.center().scale(-scale));
            window
                .paint_svg(bounds, GLYPH_PATH.into(), Some(GLYPH), rotation, color, cx)
                .ok();
        },
    )
    .size_full();
    div()
        .id("loading-indicator")
        .role(Role::ProgressIndicator)
        .aria_label(name)
        .a11y_synthetic_children(|tree| tree.parent_node().set_busy())
        .size(reference(SIZE))
        .flex_none()
        .child(glyph)
}

#[cfg(test)]
mod tests;
