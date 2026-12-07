use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{Div, FocusHandle, InteractiveElement, Stateful, Window};

use crate::tooltip::Tooltips;

/// Whether a window presents its keyboard focus indicator.
///
/// Keyboard navigation and assistive-technology focus show the indicator;
/// pressing a pointer button hides it while focus stays on the control
/// (A11Y-003). GPUI's built-in `focus_visible` also hides the indicator when
/// the pointer merely moves, which would hide focus the user entered by
/// keyboard, so controls use this state instead.
///
/// It also owns the window's one tooltip timing (INT-013), which depends on
/// how focus arrived: keyboard navigation shows a focused control's hint, a
/// pointer press does not.
#[derive(Clone, Default)]
pub struct FocusModality {
    keyboard: Rc<Cell<bool>>,
    tooltips: Rc<RefCell<Tooltips>>,
}

impl FocusModality {
    /// Observes the window's input on its root element.
    /// Call it while rendering the root, once per frame: it also counts the
    /// frames that tell the tooltip owner a trigger is no longer drawn.
    pub fn track(&self, root: Stateful<Div>) -> Stateful<Div> {
        self.tooltips.borrow_mut().frame();
        let keyboard = self.clone();
        let pointer = self.clone();
        root.capture_key_down(move |event, window, _| {
            if matches!(event.keystroke.key.as_str(), "tab" | "enter" | "space") {
                keyboard.set(true, window);
            }
        })
        .capture_any_mouse_down(move |_, window, _| pointer.set(false, window))
    }

    /// Records keyboard input that a handler other than Tab, Enter or Space
    /// consumed, such as a command shortcut, so focus it moves stays visible.
    pub fn keyboard_input(&self, window: &mut Window) {
        self.set(true, window);
    }

    /// Whether `focus` holds focus that the indicator must show.
    pub fn indicates(&self, focus: &FocusHandle, window: &Window) -> bool {
        self.keyboard() && focus.is_focused(window)
    }

    /// Whether the latest input that moved or may move focus was keyboard
    /// input.
    pub(crate) fn keyboard(&self) -> bool {
        self.keyboard.get()
    }

    pub(crate) fn tooltips(&self) -> Rc<RefCell<Tooltips>> {
        Rc::clone(&self.tooltips)
    }

    pub(crate) fn set(&self, visible: bool, window: &mut Window) {
        if self.keyboard.replace(visible) != visible {
            window.refresh();
        }
    }
}
