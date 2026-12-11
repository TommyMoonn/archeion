use std::{
    collections::{HashMap, HashSet},
    fs,
};

use archeion::{appearance::Appearance, system_appearance::SystemAppearance};
use domain::{
    archive_registry::ArchiveRegistry,
    preferences::{Installation, PreferenceChange, PreferencesStore},
};
use gpui::{Task, TestAppContext};
use views::{HostWindow, WindowContent, WindowKind};

use super::super::{
    Services,
    archives::{Archives, presented},
    open as open_window,
};
use super::*;

fn archive(cx: &mut TestAppContext, root: &Path) -> ActiveArchive {
    let folder = root.join("Library");
    fs::create_dir(&folder).unwrap();
    let registry = ArchiveRegistry::open(root, Installation::Development).unwrap();
    let id = registry.register(&folder).unwrap().id;
    registry.activate(id).unwrap();
    let archives = Archives::open(root.to_path_buf(), Installation::Development);
    let active = archives.active.clone().unwrap();
    let store = Arc::new(PreferencesStore::open(root, Installation::Development).unwrap());
    store.update(PreferenceChange::LiveWatcher(false)).unwrap();
    cx.set_global(Host {
        services: Ok(Services {
            preferences: store.read().unwrap(),
            store,
            archives,
        }),
        windows: HashMap::new(),
        opening: HashSet::new(),
        readers: HashMap::new(),
        placement_busy: false,
        placement_prompt: false,
        placement_error: None,
        deferred_close: None,
        file_input_owner: None,
        website_owner: None,
        picker_owner: None,
        archive_drop: None,
        archive_work: 0,
        launched: false,
        exiting: false,
        text_scale: 1.0,
        text_scale_task: None,
        appearance_changes: async_channel::bounded(1).0,
        _system_appearance: Task::ready(()),
    });
    active
}

fn add_book(root: &Path, name: &str) {
    fs::write(
        root.join(name),
        include_bytes!("../../../../domain/tests/fixtures/original.epub"),
    )
    .unwrap();
}

#[gpui::test]
fn a_new_request_for_a_retired_archive_gets_a_fresh_scan(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    let latest = cx.update(|cx| {
        // No window presents the archive after the selection is retired.
        cx.global_mut::<Host>()
            .services
            .as_mut()
            .unwrap()
            .archives
            .active = None;
        let retired = reconcile(&active, cx);
        drop(retired);
        sync(cx);
        // Neither scheduled worker can run until the test dispatcher is pumped.
        let latest = reconcile(&active, cx);
        assert!(matches!(
            latest.try_recv(),
            Err(async_channel::TryRecvError::Empty)
        ));
        latest
    });
    cx.run_until_parked();
    let accepted = latest.try_recv().unwrap().unwrap();
    assert_eq!(accepted.present.len(), 1);
    assert_eq!(
        BookCatalog::open(&active.root)
            .unwrap()
            .generation()
            .unwrap(),
        accepted.generation
    );
}

#[gpui::test]
fn changes_during_a_scan_are_reconciled_after_its_snapshot_is_delivered(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    let scope = Scope::of(&active);
    let cancel = Arc::new(AtomicBool::new(false));
    let first = reconcile_catalog(&active.root, &cancel).unwrap();
    add_book(&active.root, "Two.epub");
    cx.update(|cx| {
        // Discovery is finished, but the owner has not received its result.
        let host = cx.global_mut::<Host>();
        host.archive_work = 1;
        host.services.as_mut().unwrap().archives.scans.0.push(Scan {
            scope: scope.clone(),
            cancel: Arc::clone(&cancel),
            waiters: Vec::new(),
            again: false,
        });
        refresh(scope.clone(), cx);
        refresh(scope, cx);
        settle(&cancel, Ok(Arc::clone(&first)), None, cx);
        let (_, Library::Ready(snapshot)) =
            presented(&cx.global::<Host>().services.as_ref().unwrap().archives).unwrap()
        else {
            panic!("the first completed scan was not published");
        };
        assert_eq!(snapshot.present.len(), 1);
    });
    cx.run_until_parked();
    let (_, Library::Ready(refreshed)) = cx
        .read_global(|host: &Host, _| presented(&host.services.as_ref().unwrap().archives))
        .unwrap()
    else {
        panic!("the follow-up scan did not publish");
    };
    assert_eq!(refreshed.present.len(), 2);
    assert!(
        refreshed
            .present
            .iter()
            .any(|book| book.id == first.present[0].id)
    );
}

