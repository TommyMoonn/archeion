use std::{cell::Cell, collections::HashMap, io, rc::Rc};

use domain::preferences::{Preferences, PreferencesStore, StartupBehavior};
use gpui::{App, AppContext, Global, WindowHandle, WindowOptions};
use views::{HostWindow, WindowContent, WindowKind};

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
}

impl Global for Host {}

pub(crate) fn run(
    identity: &str,
    open_preferences: impl FnOnce() -> io::Result<PreferencesStore> + Send + 'static,
) -> io::Result<()> {
    let Launch::Primary(instance, requests) = Instance::acquire(identity)? else {
        return Ok(());
    };
    let started = Rc::new(Cell::new(false));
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
        cx.on_window_closed(|cx, closed| {
            cx.global_mut::<Host>()
                .windows
                .retain(|_, handle| handle.window_id() != closed);
        })
        .detach();
        cx.spawn(async move |cx| {
            let services = services.await;
            let initialized = services.is_ok();
            if let Err(error) = &services {
                eprintln!("Archeion preferences initialization failed: {error}");
            }
            let opened = cx.update(|cx| {
                cx.set_global(Host {
                    services,
                    windows: HashMap::new(),
                });
                // With no registry or selected archive, Archive Manager
                // owns startup. Open the main shell on a later request.
                let destination = if initialized {
                    WindowKind::ArchiveManager
                } else {
                    WindowKind::Main
                };
                if !open(destination, cx) {
                    cx.quit();
                    return false;
                }
                if initialized {
                    started_in_app.set(true);
                }
                true
            });
            if !opened {
                return;
            }
            while let Ok(request) = requests.recv().await {
                let accepted = cx.update(focus_startup_window);
                request.complete(accepted);
            }
        })
        .detach();
    });
    drop(instance);
    if started.get() {
        Ok(())
    } else {
        Err(io::Error::other(
            "Local application services or the main window could not start",
        ))
    }
}

fn focus_startup_window(cx: &mut App) -> bool {
    let host = cx.global::<Host>();
    // GPUI has scheduled quit when the last window closes. An already queued
    // activation can run before Windows delivers that quit.
    if host.windows.is_empty() {
        return false;
    }
    if host.services.is_err() {
        open(WindowKind::Main, cx);
        return false;
    }
    if host.windows.contains_key(&WindowKind::ArchiveManager) {
        return open(WindowKind::ArchiveManager, cx);
    }
    open(WindowKind::Main, cx)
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
