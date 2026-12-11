//! The shared title bar on real native windows (PLAT-010, LAY-001, SYS-001).
//!
//! Windows hit tests its caption targets as its own caption buttons and its
//! drag region as the caption, so native drag, Snap Layouts, double-click,
//! resize and the system menu keep working. Assistive technology invokes the
//! same commands on the window that presents them, the names follow the
//! actual maximized state, and a utility without the capability cannot
//! maximize by any route.

use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::{
        Input::KeyboardAndMouse::{VK_ESCAPE, VK_F4, VK_SPACE},
        WindowsAndMessaging::{
            GUI_SYSTEMMENUMODE, GWL_STYLE, GetClientRect, GetWindowLongW, HTBOTTOMRIGHT, HTCAPTION,
            HTCLIENT, HTCLOSE, HTLEFT, HTMAXBUTTON, HTMINBUTTON, HTTOP, WM_MOUSEMOVE, WM_NCHITTEST,
            WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_SYSKEYDOWN, WS_MAXIMIZEBOX,
        },
    },
};

use super::*;

fn send(window: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    let mut result = 0;
    // SAFETY: The disposable child owns this window; the messages carry only
    // values.
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        )
    };
    assert_ne!(sent, 0, "message {message:#x} timed out");
    result as isize
}

fn coordinates_lparam(point: POINT) -> isize {
    (((point.y as u32 & 0xFFFF) << 16) | (point.x as u32 & 0xFFFF)) as isize
}

/// A logical client point in physical client and screen coordinates.
fn locate(window: HWND, x: f32, y: f32) -> (POINT, POINT) {
    // SAFETY: Query the live test window.
    let dpi = unsafe { GetDpiForWindow(window) } as f32;
    let physical = |logical: f32| (logical * dpi / 96.).round() as i32;
    let client = POINT {
        x: physical(x),
        y: physical(y),
    };
    let mut screen = client;
    // SAFETY: Convert into caller-owned storage for the live window.
    assert_ne!(unsafe { ClientToScreen(window, &mut screen) }, 0);
    (client, screen)
}

/// The native hit-test result at a logical client point once the pointer
/// has moved there, which is how Windows asks while the pointer moves.
fn hit_test(window: HWND, x: f32, y: f32) -> u32 {
    let (client, screen) = locate(window, x, y);
    send(window, WM_MOUSEMOVE, 0, coordinates_lparam(client));
    send(window, WM_NCHITTEST, 0, coordinates_lparam(screen)) as u32
}

/// The logical client size.
fn client_size(window: HWND) -> (f32, f32) {
    let mut client = RECT::default();
    // SAFETY: Read the live window's client rectangle into writable storage.
    assert_ne!(unsafe { GetClientRect(window, &mut client) }, 0);
    let dpi = unsafe { GetDpiForWindow(window) } as f32;
    (
        client.right as f32 * 96. / dpi,
        client.bottom as f32 * 96. / dpi,
    )
}

/// A key pressed with Alt held, as Windows reports it.
fn alt_key(window: HWND, key: u16, scan: isize) {
    let context = (1 << 29) | (scan << 16) | 1;
    // SAFETY: Post a key message by value to the live test window.
    assert_ne!(
        unsafe { PostMessageW(window, WM_SYSKEYDOWN, usize::from(key), context) },
        0
    );
}

fn in_system_menu(window: HWND) -> bool {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Read the owning UI thread's state into writable storage.
    unsafe {
        let thread = GetWindowThreadProcessId(window, null_mut());
        GetGUIThreadInfo(thread, &mut info) != 0 && info.flags & GUI_SYSTEMMENUMODE != 0
    }
}

