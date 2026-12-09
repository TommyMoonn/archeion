//! Native appearance precedence across independent windows. The child host
//! reads controlled system values instead of the user's Windows settings and
//! takes theme requests through a test-only command file, because the Theme
//! Manager and Settings consumers belong to later phases.

use std::{mem::size_of, ptr::null_mut};

use archeion::{
    appearance::{Appearance, PreviewId},
    system_appearance::{SystemAppearance, contrast_colors},
};
use domain::{
    preferences::{IconFamily, Preferences, ThemeSelection},
    theme::{BuiltinTheme, Color, ThemeCandidate},
};
use windows_sys::Win32::{
    Graphics::{
        Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute},
        Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, COLOR_WINDOW, CreateCompatibleDC,
            CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetSysColor, SelectObject,
        },
    },
    Storage::Xps::{PW_CLIENTONLY, PrintWindow},
    UI::WindowsAndMessaging::GetClientRect,
};

use super::*;

const SYSTEM: &str = "system-appearance";
const COMMANDS: &str = "appearance-commands";
const COMMAND: &str = "appearance-command";
const OUTCOME: &str = "appearance-outcome";
// Independent of the production palette: the CLR-005 canvas values.
pub(super) const DARK_CANVAS: u32 = 0x0B0B0C;
pub(super) const LIGHT_CANVAS: u32 = 0xF7F8F7;

pub(in crate::host) fn system_appearance() -> io::Result<Option<SystemAppearance>> {
    let Some(root) = std::env::var_os(TEST_ROOT).map(PathBuf::from) else {
        return Ok(None);
    };
    let value = match fs::read_to_string(root.join(SYSTEM)) {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let words: Vec<&str> = value.split_whitespace().collect();
    Ok(Some(SystemAppearance {
        dark: words.contains(&"dark"),
        contrast: words.contains(&"contrast").then(contrast_colors),
        reduced_motion: words.contains(&"reduced-motion"),
    }))
}

pub(in crate::host) fn start_appearance_commands(cx: &mut App) {
    let Some(root) = std::env::var_os(TEST_ROOT).map(PathBuf::from) else {
        return;
    };
    if !root.join(COMMANDS).exists() {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
            let path = root.join(COMMAND);
            let Ok(command) = fs::read_to_string(&path) else {
                continue;
            };
            cx.update(|cx| run(&root, &command, cx));
            fs::remove_file(path).unwrap();
        }
    })
    .detach();
}

fn run(root: &Path, command: &str, cx: &mut App) {
    let candidate = |name| match name {
        "dark" => ThemeCandidate::Builtin(BuiltinTheme::Dark),
        "light" => ThemeCandidate::Builtin(BuiltinTheme::Light),
        "system" => ThemeCandidate::System,
        _ => panic!("unknown theme {name}"),
    };
    let previewing = |cx: &App| -> PreviewId {
        cx.global::<Appearance>()
            .previewing()
            .expect("an active preview")
    };
    let report = |root: &Path, outcome: String| fs::write(root.join(OUTCOME), outcome).unwrap();
    let words: Vec<&str> = command.split_whitespace().collect();
    match words[..] {
        ["preview", theme, "owned-by-theme-manager"] => {
            // Like its future consumer, the owning window starts the preview
            // from its own update, while GPUI leases that window.
            let owner = cx.global::<Host>().windows[&WindowKind::ThemeManager];
            let id = owner.window_id();
            owner
                .update(cx, |_, _, cx| {
                    Appearance::preview(candidate(theme), Some(id), cx).unwrap()
                })
                .unwrap();
        }
        ["preview", theme] => {
            Appearance::preview(candidate(theme), None, cx).unwrap();
        }
        ["cancel"] => {
            assert!(Appearance::cancel(previewing(cx), cx));
        }
        ["keep"] => match Appearance::keep(previewing(cx), cx) {
            Ok(task) => {
                let root = root.to_owned();
                cx.spawn(async move |_| report(&root, format!("{:?}", task.recv().await.unwrap())))
                    .detach();
            }
            Err(error) => report(root, format!("{error:?}")),
        },
        ["icons", family] => {
            let family = match family {
                "lucide" => IconFamily::Lucide,
                "tabler" => IconFamily::Tabler,
                "phosphor" => IconFamily::Phosphor,
                "iconoir" => IconFamily::Iconoir,
                "reicon" => IconFamily::Reicon,
                _ => panic!("unknown icon family {family}"),
            };
            let saved = Preferences {
                icon_family: family,
                ..Preferences::default()
            };
            Appearance::adopt_preferences(&saved, cx);
        }
        ["fonts"] => report(root, super::fonts::report(cx)),
        ["animations", setting] => {
            let saved = Preferences {
                animations: setting == "on",
                ..Preferences::default()
            };
            Appearance::adopt_preferences(&saved, cx);
        }
        ["motion"] => report(root, cx.global::<ui::Theme>().animate.to_string()),
        ["select", theme] => {
            let task = Appearance::select(candidate(theme).selection(), cx);
            let root = root.to_owned();
            cx.spawn(async move |_| {
                report(&root, format!("{:?}", task.recv().await.unwrap().is_ok()))
            })
            .detach();
        }
        _ => panic!("unknown appearance command {command}"),
    }
}

