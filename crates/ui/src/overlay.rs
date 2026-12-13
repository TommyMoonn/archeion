//! A window's one owner of blocking surfaces, focus restoration and region
//! navigation (FE-017, A11Y-014–A11Y-017, INT-011, INT-016, INT-017).
//!
//! Each window has its own owner, kept with its [`FocusModality`]; nothing is
//! shared across windows. Transient surfaces nest in the element and focus
//! tree of their owner: a menu or select opened inside a dialog belongs to
//! the dialog, and a key reaches the innermost surface holding focus first.
//! So Escape closes only the topmost surface, and a blocking dialog consumes
//! every key that reaches it, keeping window commands and the content behind
//! it from acting.
//!
//! Dialogs register while they are drawn. After each frame the owner
//! compares them with the previous frame's: a dialog that appeared takes
//! focus from where it was opened, and a dialog that disappeared while focus
//! was still inside returns it to its origin, or to its owning region when
//! the origin is gone. An action that moved focus elsewhere when it closed
//! the dialog keeps that destination.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    App, Bounds, Div, FocusHandle, InteractiveElement, ParentElement, Pixels, Point, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, accesskit::ActionData,
    canvas,
};

use crate::FocusModality;

/// A blocking surface as drawn in one frame.
#[derive(Clone)]
pub(crate) struct Modal {
    /// The surface itself, which contains its controls and owned popups.
    pub focus: FocusHandle,
    /// What takes focus when it opens (A11Y-014).
    pub initial: FocusHandle,
    /// The owning region, which takes focus when the origin is gone
    /// (A11Y-015).
    pub fallback: FocusHandle,
}

/// A dialog as the last settle saw it.
struct Open {
    modal: Modal,
    /// What held focus when it opened.
    origin: Option<FocusHandle>,
    /// What held focus inside it at the last settle.
    inside: FocusHandle,
}

#[derive(Default)]
pub(crate) struct Overlays {
    /// Counts the frames the window renders.
    frame: u64,
    /// Blocking surfaces by the frame that drew them, bottom first. Only the
    /// last two frames are kept: the latest complete one and the one being
    /// drawn.
    modals: Vec<(u64, Modal)>,
    /// Navigation regions by the frame that drew them, in reading order.
    regions: Vec<(u64, FocusHandle)>,
    /// Popup frames by the frame that drew them, in paint order. A popup
    /// opened from inside another paints after it.
    popups: Vec<(u64, Bounds<Pixels>)>,
    open: Vec<Open>,
    /// The window root's focus, which contains everything the window draws.
    root: Option<FocusHandle>,
    /// When the shared backdrop of the current blocking stack appeared. A
    /// dialog replaced by another in the same frame keeps it (INT-016).
    backdrop: Option<crate::motion::Entry>,
    retiring: Option<FocusHandle>,
    settling: bool,
    /// Whether the press under way closed a popup, which is all it does: a
    /// backdrop beneath does not also dismiss its dialog (topmost first).
    claimed: bool,
}

pub(crate) type Owner = Rc<RefCell<Overlays>>;

impl Overlays {
    /// Starts a frame; called while the window's root renders.
    pub(crate) fn frame(&mut self) {
        self.frame += 1;
        self.retiring = None;
        let previous = self.frame - 1;
        self.modals.retain(|(frame, _)| *frame >= previous);
        self.regions.retain(|(frame, _)| *frame >= previous);
        self.popups.retain(|(frame, _)| *frame >= previous);
    }

    /// The blocking surfaces of the latest complete frame, bottom first.
    fn latest(&self) -> impl DoubleEndedIterator<Item = &Modal> {
        let frame = self.frame;
        self.modals
            .iter()
            .filter(move |(drawn, _)| *drawn == frame)
            .map(|(_, modal)| modal)
    }

    fn top(&self) -> Option<&Modal> {
        self.latest().next_back()
    }
}

