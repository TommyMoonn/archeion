use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    io,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use archeion::{appearance::Appearance, system_appearance::SystemAppearance};
use domain::preferences::{
    Installation, PreferenceChange, PreferenceGroup, Preferences, PreferencesStore, StartupBehavior,
};
use gpui::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, DisplayId, Global, Pixels, QuitMode, Size,
    Task, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowId, WindowOptions, px, size,
};
use ui::{Caption, CaptionCommand, TitleBar};
use views::{HostWindow, StandaloneSource, WindowContent, WindowKind, WindowSetting};
use windows_sys::Win32::UI::WindowsAndMessaging::{SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE};

use crate::activation::{ExternalFile, Failure, FileIdentity, Request};
use crate::instance::{Instance, Launch};
use crate::window_geometry::{Geometry, TextScale, configure_dpi};

mod archives;
mod file_input;
mod library;

#[cfg(all(test, feature = "native-tests"))]
mod tests;

const CLOSE_WRITE_WAIT: Duration = Duration::from_secs(5);

struct PendingClose {
    window: AnyWindowHandle,
    deadline: Option<Task<()>>,
}

struct Services {
    store: Arc<PreferencesStore>,
    preferences: Preferences,
    archives: archives::Archives,
}

struct Host {
    services: Result<Services, io::Error>,
    windows: HashMap<WindowKind, WindowHandle<HostWindow>>,
    /// Windows GPUI has not created yet. It opens windows asynchronously, so
    /// these count as open: another request reuses them, and closing the
    /// last created window does not exit while one is pending.
    opening: HashSet<WindowKind>,
    /// A Reader is `None` until its window has been created.
    readers: HashMap<FileIdentity, Option<WindowHandle<HostWindow>>>,
    placement_busy: bool,
    placement_prompt: bool,
    placement_error: Option<&'static str>,
    deferred_close: Option<PendingClose>,
    file_input_owner: Option<WindowId>,
    website_owner: Option<WindowId>,
    picker_owner: Option<WindowId>,
    archive_drop: Option<(WindowId, Task<()>)>,
    /// Archive operations that have not settled. The process waits for them
    /// before it exits (DAM-010).
    archive_work: usize,
    /// Whether the Library has opened in this process. Until it has, closing
    /// Archive Manager resumes startup with a usable last archive or exits.
    launched: bool,
    exiting: bool,
    text_scale: f32,
    text_scale_task: Option<Task<()>>,
    appearance_changes: async_channel::Sender<()>,
    _system_appearance: gpui::Task<()>,
}

impl Global for Host {}

impl Host {
    fn closing(&self) -> bool {
        self.exiting || (self.deferred_close.is_some() && self.window_count() == 1)
    }

    /// Open and pending windows.
    fn window_count(&self) -> usize {
        self.windows.len() + self.opening.len() + self.readers.len()
    }

    /// Nothing is left to present a Library once no window is open or
    /// pending; its catalog stays as the last accepted reconciliation left it.
    fn release_if_unused(&mut self) {
        if self.window_count() != 0 {
            return;
        }
        self.exiting = true;
        if let Ok(services) = &mut self.services {
            services.archives.scans.cancel_all();
            services.archives.watching = None;
        }
    }
}

