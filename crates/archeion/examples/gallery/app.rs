//! The gallery window: section navigation, the appearance controls that
//! restyle every section at once, an activity log, and the helpers the
//! sections share.

mod controls;
mod foundations;
mod mock;
mod states;
mod surfaces;

use std::{cell::RefCell, collections::HashMap};

use domain::theme::{BuiltinTheme, Color, ContrastColors, ResolvedTheme};
use gpui::{
    AnyElement, App, AppContext, Context, Div, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Render, Role, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use ui::{
    Availability, ButtonVariant, Choice, Control, ControlSize, Density, FocusModality, IconFamily,
    IconRole, Scroll, Segment, SliderRange, Theme, TypeRole, Typography,
};

pub fn run() {
    if let Err(error) = configure_dpi() {
        eprintln!("Could not enable per-monitor DPI awareness: {error}");
    }
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(|cx| {
            if let Err(error) = ui::register_fonts(cx) {
                eprintln!("Could not load the bundled fonts: {error:#}");
            }
            ui::bind_text_input_keys(cx);
            cx.set_global(Look::default().theme());
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    size(px(1320.), px(880.)),
                    cx,
                ))),
                ..Default::default()
            };
            let opened = cx.open_window(options, |window, cx| {
                window.set_window_title("Archeion component gallery");
                cx.new(|cx| Gallery::new(window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(error) = opened.await {
                    eprintln!("Could not open the gallery: {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}

fn configure_dpi() -> std::io::Result<()> {
    use windows_sys::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
    };
    let context = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2;
    // SAFETY: Called once at startup, before GPUI creates any window.
    if unsafe { SetProcessDpiAwarenessContext(context) } != 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    // The executable's manifest may already have configured this process.
    // SAFETY: Both arguments are valid awareness contexts.
    if unsafe { AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), context) } != 0 {
        Ok(())
    } else {
        Err(error)
    }
}

/// The palettes the host can publish: the two built-ins and the treatment
/// for an active Windows contrast theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaletteChoice {
    Dark,
    Light,
    Contrast,
}

/// The classic High Contrast Black system colors, so the contrast treatment
/// can be reviewed without changing the Windows setting.
const HIGH_CONTRAST: ContrastColors = ContrastColors {
    window: Color::opaque(0x000000),
    window_text: Color::opaque(0xFFFFFF),
    highlight: Color::opaque(0x1AEBFF),
    highlight_text: Color::opaque(0x000000),
    hot_light: Color::opaque(0xFFFF00),
    gray_text: Color::opaque(0x3FF23F),
};

/// The appearance inputs the host normally resolves from preferences and
/// Windows, chosen here directly.
struct Look {
    palette: PaletteChoice,
    animate: bool,
    icons: IconFamily,
    density: Density,
    /// The Windows text scale, applied as the window's rem size.
    scale: f64,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            palette: PaletteChoice::Dark,
            animate: true,
            icons: IconFamily::default(),
            density: Density::default(),
            scale: 1.,
        }
    }
}

impl Look {
    fn resolved(palette: PaletteChoice) -> ResolvedTheme {
        match palette {
            PaletteChoice::Dark => ResolvedTheme::builtin(BuiltinTheme::Dark),
            PaletteChoice::Light => ResolvedTheme::builtin(BuiltinTheme::Light),
            PaletteChoice::Contrast => ResolvedTheme::system_contrast(HIGH_CONTRAST),
        }
    }

