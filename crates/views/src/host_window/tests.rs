use gpui::{Bounds, Global, Modifiers, Pixels, TestAppContext, VisualTestContext, px};

use crate::tests::{prepare, press};

use super::*;

#[derive(Default)]
struct Requests(Vec<Setting>);

impl Global for Requests {}

fn settings(cx: &mut TestAppContext) -> gpui::WindowHandle<HostWindow> {
    prepare(cx);
    cx.set_global(Requests::default());
    cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::Settings(SettingsContent {
                startup: StartupBehavior::OpenLastArchive,
                remember_placement: false,
                animations: false,
                busy: false,
                error: None,
                change: |change, cx| cx.global_mut::<Requests>().0.push(change),
            }),
            |_, _, _| false,
            crate::tests::UTILITY,
            window,
            cx,
        )
    })
}

/// Settings commits each supported preference through the host's one write,
/// from the keyboard as from the pointer (SET-003, A11Y-008).
#[gpui::test]
fn settings_request_the_changes_their_controls_show(cx: &mut TestAppContext) {
    let window = settings(cx);
    let mut input = VisualTestContext::from_window(window.into(), cx);
    // Tab enters the startup choice at its current value; an arrow chooses
    // the other value, then Tab leaves the group for the next preference.
    press(&mut input, "tab right tab space");
    press(&mut input, "tab tab space");
    let reset = input.debug_bounds("reset-placement").unwrap();
    input.simulate_click(reset.center(), Modifiers::none());
    input.run_until_parked();
    cx.read_global(|requests: &Requests, _| {
        assert_eq!(
            requests.0,
            [
                Setting::Startup(StartupBehavior::ShowArchiveManager),
                Setting::ToggleRememberPlacement,
                Setting::ToggleAnimations,
                Setting::ResetWindow,
            ]
        );
    });
}