impl FocusModality {
    /// Whether a blocking surface that does not contain `focus` is open, so
    /// the control `focus` focuses must not act or take focus, whatever the
    /// input method (INT-012). Pointer input never reaches it under the
    /// backdrop and keyboard focus stays in the surface; this keeps
    /// assistive-technology actions from reaching it too.
    pub(crate) fn blocks(&self, focus: &FocusHandle, window: &Window) -> bool {
        let owner = self.overlays();
        let overlays = owner.borrow();
        overlays
            .retiring
            .as_ref()
            .is_some_and(|panel| panel.contains(focus, window))
            || overlays
                .top()
                .is_some_and(|top| !top.focus.contains(focus, window))
    }

    /// The blocking surfaces of the latest frame, bottom first. While a
    /// frame paints, they are that frame's.
    pub(crate) fn blocking_stack(&self) -> Vec<FocusHandle> {
        self.overlays()
            .borrow()
            .latest()
            .map(|modal| modal.focus.clone())
            .collect()
    }

    /// Whether a blocking surface is open.
    pub(crate) fn blocking(&self) -> bool {
        self.overlays().borrow().top().is_some()
    }

    /// Records that the press under way closed a popup.
    pub(crate) fn claim_press(&self) {
        self.overlays().borrow_mut().claimed = true;
    }

    /// Whether the press under way closed a popup, and forgets it for the
    /// next press.
    pub(crate) fn take_claim(&self) -> bool {
        std::mem::take(&mut self.overlays().borrow_mut().claimed)
    }

    /// Wraps an assistive-technology action listener of the control that
    /// `focus` focuses so it does nothing while a blocking surface excludes
    /// the control.
    pub fn guard(
        &self,
        focus: &FocusHandle,
        listener: impl Fn(Option<&ActionData>, &mut Window, &mut App) + 'static,
    ) -> impl Fn(Option<&ActionData>, &mut Window, &mut App) + 'static {
        let modality = self.clone();
        let focus = focus.clone();
        move |data, window, cx| {
            if !modality.blocks(&focus, window) {
                listener(data, window, cx);
            }
        }
    }
}

/// Records the bounds of a popup frame as it paints and returns its place
/// in the frame's paint order.
pub(crate) fn paint_popup(modality: &FocusModality, bounds: Bounds<Pixels>) -> usize {
    let owner = modality.overlays();
    let mut overlays = owner.borrow_mut();
    let frame = overlays.frame;
    let order = overlays
        .popups
        .iter()
        .filter(|(drawn, _)| *drawn == frame)
        .count();
    overlays.popups.push((frame, bounds));
    order
}

/// Whether `position` lies in a popup painted after the one at `order` in
/// the latest frame. Only a popup opened from inside it can be open then,
/// such as a select in a popover, so the press is not outside it.
pub(crate) fn in_later_popup(
    modality: &FocusModality,
    order: usize,
    position: Point<Pixels>,
) -> bool {
    let owner = modality.overlays();
    let overlays = owner.borrow();
    let frame = overlays.frame;
    overlays
        .popups
        .iter()
        .filter(|(drawn, _)| *drawn == frame)
        .skip(order + 1)
        .any(|(_, bounds)| bounds.contains(&position))
}

/// Keep the departing drawer out of keyboard and accessibility navigation
/// while its contents are still drawn.
pub(crate) fn retire(modality: &FocusModality, focus: FocusHandle) {
    modality.overlays().borrow_mut().retiring = Some(focus);
}

/// Only the bottom of the blocking stack draws the shared backdrop.
pub(crate) fn register(
    modality: &FocusModality,
    modal: Modal,
    progress: Option<f32>,
    animate: bool,
    window: &Window,
    cx: &mut App,
) -> Option<f32> {
    let owner = modality.overlays();
    let mut overlays = owner.borrow_mut();
    let frame = overlays.frame;
    let bottom = !overlays.modals.iter().any(|(drawn, _)| *drawn == frame);
    overlays.modals.push((frame, modal));
    schedule(&owner, &mut overlays, window, cx);
    bottom.then(|| {
        let backdrop = overlays
            .backdrop
            .get_or_insert_with(crate::motion::Entry::start);
        progress.unwrap_or_else(|| backdrop.shown(crate::motion::EMPHASIZED, animate, window))
    })
}