    /// The theme exactly as the host builds it from these inputs.
    fn theme(&self) -> Theme {
        let resolved = Self::resolved(self.palette);
        Theme {
            dark: resolved.base() == BuiltinTheme::Dark,
            colors: archeion::appearance::palette(&resolved),
            animate: self.animate,
            icons: self.icons,
            density: self.density,
            interface: ui::INTER_VARIABLE.into(),
            display: ui::SOURCE_SERIF_4.into(),
            monospace: "Consolas".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Foundations,
    Icons,
    Buttons,
    Fields,
    Choices,
    Menus,
    Overlays,
    Scrolling,
    Loading,
    Feedback,
}

impl Section {
    const ALL: [Self; 10] = [
        Self::Foundations,
        Self::Icons,
        Self::Buttons,
        Self::Fields,
        Self::Choices,
        Self::Menus,
        Self::Overlays,
        Self::Scrolling,
        Self::Loading,
        Self::Feedback,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Foundations => "nav-foundations",
            Self::Icons => "nav-icons",
            Self::Buttons => "nav-buttons",
            Self::Fields => "nav-fields",
            Self::Choices => "nav-choices",
            Self::Menus => "nav-menus",
            Self::Overlays => "nav-overlays",
            Self::Scrolling => "nav-scrolling",
            Self::Loading => "nav-loading",
            Self::Feedback => "nav-feedback",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Foundations => "Foundations",
            Self::Icons => "Icons",
            Self::Buttons => "Buttons and toggles",
            Self::Fields => "Text fields",
            Self::Choices => "Segments and sliders",
            Self::Menus => "Menus and pickers",
            Self::Overlays => "Dialogs and tooltips",
            Self::Scrolling => "Scrolling",
            Self::Loading => "Readiness and loading",
            Self::Feedback => "Notices and progress",
        }
    }

    fn icon(self) -> IconRole {
        match self {
            Self::Foundations => IconRole::Theme,
            Self::Icons => IconRole::Image,
            Self::Buttons => IconRole::SelectItems,
            Self::Fields => IconRole::Edit,
            Self::Choices => IconRole::Adjust,
            Self::Menus => IconRole::More,
            Self::Overlays => IconRole::Maximize,
            Self::Scrolling => IconRole::ListView,
            Self::Loading => IconRole::Time,
            Self::Feedback => IconRole::Info,
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Self::Foundations => {
                "Brand artwork, the resolved color roles, type roles, bundled fonts and shared geometry."
            }
            Self::Icons => {
                "Every semantic icon role in the selected family, and each role across all bundled families."
            }
            Self::Buttons => {
                "Buttons, icon actions, switches, checkboxes, selectable rows, navigation items and preference rows in every availability."
            }
            Self::Fields => {
                "Native single-line fields with IME, clipboard, undo, validation and search clearing."
            }
            Self::Choices => {
                "Segmented choices at each control size, icon segments and preference sliders."
            }
            Self::Menus => {
                "Action menus, context menus, selects and the searchable picker, with disabled and blocked entries."
            }
            Self::Overlays => {
                "Blocking dialogs, nested confirmation, dismissal rules, focus restoration, tooltips and F6 regions."
            }
            Self::Scrolling => {
                "The shared scroll region: stable gutter, proportional thumb, keyboard scrolling and focus reveal."
            }
            Self::Loading => {
                "Scoped readiness driving the one routine loading indicator, empty and failure states."
            }
            Self::Feedback => {
                "Inline notices in each tone, self-dismissing notices and long-running operation progress."
            }
        }
    }
}

/// Focus handles by control, created on first use and kept for the life of
/// the window, as a view keeps the handles of the controls it draws.
#[derive(Default)]
struct Handles(RefCell<HashMap<&'static str, FocusHandle>>);

impl Handles {
    fn get(&self, key: &'static str, cx: &App) -> FocusHandle {
        self.0
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    fn many<const N: usize>(&self, keys: [&'static str; N], cx: &App) -> [FocusHandle; N] {
        keys.map(|key| self.get(key, cx))
    }
}

struct Gallery {
    modality: FocusModality,
    root: FocusHandle,
    focus: Handles,
    section: Section,
    look: Look,
    page: Scroll,
    sidebar: Scroll,
    events: u64,
    log: Vec<SharedString>,
    controls: controls::State,
    surfaces: surfaces::State,
    states: states::State,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let modality = FocusModality::default();
        let root = cx.focus_handle();
        window.focus(&root, cx);
        let look = Look::default();
        frame(window, look.theme().dark);
        Self {
            controls: controls::State::new(&modality, window, cx),
            surfaces: surfaces::State::new(&modality, cx),
            states: states::State::default(),
            modality,
            root,
            focus: Handles::default(),
            section: Section::Foundations,
            look,
            page: Scroll::default(),
            sidebar: Scroll::default(),
            events: 0,
            log: Vec::new(),
        }
    }

    /// Records what a control did, newest first.
    fn log(&mut self, message: impl Into<SharedString>) {
        self.events += 1;
        let entry = format!("{}. {}", self.events, message.into());
        self.log.insert(0, entry.into());
        self.log.truncate(10);
    }

    /// Publishes the current look to the window, as the host's appearance
    /// owner does for every window.
    fn apply_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.look.theme();
        frame(window, theme.dark);
        window.set_rem_size(px(16. * self.look.scale as f32));
        cx.set_global(theme);
        window.refresh();
    }

    fn appearance_bar(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = self.modality.clone();
        let [
            dark,
            light,
            contrast,
            comfortable,
            compact,
            icons,
            motion,
            scale,
        ] = self.focus.many(
            [
                "look-dark",
                "look-light",
                "look-contrast",
                "look-comfortable",
                "look-compact",
                "look-icons",
                "look-motion",
                "look-scale",
            ],
            cx,
        );
        let palette = ui::segmented(
            "look-palette",
            "Theme",
            vec![
                segment("look-palette-dark", PaletteChoice::Dark, "Dark", &dark),
                segment("look-palette-light", PaletteChoice::Light, "Light", &light),
                segment(
                    "look-palette-contrast",
                    PaletteChoice::Contrast,
                    "High contrast",
                    &contrast,
                ),
            ],
            self.look.palette,
            ControlSize::Compact,
            theme,
            &m,
            window,
            on_value(cx, |gallery, value, window, cx| {
                gallery.look.palette = value;
                gallery.apply_look(window, cx);
            }),
        );
        let density = ui::segmented(
            "look-density",
            "Density",
            vec![
                segment(
                    "look-density-comfortable",
                    Density::Comfortable,
                    "Comfortable",
                    &comfortable,
                ),
                segment(
                    "look-density-compact",
                    Density::Compact,
                    "Compact",
                    &compact,
                ),
            ],
            self.look.density,
            ControlSize::Compact,
            theme,
            &m,
            window,
            on_value(cx, |gallery, value, window, cx| {
                gallery.look.density = value;
                gallery.apply_look(window, cx);
            }),
        );
        let choose_family = on_value(cx, |gallery, value, window, cx| {
            gallery.look.icons = value;
            gallery.apply_look(window, cx);
        });
        let family = ui::select(
            control(
                "look-icon-family",
                "Icon family",
                &icons,
                Availability::Available,
            ),
            IconFamily::ALL
                .iter()
                .map(|&family| Choice {
                    value: family,
                    label: family.name().into(),
                    unavailable: None,
                })
                .collect(),
            &self.look.icons,
            theme,
            &m,
            window,
            cx,
            choose_family,
        );
        let animations = ui::switch(
            control(
                "look-motion",
                "Animations",
                &motion,
                Availability::Available,
            ),
            self.look.animate,
            theme,
            &m,
            window,
            on(cx, |gallery, window, cx| {
                gallery.look.animate = !gallery.look.animate;
                gallery.apply_look(window, cx);
            }),
        );
        let text_size = ui::slider(
            control("look-scale", "Text size", &scale, Availability::Available),
            self.look.scale,
            SliderRange::new(1., 2.25, 0.25),
            format!("{:.0}%", self.look.scale * 100.).into(),
            theme,
            &m,
            window,
            on_value(cx, |gallery, value, window, cx| {
                gallery.look.scale = value;
                gallery.apply_look(window, cx);
            }),
        );
        let labelled = |label: &'static str, control: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(caption(label, theme))
                .child(control)
        };
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_x(px(20.))
            .gap_y_3()
            .child(labelled("Theme", palette.into_any_element()))
            .child(labelled("Density", density.into_any_element()))
            .child(labelled(
                "Icons",
                div().w(px(170.)).child(family).into_any_element(),
            ))
            .child(labelled(
                "Text size (Windows scale)",
                div().w(px(240.)).flex().child(text_size).into_any_element(),
            ))
            .child(div().w(px(170.)).child(animations))
            .into_any_element()
    }

    fn sidebar(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &theme.colors;
        let m = self.modality.clone();
        let items = Section::ALL.map(|section| {
            let focus = self.focus.get(section.id(), cx);
            ui::nav_item(
                control(
                    section.id(),
                    section.label(),
                    &focus,
                    Availability::Available,
                ),
                section.icon(),
                self.section == section,
                true,
                theme,
                &m,
                window,
                on(cx, move |gallery, _, _| {
                    if gallery.section != section {
                        gallery.section = section;
                        gallery.page = Scroll::default();
                    }
                }),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(ui::logo(gpui::rems(2.5), theme, window))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .typography(TypeRole::ApplicationTitle.style(), theme)
                                    .text_color(c.text_strong)
                                    .child("Archeion"),
                            )
                            .child(caption("Component gallery", theme)),
                    ),
            )
            .child(div().flex().flex_col().gap_0p5().children(items))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pt_3()
                    .border_t_1()
                    .border_color(c.divider)
                    .child(
                        div()
                            .typography(TypeRole::Caption.style(), theme)
                            .text_color(c.muted)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Activity"),
                    )
                    .children(self.log.iter().enumerate().map(|(index, entry)| {
                        div()
                            .typography(TypeRole::Caption.style(), theme)
                            .text_color(if index == 0 { c.text } else { c.muted })
                            .child(entry.clone())
                    }))
                    .when(self.log.is_empty(), |log| {
                        log.child(caption(
                            "Use any control; what it runs appears here.",
                            theme,
                        ))
                    }),
            )
            .into_any_element()
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let c = &theme.colors;
        let m = self.modality.clone();
        let content = match self.section {
            Section::Foundations => self.foundations(&theme, window, cx),
            Section::Icons => self.icons(&theme, cx),
            Section::Buttons => self.buttons(&theme, window, cx),
            Section::Fields => self.fields(&theme, window, cx),
            Section::Choices => self.choices(&theme, window, cx),
            Section::Menus => self.menus(&theme, window, cx),
            Section::Overlays => self.overlays(&theme, window, cx),
            Section::Scrolling => self.scrolling(&theme, window, cx),
            Section::Loading => self.loading(&theme, window, cx),
            Section::Feedback => self.feedback(&theme, window, cx),
        };
        let dialogs = self.dialogs(&theme, window, cx);
        let toolbar = self.appearance_bar(&theme, window, cx);
        let sidebar = self.sidebar(&theme, window, cx);
        let [sections, appearance, page] = self
            .focus
            .many(["region-sections", "region-appearance", "region-page"], cx);
        let sidebar = ui::scroll_area(
            ui::region(div().id("sections"), "Sections", &sections, &m)
                .w(px(260.))
                .flex_none()
                .h_full()
                .border_r_1()
                .border_color(c.divider),
            &self.sidebar,
            &theme,
            &m,
            sidebar,
        );
        let toolbar = ui::region(div().id("appearance"), "Appearance", &appearance, &m)
            .flex_none()
            .px(theme.density.content_inset())
            .py_3()
            .border_b_1()
            .border_color(c.divider)
            .child(toolbar);
        let header = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("section-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .typography(TypeRole::PageTitle.style(), &theme)
                    .text_color(c.text_strong)
                    .child(self.section.label()),
            )
            .child(
                div()
                    .max_w(px(760.))
                    .typography(TypeRole::BodyLarge.style(), &theme)
                    .text_color(c.muted)
                    .child(self.section.summary()),
            );
        let page = ui::scroll_area(
            ui::region(div().id("page"), self.section.label(), &page, &m)
                .flex_1()
                .min_h_0(),
            &self.page,
            &theme,
            &m,
            div()
                .flex()
                .flex_col()
                .gap(px(28.))
                .p(theme.density.content_inset())
                .pb(px(64.))
                .child(header)
                .child(content),
        );
        let root = m.track(div().id("gallery"), &self.root);
        root.tab_group()
            .size_full()
            .flex()
            .bg(c.canvas)
            .text_color(c.text)
            .typography(TypeRole::Body.style(), &theme)
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            })
            .child(sidebar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(toolbar)
                    .child(page),
            )
            .children(dialogs)
    }
}