pub(super) struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    pub(super) fn new(system: &str, saved: ThemeSelection) -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join(COMMANDS), []).unwrap();
        fs::write(root.path().join(SYSTEM), system).unwrap();
        PreferencesStore::open(root.path(), Installation::Development)
            .unwrap()
            .update(PreferenceChange::Theme(saved))
            .unwrap();
        Self { root }
    }

    pub(super) fn path(&self) -> &Path {
        self.root.path()
    }

    fn record(&self) -> PathBuf {
        self.path()
            .join(Installation::Development.identity())
            .join("data/records/preferences.json")
    }

    fn saved(&self) -> ThemeSelection {
        PreferencesStore::open(self.path(), Installation::Development)
            .unwrap()
            .read()
            .unwrap()
            .theme
    }

    /// Change the controlled system values and deliver a real settings
    /// notification to one window, as Windows broadcasts to every window.
    fn set_system(&self, system: &str, window: HWND) {
        fs::write(self.path().join(SYSTEM), system).unwrap();
        let mut result = 0;
        // SAFETY: The disposable child owns this live window. Windows only
        // delivers this message synchronously across processes.
        assert_ne!(
            unsafe {
                SendMessageTimeoutW(
                    window,
                    WM_SETTINGCHANGE,
                    0,
                    0,
                    SMTO_ABORTIFHUNG,
                    2000,
                    &mut result,
                )
            },
            0
        );
    }

    pub(super) fn command(&self, command: &str) {
        let staged = self.path().join("appearance-command.tmp");
        fs::write(&staged, command).unwrap();
        fs::rename(&staged, self.path().join(COMMAND)).unwrap();
        wait_for(command, || {
            (!self.path().join(COMMAND).exists()).then_some(())
        });
    }

    pub(super) fn outcome(&self, command: &str) -> String {
        self.command(command);
        let path = self.path().join(OUTCOME);
        let outcome = wait_for("theme save outcome", || fs::read_to_string(&path).ok());
        fs::remove_file(path).unwrap();
        outcome
    }
}

/// The rendered client area as 0x00RRGGBB pixels.
pub(super) struct Capture {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) pixels: Vec<u32>,
}

impl Capture {
    pub(super) fn pixel(&self, x: i32, y: i32) -> u32 {
        self.pixels[(y * self.width + x) as usize]
    }
}

pub(super) fn capture(window: HWND) -> Option<Capture> {
    // SAFETY: The window is live; every GDI object created here is released
    // before returning and the DIB holds `width * height` 32-bit pixels.
    unsafe {
        let mut client = RECT::default();
        if GetClientRect(window, &mut client) == 0 || client.right < 16 || client.bottom < 16 {
            return None;
        }
        let (width, height) = (client.right, client.bottom);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let previous = SelectObject(dc, bitmap);
        // PW_RENDERFULLCONTENT captures composition-rendered content.
        let printed = PrintWindow(window, dc, PW_CLIENTONLY | 2) != 0;
        let pixels = printed.then(|| {
            std::slice::from_raw_parts(bits.cast::<u32>(), (width * height) as usize)
                .iter()
                .map(|pixel| pixel & 0xFF_FFFF)
                .collect()
        });
        SelectObject(dc, previous);
        DeleteObject(bitmap);
        DeleteDC(dc);
        Some(Capture {
            width,
            height,
            pixels: pixels?,
        })
    }
}

