//! Selects and searchable pickers (CMP-014, CMP-015, A11Y-010, INT-010).
//!
//! Both show the committed value in a trigger and open a list of the
//! owner's actual choices with a mark on the committed one. Moving through
//! the list never commits: only Enter, Space, a click or assistive
//! technology choosing an option does, and only when the value changes.

use std::rc::Rc;

use gpui::{
    AccessibleAction, App, AppContext, Context, Div, ElementId, Entity, EntityInputHandler,
    FocusHandle, InteractiveElement, KeyDownEvent, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Window, accesskit::Live, div,
    prelude::FluentBuilder, px,
};

use crate::{
    Availability, Control, ControlSize, FocusModality, IconRole, TextInput, TextInputEvent, Theme,
    TypeRole, Typography,
    controls::{Look, Paint, Ring, activatable, base, glyph, transparent},
    layout::{BORDER, radius, reference},
    popup::{self, Ends, Next, Opening, Popup},
    scroll::region,
    text_input::Backspace,
    tooltip::Hint,
};

/// One choice of a select or picker.
pub struct Choice<T> {
    pub value: T,
    pub label: SharedString,
    /// Why the choice cannot be made now. The option then takes no input,
    /// the arrow keys skip it and its reason joins its description; a
    /// committed value that is no longer available keeps showing this way.
    pub unavailable: Option<&'static str>,
}

/// The text of a searchable picker, which its owner words for its catalog.
pub struct SearchCopy {
    /// The accessible name of the search field.
    pub field: &'static str,
    pub placeholder: &'static str,
    /// The name of the action that empties the search field.
    pub clear: &'static str,
    /// Shown when no choice matches the query.
    pub no_match: &'static str,
    /// Shown instead while the owner is still loading the catalog, so an
    /// incomplete list never reads as a complete one (CMP-015).
    pub pending: Option<&'static str>,
}

/// A select: a trigger showing the committed value that opens the list of
/// choices.
///
/// Enter, Space or a press opens the list on the committed choice; Down and
/// Up open it on the next or previous available choice, Home and End on the
/// first and last. Arrow keys, Home and End move without committing; Enter,
/// Space or a click commits and closes, Escape closes without a change and
/// Tab leaves. Focus returns to the trigger. `choose` receives only a value
/// other than `value`; the owner commits it and passes the result back.
#[allow(clippy::too_many_arguments)]
pub fn select<T: Clone + PartialEq + 'static>(
    control: Control,
    choices: Vec<Choice<T>>,
    value: &T,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
    choose: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let popup = Popup::state(control.focus, window, cx);
    if control.availability != Availability::Available {
        popup::dismiss(&popup, window, cx);
    }
    let origin = control.focus.clone();
    let name = control.label.clone();
    let handles: Rc<[FocusHandle]> = popup
        .update(cx, |popup, cx| popup.handles(choices.len(), cx))
        .into();
    let reachable: Rc<[usize]> = available(&choices).collect();
    let committed = choices.iter().position(|choice| &choice.value == value);
    let entry = committed
        .filter(|index| reachable.contains(index))
        .or_else(|| reachable.first().copied());
    let label = committed.map(|index| choices[index].label.clone());
    let open = {
        let popup = popup.clone();
        let reachable = Rc::clone(&reachable);
        let modality = modality.clone();
        move |key: &str, window: &mut Window, cx: &mut App| {
            let from = committed.unwrap_or(usize::MAX);
            let target = match key {
                "down" => reachable
                    .iter()
                    .copied()
                    .find(|&index| index > from)
                    .or(entry),
                "up" => reachable
                    .iter()
                    .rev()
                    .copied()
                    .find(|&index| index < from)
                    .or(entry),
                "home" => reachable.first().copied(),
                "end" => reachable.last().copied(),
                _ => entry,
            };
            popup::open(&popup, opening(&origin), target, &modality, window, cx);
        }
    };
    let trigger = trigger(control, label, &popup, theme, modality, window, cx, open);
    if popup.read(cx).open.is_none() {
        return trigger;
    }
    let rows = rows(
        &choices, value, &handles, &popup, theme, modality, window, choose,
    );
    let keys = popup::list_keys(&popup, handles, reachable, modality);
    let list = popup::list(
        "options",
        &popup,
        theme,
        modality,
        cx,
        div()
            .flex()
            .flex_col()
            .children(rows.into_iter().map(|(_, row)| row)),
    );
    // The list is at least as wide as its trigger and widens to keep each
    // choice on one line; a choice longer than the limit wraps. Its height
    // is bounded and scrolls, so a long catalog never runs past its context.
    let width = popup.read(cx).anchor.get().map(|anchor| anchor.size.width);
    let frame = popup::frame("listbox", &popup, theme, modality, window, cx)
        .when_some(width, |frame, width| frame.min_w(width))
        .max_w(reference(400.))
        .max_h(
            (modality.content_size(window).height - popup::MARGIN * 2.)
                .min(reference(320.).to_pixels(window.rem_size())),
        )
        .track_focus(&popup.read(cx).surface)
        .role(Role::ListBox)
        .aria_label(name)
        .on_key_down(keys)
        .child(list);
    trigger.child(popup::place(frame, &popup, modality, cx))
}

