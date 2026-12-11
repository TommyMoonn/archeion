//! The About window: the application's identity, version and its public
//! links (DSN-007, SYS-004). Q.5 extends this view.

use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use ui::{Availability, Control, FocusModality, IconRole, Theme, Tone, TypeRole, Typography};

use super::{AboutContent, HostWindow};

/// A public Archeion page the About window opens in the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AboutLink {
    Website,
    Documentation,
    Changelog,
    Source,
}

impl AboutLink {
    pub const ALL: [Self; 4] = [
        Self::Website,
        Self::Documentation,
        Self::Changelog,
        Self::Source,
    ];

    pub fn url(self) -> &'static str {
        match self {
            Self::Website => "https://tommymoonn.github.io/archeion/",
            Self::Documentation => "https://tommymoonn.github.io/archeion/documentation/",
            Self::Changelog => "https://tommymoonn.github.io/archeion/documentation/changelog/",
            Self::Source => "https://github.com/TommyMoonn/archeion",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Website => "open-website",
            Self::Documentation => "open-documentation",
            Self::Changelog => "open-changelog",
            Self::Source => "open-source",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Website => "Website",
            Self::Documentation => "Documentation",
            Self::Changelog => "Changelog",
            Self::Source => "Source code",
        }
    }

    /// Where the link goes, shown beneath its label.
    fn location(self) -> &'static str {
        match self {
            Self::Website => "tommymoonn.github.io/archeion",
            Self::Documentation => "Archeion documentation",
            Self::Changelog => "Release history",
            Self::Source => "github.com/TommyMoonn/archeion",
        }
    }

    fn icon(self) -> IconRole {
        match self {
            Self::Website => IconRole::Website,
            Self::Documentation => IconRole::Help,
            Self::Changelog => IconRole::History,
            Self::Source => IconRole::Fork,
        }
    }
}

const OPENING: &str = "Available once the link that is opening is ready.";
/// The reference About column width.
const COLUMN_WIDTH: f32 = 420.;

pub(super) struct About {
    content: AboutContent,
    links: [FocusHandle; 4],
    failed: Option<AboutLink>,
}

impl About {
    pub(super) fn new(content: AboutContent, cx: &mut Context<HostWindow>) -> Self {
        Self {
            content,
            links: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            failed: None,
        }
    }

    pub(super) fn render(
        &self,
        theme: &Theme,
        modality: &FocusModality,
        window: &Window,
    ) -> AnyElement {
        let c = &theme.colors;
        let open_link = self.content.open_link;
        let availability = if self.content.opening {
            Availability::Unavailable(OPENING)
        } else {
            Availability::Available
        };
        let links = AboutLink::ALL
            .into_iter()
            .zip(&self.links)
            .map(|(link, focus)| {
                ui::action_row(
                    Control {
                        id: link.id(),
                        label: link.label().into(),
                        description: Some(link.location()),
                        focus,
                        availability,
                    },
                    link.icon(),
                    theme,
                    modality,
                    window,
                    move |window, cx| open_link(link, window, cx),
                )
                .debug_selector(move || link.id().into())
            });
        let failure = self.failed.map(|link| {
            let message: SharedString = format!(
                "Could not open the {} link. Try again.",
                link.label().to_lowercase()
            )
            .into();
            (Tone::Error, message)
        });
        let version: SharedString = format!("Version {}", self.content.version).into();
        div()
            .id("about")
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .px_6()
            .py_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_6()
                    .w_full()
                    .max_w(px(COLUMN_WIDTH))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .text_center()
                            .child(ui::logo(ui::layout::ABOUT_LOGO, theme, window))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("product-name")
                                            .role(Role::Heading)
                                            .aria_level(1)
                                            .aria_label("Archeion")
                                            .typography(TypeRole::PageTitle.style(), theme)
                                            .text_color(c.text_strong)
                                            .child("Archeion"),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::Meta.style(), theme)
                                            .text_color(c.muted)
                                            .child(gpui::text!(id = "version", version)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("about-links")
                            .role(Role::Navigation)
                            .aria_label("Archeion links")
                            .flex()
                            .flex_col()
                            .gap_1()
                            .w_full()
                            .children(links),
                    )
                    .child(
                        div()
                            .w_full()
                            .child(ui::status_line("about-feedback", failure, theme)),
                    ),
            )
            .into_any_element()
    }
}

impl HostWindow {
    /// Marks a link as opening. Returns false when this is not About or
    /// another link is still opening.
    pub fn begin_link(&mut self, cx: &mut Context<Self>) -> bool {
        let super::Body::About(about) = &mut self.body else {
            return false;
        };
        if about.content.opening {
            return false;
        }
        about.content.opening = true;
        about.failed = None;
        cx.notify();
        true
    }

    /// Ends the link that was opening; `failed` names it when it did not
    /// open, so its failure shows here.
    pub fn finish_link(&mut self, failed: Option<AboutLink>, cx: &mut Context<Self>) {
        if let super::Body::About(about) = &mut self.body {
            about.content.opening = false;
            about.failed = failed;
            cx.notify();
        }
    }
}
