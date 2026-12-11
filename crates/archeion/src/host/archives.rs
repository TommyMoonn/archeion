//! The host's archive registry owner: startup resolution, the operations
//! Archive Manager requests and their publication to open windows (RT-001,
//! ST-002, ARC-006 to ARC-008, DAM-001 to DAM-010).
//!
//! The registry is opened once per process. Its operations run off the UI
//! thread and are owned by the host, not by the window that asked for them,
//! so closing Archive Manager never abandons a durable commit (DAM-010).

use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use domain::archive_registry::{
    ArchiveError, ArchiveId, ArchiveRegistry, Availability, RegisteredArchive,
};
use domain::book_catalog::Reconciliation;
use domain::preferences::Installation;
use gpui::{App, AppContext, AsyncApp, Entity, WindowHandle};
use views::{
    HostWindow, WindowKind,
    archive_manager::{
        ActiveArchive, ArchiveDone, ArchiveFailure, ArchiveManager, ArchiveRequest, ArchiveResult,
        ArchiveStore, Unreadable,
    },
    library::{Library, LibraryProblem},
};

use crate::native_input;
use archeion::{native_window::hwnd, shell};

use super::{
    Host,
    library::{self, Scans, Unready, Watching},
    open, quit_if_settled, retire_window,
};

/// The registry and the archive the Library presents.
pub(super) struct Archives {
    pub(super) store: ArchiveStore,
    /// The registry's active archive while its folder can be opened. An
    /// unavailable last archive is never presented (ARC-006).
    pub(super) active: Option<ActiveArchive>,
    /// The presented archive's Library. It belongs to `active` and changes
    /// with it.
    pub(super) library: Library,
    /// The last refresh of a ready Library failed, so its snapshot may be
    /// out of date. Cleared with the next accepted snapshot or archive.
    pub(super) refresh_failed: Option<LibraryProblem>,
    pub(super) scans: Scans,
    /// Live refresh of the presented archive.
    pub(super) watching: Option<Watching>,
    switch: Arc<Switch>,
    local_app_data: PathBuf,
    installation: Installation,
}

/// Orders archive selections, so an older open never replaces a newer one
/// (ARC-007). A request takes a ticket when the user selects its archive and
/// makes the archive active only if no later request has taken one since.
#[derive(Default)]
struct Switch {
    latest: AtomicU64,
    /// Held while a selection is checked and committed, and while an
    /// archive's folder changes, so neither interleaves with the other.
    commit: Mutex<()>,
}