/// Settles focus once the frame being drawn is complete and the blocking
/// surfaces it drew are known. It runs before the window handles any
/// further input, so no key reaches a control the frame no longer draws or
/// one a new dialog blocks.
fn schedule(owner: &Owner, overlays: &mut Overlays, window: &Window, cx: &mut App) {
    if overlays.settling {
        return;
    }
    overlays.settling = true;
    let owner = Rc::clone(owner);
    window.defer(cx, move |window, cx| settle(&owner, window, cx));
}

/// Moves focus into a dialog that opened, keeps it inside the topmost one,
/// and returns it from dialogs that closed.
fn settle(owner: &Owner, window: &mut Window, cx: &mut App) {
    let (latest, open, root, retiring) = {
        let mut overlays = owner.borrow_mut();
        overlays.settling = false;
        let latest: Vec<Modal> = overlays.latest().cloned().collect();
        if latest.is_empty() {
            overlays.backdrop = None;
        }
        let open = std::mem::take(&mut overlays.open);
        (
            latest,
            open,
            overlays.root.clone(),
            overlays.retiring.clone(),
        )
    };
    // Whether the latest frame drew `focus`.
    let drawn = |focus: &FocusHandle, window: &Window| {
        root.as_ref()
            .is_some_and(|root| root.contains(focus, window))
            && !retiring
                .as_ref()
                .is_some_and(|panel| panel.contains(focus, window))
    };
    let (mut open, closed): (Vec<Open>, Vec<Open>) = open
        .into_iter()
        .partition(|open| latest.iter().any(|now| now.focus == open.modal.focus));
    if let Some(bottom) = closed.first() {
        // Focus an action moved to a destination that is drawn stays there
        // (A11Y-015). Otherwise it was inside the closed dialogs, or was
        // given to something they took with them: it returns to where the
        // lowest of them was opened from, or to its owning region when that
        // control is gone.
        let kept = window
            .focused(cx)
            .is_some_and(|focused| drawn(&focused, window));
        if !kept {
            let target = bottom
                .origin
                .iter()
                .chain([&bottom.modal.fallback])
                .chain(root.as_ref())
                .find(|target| drawn(target, window))
                .cloned();
            if let Some(target) = target {
                window.focus(&target, cx);
            }
        }
    }
    for modal in &latest {
        if open.iter().any(|open| open.modal.focus == modal.focus) {
            continue;
        }
        // A nonmodal panel becoming modal can already own focus. Preserve
        // that control instead of restarting its focus lifecycle.
        let focused = window.focused(cx);
        let inside = focused
            .as_ref()
            .filter(|focus| modal.focus.contains(focus, window));
        let origin = focused
            .as_ref()
            .filter(|focus| !modal.focus.contains(focus, window))
            .cloned();
        let initial = inside.cloned().unwrap_or_else(|| {
            if modal.focus.contains(&modal.initial, window) {
                modal.initial.clone()
            } else {
                modal.focus.clone()
            }
        });
        window.focus(&initial, cx);
        open.push(Open {
            modal: modal.clone(),
            origin,
            inside: initial,
        });
    }
    // Focus taken outside the topmost dialog, as by an assistive
    // technology, returns inside it.
    if let Some(top) = open.last_mut() {
        match window.focused(cx) {
            Some(focused) if top.modal.focus.contains(&focused, window) => top.inside = focused,
            _ => {
                if !top.modal.focus.contains(&top.inside, window) {
                    top.inside = if top.modal.focus.contains(&top.modal.initial, window) {
                        top.modal.initial.clone()
                    } else {
                        top.modal.focus.clone()
                    };
                }
                window.focus(&top.inside, cx);
            }
        }
    }
    owner.borrow_mut().open = open;
}

