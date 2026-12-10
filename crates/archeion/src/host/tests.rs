use std::{
    ffi::OsStr,
    fs,
    io::Read,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    ptr::null_mut,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use domain::preferences::{Installation, WindowPlacement};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromWindow,
    },
    UI::{
        HiDpi::{
            AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
            SetThreadDpiAwarenessContext,
        },
        WindowsAndMessaging::{
            EnumWindows, GUITHREADINFO, GetGUIThreadInfo, GetTitleBarInfo, GetWindowRect,
            GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed,
            PostMessageW, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SMTO_ABORTIFHUNG, SPI_SETWORKAREA,
            SW_MINIMIZE, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageTimeoutW, SetWindowPos,
            ShowWindowAsync, TITLEBARINFO, WM_CLOSE, WM_KEYDOWN, WM_KEYUP, WM_SETTINGCHANGE,
            WM_SYSCOMMAND, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
        },
    },
};

use super::*;

mod accessibility;
mod appearance;
mod archives;
mod choices;
mod commands;
mod controls;
mod fonts;
mod icons;
mod layout;
mod loading;
mod menus;
mod outcomes;
mod overlays;
mod readiness;
mod scrolling;
mod selection;
mod text;
mod tooltips;
mod watching;

pub(super) use appearance::{start_appearance_commands, system_appearance};
pub(super) use icons::open_icon_specimen;

const TEST_ROOT: &str = "ARCHEION_HOST_TEST_ROOT";
const TEST_ID: &str = "ARCHEION_HOST_TEST_ID";
const TIMEOUT: Duration = Duration::from_secs(15);
const STARTUP_FAILURE: i32 = 17;

pub(super) fn wait_for_placement_write_permission() -> io::Result<()> {
    wait_for_job("placement-write").map(|_| ())
}

/// A test that must observe a deferred close outlast its own waits holds the
/// close deadline with `hold-close-deadline`.
pub(super) fn close_write_wait(wait: Duration) -> Duration {
    match std::env::var_os(TEST_ROOT).map(PathBuf::from) {
        Some(root) if root.join("hold-close-deadline").exists() => Duration::from_secs(3600),
        _ => wait,
    }
}

