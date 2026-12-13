//! Action menus opened from a trigger or at an invoking point (CMP-019,
//! A11Y-011, INT-015).

use std::rc::Rc;

use gpui::{
    AccessibleAction, App, Div, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    Keystroke, MouseButton, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, accesskit::HasPopup, div, prelude::FluentBuilder,
};

use crate::{
    Availability, Control, ControlSize, FocusModality, IconRole, Theme, TypeRole, Typography,
    controls::{Look, Paint, Ring, activatable, base, glyph, transparent},
    layout::{BORDER, radius, reference},
    popup::{self, Opening, Popup},
    tooltip::Hint,
};

/// One action of a menu. The menu shows only the actions its owner passes,
/// and activating one runs exactly that action.
pub struct MenuItem {
    id: &'static str,
    label: SharedString,
    icon: Option<IconRole>,
    availability: Availability,
    destructive: bool,
    run: popup::Run,
}

impl MenuItem {
    pub fn new(
        id: &'static str,
        label: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id,
            label: label.into(),
            icon: None,
            availability: Availability::Available,
            destructive: false,
            run: Rc::new(run),
        }
    }

    pub fn icon(mut self, icon: IconRole) -> Self {
        self.icon = Some(icon);
        self
    }

    /// An unavailable item is skipped by the arrow keys; a blocked item stays
    /// reachable so its reason can be read, but does nothing (A11Y-011).
    pub fn availability(mut self, availability: Availability) -> Self {
        self.availability = availability;
        self
    }

    /// An action that removes or discards something, shown distinctly.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

/// A menu: its accessible name and its actions, in groups of genuinely
/// related actions that a separator divides.
pub struct Menu {
    pub label: SharedString,
    pub groups: Vec<Vec<MenuItem>>,
}

/// A regular icon action or a compact overflow action over artwork.
pub enum MenuTrigger {
    Icon(IconRole),
    Overlay,
}

impl From<IconRole> for MenuTrigger {
    fn from(icon: IconRole) -> Self {
        Self::Icon(icon)
    }
}

/// An icon button that opens `menu` below itself.
///
/// A pointer press opens the menu with focus on the menu itself; Enter,
/// Space or Down opens it on the first action it can reach and Up on the
/// last. Arrow keys, Home and End move between actions, Enter or Space runs
/// one, Escape closes the menu and Tab leaves it; either way focus returns to
/// the button first. Pressing the button again or anywhere outside the menu
/// closes it.
pub fn menu_button(
    control: Control,
    icon: impl Into<MenuTrigger>,
    menu: Menu,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let c = &theme.colors;
    let popup = Popup::state(control.focus, window, cx);
    let available = control.availability == Availability::Available;
    if !available {
        popup::dismiss(&popup, window, cx);
    }
    let is_open = popup.read(cx).open.is_some();
    let unavailable = !available;
    let trigger = control.focus.clone();
    let reachable = reachable(&menu);
    let (icon, size, look) = match icon.into() {
        MenuTrigger::Icon(icon) => (
            icon,
            ControlSize::Standard,
            Look {
                rest: Paint::new(transparent(), c.quiet_line, c.muted),
                hover: Paint::new(c.hover, c.quiet_line, c.text_strong),
                pressed: Paint::new(c.pressed, c.quiet_line, c.text_strong),
            },
        ),
        MenuTrigger::Overlay => {
            let (fill, line) = if c.contrast {
                (c.canvas, c.line)
            } else {
                (c.utility_chrome.opacity(0.88), c.text.opacity(0.11))
            };
            let face = if is_open {
                Paint::new(c.raised, line, c.raised_text)
            } else {
                Paint::new(fill, line, c.text)
            };
            (
                IconRole::More,
                ControlSize::Compact,
                Look {
                    rest: face,
                    hover: face,
                    pressed: Paint::new(c.pressed, line, c.text_strong),
                },
            )
        }
    };
    let opening = Opening {
        at: None,
        origin: trigger.clone(),
        trigger: true,
    };
    let hint = if is_open { Hint::Held } else { Hint::Name };
    let base = base(
        control,
        Role::Button,
        true,
        hint,
        theme,
        modality,
        window,
        |node| node.set_has_popup(HasPopup::Menu),
    );
    let element = activatable(base, look, Ring::Outside, theme, {
        let popup = popup.clone();
        let opening = opening.clone();
        let reachable = reachable.clone();
        let modality = modality.clone();
        let trigger = trigger.clone();
        move |window, cx| {
            if popup.read(cx).open.is_some() {
                popup::close(&popup, true, window, cx);
            } else {
                // Enter or Space marked keyboard input; a press did not.
                let keyboard = modality.indicates(&trigger, window);
                let focus = keyboard.then(|| reachable.first().copied()).flatten();
                popup::open(&popup, opening.clone(), focus, &modality, window, cx);
            }
        }
    })
    .flex_none()
    .justify_center()
    .size(size.height())
    .min_h(size.height())
    .aria_expanded(is_open)
    .child(glyph(icon, look, unavailable, theme))
    .child(popup::measure(&popup.read(cx).anchor, is_open));
    let element = if available {
        let keys = {
            let popup = popup.clone();
            let opening = opening.clone();
            let reachable = reachable.clone();
            let modality = modality.clone();
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let focus = match event.keystroke.key.as_str() {
                    "down" => reachable.first(),
                    "up" => reachable.last(),
                    _ => return,
                };
                cx.stop_propagation();
                modality.keyboard_input(window);
                popup::open(
                    &popup,
                    opening.clone(),
                    focus.copied(),
                    &modality,
                    window,
                    cx,
                );
            }
        };
        element
            .on_key_down(keys)
            .on_a11y_action(AccessibleAction::Expand, {
                let popup = popup.clone();
                let guard = modality.clone();
                let modality = modality.clone();
                let reachable = Rc::clone(&reachable);
                guard.guard(&trigger, move |_, window, cx| {
                    modality.set(true, window);
                    popup::open(
                        &popup,
                        opening.clone(),
                        reachable.first().copied(),
                        &modality,
                        window,
                        cx,
                    );
                })
            })
            .on_a11y_action(AccessibleAction::Collapse, {
                let popup = popup.clone();
                modality.guard(&trigger, move |_, window, cx| {
                    popup::close(&popup, true, window, cx)
                })
            })
    } else {
        element
    };
    element.when(is_open, |element| {
        element.child(surface(
            menu, reachable, &popup, theme, modality, window, cx,
        ))
    })
}

