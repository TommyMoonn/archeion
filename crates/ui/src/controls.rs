use std::rc::Rc;

use gpui::{
    AccessibleAction, AnyElement, App, ClickEvent, CursorStyle, Div, FocusHandle, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Role, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Toggled, Window,
    accesskit::{self, Live},
    canvas, div, fill,
    prelude::FluentBuilder,
    px,
};

use crate::{
    ControlSize, FocusModality, IconRole, Palette, Theme, TypeRole, Typography, icon,
    layout::{BORDER, radius, reference},
    motion, scroll,
    tooltip::{self, Hint},
};

/// The identity, accessible text, focus and availability of a control.
pub struct Control<'a> {
    pub id: &'static str,
    /// The accessible name. Buttons, switches and checkboxes also show it.
    pub label: SharedString,
    pub description: Option<&'static str>,
    pub focus: &'a FocusHandle,
    pub availability: Availability,
}

/// Whether a control can be used now (CMP-020, A11Y-007). A control that
/// cannot reports itself disabled, adds the reason to its description and
/// ignores every input method, including assistive technology.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Available,
    /// Unusable for a reason the user cannot resolve here, such as an
    /// operation in progress. The control leaves the Tab order; focus it
    /// already holds stays.
    Unavailable(&'static str),
    /// A transient wait for an action that will become usable again. Buttons
    /// retain their resting paint (except in contrast themes), but have the
    /// same disabled semantics, focus exclusion and input guard as Unavailable.
    Pending(&'static str),
    /// Waiting for a prerequisite the user can resolve. The control stays in
    /// the Tab order and takes focus from the pointer, so every user can
    /// reach the reason.
    Blocked(&'static str),
}

impl Availability {
    fn reason(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::Unavailable(reason) | Self::Pending(reason) | Self::Blocked(reason) => {
                Some(reason)
            }
        }
    }

    pub(crate) fn excludes_focus(self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::Pending(_))
    }
}

/// The emphasis of a text button (CMP-006). A task area has at most one
/// primary action; a destructive action is the one that causes the effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Ghost,
    Destructive,
}

/// The state of a checkbox or selection mark (CMP-011).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Checked,
    /// Part of an aggregate selection is selected.
    Mixed,
}

pub fn button(
    control: Control,
    variant: ButtonVariant,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    labelled(control, variant, None, theme, modality, window, activate)
}

/// A [`button`] whose label follows a leading glyph, such as Back or
/// Browse. The label alone is its accessible name.
pub fn icon_label_button(
    control: Control,
    variant: ButtonVariant,
    role: IconRole,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    labelled(
        control,
        variant,
        Some(role),
        theme,
        modality,
        window,
        activate,
    )
}

fn labelled(
    control: Control,
    variant: ButtonVariant,
    role: Option<IconRole>,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let filled = |fill, strong, pressed, text| Look {
        rest: Paint::new(fill, fill, text),
        hover: Paint::new(strong, strong, text),
        pressed: Paint::new(pressed, pressed, text),
    };
    let neutral = |line| Look {
        rest: Paint::new(transparent(), line, c.text),
        hover: Paint::new(c.hover, theme.control_line(), c.text_strong),
        pressed: Paint::new(c.pressed, theme.control_line(), c.text_strong),
    };
    let availability = control.availability;
    let look = match variant {
        ButtonVariant::Primary => filled(c.accent, c.accent_strong, c.accent_pressed, c.on_accent),
        ButtonVariant::Destructive => {
            filled(c.danger, c.danger_strong, c.danger_pressed, c.on_danger)
        }
        ButtonVariant::Secondary => neutral(theme.control_line()),
        ButtonVariant::Ghost => neutral(c.quiet_line),
    };
    let label = control.label.clone();
    interactive(
        control,
        Role::Button,
        Hint::Reason,
        look,
        Ring::Outside,
        theme,
        modality,
        window,
        activate,
    )
    .justify_center()
    .gap_1p5()
    // The fill hugs its content: a glyph's side takes a little less than
    // the label's, so the two look evenly inset.
    .px_3()
    .when(role.is_some(), |button| button.pl_2p5())
    .when_some(role, |button, role| {
        button.child(button_glyph(role, look, availability, theme))
    })
    // A label longer than the available width wraps and the button grows
    // taller instead of clipping it (TYP-015).
    .child(div().min_w_0().child(label))
}

/// A button that shows only a glyph. The label remains its accessible name,
/// and its square of the standard control height keeps the hit area
/// independent of the selected icon family and glyph (AST-003, CMP-007).
pub fn icon_button(
    control: Control,
    role: IconRole,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    square(icon_action(
        control, role, None, theme, modality, window, activate,
    ))
}

/// A compact icon action inside a shared utility frame. The surrounding
/// group owns its outline and surface; each action retains its own focus,
/// tooltip, availability and activation.
pub fn grouped_icon_button(
    control: Control,
    role: IconRole,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let unavailable = control.availability.reason().is_some();
    let look = Look {
        rest: Paint::new(transparent(), c.quiet_line, c.text),
        hover: Paint::new(c.hover, c.line, c.text_strong),
        pressed: Paint::new(c.pressed, c.line, c.text_strong),
    };
    let mut base = base(
        control,
        Role::Button,
        true,
        Hint::Name,
        theme,
        modality,
        window,
        |_| {},
    );
    base.face_radius = radius::SMALL;
    let depth = base.depth;
    let side = ControlSize::Compact.height();
    activatable(base, look, Ring::Inside, theme, activate)
        .flex_none()
        .justify_center()
        .size(side)
        .min_h(side)
        .rounded(radius::SMALL)
        .child(motion::pressed_glyph(
            glyph(role, look, unavailable, theme).size(reference(18.)),
            depth,
        ))
}

