//! The host's Library readiness owner: it reconciles an archive's books
//! with its catalog off the UI thread and publishes the accepted snapshot
//! to the Library (ARC-012, BE-009, STATE-008, STATE-011, STATE-050).
//!
//! Every reconciliation goes through here. A request for an archive that is
//! already being reconciled joins that work instead of starting another. A
//! result is published only for the archive and folder it was started for,
//! and work that nothing waits for any more is cancelled, so a retired
//! archive never publishes late counts.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use domain::{
    archive_registry::ArchiveId,
    archive_scan::ScanError,
    book_catalog::{BookCatalog, PublishError, Reconciliation},
    operation_targets::ArchiveTargets,
};
use gpui::{App, AppContext};
use views::{
    archive_manager::ActiveArchive,
    library::{Library, LibraryProblem},
};

use super::{Host, archives::publish_active, quit_if_settled};

/// How often a scan is repeated when the catalog changed while it ran.
const STALE_ATTEMPTS: usize = 3;

pub(super) type Outcome = Result<Arc<Reconciliation>, Unready>;

#[derive(Clone, Copy, Debug)]
pub(super) enum Unready {
    Problem(LibraryProblem),
    /// Nothing waits for the result any more, or Archeion is exiting.
    Cancelled,
}

/// What a reconciliation describes: one registered archive at one folder.
/// Locating an archive's folder again is a new scope.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    id: ArchiveId,
    root: PathBuf,
}

impl Scope {
    fn of(archive: &ActiveArchive) -> Self {
        Self {
            id: archive.id,
            root: archive.root.clone(),
        }
    }
}

struct Scan {
    scope: Scope,
    cancel: Arc<AtomicBool>,
    /// Requests besides the presented Library's that wait for the result.
    waiters: Vec<async_channel::Sender<Outcome>>,
}

impl Scan {
    /// Whether this is uncancelled work for `scope`, which a request can
    /// join. Cancelled work still settles, but never publishes.
    fn current(&self, scope: &Scope) -> bool {
        self.scope == *scope && !self.cancel.load(Ordering::Relaxed)
    }
}

/// The reconciliations in progress.
#[derive(Default)]
pub(super) struct Scans(Vec<Scan>);