pub(super) fn wait_for_job(name: &str) -> io::Result<bool> {
    let Some(root) = std::env::var_os(TEST_ROOT).map(PathBuf::from) else {
        return Ok(false);
    };
    if !root.join(format!("hold-{name}")).exists() {
        return Ok(false);
    }
    fs::write(root.join(format!("{name}-started")), [])?;
    let resume = root.join(format!("resume-{name}"));
    let started = Instant::now();
    while !resume.exists() {
        if started.elapsed() >= TIMEOUT {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(true)
}

/// Counts every request a view delivers to its owner, including requests the
/// owner then refuses, so tests observe the control's own activation.
pub(super) fn record_activation(name: &str) {
    if let Some(root) = std::env::var_os(TEST_ROOT).map(PathBuf::from) {
        use std::io::Write;
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join(format!("{name}-activations")))
            .and_then(|mut log| log.write_all(b"."))
            .unwrap();
    }
}

/// A scripted Windows picker: `pick-folder` holds the path it returns,
/// `pick-cancel` dismisses it and `pick-fail` fails to show it. Each file is
/// consumed by one pick, and the pick is recorded as `picker-activations`.
pub(super) fn scripted_pick() -> Option<io::Result<Option<PathBuf>>> {
    let root = PathBuf::from(std::env::var_os(TEST_ROOT)?);
    record_activation("picker");
    let script = |name: &str| {
        let path = root.join(name);
        let text = fs::read_to_string(&path).ok()?;
        fs::remove_file(&path).ok()?;
        Some(text)
    };
    if let Some(folder) = script("pick-folder") {
        return Some(Ok(Some(PathBuf::from(folder))));
    }
    if script("pick-cancel").is_some() {
        return Some(Ok(None));
    }
    if script("pick-fail").is_some() {
        return Some(Err(io::Error::other("scripted picker failure")));
    }
    None
}

pub(super) fn record_placement_write_completion() {
    if let Some(root) = std::env::var_os(TEST_ROOT).map(PathBuf::from)
        && root.join("hold-placement-write").exists()
    {
        fs::write(root.join("placement-write-finished"), []).unwrap();
    }
}

#[test]
#[ignore = "child process entry point"]
fn child() {
    let root = PathBuf::from(std::env::var_os(TEST_ROOT).expect("isolated test root"));
    let identity = std::env::var(TEST_ID).expect("isolated instance identity");
    // libtest treats tokens after `--` as exact test filters. The first
    // selects this entry point and the remaining Windows argv are ours.
    let args = std::env::args_os().skip_while(|arg| arg != "--").skip(2);
    let result = Request::from_args(args).and_then(|request| {
        run(&identity, request, Installation::Development, move || {
            Ok(root)
        })
    });
    if let Err(error) = result {
        eprintln!("Standalone host: {error}");
        std::process::exit(STARTUP_FAILURE);
    }
}

/// Opens a probe window. GPUI opens windows asynchronously, so a failure
/// ends the probe process rather than leaving its parent waiting.
fn open_probe<V: gpui::Render>(
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> gpui::Entity<V> + 'static,
    cx: &mut App,
) -> Task<WindowHandle<V>> {
    let opened = cx.open_window(options, build);
    cx.spawn(async move |_| opened.await.expect("open the probe window"))
}

struct Process(Child);

fn child_command(entry: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args(["--ignored", "--exact", "--nocapture", "--", entry])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    command
}

#[test]
fn last_window_closes_after_an_accepted_preference_write() {
    let (root, identity, mut process, settings) = close_last_settings_during_write("shutdown");
    assert_eq!(process.windows(WindowKind::Settings.title()), [settings]);
    Process::spawn(root.path(), &identity).expect_error("Archeion is starting or closing");
    let released = Instant::now();
    fs::write(root.path().join("resume-placement-write"), []).unwrap();
    assert!(process.exit().success());
    let close_millis = released.elapsed().as_millis();
    let reopened = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    assert!(reopened.read().unwrap().remember_window_placement);
    eprintln!("pending placement write release to process exit: {close_millis} ms");
}

#[test]
fn last_window_close_times_out_without_abandoning_the_write() {
    let (root, _, mut process, settings) = close_last_settings_during_write("shutdown-timeout");
    let notice = wait_for("close timeout notice", || {
        process.windows("Warning").first().copied()
    });
    assert_eq!(process.windows(WindowKind::Settings.title()), [settings]);
    fs::write(root.path().join("resume-placement-write"), []).unwrap();
    let reopened = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    wait_for("held write completes after close times out", || {
        reopened
            .read()
            .unwrap()
            .remember_window_placement
            .then_some(())
    });
    assert_eq!(process.windows(WindowKind::Settings.title()), [settings]);
    invoke_ready_button(notice, "OK");
    wait_for("timeout notice dismissed", || {
        process.windows("Warning").is_empty().then_some(())
    });
    close(settings);
    assert!(process.exit().success());
}

#[test]
fn first_main_close_times_out_and_reports_a_late_placement_failure() {
    let root = tempfile::tempdir().unwrap();
    let identity = format!(
        "com.archeion.native.test.main-timeout.{}",
        std::process::id()
    );
    let store = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    store
        .update(PreferenceChange::RememberWindowPlacement(true))
        .unwrap();
    fs::write(root.path().join("hold-placement-write"), []).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let main = open_library(&process, root.path());
    let bounds = outer_bounds(main);
    let moved = RECT {
        left: bounds.left + 8,
        right: bounds.right + 8,
        ..bounds
    };
    move_for_test(main, moved);
    wait_for("new Main placement", || {
        (coordinates(outer_bounds(main)) == coordinates(moved)).then_some(())
    });
    close(main);
    wait_for("Main placement write started", || {
        root.path()
            .join("placement-write-started")
            .exists()
            .then_some(())
    });
    Process::spawn(root.path(), &identity).expect_error("Archeion is starting or closing");
    let notice = wait_for("first Main close timeout warning", || {
        process.windows("Warning").first().copied()
    });
    invoke_ready_button(notice, "OK");
    wait_for("Main timeout warning dismissed", || {
        process.windows("Warning").is_empty().then_some(())
    });
    let record = root
        .path()
        .join(Installation::Development.identity())
        .join("data/records/preferences.json");
    let good = fs::read(&record).unwrap();
    fs::write(&record, b"{broken").unwrap();
    fs::remove_file(root.path().join("hold-placement-write")).unwrap();
    fs::write(root.path().join("resume-placement-write"), []).unwrap();
    let failure = wait_for("late Main placement failure is reported", || {
        process.windows("Warning").first().copied()
    });
    assert_eq!(fs::read(&record).unwrap(), b"{broken");
    assert_eq!(process.windows(WindowKind::Main.title()), [main]);
    fs::write(&record, good).unwrap();
    invoke_ready_button(failure, "Keep open");
    // Main refuses to close until the dismissed prompt's callback clears its guard, which
    // follows the dialog window's destruction asynchronously.
    let status = wait_for("Main closes after its failure prompt settles", || {
        let status = process.0.try_wait().expect("child status");
        if status.is_none() {
            // SAFETY: The test owns this window; posting to a destroyed handle only fails.
            unsafe { PostMessageW(main, WM_CLOSE, 0, 0) };
        }
        status
    });
    assert!(status.success());
    assert!(
        store
            .read()
            .unwrap()
            .window_placement
            .is_some_and(|bounds| bounds.x == moved.left)
    );
}

fn close_last_settings_during_write(case: &str) -> (tempfile::TempDir, String, Process, HWND) {
    let root = tempfile::tempdir().unwrap();
    let identity = format!("com.archeion.native.test.{case}.{}", std::process::id());
    fs::write(root.path().join("hold-placement-write"), []).unwrap();
    let process = Process::spawn(root.path(), &identity);
    let (manager, main) = open_main(&process, root.path());
    invoke_ready_button(main, "Settings");
    let settings = wait_for("Settings window", || {
        process
            .windows(WindowKind::Settings.title())
            .first()
            .copied()
    });
    close(manager);
    close(main);
    wait_for("Settings is the only remaining window", || {
        (process.windows(WindowKind::Main.title()).is_empty()
            && process
                .windows(WindowKind::ArchiveManager.title())
                .is_empty())
        .then_some(())
    });
    toggle_ready_switch(settings, "Remember window size and position");
    wait_for("preference write entered its worker", || {
        root.path()
            .join("placement-write-started")
            .exists()
            .then_some(())
    });
    let mut result = 0;
    // SAFETY: The disposable child owns this window. A synchronous close
    // request proves the UI responds while its write is held.
    assert_ne!(
        unsafe {
            SendMessageTimeoutW(
                settings,
                WM_CLOSE,
                0,
                0,
                SMTO_ABORTIFHUNG,
                2000,
                &mut result,
            )
        },
        0
    );
    (root, identity, process, settings)
}

#[test]
fn settings_write_survives_closing_and_reopening_its_origin() {
    let root = tempfile::tempdir().unwrap();
    let identity = format!(
        "com.archeion.native.test.settings-lifetime.{}",
        std::process::id()
    );
    fs::write(root.path().join("hold-placement-write"), []).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let (manager, main) = open_main(&process, root.path());
    invoke_ready_button(main, "Settings");
    let settings = wait_for("first Settings window", || {
        process
            .windows(WindowKind::Settings.title())
            .first()
            .copied()
    });
    toggle_ready_switch(settings, "Remember window size and position");
    wait_for("preference write entered its worker", || {
        root.path()
            .join("placement-write-started")
            .exists()
            .then_some(())
    });
    close(settings);
    wait_for("first Settings window closed", || {
        process
            .windows(WindowKind::Settings.title())
            .is_empty()
            .then_some(())
    });
    invoke_ready_button(main, "Settings");
    let replacement = wait_for("replacement Settings window", || {
        process
            .windows(WindowKind::Settings.title())
            .first()
            .copied()
    });
    fs::write(root.path().join("resume-placement-write"), []).unwrap();
    let reopened = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    wait_for("accepted write settles after Settings reopens", || {
        reopened
            .read()
            .unwrap()
            .remember_window_placement
            .then_some(())
    });
    assert_eq!(process.windows(WindowKind::Settings.title()), [replacement]);
    close(replacement);
    close(manager);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn reopened_settings_shows_a_failure_after_its_origin_closed() {
    let root = tempfile::tempdir().unwrap();
    let identity = format!(
        "com.archeion.native.test.settings-failure.{}",
        std::process::id()
    );
    let store = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    store
        .update(PreferenceChange::ScanOnStartup(false))
        .unwrap();
    let record = root
        .path()
        .join(Installation::Development.identity())
        .join("data/records/preferences.json");
    let good = fs::read(&record).unwrap();
    fs::write(root.path().join("hold-placement-write"), []).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let (manager, main) = open_main(&process, root.path());
    invoke_ready_button(main, "Settings");
    let settings = wait_for("first Settings window", || {
        process
            .windows(WindowKind::Settings.title())
            .first()
            .copied()
    });
    toggle_ready_switch(settings, "Remember window size and position");
    wait_for("preference write started", || {
        root.path()
            .join("placement-write-started")
            .exists()
            .then_some(())
    });
    close(settings);
    wait_for("first Settings closed", || {
        process
            .windows(WindowKind::Settings.title())
            .is_empty()
            .then_some(())
    });
    fs::write(&record, b"{broken").unwrap();
    fs::write(root.path().join("resume-placement-write"), []).unwrap();
    wait_for("failed preference write settles before reopening", || {
        root.path()
            .join("placement-write-finished")
            .exists()
            .then_some(())
    });
    assert_eq!(fs::read(&record).unwrap(), b"{broken");
    fs::write(&record, good).unwrap();
    invoke_ready_button(main, "Settings");
    let replacement = wait_for("replacement Settings", || {
        process
            .windows(WindowKind::Settings.title())
            .first()
            .copied()
    });
    with_named_element(
        replacement,
        "Could not save window settings. Try again.",
        |_| Some(()),
    );
    close(replacement);
    close(manager);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn reopened_about_tracks_the_previous_window_operation_until_it_settles() {
    use windows::Win32::UI::Accessibility::{IUIAutomationInvokePattern, UIA_InvokePatternId};

    let root = tempfile::tempdir().unwrap();
    let identity = format!(
        "com.archeion.native.test.about-lifetime.{}",
        std::process::id()
    );
    fs::write(root.path().join("hold-website"), []).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let (manager, main) = open_main(&process, root.path());
    invoke_ready_button(main, "About Archeion");
    let about = wait_for("first About window", || {
        process.windows(WindowKind::About.title()).first().copied()
    });
    invoke_ready_button(about, "Open Archeion website");
    wait_for("website worker started", || {
        root.path().join("website-started").exists().then_some(())
    });
    close(about);
    wait_for("first About closed", || {
        process
            .windows(WindowKind::About.title())
            .is_empty()
            .then_some(())
    });
    invoke_ready_button(main, "About Archeion");
    let replacement = wait_for("replacement About", || {
        process.windows(WindowKind::About.title()).first().copied()
    });
    with_named_element(replacement, "Open Archeion website", |element| {
        assert!(
            unsafe {
                element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            }
            .is_err()
        );
        Some(())
    });
    fs::write(root.path().join("resume-website"), []).unwrap();
    with_named_element(replacement, "Open Archeion website", |element| {
        unsafe { element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
            .ok()
            .map(|_| ())
    });
    close(replacement);
    close(manager);
    close(main);
    assert!(process.exit().success());
}

impl Process {
    fn spawn(root: &Path, identity: &str) -> Self {
        Self::launch(root, identity, root, &[])
    }

    fn launch(root: &Path, identity: &str, cwd: &Path, args: &[&str]) -> Self {
        Self(
            child_command("host::tests::child")
                .args(args)
                .env(TEST_ROOT, root)
                .env(TEST_ID, identity)
                .current_dir(cwd)
                .spawn()
                .expect("launch native host test process"),
        )
    }

    fn exit(&mut self) -> ExitStatus {
        wait_for("host process exit", || {
            self.0.try_wait().expect("child status")
        })
    }

    fn expect_error(&mut self, message: &str) {
        let status = self.exit();
        let mut diagnostic = String::new();
        self.0
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut diagnostic)
            .unwrap();
        assert_eq!(status.code(), Some(STARTUP_FAILURE), "{diagnostic}");
        assert!(diagnostic.contains(message), "{diagnostic}");
    }

    fn windows(&self, title: &str) -> Vec<HWND> {
        let mut query = WindowQuery {
            pid: self.0.id(),
            title: OsStr::new(title).encode_wide().collect(),
            windows: Vec::new(),
        };
        // SAFETY: EnumWindows calls the procedure synchronously, while
        // query lives on this stack and is exclusively borrowed.
        unsafe {
            EnumWindows(
                Some(collect_window),
                (&mut query as *mut WindowQuery) as LPARAM,
            )
        };
        query.windows
    }
}

#[test]
fn external_epubs_launch_and_reuse_real_windows_without_opening_the_library() {
    use url::Url;

    let root = tempfile::tempdir().expect("isolated activation fixture");
    let cwd = root.path().join("Launcher directory");
    fs::create_dir(&cwd).unwrap();
    let identity = format!(
        "com.archeion.native.test.external.{}.{}",
        std::process::id(),
        root.path().file_name().unwrap().to_string_lossy()
    );
    let book = "A book 日本語.epub";
    let same_book = "a BOOK 日本語.EPUB";
    let other_book = "Second book.epub";
    let alias = "Hard link.epub";
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../domain/tests/fixtures/original.epub");
    let original = fs::read(fixture).unwrap();
    fs::write(cwd.join(book), &original).unwrap();
    fs::write(cwd.join(other_book), &original).unwrap();
    fs::hard_link(cwd.join(book), cwd.join(alias)).unwrap();
    fs::write(cwd.join("Malformed.epub"), b"not an EPUB").unwrap();
    fs::write(cwd.join("Other.txt"), &original).unwrap();
    fs::create_dir(cwd.join("Directory.epub")).unwrap();
    fs::File::create(cwd.join("Large.epub"))
        .unwrap()
        .set_len(epub::MAX_LOCAL_EPUB_BYTES + 1)
        .unwrap();

    let first_title = format!("{book} - Archeion Reader");
    let second_title = format!("{other_book} - Archeion Reader");
    let launch = |args: &[&str]| Process::launch(root.path(), &identity, &cwd, args);
    launch(&["Missing.epub"]).expect_error("could not find the EPUB");
    let absolute = cwd.join(book);
    let initial_args = ["--open-epub", absolute.to_str().unwrap()];
    let mut children = [
        Process::launch(root.path(), &identity, root.path(), &initial_args),
        Process::launch(root.path(), &identity, root.path(), &initial_args),
        Process::launch(root.path(), &identity, root.path(), &initial_args),
    ];
    let owner = wait_for("one cold standalone process", || {
        children
            .iter()
            .position(|child| child.windows(&first_title).len() == 1)
    });
    for (index, child) in children.iter_mut().enumerate() {
        if index != owner {
            assert!(child.exit().success());
        }
    }
    let owner = &mut children[owner];
    let first = wait_for("the cold standalone Reader", || {
        owner.windows(&first_title).first().copied()
    });
    assert!(owner.windows(WindowKind::Main.title()).is_empty());
    assert!(owner.windows(WindowKind::ArchiveManager.title()).is_empty());

    // SAFETY: The fixture owns this native Reader window.
    assert_ne!(unsafe { ShowWindowAsync(first, SW_MINIMIZE) }, 0);
    wait_for("the Reader to minimize", || {
        (unsafe { IsIconic(first) } != 0).then_some(())
    });
    assert!(launch(&[same_book]).exit().success());
    wait_for("case-equivalent activation to restore the Reader", || {
        (unsafe { IsIconic(first) } == 0).then_some(())
    });
    assert!(
        owner
            .windows(&format!("{same_book} - Archeion Reader"))
            .is_empty()
    );
    // The owner has a different CWD. Both forms must resolve in the launcher.
    let mut components = absolute.components();
    let Some(std::path::Component::Prefix(drive)) = components.next() else {
        panic!("fixture must be on a local drive");
    };
    let letter = match drive.kind() {
        std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => letter,
        _ => panic!("fixture must be on a local drive"),
    };
    let drive_relative = format!("{}:{book}", char::from(letter));
    let rooted: PathBuf = components.collect();
    assert!(launch(&[&drive_relative]).exit().success());
    assert!(launch(&[rooted.to_str().unwrap()]).exit().success());
    assert_eq!(owner.windows(&first_title), [first]);

    let url = Url::from_file_path(cwd.join(book)).unwrap();
    let mut duplicates = [launch(&[url.as_str()]), launch(&[alias])];
    let mut distinct = [launch(&[other_book]), launch(&[other_book])];
    for client in duplicates.iter_mut().chain(distinct.iter_mut()) {
        assert!(client.exit().success());
    }
    assert_eq!(owner.windows(&first_title), [first]);
    assert!(
        owner
            .windows(&format!("{alias} - Archeion Reader"))
            .is_empty()
    );
    let second = wait_for("the distinct standby Reader", || {
        let windows = owner.windows(&second_title);
        assert!(windows.len() <= 1);
        windows.first().copied()
    });
    assert_ne!(first, second);
    assert!(owner.windows(WindowKind::ArchiveManager.title()).is_empty());

    for (input, message) in [
        ("Missing.epub", "could not find the EPUB"),
        ("Directory.epub", "could not read the EPUB"),
        ("Large.epub", "no larger than 256 MiB"),
        ("Malformed.epub", "could not read the EPUB format"),
        ("Other.txt", "Choose one .epub file"),
        (r"\\server\share\book.epub", "Choose one .epub file"),
        (r"\\?\UNC\server\share\book.epub", "Choose one .epub file"),
        (r"\\.\C:\book.epub", "Choose one .epub file"),
        ("file://server/share/book.epub", "Choose one .epub file"),
        ("file:///C:/bad%zz.epub", "Choose one .epub file"),
        ("file:///C:/book.epub?remote=true", "Choose one .epub file"),
        ("https://example.invalid/book.epub", "Choose one .epub file"),
    ] {
        launch(&[input]).expect_error(message);
    }
    launch(&["--open-epub"]).expect_error("Choose one .epub file");
    assert_eq!(owner.windows(&first_title), [first]);
    assert_eq!(owner.windows(&second_title), [second]);
    assert!(owner.windows(WindowKind::Main.title()).is_empty());

    assert!(launch(&[]).exit().success());
    let manager = wait_for("the later Archive Manager", || {
        owner
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    let main = select_archive(owner, manager, root.path());
    close(first);
    wait_for("the first Reader to close", || {
        owner.windows(&first_title).is_empty().then_some(())
    });
    wait_for(
        "the closed Reader to release the original EPUB",
        || match fs::rename(cwd.join(book), cwd.join("Moved.epub")) {
            Ok(()) => Some(()),
            Err(error)
                if error.raw_os_error()
                    == Some(windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION as i32) =>
            {
                None
            }
            Err(error) => panic!("rename original EPUB: {error}"),
        },
    );
    fs::write(cwd.join(book), &original).unwrap();
    assert!(launch(&[book]).exit().success());
    let reopened = wait_for("the reopened Reader", || {
        owner.windows(&first_title).first().copied()
    });
    assert_eq!(owner.windows(WindowKind::Main.title()), [main]);
    close(main);
    wait_for("the main shell to close", || {
        owner
            .windows(WindowKind::Main.title())
            .is_empty()
            .then_some(())
    });
    assert!(launch(&[book]).exit().success());
    assert_eq!(owner.windows(&first_title), [reopened]);
    assert_eq!(owner.windows(&second_title), [second]);
    close(reopened);
    wait_for("the reopened Reader to close", || {
        owner.windows(&first_title).is_empty().then_some(())
    });
    // SAFETY: The test owns the HWND. The bounded synchronous call establishes
    // that the native last-window close was handled before relaunch.
    let mut result = 0;
    assert_ne!(
        unsafe { SendMessageTimeoutW(second, WM_CLOSE, 0, 0, SMTO_ABORTIFHUNG, 5000, &mut result) },
        0
    );
    let mut relaunch = launch(&[other_book]);
    assert!(owner.exit().success());
    // A secondary racing teardown may fail explicitly, or win a new primary.
    let relaunched = wait_for("explicit shutdown rejection or a new primary", || {
        if let Some(status) = relaunch.0.try_wait().unwrap() {
            assert_eq!(status.code(), Some(STARTUP_FAILURE));
            return Some(None);
        }
        relaunch.windows(&second_title).first().copied().map(Some)
    });
    if let Some(window) = relaunched {
        close(window);
        assert!(relaunch.exit().success());
    }
    assert_eq!(fs::read(cwd.join(book)).unwrap(), original);
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

struct WindowQuery {
    pid: u32,
    title: Vec<u16>,
    windows: Vec<HWND>,
}

unsafe extern "system" fn collect_window(window: HWND, query: LPARAM) -> i32 {
    // SAFETY: The caller passes a local, exclusive WindowQuery.
    let query = unsafe { &mut *(query as *mut WindowQuery) };
    let mut pid = 0;
    let mut title = [0; 256];
    // SAFETY: The callback receives a system-provided HWND, and both outputs
    // are writable local storage.
    let len = unsafe {
        GetWindowThreadProcessId(window, &mut pid);
        if pid != query.pid || IsWindowVisible(window) == 0 {
            return 1;
        }
        GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32) as usize
    };
    if title[..len] == query.title {
        query.windows.push(window);
    }
    1
}

fn wait_for<T>(description: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(result) = check() {
            return result;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        thread::sleep(Duration::from_millis(15));
    }
}

fn close(window: HWND) {
    assert_ne!(window, null_mut());
    // SAFETY: The test finds the windows of its own subprocess by PID.
    assert_ne!(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) }, 0);
}

fn press(window: HWND, key: usize) {
    // SAFETY: The test posts an ordinary key event to its own test window.
    unsafe {
        assert_ne!(PostMessageW(window, WM_KEYDOWN, key, 1), 0);
        assert_ne!(PostMessageW(window, WM_KEYUP, key, 1), 0);
    }
}

#[test]
fn main_window_recovers_and_remembers_normal_bounds_across_native_show_states() {
    // SAFETY: This test owns its worker thread and reads physical pixels.
    assert!(
        !unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
            .is_null()
    );
    let root = tempfile::tempdir().unwrap();
    let identity = format!("com.archeion.native.test.placement.{}", std::process::id());
    let store = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    store
        .update(PreferenceChange::ScanOnStartup(false))
        .unwrap();
    store
        .update(PreferenceChange::RememberWindowPlacement(true))
        .unwrap();
    let offscreen = WindowPlacement {
        x: -900_000,
        y: 900_000,
        width: 1000,
        height: 800,
        maximized: true,
    };
    store
        .update(PreferenceChange::WindowPlacement(Some(offscreen)))
        .unwrap();

    let mut owner = Process::spawn(root.path(), &identity);
    let (manager, main) = open_main(&owner, root.path());
    let default = wait_for("a visible native caption on a recovered Main", || {
        let mut caption = TITLEBARINFO {
            cbSize: std::mem::size_of::<TITLEBARINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: The test queries the live Main and provides writable title-bar info.
        let visible = unsafe { GetTitleBarInfo(main, &mut caption) } != 0
            && caption.rcTitleBar.bottom > caption.rcTitleBar.top;
        let bounds = outer_bounds(main);
        let work = work_area(main);
        let dpi = unsafe { GetDpiForWindow(main) };
        let mut frame = RECT {
            right: (1280 * dpi as i32 + 48) / 96,
            bottom: (800 * dpi as i32 + 48) / 96,
            ..Default::default()
        };
        // SAFETY: Windows adjusts a writable rectangle for the standard native frame.
        assert_ne!(
            unsafe {
                AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, 0, WS_EX_APPWINDOW, dpi)
            },
            0
        );
        let width = (frame.right - frame.left).min(work.right - work.left);
        let height = (frame.bottom - frame.top).min(work.bottom - work.top);
        let left = work.left + (work.right - work.left - width) / 2;
        let top = work.top + (work.bottom - work.top - height) / 2;
        // A visible window can still have GPUI's provisional bounds until the
        // host's queued placement runs. Wait for the intended native geometry.
        (visible && coordinates(bounds) == [left, top, left + width, top + height])
            .then_some(bounds)
    });
    assert_eq!(unsafe { IsZoomed(main) }, 0);
    assert_eq!(unsafe { IsIconic(main) }, 0);
    let initial_work = work_area(main);
    let oversized = RECT {
        left: initial_work.left + 12,
        right: initial_work.right + 180,
        ..default
    };
    move_for_test(main, oversized);
    wait_for("oversized Main with a reachable caption", || {
        let bounds = outer_bounds(main);
        // Windows can clamp the requested width to its native tracking limit.
        // The recovery case needs a reachable caption and a width beyond the work area.
        (bounds.left == oversized.left
            && bounds.top == oversized.top
            && bounds.right - bounds.left > initial_work.right - initial_work.left)
            .then_some(())
    });
    // SAFETY: Exercise the native work-area notification route without changing
    // the desktop for other apps. The message has no borrowed data.
    let mut result = 0;
    assert_ne!(
        unsafe {
            SendMessageTimeoutW(
                main,
                WM_SETTINGCHANGE,
                SPI_SETWORKAREA as usize,
                0,
                SMTO_ABORTIFHUNG,
                5000,
                &mut result,
            )
        },
        0
    );
    wait_for("live recovery fits the oversized Main", || {
        contains(initial_work, outer_bounds(main)).then_some(())
    });
    close(main);
    wait_for("recovered Main close", || {
        owner
            .windows(WindowKind::Main.title())
            .is_empty()
            .then_some(())
    });
    assert_eq!(store.read().unwrap().window_placement, Some(offscreen));
    close(manager);
    assert!(owner.exit().success());

    let mut owner = Process::spawn(root.path(), &identity);
    let (manager, main) = open_main(&owner, root.path());
    let before = work_area(main);
    let before_dpi = unsafe { GetDpiForWindow(main) };
    let work = other_work_area(before).unwrap_or(before);
    let moved = RECT {
        left: work.left + 12,
        top: work.top + 12,
        right: work.right - 12,
        bottom: work.bottom - 12,
    };
    wait_for("fitted Main before deliberate resize", || {
        (coordinates(outer_bounds(main)) == coordinates(default)).then_some(())
    });
    move_for_test(main, moved);
    wait_for("Main on the destination monitor", || {
        (coordinates(work_area(main)) == coordinates(work)).then_some(())
    });
    // Windows suggests a new physical extent on a DPI transition. Resize from
    // the new monitor to the bounds we will verify across restarts.
    let dpi = unsafe { GetDpiForWindow(main) };
    assert_ne!(dpi, 0);
    move_for_test(main, moved);
    wait_for("native resize", || {
        (coordinates(outer_bounds(main)) == coordinates(moved)).then_some(())
    });
    system_command(main, SC_MAXIMIZE);
    wait_for("native maximize", || {
        (unsafe { IsZoomed(main) } != 0).then_some(())
    });
    system_command(main, SC_MINIMIZE);
    wait_for("native minimize", || {
        (unsafe { IsIconic(main) } != 0).then_some(())
    });
    close(main);
    wait_for("Main close after placement is saved", || {
        owner
            .windows(WindowKind::Main.title())
            .is_empty()
            .then_some(())
    });
    assert_eq!(owner.windows(WindowKind::ArchiveManager.title()), [manager]);
    assert_eq!(
        store.read().unwrap().window_placement,
        Some(WindowPlacement {
            x: moved.left,
            y: moved.top,
            width: (moved.right - moved.left) as u32,
            height: (moved.bottom - moved.top) as u32,
            maximized: true,
        })
    );
    close(manager);
    assert!(owner.exit().success());

    let mut owner = Process::spawn(root.path(), &identity);
    let (manager, main) = open_main(&owner, root.path());
    wait_for("saved maximized state across restarts", || {
        (unsafe { IsZoomed(main) } != 0).then_some(())
    });
    assert_eq!(unsafe { IsIconic(main) }, 0);
    system_command(main, SC_RESTORE);
    wait_for("saved normal size and position on restore", || {
        (coordinates(outer_bounds(main)) == coordinates(moved)).then_some(())
    });
    let record = root
        .path()
        .join(Installation::Development.identity())
        .join("data/records/preferences.json");
    let good = fs::read(&record).unwrap();
    let unreadable = b"{broken";
    fs::write(&record, unreadable).unwrap();
    let new_bounds = RECT {
        left: moved.left + 6,
        right: moved.right + 6,
        ..moved
    };
    move_for_test(main, new_bounds);
    wait_for("changed Main bounds before failure", || {
        (coordinates(outer_bounds(main)) == coordinates(new_bounds)).then_some(())
    });
    close(main);
    let warning = wait_for("native preference failure prompt", || {
        owner.windows("Warning").first().copied()
    });
    assert_eq!(owner.windows(WindowKind::Main.title()), [main]);
    assert_eq!(owner.windows(WindowKind::ArchiveManager.title()), [manager]);
    assert_eq!(fs::read(&record).unwrap(), unreadable);
    close(warning);
    wait_for("cancel failed close", || {
        owner.windows("Warning").is_empty().then_some(())
    });
    fs::write(&record, good).unwrap();
    system_command(main, SC_MAXIMIZE);
    wait_for("maximized Main before opening Settings", || {
        (unsafe { IsZoomed(main) } != 0).then_some(())
    });
    // Opening Archive Manager from Main left focus on its button, so one Tab
    // reaches Settings.
    press(main, 0x09);
    press(main, 0x0d);
    let settings = wait_for("Settings", || {
        owner.windows(WindowKind::Settings.title()).first().copied()
    });
    assert_eq!(coordinates(work_area(settings)), coordinates(work));
    wait_for("Settings owns activation before resetting Main", || {
        (active_on_thread(settings) == settings).then_some(())
    });
    invoke_ready_button(settings, "Reset window");
    wait_for("live Main returns to default from Settings", || {
        let preferences = store.read().unwrap();
        let bounds = outer_bounds(main);
        (!preferences.remember_window_placement
            && preferences.window_placement.is_none()
            && contains(work, bounds)
            && coordinates(bounds) != coordinates(new_bounds)
            && unsafe { IsZoomed(main) } == 0)
            .then_some(())
    });
    assert_eq!(active_on_thread(settings), settings);
    assert!(!store.read().unwrap().scan_on_startup);
    close(settings);
    close(manager);
    close(main);
    assert!(owner.exit().success());
    eprintln!(
        "Main placement, system menu commands, and reset: {:?} at {before_dpi} DPI to {:?} at {dpi} DPI",
        coordinates(before),
        coordinates(work),
    );
}

fn invoke_ready_button(window: HWND, label: &str) {
    use windows::Win32::UI::Accessibility::{IUIAutomationInvokePattern, UIA_InvokePatternId};

    with_named_element(window, label, |button| unsafe {
        let invoke: IUIAutomationInvokePattern =
            button.GetCurrentPatternAs(UIA_InvokePatternId).ok()?;
        invoke.Invoke().unwrap();
        Some(())
    });
}

fn toggle_ready_switch(window: HWND, label: &str) {
    use windows::Win32::UI::Accessibility::{IUIAutomationTogglePattern, UIA_TogglePatternId};

    with_named_element(window, label, |switch| unsafe {
        let toggle: IUIAutomationTogglePattern =
            switch.GetCurrentPatternAs(UIA_TogglePatternId).ok()?;
        toggle.Toggle().ok()
    });
}

fn with_named_element<T>(
    window: HWND,
    label: &str,
    mut inspect: impl FnMut(windows::Win32::UI::Accessibility::IUIAutomationElement) -> Option<T>,
) -> T {
    use windows::{
        Win32::{
            Foundation::HWND as AutomationWindow,
            System::{
                Com::{
                    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                    CoUninitialize,
                },
                Variant::VARIANT,
            },
            UI::Accessibility::{
                CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_NamePropertyId,
            },
        },
        core::BSTR,
    };

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: This test-owned worker thread initialized one COM apartment.
            unsafe { CoUninitialize() };
        }
    }

    // SAFETY: The test initializes COM on its own worker, retaining the apartment
    // until the UI Automation interfaces are released.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let _apartment = Apartment;
    // SAFETY: These interfaces are created and used on the same test worker.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    let name = VARIANT::from(BSTR::from(label));
    let condition =
        unsafe { automation.CreatePropertyCondition(UIA_NamePropertyId, &name) }.unwrap();
    // A visible HWND can precede the GPUI frame and any pending modal settlement.
    wait_for(label, || unsafe {
        let root = automation
            .ElementFromHandle(AutomationWindow(window))
            .ok()?;
        inspect(root.FindFirst(TreeScope_Descendants, &condition).ok()?)
    })
}

/// The Library with the disposable `Library` archive: opened through the
/// first-run Archive Manager, or directly once it is the usable last archive.
/// No control in Main has been used.
fn open_library(owner: &Process, root: &Path) -> HWND {
    let first = wait_for("Archive Manager or Main", || {
        let manager = owner.windows(WindowKind::ArchiveManager.title());
        let main = owner.windows(WindowKind::Main.title());
        match (manager.first(), main.first()) {
            (Some(&manager), _) => Some(Ok(manager)),
            (None, Some(&main)) => Some(Err(main)),
            (None, None) => None,
        }
    });
    match first {
        Ok(manager) => select_archive(owner, manager, root),
        Err(main) => main,
    }
}

/// The Library and then Archive Manager opened from it, so a test has both
/// windows. Opening Archive Manager leaves Main's focus on its button.
fn open_main(owner: &Process, root: &Path) -> (HWND, HWND) {
    let main = open_library(owner, root);
    invoke_ready_button(main, WindowKind::ArchiveManager.title());
    let manager = wait_for("Archive Manager from the Library", || {
        owner
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    (manager, main)
}

/// Opens the disposable `Library` folder in `root` through Archive Manager's
/// Open existing folder action and the scripted picker. Archive Manager
/// closes once the Library presents the archive.
fn select_archive(owner: &Process, manager: HWND, root: &Path) -> HWND {
    let library = root.join("Library");
    fs::create_dir_all(&library).unwrap();
    fs::write(root.join("pick-folder"), library.to_str().unwrap()).unwrap();
    invoke_ready_button(manager, "Open existing folder…");
    let main = wait_for("Main presenting the archive", || {
        owner.windows(WindowKind::Main.title()).first().copied()
    });
    wait_for("Archive Manager closes after opening", || {
        (!owner
            .windows(WindowKind::ArchiveManager.title())
            .contains(&manager))
        .then_some(())
    });
    main
}

fn system_command(hwnd: HWND, command: u32) {
    // SAFETY: Post a system-menu command to the live test HWND.
    assert_ne!(
        unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0) },
        0
    );
}

fn active_on_thread(hwnd: HWND) -> HWND {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Read activation on the owning UI thread into writable storage.
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, null_mut());
        assert_ne!(thread, 0);
        assert_ne!(GetGUIThreadInfo(thread, &mut info), 0);
    }
    info.hwndActive
}

