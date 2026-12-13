use std::{cell::RefCell, fs, rc::Rc};

use domain::preferences::Installation;
use gpui::{FocusHandle, TestAppContext, VisualTestContext, WindowHandle};

use crate::{HostWindow, WindowContent, tests::press};

use super::*;

fn host(cx: &mut TestAppContext, registry: Arc<ArchiveRegistry>) -> WindowHandle<HostWindow> {
    crate::tests::prepare(cx);
    let window = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::ArchiveManager(ArchiveStore::Open(registry)),
            |_, _, _| false,
            crate::tests::UTILITY,
            window,
            cx,
        )
    });
    cx.run_until_parked();
    cx.refresh().unwrap();
    window
}

/// Settles the manager's pending request as the host would.
fn finish(
    window: WindowHandle<HostWindow>,
    manager: &Entity<ArchiveManager>,
    result: ArchiveResult,
    cx: &mut TestAppContext,
) {
    window
        .update(cx, |_, window, cx| {
            manager.update(cx, |manager, cx| manager.finish(result, window, cx));
        })
        .unwrap();
    cx.run_until_parked();
}

fn focused(window: WindowHandle<HostWindow>, cx: &mut TestAppContext) -> Option<FocusHandle> {
    window
        .update(cx, |_, window, cx| window.focused(cx))
        .unwrap()
}

fn requests(
    window: WindowHandle<HostWindow>,
    cx: &mut TestAppContext,
) -> (
    Entity<ArchiveManager>,
    Rc<RefCell<Vec<ArchiveRequest>>>,
    Subscription,
) {
    let manager = window
        .update(cx, |host, _, _| host.archive_manager().unwrap().clone())
        .unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let subscription = cx.update(|cx| {
        let seen = Rc::clone(&seen);
        cx.subscribe(&manager, move |_, request, _| {
            seen.borrow_mut().push(request.clone());
        })
    });
    (manager, seen, subscription)
}

#[gpui::test]
fn keyboard_tasks_focus_the_field_or_cancel_and_return_to_the_invoker(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("Library");
    fs::create_dir(&archive).unwrap();
    let registry = Arc::new(ArchiveRegistry::open(root.path(), Installation::Development).unwrap());
    let id = registry.register(&archive).unwrap().id;
    let window = host(cx, registry);
    let (manager, requests, _subscription) = requests(window, cx);

    let focus = |cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, cx| window.focused(cx))
            .unwrap()
    };
    let [row, menu, open, create, name, cancel] = window
        .update(cx, |host, _, cx| {
            let manager = host.archive_manager().unwrap().read(cx);
            let [row, menu] = &manager.focus.rows[&id];
            [
                row.clone(),
                menu.clone(),
                manager.focus.open_folder.clone(),
                manager.focus.create.clone(),
                manager.name.read(cx).focus_handle().clone(),
                manager.focus.dialog_cancel.clone(),
            ]
        })
        .unwrap();
    let mut input = VisualTestContext::from_window(window.into(), cx);

    for control in [row.clone(), menu.clone(), open, create.clone()] {
        press(&mut input, "tab");
        assert_eq!(focus(cx), Some(control));
    }
    press(&mut input, "enter");
    assert_eq!(focus(cx), Some(name.clone()));
    press(&mut input, "escape");
    assert_eq!(focus(cx), Some(create.clone()));

    press(&mut input, "shift-tab shift-tab enter end enter");
    assert_eq!(focus(cx), Some(cancel));
    press(&mut input, "escape");
    assert_eq!(focus(cx), Some(menu));
    assert!(
        requests.borrow().is_empty(),
        "Escape must not forget the archive"
    );

    // Shift+F10 goes through the focused row's context menu. Escape
    // dismisses it without moving to the separate row action button.
    press(&mut input, "shift-tab shift-f10");
    assert_ne!(focus(cx), Some(row.clone()));
    press(&mut input, "escape");
    assert_eq!(focus(cx), Some(row));

    let indicated = |input: &mut VisualTestContext| {
        input.update(|window, cx| {
            let host = window
                .focused(cx)
                .expect("focus returns to the invoking control");
            let manager = manager.read(cx);
            manager.modality.indicates(&host, window)
        })
    };
    assert!(indicated(&mut input));
    let create_bounds = input
        .debug_bounds("create-archive")
        .expect("the Create new archive action is drawn");
    input.simulate_click(create_bounds.center(), gpui::Modifiers::none());
    input.run_until_parked();
    assert_eq!(focus(cx), Some(name));
    press(&mut input, "escape");
    assert_eq!(focus(cx), Some(create));
    assert!(!indicated(&mut input));
}

