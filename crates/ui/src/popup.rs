//! The shared transient frame and open state of menus and pickers (CMP-021,
//! LAY-019, INT-015).
//!
//! A popup is drawn after the rest of its window, so no scroll area clips it,
//! and it is placed below its trigger or at the pointer, moving to the other
//! side or along the edge to stay inside the window. It stays nonmodal: Tab
//! leaves it through the normal focus path, and a press outside closes it.
//! Topmost-surface ordering, nested Escape and modal blocking belong to the
//! overlay owner (F.7).

use std::{cell::Cell, rc::Rc};

use gpui::{
    Anchor, Anchored, App, Bounds, BoxShadow, Context, Deferred, Div, ElementId, FocusHandle,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Point, ScrollHandle,
    Stateful, Styled, Window, anchored, canvas, deferred, div, point, px,
};

use crate::{
    FocusModality, Theme,
    layout::{BORDER, radius, reference},
};

/// How far a popup or tooltip keeps from the window's edges and from its
/// trigger.
pub(crate) const MARGIN: Pixels = px(8.);
const GAP: Pixels = px(6.);
/// Tooltips draw in front of popups, since a hint may belong to a popup's
/// item.
const POPUP_LAYER: usize = 1;
pub(crate) const TOOLTIP_LAYER: usize = 2;

/// An action an item or option runs.
pub(crate) type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// The open state of one menu or picker. Each control keeps it in element
/// state keyed by its id, so its owner passes only content and a callback.
pub(crate) struct Popup {
    pub open: Option<Opening>,
    /// The trigger's or target's bounds when it was last painted.
    pub anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The popup itself, which holds focus after a pointer opens a menu
    /// until the first arrow key.
    pub surface: FocusHandle,
    /// One handle per item or option, by position in the full list.
    pub items: Vec<FocusHandle>,
    pub scroll: ScrollHandle,
}

#[derive(Clone)]
pub(crate) struct Opening {
    /// Where a point-invoked menu opens; otherwise below its anchor.
    pub at: Option<Point<Pixels>>,
    /// Where focus returns when the popup closes without a new destination.
    pub origin: FocusHandle,
    /// Whether the anchor is a trigger that closes the popup itself, so a
    /// press on it is not an outside press.
    pub trigger: bool,
}

impl Popup {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            open: None,
            anchor: Rc::default(),
            surface: cx.focus_handle(),
            items: Vec::new(),
            scroll: ScrollHandle::new(),
        }
    }

    /// The state of the popup opened from the control or target that `owner`
    /// focuses, kept while it renders. Keying by the owner's focus gives each
    /// instance its own popup, such as one context menu per list row.
    pub fn state(owner: &FocusHandle, window: &mut Window, cx: &mut App) -> gpui::Entity<Self> {
        window.use_keyed_state(ElementId::from(owner), cx, |_, cx| Self::new(cx))
    }

    /// Focus handles for `count` items, created as the list grows.
    pub fn handles(&mut self, count: usize, cx: &mut App) -> Vec<FocusHandle> {
        while self.items.len() < count {
            self.items.push(cx.focus_handle());
        }
        self.items[..count].to_vec()
    }
}

/// Opens `popup` and moves focus to the item at `focus`, or to the popup
/// itself, scrolling the item into view.
pub(crate) fn open(
    popup: &gpui::Entity<Popup>,
    opening: Opening,
    focus: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    popup.update(cx, |popup, cx| {
        popup.open = Some(opening);
        popup.scroll.set_offset(point(px(0.), px(0.)));
        let target = match focus {
            Some(index) => {
                popup.scroll.scroll_to_item(index);
                popup.handles(index + 1, cx)[index].clone()
            }
            None => popup.surface.clone(),
        };
        window.focus(&target, cx);
        cx.notify();
    });
}

/// Closes `popup`. With `restore`, focus returns to where it was opened from;
/// otherwise it stays wherever the closing input put it.
pub(crate) fn close(popup: &gpui::Entity<Popup>, restore: bool, window: &mut Window, cx: &mut App) {
    let Some(opening) = popup.update(cx, |popup, cx| {
        cx.notify();
        popup.open.take()
    }) else {
        return;
    };
    if restore {
        window.focus(&opening.origin, cx);
    }
}

