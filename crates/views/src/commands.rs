//! Configurable command shortcuts (CMD-005) dispatched from a window root.
//!
//! The root listens after the focused element and its ancestors, so a text
//! field, a transient surface or another control that consumes a key keeps
//! it from window commands (FE-016). A command runs the same operation as its
//! visible control in that window (FUN-001, FE-014); this module only finds
//! which command, if any, a key press asks for.

use domain::preferences::{ShortcutBinding, ShortcutCommand, ShortcutContext, ShortcutOverrides};
use gpui::{Context, Div, Global, InteractiveElement, KeyDownEvent, Stateful, Window};
use ui::FocusModality;

#[cfg(test)]
mod tests;

/// The effective shortcut assignments for every window. The host installs
/// the saved overrides before opening a window.
pub struct Shortcuts(pub ShortcutOverrides);

impl Global for Shortcuts {}

/// What a window did with a command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Dispatch {
    /// The window has no operation for the command; the key continues.
    Unhandled,
    Ran,
    /// The operation is unavailable now; the key is consumed without effect.
    Refused,
}

/// Runs the configurable command a key press asks for in `context`.
///
/// Nothing runs while focus is in a text field, where the key belongs to the
/// text and any IME composition, or for a held key repeating. `run` decides
/// whether the command is available in the view's current state.
pub(crate) fn dispatch_commands<V: 'static>(
    root: Stateful<Div>,
    context: ShortcutContext,
    modality: &FocusModality,
    cx: &Context<V>,
    run: fn(&mut V, ShortcutCommand, &mut Window, &mut Context<V>) -> Dispatch,
) -> Stateful<Div> {
    let modality = modality.clone();
    root.on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
        if event.is_held || ui::text_entry_focused(window) {
            return;
        }
        let Some(shortcuts) = cx.try_global::<Shortcuts>() else {
            return;
        };
        let modifiers = event.keystroke.modifiers;
        let pressed = ShortcutBinding {
            key: event.keystroke.key.clone(),
            ctrl: modifiers.control,
            shift: modifiers.shift,
            alt: modifiers.alt,
            windows: modifiers.platform,
        };
        let Some(command) = shortcuts.0.command_for(pressed, context) else {
            return;
        };
        match run(view, command, window, cx) {
            Dispatch::Unhandled => {}
            Dispatch::Ran => {
                // Focus a command moves stays visible (A11Y-003).
                modality.keyboard_input(window);
                cx.stop_propagation();
            }
            Dispatch::Refused => cx.stop_propagation(),
        }
    }))
}
