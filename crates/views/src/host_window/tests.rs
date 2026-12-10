use gpui::{Global, Modifiers, TestAppContext, VisualTestContext};

use crate::tests::{prepare, press};

use super::*;

#[derive(Default)]
struct Requests(Vec<WindowSetting>);

impl Global for Requests {}

#[gpui::test]
fn a_pending_window_setting_keeps_focus_and_refuses_keyboard_and_pointer_activation(
    cx: &mut TestAppContext,
) {
    prepare(cx);
    cx.set_global(Requests::default());
    let window = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::Settings {
                startup: "Reopen Library",
                scan_on_startup: true,
                remember_placement: false,
                placement_busy: false,
                placement_error: None,
                change_window_setting: |change, cx| cx.global_mut::<Requests>().0.push(change),
            },
            |_, _, _| false,
            window,
            cx,
        )
    });
    let mut input = VisualTestContext::from_window(window.into(), cx);
    let expect_toggles = |cx: &TestAppContext, count| {
        cx.read_global(|requests: &Requests, _| {
            assert_eq!(requests.0.len(), count);
            assert!(
                requests
                    .0
                    .iter()
                    .all(|change| *change == WindowSetting::ToggleRemember)
            );
        });
    };
    let expect_focus = |cx: &mut TestAppContext| {
        window
            .update(cx, |view, window, _| {
                let [remember, _] = view.window_settings.as_ref().unwrap();
                assert!(remember.is_focused(window));
            })
            .unwrap();
    };
    let set_placement = |cx: &mut TestAppContext, remember, busy| {
        window
            .update(cx, |view, _, cx| {
                view.set_placement_settings(remember, busy, None, cx)
            })
            .unwrap();
        cx.refresh().unwrap();
    };
    press(&mut input, "tab space");
    expect_focus(cx);
    expect_toggles(cx, 1);

    set_placement(cx, false, true);
    press(&mut input, "space enter");
    expect_focus(cx);
    expect_toggles(cx, 1);
    // Pointer presses on the unavailable controls neither act nor take focus.
    for selector in ["remember-placement", "reset-placement"] {
        let bounds = input.debug_bounds(selector).unwrap();
        input.simulate_click(bounds.center(), Modifiers::none());
        input.run_until_parked();
        expect_focus(cx);
    }
    expect_toggles(cx, 1);

    set_placement(cx, true, false);
    expect_focus(cx);
    press(&mut input, "space");
    expect_toggles(cx, 2);
}
