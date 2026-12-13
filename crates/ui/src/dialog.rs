//! Blocking dialogs: one centered frame for confirmation, editing and review
//! (CMP-025–CMP-027, CMP-029, LAY-018, LAY-020, LAY-022, A11Y-014,
//! INT-011, INT-012, INT-026).
//!
//! A dialog is drawn in front of its window over one dim backdrop. The
//! backdrop takes every press, so nothing behind it receives pointer input,
//! and the dialog consumes every key that reaches it, so window commands and
//! the controls behind it never act; focus stays inside it and its own
//! popups. The window's overlay owner moves focus in when it opens and back
//! when it closes.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, BoxShadow, DispatchPhase, ElementId, FocusHandle, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, canvas, deferred, div, fill, point,
    prelude::FluentBuilder, px,
};

use crate::{
    Availability, Control, FocusModality, IconRole, Theme, TypeRole, Typography,
    layout::{BORDER, DIALOG_PADDING, OVERLAY_INSET, radius, reference},
    motion,
    overlay::{self, Modal},
    scroll::{self, Scroll, scroll_area},
};

/// Dialogs draw in front of the window's content; their popups and
/// tooltips draw in front of them. The order only paints: what blocks input
/// is the backdrop and the dialog's own focus and key handling (LAY-020).
pub(crate) const DIALOG_LAYER: usize = 1;
/// The width a dialog takes when the window allows it.
const WIDTH: f32 = 430.;
/// The space between a dialog's actions.
const ACTION_GAP: f32 = 9.;

/// A blocking dialog's identity, focus and dismissal.
pub struct Dialog<'a> {
    pub id: &'static str,
    /// Its heading and accessible name.
    pub title: SharedString,
    /// What it asks or does, shown at the top of its body and read as its
    /// description.
    pub description: Option<SharedString>,
    /// The dialog itself: its accessible starting point.
    pub focus: &'a FocusHandle,
    /// The control focused when it opens: a useful control, never an
    /// irreversible action only because it is primary (A11Y-014). When it is
    /// not drawn, the dialog itself is focused.
    pub initial: &'a FocusHandle,
    /// The owning region, which takes focus when the dialog closes and the
    /// control that opened it is gone (A11Y-015).
    pub fallback: &'a FocusHandle,
    pub dismiss: Dismiss,
}

/// What a dialog asks its owner to do.
pub type Request = Rc<dyn Fn(&mut Window, &mut App)>;

