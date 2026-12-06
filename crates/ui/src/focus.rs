use std::{cell::Cell, rc::Rc};

use gpui::{Div, FocusHandle, InteractiveElement, Stateful, Window};

/// Whether a window presents its keyboard focus indicator.
///
/// Keyboard navigation and assistive-technology focus show the indicator;
/// pressing a pointer button hides it while focus stays on the control
/// (A11Y-003). GPUI's built-in `focus_visible` also hides the indicator when
/// the pointer merely moves, which would hide focus the user entered by
/// keyboard, so controls use this state instead.
#[derive(Clone, Default)]
pub struct FocusModality(Rc<Cell<bool>>);

impl FocusModality {
    /// Observes the window's input on its root element.
    pub fn track(&self, root: Stateful<Div>) -> Stateful<Div> {
        let keyboard = self.clone();
        let pointer = self.clone();
        root.capture_key_down(move |event, window, _| {
            if matches!(event.keystroke.key.as_str(), "tab" | "enter" | "space") {
                keyboard.set(true, window);
            }
        })
        .capture_any_mouse_down(move |_, window, _| pointer.set(false, window))
    }

    /// Whether `focus` holds focus that the indicator must show.
    pub fn indicates(&self, focus: &FocusHandle, window: &Window) -> bool {
        self.0.get() && focus.is_focused(window)
    }

    pub(crate) fn set(&self, visible: bool, window: &mut Window) {
        if self.0.replace(visible) != visible {
            window.refresh();
        }
    }
}