/// A quiet inline action with a leading icon and a bounded text label.
/// Keep the accessible name intact and offer a tooltip only for clipped text
/// or an unavailable action.
pub fn compact_icon_label_button(
    control: Control,
    label: (SharedString, &crate::Extent),
    role: IconRole,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    icon_action(
        control,
        role,
        Some(label),
        theme,
        modality,
        window,
        activate,
    )
}

fn icon_action(
    control: Control,
    role: IconRole,
    label: Option<(SharedString, &crate::Extent)>,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let availability = control.availability;
    let labelled = label.is_some();
    let style = crate::TypeStyle {
        weight: gpui::FontWeight::MEDIUM,
        ..TypeRole::Meta.style()
    };
    let hint = match &label {
        None => Hint::Name,
        Some((text, extent)) if extent.clips(text, style, theme, window) => {
            Hint::Clipped(vec![text.clone()])
        }
        Some(_) => Hint::Reason,
    };
    // Labelled shell actions use the quiet archive-switcher treatment.
    let (hover, pressed, line) = if labelled && !c.contrast {
        (c.chrome_hover, c.chrome_hover, c.line)
    } else {
        (c.hover, c.pressed, c.quiet_line)
    };
    let look = Look {
        rest: Paint::new(
            transparent(),
            c.quiet_line,
            if labelled { c.text } else { c.muted },
        ),
        hover: Paint::new(hover, line, c.text_strong),
        pressed: Paint::new(pressed, line, c.text_strong),
    };
    let base = base(
        control,
        Role::Button,
        true,
        hint,
        theme,
        modality,
        window,
        |_| {},
    );
    let depth = base.depth;
    let button = activatable(base, look, Ring::Outside, theme, activate);
    let glyph = button_glyph(role, look, availability, theme);
    if let Some((label, extent)) = label {
        button
            .min_w_0()
            .gap(reference(7.))
            .px_2()
            .typography(style, theme)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(ControlSize::Compact.icon_slot())
                    .child(glyph.size(ControlSize::Compact.glyph())),
            )
            .child(
                extent.track(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(gpui::Text::new_inaccessible(label)),
                ),
            )
    } else {
        button.child(motion::pressed_glyph(glyph, depth))
    }
}

/// An icon action with an on and off state, such as Favorite or a panel
/// toggle. Its name and slot stay the same in both states; `on` is the
/// actual state, not the last request (CMP-007).
pub fn icon_toggle(
    control: Control,
    role: IconRole,
    on: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let unavailable = control.availability.reason().is_some();
    let look = if on {
        Look::fixed(Paint::new(c.raised, c.quiet_line, c.raised_text))
    } else {
        Look {
            rest: Paint::new(transparent(), c.quiet_line, c.muted),
            hover: Paint::new(c.hover, c.quiet_line, c.text_strong),
            pressed: Paint::new(c.pressed, c.quiet_line, c.text_strong),
        }
    };
    let base = base(
        control,
        Role::Button,
        true,
        Hint::Name,
        theme,
        modality,
        window,
        |_| {},
    );
    let depth = base.depth;
    square(activatable(base, look, Ring::Outside, theme, toggle))
        .aria_toggled(Toggled::from(on))
        .child(motion::pressed_glyph(
            glyph(role, look, unavailable, theme),
            depth,
        ))
}

/// The favorite action follows the surface it belongs to, not the generic
/// selected-toggle treatment. Covers share the overflow button's face;
/// rows and details keep their quieter legacy treatment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FavoritePlacement {
    Cover,
    Row,
    Details,
}

pub fn favorite_toggle(
    control: Control,
    on: bool,
    placement: FavoritePlacement,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let availability = control.availability;
    let (size, look) = match placement {
        FavoritePlacement::Cover => {
            let (fill, line) = overlay_action_colors(theme);
            let text = if on { c.accent_strong } else { c.text };
            let face = Paint::new(fill, line, text);
            (
                ControlSize::Compact,
                Look {
                    rest: face,
                    hover: face,
                    pressed: Paint::new(c.pressed, line, if on { text } else { c.text_strong }),
                },
            )
        }
        FavoritePlacement::Row => {
            let text = if on { c.accent_strong } else { c.muted };
            let active_text = if on { text } else { c.text_strong };
            (
                ControlSize::Compact,
                Look {
                    rest: Paint::new(transparent(), c.quiet_line, text),
                    hover: Paint::new(c.hover, c.quiet_line, active_text),
                    pressed: Paint::new(c.pressed, c.quiet_line, active_text),
                },
            )
        }
        FavoritePlacement::Details => {
            let (fill, hover, text, active_text) = if on {
                (
                    if c.contrast {
                        c.canvas
                    } else {
                        c.accent.opacity(0.08)
                    },
                    if c.contrast {
                        c.canvas
                    } else {
                        c.accent.opacity(0.12)
                    },
                    c.accent,
                    c.accent_strong,
                )
            } else {
                (transparent(), c.raised, c.muted, c.text_strong)
            };
            (
                ControlSize::Standard,
                Look {
                    rest: Paint::new(fill, c.quiet_line, text),
                    hover: Paint::new(hover, c.quiet_line, active_text),
                    pressed: Paint::new(if on { fill } else { c.pressed }, c.quiet_line, text),
                },
            )
        }
    };
    let role = if on {
        IconRole::FavoriteFilled
    } else {
        IconRole::Favorite
    };
    let base = base(
        control,
        Role::Button,
        true,
        Hint::Name,
        theme,
        modality,
        window,
        |_| {},
    );
    activatable(base, look, Ring::Outside, theme, toggle)
        .flex_none()
        .justify_center()
        .size(size.height())
        .min_h(size.height())
        .aria_toggled(Toggled::from(on))
        .child(button_glyph(role, look, availability, theme))
}