fn outer_bounds(hwnd: HWND) -> RECT {
    let mut bounds = RECT::default();
    // SAFETY: The output is writable and hwnd belongs to our test.
    assert_ne!(unsafe { GetWindowRect(hwnd, &mut bounds) }, 0);
    bounds
}

fn work_area(hwnd: HWND) -> RECT {
    // SAFETY: Query the live monitor of our test window.
    monitor_work_area(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
}

fn monitor_work_area(handle: HMONITOR) -> RECT {
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Query the live display and write to caller-owned memory.
    assert_ne!(unsafe { GetMonitorInfoW(handle, &mut monitor) }, 0);
    monitor.rcWork
}

fn contains(work: RECT, bounds: RECT) -> bool {
    bounds.left >= work.left
        && bounds.top >= work.top
        && bounds.right <= work.right
        && bounds.bottom <= work.bottom
}

fn coordinates(bounds: RECT) -> [i32; 4] {
    [bounds.left, bounds.top, bounds.right, bounds.bottom]
}

fn other_work_area(current: RECT) -> Option<RECT> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        context: LPARAM,
    ) -> i32 {
        // SAFETY: EnumDisplayMonitors invokes this on the caller's stack.
        let areas = unsafe { &mut *(context as *mut Vec<RECT>) };
        areas.push(monitor_work_area(monitor));
        1
    }
    let mut areas = Vec::new();
    // SAFETY: The callback receives a live vector throughout enumeration.
    assert_ne!(
        unsafe {
            EnumDisplayMonitors(
                null_mut(),
                std::ptr::null(),
                Some(collect),
                (&mut areas as *mut Vec<RECT>) as LPARAM,
            )
        },
        0
    );
    areas
        .into_iter()
        .find(|area| coordinates(*area) != coordinates(current))
}