#[gpui::test]
fn create_submits_only_a_confirmed_available_destination(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("Books");
    fs::create_dir_all(parent.join("Existing")).unwrap();
    let registry = Arc::new(ArchiveRegistry::open(root.path(), Installation::Development).unwrap());
    let window = host(cx, registry);
    let (manager, requests, _subscription) = requests(window, cx);
    let mut input = VisualTestContext::from_window(window.into(), cx);

    press(&mut input, "tab tab enter");
    // The form's problem and the destination share one reserved line:
    // neither moves the location row or Create (DAM-008).
    let geometry = |input: &mut VisualTestContext| {
        [
            input.debug_bounds("create-location").unwrap(),
            input.debug_bounds("create-submit").unwrap(),
        ]
    };
    let settled = geometry(&mut input);
    input.simulate_input("NUL");
    press(&mut input, "enter");
    assert!(requests.borrow().is_empty());
    cx.read(|cx| assert!(manager.read(cx).errors.name.is_some()));
    assert_eq!(geometry(&mut input), settled);

    press(&mut input, "tab enter");
    assert!(matches!(
        requests.borrow().as_slice(),
        [ArchiveRequest::ChooseParent(None)]
    ));
    window
        .update(cx, |_, window, cx| {
            manager.update(cx, |manager, cx| {
                manager.finish(Ok(ArchiveDone::Parent(parent.clone())), window, cx);
            });
        })
        .unwrap();
    // The chosen location returns focus to Browse.
    let browse = cx.read(|cx| manager.read(cx).focus.browse.clone());
    assert_eq!(focused(window, cx), Some(browse));
    press(&mut input, "shift-tab ctrl-a");
    input.simulate_input("Existing");
    press(&mut input, "enter");
    assert_eq!(requests.borrow().len(), 1);
    cx.read(|cx| {
        assert!(matches!(
            manager.read(cx).destination.readiness(),
            Readiness::Failed(ArchiveError::DestinationExists)
        ));
    });
    assert_eq!(geometry(&mut input), settled);

    press(&mut input, "ctrl-a");
    input.simulate_input("Novels");
    input.run_until_parked();
    assert_eq!(geometry(&mut input), settled);
    press(&mut input, "enter enter");
    assert!(matches!(
        requests.borrow().as_slice(),
        [ArchiveRequest::ChooseParent(None), ArchiveRequest::Create { parent: chosen, name }]
            if *chosen == parent && name == "Novels"
    ));
}

