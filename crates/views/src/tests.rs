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