pub(crate) fn run(
    identity: &str,
    request: Request,
    installation: Installation,
    local_app_data: impl FnOnce() -> io::Result<PathBuf> + Send + 'static,
) -> io::Result<()> {
    let Launch::Primary(instance, requests) = Instance::acquire(identity, &request)? else {
        return Ok(());
    };
    configure_dpi()?;
    let started = Rc::new(Cell::new(None));
    let started_in_app = Rc::clone(&started);
    let application = gpui_platform::application().with_assets(ui::Assets);
    application.run(move |cx| {
        cx.set_quit_mode(QuitMode::Explicit);
        // The bundled families must resolve before the first window lays out
        // text. Without them, text uses the Windows fallback face.
        if let Err(error) = ui::register_fonts(cx) {
            eprintln!("Could not load the bundled fonts: {error:#}");
        }
        // Every text field shares these editing keys (A11Y-006).
        ui::bind_text_input_keys(cx);
        let services = cx.background_spawn(async move {
            let local_app_data = local_app_data()?;
            let store = PreferencesStore::open(&local_app_data, installation)?;
            let preferences = store.read()?;
            // An unreadable archive list is reported in Archive Manager,
            // which offers its recovery (PERS-012).
            let archives = archives::Archives::open(local_app_data, installation);
            Ok(Services {
                store: Arc::new(store),
                preferences,
                archives,
            })
        });
        cx.on_window_closed(window_closed).detach();
        cx.spawn(async move |cx| {
            let services = services.await;
            let initialized = services.is_ok();
            if let Err(error) = &services {
                eprintln!("Archeion preferences initialization failed: {error}");
            }
            cx.update(|cx| {
                let (appearance, appearance_changes) =
                    SystemAppearance::observe(read_system, Appearance::system_notified, cx);
                let (preferences, store) = match &services {
                    Ok(services) => (&services.preferences, Some(Arc::clone(&services.store))),
                    Err(_) => (&Preferences::default(), None),
                };
                SystemAppearance::refresh(read_system, cx);
                // Without a reading, follow the default Dark appearance until
                // the first native notification.
                let system =
                    cx.try_global::<SystemAppearance>()
                        .copied()
                        .unwrap_or(SystemAppearance {
                            dark: true,
                            contrast: None,
                            reduced_motion: false,
                        });
                Appearance::install(preferences, store, system, cx);
                cx.set_global(views::Shortcuts(preferences.shortcut_overrides.clone()));
                cx.set_global(Host {
                    services,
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
                    appearance_changes,
                    _system_appearance: appearance,
                });
                start_text_scale(cx);
                #[cfg(all(test, feature = "native-tests"))]
                tests::start_appearance_commands(cx);
                #[cfg(all(test, feature = "native-tests"))]
                tests::open_icon_specimen(cx);
            });
            match request {
                Request::Normal => {
                    let opened = match cx.update(|cx| open(startup_destination(cx), None, cx)) {
                        Some(opened) => opened.await,
                        None => false,
                    };
                    started_in_app.set(Some(if initialized && opened {
                        Ok(())
                    } else {
                        Err(io::Error::other(
                            "Local application services or the main window could not start",
                        ))
                    }));
                    if !opened {
                        cx.update(|cx| cx.quit());
                        return;
                    }
                }
                Request::External(path) => {
                    let result = open_external(path, OpenOrigin::Cold, cx).await;
                    started_in_app.set(Some(result.map_err(io::Error::from)));
                    if result.is_err() {
                        cx.update(|cx| cx.quit());
                        return;
                    }
                }
            }
            // Serial dispatch keeps a cold or warm activation pending until
            // its validated identity has been opened or rejected by the host.
            while let Ok(mut activation) = requests.recv().await {
                let deadline = activation.deadline;
                let result = match std::mem::replace(&mut activation.request, Request::Normal) {
                    Request::Normal => {
                        let opened = cx.update(|cx| {
                            check_warm_activation(cx, Some(deadline))?;
                            focus_startup_window(cx).ok_or(Failure::Unavailable)
                        });
                        match opened {
                            Ok(opened) => opened.await.then_some(()).ok_or(Failure::Unavailable),
                            Err(error) => Err(error),
                        }
                    }
                    Request::External(path) => {
                        open_external(path, OpenOrigin::Warm(deadline), cx).await
                    }
                };
                activation.complete(result);
            }
        })
        .detach();
    });
    drop(instance);
    started
        .take()
        .unwrap_or_else(|| Err(io::Error::other("Archeion closed during startup")))
}

/// The Windows appearance, or controlled values in an isolated test.
fn read_system() -> io::Result<SystemAppearance> {
    #[cfg(all(test, feature = "native-tests"))]
    if let Some(appearance) = tests::system_appearance()? {
        return Ok(appearance);
    }
    SystemAppearance::read()
}

fn retire_window(cx: &mut App, closed: WindowId) {
    Appearance::window_closed(closed, cx);
    let host = cx.global_mut::<Host>();
    host.windows
        .retain(|_, handle| handle.window_id() != closed);
    host.readers
        .retain(|_, handle| handle.is_none_or(|handle| handle.window_id() != closed));
    if host
        .archive_drop
        .as_ref()
        .is_some_and(|(owner, _)| *owner == closed)
    {
        host.archive_drop = None;
    }
    if host
        .deferred_close
        .as_ref()
        .is_some_and(|close| close.window.window_id() == closed)
    {
        host.deferred_close = None;
    }
    host.release_if_unused();
}

fn window_closed(cx: &mut App, closed: WindowId) {
    retire_window(cx, closed);
    settle(cx);
}

/// Releases what closed or failed windows no longer need and exits once
/// nothing remains.
fn settle(cx: &mut App) {
    cx.global_mut::<Host>().release_if_unused();
    // Watching ends with the Library window that needed it.
    library::sync(cx);
    quit_if_settled(cx);
}