/// The shared surface and outline for actions drawn over cover artwork.
pub(crate) fn overlay_action_colors(theme: &Theme) -> (Hsla, Hsla) {
    let c = &theme.colors;
    if c.contrast {
        (c.canvas, c.line)
    } else {
        (c.utility_chrome.opacity(0.88), c.text.opacity(0.11))
    }
}

/// A two-state preference that applies immediately. Its name stays constant
/// while its state changes, and the label and track form one hit area.
pub fn switch(
    control: Control,
    on: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = control.label.clone();
    let (hit, track) = toggle_switch(control, on, theme, modality, window, toggle);
    hit.justify_between()
        .gap(theme.density.control_gap())
        .child(div().min_w_0().child(label))
        .child(track)
}

/// The switch of a [`preference_row`], whose visible label names it. The
/// control keeps that name for assistive technology without repeating it
/// beside the track (CMP-018).
pub fn preference_switch(
    control: Control,
    on: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (hit, track) = toggle_switch(control, on, theme, modality, window, toggle);
    hit.child(track)
}

fn toggle_switch(
    control: Control,
    on: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> (Stateful<Div>, Div) {
    let c = &theme.colors;
    let unavailable = control.availability.reason().is_some();
    let text = Paint::new(transparent(), transparent(), c.text);
    let (line, well, thumb) = if on {
        (c.accent_border, c.accent_soft, c.accent_strong)
    } else {
        (c.line, c.track, c.muted)
    };
    let [line, well, thumb] = if unavailable && !c.contrast {
        [line, well, thumb].map(faded)
    } else {
        [line, well, thumb]
    };
    let thumb = if unavailable && c.contrast {
        c.disabled
    } else {
        thumb
    };
    // The thumb travels between the ends when motion plays, reversing from
    // where it is shown (INT-028); the state is carried by the track's
    // colors and the switch's toggled state, never by motion alone.
    let animate = theme.animate;
    let travel = canvas(
        move |_, window, cx| {
            let to = if on { 1. } else { 0. };
            motion::tween("thumb", to, motion::STANDARD, animate, window, cx)
        },
        move |bounds, progress, window, _| {
            let size = reference(16.).to_pixels(window.rem_size());
            let left = bounds.left() + (bounds.size.width - size) * progress;
            let top = bounds.top() + (bounds.size.height - size) / 2.;
            let thumb_bounds = gpui::Bounds::new(gpui::point(left, top), gpui::size(size, size));
            window.paint_quad(fill(thumb_bounds, thumb).corner_radii(size / 2.));
        },
    )
    .size_full();
    let track = div()
        .flex()
        .flex_none()
        .items_center()
        .w(reference(38.))
        .h(reference(22.))
        .p(px(2.))
        .rounded_full()
        .border(BORDER)
        .border_color(line)
        .bg(well)
        .when(!on && !unavailable, |track| {
            track.group_hover(GROUP, |style| style.bg(c.hover))
        })
        .when(unavailable && c.contrast, |track| {
            track.border_color(c.disabled)
        })
        .child(travel);
    let hit = interactive(
        control,
        Role::Switch,
        Hint::Reason,
        Look::fixed(text),
        Ring::Outside,
        theme,
        modality,
        window,
        toggle,
    )
    .aria_toggled(Toggled::from(on));
    (hit, track)
}

/// A labelled box for independent selection or acknowledgment (CMP-008).
/// The box and label form one hit area; activation asks the owner to change
/// the state, which the caller passes back as `state`.
pub fn checkbox(
    control: Control,
    state: CheckState,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let label = control.label.clone();
    let unavailable = control.availability.reason().is_some();
    let text = Paint::new(transparent(), transparent(), c.text);
    interactive(
        control,
        Role::CheckBox,
        Hint::Reason,
        Look::fixed(text),
        Ring::Outside,
        theme,
        modality,
        window,
        toggle,
    )
    .aria_toggled(match state {
        CheckState::Unchecked => Toggled::False,
        CheckState::Checked => Toggled::True,
        CheckState::Mixed => Toggled::Mixed,
    })
    .gap(theme.density.control_gap())
    .px_1()
    .child(mark(state, unavailable, theme))
    .child(div().min_w_0().child(label))
}

/// A compact pill that names one applied value, such as an active filter,
/// with an action that removes it. `control` names the remove action; the
/// label stays visible text. Place each token in its own identified parent
/// so the remove actions keep separate state.
pub fn removable_token(
    label: SharedString,
    control: Control,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    remove: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let c = &theme.colors;
    let unavailable = control.availability.reason().is_some();
    let look = Look {
        rest: Paint::new(transparent(), c.quiet_line, c.muted),
        hover: Paint::new(c.hover, c.quiet_line, c.text_strong),
        pressed: Paint::new(c.pressed, c.quiet_line, c.text_strong),
    };
    let mut base = base(
        control,
        Role::Button,
        true,
        Hint::Name,
        theme,
        modality,
        window,
        |_| {},
    );
    let side = reference(23.);
    base.face_radius = side / 2.;
    let button = activatable(base, look, Ring::Inside, theme, remove)
        .flex_none()
        .justify_center()
        .size(side)
        .rounded_full()
        .child(glyph(IconRole::Close, look, unavailable, theme).size(reference(12.)));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(reference(3.))
        .min_h(reference(28.))
        .max_w_full()
        .pl(reference(9.))
        .pr(reference(3.))
        .rounded_full()
        .border(BORDER)
        .border_color(c.line)
        .bg(c.surface)
        .text_color(c.text)
        .typography(TypeRole::Caption.style(), theme)
        .child(div().min_w_0().truncate().child(label))
        .child(button)
}

/// A selectable row in a list (CMP-036, CLR-008). Selection fills the whole
/// row with the neutral raised fill of the current navigation item, distinct
/// from hover and from the keyboard focus indicator. The caller
/// composes the row's content; an interactive child keeps its own action and
/// hit area, and activating it does not activate the row.
///
/// `clipped` is the full text of anything the row currently shows clipped,
/// such as a truncated path; it becomes the row's tooltip (CMP-023). Pass
/// none while everything fits.
#[allow(clippy::too_many_arguments)]
pub fn list_row(
    control: Control,
    mark: impl Into<RowMark>,
    clipped: Vec<SharedString>,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let mark = mark.into();
    let look = if mark == RowMark::Plain {
        Look {
            rest: Paint::new(transparent(), transparent(), c.text),
            hover: Paint::new(c.hover, transparent(), c.text_strong),
            pressed: Paint::new(c.pressed, transparent(), c.text_strong),
        }
    } else {
        Look::fixed(Paint::new(c.raised, transparent(), c.raised_text))
    };
    let hint = if clipped.is_empty() {
        Hint::Reason
    } else {
        Hint::Clipped(clipped)
    };
    interactive(
        control,
        Role::ListBoxOption,
        hint,
        look,
        Ring::Inside,
        theme,
        modality,
        window,
        activate,
    )
    .aria_selected(mark == RowMark::Selected)
    .w_full()
    .gap(theme.density.control_gap())
    .px_3()
}

/// How a [`list_row`] stands out from its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMark {
    Plain,
    /// Chosen in the list, exposed as selected.
    Selected,
    /// The item in use, such as the open archive: the selected fill, but
    /// not a selection. Its description names it.
    Current,
}