impl Scans {
    /// Cancels every reconciliation, as when Archeion exits.
    pub(super) fn cancel_all(&self) {
        for scan in &self.0 {
            scan.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Reconciles `archive` for a request that waits for the result, such as
/// opening it from Archive Manager. Joins the reconciliation already running
/// for the same scope. The work is cancelled when the receiver is dropped,
/// unless the Library presents the archive.
pub(super) fn reconcile(archive: &ActiveArchive, cx: &mut App) -> async_channel::Receiver<Outcome> {
    let (sender, receiver) = async_channel::bounded(1);
    let scope = Scope::of(archive);
    let Some(scans) = scans(cx) else {
        return receiver;
    };
    match scans.0.iter_mut().find(|scan| scan.current(&scope)) {
        Some(scan) => scan.waiters.push(sender),
        None => start(scope, vec![sender], cx),
    }
    receiver
}

/// Starts preparing the presented archive's Library when Main shows it and
/// it has no snapshot, and cancels work that nothing waits for any more.
pub(super) fn sync(cx: &mut App) {
    let host = cx.global::<Host>();
    let main_open = host.windows.contains_key(&views::WindowKind::Main);
    let Ok(services) = &host.services else {
        return;
    };
    let archives = &services.archives;
    let presented = archives.active.as_ref().map(Scope::of);
    for scan in &archives.scans.0 {
        let wanted = presented.as_ref() == Some(&scan.scope)
            || scan.waiters.iter().any(|waiter| !waiter.is_closed());
        if !wanted {
            scan.cancel.store(true, Ordering::Relaxed);
        }
    }
    let Some(scope) = presented else {
        return;
    };
    if main_open
        && matches!(archives.library, Library::Pending)
        && !archives.scans.0.iter().any(|scan| scan.current(&scope))
        && !host.closing()
    {
        start(scope, Vec::new(), cx);
    }
}

/// Prepares a failed Library again (ARC-012).
pub(super) fn retry(_: &mut gpui::Window, cx: &mut App) {
    #[cfg(test)]
    super::tests::record_activation("library-retry");
    if let Ok(services) = &mut cx.global_mut::<Host>().services
        && matches!(services.archives.library, Library::Failed(_))
    {
        services.archives.library = Library::Pending;
        publish_active(cx);
        sync(cx);
    }
}

fn scans(cx: &mut App) -> Option<&mut Scans> {
    let host = cx.global_mut::<Host>();
    if host.closing() {
        return None;
    }
    host.services
        .as_mut()
        .ok()
        .map(|services| &mut services.archives.scans)
}

fn start(scope: Scope, waiters: Vec<async_channel::Sender<Outcome>>, cx: &mut App) {
    let cancel = Arc::new(AtomicBool::new(false));
    let host = cx.global_mut::<Host>();
    let Ok(services) = &mut host.services else {
        return;
    };
    services.archives.scans.0.push(Scan {
        scope: scope.clone(),
        cancel: Arc::clone(&cancel),
        waiters,
    });
    // The process waits for the catalog to settle before it exits.
    host.archive_work += 1;
    let root = scope.root.clone();
    let work = cx.background_spawn({
        let cancel = Arc::clone(&cancel);
        async move {
            // A test holds one archive's work by its folder name.
            #[cfg(test)]
            {
                let name = root.file_name().unwrap_or_default().to_string_lossy();
                let stage = format!("library-scan-{name}");
                if let Err(error) = super::tests::wait_for_job(&stage) {
                    eprintln!("Test hold for {stage} failed: {error}");
                }
            }
            prepare(&root, &cancel)
        }
    });
    cx.spawn(async move |cx| {
        let outcome = work.await;
        cx.update(|cx| settle(&cancel, outcome, cx));
    })
    .detach();
}

/// Reconciles the archive at `root` with its catalog.
fn prepare(root: &Path, cancel: &AtomicBool) -> Outcome {
    let failed = |problem, error: &dyn std::fmt::Display| {
        eprintln!("Could not prepare the Library: {error}");
        Err(Unready::Problem(problem))
    };
    if let Err(error) = ArchiveTargets::open(root) {
        return failed(LibraryProblem::Folder, &error);
    }
    let catalog = match BookCatalog::open(root) {
        Ok(catalog) => catalog,
        Err(error) => return failed(LibraryProblem::Data, &error),
    };
    for _ in 0..STALE_ATTEMPTS {
        let since = match catalog.generation() {
            Ok(since) => since,
            Err(error) => return failed(LibraryProblem::Data, &error),
        };
        let scan = match catalog.scan(cancel) {
            Ok(scan) => scan,
            Err(ScanError::Cancelled) => return Err(Unready::Cancelled),
            Err(error @ ScanError::Unavailable(_)) => {
                return failed(LibraryProblem::Folder, &error);
            }
        };
        for warning in &scan.cache_warnings {
            eprintln!("Archive cache warning: {warning:?}");
        }
        // Work retired by now is not published; a later cancel only keeps
        // its result from being shown.
        if cancel.load(Ordering::Relaxed) {
            return Err(Unready::Cancelled);
        }
        match catalog.publish(since, scan, now_ms()) {
            Ok(reconciliation) => return Ok(Arc::new(reconciliation)),
            // Another change to the catalog finished first: scan again.
            Err(PublishError::Stale) => {}
            Err(error @ PublishError::Storage(_)) => {
                return failed(LibraryProblem::Data, &error);
            }
        }
    }
    failed(
        LibraryProblem::Data,
        &"the book catalog kept changing during the scan",
    )
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Delivers a finished reconciliation to its waiters and, if the Library
/// still presents its scope, to the Library.
fn settle(cancel: &Arc<AtomicBool>, outcome: Outcome, cx: &mut App) {
    #[cfg(test)]
    super::tests::record_activation("library-settled");
    cx.global_mut::<Host>().archive_work -= 1;
    deliver(cancel, outcome, cx);
    quit_if_settled(cx);
}

fn deliver(cancel: &Arc<AtomicBool>, outcome: Outcome, cx: &mut App) {
    let Ok(services) = &mut cx.global_mut::<Host>().services else {
        return;
    };
    let archives = &mut services.archives;
    let Some(index) = archives
        .scans
        .0
        .iter()
        .position(|scan| Arc::ptr_eq(&scan.cancel, cancel))
    else {
        return;
    };
    let scan = archives.scans.0.swap_remove(index);
    // A cancelled scan's result is never current, even if it completed.
    let outcome = if cancel.load(Ordering::Relaxed) {
        Err(Unready::Cancelled)
    } else {
        outcome
    };
    for waiter in &scan.waiters {
        let _ = waiter.try_send(outcome.clone());
    }
    if archives.active.as_ref().map(Scope::of) == Some(scan.scope) {
        match outcome {
            Ok(snapshot) => archives.library = Library::Ready(snapshot),
            // A refresh that fails keeps the archive's accepted snapshot.
            Err(Unready::Problem(problem)) => {
                if !matches!(archives.library, Library::Ready(_)) {
                    archives.library = Library::Failed(problem);
                }
            }
            Err(Unready::Cancelled) => {}
        }
        publish_active(cx);
    }
}