#[gpui::test]
fn the_library_owns_live_refresh_only_while_open_and_enabled(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let active = archive(cx, root.path());
    add_book(&active.root, "One.epub");
    cx.update(|cx| {
        let services = cx.global::<Host>().services.as_ref().unwrap();
        let preferences = services.preferences.clone();
        Appearance::install(
            &preferences,
            None,
            SystemAppearance {
                dark: false,
                contrast: None,
                reduced_motion: false,
            },
            cx,
        );
        cx.on_window_closed(super::super::window_closed).detach();
    });
    let main = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::Workspace {
                archive: Some((active.clone(), Library::Pending)),
                live_refresh_paused: false,
                retry,
                rescan,
                input: |_, _, _| {},
                drop_bounds: Default::default(),
                input_busy: false,
            },
            |_, _, _| false,
            super::super::caption(WindowKind::Main),
            window,
            cx,
        )
    });
    let about = cx.add_window(|window, cx| {
        HostWindow::new(
            WindowContent::About {
                version: "test",
                open_website: |_, _| {},
                website_busy: false,
            },
            |_, _, _| false,
            super::super::caption(WindowKind::About),
            window,
            cx,
        )
    });
    cx.update(|cx| {
        cx.global_mut::<Host>()
            .windows
            .extend([(WindowKind::Main, main), (WindowKind::About, about)]);
        sync(cx);
    });
    cx.run_until_parked();
    cx.read_global(|host: &Host, _| {
        let archives = &host.services.as_ref().unwrap().archives;
        assert!(
            matches!(&archives.library, Library::Ready(snapshot) if snapshot.present.len() == 1)
        );
        assert!(archives.watching.is_none());
    });

    let (wake, woken) = async_channel::bounded::<()>(1);
    let targets = ArchiveTargets::open(&active.root).unwrap();
    let watch = ArchiveWatch::start(&targets, move || {
        let _ = wake.try_send(());
    })
    .unwrap();
    cx.update(|cx| {
        let services = cx.global_mut::<Host>().services.as_mut().unwrap();
        services
            .store
            .update(PreferenceChange::LiveWatcher(true))
            .unwrap();
        services.preferences = services.store.read().unwrap();
        // Model a watch that is already running. Its native thread must
        // never wake the single-threaded GPUI test scheduler.
        services.archives.watching = Some(Watching {
            scope: Scope::of(&active),
            live: Some((watch, woken.clone())),
            holders: Vec::new(),
        });
        sync(cx);
    });
    assert!(!woken.is_closed());
    main.update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(
        woken.is_closed(),
        "closing the Library must release the native watch"
    );
    assert!(cx.windows().contains(&about.into()));
}

#[gpui::test]
fn a_pending_library_window_is_reused_and_keeps_archeion_open(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    archive(cx, root.path());
    let (first, second) = cx.update(|cx| {
        let preferences = cx
            .global::<Host>()
            .services
            .as_ref()
            .unwrap()
            .preferences
            .clone();
        Appearance::install(
            &preferences,
            None,
            SystemAppearance {
                dark: false,
                contrast: None,
                reduced_motion: false,
            },
            cx,
        );
        // GPUI creates windows asynchronously. Until it has, a second request
        // reuses the pending window and nothing open does not mean exit.
        let first = open_window(WindowKind::Main, None, cx).unwrap();
        let second = open_window(WindowKind::Main, None, cx).unwrap();
        super::super::settle(cx);
        assert!(!cx.global::<Host>().exiting);
        (first, second)
    });
    cx.run_until_parked();
    assert!(cx.foreground_executor().block_test(first));
    assert!(cx.foreground_executor().block_test(second));
    assert_eq!(cx.windows().len(), 1);
    cx.read_global(|host: &Host, _| {
        assert!(host.opening.is_empty());
        assert!(host.windows.contains_key(&WindowKind::Main));
        assert!(!host.exiting);
    });
}