impl From<bool> for RowMark {
    fn from(selected: bool) -> Self {
        if selected {
            Self::Selected
        } else {
            Self::Plain
        }
    }
}

/// One of a task's entry actions, such as Archive Manager's Open and Create:
/// a full-width row with a leading glyph, the label, and the control's
/// description shown beneath it, which assistive technology reads as the
/// description (CMP-004, CMP-006). The rows of a task share one action group
/// the caller composes, rather than standing as separate wide buttons.
pub fn action_row(
    control: Control,
    role: IconRole,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let label = control.label.clone();
    let description = control.description;
    let unavailable = control.availability.reason().is_some();
    let look = Look {
        rest: Paint::new(transparent(), c.quiet_line, c.text),
        hover: Paint::new(c.hover, c.quiet_line, c.text_strong),
        pressed: Paint::new(c.pressed, c.quiet_line, c.text_strong),
    };
    let muted = match (unavailable, c.contrast) {
        (true, true) => c.disabled,
        (true, false) => faded(c.muted),
        (false, _) => c.muted,
    };
    interactive(
        control,
        Role::Button,
        Hint::Reason,
        look,
        Ring::Inside,
        theme,
        modality,
        window,
        activate,
    )
    .w_full()
    .gap_3()
    .px_3()
    .py_2()
    .child(
        div()
            .flex()
            .flex_none()
            .justify_center()
            .size(ControlSize::Standard.icon_slot())
            .child(glyph(role, look, unavailable, theme)),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(label)
            .children(description.map(|description| {
                div()
                    .typography(TypeRole::Meta.style(), theme)
                    .text_color(muted)
                    .child(description)
            })),
    )
}

/// A navigation item that switches the content beside it, such as a Settings
/// section (CMP-010). The current item keeps a full-item raised fill and is
/// exposed as the current page; its label and icon never move. Navigation
/// changes only what is shown, never a preference.
#[allow(clippy::too_many_arguments)]
pub fn nav_item(
    control: Control,
    icon: IconRole,
    current: bool,
    show_label: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    open: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    nav_item_inner(
        control,
        icon,
        current,
        show_label,
        None,
        None,
        true,
        theme,
        modality,
        window,
        move |_, window, cx| open(window, cx),
    )
}

