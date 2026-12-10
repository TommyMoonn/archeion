use std::{cell::RefCell, fs};

use domain::preferences::Installation;
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

use crate::{HostWindow, WindowContent, tests::press};

use super::*;

fn host(cx: &mut TestAppContext, registry: Arc<ArchiveRegistry>) -> WindowHandle<HostWindow> {
    crate::tests::prepare(cx);
    let window = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::ArchiveManager(ArchiveStore::Open(registry)),
            |_, _, _| false,
            window,
            cx,
        )
    });
    cx.run_until_parked();
    cx.refresh().unwrap();
    window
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
    let (_, requests, _subscription) = requests(window, cx);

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
    assert_eq!(focus(cx), Some(name));
    press(&mut input, "escape");
    assert_eq!(focus(cx), Some(create));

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
    input.simulate_input("NUL");
    press(&mut input, "enter");
    assert!(requests.borrow().is_empty());
    cx.read(|cx| assert!(manager.read(cx).errors.name.is_some()));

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

    press(&mut input, "ctrl-a");
    input.simulate_input("Novels");
    press(&mut input, "enter enter");
    assert!(matches!(
        requests.borrow().as_slice(),
        [ArchiveRequest::ChooseParent(None), ArchiveRequest::Create { parent: chosen, name }]
            if *chosen == parent && name == "Novels"
    ));
}
