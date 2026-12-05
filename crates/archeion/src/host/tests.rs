use std::{
    ffi::OsStr,
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    ptr::null_mut,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use domain::preferences::Installation;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        PostMessageW, SW_MINIMIZE, ShowWindowAsync, WM_CLOSE, WM_KEYDOWN, WM_KEYUP,
    },
};

use super::*;

const TEST_ROOT: &str = "ARCHEION_HOST_TEST_ROOT";
const TEST_ID: &str = "ARCHEION_HOST_TEST_ID";
const TIMEOUT: Duration = Duration::from_secs(15);
const STARTUP_FAILURE: i32 = 17;

#[test]
#[ignore = "child process entry point"]
fn child() {
    let root = PathBuf::from(std::env::var_os(TEST_ROOT).expect("isolated test root"));
    let identity = std::env::var(TEST_ID).expect("isolated instance identity");
    if let Err(error) = run(&identity, move || {
        PreferencesStore::open(&root, Installation::Development)
    }) {
        eprintln!("Standalone host: {error}");
        std::process::exit(STARTUP_FAILURE);
    }
}

struct Process(Child);

impl Process {
    fn spawn(root: &Path, identity: &str) -> Self {
        Self(
            Command::new(std::env::current_exe().expect("current test executable"))
                .args(["--ignored", "--exact", "host::tests::child", "--nocapture"])
                .env(TEST_ROOT, root)
                .env(TEST_ID, identity)
                .stdin(Stdio::null())
                .spawn()
                .expect("launch native host test process"),
        )
    }

    fn exit(&mut self) -> ExitStatus {
        wait_for("host process exit", || {
            self.0.try_wait().expect("child status")
        })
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
    press(manager, 0x09);
    press(manager, 0x0d);
    let main = wait_for("the main shell requested by Archive Manager", || {
        owner.windows(WindowKind::Main.title()).first().copied()
    });
    close(manager);
    wait_for("Archive Manager close", || {
        owner
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
            .then_some(())
    });
    assert_eq!(owner.windows(WindowKind::Main.title()), [main]);
    press(main, 0x09); // Tab to the Archive Manager action.
    press(main, 0x09); // Tab to Settings and open it through the view.
    press(main, 0x0d);
    let settings_window = wait_for("Settings through the workspace action", || {
        owner.windows(WindowKind::Settings.title()).first().copied()
    });
    press(main, 0x0d);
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

    let mut restarted = Process::spawn(root.path(), &identity);
    let manager = wait_for("the recovered Archive Manager", || {
        restarted
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    assert!(restarted.windows(WindowKind::Main.title()).is_empty());
    close(manager);
    assert!(restarted.exit().success());
}