fn quit_if_settled(cx: &mut App) {
    let host = cx.global::<Host>();
    if host.exiting
        && !host.placement_busy
        && host.archive_work == 0
        && host.window_count() == 0
        && cx.windows().is_empty()
    {
        cx.quit();
    }
}

fn track_native_close(window: &Window, cx: &App, main: Option<Rc<Geometry>>) {
    let id = window.window_handle().window_id();
    window.on_window_should_close(cx, move |window, cx| {
        let host = cx.global::<Host>();
        if host.picker_owner == Some(id) {
            return false;
        }
        if host.placement_busy && (main.is_some() || host.window_count() == 1) {
            defer_close_for_write(window.window_handle(), cx);
            return false;
        }
        if host
            .deferred_close
            .as_ref()
            .is_some_and(|close| close.window.window_id() == id)
        {
            cx.global_mut::<Host>().deferred_close = None;
        }
        if let Some(geometry) = &main
            && !prepare_main_close(geometry, window, cx)
        {
            return false;
        }
        file_input::release_epub_drop(window, cx);
        let resume = resumes_startup(id, cx);
        // WM_CLOSE can destroy the HWND before GPUI reports logical closure.
        retire_window(cx, id);
        if resume {
            cx.global_mut::<Host>().exiting = false;
            // The pending Main keeps the closing window's later
            // notification from exiting. A failure settles in `open`.
            match open(WindowKind::Main, None, cx) {
                Some(opened) => opened.detach(),
                None => settle(cx),
            }
        }
        true
    });
}

/// Closing Archive Manager before the Library has opened completes startup
/// with the usable last archive, if there is one; otherwise Archeion exits
/// without a Library (ARC-008, DAM-010).
fn resumes_startup(closing: WindowId, cx: &App) -> bool {
    let host = cx.global::<Host>();
    !host.launched
        && host
            .windows
            .get(&WindowKind::ArchiveManager)
            .is_some_and(|manager| manager.window_id() == closing)
        && host
            .services
            .as_ref()
            .is_ok_and(|services| services.archives.active.is_some())
}

/// The window a normal launch presents: the Library with the usable last
/// archive when the startup preference asks for it, otherwise Archive
/// Manager (ARC-006). Without preferences, Main reports the failure.
fn startup_destination(cx: &App) -> WindowKind {
    match &cx.global::<Host>().services {
        Ok(services)
            if services.preferences.startup_behavior == StartupBehavior::OpenLastArchive
                && services.archives.active.is_some() =>
        {
            WindowKind::Main
        }
        Ok(_) => WindowKind::ArchiveManager,
        Err(_) => WindowKind::Main,
    }
}

fn start_text_scale(cx: &mut App) {
    let (scale, changes) = match TextScale::observe() {
        Ok(observer) => observer,
        Err(error) => {
            eprintln!("Could not observe Windows text size: {error}");
            return;
        }
    };
    cx.global_mut::<Host>().text_scale = scale.factor();
    let task = cx.spawn(async move |cx| {
        while changes.recv().await.is_ok() {
            let factor = scale.factor();
            cx.update(|cx| {
                let host = cx.global_mut::<Host>();
                if host.text_scale == factor {
                    return;
                }
                host.text_scale = factor;
                let windows: Vec<_> = host
                    .windows
                    .values()
                    .copied()
                    .chain(host.readers.values().filter_map(|reader| *reader))
                    .collect();
                for handle in windows {
                    handle
                        .update(cx, |_, window, _| apply_text_scale(window, factor))
                        .ok();
                }
            });
        }
    });
    cx.global_mut::<Host>().text_scale_task = Some(task);
}

fn apply_text_scale(window: &mut Window, factor: f32) {
    window.set_rem_size(gpui::px(16.0 * factor));
    window.refresh();
}

fn open_website(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(&owner) = cx.global::<Host>().windows.get(&WindowKind::About) else {
        return;
    };
    if cx.global::<Host>().closing()
        || cx.global::<Host>().website_owner.is_some()
        || owner.window_id() != id
    {
        return;
    }
    cx.global_mut::<Host>().website_owner = Some(id);
    cx.spawn(async move |cx| {
        let accepted = cx.update(|cx| {
            let host = cx.global::<Host>();
            if host.closing()
                || host.windows.get(&WindowKind::About) != Some(&owner)
                || !owner
                    .update(cx, |view, _, cx| view.begin_website(cx))
                    .unwrap_or(false)
            {
                finish_website(id, false, cx);
                return false;
            }
            true
        });
        if !accepted {
            return;
        }
        let result = cx
            .background_spawn(async {
                #[cfg(all(test, feature = "native-tests"))]
                if tests::wait_for_job("website")? {
                    return Ok(());
                }
                archeion::shell::open_confirmed_http("https://tommymoonn.github.io/archeion/")
            })
            .await;
        if let Err(error) = &result {
            eprintln!("Could not open the Archeion website: {error}");
        }
        cx.update(|cx| {
            finish_website(id, result.is_err(), cx);
        });
    })
    .detach();
}