/// The rendered window background and whether the native frame is dark.
fn shown(window: HWND) -> Option<(u32, bool)> {
    let capture = capture(window)?;
    // A corner pixel of the padded window root, away from any content.
    let pixel = capture.pixel(capture.width - 8, capture.height - 8);
    // SAFETY: The window is live and the output is a local i32.
    unsafe {
        let mut dark = 0i32;
        let frame = DwmGetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&mut dark as *mut i32).cast(),
            size_of::<i32>() as u32,
        );
        Some((pixel, frame >= 0 && dark != 0))
    }
}

fn expect_all(windows: &[HWND], canvas: u32, dark_frame: bool, description: &str) {
    wait_for(description, || {
        windows
            .iter()
            .all(|&window| shown(window) == Some((canvas, dark_frame)))
            .then_some(())
    });
}

fn contrast_canvas() -> u32 {
    // SAFETY: GetSysColor takes a system color index; COLORREF is 0x00BBGGRR.
    let [red, green, blue, _] = unsafe { GetSysColor(COLOR_WINDOW) }.to_le_bytes();
    u32::from_be_bytes([0, red, green, blue])
}

#[test]
fn system_preview_and_contrast_precedence_reaches_every_window_and_reverts_on_close() {
    let fixture = Fixture::new("dark", ThemeSelection::System);
    let identity = format!(
        "com.archeion.native.test.appearance-precedence.{}",
        std::process::id()
    );
    let book = fixture.path().join("Appearance.epub");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../domain/tests/fixtures/original.epub"),
        &book,
    )
    .unwrap();
    let mut process = Process::launch(
        fixture.path(),
        &identity,
        fixture.path(),
        &["--open-epub", book.to_str().unwrap()],
    );
    let reader = wait_for("standalone Reader", || {
        process
            .windows("Appearance.epub - Archeion Reader")
            .first()
            .copied()
    });
    assert!(Process::spawn(fixture.path(), &identity).exit().success());
    let (manager, main) = open_main(&process, fixture.path());
    invoke_ready_button(main, "Theme Manager");
    let theme_manager = wait_for("Theme Manager", || {
        process
            .windows(WindowKind::ThemeManager.title())
            .first()
            .copied()
    });
    let windows = [reader, manager, main, theme_manager];
    expect_all(
        &windows,
        DARK_CANVAS,
        true,
        "System resolves the dark system",
    );

    fixture.set_system("light", reader);
    expect_all(&windows, LIGHT_CANVAS, false, "System follows the system");

    fixture.command("preview dark owned-by-theme-manager");
    expect_all(&windows, DARK_CANVAS, true, "a preview overrides System");

    fixture.set_system("light contrast", main);
    let contrast = contrast_canvas();
    let contrast_dark = contrast_colors().window.relative_luminance() < 0.179;
    expect_all(
        &windows,
        contrast,
        contrast_dark,
        "a contrast theme overrides the preview",
    );
    fixture.set_system("dark", main);
    expect_all(&windows, DARK_CANVAS, true, "the preview returns");

    // The system turns light while previewing; closing the preview's window
    // resolves System against the current system, not the earlier palette.
    fixture.set_system("light", main);
    expect_all(&windows, DARK_CANVAS, true, "the preview outranks System");
    close(theme_manager);
    expect_all(
        &windows[..3],
        LIGHT_CANVAS,
        false,
        "closing the preview window reverts every window",
    );
    assert_eq!(fixture.saved(), ThemeSelection::System);

    close(reader);
    close(manager);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn failed_and_stale_saves_keep_one_saved_theme_and_a_recoverable_preview() {
    // A missing custom theme keeps its identity and shows Archeion Dark even
    // on a light system (THM-008).
    let missing = ThemeSelection::Custom("moon-ink".into());
    let fixture = Fixture::new("light", missing.clone());
    let identity = format!(
        "com.archeion.native.test.appearance-saves.{}",
        std::process::id()
    );
    let mut process = Process::spawn(fixture.path(), &identity);
    let (manager, main) = open_main(&process, fixture.path());
    let windows = [manager, main];
    expect_all(&windows, DARK_CANVAS, true, "the missing theme falls back");

    fixture.command("preview light");
    expect_all(&windows, LIGHT_CANVAS, false, "the preview is shown");
    let record = fixture.record();
    let good = fs::read(&record).unwrap();
    fs::write(&record, b"{broken").unwrap();
    assert_eq!(fixture.outcome("keep"), "Failed");
    assert_eq!(fs::read(&record).unwrap(), b"{broken");
    expect_all(
        &windows,
        LIGHT_CANVAS,
        false,
        "a failed save keeps the preview",
    );

    fs::write(&record, &good).unwrap();
    assert_eq!(fixture.saved(), missing);
    assert_eq!(fixture.outcome("keep"), "Kept");
    assert_eq!(
        fixture.saved(),
        ThemeSelection::Builtin(BuiltinTheme::Light)
    );
    expect_all(&windows, LIGHT_CANVAS, false, "the kept theme is committed");

    // Another commit while previewing makes the preview stale: keeping it
    // cannot overwrite that commit, and reverting shows the new selection.
    fixture.command("preview dark");
    expect_all(&windows, DARK_CANVAS, true, "the second preview is shown");
    assert_eq!(fixture.outcome("select system"), "true");
    assert_eq!(fixture.saved(), ThemeSelection::System);
    expect_all(&windows, DARK_CANVAS, true, "the preview stays shown");
    assert_eq!(fixture.outcome("keep"), "Stale");
    assert_eq!(fixture.saved(), ThemeSelection::System);
    fixture.command("cancel");
    expect_all(
        &windows,
        LIGHT_CANVAS,
        false,
        "cancel shows the new selection",
    );

    close(manager);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn windows_reduced_motion_overrides_the_animations_preference_without_changing_the_theme() {
    let fixture = Fixture::new("dark", ThemeSelection::System);
    let identity = format!(
        "com.archeion.native.test.appearance-motion.{}",
        std::process::id()
    );
    let mut process = Process::spawn(fixture.path(), &identity);
    let (manager, main) = open_main(&process, fixture.path());
    let windows = [manager, main];
    let motion = |expected: &str, description| {
        wait_for(description, || {
            (fixture.outcome("motion") == expected).then_some(())
        })
    };
    motion("false", "Animations are off by default");
    fixture.command("animations on");
    motion("true", "Animations on plays motion");

    fixture.set_system("dark reduced-motion", manager);
    motion("false", "Windows reduced motion stops motion");
    expect_all(&windows, DARK_CANVAS, true, "the theme is unchanged");
    fixture.command("animations off");
    fixture.command("animations on");
    motion("false", "reduced motion outlasts a preference change");

    fixture.set_system("dark", main);
    motion("true", "motion returns with the system setting");

    close(manager);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_contrast_theme_draws_text_and_keyboard_focus_in_its_system_colors() {
    // The saved dark palette must not suppress the system colors (CLR-020).
    let fixture = Fixture::new(
        "light contrast",
        ThemeSelection::Builtin(BuiltinTheme::Dark),
    );
    let identity = format!(
        "com.archeion.native.test.appearance-contrast.{}",
        std::process::id()
    );
    let mut process = Process::spawn(fixture.path(), &identity);
    let main = open_library(&process, fixture.path());
    let rgb = |color: Color| u32::from_be_bytes([0, color.red, color.green, color.blue]);
    let colors = contrast_colors();
    let [window, text, highlight] = [colors.window, colors.window_text, colors.highlight].map(rgb);
    assert!(window != text && window != highlight && text != highlight);
    let count = |capture: &Capture, color| {
        capture
            .pixels
            .iter()
            .filter(|&&pixel| pixel == color)
            .count()
    };
    let unfocused = wait_for("the contrast canvas and text", || {
        let capture = capture(main)?;
        (capture.pixel(capture.width - 8, capture.height - 8) == window
            && count(&capture, text) > 40)
            .then(|| count(&capture, highlight))
    });
    press(main, 0x09);
    // A 2-pixel border around a control adds well over 40 highlight pixels.
    wait_for("the focus indicator in the highlight color", || {
        let capture = capture(main)?;
        (count(&capture, highlight) >= unfocused + 40).then_some(())
    });

    close(main);
    assert!(process.exit().success());
}
