//! Native rendering of semantic icons across the bundled families (AST-003,
//! THM-010). The feature views that use icons belong to later phases, so the
//! child host opens a test-only specimen with representative shared controls
//! and Reader chrome actions. The test checks meaning, state, geometry and
//! that every glyph draws, never particular glyph shapes.

use domain::preferences::{IconFamily, ThemeSelection};
use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{Availability, Control, FocusModality, IconRole};
use windows::Win32::UI::Accessibility::{
    IUIAutomationTogglePattern, ToggleState_On, UIA_TogglePatternId,
};
use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ClientToScreen};

use super::{
    appearance::{Fixture, capture},
    *,
};

const SPECIMEN: &str = "icon-specimen";
const TITLE: &str = "Icon specimen";
const DELETE: &str = "Delete";
const FAVORITE: &str = "Favorite";
/// A shared control, an unavailable one, a selected one, and Reader chrome
/// actions. Hide toolbar is a reviewed Lucide fallback in Iconoir.
const HIDE_TOOLBAR: usize = 7;
const CONTROLS: [(&str, IconRole); 8] = [
    (DELETE, IconRole::Delete),
    ("Save", IconRole::Save),
    (FAVORITE, IconRole::Favorite),
    ("Back", IconRole::Back),
    ("Contents", IconRole::Bookmarks),
    ("Text settings", IconRole::TextSettings),
    ("Search", IconRole::Search),
    ("Hide toolbar", IconRole::HideToolbar),
];

pub(in crate::host) fn open_icon_specimen(cx: &mut App) {
    let Some(root) = std::env::var_os(TEST_ROOT).map(PathBuf::from) else {
        return;
    };
    if !root.join(SPECIMEN).exists() {
        return;
    }
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
            None,
            size(px(640.), px(320.)),
            cx,
        ))),
        ..Default::default()
    };
    super::open_probe(
        options,
        |_, cx| {
            cx.new(|cx| Specimen {
                root: cx.focus_handle(),
                focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
                modality: FocusModality::default(),
            })
        },
        cx,
    )
    .detach();
}

struct Specimen {
    root: FocusHandle,
    focus: [FocusHandle; CONTROLS.len()],
    modality: FocusModality,
}

impl Render for Specimen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let button = |index: usize| {
            let (label, role) = CONTROLS[index];
            let control = Control {
                id: label,
                label: label.into(),
                description: None,
                focus: &self.focus[index],
                availability: if label == "Save" {
                    Availability::Unavailable("Nothing to save.")
                } else {
                    Availability::Available
                },
            };
            let activate = move |_: &mut Window, _: &mut App| record_activation(label);
            if label == FAVORITE {
                ui::icon_toggle(
                    control,
                    role,
                    true,
                    &theme,
                    &self.modality,
                    window,
                    activate,
                )
            } else {
                ui::icon_button(control, role, &theme, &self.modality, window, activate)
            }
        };
        self.modality
            .track(div().id("specimen"), &self.root)
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            // The shown family, so the test knows which frame it inspects.
            .child(gpui::text!(id = "icon-family", theme.icons.name()))
            // One line of controls with nothing below it: an assistive
            // technology focuses Delete before invoking it, and the keyboard
            // tooltip that follows (CMP-023) must not cover another glyph.
            .child(
                div()
                    .flex()
                    .gap_8()
                    .child(div().flex().gap_2().children((0..3).map(button)))
                    .child(
                        div()
                            .id("reader-toolbar")
                            .flex()
                            .gap_2()
                            .children((3..CONTROLS.len()).map(button)),
                    ),
            )
    }
}

/// What a person or assistive technology can observe about one control.
#[derive(Debug, PartialEq)]
struct Shown {
    bounds: [i32; 4],
    enabled: bool,
    selected: bool,
}

struct Frame {
    controls: Vec<Shown>,
    /// The client pixels inside each control.
    glyphs: Vec<Vec<u32>>,
}

