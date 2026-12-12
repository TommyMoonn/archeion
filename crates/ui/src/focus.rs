use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{Div, FocusHandle, InteractiveElement, Pixels, Size, Stateful, Window, size};

use crate::{loading, overlay, scroll, tooltip::Tooltips};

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
/// pointer press does not. And it owns the window's blocking surfaces, focus
/// restoration and region navigation (FE-017), so each window has exactly
/// one owner of its transient state and no state crosses windows. Its scroll
/// regions keep keyboard focus in view through it, and its loading owners
/// share its one routine loading indicator (STATE-006). It knows the height
/// of the window's title bar, which its blocking surfaces and popups leave
/// clear so the caption keeps working (LAY-001, CMP-021).
#[derive(Clone, Default)]
pub struct FocusModality {
    pub(crate) presses: crate::motion::Presses,
    keyboard: Rc<Cell<bool>>,
    /// Whether the indicator showed before the latest pointer press.
    before_press: Rc<Cell<bool>>,
    tooltips: Rc<RefCell<Tooltips>>,
    overlays: overlay::Owner,
    reveals: scroll::Owner,
    loading: loading::Owner,
    chrome: Rc<Cell<Pixels>>,
}

impl FocusModality {
    /// Observes the window's input on its root element.
    /// Call it while rendering the root, once per frame: it also counts the
    /// frames that tell the tooltip and overlay owners what is still drawn,
    /// and moves focus between regions with F6 (A11Y-017).
    ///
    /// `focus` is the root's own focus, which contains everything the window
    /// draws; it is where focus goes when nothing better survives.
    pub fn track(&self, root: Stateful<Div>, focus: &FocusHandle) -> Stateful<Div> {
        self.presses.frame();
        let root = self.presses.listen(root);
        self.tooltips.borrow_mut().frame();
        self.reveals.borrow_mut().frame();
        let root = overlay::track(self, root.track_focus(focus), focus);
        let root = loading::track(self, root);
        let keyboard = self.clone();
        let pointer = self.clone();
        root.capture_key_down(move |event, window, cx| {
            if matches!(event.keystroke.key.as_str(), "tab" | "enter" | "space") {
                keyboard.set(true, window);
            }
            // Focus that other work moved behind a blocking surface, or
            // dropped, returns inside it once the frame is drawn; until then
            // no key reaches the control that holds it or the window's
            // commands (INT-012). Key bindings and typed text never pass
            // here: a control that binds keys refuses them itself.
            let blocked = match window.focused(cx) {
                Some(focused) => keyboard.blocks(&focused, window),
                None => keyboard.blocking(),
            };
            if blocked {
                cx.stop_propagation();
            }
        })
        .capture_any_mouse_down(move |_, window, _| {
            pointer.before_press.set(pointer.keyboard());
            pointer.set(false, window);
        })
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

    /// Undoes the latest pointer press's effect on the indicator, for a
    /// press that does not move focus, such as one on a scrollbar.
    pub(crate) fn ignore_press(&self, window: &mut Window) {
        self.set(self.before_press.get(), window);
    }

    pub(crate) fn tooltips(&self) -> Rc<RefCell<Tooltips>> {
        Rc::clone(&self.tooltips)
    }

    pub(crate) fn reveals(&self) -> scroll::Owner {
        Rc::clone(&self.reveals)
    }

    pub(crate) fn loading(&self) -> loading::Owner {
        Rc::clone(&self.loading)
    }

    pub(crate) fn overlays(&self) -> overlay::Owner {
        Rc::clone(&self.overlays)
    }

    /// The window's client size below its title bar: the area its content,
    /// blocking surfaces and popups share.
    pub fn content_size(&self, window: &Window) -> Size<Pixels> {
        let viewport = window.viewport_size();
        size(
            viewport.width,
            (viewport.height - self.chrome()).max(Pixels::ZERO),
        )
    }

    /// The height of the window's title bar, which the title bar records
    /// each time it is drawn.
    pub(crate) fn chrome(&self) -> Pixels {
        self.chrome.get()
    }

    pub(crate) fn set_chrome(&self, height: Pixels) {
        self.chrome.set(height);
    }

    pub(crate) fn set(&self, visible: bool, window: &mut Window) {
        if self.keyboard.replace(visible) != visible {
            window.refresh();
        }
    }
}