fn finish_website(id: WindowId, failed: bool, cx: &mut App) {
    let host = cx.global_mut::<Host>();
    host.website_owner = None;
    if let Some(owner) = host.windows.get(&WindowKind::About).copied() {
        let failed = owner.window_id() == id && failed;
        let _ = owner.update(cx, |view, _, cx| view.finish_website(failed, cx));
    }
}

fn prepare_main_close(geometry: &Geometry, window: &mut Window, cx: &mut App) -> bool {
    let host = cx.global::<Host>();
    if host.placement_busy || host.placement_prompt {
        return false;
    }
    let Ok(services) = &host.services else {
        return true;
    };
    if !services.preferences.remember_window_placement {
        return true;
    }
    let placement = match geometry.changed_placement(window) {
        Ok(Some(placement)) if Some(placement) != services.preferences.window_placement => {
            placement
        }
        Ok(_) => return true,
        Err(error) => {
            report_main_placement_failure(window, cx, error);
            return false;
        }
    };
    let store = Arc::clone(&services.store);
    cx.global_mut::<Host>().placement_busy = true;
    defer_close_for_write(window.window_handle(), cx);
    project_settings(cx);
    let task = cx.background_spawn(async move {
        #[cfg(all(test, feature = "native-tests"))]
        tests::wait_for_placement_write_permission()?;
        let current = store.snapshot()?;
        if !current.values().remember_window_placement {
            return Ok(None);
        }
        current.update(PreferenceChange::WindowPlacement(Some(placement)))?;
        Ok(Some(placement))
    });
    let owner = window.window_handle();
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            cx.global_mut::<Host>().placement_busy = false;
            let success = result.is_ok();
            match result {
                Ok(saved) => {
                    if let Ok(services) = &mut cx.global_mut::<Host>().services {
                        services.preferences.remember_window_placement = saved.is_some();
                        services.preferences.window_placement = saved;
                    }
                }
                Err(error) => {
                    // Main cannot close while this write runs, so the owner is still open even
                    // when the close deadline already expired.
                    let _ = owner.update(cx, |_, window, cx| {
                        report_main_placement_failure(window, cx, error);
                    });
                }
            }
            project_settings(cx);
            complete_pending_close(cx, success);
            quit_if_settled(cx);
        });
    })
    .detach();
    false
}

fn report_main_placement_failure(window: &mut Window, cx: &mut App, error: io::Error) {
    eprintln!("Could not save Main window placement: {error}");
    cx.global_mut::<Host>().placement_prompt = true;
    project_settings(cx);
    let dialog = window.prompt(
        gpui::PromptLevel::Warning,
        "Could not save window placement",
        Some("Keep Archeion open to try again, or close this window and keep the last saved placement."),
        &[
            gpui::PromptButton::Cancel("Keep open".into()),
            gpui::PromptButton::Other("Close window".into()),
        ],
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            let close = matches!(dialog.await, Ok(1));
            cx.update(|window, cx| {
                cx.global_mut::<Host>().placement_prompt = false;
                if close {
                    retire_window(cx, window.window_handle().window_id());
                    window.remove_window();
                }
                project_settings(cx);
            })
            .ok();
        })
        .detach();
}