/// Whether the user may dismiss a dialog. Dismissal cancels the task; it
/// never consents to it (COPY-018).
pub enum Dismiss {
    /// Escape, the close button and a press on the backdrop ask the owner to
    /// cancel, and the owner closes the dialog by no longer drawing it.
    Cancel(Request),
    /// The task cannot be safely dismissed now, as while an operation that
    /// needs the dialog runs (CMP-027). Escape does nothing, and the close
    /// button stays in place, unavailable for this reason.
    Unavailable(&'static str),
}

/// A dialog's own state while it is drawn.
struct State {
    close: FocusHandle,
    /// A later frame, such as its data becoming ready,
    /// never replays its entry (INT-026).
    entry: motion::Entry,
    /// Whether the press under way began on the backdrop itself.
    pressed: Rc<Cell<bool>>,
    body: Scroll,
    body_focus: FocusHandle,
}

/// Draws `dialog` in front of its window with its heading, a close button,
/// `body` in a region that scrolls when the window is short, and `actions`
/// in a row that wraps when it is narrow. The owner draws it while it is
/// open and stops drawing it to close it.
pub fn dialog(
    dialog: Dialog,
    body: impl IntoElement,
    actions: Vec<AnyElement>,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    surface(dialog, body, actions, None, theme, modality, window, cx)
}

/// A right-edge panel. Docked panels are ordinary workspace regions;
/// overlays use the same blocking lifecycle as other dialogs.
pub struct Drawer {
    pub width: Pixels,
    pub docked: bool,
    /// Fraction visible, shared by the sliding panel and its backdrop.
    pub progress: f32,
    pub closing: bool,
    pub header_action: AnyElement,
    /// A second action next to the primary header action, or at the opposite edge when docked.
    pub secondary_action: Option<AnyElement>,
    pub resize: AnyElement,
    pub scroll: Scroll,
}

pub fn drawer(
    dialog: Dialog,
    body: impl IntoElement,
    options: Drawer,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    surface(
        dialog,
        body,
        Vec::new(),
        Some(options),
        theme,
        modality,
        window,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn surface(
    dialog: Dialog,
    body: impl IntoElement,
    actions: Vec<AnyElement>,
    drawer_options: Option<Drawer>,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let drawer = drawer_options.is_some();
    let closing = drawer_options
        .as_ref()
        .is_some_and(|options| options.closing);
    let progress = drawer_options.as_ref().map(|options| options.progress);
    let docked = drawer_options
        .as_ref()
        .is_some_and(|options| options.docked);
    let c = &theme.colors;
    let state = window.use_keyed_state(ElementId::from(dialog.focus), cx, |_, cx| State {
        close: cx.focus_handle().tab_stop(true),
        entry: motion::Entry::start(),
        pressed: Rc::default(),
        body: Scroll::default(),
        body_focus: cx.focus_handle().tab_stop(drawer),
    });
    let (close_focus, entry, pressed, scroll, body_focus) = {
        let state = state.read(cx);
        (
            state.close.clone(),
            progress
                .unwrap_or_else(|| state.entry.shown(motion::EMPHASIZED, theme.animate, window)),
            Rc::clone(&state.pressed),
            state.body.clone(),
            state.body_focus.clone(),
        )
    };
    // The backdrop covers the content below the title bar, whose caption
    // stays usable while the dialog blocks the content (LAY-001, LAY-020).
    let viewport = modality.content_size(window);
    let inset = OVERLAY_INSET.to_pixels(window.rem_size());
    let width = if let Some(options) = &drawer_options {
        options.width.min(viewport.width)
    } else {
        reference(WIDTH)
            .to_pixels(window.rem_size())
            .min(viewport.width - inset * 2.)
    };
    let cancel = match &dialog.dismiss {
        Dismiss::Cancel(cancel) => Some(Rc::clone(cancel)),
        Dismiss::Unavailable(_) => None,
    };
    let close = crate::icon_button(
        Control {
            id: if drawer {
                "drawer-close"
            } else {
                "dialog-close"
            },
            label: if drawer {
                format!("Close {}", dialog.title.to_lowercase())
            } else {
                "Close".to_owned()
            }
            .into(),
            description: None,
            focus: if drawer { dialog.initial } else { &close_focus },
            availability: match dialog.dismiss {
                Dismiss::Cancel(_) => Availability::Available,
                Dismiss::Unavailable(reason) => Availability::Unavailable(reason),
            },
        },
        IconRole::Close,
        theme,
        modality,
        window,
        {
            let cancel = cancel.clone();
            move |window, cx| {
                if let Some(cancel) = &cancel {
                    cancel(window, cx);
                }
            }
        },
    );
    let close = close.debug_selector(move || {
        if drawer {
            "drawer-close".into()
        } else {
            "dialog-close".into()
        }
    });
    let (header_action, secondary_action, resize, scroll) = match drawer_options {
        Some(options) => (
            Some(options.header_action),
            options.secondary_action,
            Some(options.resize),
            options.scroll,
        ),
        None => (None, None, None, scroll),
    };
    // The legacy dock has a floating unpin control, not the modal header.
    let (dock_action, header_action) = if docked {
        (header_action, None)
    } else {
        (None, header_action)
    };
    let (dock_secondary, header_secondary) = if docked {
        (secondary_action, None)
    } else {
        (None, secondary_action)
    };
    let header = div()
        .flex()
        .flex_none()
        .items_start()
        .when(drawer, |header| {
            header
                .items_center()
                .min_h(reference(48.))
                .px(reference(18.))
                .border_b(BORDER)
                .border_color(c.divider)
        })
        .justify_between()
        .gap(theme.density.control_gap())
        .child(
            div()
                .id("dialog-title")
                .min_w_0()
                .role(Role::Heading)
                .aria_level(2)
                .typography(
                    if drawer {
                        crate::TypeStyle {
                            weight: gpui::FontWeight::SEMIBOLD,
                            ..TypeRole::Caption.style()
                        }
                    } else {
                        TypeRole::DialogTitle.style()
                    },
                    theme,
                )
                .text_color(if drawer { c.muted } else { c.text_strong })
                .child(if drawer {
                    SharedString::from(dialog.title.to_uppercase())
                } else {
                    dialog.title.clone()
                }),
        )
        .child(if let Some(action) = header_action {
            div()
                .flex()
                .items_center()
                .gap(reference(4.))
                .child(action)
                .children(header_secondary)
                .child(close)
                .into_any_element()
        } else {
            close.into_any_element()
        });
    // The body's scrollbar sits in the dialog's padding, so its text keeps
    // the frame's width.
    let body = scroll_area(
        div()
            .id("dialog-body")
            .flex_1()
            .min_h_0()
            .when(drawer, |body| {
                body.track_focus(&body_focus)
                    .role(Role::Group)
                    .aria_label("Details content")
                    .border(BORDER)
                    .border_color(if modality.indicates(&body_focus, window) {
                        c.focus
                    } else {
                        gpui::transparent_black()
                    })
            })
            .when(!drawer, |body| body.mt(reference(20.)).mr(-scroll::GUTTER)),
        &scroll,
        theme,
        modality,
        div()
            .flex()
            .flex_col()
            .gap(reference(10.))
            .when(drawer, |body| {
                body.py(reference(22.))
                    .px(reference(if docked { 20. } else { 22. }))
                    .min_w_0()
            })
            .children(
                dialog
                    .description
                    .clone()
                    .map(|description| div().text_color(c.muted).child(description)),
            )
            .child(body),
    );
    let footer = div()
        .flex()
        .flex_none()
        .flex_wrap()
        .justify_end()
        .gap(reference(ACTION_GAP))
        .mt(reference(20.))
        .children(actions);
    let shadow = if c.contrast {
        Vec::new()
    } else {
        vec![BoxShadow {
            color: gpui::black().opacity(if theme.dark { 0.42 } else { 0.2 }),
            offset: point(px(0.), px(24.)),
            blur_radius: px(64.),
            spread_radius: px(0.),
            inset: false,
        }]
    };
    let keys = {
        let modality = modality.clone();
        let cancel = cancel.clone();
        move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
            // A blocking dialog keeps every key from the window behind it
            // (INT-011, FE-016).
            cx.stop_propagation();
            let keystroke = &event.keystroke;
            match keystroke.key.as_str() {
                "escape" if !keystroke.modifiers.modified() => {
                    // Dismissal restores focus without changing input modality.
                    if let Some(cancel) = &cancel {
                        cancel(window, cx);
                    }
                }
                "tab" => {
                    modality.keyboard_input(window);
                    overlay::step(&modality, !keystroke.modifiers.shift, None, window, cx);
                }
                _ => {}
            }
        }
    };
    let id = dialog.id;
    let frame = div()
        .id(id)
        .debug_selector(move || id.into())
        .track_focus(dialog.focus)
        .role(if docked { Role::Region } else { Role::Dialog })
        .aria_label(dialog.title.clone())
        .when(docked, |frame| {
            overlay::region(frame, dialog.title, dialog.focus, modality)
        })
        .when_some(dialog.description, |frame, description| {
            frame.aria_description(description)
        })
        .when(closing, |frame| {
            frame.a11y_synthetic_children(|tree| tree.parent_node().set_hidden())
        })
        .when(!docked && !closing, |frame| {
            frame.a11y_synthetic_children(|tree| tree.parent_node().set_modal())
        })
        .flex()
        .flex_col()
        .w(width)
        .flex_none()
        .when(!drawer, |frame| {
            frame
                .max_h(viewport.height - inset * 2.)
                .p(DIALOG_PADDING)
                .border(BORDER)
                .rounded(radius::DIALOG)
                .bg(c.dialog)
        })
        .when(drawer, |frame| {
            frame
                .h(viewport.height)
                .relative()
                .left(width * (1. - entry))
                .border_l(BORDER)
                .bg(c.canvas)
        })
        .border_color(c.divider)
        .text_color(c.text)
        .typography(TypeRole::Body.style(), theme)
        .when(!docked, |frame| frame.shadow(shadow))
        .when(!drawer, |frame| frame.opacity(entry))
        .when(!docked, |frame| frame.on_key_down(keys))
        // A press or release inside the dialog, such as the end of a drag
        // that began on the backdrop or the start of one that ends there,
        // is not a press on the backdrop.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Left, {
            let pressed = Rc::clone(&pressed);
            move |_, _, cx| {
                pressed.set(false);
                cx.stop_propagation();
            }
        })
        .when(!docked, |frame| frame.child(header))
        .child(body)
        .when_some(dock_action, |frame, action| {
            frame.child(
                div()
                    .absolute()
                    .top(reference(14.))
                    .right(reference(18.))
                    .bg(c.canvas)
                    .child(action),
            )
        })
        .when_some(dock_secondary, |frame, action| {
            frame.child(
                div()
                    .absolute()
                    .top(reference(14.))
                    .left(reference(18.))
                    .bg(c.canvas)
                    .child(action),
            )
        })
        .children(resize)
        // Shield only the departing panel. The exposed workspace is live.
        .when(closing, |frame| {
            frame.child(div().absolute().inset_0().occlude())
        })
        .when(!drawer, |frame| frame.child(footer));
    if docked {
        return frame.into_any_element();
    }
    let modal = Modal {
        focus: dialog.focus.clone(),
        initial: dialog.initial.clone(),
        fallback: dialog.fallback.clone(),
    };
    let backdrop_color = gpui::black().opacity(if theme.dark { 0.38 } else { 0.24 });
    let animate = theme.animate;
    let owner = modality.clone();
    let reset = Rc::clone(&pressed);
    let unclaim = modality.clone();
    let scrim = canvas(
        move |_, window, cx| {
            if closing {
                overlay::retire(&owner, modal.focus.clone());
                progress
            } else {
                overlay::register(&owner, modal.clone(), progress, animate, window, cx)
            }
        },
        move |bounds, shown, window, _| {
            if let Some(shown) = shown {
                window.paint_quad(fill(bounds, backdrop_color.opacity(shown)));
            }
            if closing {
                return;
            }
            // Every press starts unclaimed and not on the backdrop.
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    reset.set(false);
                    unclaim.take_claim();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let backdrop = div()
        .id("dialog-backdrop")
        .when(!closing, |backdrop| backdrop.occlude())
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .when(drawer, |backdrop| backdrop.justify_end().overflow_hidden())
        .w(viewport.width)
        .h(viewport.height)
        .child(scrim)
        .child(frame)
        .when_some(cancel.filter(|_| !closing), |backdrop, cancel| {
            let claim = modality.clone();
            let down = Rc::clone(&pressed);
            backdrop
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    // A press that closed one of the dialog's popups closes
                    // only that popup.
                    down.set(!claim.take_claim());
                })
                .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                    if pressed.take() {
                        cancel(window, cx);
                    }
                })
        });
    deferred(
        anchored()
            .position(point(px(0.), modality.chrome()))
            .child(backdrop),
    )
    .with_priority(DIALOG_LAYER)
    .into_any_element()
}
