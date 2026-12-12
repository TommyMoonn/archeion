//! The Settings window: the preferences this build supports, committed
//! through the host's single preference owner (SET-001, SET-003, DSET).
//! O extends this view to the full Settings contract.

use domain::preferences::StartupBehavior;
use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, rems,
};
use ui::{
    Availability, ButtonVariant, Control, ControlSize, FocusModality, Segment, Theme, Tone,
    TypeRole, Typography,
};

use super::{HostWindow, Setting, SettingsContent};

const BUSY: &str = "Available once the current change is saved.";
/// The settings page's reading width (DSET, LAY-014).
const PAGE_WIDTH: f32 = 40.;

pub(super) struct Settings {
    content: SettingsContent,
    startup: [FocusHandle; 2],
    pub(super) remember: FocusHandle,
    reset: FocusHandle,
    animations: FocusHandle,
}

impl Settings {
    pub(super) fn new(content: SettingsContent, cx: &mut Context<HostWindow>) -> Self {
        let stop = || cx.focus_handle().tab_stop(true);
        Self {
            content,
            startup: [stop(), stop()],
            remember: stop(),
            reset: stop(),
            animations: stop(),
        }
    }

    pub(super) fn render(
        &self,
        theme: &Theme,
        modality: &FocusModality,
        window: &Window,
    ) -> AnyElement {
        let c = &theme.colors;
        let SettingsContent {
            startup,
            remember_placement,
            animations,
            busy,
            error,
            change,
        } = self.content;
        let unavailable = busy.then_some(BUSY);
        let availability = match unavailable {
            Some(reason) => Availability::Unavailable(reason),
            None => Availability::Available,
        };
        let [last, manager] = &self.startup;
        let startup_choice = ui::segmented(
            "startup-behavior",
            "When Archeion starts",
            vec![
                Segment {
                    id: "startup-last-archive",
                    value: StartupBehavior::OpenLastArchive,
                    label: "Open last archive".into(),
                    focus: last,
                    unavailable,
                },
                Segment {
                    id: "startup-archive-manager",
                    value: StartupBehavior::ShowArchiveManager,
                    label: "Show Archive Manager".into(),
                    focus: manager,
                    unavailable,
                },
            ],
            startup,
            ControlSize::Standard,
            theme,
            modality,
            window,
            move |behavior, _, cx: &mut App| change(Setting::Startup(behavior), cx),
        );
        let remember = ui::preference_switch(
            Control {
                id: "remember-placement",
                label: "Remember window size and position".into(),
                description: None,
                focus: &self.remember,
                availability,
            },
            remember_placement,
            theme,
            modality,
            window,
            move |_, cx| change(Setting::ToggleRememberPlacement, cx),
        )
        .debug_selector(|| "remember-placement".into());
        let reset = ui::button(
            Control {
                id: "reset-placement",
                label: "Reset window".into(),
                description: None,
                focus: &self.reset,
                availability,
            },
            ButtonVariant::Secondary,
            theme,
            modality,
            window,
            move |_, cx| change(Setting::ResetWindow, cx),
        )
        .debug_selector(|| "reset-placement".into());
        let motion = ui::preference_switch(
            Control {
                id: "animations",
                label: "Animations".into(),
                description: None,
                focus: &self.animations,
                availability,
            },
            animations,
            theme,
            modality,
            window,
            move |_, cx| change(Setting::ToggleAnimations, cx),
        )
        .debug_selector(|| "animations".into());
        let status = error.map(|error| (Tone::Error, error.into()));
        div()
            .id("settings")
            .role(Role::Main)
            .aria_label("Settings")
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .px_8()
            .py_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .w_full()
                    .max_w(rems(PAGE_WIDTH))
                    .child(
                        div()
                            .id("settings-heading")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label("Settings")
                            .typography(TypeRole::PageTitle.style(), theme)
                            .text_color(c.text_strong)
                            .child("Settings"),
                    )
                    .child(ui::group("general-settings", "General", theme).child(
                        ui::preference_row(
                            "startup-row",
                            "When Archeion starts",
                            Some("Choose what opens with Archeion."),
                            theme,
                            startup_choice,
                        ),
                    ))
                    .child(
                        ui::group("window-settings", "Window", theme)
                            .child(ui::preference_row(
                                "remember-row",
                                "Remember window size and position",
                                Some("Restores the Library window where you left it."),
                                theme,
                                div().flex().child(remember),
                            ))
                            .child(ui::preference_row(
                                "reset-row",
                                "Reset window",
                                Some(
                                    "Forgets the saved size and position and restores the default.",
                                ),
                                theme,
                                div().flex().child(reset),
                            )),
                    )
                    .child(ui::group("appearance-settings", "Appearance", theme).child(
                        ui::preference_row(
                            "animations-row",
                            "Animations",
                            Some("Enable subtle app transitions."),
                            theme,
                            div().flex().child(motion),
                        ),
                    ))
                    .child(
                        ui::status_line("settings-feedback", status, theme)
                            // The pending write is announced, never shown:
                            // its controls keep their labels and stay
                            // unavailable until it settles (STATE-016,
                            // STATE-031, COPY-011).
                            .when(busy && error.is_none(), |line| {
                                line.aria_label("Saving settings")
                            }),
                    ),
            )
            .into_any_element()
    }
}

impl HostWindow {
    /// Presents the settings as the host now has them.
    pub fn set_settings(
        &mut self,
        startup: StartupBehavior,
        remember_placement: bool,
        animations: bool,
        busy: bool,
        error: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if let super::Body::Settings(settings) = &mut self.body {
            let content = &mut settings.content;
            content.startup = startup;
            content.remember_placement = remember_placement;
            content.animations = animations;
            content.busy = busy;
            content.error = error;
            cx.notify();
        }
    }
}
