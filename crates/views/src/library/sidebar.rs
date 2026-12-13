use super::*;
use gpui::{MouseButton, MouseMoveEvent, MouseUpEvent, canvas};
use ui::layout::{SIDEBAR_COLLAPSED_WIDTH, SIDEBAR_WIDTHS};

#[derive(Default)]
pub(super) struct Sidebar {
    pub(super) collapsed: bool,
    pub(super) width: Pixels,
    pub(super) resizable: bool,
    drag: Option<Drag>,
    transitioning: bool,
}

struct Drag {
    start: Pixels,
    offset: Pixels,
    width: Pixels,
    pending: bool,
}

// Leave the workspace the room it has at the normal minimum window
// width with the widest sidebar. A temporary constraint is never saved.
fn maximum(content: Pixels) -> Pixels {
    (content - px(540.))
        .floor()
        .clamp(ui::layout::SIDEBAR_NARROW_WIDTH, *SIDEBAR_WIDTHS.end())
}

impl LibraryView {
    pub(crate) fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.drag = None;
        self.sidebar.collapsed = !self.sidebar.collapsed;
        self.sidebar.transitioning = true;
        if self.focus.resize.is_focused(window) {
            window.focus(&self.focus.toggle, cx);
        }
        cx.notify();
    }

    // Sample once, before either plane is drawn. Only collapse animates.
    pub(crate) fn title_leading(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = self.modality.content_size(window).width;
        let collapsed = self.sidebar.collapsed;
        let rail = SIDEBAR_COLLAPSED_WIDTH.to_pixels(window.rem_size());
        let target = if collapsed {
            rail
        } else {
            self.sidebar
                .drag
                .as_mut()
                .map(|drag| {
                    drag.pending = false;
                    drag.width
                })
                .or_else(|| self.presentation.sidebar_width.map(|w| px(f32::from(w))))
                .unwrap_or_else(|| sidebar_width(content))
                .min(maximum(content))
        };
        // Sample the width itself so a grab can pause expansion at the
        // visible edge and release can resume toward the saved width.
        let width = px(ui::tween(
            "sidebar-collapse",
            f32::from(target),
            ui::STANDARD,
            theme.animate && self.sidebar.transitioning && self.sidebar.drag.is_none(),
            window,
            cx,
        ))
        .round();
        if self.sidebar.drag.is_none() && width == target.round() {
            self.sidebar.transitioning = false;
        }
        self.sidebar.width = width;
        self.sidebar.resizable = !collapsed && width >= *SIDEBAR_WIDTHS.start();
        let view = cx.weak_entity();
        let action = if collapsed {
            gpui::AccessibleAction::Expand
        } else {
            gpui::AccessibleAction::Collapse
        };
        let disclosure = cx.weak_entity();
        let toggle_size = px(28.);
        let toggle = ui::icon_button(
            Control {
                id: "toggle-sidebar",
                label: if collapsed {
                    "Expand sidebar"
                } else {
                    "Collapse sidebar"
                }
                .into(),
                description: None,
                focus: &self.focus.toggle,
                availability: Availability::Available,
            },
            IconRole::Sidebar,
            theme,
            &self.modality,
            window,
            move |window, cx| {
                let _ = view.update(cx, |v, cx| v.toggle_sidebar(window, cx));
            },
        )
        .aria_expanded(!collapsed)
        .on_a11y_action(
            action,
            self.modality
                .guard(&self.focus.toggle, move |_, window, cx| {
                    let _ = disclosure.update(cx, |view, cx| {
                        if view.sidebar.collapsed == collapsed {
                            view.toggle_sidebar(window, cx);
                        }
                    });
                }),
        )
        .debug_selector(|| "toggle-sidebar".into())
        .min_h(toggle_size)
        .size(toggle_size);
        let c = &theme.colors;
        div()
            .id("library-title")
            .debug_selector(|| "library-title".into())
            .flex()
            .flex_none()
            .items_center()
            .w(width)
            .h_full()
            .pr((rail - toggle_size - ui::layout::BORDER) / 2.)
            .bg(c.sidebar)
            .border_r(ui::layout::BORDER)
            .border_color(c.quiet_divider)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pt(px(4.))
                    .window_control_area(WindowControlArea::Drag)
                    .when(
                        !collapsed && width >= window.rem_size() * (153. / 16.),
                        |d| {
                            d.pl(rems(21. / 16.)).child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .typography(TypeRole::ApplicationTitle.style(), theme)
                                    .text_color(c.text)
                                    .child("Archeion"),
                            )
                        },
                    ),
            )
            .child(toggle)
            .into_any_element()
    }

    pub(super) fn cancel_resize(&mut self, cx: &mut Context<Self>) {
        if self.sidebar.drag.take().is_some() {
            cx.notify();
        }
    }

    fn commit_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        if self.sidebar.collapsed {
            return;
        }
        let save = self.actions.resize_sidebar;
        let value = f32::from(width).round() as u16;
        if self.presentation.sidebar_width != Some(value) {
            self.presentation.sidebar_width = Some(value);
            cx.defer(move |cx| save(value, cx));
            cx.notify();
        }
    }

    pub(super) fn resize_handle(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        let max = maximum(self.modality.content_size(window).width);
        let width = self.sidebar.width;
        let control = Control {
            id: "resize-sidebar",
            label: "Resize sidebar".into(),
            description: Some(
                "Use Left and Right to resize, Shift for larger steps, Home or End for the limits.",
            ),
            focus: &self.focus.resize,
            availability: Availability::Available,
        };
        let range = ui::SliderRange::new(
            f32::from(*SIDEBAR_WIDTHS.start()).into(),
            f32::from(max).into(),
            8.,
        );
        let handle = ui::splitter(
            control,
            f32::from(width).into(),
            range,
            false,
            self.sidebar.drag.is_some(),
            theme,
            &self.modality,
            window,
            move |value, _, cx| {
                let _ = view.update(cx, |v, cx| {
                    v.cancel_resize(cx);
                    let next = px(value as f32);
                    if next != width {
                        v.commit_width(next, cx);
                    }
                });
            },
        );
        let moved = cx.weak_entity();
        let released = cx.weak_entity();
        handle
            .debug_selector(|| "resize-sidebar".into())
            .absolute()
            .left(width - ui::layout::BORDER)
            .top_0()
            .h_full()
            .w(px(6.))
            .border_r(px(0.))
            .border_l(px(2.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, event: &gpui::MouseDownEvent, _, cx| {
                    v.sidebar.drag = Some(Drag {
                        start: width,
                        offset: width - event.position.x,
                        width,
                        pending: false,
                    });
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|v, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && v.sidebar.drag.is_some() {
                    v.cancel_resize(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if !phase.capture() {
                                return;
                            }
                            let _ = moved.update(cx, |v, cx| {
                                let Some(drag) = &mut v.sidebar.drag else {
                                    return;
                                };
                                if event.pressed_button != Some(MouseButton::Left) {
                                    v.cancel_resize(cx);
                                    return;
                                }
                                cx.stop_propagation();
                                let next = (event.position.x + drag.offset)
                                    .round()
                                    .clamp(*SIDEBAR_WIDTHS.start(), max);
                                if next == drag.width {
                                    return;
                                }
                                drag.width = next;
                                if !drag.pending {
                                    drag.pending = true;
                                    cx.notify();
                                }
                            });
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if !phase.capture() || event.button != MouseButton::Left {
                                return;
                            }
                            let _ = released.update(cx, |v, cx| {
                                if let Some(drag) = v.sidebar.drag.take() {
                                    cx.stop_propagation();
                                    let next = (event.position.x + drag.offset)
                                        .round()
                                        .clamp(*SIDEBAR_WIDTHS.start(), max);
                                    if next != drag.start {
                                        v.commit_width(next, cx);
                                    }
                                    cx.notify();
                                }
                            });
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}