/// A picker for a catalog too long to scan, such as installed fonts: a
/// select whose list opens with a search field (CMP-015).
///
/// The field takes focus and keeps its own editing keys, Home and End
/// included. Typing filters the choices by a case-insensitive match on their
/// labels; Enter commits the first available match. Down moves into the
/// list, where the arrow keys stop at either end and Up from the first
/// choice returns to the field, as does typing. Escape closes without a
/// change, Tab leaves, and reopening starts a new search.
#[allow(clippy::too_many_arguments)]
pub fn search_picker<T: Clone + PartialEq + 'static>(
    control: Control,
    choices: Vec<Choice<T>>,
    value: &T,
    copy: SearchCopy,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
    choose: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let popup = Popup::state(control.focus, window, cx);
    if control.availability != Availability::Available {
        popup::dismiss(&popup, window, cx);
    }
    let origin = control.focus.clone();
    let name = control.label.clone();
    let search = window.use_keyed_state(
        ElementId::from((ElementId::from(control.focus), "search")),
        cx,
        |window, cx| Search::new(&copy, &popup, modality, window, cx),
    );
    let input = search.read(cx).input.clone();
    let field = input.read(cx).focus_handle().clone();
    let handles = popup.update(cx, |popup, cx| popup.handles(choices.len(), cx));
    let committed = choices.iter().position(|choice| &choice.value == value);
    let label = committed.map(|index| choices[index].label.clone());
    let open = {
        let popup = popup.clone();
        let input = input.clone();
        let field = field.clone();
        let modality = modality.clone();
        move |_: &str, window: &mut Window, cx: &mut App| {
            input.update(cx, |input, cx| input.set_text("", window, cx));
            popup::open(&popup, opening(&origin), None, &modality, window, cx);
            window.focus(&field, cx);
        }
    };
    let trigger = trigger(control, label, &popup, theme, modality, window, cx, open);
    if popup.read(cx).open.is_none() {
        return trigger;
    }

    let query = input.read(cx).text().trim().to_lowercase();
    let shown: Rc<[usize]> = matching(&choices, &query).collect();
    let reachable: Rc<[usize]> = shown
        .iter()
        .copied()
        .filter(|&index| choices[index].unavailable.is_none())
        .collect();
    let first = first_match(&choices, &query);
    let entry = committed
        .filter(|index| query.is_empty() && reachable.contains(index))
        .or_else(|| reachable.first().copied());
    let choose: Choose<T> = Rc::new(choose);
    let choices: Rc<[Choice<T>]> = choices.into();
    search.update(cx, |search, cx| {
        // A new query starts its results from the top.
        if search.query != query {
            search.query.clone_from(&query);
            popup
                .read(cx)
                .scroll
                .handle
                .set_offset(gpui::point(px(0.), px(0.)));
        }
        // Enter commits the first available match of the field's text when
        // Enter arrives, which an edit may have changed since this render.
        let popup = popup.clone();
        let input = input.clone();
        let choices = Rc::clone(&choices);
        let choose = Rc::clone(&choose);
        let value = value.clone();
        search.submit = Some(Rc::new(move |window: &mut Window, cx: &mut App| {
            let query = input.read(cx).text().trim().to_lowercase();
            let Some(index) = first_match(&choices, &query) else {
                return;
            };
            popup::close(&popup, true, window, cx);
            if choices[index].value != value {
                choose(choices[index].value.clone(), window, cx);
            }
        }));
    });
    let message = match copy.pending {
        Some(pending) => Some(pending),
        None if shown.is_empty() => Some(copy.no_match),
        None => None,
    };
    let mut rows = rows(
        &choices,
        value,
        &handles,
        &popup,
        theme,
        modality,
        window,
        {
            let choose = Rc::clone(&choose);
            move |value, window, cx| choose(value, window, cx)
        },
    );
    rows.retain(|(index, _)| shown.contains(index));
    let rows = rows.into_iter().map(|(index, row)| {
        // The match Enter commits is marked while the field has focus, with
        // an edge that neither the pointer's fill nor the committed fill
        // uses. Every option keeps the edge's width, so marking moves nothing.
        let marked = Some(index) == first && field.is_focused(window);
        row.rounded(radius::SMALL)
            .border_l(reference(3.))
            .border_color(if marked { c.accent } else { transparent() })
    });

    let keys = {
        let popup = popup.clone();
        let modality = modality.clone();
        let field = field.clone();
        let input = input.clone();
        move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            let stroke = &event.keystroke;
            let key = stroke.key.as_str();
            let in_field = field.is_focused(window);
            let current = handles.iter().position(|focus| focus.is_focused(window));
            if key == "tab" {
                cx.stop_propagation();
                popup::leave(&popup, event, &modality, window, cx);
                return;
            }
            // AltGr arrives as Ctrl+Alt with a character, which is typing.
            let chord =
                stroke.modifiers.modified() && !stroke.modifiers.shift && stroke.key_char.is_none();
            if in_field {
                // The field's own key context keeps window commands out.
                if chord {
                    return;
                }
                // The field keeps every key but these two, which enter the
                // list; it handles Escape itself.
                let target = match key {
                    "down" => entry,
                    "up" => reachable.last().copied(),
                    _ => return,
                };
                cx.stop_propagation();
                if let Some(target) = target {
                    modality.keyboard_input(window);
                    window.focus(&handles[target], cx);
                }
                return;
            }
            // Focus is in the list or on the popup itself, which owns every
            // key, so no window command runs behind it.
            cx.stop_propagation();
            if chord {
                return;
            }
            match key {
                "escape" => {
                    modality.keyboard_input(window);
                    popup::close(&popup, true, window, cx);
                }
                // Space commits the focused option through its own
                // activation, as Enter does, rather than typing.
                "space" => {}
                // Backspace edits the query from the list, as typing does.
                "backspace" => {
                    window.focus(&field, cx);
                    window.dispatch_action(Box::new(Backspace), cx);
                }
                _ => match popup::step(key, &reachable, current, Ends::Stop) {
                    Some(Next::Item(next)) => {
                        modality.keyboard_input(window);
                        window.focus(&handles[next], cx);
                    }
                    Some(Next::Before) => {
                        modality.keyboard_input(window);
                        window.focus(&field, cx);
                    }
                    // Typing returns to the field and continues the query. The
                    // key is handled here, so Windows sends no character for
                    // it; the field receives the key's character directly.
                    None => {
                        if let Some(text) = stroke.key_char.as_deref() {
                            window.focus(&field, cx);
                            input.update(cx, |input, cx| {
                                input.replace_text_in_range(None, text, window, cx)
                            });
                        }
                    }
                },
            }
        }
    };
    // The reference height, or less when the window is shorter.
    let height = reference(360.)
        .to_pixels(window.rem_size())
        .min(modality.content_size(window).height - px(16.));
    let options = region(
        div()
            .id("options")
            .role(Role::ListBox)
            .aria_label(name.clone())
            .flex_shrink(1.)
            .min_h_0()
            .px(popup::PADDING)
            .pt(popup::PADDING),
        &popup.read(cx).scroll,
        theme,
        modality,
        div().flex().flex_col().children(rows),
    );
    let frame = popup::frame("picker", &popup, theme, modality, window, cx)
        .track_focus(&popup.read(cx).surface)
        .role(Role::Group)
        .aria_label(name)
        .max_h(height)
        .py(popup::PADDING)
        .on_key_down(keys)
        // The search field heads the popup, divided from the results.
        .child(
            div()
                .flex_none()
                .px(popup::PADDING)
                .pb(popup::PADDING)
                .border_b(BORDER)
                .border_color(c.line)
                .child(input),
        )
        .child(options)
        .child(
            div()
                .id("results")
                .mx(popup::PADDING)
                .role(Role::Status)
                .a11y_synthetic_children(|tree| tree.parent_node().set_live(Live::Polite))
                .when_some(message, |status, message| {
                    status
                        .aria_label(message)
                        .px(reference(12.))
                        .py(reference(8.))
                        .text_color(c.muted)
                        .typography(TypeRole::Meta.style(), theme)
                        .child(message)
                }),
        );
    trigger.child(popup::place(frame, &popup, modality, cx))
}

