use std::{io, path::PathBuf};

use archeion::shell;
use domain::operation_targets::ArchiveTargets;
use gpui::{App, AppContext, AsyncApp, Window, WindowHandle};
use views::{EpubDropBounds, FileInput, FileInputResult, HostWindow, WindowKind};

use crate::native_drop::{self, Event};
use crate::native_input::{self, Picker};
use archeion::native_window::hwnd;

use super::{Host, OpenOrigin, open_external};

pub(super) fn track_epub_drop(owner: WindowHandle<HostWindow>, area: EpubDropBounds, cx: &mut App) {
    let Ok(Some(events)) = owner.update(cx, |view, window, cx| {
        match hwnd(window).and_then(|handle| native_drop::register(handle, area)) {
            Ok(events) => Some(events),
            Err(error) => {
                eprintln!("Could not register the EPUB drop target: {error}");
                view.disable_epub_drop(cx);
                None
            }
        }
    }) else {
        return;
    };
    let task = cx.spawn(async move |cx| {
        while let Ok(event) = events.recv().await {
            if cx
                .update(|cx| {
                    owner.update(cx, |view, window, cx| match event {
                        Event::Hover(hover) => view.update_epub_drop(hover, cx),
                        Event::Open(path) => {
                            request_file_input(FileInput::DropEpub(path), window, cx)
                        }
                    })
                })
                .is_err()
            {
                break;
            }
        }
    });
    cx.global_mut::<Host>().archive_drop = Some((owner.window_id(), task));
}

pub(super) fn release_epub_drop(window: &Window, cx: &mut App) {
    let registered = &mut cx.global_mut::<Host>().archive_drop;
    if !registered
        .as_ref()
        .is_some_and(|(owner, _)| *owner == window.window_handle().window_id())
    {
        return;
    }
    *registered = None;
    if let Err(error) = hwnd(window).and_then(native_drop::revoke) {
        eprintln!("Could not release the EPUB drop target: {error}");
    }
}

pub(super) fn request_file_input(input: FileInput, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    cx.spawn(async move |cx| {
        let Some((owner, folder)) = cx.update(|cx| {
            let host = cx.global::<Host>();
            if host.closing() || host.file_input_owner.is_some() {
                return None;
            }
            let owner = *host.windows.get(&WindowKind::Main)?;
            if owner.window_id() != id {
                return None;
            }
            let folder = owner
                .update(cx, |view, _, cx| view.begin_file_input(cx))
                .ok()
                .flatten()?;
            cx.global_mut::<Host>().file_input_owner = Some(id);
            Some((owner, folder))
        }) else {
            return;
        };
        let result = match input {
            FileInput::PickEpub | FileInput::PickFolder => {
                let kind = if matches!(input, FileInput::PickEpub) {
                    Picker::Epub
                } else {
                    Picker::Folder
                };
                pick_input(owner, kind, folder, cx).await
            }
            FileInput::DropEpub(path) => open_selected_epub(path, owner, cx).await,
            FileInput::PasteFolder => {
                cx.background_spawn(async {
                    match native_input::read_text() {
                        Ok(Some(text)) => validate_selected_folder(PathBuf::from(text)),
                        Ok(None) => {
                            FileInputResult::Failed("Copy a folder path before pasting.".into())
                        }
                        Err(error) => {
                            input_failure("Could not read the clipboard. Try again.", &error)
                        }
                    }
                })
                .await
            }
            FileInput::CopyFolder => cx.update(|cx| {
                let Some(path) = folder else {
                    return FileInputResult::Cancelled;
                };
                let Some(path) = path.to_str() else {
                    return FileInputResult::Failed(
                        "This folder path cannot be copied as Unicode text.".into(),
                    );
                };
                let result = owner.update(cx, |_, window, _| {
                    native_input::copy_text(hwnd(window)?, path)
                });
                match result {
                    Ok(Ok(())) => FileInputResult::Copied,
                    Ok(Err(error)) => {
                        input_failure("Could not copy the folder path. Try again.", &error)
                    }
                    Err(_) => FileInputResult::Cancelled,
                }
            }),
            FileInput::OpenFolder => match folder {
                None => FileInputResult::Cancelled,
                Some(folder) => {
                    cx.background_spawn(async move {
                        match ArchiveTargets::open(&folder)
                            .and_then(|_authorized| shell::open_folder(&folder))
                        {
                            Ok(()) => FileInputResult::Opened,
                            Err(error) => {
                                input_failure("Could not open this folder in Explorer.", &error)
                            }
                        }
                    })
                    .await
                }
            },
        };
        cx.update(|cx| {
            let host = cx.global_mut::<Host>();
            host.file_input_owner = None;
            if let Some(current) = host.windows.get(&WindowKind::Main).copied() {
                let result = if current == owner {
                    result
                } else {
                    FileInputResult::Cancelled
                };
                let _ = current.update(cx, |view, _, cx| view.finish_file_input(result, cx));
            }
        });
    })
    .detach();
}