/// Lets `target` open `menu` as its context menu: at the pointer on a
/// secondary press, and below itself on Shift+F10 or the Context Menu key
/// while it holds focus, which `focus` must track. Focus returns to the
/// target when the menu closes without running an action. Each target, such
/// as each row of a list, keeps its own menu.
pub fn context_menu(
    target: Stateful<Div>,
    focus: &FocusHandle,
    menu: Menu,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let popup = Popup::state(focus, window, cx);
    let is_open = popup.read(cx).open.is_some();
    let reachable = reachable(&menu);
    let origin = focus.clone();
    let pointer = {
        let popup = popup.clone();
        let origin = origin.clone();
        let modality = modality.clone();
        move |event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let opening = Opening {
                at: Some(event.position),
                origin: origin.clone(),
                trigger: false,
            };
            popup::open(&popup, opening, None, &modality, window, cx);
        }
    };
    let keys = {
        let popup = popup.clone();
        let modality = modality.clone();
        let reachable = Rc::clone(&reachable);
        move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            // Only the target's own focus invokes its menu, not a control
            // nested inside it.
            if !invokes_context_menu(&event.keystroke) || !origin.is_focused(window) {
                return;
            }
            cx.stop_propagation();
            modality.keyboard_input(window);
            let opening = Opening {
                at: None,
                origin: origin.clone(),
                trigger: false,
            };
            popup::open(
                &popup,
                opening,
                reachable.first().copied(),
                &modality,
                window,
                cx,
            );
        }
    };
    // The target positions the measurement that places a keyboard-invoked
    // menu below it.
    target
        .relative()
        .on_mouse_down(MouseButton::Right, pointer)
        .on_key_down(keys)
        .child(popup::measure(&popup.read(cx).anchor, is_open))
        .when(is_open, |target| {
            target.child(surface(
                menu, reachable, &popup, theme, modality, window, cx,
            ))
        })
}

/// Whether a key invokes the focused target's context menu: the Context
/// Menu key alone, or Shift+F10.
pub fn invokes_context_menu(keystroke: &Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    match keystroke.key.as_str() {
        "menu" => !modifiers.modified(),
        "f10" => {
            modifiers.shift
                && !modifiers.control
                && !modifiers.alt
                && !modifiers.platform
                && !modifiers.function
        }
        _ => false,
    }
}

/// The positions of the items keyboard focus may reach: every item except
/// the unavailable ones.
fn reachable(menu: &Menu) -> Rc<[usize]> {
    menu.groups
        .iter()
        .flatten()
        .enumerate()
        .filter(|(_, item)| !matches!(item.availability, Availability::Unavailable(_)))
        .map(|(index, _)| index)
        .collect()
}

