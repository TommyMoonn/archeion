//! The shared transient frame and open state of menus and pickers (CMP-021,
//! CMP-022, LAY-019, INT-012, INT-015).
//!
//! A popup is drawn after the rest of its window, so no scroll area clips it,
//! and it is placed below its trigger or at the pointer, moving to the other
//! side or along the edge to stay inside the window. It stays nonmodal: Tab
//! leaves it through the normal focus path, and it closes when a press or a
//! wheel turn lands outside it, when focus leaves it or when its window is
//! deactivated. A popup opened inside a dialog belongs to that dialog: its
//! keys reach it first, so Escape closes it before the dialog, and it adds
//! no backdrop of its own.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Anchor, Anchored, App, Bounds, BoxShadow, Context, Deferred, Div, Edges, ElementId,
    FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Point,
    ScrollEvent, Stateful, Styled, Subscription, Window, anchored, canvas, deferred, div, point,
    px,
};

use crate::{
    FocusModality, Theme,
    layout::{BORDER, radius, reference},
    motion, overlay,
    scroll::{Scroll, region},
};

/// How far a popup or tooltip keeps from the window's edges and from its
/// trigger.
pub(crate) const MARGIN: Pixels = px(8.);
pub(crate) const GAP: Pixels = px(6.);
/// Popups draw in front of dialogs, which may own them, and tooltips in front
/// of popups, since a hint may belong to a popup's item. The order only
/// paints; ownership comes from the focus tree.
const POPUP_LAYER: usize = 2;
pub(crate) const TOOLTIP_LAYER: usize = 3;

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
    pub scroll: Scroll,
    /// A popover's first control, which takes focus once it opens.
    pub initial: Option<FocusHandle>,
    /// The frame's place in the latest frame's paint order of popups.
    order: Rc<Cell<usize>>,
    /// A press on the trigger is in progress. The press moves focus to the
    /// trigger, which must not close the popup before the trigger's own
    /// click closes it; otherwise the click would open it again.
    trigger_press: bool,
    /// Closes the popup when focus leaves it or its window is deactivated,
    /// while it is open.
    blur: Option<Subscription>,
    entry: motion::Entry,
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
            scroll: Scroll::default(),
            initial: None,
            order: Rc::default(),
            trigger_press: false,
            blur: None,
            entry: motion::Entry::default(),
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
/// itself, showing the item.
pub(crate) fn open(
    popup: &gpui::Entity<Popup>,
    opening: Opening,
    focus: Option<usize>,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
) {
    let entity = popup.downgrade();
    popup.update(cx, |popup, cx| {
        if popup.open.is_none() {
            popup.entry = motion::Entry::start();
        }
        popup.open = Some(opening);
        popup.trigger_press = false;
        popup.scroll.handle.set_offset(point(px(0.), px(0.)));
        // Focus leaving the popup closes it where focus went, so a closed
        // popup never pulls focus back (A11Y-016). Deactivating the window
        // closes it too (INT-012), with focus back on its origin for when
        // the window returns.
        popup.blur = Some(
            window.on_focus_out(&popup.surface, cx, move |_, window, cx| {
                // Focus listeners run while the frame finishes drawing, when
                // a change cannot ask for another frame; closing after it
                // can.
                let entity = entity.clone();
                window.defer(cx, move |window, cx| {
                    if let Some(popup) = entity.upgrade()
                        && !popup.read(cx).trigger_press
                    {
                        close(&popup, !window.is_window_active(), window, cx);
                    }
                });
            }),
        );
        let target = match focus {
            Some(index) => {
                let item = popup.handles(index + 1, cx)[index].clone();
                // However it opened, the popup shows the focused item.
                modality.reveals().borrow_mut().request(&item);
                item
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
        popup.blur = None;
        popup.trigger_press = false;
        popup.open.take()
    }) else {
        return;
    };
    if restore {
        window.focus(&opening.origin, cx);
    }
}

/// Tab and Shift+Tab leave an open popup the way they would leave its
/// origin, rather than staying trapped in it (A11Y-011), and stay inside a
/// dialog that owns it.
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
    // popup's own tab stops, such as a picker's search field.
    overlay::step(
        modality,
        !event.keystroke.modifiers.shift,
        Some(&surface),
        window,
        cx,
    );
    let stayed = window.focused(cx).is_none_or(|focused| {
        surface.contains(&focused, window) || modality.blocks(&focused, window)
    });
    if stayed {
        window.focus(&opening.origin, cx);
    }
}

/// Closes `popup` while its control is unavailable, so none of its items
/// can act (CMP-020). Focus inside it returns to the control, which keeps
/// focus it already holds.
pub(crate) fn dismiss(popup: &gpui::Entity<Popup>, window: &mut Window, cx: &mut App) {
    let Some(opening) = popup.update(cx, |popup, _| {
        popup.blur = None;
        popup.open.take()
    }) else {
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
            "escape" => close(&popup, true, window, cx),
            "tab" => leave(&popup, event, &modality, window, cx),
            _ if event.keystroke.modifiers.modified() => {}
            _ => {
                let current = handles.iter().position(|focus| focus.is_focused(window));
                if let Some(Next::Item(next)) = step(key, &reachable, current, Ends::Wrap) {
                    modality.keyboard_input(window);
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
/// elevation, holding a [`list`] that scrolls when its content is taller than
/// the window allows. It takes the presses inside it, and a press outside it
/// closes `popup`.
pub(crate) fn frame(
    id: &'static str,
    popup: &gpui::Entity<Popup>,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let c = &theme.colors;
    let state = popup.read(cx);
    let trigger = state.open.as_ref().is_some_and(|opening| opening.trigger);
    let anchor = state.anchor.get();
    let outside = popup.clone();
    let claim = modality.clone();
    let order = state.order.clone();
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
        .max_h(modality.content_size(window).height - MARGIN * 2.)
        .border(BORDER)
        .border_color(c.divider)
        .rounded(radius::MENU)
        .bg(c.popup)
        .text_color(c.text)
        .shadow(shadow)
        .opacity(state.entry.shown(motion::FAST, theme.animate, window))
        .on_mouse_down_out({
            let outside = outside.clone();
            move |event, window, cx| {
                // A trigger's own press closes its popup through its click.
                if trigger && anchor.is_some_and(|anchor| anchor.contains(&event.position)) {
                    outside.update(cx, |popup, _| popup.trigger_press = true);
                    return;
                }
                if overlay::in_later_popup(&claim, order.get(), event.position) {
                    return;
                }
                claim.claim_press();
                close(&outside, false, window, cx);
            }
        })
        .on_mouse_up(gpui::MouseButton::Left, {
            let popup = outside.clone();
            move |_: &gpui::MouseUpEvent, window: &mut Window, cx: &mut App| {
                // A trigger press released over the popup is no click
                // either; focus already left the popup for the trigger.
                if popup.read(cx).trigger_press {
                    close(&popup, false, window, cx);
                }
            }
        })
        .on_mouse_up_out(gpui::MouseButton::Left, {
            let popup = outside.clone();
            move |event: &gpui::MouseUpEvent, window: &mut Window, cx: &mut App| {
                // A press that began on the trigger and ended elsewhere is
                // no click, so nothing else closes the popup it left open.
                let off_trigger = !anchor.is_some_and(|anchor| anchor.contains(&event.position));
                if off_trigger && popup.read(cx).trigger_press {
                    close(&popup, false, window, cx);
                }
            }
        })
        .child({
            let order = state.order.clone();
            let modality = modality.clone();
            canvas(
                move |bounds, _, _| order.set(overlay::paint_popup(&modality, bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        })
}

/// The scrolling list of a popup's items, with the scrollbar inside the
/// frame's boundary.
pub(crate) fn list(
    id: &'static str,
    popup: &gpui::Entity<Popup>,
    theme: &Theme,
    modality: &FocusModality,
    cx: &App,
    items: impl IntoElement,
) -> Stateful<Div> {
    region(
        div().id(id).flex_shrink(1.).min_h_0().p(PADDING),
        &popup.read(cx).scroll,
        theme,
        modality,
        items,
    )
}

/// The space between a popup's boundary and its items.
pub(crate) const PADDING: gpui::Rems = reference(4.);

/// Places an open popup's frame in front of the window: below its anchor,
/// above it when there is more room there, or at the invoking point, and
/// always inside the window.
///
/// A wheel turn outside it closes it, since the content it belongs to may
/// scroll away beneath it; focus inside it returns to its origin.
pub(crate) fn place(
    frame: impl IntoElement,
    popup: &gpui::Entity<Popup>,
    modality: &FocusModality,
    cx: &App,
) -> impl IntoElement {
    let state = popup.read(cx);
    let at = state.open.as_ref().and_then(|opening| opening.at);
    let placed = match (at, state.anchor.get()) {
        (Some(at), _) => anchored().position(at),
        (None, Some(anchor)) => below(anchor, false),
        (None, None) => anchored(),
    };
    let order = state.order.clone();
    let popup = popup.clone();
    let modality_for_wheel = modality.clone();
    let wheel = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let popup = popup.clone();
            let order = order.clone();
            let modality = modality_for_wheel.clone();
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase.bubble()
                    && !bounds.contains(&event.position)
                    && !overlay::in_later_popup(&modality, order.get(), event.position)
                {
                    let inside = popup.read(cx).surface.contains_focused(window, cx);
                    close(&popup, inside, window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    in_front(
        placed,
        POPUP_LAYER,
        modality,
        div().relative().child(frame).child(wheel),
    )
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
/// clips it, always inside the window and clear of its title bar, whose
/// caption controls stay usable (CMP-021).
pub(crate) fn in_front(
    placed: Anchored,
    layer: usize,
    modality: &FocusModality,
    child: impl IntoElement,
) -> Deferred {
    deferred(
        placed
            .snap_to_window_with_margin(margins(modality))
            .child(child),
    )
    .with_priority(layer)
}

/// How far a popup keeps from each window edge, clear of the title bar.
pub(crate) fn margins(modality: &FocusModality) -> Edges<Pixels> {
    Edges {
        top: modality.chrome() + MARGIN,
        ..Edges::all(MARGIN)
    }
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