/// Matches the native caption to the palette's base, as the host does.
fn frame(window: &Window, dark: bool) {
    if let Err(error) = archeion::native_window::set_dark_frame(window, dark) {
        eprintln!("Could not match the window frame to the appearance: {error}");
    }
}

/// A control callback that changes the gallery and redraws it.
fn on(
    cx: &Context<Gallery>,
    change: impl Fn(&mut Gallery, &mut Window, &mut Context<Gallery>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let this = cx.entity().downgrade();
    move |window, cx| {
        this.update(cx, |gallery, cx| {
            change(gallery, window, cx);
            cx.notify();
        })
        .ok();
    }
}

/// A value callback, such as a select's or slider's, that changes the
/// gallery and redraws it.
fn on_value<T: 'static>(
    cx: &Context<Gallery>,
    change: impl Fn(&mut Gallery, T, &mut Window, &mut Context<Gallery>) + 'static,
) -> impl Fn(T, &mut Window, &mut App) + 'static {
    let this = cx.entity().downgrade();
    move |value, window, cx| {
        this.update(cx, |gallery, cx| {
            change(gallery, value, window, cx);
            cx.notify();
        })
        .ok();
    }
}

/// A callback that only records `message` in the activity log.
fn logged(
    cx: &Context<Gallery>,
    message: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let message = message.into();
    on(cx, move |gallery, _, _| gallery.log(message.clone()))
}

