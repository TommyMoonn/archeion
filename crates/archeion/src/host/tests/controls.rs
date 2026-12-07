//! Shared geometry and type roles on representative native controls
//! (LAY-008, LAY-009, CMP-002, TYP-009, TYP-010, TYP-015, A11Y-005).
//!
//! A probe process composes the production `ui` controls at a given Windows
//! text scale and density. The test reads their bounds through UI Automation
//! and checks the role invariants: nominal minimum heights, square icon
//! buttons, aligned neighbors, wrapping instead of clipping, density that
//! changes spacing only, and tabular figures. It never checks incidental
//! pixels or glyph shapes.

use domain::theme::{BuiltinTheme, ResolvedTheme};
use gpui::{
    AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{
    Availability, ButtonVariant, Control, ControlSize, Density, FocusModality, IconRole, TypeRole,
    Typography,
};

use super::*;

const PROBE: &str = "Archeion control probe";
const SCALE: &str = "ARCHEION_CONTROL_PROBE_SCALE";
const COMPACT: &str = "ARCHEION_CONTROL_PROBE_COMPACT";
const BUTTON: &str = "Reset window";
const ICON_BUTTON: &str = "Delete";
const SWITCH: &str = "Scan on startup";
const WRAPPED: &str = "Remember the previous window size and position";
/// The width of the region that holds the wrapped button, in logical pixels.
const NARROW: f32 = 120.;
const NUMBERS: [(&str, &str, bool); 4] = [
    ("Tabular ones", "1111", true),
    ("Tabular eights", "8888", true),
    ("Proportional ones", "1111", false),
    ("Proportional eights", "8888", false),
];

/// The theme a probe shows: the production defaults and Light palette.
pub(super) fn probe_theme(density: Density) -> ui::Theme {
    ui::Theme {
        dark: false,
        colors: archeion::appearance::palette(&ResolvedTheme::builtin(BuiltinTheme::Light)),
        animate: false,
        icons: ui::IconFamily::default(),
        density,
        interface: ui::INTER_VARIABLE.into(),
        display: ui::SOURCE_SERIF_4.into(),
        monospace: "Consolas".into(),
    }
}

struct Probe {
    focus: [FocusHandle; 4],
    modality: FocusModality,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let control = |id, label: &'static str, focus| Control {
            id,
            label: label.into(),
            description: None,
            focus,
            availability: Availability::Available,
        };
        let gap = theme.density.control_gap();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(gap)
            .p(theme.density.content_inset())
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .typography(TypeRole::Body.style(), &theme)
            .child(
                div()
                    .flex()
                    .gap(gap)
                    .child(ui::button(
                        control("button", BUTTON, &self.focus[0]),
                        ButtonVariant::Secondary,
                        &theme,
                        &self.modality,
                        window,
                        |_, _| {},
                    ))
                    .child(ui::icon_button(
                        control("icon-button", ICON_BUTTON, &self.focus[1]),
                        IconRole::Delete,
                        &theme,
                        &self.modality,
                        window,
                        |_, _| {},
                    )),
            )
            .child(div().w(px(NARROW)).child(ui::button(
                control("wrapped", WRAPPED, &self.focus[2]),
                ButtonVariant::Secondary,
                &theme,
                &self.modality,
                window,
                |_, _| {},
            )))
            .child(ui::switch(
                control("switch", SWITCH, &self.focus[3]),
                false,
                &theme,
                &self.modality,
                window,
                |_, _| {},
            ))
            .children(NUMBERS.map(|(label, text, tabular)| {
                let number = div()
                    .id(label)
                    .role(Role::Group)
                    .aria_label(label)
                    .flex_none()
                    .child(text);
                div().flex().child(if tabular {
                    number.tabular_figures()
                } else {
                    number
                })
            }))
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    let scale: f32 = std::env::var(SCALE).unwrap().parse().unwrap();
    let density = if std::env::var_os(COMPACT).is_some() {
        Density::Compact
    } else {
        Density::Comfortable
    };
    configure_dpi().unwrap();
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(move |cx| {
            ui::register_fonts(cx).unwrap();
            cx.set_global(probe_theme(density));
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    size(px(640.), px(640.)),
                    cx,
                ))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                window.set_window_title(PROBE);
                window.set_rem_size(px(16. * scale));
                cx.new(|cx| Probe {
                    focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
                    modality: FocusModality::default(),
                })
            })
            .unwrap();
        });
}

/// Logical bounds as left, top, right and bottom.
type Bounds = [f32; 4];