#[gpui::test]
fn a_pending_window_setting_keeps_focus_and_refuses_keyboard_and_pointer_activation(
    cx: &mut TestAppContext,
) {
    let window = settings(cx);
    let mut input = VisualTestContext::from_window(window.into(), cx);
    let expect_toggles = |cx: &TestAppContext, count| {
        cx.read_global(|requests: &Requests, _| {
            assert_eq!(requests.0.len(), count);
            assert!(
                requests
                    .0
                    .iter()
                    .all(|change| *change == Setting::ToggleRememberPlacement)
            );
        });
    };
    let expect_focus = |cx: &mut TestAppContext| {
        window
            .update(cx, |view, window, _| {
                let Body::Settings(settings) = &view.body else {
                    panic!("a Settings window");
                };
                assert!(settings.remember.is_focused(window));
            })
            .unwrap();
    };
    let set_placement = |cx: &mut TestAppContext, remember, busy| {
        window
            .update(cx, |view, _, cx| {
                view.set_settings(
                    StartupBehavior::OpenLastArchive,
                    remember,
                    false,
                    busy,
                    None,
                    cx,
                )
            })
            .unwrap();
        cx.refresh().unwrap();
    };
    press(&mut input, "tab tab space");
    expect_focus(cx);
    expect_toggles(cx, 1);

    set_placement(cx, false, true);
    press(&mut input, "space enter");
    expect_focus(cx);
    expect_toggles(cx, 1);
    // Pointer presses on the unavailable controls neither act nor take focus.
    for selector in ["remember-placement", "reset-placement", "animations"] {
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

fn caption_layout(input: &mut VisualTestContext) -> (Bounds<Pixels>, Vec<Bounds<Pixels>>) {
    input.run_until_parked();
    let drag = input.debug_bounds("title-bar-drag").unwrap();
    let buttons = ["caption-minimize", "caption-maximize", "caption-close"]
        .into_iter()
        .filter_map(|selector| input.debug_bounds(selector))
        .collect();
    (drag, buttons)
}

/// Every window's content sits below one shared title bar whose caption
/// targets keep their place, size and order at the trailing edge whatever
/// the window width, text size or theme (LAY-001, LAY-004, DSN-004).
#[gpui::test]
fn the_title_bar_keeps_its_caption_targets_at_the_trailing_edge_above_the_content(
    cx: &mut TestAppContext,
) {
    prepare(cx);
    let open = |cx: &mut TestAppContext, caption: ui::Caption| {
        let window = cx.add_window(|window, cx| {
            HostWindow::new(
                WindowContent::About(AboutContent {
                    version: "test",
                    open_link: |_, _, _| {},
                    opening: false,
                }),
                |_, _, _| false,
                caption,
                window,
                cx,
            )
        });
        VisualTestContext::from_window(window.into(), cx)
    };
    let maximizable = ui::Caption {
        maximizable: true,
        ..crate::tests::UTILITY
    };
    for (caption, targets) in [(crate::tests::UTILITY, 2), (maximizable, 3)] {
        let mut input = open(cx, caption);
        let mut seen = Vec::new();
        for (width, rem, dark) in [(860., 16., false), (480., 24., true), (1280., 16., true)] {
            input.update(|window, cx| {
                window.set_rem_size(px(rem));
                cx.global_mut::<ui::Theme>().dark = dark;
            });
            input.simulate_resize(gpui::size(px(width), px(620.)));
            let (drag, buttons) = caption_layout(&mut input);
            let bar = input.debug_bounds("title-bar").unwrap();
            let content = input.debug_bounds("open-website").unwrap();
            assert_eq!(buttons.len(), targets);
            assert_eq!(bar.top(), px(0.));
            assert_eq!(bar.size.height, ui::TitleBar::Utility.height());
            assert!(content.top() >= bar.bottom(), "{content:?} under {bar:?}");
            // The drag region meets the first caption target, the targets
            // abut, and the last reaches the window's trailing edge.
            assert_eq!(drag.right(), buttons[0].left());
            for pair in buttons.windows(2) {
                assert_eq!(pair[0].right(), pair[1].left());
            }
            assert_eq!(buttons.last().unwrap().right(), px(width));
            // Relative to the trailing edge, nothing moves or resizes.
            seen.push(
                buttons
                    .iter()
                    .map(|button| (px(width) - button.left(), button.top(), button.size))
                    .collect::<Vec<_>>(),
            );
        }
        assert!(seen.windows(2).all(|pair| pair[0] == pair[1]), "{seen:?}");
    }
}

/// A feature's leading title-bar content is never a drag or caption target,
/// and however long it is, the caption targets keep their place and a drag
/// region remains (LAY-001, PLAT-010).
#[gpui::test]
fn leading_title_bar_content_shrinks_before_the_drag_region_or_caption_targets(
    cx: &mut TestAppContext,
) {
    struct Leading(&'static str);
    impl Render for Leading {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = cx.global::<ui::Theme>().clone();
            let leading = div()
                .debug_selector(|| "leading-content".into())
                .whitespace_nowrap()
                .child(self.0)
                .into_any_element();
            div().size_full().child(ui::title_bar(
                &crate::tests::UTILITY,
                Some(ui::TitleBarLeading::Content(leading)),
                &theme,
                &ui::FocusModality::default(),
                window,
            ))
        }
    }
    prepare(cx);
    let mut layouts = Vec::new();
    for text in ["Library", &*"A very long archive name ".repeat(20).leak()] {
        let window = cx.add_window(|_, _| Leading(text));
        let mut input = VisualTestContext::from_window(window.into(), cx);
        input.simulate_resize(gpui::size(px(600.), px(200.)));
        let (drag, buttons) = caption_layout(&mut input);
        let leading = input.debug_bounds("title-bar-leading").unwrap();
        assert!(leading.right() <= drag.left(), "{leading:?} {drag:?}");
        assert!(drag.size.width >= px(46.), "{drag:?}");
        assert_eq!(drag.right(), buttons[0].left());
        layouts.push(buttons);
    }
    assert_eq!(layouts[0], layouts[1]);
}