/// Tab and Shift+Tab leave an open popup the way they would leave its
/// origin, rather than staying trapped in it (A11Y-011).
pub(crate) fn leave(
    popup: &gpui::Entity<Popup>,
    event: &KeyDownEvent,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(opening) = popup.read(cx).open.clone() else {
        return;
    };
    let surface = popup.read(cx).surface.clone();
    close(popup, true, window, cx);
    modality.keyboard_input(window);
    // The tab order is the last drawn frame's, which still holds the closed
    // popup's own tab stops, such as a picker's search field. They are drawn
    // last, so they follow the window's last control and precede its first.
    for _ in 0..TAB_STOP_LIMIT {
        if event.keystroke.modifiers.shift {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        if !surface.contains_focused(window, cx) {
            return;
        }
    }
    window.focus(&opening.origin, cx);
}

/// More tab stops than any popup has.
const TAB_STOP_LIMIT: usize = 8;

/// Closes `popup` while its control is unavailable, so none of its items
/// can act (CMP-020). Focus inside it returns to the control, which keeps
/// focus it already holds.
pub(crate) fn dismiss(popup: &gpui::Entity<Popup>, window: &mut Window, cx: &mut App) {
    let Some(opening) = popup.update(cx, |popup, _| popup.open.take()) else {
        return;
    };
    if popup.read(cx).surface.contains_focused(window, cx) {
        window.focus(&opening.origin, cx);
    }
}

/// The keys of an open menu or select list: Escape closes it and returns
/// focus, Tab leaves it, and the arrow keys, Home and End move through
/// `reachable` with wrap. Every key stops here, so none reaches the window's
/// commands or the controls behind the popup.
pub(crate) fn list_keys(
    popup: &gpui::Entity<Popup>,
    handles: Rc<[FocusHandle]>,
    reachable: Rc<[usize]>,
    modality: &FocusModality,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    let popup = popup.clone();
    let modality = modality.clone();
    move |event, window, cx| {
        cx.stop_propagation();
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                modality.keyboard_input(window);
                close(&popup, true, window, cx);
            }
            "tab" => leave(&popup, event, &modality, window, cx),
            _ if event.keystroke.modifiers.modified() => {}
            _ => {
                let current = handles.iter().position(|focus| focus.is_focused(window));
                if let Some(Next::Item(next)) = step(key, &reachable, current, Ends::Wrap) {
                    modality.keyboard_input(window);
                    popup.read(cx).scroll.scroll_to_item(next);
                    window.focus(&handles[next], cx);
                }
            }
        }
    }
}

/// How an arrow key moves through a list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ends {
    /// Past either end, focus wraps to the other.
    Wrap,
    /// Focus stops at either end.
    Stop,
}

/// The item an arrow, Home or End key moves to among `items`, which lists the
/// positions of the items keyboard focus may reach. `current` is the focused
/// item's position, if any. `None` means the key is not a navigation key.
pub(crate) fn step(key: &str, items: &[usize], current: Option<usize>, ends: Ends) -> Option<Next> {
    let (first, last) = (*items.first()?, *items.last()?);
    let at = current.and_then(|current| items.iter().position(|&item| item == current));
    let next = match (key, at) {
        ("home", _) => first,
        ("end", _) => last,
        ("down", None) => first,
        ("up", None) => last,
        ("down", Some(at)) => match items.get(at + 1) {
            Some(&item) => item,
            None if ends == Ends::Wrap => first,
            None => last,
        },
        ("up", Some(0)) if ends == Ends::Stop => return Some(Next::Before),
        ("up", Some(0)) => last,
        ("up", Some(at)) => items[at - 1],
        _ => return None,
    };
    Some(Next::Item(next))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Item(usize),
    /// Up from the first item of a list that stops at its ends.
    Before,
}