/// Labelled navigation with a hint only when its measured text is clipped.
/// The row owns the click event, allowing a leading region to have a distinct
/// pointer action without creating a nested focus or activation target.
#[allow(clippy::too_many_arguments)]
pub fn nav_item_with_extent(
    control: Control,
    icon: IconRole,
    current: bool,
    extent: &crate::Extent,
    leading: AnyElement,
    tab_stop: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    nav_item_inner(
        control,
        icon,
        current,
        true,
        Some(extent),
        Some(leading),
        tab_stop,
        theme,
        modality,
        window,
        open,
    )
}

#[allow(clippy::too_many_arguments)]
fn nav_item_inner(
    control: Control,
    icon: IconRole,
    current: bool,
    show_label: bool,
    extent: Option<&crate::Extent>,
    leading: Option<AnyElement>,
    tab_stop: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = control.id;
    let label = control.label.clone();
    let unavailable = control.availability.reason().is_some();
    let hint = if !show_label {
        Hint::Name
    } else if extent
        .is_some_and(|extent| extent.clips(&label, TypeRole::Body.style(), theme, window))
    {
        Hint::Clipped(vec![label.clone()])
    } else {
        Hint::Reason
    };
    let (look, icon_look) = nav_item_looks(current, theme);
    let base = base(
        control,
        Role::Button,
        tab_stop,
        hint,
        theme,
        modality,
        window,
        move |node| {
            if current {
                node.set_aria_current(accesskit::AriaCurrent::Page);
            }
        },
    );
    nav_item_content(
        activatable_with_event(base, look, Ring::Inside, theme, open),
        id,
        label,
        icon,
        icon_look,
        unavailable,
        show_label,
        extent,
        leading,
        theme,
    )
}

fn nav_item_looks(current: bool, theme: &Theme) -> (Look, Look) {
    let c = &theme.colors;
    let look = if current {
        Look::fixed(Paint::new(c.raised, transparent(), c.raised_text))
    } else {
        Look {
            rest: Paint::new(transparent(), transparent(), c.muted),
            hover: Paint::new(c.hover, transparent(), c.text),
            pressed: Paint::new(c.pressed, transparent(), c.text),
        }
    };
    // Selection remains a neutral full row; only its glyph takes the
    // interactive accent, as in the Library's reference navigation.
    let icon_look = if current && !c.contrast {
        Look::fixed(Paint::new(c.raised, transparent(), c.accent))
    } else {
        look
    };
    (look, icon_look)
}

/// Paint a leaving navigation row using the same layout and rest colors as
/// the live control, but without focus, hit targets, or accessible actions.
/// Its caller owns the short exit clip and removes it when that settles.
pub fn nav_item_leaving(
    label: SharedString,
    icon: IconRole,
    current: bool,
    leading: AnyElement,
    theme: &Theme,
) -> Stateful<Div> {
    let (look, icon_look) = nav_item_looks(current, theme);
    let row = div()
        .id("leaving-navigation-item")
        .role(Role::Group)
        .a11y_synthetic_children(|tree| tree.parent_node().set_hidden())
        .flex()
        .items_center()
        .min_h(ControlSize::Standard.height())
        .rounded(radius::CONTROL)
        .border(BORDER)
        .border_color(look.rest.line)
        .bg(look.rest.fill)
        .text_color(look.rest.text);
    nav_item_content(
        row,
        "leaving-navigation-item",
        label,
        icon,
        icon_look,
        false,
        true,
        None,
        Some(leading),
        theme,
    )
}

#[allow(clippy::too_many_arguments)]
fn nav_item_content(
    row: Stateful<Div>,
    id: &'static str,
    label: SharedString,
    icon: IconRole,
    icon_look: Look,
    unavailable: bool,
    show_label: bool,
    extent: Option<&crate::Extent>,
    leading: Option<AnyElement>,
    theme: &Theme,
) -> Stateful<Div> {
    row.w_full()
        .gap(theme.density.control_gap())
        .px(reference(11.))
        .typography(TypeRole::Body.style(), theme)
        .children(leading)
        .child(
            div()
                .debug_selector(move || format!("{id}-icon"))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(ControlSize::Standard.icon_slot())
                .child(glyph(icon, icon_look, unavailable, theme)),
        )
        .when(show_label, |row| {
            let text = div().min_w_0().truncate().child(label);
            if let Some(extent) = extent {
                row.child(extent.track(text.flex_1()))
            } else {
                row.child(text)
            }
        })
}

