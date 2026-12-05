use std::{cell::Cell, collections::HashMap, io, path::PathBuf, rc::Rc, time::Instant};

use domain::preferences::{Preferences, PreferencesStore, StartupBehavior};
use gpui::{App, AppContext, AsyncApp, Global, Window, WindowHandle, WindowId, WindowOptions};
use views::{HostWindow, StandaloneSource, WindowContent, WindowKind};

use crate::activation::{ExternalFile, Failure, FileIdentity, Request};
use crate::instance::{Instance, Launch};

#[cfg(test)]
mod tests;

struct Services {
    _store: PreferencesStore,
    preferences: Preferences,
}

struct Host {
    services: Result<Services, io::Error>,
    windows: HashMap<WindowKind, WindowHandle<HostWindow>>,
    readers: HashMap<FileIdentity, Option<WindowHandle<HostWindow>>>,
}

impl Global for Host {}

pub(crate) fn run(
    identity: &str,
    request: Request,
    open_preferences: impl FnOnce() -> io::Result<PreferencesStore> + Send + 'static,
) -> io::Result<()> {
    let Launch::Primary(instance, requests) = Instance::acquire(identity, &request)? else {
        return Ok(());
    };
    let started = Rc::new(Cell::new(None));
    let started_in_app = Rc::clone(&started);
    gpui_platform::application().run(move |cx| {
        let services = cx.background_spawn(async move {
            let store = open_preferences()?;
            let preferences = store.read()?;
            Ok(Services {
                _store: store,
                preferences,
            })
        });
        cx.on_window_closed(retire_window).detach();
        cx.spawn(async move |cx| {
            let services = services.await;
            let initialized = services.is_ok();
            if let Err(error) = &services {
                eprintln!("Archeion preferences initialization failed: {error}");
            }
            cx.update(|cx| {
                cx.set_global(Host {
                    services,
                    windows: HashMap::new(),
                    readers: HashMap::new(),
                });
            });
            match request {
                Request::Normal => {
                    // With no selected archive, Archive Manager owns normal startup.
                    let destination = if initialized {
                        WindowKind::ArchiveManager
                    } else {
                        WindowKind::Main
                    };
                    let opened = cx.update(|cx| open(destination, cx));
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
                    let result = open_external(path, None, cx).await;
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
                    Request::Normal => cx.update(|cx| {
                        check_warm_activation(cx, Some(deadline))?;
                        focus_startup_window(cx)
                            .then_some(())
                            .ok_or(Failure::Unavailable)
                    }),
                    Request::External(path) => open_external(path, Some(deadline), cx).await,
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

fn retire_window(cx: &mut App, closed: WindowId) {
    let host = cx.global_mut::<Host>();
    host.windows
        .retain(|_, handle| handle.window_id() != closed);
    host.readers
        .retain(|_, handle| handle.is_none_or(|handle| handle.window_id() != closed));
}

fn track_native_close(window: &Window, cx: &App) {
    let id = window.window_handle().window_id();
    window.on_window_should_close(cx, move |_, cx| {
        // WM_CLOSE can destroy the HWND before GPUI reports logical closure.
        retire_window(cx, id);
        true
    });
}

fn check_warm_activation(cx: &App, deadline: Option<Instant>) -> Result<(), Failure> {
    // GPUI has scheduled quit when the last window closes. An already queued
    // activation or an EPUB inspection can finish before Windows delivers it.
    let host = cx.global::<Host>();
    if let Some(deadline) = deadline
        && (Instant::now() >= deadline
            || (host.windows.is_empty() && host.readers.values().all(Option::is_none)))
    {
        return Err(Failure::Unavailable);
    }
    Ok(())
}

async fn open_external(
    path: PathBuf,
    deadline: Option<Instant>,
    cx: &mut AsyncApp,
) -> Result<(), Failure> {
    cx.update(|cx| check_warm_activation(cx, deadline))?;
    let file = cx
        .background_spawn(async move { ExternalFile::open(path) })
        .await?;
    let identity = file.identity;
    if cx.update(|cx| {
        check_warm_activation(cx, deadline)?;
        let current = cx
            .global::<Host>()
            .readers
            .get(&identity)
            .copied()
            .flatten();
        Ok(current.is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        }))
    })? {
        return Ok(());
    }
    let source = cx
        .background_spawn(async move {
            let path = file.path.clone();
            Ok(StandaloneSource::new(path, file.into_publication()?))
        })
        .await?;
    cx.update(|cx| {
        check_warm_activation(cx, deadline)?;
        let title = source.title();
        cx.global_mut::<Host>().readers.insert(identity, None);
        let opened = cx.open_window(WindowOptions::default(), |window, cx| {
            window.set_window_title(&title);
            track_native_close(window, cx);
            cx.new(|cx| {
                HostWindow::new(
                    WindowContent::Standalone(Box::new(source)),
                    request_window,
                    window,
                    cx,
                )
            })
        });
        let readers = &mut cx.global_mut::<Host>().readers;
        match opened {
            Ok(handle) => {
                readers.insert(identity, Some(handle));
                cx.activate(true);
                Ok(())
            }
            Err(error) => {
                readers.remove(&identity);
                eprintln!("Could not open the standalone Reader window: {error:#}");
                Err(Failure::Window)
            }
        }
    })
}

fn focus_startup_window(cx: &mut App) -> bool {
    let host = cx.global::<Host>();
    if host.services.is_err() {
        open(WindowKind::Main, cx);
        return false;
    }
    let destination =
        if host.windows.is_empty() || host.windows.contains_key(&WindowKind::ArchiveManager) {
            WindowKind::ArchiveManager
        } else {
            WindowKind::Main
        };
    open(destination, cx)
}

fn open(kind: WindowKind, cx: &mut App) -> bool {
    if let Some(handle) = cx.global::<Host>().windows.get(&kind).copied()
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return true;
    }

    let services = &cx.global::<Host>().services;
    let content = match (kind, services) {
        (WindowKind::Main, Ok(_)) => WindowContent::Workspace,
        (WindowKind::Main, Err(_)) => WindowContent::StartupFailed,
        (WindowKind::Settings, Ok(services)) => WindowContent::Settings {
            startup: match services.preferences.startup_behavior {
                StartupBehavior::OpenLastArchive => "Open last archive",
                StartupBehavior::ShowArchiveManager => "Show Archive Manager",
            },
            scan_on_startup: services.preferences.scan_on_startup,
        },
        (WindowKind::ArchiveManager, Ok(_)) => WindowContent::ArchiveManager,
        (WindowKind::ThemeManager, Ok(_)) => WindowContent::ThemeManager,
        (WindowKind::About, Ok(_)) => WindowContent::About(env!("CARGO_PKG_VERSION")),
        (_, Err(_)) => return false,
    };
    match cx.open_window(WindowOptions::default(), |window, cx| {
        window.set_window_title(kind.title());
        track_native_close(window, cx);
        cx.new(|cx| HostWindow::new(content, request_window, window, cx))
    }) {
        Ok(handle) => {
            cx.global_mut::<Host>().windows.insert(kind, handle);
            cx.activate(true);
            true
        }
        Err(error) => {
            eprintln!("Could not open {}: {error:#}", kind.title());
            false
        }
    }
}

fn request_window(kind: WindowKind, cx: &mut App) {
    open(kind, cx);
}