#[gpui::test]
fn a_narrow_window_stacks_the_catalog_above_the_task_in_the_same_keyboard_order(
    cx: &mut TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("Library");
    fs::create_dir(&archive).unwrap();
    let registry = Arc::new(ArchiveRegistry::open(root.path(), Installation::Development).unwrap());
    let id = registry.register(&archive).unwrap().id;
    let window = host(cx, registry);
    let row = window
        .update(cx, |host, _, cx| {
            host.archive_manager().unwrap().read(cx).focus.rows[&id][0].clone()
        })
        .unwrap();
    let mut input = VisualTestContext::from_window(window.into(), cx);
    let layout = |input: &mut VisualTestContext, width: f32, scale: f32| {
        input.simulate_scale_factor_change(scale);
        input.simulate_resize(gpui::size(px(width), px(620.)));
        input.run_until_parked();
        let catalog = input.debug_bounds("archive-catalog").unwrap();
        let task = input.debug_bounds("archive-task").unwrap();
        input.update(|window, cx| window.focus(&row, cx));
        let order: Vec<_> = (0..4)
            .map(|_| {
                press(input, "tab");
                input.update(|window, cx| window.focused(cx))
            })
            .collect();
        (catalog, task, order)
    };

    let (catalog, task, wide) = layout(&mut input, 860., 1.);
    assert_eq!(catalog.size.width, px(286.));
    assert!(catalog.right() <= task.left(), "{catalog:?} {task:?}");
    // Logical geometry holds at another display scale.
    let (scaled, _, _) = layout(&mut input, 860., 1.5);
    assert_eq!(scaled.size, catalog.size);

    let (catalog, task, narrow) = layout(&mut input, 560., 1.);
    // Full width, beside only the region's reserved scrollbar gutter.
    assert!(
        catalog.left() == px(0.) && catalog.size.width > px(540.),
        "{catalog:?}"
    );
    assert!(catalog.bottom() <= task.top(), "{catalog:?} {task:?}");
    assert!(wide.iter().all(Option::is_some), "{wide:?}");
    assert_eq!(narrow, wide);
}

#[gpui::test]
fn rename_edits_the_row_in_place_and_cancel_keeps_the_name(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("Library");
    fs::create_dir(&archive).unwrap();
    let registry = Arc::new(ArchiveRegistry::open(root.path(), Installation::Development).unwrap());
    let id = registry.register(&archive).unwrap().id;
    let window = host(cx, registry);
    let (manager, requests, _subscription) = requests(window, cx);
    let (row, field) = cx.read(|cx| {
        let manager = manager.read(cx);
        (
            manager.focus.rows[&id][0].clone(),
            manager.rename.read(cx).focus_handle().clone(),
        )
    });
    let mut input = VisualTestContext::from_window(window.into(), cx);
    let width = input.debug_bounds("archive-row").unwrap().size.width;
    let renaming = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let manager = manager.read(cx);
            manager.renaming.as_ref().map(|renaming| {
                (
                    manager.rename.read(cx).text().to_owned(),
                    renaming.error.clone(),
                )
            })
        })
    };

    // Rename, from the row's overflow menu, edits the name in the row.
    press(&mut input, "tab tab enter down down enter");
    assert_eq!(focused(window, cx), Some(field.clone()));
    assert_eq!(renaming(cx), Some(("Library".to_owned(), None)));
    assert_eq!(input.debug_bounds("archive-row").unwrap().size.width, width);

    // Escape keeps the name and returns to the row.
    press(&mut input, "end backspace escape");
    assert_eq!(renaming(cx), None);
    assert_eq!(focused(window, cx), Some(row.clone()));
    assert!(input.debug_bounds("archive-row").is_some());

    // An empty name is refused beside the field, without a request.
    press(
        &mut input,
        "tab enter down down enter ctrl-a backspace enter",
    );
    assert_eq!(
        renaming(cx),
        Some((String::new(), Some("Enter a name.".into())))
    );
    assert_eq!(focused(window, cx), Some(field.clone()));
    assert!(requests.borrow().is_empty());

    // Escape from Save leaves the name too.
    press(&mut input, "tab escape");
    assert_eq!(renaming(cx), None);
    assert_eq!(focused(window, cx), Some(row.clone()));
    press(&mut input, "tab enter down down enter ctrl-a backspace");
    assert_eq!(focused(window, cx), Some(field));

    input.simulate_input("Light novels");
    press(&mut input, "enter");
    assert!(matches!(
        requests.borrow().as_slice(),
        [ArchiveRequest::Rename(renamed, name)] if *renamed == id && name == "Light novels"
    ));
    finish(window, &manager, Ok(ArchiveDone::Renamed), cx);
    assert_eq!(renaming(cx), None);
    assert_eq!(focused(window, cx), Some(row));
}