/// A preference: its label, an optional description and its control
/// (CMP-018). Every preference row aligns these the same way, in Settings
/// navigation and search alike. When the row is too narrow for both, the
/// control moves below the label. There every control without a fixed width
/// stretches to the row's width, as a choice should; a slider or switch keeps
/// its width. Rows with plain action buttons arrive with their consumers
/// (O.9–O.11).
pub fn preference_row(
    id: &'static str,
    label: &'static str,
    description: Option<&'static str>,
    theme: &Theme,
    control: impl IntoElement,
) -> Stateful<Div> {
    let c = &theme.colors;
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .when_some(description, |row, description| {
            row.aria_description(description)
        })
        .flex()
        .flex_wrap()
        .content_center()
        .items_center()
        .gap_x(reference(24.))
        .gap_y(reference(8.))
        .min_h(reference(64.))
        .py(reference(11.))
        .border_b(BORDER)
        .border_color(c.divider)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(reference(4.))
                // With this basis the control wraps below the label once the
                // row is narrower than 320 reference pixels plus the control's
                // own width: about 560 for a 240-pixel slider. The weight keeps
                // nearly all free space beside the control, while a control
                // alone on its line takes all of it.
                .flex_basis(reference(296.))
                .flex_grow(10_000.)
                .min_w_0()
                .child(
                    div()
                        .typography(TypeRole::ControlLabel.style(), theme)
                        .text_color(c.text)
                        .child(label),
                )
                .when_some(description, |meta, description| {
                    meta.child(
                        div()
                            .max_w(reference(432.))
                            .typography(TypeRole::SupportingBody.style(), theme)
                            .text_color(c.muted)
                            .child(description),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_grow(1.)
                .min_w_0()
                .child(control),
        )
}

/// A named group introduced by its visible heading.
pub fn group(id: &'static str, label: &'static str, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .flex()
        .flex_col()
        .gap(theme.density.control_gap())
        .child(
            div()
                .id("heading")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(label)
                .typography(TypeRole::SmallTitle.style(), theme)
                .child(label),
        )
}

/// A polite live region that announces a changed message without moving
/// focus. It reserves one line of body text, so its height does not depend
/// on whether a message is shown.
pub fn status(id: &'static str, message: Option<SharedString>, theme: &Theme) -> Stateful<Div> {
    let body = TypeRole::Body.style();
    div()
        .id(id)
        .role(Role::Status)
        .typography(body, theme)
        .min_h(gpui::rems(body.size.0 * body.line_height))
        // GPUI has no live-region property; set it on this element's own node.
        .a11y_synthetic_children(|tree| tree.parent_node().set_live(Live::Polite))
        .when_some(message, |status, message| {
            status.aria_label(message.clone()).child(message)
        })
}

/// The group whose hover changes a control's glyph or track.
const GROUP: &str = "ui-control";

/// What a control paints in one state.
#[derive(Clone, Copy)]
pub(crate) struct Paint {
    fill: Hsla,
    line: Hsla,
    text: Hsla,
}

impl Paint {
    pub(crate) fn new(fill: Hsla, line: Hsla, text: Hsla) -> Self {
        Self { fill, line, text }
    }
}

/// A control's paint at rest, under the pointer and while pressed.
#[derive(Clone, Copy)]
pub(crate) struct Look {
    pub rest: Paint,
    pub hover: Paint,
    pub pressed: Paint,
}

impl Look {
    pub(crate) fn fixed(paint: Paint) -> Self {
        Self {
            rest: paint,
            hover: paint,
            pressed: paint,
        }
    }
}

/// Where the keyboard focus indicator sits. Inside keeps it visible in a
/// list that clips its rows.
#[derive(Clone, Copy)]
pub(crate) enum Ring {
    Outside,
    Inside,
}

pub(crate) fn transparent() -> Hsla {
    gpui::transparent_black()
}

fn square(control: Stateful<Div>) -> Stateful<Div> {
    control
        .flex_none()
        .justify_center()
        .size(ControlSize::Standard.height())
}

/// A control's glyph in the foreground role of its state (CLR-011).
pub(crate) fn glyph(role: IconRole, look: Look, unavailable: bool, theme: &Theme) -> gpui::Svg {
    let c = &theme.colors;
    let glyph = icon(role, theme);
    if unavailable {
        return glyph.text_color(if c.contrast {
            contrast_disabled(look.rest, c).text
        } else {
            faded(look.rest.text)
        });
    }
    glyph
        .text_color(look.rest.text)
        .group_hover(GROUP, |style| style.text_color(look.hover.text))
}

/// A pending button retains its resting glyph without gaining a hover state.
fn button_glyph(
    role: IconRole,
    look: Look,
    availability: Availability,
    theme: &Theme,
) -> gpui::Svg {
    if matches!(availability, Availability::Pending(_)) && !theme.colors.contrast {
        icon(role, theme).text_color(look.rest.text)
    } else {
        glyph(role, look, availability.reason().is_some(), theme)
    }
}

/// The square box of a checkbox or selection mark. It sits in the compact
/// icon slot, so it aligns with neighboring glyphs (CMP-004).
fn mark(state: CheckState, unavailable: bool, theme: &Theme) -> Div {
    let c = &theme.colors;
    let size = ControlSize::Compact.icon_slot();
    let (line, fill) = match state {
        CheckState::Unchecked => (c.box_line, c.box_fill),
        CheckState::Checked | CheckState::Mixed => (c.accent, c.accent),
    };
    let (line, fill, glyph) = match (unavailable, c.contrast) {
        (true, true) => (c.disabled, c.canvas, c.disabled),
        (true, false) => (faded(line), faded(fill), faded(c.on_accent)),
        (false, _) => (line, fill, c.on_accent),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(radius::SMALL)
        .border(BORDER)
        .border_color(line)
        .bg(fill)
        .map(|mark| match state {
            CheckState::Unchecked => mark,
            CheckState::Checked => mark.child(
                icon(IconRole::Check, theme)
                    .size(reference(12.))
                    .text_color(glyph),
            ),
            // A bar, not an icon role: its meaning must not change with the
            // icon family.
            CheckState::Mixed => mark.child(
                div()
                    .w(reference(8.))
                    .h(reference(2.))
                    .rounded_full()
                    .bg(glyph),
            ),
        })
}

/// A color of an unavailable control outside a contrast theme (CMP-020). Each
/// color fades instead of the whole control, so the keyboard focus indicator
/// on an explained, focusable control stays at full strength (A11Y-003).
pub(crate) fn faded(color: Hsla) -> Hsla {
    color.opacity(0.55)
}

/// An unavailable control under a contrast theme. Reduced opacity would lower
/// the contrast the user chose, so the system's disabled color marks it. A
/// filled control keeps its fill in that color, so an on or selected state
/// stays visible (CMP-007).
fn contrast_disabled(rest: Paint, c: &Palette) -> Paint {
    let line = if rest.line.a == 0. {
        transparent()
    } else {
        c.disabled
    };
    if rest.fill.a == 0. {
        Paint::new(transparent(), line, c.disabled)
    } else {
        Paint::new(c.disabled, line, c.canvas)
    }
}

/// A control's identity, accessible text, focus and availability, which every
/// control shares whatever its look and input.
pub(crate) struct Base {
    pub(crate) depth: f32,
    pub(crate) face_radius: gpui::Rems,
    pub element: Stateful<Div>,
    /// Why the control cannot be used now, if it cannot.
    pub unavailable: Option<&'static str>,
    pending: bool,
    /// Whether the keyboard focus indicator must show.
    pub indicated: bool,
    /// The window's owner and the control's focus, which decide whether a
    /// blocking surface excludes it.
    pub modality: FocusModality,
    pub focus: FocusHandle,
}

/// `tab_stop` is false for the options of a composite other than its entry
/// point; they still take focus from arrow keys, the pointer and assistive
/// technology. `hint` chooses the control's tooltip (CMP-023). `node` sets
/// accessible properties GPUI has no builder for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn base(
    control: Control,
    role: Role,
    tab_stop: bool,
    hint: Hint,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    node: impl FnOnce(&mut accesskit::Node) + 'static,
) -> Base {
    let Control {
        id,
        label,
        description,
        focus,
        availability,
    } = control;
    let unavailable = availability.reason();
    // The tooltip repeats text that assistive technology already has: the
    // name, and the reason in the description (COPY-008).
    let held = matches!(hint, Hint::Held);
    let lines: Vec<SharedString> = match hint {
        Hint::Reason => unavailable.into_iter().map(SharedString::from).collect(),
        Hint::Clipped(full) => full
            .into_iter()
            .chain(unavailable.map(SharedString::from))
            .collect(),
        Hint::Name | Hint::Held => std::iter::once(label.clone())
            .chain(unavailable.map(SharedString::from))
            .collect(),
    };
    let description = match (description, unavailable) {
        (Some(description), Some(reason)) => Some(format!("{description} {reason}").into()),
        (description, reason) => description.or(reason).map(SharedString::from),
    };
    let disabled = unavailable.is_some();
    let excluded = availability.excludes_focus();
    // An unavailable control takes no focus from any input method, including
    // assistive technology; focus it already holds stays (A11Y-002).
    let tracked = !excluded || focus.is_focused(window);
    let button = matches!(role, Role::Button | Role::RadioButton);
    let pressable = (button || role == Role::ListItem) && theme.animate && !disabled;
    let depth = if button {
        modality.presses.depth(focus, pressable, window)
    } else {
        0.
    };
    let element = div()
        .id(id)
        .relative()
        .when(pressable, |element| modality.presses.track(element, focus))
        .when(tracked, |element| {
            element.track_focus(&focus.clone().tab_stop(tab_stop && !excluded))
        })
        .role(role)
        .aria_label(label)
        .when_some(description, |element, description| {
            element.aria_description(description)
        })
        // GPUI has no disabled property; set it on this control's own node.
        .a11y_synthetic_children(move |tree| {
            let own = tree.parent_node();
            if disabled {
                own.set_disabled();
            }
            node(own);
        });
    // A control without a hint still reports its focus, so one it gains while
    // focused does not count as freshly focused.
    let held = lines.is_empty() || held;
    let element = tooltip::attach(element, lines, held, focus, modality, theme, window);
    let element = scroll::revealable(element, focus, modality);
    let indicated = modality.indicates(focus, window);
    let owner = modality.clone();
    let own_focus = focus.clone();
    let focus = focus.clone();
    let press_focus = focus.clone();
    let modality = modality.clone();
    // A press belongs to the control under it alone. A containing row that
    // also recorded the press would hold it once this control handled the
    // release, and could activate on a later release elsewhere (CMP-036).
    // GPUI runs this after the control's own press and click bookkeeping but
    // before its focus transfer, so the control moves focus itself.
    let presses = modality.presses.clone();
    let element = element.on_mouse_down(MouseButton::Left, move |_, window, cx| {
        cx.stop_propagation();
        if pressable {
            presses.down(&press_focus, window);
        }
        if !excluded {
            window.focus(&press_focus, cx);
        }
        window.prevent_default();
    });
    let element = match availability {
        Availability::Unavailable(_) | Availability::Pending(_) => element
            // Preventing every press keeps GPUI and any focusable ancestor
            // from moving focus onto it (A11Y-002).
            .on_any_mouse_down(|_, window, _| window.prevent_default()),
        Availability::Available | Availability::Blocked(_) => {
            let guard = modality.clone();
            element.on_a11y_action(
                AccessibleAction::Focus,
                guard.guard(&focus.clone(), move |_, window, cx| {
                    modality.set(true, window);
                    window.focus(&focus, cx);
                }),
            )
        }
    };
    // Without click or action listeners no input method can activate an
    // unavailable control (CMP-020).
    let element = match unavailable {
        Some(_) => element.cursor(CursorStyle::OperationNotAllowed),
        None => element,
    };
    Base {
        depth,
        face_radius: radius::CONTROL,
        element,
        unavailable,
        pending: matches!(availability, Availability::Pending(_)),
        indicated,
        modality: owner,
        focus: own_focus,
    }
}

#[allow(clippy::too_many_arguments)]
fn interactive(
    control: Control,
    role: Role,
    hint: Hint,
    look: Look,
    ring: Ring,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let base = base(control, role, true, hint, theme, modality, window, |_| {});
    activatable(base, look, ring, theme, activate)
}

/// Paints a control in its look and gives an available one its single
/// activation path.
pub(crate) fn activatable(
    base: Base,
    look: Look,
    ring: Ring,
    theme: &Theme,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    activatable_with_event(base, look, ring, theme, move |_, window, cx| {
        activate(window, cx)
    })
}

fn activatable_with_event(
    base: Base,
    look: Look,
    ring: Ring,
    theme: &Theme,
    activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let Base {
        depth,
        face_radius,
        element,
        unavailable,
        pending,
        indicated,
        modality,
        focus,
    } = base;
    let rest = match unavailable {
        Some(_) if c.contrast => contrast_disabled(look.rest, c),
        Some(_) if pending => look.rest,
        // Content the caller adds inherits the faded text color.
        Some(_) => Paint::new(
            faded(look.rest.fill),
            faded(look.rest.line),
            faded(look.rest.text),
        ),
        None => look.rest,
    };
    // A ring in the color of the fill under it would be invisible, as on a
    // selected row under a contrast theme.
    let ring_color = match ring {
        Ring::Inside if rest.fill == c.focus => rest.text,
        _ => c.focus,
    };
    let moving = depth != 0.;
    let held = modality.presses.held();
    let surface = move |color| if moving { transparent() } else { color };
    let element = element
        .group(GROUP)
        .flex()
        .items_center()
        .min_h(ControlSize::Standard.height())
        .typography(TypeRole::ControlLabel.style(), theme)
        .rounded(radius::CONTROL)
        // Every state keeps the same border width, so no state moves the
        // control or its neighbors (INT-007).
        .border(BORDER)
        .border_color(surface(rest.line))
        .bg(surface(rest.fill))
        .when(moving, |element| {
            element.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let mut face = bounds.dilate(BORDER);
                        let delta = motion::inset(face.size, depth);
                        let paint = if !face.contains(&window.mouse_position()) {
                            rest
                        } else if held {
                            look.pressed
                        } else {
                            look.hover
                        };
                        face.origin.x += delta.width;
                        face.origin.y += delta.height;
                        face.size.width -= delta.width * 2.;
                        face.size.height -= delta.height * 2.;
                        window.paint_quad(gpui::quad(
                            face,
                            face_radius.to_pixels(window.rem_size()),
                            paint.fill,
                            BORDER,
                            paint.line,
                            gpui::BorderStyle::Solid,
                        ));
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
        .text_color(rest.text)
        .when(indicated, |element| {
            element.child(focus_ring(ring, ring_color))
        });
    if unavailable.is_some() {
        return element;
    }
    let activate = Rc::new(activate);
    let click = Rc::clone(&activate);
    let Look { hover, pressed, .. } = look;
    // GPUI's click listener also handles Enter and Space on the focused
    // control, so keyboard and pointer share this single activation path.
    element
        .cursor_pointer()
        .hover(move |style| {
            style
                .bg(surface(hover.fill))
                .border_color(surface(hover.line))
                .text_color(hover.text)
        })
        .active(move |style| {
            style
                .bg(surface(pressed.fill))
                .border_color(surface(pressed.line))
                .text_color(pressed.text)
        })
        .on_click(move |event, window, cx| {
            // A nested control's activation is its own, never its row's.
            cx.stop_propagation();
            click(event, window, cx)
        })
        .on_a11y_action(
            AccessibleAction::Click,
            modality.guard(&focus, move |_, window, cx| {
                activate(&ClickEvent::default(), window, cx)
            }),
        )
}

/// The keyboard focus indicator: a 2-pixel ring in the focus role, drawn over
/// the control's edge without changing its layout (A11Y-003, INT-007).
pub(crate) fn focus_ring(ring: Ring, color: Hsla) -> Div {
    const WIDTH: Pixels = px(2.);
    let offset = match ring {
        // One pixel clear of the control's border.
        Ring::Outside => -(WIDTH + BORDER + px(1.)),
        Ring::Inside => px(0.),
    };
    div()
        .absolute()
        .top(offset)
        .left(offset)
        .right(offset)
        .bottom(offset)
        .rounded(match ring {
            Ring::Outside => reference(10.),
            Ring::Inside => radius::CONTROL,
        })
        .border(WIDTH)
        .border_color(color)
}