/// What committing an option does with its value.
type Choose<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// The search field of an open picker and what its Enter commits.
struct Search {
    input: Entity<TextInput>,
    /// Commits the first available match of the current query, if any.
    submit: Option<popup::Run>,
    /// The query the shown results belong to.
    query: String,
    _events: Subscription,
}

impl Search {
    fn new(
        copy: &SearchCopy,
        popup: &Entity<Popup>,
        modality: &FocusModality,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (field, clear, placeholder) = (copy.field, copy.clear, copy.placeholder);
        let input = cx.new(|cx| {
            TextInput::search("search", field, clear, modality, cx)
                .placeholder(placeholder)
                .header()
        });
        let popup = popup.clone();
        let modality = modality.clone();
        // The field reports Escape and Enter only outside an IME composition,
        // which keeps those keys. Its key bindings consume them before the
        // window's modality tracking sees them, so focus they return to the
        // trigger is recorded as keyboard focus here.
        let events = cx.subscribe_in(
            &input,
            window,
            move |search: &mut Self, _, event, window, cx| match event {
                TextInputEvent::Cancelled => {
                    modality.keyboard_input(window);
                    popup::close(&popup, true, window, cx);
                }
                TextInputEvent::Submitted => {
                    modality.keyboard_input(window);
                    if let Some(submit) = search.submit.clone() {
                        submit(window, cx);
                    }
                }
                TextInputEvent::Changed => cx.notify(),
            },
        );
        Self {
            input,
            submit: None,
            query: String::new(),
            _events: events,
        }
    }
}

