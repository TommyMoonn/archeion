//! The host's archive registry owner: startup resolution, the operations
//! Archive Manager requests and their publication to open windows (RT-001,
//! ST-002, ARC-006 to ARC-008, DAM-001 to DAM-010).
//!
//! The registry is opened once per process. Its operations run off the UI
//! thread and are owned by the host, not by the window that asked for them,
//! so closing Archive Manager never abandons a durable commit (DAM-010).

use std::{io, path::PathBuf, sync::Arc};

use domain::archive_registry::{
    ArchiveError, ArchiveId, ArchiveRegistry, Availability, RegisteredArchive, Registration,
};
use domain::preferences::Installation;
use gpui::{App, AppContext, AsyncApp, Entity, WindowHandle};
use views::{
    HostWindow, WindowKind,
    archive_manager::{
        ActiveArchive, ArchiveDone, ArchiveFailure, ArchiveManager, ArchiveRequest, ArchiveResult,
        ArchiveStore, Unreadable,
    },
};

use crate::native_input::{self, Picker};
use archeion::{native_window::hwnd, shell};

use super::{Host, open, quit_if_settled, retire_window};

/// The registry and the archive the Library presents.
pub(super) struct Archives {
    pub(super) store: ArchiveStore,
    /// The registry's active archive while its folder can be opened. An
    /// unavailable last archive is never presented (ARC-006).
    pub(super) active: Option<ActiveArchive>,
    local_app_data: PathBuf,
    installation: Installation,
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
    /// The archive is active and the Library presents it.
    Opened(ActiveArchive),
    /// The registry was reopened or replaced.
    Store(ArchiveStore, Option<ActiveArchive>),
}

fn request_operation(
    owner: WindowHandle<HostWindow>,
    manager: Entity<ArchiveManager>,
    request: ArchiveRequest,
    cx: &mut App,
) {
    #[cfg(test)]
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
    cx.global_mut::<Host>().archive_work += 1;
    cx.spawn(async move |cx| {
        let (result, effect) = perform(request, registry, anchor, owner, cx).await;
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
    (local_app_data, installation): (PathBuf, Installation),
    owner: WindowHandle<HostWindow>,
    cx: &mut AsyncApp,
) -> (ArchiveResult, Effect) {
    let refused = |error: ArchiveError| {
        if matches!(
            error,
            ArchiveError::Failed(_) | ArchiveError::Incomplete { .. }
        ) {
            eprintln!("Archive operation failed: {error:?}");
        }
        (Err(ArchiveFailure::Refused(error)), Effect::None)
    };
    let opened = |result: Result<ActiveArchive, Unopened>| match result {
        Ok(active) => (Ok(ArchiveDone::Opened), Effect::Opened(active)),
        Err(Unopened::Refused(error)) => refused(error),
        Err(Unopened::Added(error)) => {
            eprintln!("A new archive was registered but could not be opened: {error:?}");
            (Err(ArchiveFailure::Added(error)), Effect::Refresh)
        }
    };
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
        ArchiveRequest::Open(id) => opened(
            background(cx, "archive-open", move || {
                open_registered(&registry, id).map_err(Unopened::Refused)
            })
            .await,
        ),
        ArchiveRequest::OpenFolder => match pick_folder(owner, None, cx).await {
            Ok(None) => (Ok(ArchiveDone::Cancelled), Effect::None),
            Ok(Some(folder)) => opened(
                background(cx, "archive-open", move || {
                    add_and_open(&registry, |registry| registry.register(&folder))
                })
                .await,
            ),
            Err(_) => (Err(ArchiveFailure::Picker), Effect::None),
        },
        ArchiveRequest::Create { parent, name } => opened(
            background(cx, "archive-create", move || {
                add_and_open(&registry, |registry| registry.create(&parent, &name))
            })
            .await,
        ),
        ArchiveRequest::ChooseParent(initial) => match pick_folder(owner, initial, cx).await {
            Ok(None) => (Ok(ArchiveDone::Cancelled), Effect::None),
            Ok(Some(parent)) => (Ok(ArchiveDone::Parent(parent)), Effect::None),
            Err(_) => (Err(ArchiveFailure::Picker), Effect::None),
        },
        ArchiveRequest::Locate(id) => match pick_folder(owner, None, cx).await {
            Ok(None) => (Ok(ArchiveDone::Cancelled), Effect::None),
            Ok(Some(folder)) => {
                let changed = background(cx, "archive-change", move || {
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

/// Why adding and opening an archive stopped.
enum Unopened {
    /// Nothing was added.
    Refused(ArchiveError),
    /// The archive was registered, but making it active failed. It stays in
    /// the list to be opened from there.
    Added(ArchiveError),
}

fn add_and_open(
    registry: &ArchiveRegistry,
    add: impl FnOnce(&ArchiveRegistry) -> Result<Registration, ArchiveError>,
) -> Result<ActiveArchive, Unopened> {
    let registration = add(registry).map_err(Unopened::Refused)?;
    open_registered(registry, registration.id).map_err(|error| {
        // An archive that was already in the list was not added.
        if registration.added {
            Unopened::Added(error)
        } else {
            Unopened::Refused(error)
        }
    })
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

/// Makes a registered archive active. Its name and path are read before the
/// commit, so an accepted activation always has an archive to present.
fn open_registered(
    registry: &ArchiveRegistry,
    id: ArchiveId,
) -> Result<ActiveArchive, ArchiveError> {
    let active = registry
        .read()?
        .get(id)
        .map(active_archive)
        .ok_or(ArchiveError::NotRegistered)?;
    registry.activate(id)?;
    Ok(active)
}

/// Runs blocking registry work off the UI thread. A test may hold it at
/// `name` to observe the pending state.
async fn background<T: Send + 'static>(
    cx: &mut AsyncApp,
    #[cfg_attr(not(test), allow(unused_variables))] name: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    cx.background_spawn(async move {
        #[cfg(test)]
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
    #[cfg(test)]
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
            let result = native_input::pick(handle, Picker::Folder, initial).await;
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
                archives.active = archives
                    .active
                    .as_ref()
                    .and_then(|current| registry_active.filter(|active| active.id == current.id));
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
                services.archives.active = active;
            }
            publish_active(cx);
            for manager in managers(manager, cx) {
                let store = store.clone();
                manager.update(cx, |manager, cx| manager.set_store(store, cx));
            }
            finish(owner, manager, result, cx);
        }
        Effect::Opened(active) => {
            if let Ok(services) = &mut cx.global_mut::<Host>().services {
                services.archives.active = Some(active);
            }
            let display = owner
                .update(cx, |_, window, cx| {
                    window.display(cx).map(|display| display.id())
                })
                .ok()
                .flatten();
            // The Library presents the archive before Archive Manager closes,
            // so the launch completes with a usable window (ARC-008).
            if !open(WindowKind::Main, display, cx) {
                finish(owner, manager, Err(ArchiveFailure::Window), cx);
                return;
            }
            publish_active(cx);
            for manager in managers(manager, cx) {
                manager.update(cx, |manager, cx| manager.refresh(cx));
            }
            finish(owner, manager, result, cx);
            let _ = owner.update(cx, |_, window, cx| {
                retire_window(cx, window.window_handle().window_id());
                window.remove_window();
            });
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

/// Presents the active archive in the Main window.
pub(super) fn publish_active(cx: &mut App) {
    let host = cx.global::<Host>();
    let Ok(services) = &host.services else {
        return;
    };
    let active = services.archives.active.clone();
    if let Some(main) = host.windows.get(&WindowKind::Main).copied() {
        let _ = main.update(cx, |view, _, cx| view.set_archive(active, cx));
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