fn check_warm_activation(cx: &App, deadline: Option<Instant>) -> Result<(), Failure> {
    let host = cx.global::<Host>();
    if let Some(deadline) = deadline
        && (Instant::now() >= deadline || host.closing())
    {
        return Err(Failure::Unavailable);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum OpenOrigin {
    Cold,
    Warm(Instant),
    Selection(WindowHandle<HostWindow>),
}

impl OpenOrigin {
    fn check(self, cx: &App) -> Result<(), Failure> {
        match self {
            Self::Cold => Ok(()),
            Self::Warm(deadline) => check_warm_activation(cx, Some(deadline)),
            Self::Selection(owner)
                if !cx.global::<Host>().closing()
                    && cx.global::<Host>().windows.get(&WindowKind::Main) == Some(&owner) =>
            {
                Ok(())
            }
            Self::Selection(_) => Err(Failure::Unavailable),
        }
    }

    fn should_focus(self, cx: &mut App) -> bool {
        match self {
            Self::Selection(owner) => owner.is_active(cx) == Some(true),
            _ => true,
        }
    }
}

fn reuse_reader(identity: FileIdentity, origin: OpenOrigin, cx: &mut App) -> bool {
    let Some(&reader) = cx.global::<Host>().readers.get(&identity) else {
        return false;
    };
    // A pending Reader for the same file presents it once created.
    let Some(handle) = reader else {
        return true;
    };
    let focus = origin.should_focus(cx);
    handle
        .update(cx, |_, window, _| {
            if focus {
                window.activate_window();
            }
        })
        .is_ok()
}

async fn open_external(
    path: PathBuf,
    origin: OpenOrigin,
    cx: &mut AsyncApp,
) -> Result<(), Failure> {
    cx.update(|cx| origin.check(cx))?;
    let file = cx
        .background_spawn(async move { ExternalFile::open(path) })
        .await?;
    let identity = file.identity;
    if cx.update(|cx| {
        origin.check(cx)?;
        Ok(reuse_reader(identity, origin, cx))
    })? {
        return Ok(());
    }
    let source = cx
        .background_spawn(async move {
            let path = file.path.clone();
            Ok(StandaloneSource::new(path, file.into_publication()?))
        })
        .await?;
    let opening = cx.update(|cx| {
        origin.check(cx)?;
        // A selection and an instance request can inspect the same file concurrently.
        if reuse_reader(identity, origin, cx) {
            return Ok(None);
        }
        let title = source.title();
        let focus = origin.should_focus(cx);
        cx.global_mut::<Host>().readers.insert(identity, None);
        let opened = cx.open_window(
            WindowOptions {
                focus,
                titlebar: application_caption(),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title(&title);
                apply_text_scale(window, cx.global::<Host>().text_scale);
                let changes = cx.global::<Host>().appearance_changes.clone();
                if let Err(error) =
                    Geometry::install(window, false, READER_CAPTION.maximizable, None, changes)
                {
                    eprintln!("Could not set up the Reader window frame: {error}");
                }
                SystemAppearance::refresh(read_system, cx);
                Appearance::attach(window, cx);
                track_native_close(window, cx, None);
                cx.new(|cx| {
                    HostWindow::new(
                        WindowContent::Standalone(Box::new(source)),
                        request_window,
                        READER_CAPTION,
                        window,
                        cx,
                    )
                })
            },
        );
        Ok(Some((opened, focus)))
    })?;
    let Some((opened, focus)) = opening else {
        return Ok(());
    };
    let opened = opened.await;
    cx.update(|cx| match opened {
        Ok(handle) if !refresh_new_window(handle, cx) => {
            cx.global_mut::<Host>().readers.remove(&identity);
            settle(cx);
            Ok(())
        }
        Ok(handle) => {
            cx.global_mut::<Host>()
                .readers
                .insert(identity, Some(handle));
            if focus {
                cx.activate(true);
            }
            Ok(())
        }
        Err(error) => {
            cx.global_mut::<Host>().readers.remove(&identity);
            eprintln!("Could not open the standalone Reader window: {error:#}");
            settle(cx);
            Err(Failure::Window)
        }
    })
}

fn focus_startup_window(cx: &mut App) -> Option<Task<bool>> {
    let host = cx.global::<Host>();
    if host.services.is_err() {
        if let Some(opened) = open(WindowKind::Main, None, cx) {
            opened.detach();
        }
        return None;
    }
    let destination = [WindowKind::Main, WindowKind::ArchiveManager]
        .into_iter()
        .find(|kind| host.windows.contains_key(kind) || host.opening.contains(kind))
        .unwrap_or_else(|| startup_destination(cx));
    open(destination, None, cx)
}

/// Opens or activates the window for `kind`. Returns `None` when the host
/// refuses; otherwise the task resolves to whether the window is open or
/// pending. A failure settles the host, so dropping the task does not
/// abandon it.
fn open(kind: WindowKind, display_id: Option<DisplayId>, cx: &mut App) -> Option<Task<bool>> {
    let host = cx.global::<Host>();
    if host.closing() || (kind != WindowKind::Main && host.services.is_err()) {
        return None;
    }
    if host.opening.contains(&kind) {
        return Some(Task::ready(true));
    }
    if let Some(handle) = host.windows.get(&kind).copied()
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return Some(Task::ready(true));
    }

    let text_scale = cx.global::<Host>().text_scale;
    let (window_bounds, window_min_size) = match utility_size(kind, text_scale) {
        Some((initial, minimum)) => (
            Some(WindowBounds::Windowed(Bounds::centered(
                display_id, initial, cx,
            ))),
            Some(minimum),
        ),
        None => (None, None),
    };
    let options = WindowOptions {
        display_id,
        window_bounds,
        window_min_size,
        titlebar: application_caption(),
        ..Default::default()
    };
    let caption = caption(kind);
    let drop_bounds = views::EpubDropBounds::default();
    let content_bounds = Rc::clone(&drop_bounds);
    // GPUI builds the window on a later turn. The content reads the host
    // then, so nothing published in between is lost.
    let opened = cx.open_window(options, move |window, cx| {
        window.set_window_title(kind.title());
        let host = cx.global::<Host>();
        apply_text_scale(window, host.text_scale);
        let main = kind == WindowKind::Main;
        let saved = host
            .services
            .as_ref()
            .ok()
            .and_then(|services| services.preferences.window_placement)
            .filter(|_| main);
        let content = window_content(kind, content_bounds, host);
        let changes = host.appearance_changes.clone();
        let geometry = match Geometry::install(window, main, caption.maximizable, saved, changes) {
            Ok(geometry) => main.then_some(geometry),
            Err(error) => {
                eprintln!(
                    "Could not set up the {} window frame: {error}",
                    kind.title()
                );
                None
            }
        };
        SystemAppearance::refresh(read_system, cx);
        Appearance::attach(window, cx);
        track_native_close(window, cx, geometry);
        cx.new(|cx| HostWindow::new(content, request_window, caption, window, cx))
    });
    cx.global_mut::<Host>().opening.insert(kind);
    let (opened_tx, opened_rx) = async_channel::bounded(1);
    cx.spawn(async move |cx| {
        let opened = opened.await;
        let open = cx.update(|cx| finish_open(kind, opened, drop_bounds, cx));
        opened_tx.try_send(open).ok();
    })
    .detach();
    Some(cx.spawn(async move |_| opened_rx.recv().await.unwrap_or(false)))
}

/// The shared title bar replaces the visible Windows caption (LAY-001).
fn application_caption() -> Option<TitlebarOptions> {
    Some(TitlebarOptions {
        appears_transparent: true,
        ..Default::default()
    })
}

/// The caption of each window, as its native frame supports it. The main
/// window and the larger utilities maximize; Archive Manager and About are
/// compact utilities that do not, as in the reference (SYS-001, LAY-004).
fn caption(kind: WindowKind) -> Caption {
    let (bar, maximizable) = match kind {
        WindowKind::Main => (TitleBar::Main, true),
        WindowKind::Settings | WindowKind::ThemeManager => (TitleBar::Utility, true),
        WindowKind::ArchiveManager | WindowKind::About => (TitleBar::Utility, false),
    };
    Caption {
        bar,
        maximizable,
        command: caption_command,
    }
}

const READER_CAPTION: Caption = Caption {
    bar: TitleBar::Main,
    maximizable: true,
    command: caption_command,
};

/// Performs an accessible caption button's command as the window's system
/// menu does, so it has the frame's capabilities and its close handling.
fn caption_command(command: CaptionCommand, window: &mut Window, _: &mut App) {
    let command = match command {
        CaptionCommand::Minimize => SC_MINIMIZE,
        CaptionCommand::Maximize => SC_MAXIMIZE,
        CaptionCommand::Restore => SC_RESTORE,
        CaptionCommand::Close => SC_CLOSE,
    };
    if let Err(error) = Geometry::system_command(window, command) {
        eprintln!("Could not run the caption command: {error}");
    }
}

/// The initial and smallest client size of a compact utility window, in
/// logical pixels; `None` keeps the platform's default. Archive Manager
/// starts at the reference 860 × 620, enlarged with Windows text size so its
/// catalog and task still sit side by side; the frame then fits it to the
/// monitor's work area. Below its minimum the catalog and task would no
/// longer fit even stacked with a usable list (DAM-002, LAY-004, LAY-015).
fn utility_size(kind: WindowKind, text_scale: f32) -> Option<(Size<Pixels>, Size<Pixels>)> {
    match kind {
        WindowKind::ArchiveManager => Some((
            size(px(860. * text_scale), px(620. * text_scale)),
            size(px(480.), px(420.)),
        )),
        _ => None,
    }
}

/// The content for a new `kind` window. Services never change after startup
/// and `open` refuses every other window without them, so only Main
/// presents the startup failure.
fn window_content(
    kind: WindowKind,
    drop_bounds: views::EpubDropBounds,
    host: &Host,
) -> WindowContent {
    let Ok(services) = &host.services else {
        return WindowContent::StartupFailed;
    };
    match kind {
        WindowKind::Main => WindowContent::Workspace {
            archive: archives::presented(&services.archives),
            live_refresh_paused: library::paused(&services.archives),
            retry: library::retry,
            rescan: library::rescan,
            input: file_input::request_file_input,
            drop_bounds,
            input_busy: host.file_input_owner.is_some(),
        },
        WindowKind::Settings => WindowContent::Settings {
            startup: match services.preferences.startup_behavior {
                StartupBehavior::OpenLastArchive => "Open last archive",
                StartupBehavior::ShowArchiveManager => "Show Archive Manager",
            },
            scan_on_startup: services.preferences.scan_on_startup,
            remember_placement: services.preferences.remember_window_placement,
            placement_busy: host.placement_busy || host.placement_prompt,
            placement_error: host.placement_error,
            change_window_setting,
        },
        WindowKind::ArchiveManager => {
            WindowContent::ArchiveManager(services.archives.store.clone())
        }
        WindowKind::ThemeManager => WindowContent::ThemeManager,
        WindowKind::About => WindowContent::About {
            version: env!("CARGO_PKG_VERSION"),
            open_website,
            website_busy: host.website_owner.is_some(),
        },
    }
}

/// Applies what changed after GPUI built `handle` and before the host
/// registered it, which no publication could reach. Returns false when the
/// window already closed; its close found nothing to retire.
fn refresh_new_window(handle: WindowHandle<HostWindow>, cx: &mut App) -> bool {
    let scale = cx.global::<Host>().text_scale;
    handle
        .update(cx, |_, window, _| apply_text_scale(window, scale))
        .is_ok()
}

fn finish_open(
    kind: WindowKind,
    opened: gpui::Result<WindowHandle<HostWindow>>,
    drop_bounds: views::EpubDropBounds,
    cx: &mut App,
) -> bool {
    cx.global_mut::<Host>().opening.remove(&kind);
    match opened {
        Ok(handle) if !refresh_new_window(handle, cx) => {
            settle(cx);
            false
        }
        Ok(handle) => {
            let host = cx.global_mut::<Host>();
            host.windows.insert(kind, handle);
            host.launched |= kind == WindowKind::Main;
            // A startup failure presents no Library to drop into.
            let usable = host.services.is_ok();
            if kind == WindowKind::Main {
                if usable {
                    file_input::track_epub_drop(handle, drop_bounds, cx);
                }
                archives::publish_active(cx);
                library::sync(cx);
            }
            if kind == WindowKind::ArchiveManager {
                archives::attach(handle, cx);
            }
            if kind == WindowKind::Settings {
                project_settings(cx);
            }
            cx.activate(true);
            true
        }
        Err(error) => {
            eprintln!("Could not open {}: {error:#}", kind.title());
            settle(cx);
            false
        }
    }
}

/// Opens a window that a control or command in `window` asked for. A window
/// that is closing refuses, so its controls and shortcuts cannot outlive it
/// (CMD-002). Returns whether the window is open or pending.
fn request_window(kind: WindowKind, window: &mut Window, cx: &mut App) -> bool {
    let retiring = cx
        .global::<Host>()
        .deferred_close
        .as_ref()
        .is_some_and(|close| close.window == window.window_handle());
    let opened = !retiring
        && open(kind, window.display(cx).map(|display| display.id()), cx)
            .map(Task::detach)
            .is_some();
    #[cfg(all(test, feature = "native-tests"))]
    tests::record_activation(&format!("open-{}", kind.title()));
    opened
}

fn change_window_setting(action: WindowSetting, cx: &mut App) {
    #[cfg(all(test, feature = "native-tests"))]
    tests::record_activation("window-setting");
    let host = cx.global::<Host>();
    if host.placement_busy || host.placement_prompt {
        return;
    }
    let Ok(services) = &host.services else {
        return;
    };
    let (remember, change) = match action {
        WindowSetting::ToggleRemember => {
            let remember = !services.preferences.remember_window_placement;
            (
                remember,
                PreferenceChange::RememberWindowPlacement(remember),
            )
        }
        WindowSetting::Reset => (false, PreferenceChange::Reset(PreferenceGroup::Window)),
    };
    let store = Arc::clone(&services.store);
    let host = cx.global_mut::<Host>();
    host.placement_busy = true;
    host.placement_error = None;
    cx.defer(project_settings);
    let task = cx.background_spawn(async move {
        #[cfg(all(test, feature = "native-tests"))]
        tests::wait_for_placement_write_permission()?;
        store.update(change)
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let host = cx.global_mut::<Host>();
            host.placement_busy = false;
            let saved = result.is_ok();
            let error = match result {
                Ok(_) => {
                    if let Ok(services) = &mut host.services {
                        services.preferences.remember_window_placement = remember;
                        if !remember {
                            services.preferences.window_placement = None;
                        }
                    }
                    if action == WindowSetting::Reset
                        && let Some(main) = host.windows.get(&WindowKind::Main).copied()
                        && let Ok(Err(error)) = main.update(cx, |_, window, _| Geometry::reset(window))
                    {
                        eprintln!("Could not reset Main window geometry: {error}");
                        Some("Window settings were reset. Reopen Archeion to use the default size and position.")
                    } else {
                        None
                    }
                }
                Err(error) => {
                    eprintln!("Could not update window settings: {error}");
                    Some("Could not save window settings. Try again.")
                }
            };
            cx.global_mut::<Host>().placement_error = error;
            project_settings(cx);
            complete_pending_close(cx, saved);
            quit_if_settled(cx);
            #[cfg(all(test, feature = "native-tests"))]
            tests::record_placement_write_completion();
        });
    }).detach();
}