fn width(bounds: Bounds) -> f32 {
    bounds[2] - bounds[0]
}

fn height(bounds: Bounds) -> f32 {
    bounds[3] - bounds[1]
}

struct Shown {
    button: Bounds,
    icon_button: Bounds,
    wrapped: Bounds,
    switch: Bounds,
    numbers: Vec<Bounds>,
}

/// The probe's controls in logical pixels at the given text scale.
fn show(scale: f32, density: Density) -> Shown {
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--ignored",
            "--exact",
            "--nocapture",
            "--",
            "host::tests::controls::probe",
        ])
        .env(SCALE, scale.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if density == Density::Compact {
        command.env(COMPACT, "1");
    }
    let mut process = Process(command.spawn().expect("launch control probe process"));
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    // SAFETY: The probe owns this live window.
    let dpi = unsafe { GetDpiForWindow(window) } as f32;
    let bounds = |label: &str| -> Bounds {
        with_named_element(window, label, |element| {
            // SAFETY: Reads a property of an element of the probe's window.
            let rect = unsafe { element.CurrentBoundingRectangle() }.ok()?;
            let logical = |physical: i32| physical as f32 * 96. / dpi;
            Some([
                logical(rect.left),
                logical(rect.top),
                logical(rect.right),
                logical(rect.bottom),
            ])
        })
    };
    let shown = Shown {
        button: bounds(BUTTON),
        icon_button: bounds(ICON_BUTTON),
        wrapped: bounds(WRAPPED),
        switch: bounds(SWITCH),
        numbers: NUMBERS.iter().map(|(label, ..)| bounds(label)).collect(),
    };
    close(window);
    assert!(process.exit().success());
    shown
}

#[test]
fn controls_keep_role_heights_alignment_and_figures_under_text_scale_and_density() {
    // SAFETY: Bounds and DPI are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Physical pixels round each edge.
    let tolerance = 1.5;
    let normal = show(1., Density::Comfortable);
    let enlarged = show(1.5, Density::Comfortable);
    let compact = show(1., Density::Compact);

    for (scale, shown) in [(1., &normal), (1.5, &enlarged), (1., &compact)] {
        let nominal = ControlSize::Standard.height().0 * 16. * scale;
        for (name, control) in [
            (BUTTON, shown.button),
            (ICON_BUTTON, shown.icon_button),
            (SWITCH, shown.switch),
        ] {
            assert!(
                height(control) >= nominal - tolerance,
                "{name} at {scale}x is {} high, under the {nominal} minimum",
                height(control)
            );
        }
        // The icon button's hit area is the square of its row's height.
        assert!(
            (width(shown.icon_button) - height(shown.icon_button)).abs() <= tolerance,
            "icon button at {scale}x is not square"
        );
        assert!(
            (height(shown.button) - height(shown.icon_button)).abs() <= tolerance,
            "neighbors in a row differ in height at {scale}x"
        );
        // A long label wraps within its region and grows the control.
        assert!(
            width(shown.wrapped) <= NARROW + tolerance,
            "the wrapped button overflows its region at {scale}x"
        );
        assert!(
            height(shown.wrapped) > height(shown.button) + tolerance,
            "the long label did not wrap at {scale}x"
        );
        // Changing figures keep their width only with tabular figures.
        let [tabular_ones, tabular_eights, ones, eights] =
            [0, 1, 2, 3].map(|i| width(shown.numbers[i]));
        assert!(
            (tabular_ones - tabular_eights).abs() <= tolerance,
            "tabular figures differ in width at {scale}x"
        );
        assert!(
            (ones - eights).abs() > tolerance,
            "proportional figures should differ in width at {scale}x"
        );
    }

    // Enlarged text enlarges controls with their text.
    assert!(height(enlarged.button) > height(normal.button) + tolerance);
    assert!(width(enlarged.icon_button) > width(normal.icon_button) + tolerance);
    // Compact density tightens spacing without shrinking controls (LAY-009).
    let gap = |shown: &Shown| shown.icon_button[0] - shown.button[2];
    assert!(
        gap(&compact) < gap(&normal) - 0.5,
        "compact gap is not tighter"
    );
    for (name, comfortable, compact) in [
        (BUTTON, normal.button, compact.button),
        (ICON_BUTTON, normal.icon_button, compact.icon_button),
        (SWITCH, normal.switch, compact.switch),
    ] {
        assert!(
            (height(comfortable) - height(compact)).abs() <= tolerance,
            "compact density changed the {name} height"
        );
    }
}
