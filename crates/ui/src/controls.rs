use std::rc::Rc;

use gpui::{
    AccessibleAction, App, CursorStyle, Div, FocusHandle, Hsla, InteractiveElement, MouseButton,
    ParentElement, Pixels, Role, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Toggled, Window, accesskit::Live, div, prelude::FluentBuilder, px,
};

use crate::{
    ControlSize, FocusModality, IconRole, Palette, Theme, TypeRole, Typography, icon,
    layout::{BORDER, radius, reference},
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
    /// Waiting for a prerequisite the user can resolve. The control stays in
    /// the Tab order and takes focus from the pointer, so every user can
    /// reach the reason.
    Blocked(&'static str),
}

impl Availability {
    fn reason(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::Unavailable(reason) | Self::Blocked(reason) => Some(reason),
        }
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
    let c = &theme.colors;
    let filled = |fill, strong, pressed, text| Look {
        rest: Paint::new(fill, fill, text),
        hover: Paint::new(strong, strong, text),
        pressed: Paint::new(pressed, pressed, text),
    };
    let neutral = |line| Look {
        rest: Paint::new(transparent(), line, c.text),
        hover: Paint::new(c.hover, c.line, c.text_strong),
        pressed: Paint::new(c.pressed, c.line, c.text_strong),
    };
    let look = match variant {
        ButtonVariant::Primary => filled(c.accent, c.accent_strong, c.accent_pressed, c.on_accent),
        ButtonVariant::Destructive => {
            filled(c.danger, c.danger_strong, c.danger_pressed, c.on_danger)
        }
        ButtonVariant::Secondary => neutral(c.line),
        ButtonVariant::Ghost => neutral(c.quiet_line),
    };
    let label = control.label.clone();
    interactive(
        control,
        Role::Button,
        look,
        Ring::Outside,
        theme,
        modality,
        window,
        activate,
    )
    .justify_center()
    .px_3p5()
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
    let c = &theme.colors;
    let unavailable = control.availability.reason().is_some();
    let look = Look {
        rest: Paint::new(transparent(), c.quiet_line, c.muted),
        hover: Paint::new(c.hover, c.quiet_line, c.text_strong),
        pressed: Paint::new(c.pressed, c.quiet_line, c.text_strong),
    };
    square(interactive(
        control,
        Role::Button,
        look,
        Ring::Outside,
        theme,
        modality,
        window,
        activate,
    ))
    .child(glyph(role, look, unavailable, theme))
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
        let selected = Paint::new(c.selected, c.quiet_line, c.selected_text);
        Look {
            rest: selected,
            hover: selected,
            pressed: selected,
        }
    } else {
        Look {
            rest: Paint::new(transparent(), c.quiet_line, c.muted),
            hover: Paint::new(c.hover, c.quiet_line, c.text_strong),
            pressed: Paint::new(c.pressed, c.quiet_line, c.text_strong),
        }
    };
    square(interactive(
        control,
        Role::Button,
        look,
        Ring::Outside,
        theme,
        modality,
        window,
        toggle,
    ))
    .aria_toggled(Toggled::from(on))
    .child(glyph(role, look, unavailable, theme))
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
    let c = &theme.colors;
    let label = control.label.clone();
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
    let track = div()
        .flex()
        .flex_none()
        .items_center()
        .when(on, |track| track.justify_end())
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
        .child(
            div()
                .size(reference(16.))
                .rounded_full()
                .bg(if unavailable && c.contrast {
                    c.disabled
                } else {
                    thumb
                }),
        );
    interactive(
        control,
        Role::Switch,
        Look::fixed(text),
        Ring::Outside,
        theme,
        modality,
        window,
        toggle,
    )
    .aria_toggled(Toggled::from(on))
    .justify_between()
    .gap(theme.density.control_gap())
    .child(div().min_w_0().child(label))
    .child(track)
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

/// The shared square selection mark on its own: a decorative indicator for an
/// item whose own control exposes the selection, such as a selectable book
/// card (CMP-011, CMP-036). It never takes focus or input.
pub fn selection_mark(state: CheckState, theme: &Theme) -> Div {
    mark(state, false, theme)
}

/// A selectable row in a list (CMP-036, CLR-008). Selection fills the whole
/// row, distinct from hover and from the keyboard focus indicator. The caller
/// composes the row's content; an interactive child keeps its own action and
/// hit area, and activating it does not activate the row.
pub fn list_row(
    control: Control,
    selected: bool,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let look = if selected {
        Look::fixed(Paint::new(c.selected, transparent(), c.selected_text))
    } else {
        Look {
            rest: Paint::new(transparent(), transparent(), c.text),
            hover: Paint::new(c.hover, transparent(), c.text_strong),
            pressed: Paint::new(c.pressed, transparent(), c.text_strong),
        }
    };
    interactive(
        control,
        Role::ListBoxOption,
        look,
        Ring::Inside,
        theme,
        modality,
        window,
        activate,
    )
    .aria_selected(selected)
    .w_full()
    .gap(theme.density.control_gap())
    .px_3()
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
struct Paint {
    fill: Hsla,
    line: Hsla,
    text: Hsla,
}

impl Paint {
    fn new(fill: Hsla, line: Hsla, text: Hsla) -> Self {
        Self { fill, line, text }
    }
}

/// A control's paint at rest, under the pointer and while pressed.
#[derive(Clone, Copy)]
struct Look {
    rest: Paint,
    hover: Paint,
    pressed: Paint,
}

impl Look {
    fn fixed(paint: Paint) -> Self {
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

fn transparent() -> Hsla {
    gpui::transparent_black()
}

fn square(control: Stateful<Div>) -> Stateful<Div> {
    control
        .flex_none()
        .justify_center()
        .size(ControlSize::Standard.height())
}

/// A control's glyph in the foreground role of its state (CLR-011).
fn glyph(role: IconRole, look: Look, unavailable: bool, theme: &Theme) -> gpui::Svg {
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

#[allow(clippy::too_many_arguments)]
fn interactive(
    control: Control,
    role: Role,
    look: Look,
    ring: Ring,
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
        availability,
    } = control;
    let c = &theme.colors;
    let unavailable = availability.reason();
    let description = match (description, unavailable) {
        (Some(description), Some(reason)) => Some(format!("{description} {reason}").into()),
        (description, reason) => description.or(reason).map(SharedString::from),
    };
    let rest = match unavailable {
        Some(_) if c.contrast => contrast_disabled(look.rest, c),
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
        Ring::Inside if rest.fill == c.focus => c.selected_text,
        _ => c.focus,
    };
    // An unavailable control takes no focus from any input method, including
    // assistive technology; focus it already holds stays (A11Y-002).
    let tracked = !matches!(availability, Availability::Unavailable(_)) || focus.is_focused(window);
    let element = div()
        .id(id)
        .group(GROUP)
        .relative()
        .when(tracked, |element| {
            element.track_focus(
                &focus
                    .clone()
                    .tab_stop(!matches!(availability, Availability::Unavailable(_))),
            )
        })
        .role(role)
        .aria_label(label)
        .when_some(description, |element, description| {
            element.aria_description(description)
        })
        .flex()
        .items_center()
        .min_h(ControlSize::Standard.height())
        .typography(TypeRole::ControlLabel.style(), theme)
        .rounded(radius::CONTROL)
        // Every state keeps the same border width, so no state moves the
        // control or its neighbors (INT-007).
        .border(BORDER)
        .border_color(rest.line)
        .bg(rest.fill)
        .text_color(rest.text)
        .when(modality.indicates(focus, window), |element| {
            element.child(focus_ring(ring, ring_color))
        });
    let focus = focus.clone();
    let modality = modality.clone();
    let accessible_focus = move |element: Stateful<Div>| {
        element.on_a11y_action(AccessibleAction::Focus, move |_, window, cx| {
            modality.set(true, window);
            window.focus(&focus, cx);
        })
    };
    if unavailable.is_some() {
        // GPUI has no disabled property; set it on this control's own node.
        // Without click or action listeners no input method can activate it.
        // Stopping the release keeps a containing row from activating
        // instead (CMP-020).
        let element = element
            .cursor(CursorStyle::OperationNotAllowed)
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .a11y_synthetic_children(|tree| tree.parent_node().set_disabled());
        return match availability {
            Availability::Blocked(_) => accessible_focus(element),
            // Preventing the default press keeps GPUI (and any focusable
            // ancestor) from moving focus onto it (A11Y-002).
            _ => element.on_any_mouse_down(|_, window, _| window.prevent_default()),
        };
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
                .bg(hover.fill)
                .border_color(hover.line)
                .text_color(hover.text)
        })
        .active(move |style| {
            style
                .bg(pressed.fill)
                .border_color(pressed.line)
                .text_color(pressed.text)
        })
        .on_click(move |_, window, cx| {
            // A nested control's activation is its own, never its row's.
            cx.stop_propagation();
            click(window, cx)
        })
        .map(accessible_focus)
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            activate(window, cx)
        })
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