/// Moves focus to the next or previous tab stop that lies inside the topmost
/// blocking surface, if one is open, and outside `skip`, such as a closing
/// popup whose stops the last frame still holds.
pub(crate) fn step(
    modality: &FocusModality,
    forward: bool,
    skip: Option<&FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    let start = window.focused(cx);
    for _ in 0..STEP_LIMIT {
        if forward {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        let Some(focused) = window.focused(cx) else {
            return;
        };
        let skipped = skip.is_some_and(|skip| skip.contains(&focused, window));
        if !skipped && !modality.blocks(&focused, window) {
            return;
        }
        if Some(&focused) == start.as_ref() {
            return;
        }
    }
    // No permitted stop: focus stays where it was.
    if let Some(start) = start {
        window.focus(&start, cx);
    }
}

/// More tab stops than a window has.
const STEP_LIMIT: usize = 4096;

/// Marks `element` as a major region of its window, named `label`, that F6
/// and Shift+F6 reach without tabbing through its controls (A11Y-017).
/// `focus` must be tracked by nothing else.
pub fn region(
    element: Stateful<Div>,
    label: impl Into<SharedString>,
    focus: &FocusHandle,
    modality: &FocusModality,
) -> Stateful<Div> {
    let owner = modality.overlays();
    let handle = focus.clone();
    element
        .track_focus(focus)
        .role(Role::Region)
        .aria_label(label)
        .child(
            canvas(
                move |_, _, _| {
                    let mut overlays = owner.borrow_mut();
                    let frame = overlays.frame;
                    overlays.regions.push((frame, handle.clone()));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
}

/// F6 and Shift+F6 move focus to the first control of the next or previous
/// region, wrapping, and skipping regions without one. They do nothing while
/// a blocking surface is open, which consumes its own keys.
pub(crate) fn next_region(
    modality: &FocusModality,
    forward: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let regions: Vec<FocusHandle> = {
        let owner = modality.overlays();
        let overlays = owner.borrow();
        if overlays.top().is_some() {
            return false;
        }
        let frame = overlays.frame;
        overlays
            .regions
            .iter()
            .filter(|(drawn, _)| *drawn == frame)
            .map(|(_, region)| region.clone())
            .collect()
    };
    if regions.is_empty() {
        return false;
    }
    let focused = window.focused(cx);
    let current = focused.as_ref().and_then(|focused| {
        regions
            .iter()
            .position(|region| region.contains(focused, window))
    });
    let count = regions.len();
    for offset in 1..=count {
        let index = match (current, forward) {
            (Some(current), true) => (current + offset) % count,
            (Some(current), false) => (current + count - offset) % count,
            (None, true) => offset - 1,
            (None, false) => count - offset,
        };
        let region = &regions[index];
        window.focus(region, cx);
        window.focus_next(cx);
        if window
            .focused(cx)
            .is_some_and(|focused| focused != *region && region.contains(&focused, window))
        {
            return true;
        }
    }
    // No region has a control: focus stays where it was.
    if let Some(focused) = focused {
        window.focus(&focused, cx);
    }
    true
}

/// Gives the window root the owner's frame count and region keys. `focus`
/// is the root's own focus.
pub(crate) fn track(
    modality: &FocusModality,
    root: Stateful<Div>,
    focus: &FocusHandle,
) -> Stateful<Div> {
    let owner = modality.overlays();
    {
        let mut overlays = owner.borrow_mut();
        overlays.frame();
        overlays.root = Some(focus.clone());
    }
    let keys = modality.clone();
    // A frame drawn while a dialog is open may be the one that closes it.
    let watch = canvas(
        move |_, window, cx| {
            let mut overlays = owner.borrow_mut();
            if !overlays.open.is_empty() {
                schedule(&owner, &mut overlays, window, cx);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0();
    root.child(watch).on_key_down(move |event, window, cx| {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if keystroke.key == "tab" && keys.overlays().borrow().retiring.is_some() && !keys.blocking()
        {
            step(&keys, !modifiers.shift, None, window, cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key != "f6" || modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        if next_region(&keys, !modifiers.shift, window, cx) {
            keys.keyboard_input(window);
            cx.stop_propagation();
        }
    })
}