/// The positions of the choices whose labels contain `query`, which is
/// lowercase, ignoring case.
fn matching<'a, T>(choices: &'a [Choice<T>], query: &'a str) -> impl Iterator<Item = usize> + 'a {
    choices
        .iter()
        .enumerate()
        .filter(move |(_, choice)| choice.label.to_lowercase().contains(query))
        .map(|(index, _)| index)
}

/// The choice Enter in the field commits: the first available match of a
/// query that is not empty.
fn first_match<T>(choices: &[Choice<T>], query: &str) -> Option<usize> {
    if query.is_empty() {
        return None;
    }
    matching(choices, query).find(|&index| choices[index].unavailable.is_none())
}

/// The positions of the choices that can be made now.
fn available<T>(choices: &[Choice<T>]) -> impl Iterator<Item = usize> + '_ {
    choices
        .iter()
        .enumerate()
        .filter(|(_, choice)| choice.unavailable.is_none())
        .map(|(index, _)| index)
}

fn opening(origin: &FocusHandle) -> Opening {
    Opening {
        at: None,
        origin: origin.clone(),
        trigger: true,
    }
}

/// The trigger of a select or picker: an outlined control showing the
/// committed value with an opening glyph. It is exposed as a combo box whose
/// value is the committed choice and whose state is open or closed.
#[allow(clippy::too_many_arguments)]
fn trigger(
    control: Control,
    value: Option<SharedString>,
    popup: &Entity<Popup>,
    theme: &Theme,
    modality: &FocusModality,
    window: &mut Window,
    cx: &mut App,
    open: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = &theme.colors;
    let is_open = popup.read(cx).open.is_some();
    let available = control.availability == Availability::Available;
    let unavailable = !available;
    let look = Look {
        rest: Paint::new(c.surface, c.divider, c.text),
        hover: Paint::new(c.hover, theme.control_line(), c.text_strong),
        pressed: Paint::new(c.pressed, theme.control_line(), c.text_strong),
    };
    let shown = value.clone().unwrap_or_default();
    let own = control.focus.clone();
    let base = base(
        control,
        Role::ComboBox,
        true,
        Hint::Reason,
        theme,
        modality,
        window,
        move |node| node.set_value(shown.to_string()),
    );
    let open = Rc::new(open);
    let element = activatable(base, look, Ring::Outside, theme, {
        let popup = popup.clone();
        let open = Rc::clone(&open);
        move |window, cx| {
            if popup.read(cx).open.is_some() {
                popup::close(&popup, true, window, cx);
            } else {
                open("", window, cx);
            }
        }
    })
    .justify_between()
    .gap(reference(12.))
    .min_w(reference(164.))
    .max_w_full()
    .px(reference(12.))
    .typography(TypeRole::Meta.style(), theme)
    .aria_expanded(is_open)
    // A long value wraps rather than being cut off (TYP-015).
    .child(div().min_w_0().children(value))
    .child(
        glyph(IconRole::Expand, look, unavailable, theme)
            .flex_none()
            .size(ControlSize::Compact.glyph()),
    )
    .child(popup::measure(&popup.read(cx).anchor, is_open));
    if !available {
        return element;
    }
    element
        .on_key_down({
            let open = Rc::clone(&open);
            let modality = modality.clone();
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                let key = event.keystroke.key.as_str();
                if event.keystroke.modifiers.modified()
                    || !matches!(key, "down" | "up" | "home" | "end")
                {
                    return;
                }
                cx.stop_propagation();
                modality.keyboard_input(window);
                open(key, window, cx);
            }
        })
        .on_a11y_action(AccessibleAction::Expand, {
            let open = Rc::clone(&open);
            let guard = modality.clone();
            let modality = modality.clone();
            guard.guard(&own, move |_, window, cx| {
                modality.set(true, window);
                open("", window, cx);
            })
        })
        .on_a11y_action(AccessibleAction::Collapse, {
            let popup = popup.clone();
            modality.guard(&own, move |_, window, cx| {
                popup::close(&popup, true, window, cx)
            })
        })
}

