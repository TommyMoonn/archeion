//! Mutually exclusive choices presented side by side (CMP-009, A11Y-008).

use std::rc::Rc;

use gpui::{
    App, Div, FocusHandle, InteractiveElement, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Toggled, Window, div, px,
};

use crate::{
    Availability, Control, ControlSize, Density, FocusModality, IconRole, Theme, TypeRole,
    Typography,
    controls::{Look, Paint, Ring, activatable, base, glyph, transparent},
    layout::{BORDER, radius, reference},
    tooltip::Hint,
};

/// One choice of a segmented control.
pub struct Segment<'a, T> {
    pub id: &'static str,
    pub value: T,
    /// The accessible name. A text segment also shows it; an icon segment
    /// keeps it as its name.
    pub label: SharedString,
    pub focus: &'a FocusHandle,
    /// Why the choice cannot be made now. The segment then takes no input,
    /// arrow keys skip it and its reason joins its description (CMP-020).
    pub unavailable: Option<&'static str>,
}

/// A labelled group of text segments, one of which is the current value.
///
/// Tab enters the group at the current choice and leaves it in one step.
/// Arrow keys move to the previous or next available choice, wrapping at the
/// ends, and Home and End to the first and last; each move chooses the
/// segment it reaches (A11Y-008). `choose` receives only a value other than
/// the current one; the owner commits it and passes the result back as
/// `value`.
#[allow(clippy::too_many_arguments)]
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    label: &'static str,
    segments: Vec<Segment<T>>,
    value: T,
    size: ControlSize,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    choose: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let count = segments.len() as u16;
    let options = segments
        .into_iter()
        .map(|segment| (Content::Text(size), segment))
        .collect();
    choices(id, label, options, value, theme, modality, window, choose)
        .grid()
        .grid_cols(count)
        // Equal columns as wide as the longest label.
        .gap(SEGMENT_INSET)
        .p(SEGMENT_INSET)
        .border(BORDER)
        .border_color(c.divider)
        .rounded(radius::CONTROL)
        .bg(c.track)
}

/// A labelled group of icon-only segments, such as a collection's view mode.
/// Each glyph's label remains its accessible name.
#[allow(clippy::too_many_arguments)]
pub fn icon_segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    label: &'static str,
    segments: Vec<(IconRole, Segment<T>)>,
    value: T,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    choose: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let options = segments
        .into_iter()
        .map(|(icon, segment)| (Content::Icon(icon), segment))
        .collect();
    choices(id, label, options, value, theme, modality, window, choose)
        .flex()
        .gap(px(2.))
}

/// What a segment shows: its label at a control size, or only a glyph.
#[derive(Clone, Copy)]
enum Content {
    Text(ControlSize),
    Icon(IconRole),
}

/// The space between a segmented control's frame and its segments.
const SEGMENT_INSET: gpui::Rems = reference(3.);

/// An icon segment's square: the standard control height in compact density,
/// a little larger otherwise.
fn icon_square(density: Density) -> gpui::Rems {
    match density {
        Density::Comfortable => reference(38.),
        Density::Compact => ControlSize::Standard.height(),
    }
}

#[allow(clippy::too_many_arguments)]
fn choices<T: Copy + PartialEq + 'static>(
    id: &'static str,
    label: &'static str,
    options: Vec<(Content, Segment<T>)>,
    value: T,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    choose: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let choose = Rc::new(choose);
    let available = |segment: &Segment<T>| segment.unavailable.is_none();
    // The one tab stop: the current choice, or the first available one when
    // the current choice cannot be made.
    let entry = options
        .iter()
        .position(|(_, segment)| segment.value == value && available(segment))
        .or_else(|| options.iter().position(|(_, segment)| available(segment)));
    let targets: Rc<[(T, FocusHandle)]> = options
        .iter()
        .filter(|(_, segment)| available(segment))
        .map(|(_, segment)| (segment.value, segment.focus.clone()))
        .collect();
    let keyboard = {
        let choose = Rc::clone(&choose);
        let modality = modality.clone();
        move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let Some(current) = targets
                .iter()
                .position(|(_, focus)| focus.is_focused(window))
            else {
                return;
            };
            let last = targets.len() - 1;
            let next = match event.keystroke.key.as_str() {
                "left" | "up" => current.checked_sub(1).unwrap_or(last),
                "right" | "down" => (current + 1) % targets.len(),
                "home" => 0,
                "end" => last,
                _ => return,
            };
            cx.stop_propagation();
            modality.keyboard_input(window);
            let (next, focus) = &targets[next];
            window.focus(focus, cx);
            if *next != value {
                choose(*next, window, cx);
            }
        }
    };
    let segments = options
        .into_iter()
        .enumerate()
        .map(|(index, (content, segment))| {
            let choose = Rc::clone(&choose);
            let chosen = segment.value == value;
            let option = segment.value;
            let text = segment.label.clone();
            let unavailable = segment.unavailable.is_some();
            let look = option_look(chosen, theme);
            let control = Control {
                id: segment.id,
                label: segment.label,
                description: None,
                focus: segment.focus,
                availability: segment
                    .unavailable
                    .map_or(Availability::Available, Availability::Unavailable),
            };
            let toggled = Toggled::from(chosen);
            let mut element = base(
                control,
                Role::RadioButton,
                entry == Some(index),
                match content {
                    Content::Icon(_) => Hint::Name,
                    Content::Text(_) => Hint::Reason,
                },
                theme,
                modality,
                window,
                |_| {},
            );
            if matches!(content, Content::Text(_)) {
                element.face_radius = radius::SEGMENT;
            }
            let depth = element.depth;
            let element = activatable(element, look, Ring::Inside, theme, move |window, cx| {
                if !chosen {
                    choose(option, window, cx)
                }
            })
            .aria_toggled(toggled)
            .justify_center();
            match content {
                Content::Icon(icon) => {
                    let side = icon_square(theme.density);
                    let scale = 1. - 0.04 * depth;
                    let icon = glyph(icon, look, unavailable, theme)
                        .size(reference(18.))
                        .with_transformation(gpui::Transformation::scale(gpui::size(scale, scale)));
                    element
                        .flex_none()
                        .size(side)
                        .min_h(side)
                        .debug_selector(move || segment.id.into())
                        .child(icon)
                }
                Content::Text(size) => element
                    .min_w_0()
                    .min_h(size.height())
                    .px(reference(11.))
                    .rounded(radius::SEGMENT)
                    .typography(TypeRole::Caption.style(), theme)
                    // A long label wraps instead of clipping (TYP-015).
                    .child(div().min_w_0().text_center().child(text)),
            }
        })
        .collect::<Vec<_>>();
    div()
        .id(id)
        .role(Role::RadioGroup)
        .aria_label(label)
        .on_key_down(keyboard)
        .children(segments)
}

/// A chosen segment is raised, its boundary painted in its fill so its size
/// stays the same; the others are quiet until the pointer is over them. Under
/// a contrast theme every segment shows its boundary and the chosen one uses
/// the highlight pair (A11Y-024).
fn option_look(chosen: bool, theme: &Theme) -> Look {
    let c = &theme.colors;
    if chosen {
        let line = if c.contrast { c.line } else { c.raised };
        Look::fixed(Paint::new(c.raised, line, c.raised_text))
    } else {
        Look {
            rest: Paint::new(transparent(), c.quiet_line, c.muted),
            hover: Paint::new(c.hover, c.quiet_line, c.text_strong),
            pressed: Paint::new(c.pressed, c.quiet_line, c.text_strong),
        }
    }
}
