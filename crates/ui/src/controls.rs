use std::rc::Rc;

use gpui::{
    AccessibleAction, App, Div, FocusHandle, InteractiveElement, ParentElement, Role, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Toggled, Window, accesskit::Live, div,
    prelude::FluentBuilder,
};

use crate::{FocusModality, IconRole, Theme, icon};

/// The identity, accessible text, focus and availability of a control.
pub struct Control<'a> {
    pub id: &'static str,
    /// The visible label, which is also the accessible name.
    pub label: SharedString,
    pub description: Option<&'static str>,
    pub focus: &'a FocusHandle,
    /// Why the control cannot be used now. An unavailable control leaves the
    /// Tab order, reports itself disabled and ignores every input method,
    /// including assistive technology.
    pub unavailable: Option<&'static str>,
}

pub fn button(
    control: Control,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = control.label.clone();
    interactive(control, Role::Button, theme, modality, window, activate).child(label)
}

/// A button that shows only a glyph. The label remains its accessible name,
/// and its fixed square keeps the hit area independent of the selected icon
/// family and glyph (AST-003, CMP-007).
pub fn icon_button(
    control: Control,
    role: IconRole,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    interactive(control, Role::Button, theme, modality, window, activate)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size_9()
        .child(icon(role, theme))
}

/// A two-state control whose name stays constant while its state changes.
pub fn switch(
    control: Control,
    on: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = control.label.clone();
    interactive(control, Role::Switch, theme, modality, window, toggle)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex()
        .justify_between()
        .gap_4()
        .child(label)
        .child(if on { "On" } else { "Off" })
}

/// A named group introduced by its visible heading.
pub fn group(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .id("heading")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(label)
                .child(label),
        )
}

/// A polite live region that announces a changed message without moving
/// focus. Its height does not depend on whether a message is shown.
pub fn status(id: &'static str, message: Option<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Status)
        .min_h_6()
        // GPUI has no live-region property; set it on this element's own node.
        .a11y_synthetic_children(|tree| tree.parent_node().set_live(Live::Polite))
        .when_some(message, |status, message| {
            status.aria_label(message.clone()).child(message)
        })
}

fn interactive(
    control: Control,
    role: Role,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let Control {
        id,
        label,
        description,
        focus,
        unavailable,
    } = control;
    let description = match (description, unavailable) {
        (Some(description), Some(reason)) => Some(format!("{description} {reason}").into()),
        (description, reason) => description.or(reason).map(SharedString::from),
    };
    let element = div()
        .id(id)
        .track_focus(&focus.clone().tab_stop(unavailable.is_none()))
        .role(role)
        .aria_label(label)
        .when_some(description, |element, description| {
            element.aria_description(description)
        })
        .p_2()
        .rounded_sm()
        .border_2()
        .border_color(if modality.indicates(focus, window) {
            theme.focus
        } else {
            gpui::transparent_black()
        });
    if unavailable.is_some() {
        // GPUI has no disabled property; set it on this control's own node.
        // Without click or action listeners no input method can activate it,
        // and preventing the default press keeps GPUI (and any focusable
        // ancestor) from moving focus onto it (A11Y-002).
        return element
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .a11y_synthetic_children(|tree| tree.parent_node().set_disabled());
    }
    let activate = Rc::new(activate);
    let click = Rc::clone(&activate);
    let focus = focus.clone();
    let modality = modality.clone();
    // GPUI's click listener also handles Enter and Space on the focused
    // control, so keyboard and pointer share this single activation path.
    element
        .cursor_pointer()
        .on_click(move |_, window, cx| click(window, cx))
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            activate(window, cx)
        })
        .on_a11y_action(AccessibleAction::Focus, move |_, window, cx| {
            modality.set(true, window);
            window.focus(&focus, cx);
        })
}