#[test]
fn the_shared_title_bar_keeps_native_caption_behavior_for_each_window() {
    // SAFETY: This test owns its worker thread and reads physical pixels.
    assert!(
        !unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
            .is_null()
    );
    let root = tempfile::tempdir().unwrap();
    let identity = format!("com.archeion.native.test.chrome.{}", std::process::id());
    PreferencesStore::open(root.path(), Installation::Development)
        .unwrap()
        .update(PreferenceChange::ScanOnStartup(false))
        .unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let (manager, main) = open_main(&process, root.path());

    // The main title bar is 38 logical pixels; a utility's is 32. Caption
    // targets are 42 wide from the trailing edge.
    let (width, height) = client_size(main);
    wait_for("Main caption targets are drawn", || {
        (hit_test(main, width - 21., 19.) == HTCLOSE).then_some(())
    });
    for (x, y, expected) in [
        (width - 63., 19., HTMAXBUTTON),
        (width - 105., 19., HTMINBUTTON),
        (width - 150., 19., HTCAPTION),
        (width / 2., 19., HTCAPTION),
        (width / 2., 1., HTTOP),
        (width / 2., 80., HTCLIENT),
        (-2., height / 2., HTLEFT),
        (width + 2., height + 2., HTBOTTOMRIGHT),
    ] {
        assert_eq!(hit_test(main, x, y), expected, "Main at {x}, {y}");
    }
    let (width, _) = client_size(manager);
    wait_for("Archive Manager caption targets are drawn", || {
        (hit_test(manager, width - 21., 16.) == HTCLOSE).then_some(())
    });
    assert_eq!(hit_test(manager, width - 63., 16.), HTMINBUTTON);
    assert_eq!(hit_test(manager, width - 105., 16.), HTCAPTION);
    assert_eq!(hit_test(manager, width - 105., 60.), HTCLIENT);
    // SAFETY: Read the live window's style.
    let style = unsafe { GetWindowLongW(manager, GWL_STYLE) } as u32;
    assert_eq!(style & WS_MAXIMIZEBOX, 0, "Archive Manager cannot maximize");

    // A pointer press and release on a caption target is Windows' own
    // caption button: nothing the bar draws takes it.
    let (_, minimize) = locate(manager, width - 63., 16.);
    send(
        manager,
        WM_NCLBUTTONDOWN,
        HTMINBUTTON as usize,
        coordinates_lparam(minimize),
    );
    send(
        manager,
        WM_NCLBUTTONUP,
        HTMINBUTTON as usize,
        coordinates_lparam(minimize),
    );
    wait_for("pointer minimizes Archive Manager", || {
        (unsafe { IsIconic(manager) } != 0).then_some(())
    });
    assert_eq!(unsafe { IsIconic(main) }, 0);
    system_command(manager, SC_RESTORE);
    wait_for("Archive Manager restored", || {
        (unsafe { IsIconic(manager) } == 0).then_some(())
    });
    // Double-clicking a caption maximizes only a window that can maximize.
    let (_, caption) = locate(manager, width - 105., 16.);
    send(
        manager,
        WM_NCLBUTTONDBLCLK,
        HTCAPTION as usize,
        coordinates_lparam(caption),
    );
    assert_eq!(unsafe { IsZoomed(manager) }, 0);

    let (width, _) = client_size(main);
    let (_, caption) = locate(main, width / 2., 19.);
    send(
        main,
        WM_NCLBUTTONDBLCLK,
        HTCAPTION as usize,
        coordinates_lparam(caption),
    );
    wait_for("double-click maximizes Main", || {
        (unsafe { IsZoomed(main) } != 0).then_some(())
    });
    // Maximized, the title bar starts at the work area's top edge, its
    // Restore target is still Windows' maximize button, which offers Snap
    // Layouts, and its name follows the actual state.
    let (_, origin) = locate(main, 0., 0.);
    assert_eq!(origin.y, work_area(main).top);
    let (width, _) = client_size(main);
    wait_for("maximized Main caption", || {
        (hit_test(main, width - 63., 19.) == HTMAXBUTTON).then_some(())
    });
    invoke_ready_button(main, "Restore window");
    wait_for("Restore window restores Main", || {
        (unsafe { IsZoomed(main) } == 0).then_some(())
    });
    invoke_ready_button(main, "Maximize window");
    wait_for("Maximize window maximizes Main", || {
        (unsafe { IsZoomed(main) } != 0).then_some(())
    });
    system_command(main, SC_RESTORE);
    wait_for("Main restored", || {
        (unsafe { IsZoomed(main) } == 0).then_some(())
    });

    // An accessible caption command acts on its own window only.
    invoke_ready_button(manager, "Minimize window");
    wait_for("accessible Minimize window", || {
        (unsafe { IsIconic(manager) } != 0).then_some(())
    });
    assert_eq!(unsafe { IsIconic(main) }, 0);
    system_command(manager, SC_RESTORE);
    wait_for("Archive Manager restored again", || {
        (unsafe { IsIconic(manager) } == 0).then_some(())
    });

    // Alt+Space opens the system menu; Alt+F4 closes the window.
    alt_key(main, VK_SPACE, 0x39);
    wait_for("Alt+Space opens the system menu", || {
        in_system_menu(main).then_some(())
    });
    // The menu's modal loop reads keys posted to its thread.
    wait_for("Escape dismisses the system menu", || {
        // SAFETY: Post a key message by value to the live test window.
        unsafe { PostMessageW(main, WM_KEYDOWN, usize::from(VK_ESCAPE), 0x0001_0001) };
        (!in_system_menu(main)).then_some(())
    });
    alt_key(manager, VK_F4, 0x3E);
    wait_for("Alt+F4 closes Archive Manager", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
            .then_some(())
    });
    assert_eq!(process.windows(WindowKind::Main.title()), [main]);
    invoke_ready_button(main, "Close window");
    assert!(process.exit().success());
}
