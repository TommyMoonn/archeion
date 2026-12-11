use gpui::{
    AppContext, Entity, FocusHandle, IntoElement, Keystroke, ParentElement, Render, TestAppContext,
    VisualTestContext, div,
};
use ui::TextInput;

use super::*;

struct ReaderCommands {
    navigation: FocusHandle,
    field: Entity<TextInput>,
    modality: FocusModality,
    delivered: Vec<ShortcutCommand>,
}

impl Render for ReaderCommands {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self
            .modality
            .track(div().id("reader-commands"), &self.navigation);
        dispatch_commands(
            root,
            ShortcutContext::ManagedReader,
            &self.modality,
            cx,
            |view, command, _, _| {
                view.delivered.push(command);
                Dispatch::Ran
            },
        )
        .tab_group()
        .on_key_down(|event, window, cx| {
            if event.keystroke.key == "tab" {
                window.focus_next(cx);
                cx.stop_propagation();
            }
        })
        .child(self.field.clone())
    }
}

#[gpui::test]
fn command_keys_run_once_per_press_and_never_from_text_entry(cx: &mut TestAppContext) {
    crate::tests::prepare(cx);
    cx.set_global(Shortcuts(ShortcutOverrides::default()));
    let window = cx.add_window(|window, cx| {
        let modality = FocusModality::default();
        let navigation = cx.focus_handle().tab_stop(true);
        window.focus(&navigation, cx);
        ReaderCommands {
            navigation,
            field: cx.new(|cx| TextInput::new("archive-name", "Archive name", &modality, cx)),
            modality,
            delivered: Vec::new(),
        }
    });
    let mut input = VisualTestContext::from_window(window.into(), cx);
    let bookmark = ShortcutCommand::ToggleBookmark;
    let navigation = ShortcutCommand::ToggleBookNavigation;

    input.simulate_keystrokes("b");
    input.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("b").unwrap(),
        is_held: true,
        prefer_character_input: false,
    });
    input.simulate_keystrokes("b t");
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.delivered, [bookmark, bookmark, navigation]);
        })
        .unwrap();

    input.simulate_keystrokes("tab b t ctrl-, x");
    window
        .update(cx, |view, window, cx| {
            let field = view.field.read(cx);
            assert!(field.focus_handle().is_focused(window));
            assert_eq!(field.text(), "btx");
            assert_eq!(view.delivered, [bookmark, bookmark, navigation]);
        })
        .unwrap();

    input.simulate_keystrokes("tab ctrl-,");
    window
        .update(cx, |view, _, _| {
            assert_eq!(
                view.delivered,
                [
                    bookmark,
                    bookmark,
                    navigation,
                    ShortcutCommand::OpenSettings
                ]
            );
        })
        .unwrap();
}