#[gpui::test]
fn failures_show_in_their_row_or_task_line_and_focus_returns_to_the_invoker(
    cx: &mut TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("Library");
    fs::create_dir(&archive).unwrap();
    let registry = Arc::new(ArchiveRegistry::open(root.path(), Installation::Development).unwrap());
    let id = registry.register(&archive).unwrap().id;
    let window = host(cx, registry);
    let (manager, requests, _subscription) = requests(window, cx);
    let (row, open_folder) = cx.read(|cx| {
        let manager = manager.read(cx);
        (
            manager.focus.rows[&id][0].clone(),
            manager.focus.open_folder.clone(),
        )
    });
    let mut input = VisualTestContext::from_window(window.into(), cx);
    let reports = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let manager = manager.read(cx);
            (
                manager.row_issue.as_ref().map(|(issue, _)| *issue),
                manager.feedback.as_ref().map(|(tone, _)| *tone),
            )
        })
    };

    // A folder that went away since the listing is stated once, by its
    // row's own availability flag as the list refreshes; the row keeps focus
    // for another choice (DAM-005, DAM-009).
    press(&mut input, "tab enter");
    assert!(matches!(
        requests.borrow().as_slice(),
        [ArchiveRequest::Open(opened)] if *opened == id
    ));
    finish(
        window,
        &manager,
        Err(ArchiveFailure::Refused(ArchiveError::Location(
            Location::Missing,
        ))),
        cx,
    );
    assert_eq!(reports(cx), (None, None));
    assert_eq!(focused(window, cx), Some(row.clone()));

    // A dismissed picker changes nothing and returns focus to its action,
    // and a new operation clears the last report (DAM-006).
    press(&mut input, "tab tab enter");
    assert_eq!(reports(cx), (None, None));
    input.update(|window, cx| window.focus(&row, cx));
    finish(window, &manager, Ok(ArchiveDone::Cancelled), cx);
    assert_eq!(focused(window, cx), Some(open_folder.clone()));

    // A folder that cannot be opened is the task's own outcome.
    press(&mut input, "enter");
    finish(
        window,
        &manager,
        Err(ArchiveFailure::Refused(ArchiveError::Location(
            Location::Unsupported,
        ))),
        cx,
    );
    assert_eq!(reports(cx), (None, Some(Tone::Error)));
    assert_eq!(focused(window, cx), Some(open_folder.clone()));

    // Explorer's failure belongs to the row it was asked to show.
    input.update(|window, cx| window.focus(&row, cx));
    press(&mut input, "tab enter down enter");
    assert!(matches!(
        requests.borrow().last(),
        Some(ArchiveRequest::Reveal(revealed)) if *revealed == id
    ));
    finish(window, &manager, Err(ArchiveFailure::Explorer), cx);
    assert_eq!(reports(cx), (Some(id), None));

    // An archive forgotten elsewhere ends the rename under way on its row,
    // and focus moves to where the row was (INT-009).
    press(&mut input, "tab enter down down enter");
    input.simulate_input(" 2");
    press(&mut input, "enter");
    assert!(matches!(
        requests.borrow().last(),
        Some(ArchiveRequest::Rename(renamed, _)) if *renamed == id
    ));
    finish(
        window,
        &manager,
        Err(ArchiveFailure::Refused(ArchiveError::NotRegistered)),
        cx,
    );
    cx.read(|cx| assert!(manager.read(cx).renaming.is_none()));
    assert_eq!(reports(cx), (None, Some(Tone::Error)));
    assert_eq!(focused(window, cx), Some(open_folder));

    // A row whose folder cannot be used stays reachable with its reason but
    // does not open (DAM-005, A11Y-011).
    fs::remove_dir_all(&archive).unwrap();
    window
        .update(cx, |_, _, cx| {
            manager.update(cx, |manager, cx| manager.refresh(cx))
        })
        .unwrap();
    cx.run_until_parked();
    let sent = requests.borrow().len();
    input.update(|window, cx| window.focus(&row, cx));
    press(&mut input, "enter");
    assert_eq!(requests.borrow().len(), sent);
    assert_eq!(focused(window, cx), Some(row));
}
