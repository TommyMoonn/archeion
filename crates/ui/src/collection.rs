//! Items of a collection, such as books in a grid or list (CMP-036,
//! A11Y-012), with the shared selection mark and cover artwork decoding.

use gpui::{
    App, Div, FocusHandle, InteractiveElement, Modifiers, ParentElement, Pixels, RenderImage, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder,
};
use image::{Frame, ImageFormat};
use std::rc::Rc;

use crate::{
    Control, FocusModality, IconRole, Theme,
    controls::{Ring, base, focus_ring},
    icon,
    layout::{BORDER, radius, reference},
    tooltip::Hint,
};

/// One item of a collection: a single focus target for the whole item, so
/// the keyboard reaches each one, with its name and description for
/// assistive technology. The caller composes its content; an interactive
/// child keeps its own target. `clipped` is the full text the item shows
/// clipped, which becomes its tooltip (CMP-023); pass none while everything
/// fits. `description` is the item's own, such as its author and status.
/// Selection is exposed as a state and shown by the caller with
/// [`selection_mark`], so it never changes the item's geometry.
#[allow(clippy::too_many_arguments)]
pub fn collection_item(
    control: Control,
    description: Option<SharedString>,
    selected: bool,
    clipped: Vec<SharedString>,
    ring: Pixels,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
) -> Stateful<Div> {
    let hint = if clipped.is_empty() {
        Hint::Reason
    } else {
        Hint::Clipped(clipped)
    };
    let base = base(
        control,
        Role::ListItem,
        true,
        hint,
        theme,
        modality,
        window,
        |_| {},
    );
    base.element
        .when_some(description, |item, description| {
            item.aria_description(description)
        })
        .aria_selected(selected)
        .when(base.indicated, |item| {
            item.child(focus_ring(Ring::Outside, theme.colors.focus).rounded(ring))
        })
}

/// Attach an action to an existing available collection item without replacing
/// its layout or introducing another focus target.
pub fn collection_activation(
    item: Stateful<Div>,
    focus: &FocusHandle,
    modality: &FocusModality,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    collection_activation_impl(item, focus, modality, false, move |_, window, cx| {
        activate(window, cx);
    })
}

/// Collection activation with the pointer modifiers preserved. Unmodified
/// keyboard and accessibility activation share the same path.
pub fn collection_activation_with_modifiers(
    item: Stateful<Div>,
    focus: &FocusHandle,
    modality: &FocusModality,
    activate: impl Fn(Modifiers, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    collection_activation_impl(item, focus, modality, true, activate)
}

fn collection_activation_impl(
    item: Stateful<Div>,
    focus: &FocusHandle,
    modality: &FocusModality,
    modified_keys: bool,
    activate: impl Fn(Modifiers, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let activate = Rc::new(activate);
    let click = Rc::clone(&activate);
    let keys = Rc::clone(&activate);
    let keyboard_owner = modality.clone();
    let keyboard_target = focus.clone();
    let owner = modality.clone();
    let target = focus.clone();
    item.cursor_pointer()
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            if !owner.blocks(&target, window) {
                click(event.modifiers(), window, cx);
            }
        })
        .on_key_down(move |event, window, cx| {
            let modifiers = event.keystroke.modifiers;
            if modified_keys
                && keyboard_target.is_focused(window)
                && !keyboard_owner.blocks(&keyboard_target, window)
                && !event.is_held
                && !modifiers.alt
                && (modifiers.control || modifiers.shift || modifiers.platform)
                && matches!(event.keystroke.key.as_str(), "space" | "enter")
            {
                cx.stop_propagation();
                keyboard_owner.keyboard_input(window);
                keys(modifiers, window, cx);
            }
        })
        .on_a11y_action(
            gpui::AccessibleAction::Click,
            modality.guard(focus, move |_, window, cx| {
                activate(Modifiers::default(), window, cx)
            }),
        )
}

/// The shared mark of a selected item, in the item's top-leading corner or
/// at the trailing edge of a row. It is decorative: the item exposes its
/// selection.
pub fn selection_mark(selected: bool, theme: &Theme) -> Div {
    let c = &theme.colors;
    let (line, fill) = if selected {
        (c.accent, c.accent)
    } else {
        (c.box_line, c.box_fill)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(reference(30.))
        .rounded(radius::CONTROL)
        .border(BORDER)
        .border_color(line)
        .bg(fill)
        .when(selected, |mark| {
            mark.child(
                icon(IconRole::Check, theme)
                    .size(reference(14.))
                    .text_color(c.on_accent),
            )
        })
}

/// Decodes PNG artwork, such as a cover thumbnail, into the BGRA frame GPUI
/// draws. Run it away from the UI thread. `None` when it does not decode.
pub fn png_image(bytes: &[u8]) -> Option<RenderImage> {
    let rgba = image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .ok()?
        .into_rgba8();
    Some(rgba_image(rgba))
}

/// Converts owned RGBA pixels to the BGRA frame GPUI draws, without a decode.
pub fn rgba_image(mut rgba: image::RgbaImage) -> RenderImage {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    RenderImage::new(vec![Frame::new(rgba)])
}

#[cfg(test)]
mod tests;