fn control<'a>(
    id: &'static str,
    label: impl Into<SharedString>,
    focus: &'a FocusHandle,
    availability: Availability,
) -> Control<'a> {
    Control {
        id,
        label: label.into(),
        description: None,
        focus,
        availability,
    }
}

/// A titled demonstration with a note on what to try.
fn block(
    id: &'static str,
    title: &'static str,
    note: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    let c = &theme.colors;
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap_3()
        .pb(px(28.))
        .border_b_1()
        .border_color(c.divider)
        .child(
            div()
                .id("block-title")
                .role(Role::Heading)
                .aria_level(2)
                .typography(TypeRole::Heading.style(), theme)
                .text_color(c.text_strong)
                .child(title),
        )
        .child(
            div()
                .max_w(px(760.))
                .typography(TypeRole::SupportingBody.style(), theme)
                .text_color(c.muted)
                .child(note),
        )
}

/// A wrapping row of controls at the density's control gap.
fn row(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme.density.control_gap())
}

fn caption(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .typography(TypeRole::Caption.style(), theme)
        .text_color(theme.colors.muted)
        .child(text.into())
}

/// A control with a caption naming the state it demonstrates.
fn labelled(label: impl Into<SharedString>, control: impl IntoElement, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap_1p5()
        .child(caption(label, theme))
        .child(control)
}

/// A text that leaks once per distinct gallery row, for the element ids of
/// generated rows, which controls take as `&'static str`.
fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

const BLOCKED: &str = "Choose an archive first.";
const BUSY: &str = "Unavailable while an operation is in progress.";

/// A button built from plain values, for action rows.
#[allow(clippy::too_many_arguments)]
fn action(
    id: &'static str,
    label: &'static str,
    focus: &FocusHandle,
    variant: ButtonVariant,
    availability: Availability,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    ui::button(
        control(id, label, focus, availability),
        variant,
        theme,
        modality,
        window,
        run,
    )
    .into_any_element()
}

fn segment<'a, T>(
    id: &'static str,
    value: T,
    label: &'static str,
    focus: &'a FocusHandle,
) -> Segment<'a, T> {
    Segment {
        id,
        value,
        label: label.into(),
        focus,
        unavailable: None,
    }
}
