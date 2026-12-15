use gpui::{KeyUpEvent, Keystroke, TestAppContext, VisualTestContext, black, white};
use ui::{Palette, Theme, ToneColors};

/// A compact utility caption whose commands do nothing.
pub(crate) const UTILITY: ui::Caption = ui::Caption {
    bar: ui::TitleBar::Utility,
    maximizable: false,
    command: |_, _, _| {},
};

pub(crate) fn prepare(cx: &mut TestAppContext) {
    let ink = black();
    let paper = white();
    let tone = ToneColors {
        text: ink,
        fill: paper,
        line: ink,
    };
    cx.update(|cx| {
        ui::bind_text_input_keys(cx);
        cx.set_global(Theme {
            dark: false,
            colors: Palette {
                canvas: paper,
                sidebar: paper,
                panel: paper,
                chrome: paper,
                utility_chrome: paper,
                quiet_divider: ink,
                chrome_hover: ink,
                text: ink,
                text_strong: ink,
                muted: ink,
                focus: ink,
                line: ink,
                quiet_line: paper,
                hover: paper,
                pressed: paper,
                selected: ink,
                selected_text: paper,
                accent: ink,
                accent_strong: ink,
                accent_pressed: ink,
                accent_soft: paper,
                accent_border: ink,
                on_accent: paper,
                danger: ink,
                danger_strong: ink,
                danger_pressed: ink,
                on_danger: paper,
                surface: paper,
                error: ink,
                track: paper,
                raised: paper,
                raised_text: ink,
                divider: ink,
                popup: paper,
                dialog: paper,
                box_line: ink,
                box_fill: paper,
                disabled: ink,
                info: tone,
                success: tone,
                warning: tone,
                failure: tone,
                contrast: false,
            },
            animate: false,
            icons: Default::default(),
            density: ui::Density::Comfortable,
            interface: ui::INTER_VARIABLE.into(),
            display: ui::SOURCE_SERIF_4.into(),
            monospace: "monospace".into(),
        });
    });
}

pub(crate) fn press(input: &mut VisualTestContext, keys: &'static str) {
    for key in keys.split_whitespace() {
        input.simulate_keystrokes(key);
        input.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        });
        input.run_until_parked();
    }
}

/// Two neighboring icon actions with the shared tooltip.
struct Hints {
    root: gpui::FocusHandle,
    refresh: gpui::FocusHandle,
    settings: gpui::FocusHandle,
    modality: ui::FocusModality,
}

impl gpui::Render for Hints {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, ParentElement, Styled};
        let theme = cx.global::<Theme>().clone();
        let action = |id: &'static str, label: &'static str, role, focus| {
            ui::icon_button(
                ui::Control {
                    id,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: ui::Availability::Available,
                },
                role,
                &theme,
                &self.modality,
                window,
                |_, _| {},
            )
            .debug_selector(move || id.into())
        };
        self.modality
            .track(gpui::div().id("hints"), &self.root)
            .size_full()
            .p(gpui::px(200.))
            .flex()
            .gap(gpui::px(12.))
            .items_start()
            .child(action(
                "refresh",
                "Refresh library",
                ui::IconRole::Refresh,
                &self.refresh,
            ))
            .child(action(
                "settings",
                "Open settings",
                ui::IconRole::Settings,
                &self.settings,
            ))
    }
}

/// Only the first hint waits (INT-013). Its neighbor's hint replaces it at
/// once under the neighbor, as does a hint hovered shortly after one closed;
/// once hints have gone cold, the next waits again.
#[gpui::test]
fn only_the_first_hint_waits_until_hints_go_cold(cx: &mut TestAppContext) {
    use gpui::{Modifiers, Pixels, Point, point, px};
    use std::time::Duration;

    prepare(cx);
    let window = cx.add_window(|_, cx| Hints {
        root: cx.focus_handle(),
        refresh: cx.focus_handle(),
        settings: cx.focus_handle(),
        modality: ui::FocusModality::default(),
    });
    let mut input = VisualTestContext::from_window(window.into(), cx);
    input.run_until_parked();
    let refresh = input.debug_bounds("refresh").expect("refresh drawn");
    let settings = input.debug_bounds("settings").expect("settings drawn");
    let away = point(px(20.), px(400.));
    let hover = |input: &mut VisualTestContext, at: Point<Pixels>| {
        input.simulate_mouse_move(at, None, Modifiers::none());
        input.run_until_parked();
    };
    let wait = |input: &mut VisualTestContext, millis| {
        input
            .executor()
            .advance_clock(Duration::from_millis(millis));
        input.run_until_parked();
    };
    // A hint sits below its trigger, nearer to it than to the other action.
    let under = |input: &mut VisualTestContext, trigger: gpui::Bounds<Pixels>| {
        let tip = input.debug_bounds("tooltip").expect("a hint is shown");
        let other = if trigger == refresh {
            settings
        } else {
            refresh
        };
        let distance = |bounds: gpui::Bounds<Pixels>| (tip.center().x - bounds.center().x).abs();
        tip.top() >= trigger.bottom() && distance(trigger) < distance(other)
    };

    // The first hint waits for the reference pointer delay of 500 ms.
    hover(&mut input, refresh.center());
    wait(&mut input, 450);
    assert_eq!(input.debug_bounds("tooltip"), None);
    wait(&mut input, 100);
    assert!(under(&mut input, refresh));

    // Its neighbor takes over at once, placed against the neighbor.
    hover(&mut input, settings.center());
    assert!(under(&mut input, settings));

    // Leaving closes it; coming back soon after shows a hint at once.
    hover(&mut input, away);
    assert_eq!(input.debug_bounds("tooltip"), None);
    wait(&mut input, 100);
    hover(&mut input, refresh.center());
    assert!(under(&mut input, refresh));

    // Once hints have gone cold, the next one waits again.
    hover(&mut input, away);
    wait(&mut input, 2_000);
    hover(&mut input, settings.center());
    wait(&mut input, 450);
    assert_eq!(input.debug_bounds("tooltip"), None);
    wait(&mut input, 100);
    assert!(under(&mut input, settings));
}