async fn pick_input(
    owner: WindowHandle<HostWindow>,
    kind: Picker,
    folder: Option<PathBuf>,
    cx: &mut AsyncApp,
) -> FileInputResult {
    #[cfg(all(test, feature = "native-tests"))]
    if let Some(scripted) = super::tests::scripted_pick() {
        return match scripted {
            Ok(Some(path)) if matches!(kind, Picker::Epub) => {
                open_selected_epub(path, owner, cx).await
            }
            Ok(Some(path)) => validate_selected_folder(path),
            Ok(None) => FileInputResult::Cancelled,
            Err(error) => input_failure("Could not open the Windows picker. Try again.", &error),
        };
    }
    let handle = cx.update(|cx| {
        let hwnd = owner
            .update(cx, |_, window, _| hwnd(window).map(|hwnd| hwnd as isize))
            .map_err(io::Error::other)??;
        // One Windows picker at a time; another window's picker keeps its
        // claim, so neither window can close under its picker.
        if cx.global::<Host>().picker_owner.is_some() {
            return Err(io::Error::other("Another picker is open"));
        }
        cx.global_mut::<Host>().picker_owner = Some(owner.window_id());
        Ok::<_, io::Error>(hwnd)
    });
    let selection = match handle {
        Ok(handle) => {
            let result = native_input::pick(handle, kind, folder).await;
            cx.update(|cx| super::archives::release_picker(owner.window_id(), cx));
            result
        }
        Err(error) => Err(error),
    };
    match (selection, kind) {
        (Ok(None), _) => FileInputResult::Cancelled,
        (Ok(Some(path)), Picker::Epub) => open_selected_epub(path, owner, cx).await,
        (Ok(Some(path)), Picker::Folder) => {
            cx.background_spawn(async move { validate_selected_folder(path) })
                .await
        }
        (Err(error), _) => input_failure("Could not open the Windows picker. Try again.", &error),
    }
}

fn validate_selected_folder(path: PathBuf) -> FileInputResult {
    match ArchiveTargets::open(&path) {
        Ok(_) => FileInputResult::Folder(path),
        Err(error) => input_failure(
            "Choose an existing folder that Archeion can access.",
            &error,
        ),
    }
}

async fn open_selected_epub(
    path: PathBuf,
    owner: WindowHandle<HostWindow>,
    cx: &mut AsyncApp,
) -> FileInputResult {
    match open_external(path, OpenOrigin::Selection(owner), cx).await {
        Ok(()) => FileInputResult::Opened,
        Err(error) => FileInputResult::Failed(io::Error::from(error).to_string()),
    }
}

fn input_failure(message: &'static str, error: &io::Error) -> FileInputResult {
    eprintln!(
        "{message} ({:?}, OS status {:?})",
        error.kind(),
        error.raw_os_error()
    );
    FileInputResult::Failed(message.into())
}