/// Inspect the frame that shows `family` once every control draws a glyph
/// and the glyphs satisfy `expected`.
fn inspect(
    window: HWND,
    family: &str,
    canvas: u32,
    expected: impl Fn(&[Vec<u32>]) -> bool,
) -> Frame {
    with_named_element(window, family, |_| Some(()));
    let controls: Vec<Shown> = CONTROLS
        .iter()
        .map(|(label, _)| {
            with_named_element(window, label, |control| unsafe {
                let bounds = control.CurrentBoundingRectangle().ok()?;
                let selected = match control
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                {
                    Ok(toggle) => toggle.CurrentToggleState().ok()? == ToggleState_On,
                    Err(_) => false,
                };
                Some(Shown {
                    bounds: [bounds.left, bounds.top, bounds.right, bounds.bottom],
                    enabled: control.CurrentIsEnabled().ok()?.as_bool(),
                    selected,
                })
            })
        })
        .collect();
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: The child owns this live window; origin is local storage.
    assert_ne!(unsafe { ClientToScreen(window, &mut origin) }, 0);
    // A capture can precede composition of the frame the accessibility tree
    // already describes, so wait for the expected glyphs.
    let glyphs = wait_for(&format!("{family} glyphs"), || {
        let frame = capture(window)?;
        let glyphs: Vec<Vec<u32>> = controls
            .iter()
            .map(|control| {
                let [left, top, right, bottom] = control.bounds;
                // The central half of the control holds the glyph, clear of
                // the focus border and its rounded corners.
                let (inset_x, inset_y) = ((right - left) / 4, (bottom - top) / 4);
                (top - origin.y + inset_y..bottom - origin.y - inset_y)
                    .flat_map(move |y| {
                        (left - origin.x + inset_x..right - origin.x - inset_x).map(move |x| (x, y))
                    })
                    .map(|(x, y)| frame.pixel(x, y))
                    .collect()
            })
            .collect();
        (glyphs
            .iter()
            .all(|glyph| glyph.iter().any(|&pixel| pixel != canvas))
            && expected(&glyphs))
        .then_some(glyphs)
    });
    Frame { controls, glyphs }
}

fn activations(root: &Path) -> usize {
    fs::read(root.join(format!("{DELETE}-activations"))).map_or(0, |log| log.len())
}

#[test]
fn icon_families_keep_actions_state_and_geometry_and_draw_every_glyph() {
    // SAFETY: Bounds and captures are both physical pixels on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // A saved family that this build does not bundle shows Lucide (THM-010).
    let fixture = Fixture::new("dark", ThemeSelection::System);
    PreferencesStore::open(fixture.path(), Installation::Development)
        .unwrap()
        .update(PreferenceChange::IconFamily(IconFamily::Reicon))
        .unwrap();
    fs::write(fixture.path().join(SPECIMEN), []).unwrap();
    let identity = format!("com.archeion.native.test.icons.{}", std::process::id());
    let process = Process::spawn(fixture.path(), &identity);
    let specimen = wait_for(TITLE, || process.windows(TITLE).first().copied());
    // Independent of the production palette: the CLR-005 dark canvas.
    let canvas = 0x0B0B0C;

    let lucide = inspect(specimen, "Lucide", canvas, |_| true);
    let states: Vec<(bool, bool)> = lucide
        .controls
        .iter()
        .map(|control| (control.enabled, control.selected))
        .collect();
    let expected: Vec<(bool, bool)> = CONTROLS
        .iter()
        .map(|(label, _)| (*label != "Save", *label == FAVORITE))
        .collect();
    assert_eq!(states, expected);

    let mut previous = lucide.glyphs.clone();
    for (command, family) in [
        ("tabler", "Tabler Icons"),
        ("phosphor", "Phosphor"),
        ("iconoir", "Iconoir"),
        ("lucide", "Lucide"),
    ] {
        fixture.command(&format!("icons {command}"));
        // Each family draws glyphs unlike the family before it, so a capture of
        // the previous frame never passes. Lucide again matches the Lucide
        // shown for the saved Reicon choice.
        let shown = inspect(specimen, family, canvas, |glyphs| {
            glyphs != previous && (glyphs == lucide.glyphs) == (family == "Lucide")
        });
        assert_eq!(shown.controls, lucide.controls, "{family} moved a control");
        if family == "Iconoir" {
            assert_eq!(
                shown.glyphs[HIDE_TOOLBAR], lucide.glyphs[HIDE_TOOLBAR],
                "a reviewed gap shows the Lucide glyph"
            );
        }
        previous = shown.glyphs;
        let before = activations(fixture.path());
        invoke_ready_button(specimen, DELETE);
        wait_for("Delete to activate once", || {
            (activations(fixture.path()) == before + 1).then_some(())
        });
    }
}