impl Switch {
    fn ticket(&self) -> u64 {
        self.latest.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        // The guarded unit holds no state for a panic to corrupt.
        self.commit.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Archives {
    /// Opens the registry. Blocking: call it off the UI thread.
    pub(super) fn open(local_app_data: PathBuf, installation: Installation) -> Self {
        let opened = ArchiveRegistry::open(&local_app_data, installation)
            .and_then(|registry| Ok((usable_active(&registry)?, registry)));
        let (store, active) = match opened {
            Ok((active, registry)) => (ArchiveStore::Open(Arc::new(registry)), active),
            Err(error) => {
                eprintln!("Could not open the archive list: {error}");
                (ArchiveStore::Unreadable(unreadable(&error)), None)
            }
        };
        Self {
            store,
            active,
            library: Library::Pending,
            refresh_failed: None,
            scans: Scans::default(),
            watching: None,
            switch: Arc::default(),
            local_app_data,
            installation,
        }
    }
}

fn unreadable(error: &io::Error) -> Unreadable {
    match error.kind() {
        io::ErrorKind::InvalidData => Unreadable::Damaged,
        io::ErrorKind::Unsupported => Unreadable::Newer,
        _ => Unreadable::Inaccessible,
    }
}

/// The registry's active archive with its current name and path, whether
/// or not its folder can be opened now. A presented archive whose drive is
/// briefly away stays presented through changes to the list.
fn registry_active(registry: &ArchiveRegistry) -> io::Result<Option<ActiveArchive>> {
    Ok(registry.read()?.active().map(active_archive))
}

fn usable_active(registry: &ArchiveRegistry) -> io::Result<Option<ActiveArchive>> {
    Ok(registry
        .read()?
        .active()
        .filter(|archive| archive.availability() == Availability::Available)
        .map(active_archive))
}

fn active_archive(archive: &RegisteredArchive) -> ActiveArchive {
    ActiveArchive {
        id: archive.id,
        name: archive.display_name.clone(),
        path: archive.display_path(),
        root: archive.root().to_path_buf(),
    }
}

/// Connects a newly opened Archive Manager window to the host.
pub(super) fn attach(owner: WindowHandle<HostWindow>, cx: &mut App) {
    let Ok(Some(manager)) = owner.read_with(cx, |view, _| view.archive_manager().cloned()) else {
        return;
    };
    // Events are delivered after the view's update completes, so the host
    // never re-enters the view that asked.
    cx.subscribe(&manager, move |manager, request, cx| {
        request_operation(owner, manager, request.clone(), cx);
    })
    .detach();
}

/// What the host publishes after an operation.
enum Effect {
    None,
    /// The registry changed without changing the presented archive.
    Refresh,
    /// The registry changed. The presented archive takes its new name and
    /// path, or is cleared when forgotten.
    Changed(Option<ActiveArchive>),
    /// The archive is active and the Library presents it with its accepted
    /// snapshot.
    Opened(ActiveArchive, Arc<Reconciliation>),
    /// The registry was reopened or replaced.
    Store(ArchiveStore, Option<ActiveArchive>),
}

fn request_operation(
    owner: WindowHandle<HostWindow>,
    manager: Entity<ArchiveManager>,
    request: ArchiveRequest,
    cx: &mut App,
) {
    #[cfg(all(test, feature = "native-tests"))]
    super::tests::record_activation("archive-request");
    let host = cx.global::<Host>();
    let Ok(services) = &host.services else {
        return;
    };
    let archives = &services.archives;
    let registry = match (&archives.store, &request) {
        (_, ArchiveRequest::Reload | ArchiveRequest::Reset) => None,
        (ArchiveStore::Open(registry), _) => Some(Arc::clone(registry)),
        (ArchiveStore::Unreadable(unreadable), _) => {
            let failure = ArchiveFailure::Store(*unreadable);
            finish(owner, &manager, Err(failure), cx);
            return;
        }
    };
    if host.closing() {
        finish(owner, &manager, Ok(ArchiveDone::Cancelled), cx);
        return;
    }
    let anchor = (archives.local_app_data.clone(), archives.installation);
    let switch = Arc::clone(&archives.switch);
    cx.global_mut::<Host>().archive_work += 1;
    cx.spawn(async move |cx| {
        let (result, effect) = perform(request, registry, switch, anchor, owner, cx).await;
        cx.update(|cx| {
            cx.global_mut::<Host>().archive_work -= 1;
            settle(owner, &manager, result, effect, cx);
            quit_if_settled(cx);
        });
    })
    .detach();
}

async fn perform(
    request: ArchiveRequest,
    registry: Option<Arc<ArchiveRegistry>>,
    switch: Arc<Switch>,
    (local_app_data, installation): (PathBuf, Installation),
    owner: WindowHandle<HostWindow>,
    cx: &mut AsyncApp,
) -> (ArchiveResult, Effect) {
    let Some(registry) = registry else {
        let reset = matches!(request, ArchiveRequest::Reset);
        let outcome = background(cx, "archive-store", move || {
            let (registry, kept) = if reset {
                ArchiveRegistry::reset(&local_app_data, installation)?
            } else {
                (ArchiveRegistry::open(&local_app_data, installation)?, None)
            };
            Ok::<_, io::Error>((usable_active(&registry)?, registry, kept))
        })
        .await;
        return match outcome {
            Ok((active, registry, kept)) => {
                let done = if reset {
                    ArchiveDone::Reset(kept)
                } else {
                    ArchiveDone::Reloaded
                };
                let store = ArchiveStore::Open(Arc::new(registry));
                (Ok(done), Effect::Store(store, active))
            }
            Err(error) => {
                eprintln!("Could not open the archive list: {error}");
                (Err(ArchiveFailure::Store(unreadable(&error))), Effect::None)
            }
        };
    };
    match request {
        ArchiveRequest::Open(id) => {
            let ticket = switch.ticket();
            let open = move |_: &ArchiveRegistry| Ok((id, false));
            open_archive(registry, switch, ticket, "archive-open", open, cx).await
        }
        ArchiveRequest::OpenFolder => match pick_folder(owner, None, cx).await {
            Ok(None) => (Ok(ArchiveDone::Cancelled), Effect::None),
            Ok(Some(folder)) => {
                // The folder is selected when the picker returns it.
                let ticket = switch.ticket();
                let add = move |registry: &ArchiveRegistry| {
                    let registration = registry.register(&folder)?;
                    Ok((registration.id, registration.added))
                };
                open_archive(registry, switch, ticket, "archive-open", add, cx).await
            }
            Err(_) => (Err(ArchiveFailure::Picker), Effect::None),
        },
        ArchiveRequest::Create { parent, name } => {
            let ticket = switch.ticket();
            let add = move |registry: &ArchiveRegistry| {
                let registration = registry.create(&parent, &name)?;
                Ok((registration.id, registration.added))
            };
            open_archive(registry, switch, ticket, "archive-create", add, cx).await
        }
        ArchiveRequest::ChooseParent(initial) => match pick_folder(owner, initial, cx).await {
            Ok(None) => (Ok(ArchiveDone::Cancelled), Effect::None),
            Ok(Some(parent)) => (Ok(ArchiveDone::Parent(parent)), Effect::None),
            Err(_) => (Err(ArchiveFailure::Picker), Effect::None),
        },
        ArchiveRequest::Locate(id) => match pick_folder(owner, None, cx).await {
            Ok(None) => (Ok(ArchiveDone::Cancelled), Effect::None),
            Ok(Some(folder)) => {
                let changed = background(cx, "archive-change", move || {
                    // An open of this archive never commits its old folder.
                    let _commit = switch.lock();
                    registry.reconnect(id, &folder)?;
                    Ok(registry_active(&registry))
                })
                .await;
                match changed {
                    Ok(active) => (Ok(ArchiveDone::Located), committed(active)),
                    Err(error) => refused(error),
                }
            }
            Err(_) => (Err(ArchiveFailure::Picker), Effect::None),
        },
        ArchiveRequest::Rename(id, name) => {
            let changed = background(cx, "archive-change", move || {
                registry.rename(id, &name)?;
                Ok(registry_active(&registry))
            })
            .await;
            match changed {
                Ok(active) => (Ok(ArchiveDone::Renamed), committed(active)),
                Err(error) => refused(error),
            }
        }
        ArchiveRequest::Forget(id) => {
            let changed = background(cx, "archive-change", move || {
                registry.forget(id)?;
                Ok(registry_active(&registry))
            })
            .await;
            match changed {
                Ok(active) => (Ok(ArchiveDone::Forgotten), committed(active)),
                Err(error) => refused(error),
            }
        }
        ArchiveRequest::Reveal(id) => {
            let revealed = background(cx, "archive-reveal", move || {
                let folder = registry.reveal_target(id).map_err(Err)?;
                shell::open_folder(&folder).map_err(Ok)
            })
            .await;
            match revealed {
                Ok(()) => (Ok(ArchiveDone::Revealed), Effect::None),
                Err(Err(error)) => refused(error),
                Err(Ok(error)) => {
                    eprintln!("Could not open the archive folder in Explorer: {error}");
                    (Err(ArchiveFailure::Explorer), Effect::None)
                }
            }
        }
        ArchiveRequest::Reload | ArchiveRequest::Reset => {
            (Ok(ArchiveDone::Cancelled), Effect::None)
        }
    }
}

fn refused(error: ArchiveError) -> (ArchiveResult, Effect) {
    if matches!(
        error,
        ArchiveError::Failed(_) | ArchiveError::Incomplete { .. }
    ) {
        eprintln!("Archive operation failed: {error:?}");
    }
    (Err(ArchiveFailure::Refused(error)), Effect::None)
}

/// Adds an archive to the list if needed, prepares its Library and only then
/// makes it active, so the Library switches to it complete or not at all
/// (ST-002, DAM-009). Until the activation commits, the Library keeps what
/// it presents and a failure leaves the registry's active archive as it was.
/// An archive that `add` newly registered stays in the list whatever
/// happens next, to be opened from there.
///
/// `ticket` was taken when the user made the selection. A later selection,
/// or a new folder for this archive, supersedes the request: it settles as
/// cancelled without changing the active archive (ARC-007, ARC-014).
async fn open_archive(
    registry: Arc<ArchiveRegistry>,
    switch: Arc<Switch>,
    ticket: u64,
    stage: &'static str,
    add: impl FnOnce(&ArchiveRegistry) -> Result<(ArchiveId, bool), ArchiveError> + Send + 'static,
    cx: &mut AsyncApp,
) -> (ArchiveResult, Effect) {
    let found = background(cx, stage, {
        let registry = Arc::clone(&registry);
        move || {
            let (id, added) = add(&registry).map_err(|error| (error, false))?;
            usable(&registry, id)
                .map(|archive| (archive, added))
                .map_err(|error| (error, added))
        }
    })
    .await;
    // The list shows a newly added archive whatever the outcome.
    let effect = |added: bool| {
        if added { Effect::Refresh } else { Effect::None }
    };
    let (archive, added) = match found {
        Ok(found) => found,
        Err((error, false)) => return refused(error),
        Err((error, true)) => {
            eprintln!("A new archive was registered but could not be opened: {error:?}");
            return (Err(ArchiveFailure::Added(error)), Effect::Refresh);
        }
    };
    let prepared = cx.update(|cx| library::reconcile(&archive, cx));
    let snapshot = match prepared.recv().await {
        Ok(Ok(snapshot)) => snapshot,
        Ok(Err(Unready::Problem(problem))) => {
            return (
                Err(ArchiveFailure::Library { problem, added }),
                effect(added),
            );
        }
        // Archeion is exiting before the archive was opened.
        Ok(Err(Unready::Cancelled)) | Err(_) => {
            return (Ok(ArchiveDone::Cancelled), effect(added));
        }
    };
    let commit = background(cx, "archive-commit", move || {
        commit_selection(&registry, &switch, ticket, &archive)
    })
    .await;
    match commit {
        Ok(Some(archive)) => (Ok(ArchiveDone::Opened), Effect::Opened(archive, snapshot)),
        Ok(None) => (Ok(ArchiveDone::Cancelled), effect(added)),
        Err(error) if added => {
            eprintln!("A new archive was registered but could not be opened: {error:?}");
            (Err(ArchiveFailure::Added(error)), Effect::Refresh)
        }
        Err(error) => refused(error),
    }
}

/// Makes `prepared` the active archive unless a later selection took a
/// ticket or the archive's folder changed since it was prepared. Returns the
/// archive with its current name, or `None` when superseded.
fn commit_selection(
    registry: &ArchiveRegistry,
    switch: &Switch,
    ticket: u64,
    prepared: &ActiveArchive,
) -> Result<Option<ActiveArchive>, ArchiveError> {
    let _commit = switch.lock();
    if switch.latest.load(Ordering::SeqCst) != ticket {
        return Ok(None);
    }
    let current = usable(registry, prepared.id)?;
    if current.root != prepared.root {
        return Ok(None);
    }
    registry.activate(prepared.id)?;
    Ok(Some(current))
}

/// The effect of a committed change. If the registry cannot be read back,
/// the change still stands: the presented archive is kept and the list is
/// read again.
fn committed(active: io::Result<Option<ActiveArchive>>) -> Effect {
    match active {
        Ok(active) => Effect::Changed(active),
        Err(error) => {
            eprintln!("Could not read the archive list after a change: {error}");
            Effect::Refresh
        }
    }
}

/// A registered archive whose folder can be opened now. An unavailable one
/// is refused as activation would refuse it, before any Library work.
fn usable(registry: &ArchiveRegistry, id: ArchiveId) -> Result<ActiveArchive, ArchiveError> {
    let current = registry.read()?;
    let archive = current.get(id).ok_or(ArchiveError::NotRegistered)?;
    match archive.availability() {
        Availability::Available => Ok(active_archive(archive)),
        unavailable => Err(ArchiveError::Location(unavailable)),
    }
}

/// Runs blocking registry work off the UI thread. A test may hold it at
/// `name` to observe the pending state.
async fn background<T: Send + 'static>(
    cx: &mut AsyncApp,
    #[cfg_attr(not(all(test, feature = "native-tests")), allow(unused_variables))]
    name: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    cx.background_spawn(async move {
        #[cfg(all(test, feature = "native-tests"))]
        if let Err(error) = super::tests::wait_for_job(name) {
            eprintln!("Test hold for {name} failed: {error}");
        }
        work()
    })
    .await
}

/// Shows the Windows folder picker over Archive Manager. Closing the window
/// waits until the picker returns.
async fn pick_folder(
    owner: WindowHandle<HostWindow>,
    initial: Option<PathBuf>,
    cx: &mut AsyncApp,
) -> io::Result<Option<PathBuf>> {
    #[cfg(all(test, feature = "native-tests"))]
    if let Some(scripted) = super::tests::scripted_pick() {
        return scripted;
    }
    let handle = cx.update(|cx| {
        if cx.global::<Host>().picker_owner.is_some() {
            return Err(io::Error::other("Another picker is open"));
        }
        let handle = owner
            .update(cx, |_, window, _| hwnd(window).map(|hwnd| hwnd as isize))
            .map_err(io::Error::other)??;
        cx.global_mut::<Host>().picker_owner = Some(owner.window_id());
        Ok(handle)
    });
    let result = match handle {
        Ok(handle) => {
            let result = native_input::pick_folder(handle, initial).await;
            cx.update(|cx| release_picker(owner.window_id(), cx));
            result
        }
        Err(error) => Err(error),
    };
    if let Err(error) = &result {
        eprintln!(
            "Could not show the folder picker ({:?}, OS status {:?})",
            error.kind(),
            error.raw_os_error()
        );
    }
    result
}

fn settle(
    owner: WindowHandle<HostWindow>,
    manager: &Entity<ArchiveManager>,
    result: ArchiveResult,
    effect: Effect,
    cx: &mut App,
) {
    apply(owner, manager, result, effect, cx);
    // The finished request no longer waits for its Library, and the
    // presented archive may have changed.
    library::sync(cx);
}

fn apply(
    owner: WindowHandle<HostWindow>,
    manager: &Entity<ArchiveManager>,
    result: ArchiveResult,
    effect: Effect,
    cx: &mut App,
) {
    match effect {
        Effect::None => finish(owner, manager, result, cx),
        Effect::Refresh => {
            finish(owner, manager, result, cx);
            for manager in managers(manager, cx) {
                manager.update(cx, |manager, cx| manager.refresh(cx));
            }
        }
        Effect::Changed(registry_active) => {
            if let Ok(services) = &mut cx.global_mut::<Host>().services {
                let archives = &mut services.archives;
                // Only the presented archive follows the change; a change to
                // another archive never presents it.
                let active = archives
                    .active
                    .as_ref()
                    .and_then(|current| registry_active.filter(|active| active.id == current.id));
                present(archives, active);
            }
            publish_active(cx);
            finish(owner, manager, result, cx);
            for manager in managers(manager, cx) {
                manager.update(cx, |manager, cx| manager.refresh(cx));
            }
        }
        Effect::Store(store, active) => {
            if let Ok(services) = &mut cx.global_mut::<Host>().services {
                services.archives.store = store.clone();
                present(&mut services.archives, active);
            }
            publish_active(cx);
            for manager in managers(manager, cx) {
                let store = store.clone();
                manager.update(cx, |manager, cx| manager.set_store(store, cx));
            }
            finish(owner, manager, result, cx);
        }
        Effect::Opened(active, snapshot) => {
            if let Ok(services) = &mut cx.global_mut::<Host>().services {
                let archives = &mut services.archives;
                // A Library already showing this archive at this folder is
                // at least as new as the snapshot the request prepared.
                let shown =
                    archives.active.as_ref().is_some_and(|current| {
                        current.id == active.id && current.root == active.root
                    }) && matches!(archives.library, Library::Ready(_));
                if !shown {
                    archives.library = Library::Ready(snapshot);
                    archives.refresh_failed = None;
                }
                archives.active = Some(active);
            }
            let display = owner
                .update(cx, |_, window, cx| {
                    window.display(cx).map(|display| display.id())
                })
                .ok()
                .flatten();
            // The Library presents the archive before Archive Manager closes,
            // so the launch completes with a usable window (ARC-008). The
            // request stays unfinished while GPUI creates Main.
            let Some(opening) = open(WindowKind::Main, display, cx) else {
                finish(owner, manager, Err(ArchiveFailure::Window), cx);
                return;
            };
            let manager = manager.clone();
            cx.spawn(async move |cx| {
                let opened = opening.await;
                cx.update(|cx| {
                    if !opened {
                        finish(owner, &manager, Err(ArchiveFailure::Window), cx);
                        return;
                    }
                    publish_active(cx);
                    for manager in managers(&manager, cx) {
                        manager.update(cx, |manager, cx| manager.refresh(cx));
                    }
                    finish(owner, &manager, result, cx);
                    let _ = owner.update(cx, |_, window, cx| {
                        retire_window(cx, window.window_handle().window_id());
                        window.remove_window();
                    });
                    library::sync(cx);
                });
            })
            .detach();
        }
    }
}

/// The Archive Manager that asked and, if it was closed and reopened while
/// the operation ran, the one open now, so both show the settled registry.
fn managers(requester: &Entity<ArchiveManager>, cx: &App) -> Vec<Entity<ArchiveManager>> {
    let current = cx
        .global::<Host>()
        .windows
        .get(&WindowKind::ArchiveManager)
        .and_then(|window| {
            window
                .read_with(cx, |view, _| view.archive_manager().cloned())
                .ok()
                .flatten()
        });
    let mut managers = vec![requester.clone()];
    managers.extend(current.filter(|current| current != requester));
    managers
}

fn finish(
    owner: WindowHandle<HostWindow>,
    manager: &Entity<ArchiveManager>,
    result: ArchiveResult,
    cx: &mut App,
) {
    // A closed Archive Manager has nothing left to settle.
    let _ = owner.update(cx, |_, window, cx| {
        manager.update(cx, |manager, cx| manager.finish(result, window, cx));
    });
}

/// Presents `active`. Another archive, or the same archive at another
/// folder, starts without a snapshot; a new name keeps it.
fn present(archives: &mut Archives, active: Option<ActiveArchive>) {
    let same = |current: &ActiveArchive| {
        active
            .as_ref()
            .is_some_and(|active| active.id == current.id && active.root == current.root)
    };
    if !archives.active.as_ref().is_some_and(same) {
        archives.library = Library::Pending;
        archives.refresh_failed = None;
    }
    archives.active = active;
}

/// The archive and Library the Main window presents.
pub(super) fn presented(archives: &Archives) -> Option<(ActiveArchive, Library)> {
    archives
        .active
        .clone()
        .map(|active| (active, archives.library.clone()))
}

/// Presents the active archive and its Library in the Main window.
pub(super) fn publish_active(cx: &mut App) {
    let host = cx.global::<Host>();
    let Ok(services) = &host.services else {
        return;
    };
    let presented = presented(&services.archives);
    let freshness = library::freshness(&services.archives);
    if let Some(main) = host.windows.get(&WindowKind::Main).copied() {
        let _ = main.update(cx, |view, _, cx| view.set_archive(presented, freshness, cx));
    }
}

/// Ends a picker's claim on closing its window. A claim held by another
/// window is left alone.
pub(super) fn release_picker(owner: gpui::WindowId, cx: &mut App) {
    let host = cx.global_mut::<Host>();
    if host.picker_owner == Some(owner) {
        host.picker_owner = None;
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn registered(registry: &ArchiveRegistry, root: &std::path::Path, name: &str) -> ActiveArchive {
        let folder = root.join(name);
        fs::create_dir(&folder).unwrap();
        let id = registry.register(&folder).unwrap().id;
        usable(registry, id).unwrap()
    }

    fn active(registry: &ArchiveRegistry) -> Option<ArchiveId> {
        registry.read().unwrap().active().map(|archive| archive.id)
    }

    #[test]
    fn an_older_selection_never_replaces_a_newer_one() {
        let root = tempfile::tempdir().unwrap();
        let registry = ArchiveRegistry::open(root.path(), Installation::Development).unwrap();
        let first = registered(&registry, root.path(), "First");
        let second = registered(&registry, root.path(), "Second");
        let switch = Switch::default();
        let older = switch.ticket();
        let newer = switch.ticket();

        let committed = commit_selection(&registry, &switch, newer, &second).unwrap();
        assert_eq!(committed.map(|archive| archive.id), Some(second.id));
        // The older request finishes preparing last and is refused.
        assert!(
            commit_selection(&registry, &switch, older, &first)
                .unwrap()
                .is_none()
        );
        assert_eq!(active(&registry), Some(second.id));
    }

    #[test]
    fn a_selection_commits_the_current_name_only_at_the_prepared_folder() {
        let root = tempfile::tempdir().unwrap();
        let registry = ArchiveRegistry::open(root.path(), Installation::Development).unwrap();
        let archive = registered(&registry, root.path(), "Books");
        let switch = Switch::default();

        // The snapshot describes another folder than the one registered now.
        let elsewhere = ActiveArchive {
            root: root.path().join("Elsewhere"),
            ..archive.clone()
        };
        let ticket = switch.ticket();
        assert!(
            commit_selection(&registry, &switch, ticket, &elsewhere)
                .unwrap()
                .is_none()
        );
        assert_eq!(active(&registry), None);

        registry.rename(archive.id, "Renamed").unwrap();
        let committed = commit_selection(&registry, &switch, ticket, &archive)
            .unwrap()
            .unwrap();
        assert_eq!(committed.name, "Renamed");
        assert_eq!(active(&registry), Some(archive.id));
    }
}