fn move_for_test(main: HWND, moved: RECT) {
    // SAFETY: Move the live disposable Main to physical coordinates.
    assert_ne!(
        unsafe {
            SetWindowPos(
                main,
                null_mut(),
                moved.left,
                moved.top,
                moved.right - moved.left,
                moved.bottom - moved.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        },
        0
    );
}

#[test]
fn native_processes_elect_an_owner_close_independently_and_recover() {
    let root = tempfile::tempdir().expect("isolated startup fixture");
    let run = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let identity = format!("com.archeion.native.test.{}.{run}", std::process::id());
    let mut children = [
        Process::spawn(root.path(), &identity),
        Process::spawn(root.path(), &identity),
        Process::spawn(root.path(), &identity),
    ];
    let owner = wait_for("a visible Archive Manager", || {
        children
            .iter()
            .position(|child| child.windows(WindowKind::ArchiveManager.title()).len() == 1)
    });
    for (index, child) in children.iter_mut().enumerate() {
        if index != owner {
            assert!(child.exit().success());
            assert!(child.windows(WindowKind::Main.title()).is_empty());
        }
    }
    let owner = &mut children[owner];
    assert!(owner.windows(WindowKind::Main.title()).is_empty());
    let manager = wait_for("the first-run Archive Manager", || {
        let windows = owner.windows(WindowKind::ArchiveManager.title());
        assert!(windows.len() <= 1);
        windows.first().copied()
    });
    // SAFETY: The test controls this real window in its own subprocess.
    assert_ne!(unsafe { ShowWindowAsync(manager, SW_MINIMIZE) }, 0);
    wait_for("Archive Manager minimize", || {
        (unsafe { IsIconic(manager) } != 0).then_some(())
    });
    assert!(Process::spawn(root.path(), &identity).exit().success());
    wait_for("reused Archive Manager restore", || {
        (unsafe { IsIconic(manager) } == 0).then_some(())
    });
    assert_eq!(owner.windows(WindowKind::ArchiveManager.title()), [manager]);
    let main = select_archive(owner, manager, root.path());
    assert!(owner.windows(WindowKind::ArchiveManager.title()).is_empty());
    assert_eq!(owner.windows(WindowKind::Main.title()), [main]);
    press(main, 0x09); // Tab to the Archive Manager action.
    press(main, 0x09); // Tab to Settings and open it through the view.
    press(main, 0x0d);
    let settings_window = wait_for("Settings through the workspace action", || {
        owner.windows(WindowKind::Settings.title()).first().copied()
    });
    press(main, 0x0d);
    close(main);
    wait_for("close Main while Settings remains open", || {
        owner
            .windows(WindowKind::Main.title())
            .is_empty()
            .then_some(())
    });
    assert_eq!(
        owner.windows(WindowKind::Settings.title()),
        [settings_window]
    );
    assert!(Process::spawn(root.path(), &identity).exit().success());
    let main = wait_for("normal activation reopens Main beside Settings", || {
        owner.windows(WindowKind::Main.title()).first().copied()
    });
    assert!(owner.windows(WindowKind::ArchiveManager.title()).is_empty());
    close(settings_window);
    wait_for("Settings close", || {
        owner
            .windows(WindowKind::Settings.title())
            .is_empty()
            .then_some(())
    });
    assert_eq!(owner.windows(WindowKind::Main.title()), [main]);
    close(main);
    assert!(owner.exit().success());

    let settings = root
        .path()
        .join(Installation::Development.identity())
        .join("data/records/preferences.json");
    fs::write(&settings, b"{broken").expect("corrupt disposable preferences");
    let mut failed = Process::spawn(root.path(), &identity);
    let recovery_window = wait_for("startup error window", || {
        failed.windows(WindowKind::Main.title()).first().copied()
    });
    assert!(
        failed
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
    );
    assert_eq!(
        Process::spawn(root.path(), &identity).exit().code(),
        Some(STARTUP_FAILURE)
    );
    close(recovery_window);
    assert_eq!(failed.exit().code(), Some(STARTUP_FAILURE));
    assert_eq!(fs::read(&settings).unwrap(), b"{broken");
    fs::remove_file(settings).expect("remove only disposable corrupt input");

    // Recovered preferences open the usable last archive (ARC-006).
    let mut restarted = Process::spawn(root.path(), &identity);
    let main = wait_for("the recovered Library", || {
        restarted.windows(WindowKind::Main.title()).first().copied()
    });
    assert!(
        restarted
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
    );
    close(main);
    assert!(restarted.exit().success());
}