/// Records the bounds of the element it is placed in, each time it paints.
/// The popup anchors to them, and a change while it is open draws again, so
/// a moved or resized trigger never leaves its popup behind.
pub(crate) fn measure(anchor: &Rc<Cell<Option<Bounds<Pixels>>>>, open: bool) -> impl IntoElement {
    let anchor = Rc::clone(anchor);
    canvas(
        move |bounds, window, _| {
            if anchor.replace(Some(bounds)) != Some(bounds) && open {
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The shared frame of an open popup: a raised surface with a boundary and
/// elevation that scrolls when its content is taller than the window allows.
/// It takes the presses inside it, and a press outside it closes `popup`.
pub(crate) fn frame(
    id: &'static str,
    popup: &gpui::Entity<Popup>,
    theme: &Theme,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let c = &theme.colors;
    let state = popup.read(cx);
    let trigger = state.open.as_ref().is_some_and(|opening| opening.trigger);
    let anchor = state.anchor.get();
    let outside = popup.clone();
    let shadow = if c.contrast {
        Vec::new()
    } else {
        vec![BoxShadow {
            color: gpui::black().opacity(if theme.dark { 0.38 } else { 0.18 }),
            offset: point(px(0.), px(18.)),
            blur_radius: px(50.),
            spread_radius: px(0.),
            inset: false,
        }]
    };
    div()
        .id(id)
        .occlude()
        .flex()
        .flex_col()
        .min_w(reference(188.))
        .max_w(reference(360.))
        .max_h(window.viewport_size().height - MARGIN * 2.)
        .p(reference(5.))
        .border(BORDER)
        .border_color(c.divider)
        .rounded(radius::MENU)
        .bg(c.popup)
        .text_color(c.text)
        .shadow(shadow)
        .on_mouse_down_out(move |event, window, cx| {
            // A trigger's own press closes its popup through its click.
            if trigger && anchor.is_some_and(|anchor| anchor.contains(&event.position)) {
                return;
            }
            close(&outside, false, window, cx);
        })
}

/// Places an open popup's frame in front of the window: below its anchor,
/// above it when there is more room there, or at the invoking point, and
/// always inside the window.
pub(crate) fn place(frame: impl IntoElement, popup: &Popup) -> impl IntoElement {
    let at = popup.open.as_ref().and_then(|opening| opening.at);
    let placed = match (at, popup.anchor.get()) {
        (Some(at), _) => anchored().position(at),
        (None, Some(anchor)) => below(anchor, false),
        (None, None) => anchored(),
    };
    in_front(placed, POPUP_LAYER, frame)
}

/// Below `anchor`, aligned to its left edge or centered on it, or above it
/// when there is more room there.
pub(crate) fn below(anchor: Bounds<Pixels>, centered: bool) -> Anchored {
    let (corner, own) = if centered {
        (Anchor::BottomCenter, Anchor::TopCenter)
    } else {
        (Anchor::BottomLeft, Anchor::TopLeft)
    };
    anchored()
        .attach(anchor, corner)
        .anchor(own)
        .offset(point(px(0.), GAP))
}

/// Draws `child` at `placed` after the rest of the window, so no scroll area
/// clips it, always inside the window.
pub(crate) fn in_front(placed: Anchored, layer: usize, child: impl IntoElement) -> Deferred {
    deferred(placed.snap_to_window_with_margin(MARGIN).child(child)).with_priority(layer)
}

#[cfg(test)]
mod tests {
    use super::{Ends, Next, step};

    #[test]
    fn navigation_skips_unreachable_items_and_stops_or_wraps_at_the_ends() {
        // Item 1 cannot take focus.
        let items = [0, 2, 3];
        assert_eq!(
            step("down", &items, Some(0), Ends::Wrap),
            Some(Next::Item(2))
        );
        assert_eq!(step("up", &items, Some(2), Ends::Wrap), Some(Next::Item(0)));
        assert_eq!(
            step("down", &items, Some(3), Ends::Wrap),
            Some(Next::Item(0))
        );
        assert_eq!(step("up", &items, Some(0), Ends::Wrap), Some(Next::Item(3)));
        assert_eq!(
            step("down", &items, Some(3), Ends::Stop),
            Some(Next::Item(3))
        );
        assert_eq!(step("up", &items, Some(0), Ends::Stop), Some(Next::Before));
        assert_eq!(
            step("home", &items, Some(3), Ends::Stop),
            Some(Next::Item(0))
        );
        assert_eq!(step("end", &items, None, Ends::Stop), Some(Next::Item(3)));
        // From the popup itself or an item no longer shown, arrows enter at
        // an end.
        assert_eq!(step("down", &items, None, Ends::Wrap), Some(Next::Item(0)));
        assert_eq!(step("up", &items, Some(1), Ends::Wrap), Some(Next::Item(3)));
        assert_eq!(step("z", &items, Some(0), Ends::Wrap), None);
        assert_eq!(step("down", &[], None, Ends::Wrap), None);
    }
}
