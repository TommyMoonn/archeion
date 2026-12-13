//! A nonmodal popover: a labelled trigger that opens a panel of related
//! controls below itself, such as the Library's filters (CMP-021, INT-012,
//! A11Y-011, A11Y-016).
//!
//! The panel shares the menus' transient frame and closing rules: a press or
//! wheel turn outside it, focus leaving it, or deactivating its window
//! closes it. A select or menu opened inside the panel belongs to it, so
//! choosing one of its options keeps the panel open. Escape closes the
//! innermost open surface first and returns focus to the trigger. Tab moves
//! through the panel's controls in order; past the last one it leaves the
//! panel for the control after the trigger, and Shift+Tab before the first
//! one returns to the trigger.

use gpui::{
    AccessibleAction, AnyElement, App, Div, FocusHandle, InteractiveElement, KeyDownEvent,
    ParentElement, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder,
};

use crate::{
    Availability, Control, ControlSize, FocusModality, IconRole, Theme, TypeRole, Typography,
    controls::{Look, Paint, Ring, activatable, base, glyph},
    layout::{BORDER, reference},
    popup::{self, Opening, Popup},
    tooltip::Hint,
};

/// What a popover's panel holds and is called.
pub struct Panel {
    /// The panel's accessible name.
    pub label: SharedString,
    /// The panel's first control, which takes focus when it opens.
    pub initial: FocusHandle,
    pub content: AnyElement,
}

/// A secondary button with a leading glyph, the visible `text` and an
/// optional count that opens `panel` below itself. `panel` is built only
/// while it is open.
///
/// A press, Enter or Space toggles the panel. `badge` counts what the panel
/// currently applies, such as active filters; the control's label, its
/// accessible name, should say the same.
#[allow(clippy::too_many_arguments)]
pub fn popover(
    control: Control,
    text: SharedString,
    icon: IconRole,
    badge: Option<SharedString>,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
    panel: impl FnOnce(&mut Window, &mut App) -> Panel,
) -> Stateful<Div> {
    let c = &theme.colors;
    let popup = Popup::state(control.focus, window, cx);
    let available = control.availability == Availability::Available;
    if !available {
        popup::dismiss(&popup, window, cx);
    }
    let is_open = popup.read(cx).open.is_some();
    let open_line = if is_open {
        theme.control_line()
    } else {
        c.divider
    };
    let look = Look {
        rest: Paint::new(
            if is_open { c.raised } else { c.surface },
            open_line,
            c.text,
        ),
        hover: Paint::new(c.raised, theme.control_line(), c.text),
        pressed: Paint::new(c.pressed, theme.control_line(), c.text_strong),
    };
    let trigger = control.focus.clone();
    let opening = Opening {
        at: None,
        origin: trigger.clone(),
        trigger: true,
    };
    let base = base(
        control,
        Role::Button,
        true,
        Hint::Reason,
        theme,
        modality,
        window,
        |node| node.set_has_popup(gpui::accesskit::HasPopup::Dialog),
    );
    let open = {
        let popup = popup.clone();
        let modality = modality.clone();
        move |window: &mut Window, cx: &mut App| {
            popup::open(&popup, opening.clone(), None, &modality, window, cx);
            // The panel's controls exist once it draws; focus the first then,
            // unless an input already moved focus elsewhere.
            let popup = popup.clone();
            window.on_next_frame(move |window, cx| {
                let state = popup.read(cx);
                if let Some(first) = state.initial.clone()
                    && state.open.is_some()
                    && state.surface.is_focused(window)
                {
                    window.focus(&first, cx);
                }
            });
        }
    };
    let element = activatable(base, look, Ring::Outside, theme, {
        let popup = popup.clone();
        let open = open.clone();
        move |window, cx| {
            if popup.read(cx).open.is_some() {
                popup::close(&popup, true, window, cx);
            } else {
                open(window, cx);
            }
        }
    })
    .flex_none()
    .gap(reference(7.))
    .px(reference(10.))
    .typography(TypeRole::Meta.style(), theme)
    .aria_expanded(is_open)
    .child(
        glyph(icon, look, !available, theme)
            .flex_none()
            .size(ControlSize::Standard.glyph()),
    )
    .child(div().flex_none().child(gpui::Text::new_inaccessible(text)))
    .when_some(badge, |element, badge| {
        element.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .min_w(reference(18.))
                .h(reference(18.))
                .px(reference(4.))
                .rounded_full()
                .border(BORDER)
                .border_color(c.line)
                .bg(c.canvas)
                .text_color(c.muted)
                .typography(TypeRole::Caption.style(), theme)
                .child(gpui::Text::new_inaccessible(badge)),
        )
    })
    .child(popup::measure(&popup.read(cx).anchor, is_open));
    let element = if available {
        element
            .on_a11y_action(AccessibleAction::Expand, {
                let guard = modality.clone();
                let modality = modality.clone();
                let open = open.clone();
                guard.guard(&trigger, move |_, window, cx| {
                    modality.set(true, window);
                    open(window, cx);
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
    if !is_open {
        return element;
    }
    let Panel {
        label,
        initial: first,
        content,
    } = panel(window, cx);
    popup.update(cx, |popup, _| popup.initial = Some(first));
    let surface = popup.read(cx).surface.clone();
    let keys = {
        let popup = popup.clone();
        let modality = modality.clone();
        let surface = surface.clone();
        move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            let modifiers = event.keystroke.modifiers;
            match event.keystroke.key.as_str() {
                "escape" if !modifiers.modified() => {
                    cx.stop_propagation();
                    modality.keyboard_input(window);
                    popup::close(&popup, true, window, cx);
                }
                "tab" if !modifiers.control && !modifiers.alt && !modifiers.platform => {
                    cx.stop_propagation();
                    modality.keyboard_input(window);
                    if modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    let inside = window
                        .focused(cx)
                        .is_some_and(|focused| surface.contains(&focused, window));
                    if inside {
                        return;
                    }
                    if modifiers.shift {
                        popup::close(&popup, true, window, cx);
                    } else {
                        popup::leave(&popup, event, &modality, window, cx);
                    }
                }
                _ => {}
            }
        }
    };
    let frame = popup::frame("popover", &popup, theme, modality, window, cx)
        .track_focus(&surface)
        .role(Role::Dialog)
        .aria_label(label)
        .w(reference(340.))
        .max_w(modality.content_size(window).width - popup::MARGIN * 2.)
        .on_key_down(keys)
        .child(popup::list(
            "popover-body",
            &popup,
            theme,
            modality,
            cx,
            content,
        ));
    element.child(popup::place(frame, &popup, modality, cx))
}