fn complete_pending_close(cx: &mut App, saved: bool) {
    let host = cx.global_mut::<Host>();
    let Some(mut close) = host.deferred_close.take() else {
        return;
    };
    let owner = close.window;
    if saved {
        match owner.update(cx, |_, window, _| Geometry::request_close(window)) {
            Ok(Ok(())) => {
                close.deadline = None;
                cx.global_mut::<Host>().deferred_close = Some(close);
            }
            Ok(Err(error)) => eprintln!("Could not resume window close: {error}"),
            Err(_) => {}
        }
    } else if !host.placement_prompt
        && !host
            .windows
            .get(&WindowKind::Settings)
            .is_some_and(|settings| settings.window_id() == owner.window_id())
    {
        let _ = owner.update(cx, |_, window, cx| {
            let notice = window.prompt(
                gpui::PromptLevel::Warning,
                "Could not save window settings",
                Some("Archeion is still open. Open Settings to try again."),
                &[gpui::PromptButton::Ok("OK".into())],
                cx,
            );
            window
                .spawn(cx, async move |_| {
                    let _ = notice.await;
                })
                .detach();
        });
    }
}

fn defer_close_for_write(window: AnyWindowHandle, cx: &mut App) {
    // A resumed close keeps its deferral without a deadline; a new write must restart the timer.
    if cx
        .global::<Host>()
        .deferred_close
        .as_ref()
        .is_some_and(|close| close.deadline.is_some())
    {
        return;
    }
    #[cfg(all(test, feature = "native-tests"))]
    let wait = tests::close_write_wait(CLOSE_WRITE_WAIT);
    #[cfg(not(all(test, feature = "native-tests")))]
    let wait = CLOSE_WRITE_WAIT;
    let deadline = cx.background_executor().timer(wait);
    let task = cx.spawn(async move |cx| {
        deadline.await;
        cx.update(|cx| {
            cx.global_mut::<Host>().deferred_close = None;
            eprintln!("Window close timed out waiting for the preference write");
            let _ = window.update(cx, |_, window, cx| {
                let notice = window.prompt(
                    gpui::PromptLevel::Warning,
                    "Archeion is still saving window settings",
                    Some("Wait for the save to finish, then close Archeion again."),
                    &[gpui::PromptButton::Ok("OK".into())],
                    cx,
                );
                window
                    .spawn(cx, async move |_| {
                        let _ = notice.await;
                    })
                    .detach();
            });
        });
    });
    cx.global_mut::<Host>().deferred_close = Some(PendingClose {
        window,
        deadline: Some(task),
    });
}

fn project_settings(cx: &mut App) {
    let host = cx.global::<Host>();
    if let Some(settings) = host.windows.get(&WindowKind::Settings).copied()
        && let Ok(services) = &host.services
    {
        let remember = services.preferences.remember_window_placement;
        let busy = host.placement_busy || host.placement_prompt;
        let status = if host.placement_prompt {
            Some("Dismiss the window placement message to change these settings.")
        } else {
            host.placement_error
        };
        settings
            .update(cx, |view, _, cx| {
                view.set_placement_settings(remember, busy, status, cx)
            })
            .ok();
    }
}