/// The open menu, placed by the shared popup frame.
fn surface(
    menu: Menu,
    reachable: Rc<[usize]>,
    popup: &Entity<Popup>,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let c = &theme.colors;
    let count = menu.groups.iter().map(Vec::len).sum();
    let handles: Rc<[FocusHandle]> = popup
        .update(cx, |popup, cx| popup.handles(count, cx))
        .into();
    let with_icons = menu.groups.iter().flatten().any(|item| item.icon.is_some());
    // An item without an icon in a menu with icons leaves an empty slot that
    // reads as a missing glyph (CMP-019).
    debug_assert!(
        !with_icons || menu.groups.iter().flatten().all(|item| item.icon.is_some()),
        "every item of menu {:?} needs an icon once any item has one",
        menu.label,
    );
    let mut index = 0;
    let mut rows = Vec::with_capacity(count);
    for (group, items) in menu.groups.into_iter().enumerate() {
        for (position, item) in items.into_iter().enumerate() {
            let separated = group > 0 && position == 0;
            rows.push(
                div()
                    .id(("menu-item", index))
                    .flex_none()
                    .when(separated, |row| {
                        row.mt(reference(4.))
                            .pt(reference(4.))
                            .border_t(BORDER)
                            .border_color(c.line)
                    })
                    .child(row(
                        item,
                        &handles[index],
                        with_icons,
                        popup,
                        theme,
                        modality,
                        window,
                    )),
            );
            index += 1;
        }
    }
    // An open menu owns the keyboard, so no key reaches the window's
    // commands or the controls behind it.
    let keys = popup::list_keys(popup, handles, reachable, modality);
    let list = popup::list(
        "menu-items",
        popup,
        theme,
        modality,
        cx,
        div().flex().flex_col().children(rows),
    );
    let frame = popup::frame("menu", popup, theme, modality, window, cx)
        .track_focus(&popup.read(cx).surface)
        .role(Role::Menu)
        .aria_label(menu.label)
        .typography(TypeRole::Meta.style(), theme)
        .on_key_down(keys)
        .child(list);
    popup::place(frame, popup, modality, cx)
}

fn row(
    item: MenuItem,
    focus: &FocusHandle,
    with_icon: bool,
    popup: &Entity<Popup>,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
) -> Stateful<Div> {
    let c = &theme.colors;
    let text = if item.destructive {
        c.danger_strong
    } else {
        c.text
    };
    let strong = if item.destructive {
        c.danger_strong
    } else {
        c.text_strong
    };
    let look = Look {
        rest: Paint::new(transparent(), transparent(), text),
        hover: Paint::new(c.hover, transparent(), strong),
        pressed: Paint::new(c.pressed, transparent(), strong),
    };
    let unavailable = item.availability != Availability::Available;
    let label = item.label.clone();
    let control = Control {
        id: item.id,
        label: item.label,
        description: None,
        focus,
        availability: item.availability,
    };
    let base = base(
        control,
        Role::MenuItem,
        false,
        Hint::Reason,
        theme,
        modality,
        window,
        |_| {},
    );
    let popup = popup.clone();
    let run = item.run;
    activatable(base, look, Ring::Inside, theme, move |window, cx| {
        // Focus returns to the origin before the action runs, so an action
        // that opens a dialog or moves focus takes it from there.
        popup::close(&popup, true, window, cx);
        run(window, cx);
    })
    .w_full()
    .min_h(ControlSize::Compact.height())
    .px(reference(8.))
    .py(reference(6.))
    .gap(theme.density.control_gap())
    .rounded(radius::SMALL)
    .typography(TypeRole::Meta.style(), theme)
    // Rows are compact, so their icons take the compact slot, centered on
    // both axes so every glyph sits in one column on the label's midline.
    .when(with_icon, |row| {
        row.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(ControlSize::Compact.icon_slot())
                .children(item.icon.map(|icon| {
                    glyph(icon, look, unavailable, theme).size(ControlSize::Compact.glyph())
                })),
        )
    })
    // A long label wraps rather than being cut off (CMP-019).
    .child(div().min_w_0().child(label))
}

#[cfg(test)]
mod tests {
    use gpui::Keystroke;

    use super::invokes_context_menu;

    #[test]
    fn the_context_menu_key_and_shift_f10_invoke_a_context_menu() {
        let invokes = |keys: &'static str| invokes_context_menu(&Keystroke::parse(keys).unwrap());
        assert!(invokes("menu"));
        assert!(invokes("shift-f10"));
        for other in [
            "f10",
            "ctrl-shift-f10",
            "alt-shift-f10",
            "shift-menu",
            "ctrl-menu",
            "m",
        ] {
            assert!(!invokes(other), "{other}");
        }
    }
}