/// The option rows of every choice, by position. The committed choice keeps
/// a raised fill and a check mark, distinct from the keyboard focus
/// indicator that marks the highlighted option (A11Y-010).
#[allow(clippy::too_many_arguments)]
fn rows<T: Clone + PartialEq + 'static>(
    choices: &[Choice<T>],
    value: &T,
    handles: &[FocusHandle],
    popup: &Entity<Popup>,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    choose: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Vec<(usize, Stateful<Div>)> {
    let c = &theme.colors;
    let choose = Rc::new(choose);
    choices
        .iter()
        .enumerate()
        .map(|(index, choice)| {
            let committed = &choice.value == value;
            let look = if committed {
                Look::fixed(Paint::new(c.raised, transparent(), c.raised_text))
            } else {
                Look {
                    rest: Paint::new(transparent(), transparent(), c.muted),
                    hover: Paint::new(c.hover, transparent(), c.text_strong),
                    pressed: Paint::new(c.pressed, transparent(), c.text_strong),
                }
            };
            let control = Control {
                id: "option",
                label: choice.label.clone(),
                description: None,
                focus: &handles[index],
                availability: choice
                    .unavailable
                    .map_or(Availability::Available, Availability::Unavailable),
            };
            let base = base(
                control,
                Role::ListBoxOption,
                false,
                Hint::Reason,
                theme,
                modality,
                window,
                |_| {},
            );
            let popup = popup.clone();
            let choose = Rc::clone(&choose);
            let option = choice.value.clone();
            let row = activatable(base, look, Ring::Inside, theme, move |window, cx| {
                popup::close(&popup, true, window, cx);
                if !committed {
                    choose(option.clone(), window, cx);
                }
            })
            .aria_selected(committed)
            .w_full()
            .justify_between()
            .gap(theme.density.control_gap())
            .min_h(ControlSize::Compact.height())
            .px(reference(6.))
            .py(reference(4.))
            .rounded(radius::SMALL)
            .typography(TypeRole::Meta.style(), theme)
            .child(div().min_w_0().child(choice.label.clone()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .size(ControlSize::Compact.icon_slot())
                    .when(committed, |slot| {
                        slot.child(
                            glyph(IconRole::Check, look, choice.unavailable.is_some(), theme)
                                .size(ControlSize::Compact.glyph()),
                        )
                    }),
            );
            // The id gives each option its own identity among its siblings.
            (index, div().id(("option", index)).flex_none().child(row))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Choice, first_match, matching};

    #[test]
    fn a_query_matches_labels_ignoring_case_and_enter_skips_unavailable_matches() {
        let choice = |label: &str, unavailable| Choice {
            value: label.to_owned(),
            label: label.to_owned().into(),
            unavailable,
        };
        let choices = [
            choice("Inter (Default)", None),
            choice("Missing Serif (Unavailable)", Some("Not installed.")),
            choice("Source Serif", None),
        ];
        assert_eq!(matching(&choices, "serif").collect::<Vec<_>>(), [1, 2]);
        assert_eq!(matching(&choices, "").count(), 3);
        assert_eq!(first_match(&choices, "serif"), Some(2));
        assert_eq!(first_match(&choices, "inter"), Some(0));
        assert_eq!(first_match(&choices, ""), None);
        assert_eq!(first_match(&choices, "qq"), None);
    }
}
