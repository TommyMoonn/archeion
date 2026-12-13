//! The title bar every application window shares (LAY-001, LAY-004,
//! PLAT-010, FE-004).
//!
//! It replaces the caption Windows would draw. Its caption buttons are not
//! GPUI buttons: each marks its bounds as a native window-control area, which
//! the platform reports to Windows as that caption button's hit-test result.
//! The platform completes a press there as the native button's command, and
//! Windows offers Snap Layouts on the maximize target. The drag region is the
//! native caption, with its drag, double-click and system menu. The bar
//! handles no presses, so nothing it draws can take one from the platform.
//! Assistive technology invokes a caption button through the host's command
//! for the same operation.

use gpui::{
    AccessibleAction, AnyElement, App, Div, Hsla, InteractiveElement, ParentElement, Pixels, Role,
    Stateful, StatefulInteractiveElement, Styled, Window, WindowControlArea, div,
    prelude::FluentBuilder, px, rgb, svg,
};

use crate::{FocusModality, Theme, layout::BORDER};

/// A window's title-bar role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleBar {
    /// The main Library and Reader windows.
    Main,
    /// A dedicated utility window, such as Archive Manager or Settings.
    Utility,
}

impl TitleBar {
    /// The bar's height in logical pixels, which includes its boundary. It
    /// is not text-relative: like the native caption, its controls keep
    /// their size and hit areas when Windows text size changes.
    pub const fn height(self) -> Pixels {
        match self {
            Self::Main => px(38.),
            Self::Utility => px(32.),
        }
    }
}

/// The reference caption-button width.
const BUTTON_WIDTH: Pixels = px(42.);
const GLYPH: Pixels = px(16.);
/// The narrowest drag region the bar keeps beside a wide leading slot, so
/// the window stays movable.
const MIN_DRAG: Pixels = px(46.);
/// The platform's Close hover fill and glyph (CLR-011).
const CLOSE_HOVER: u32 = 0xC42B3A;
const CLOSE_GLYPH: u32 = 0xFFFFFF;

/// What a window's caption offers, and the host operation that performs a
/// caption command for that window. The host derives both from the native
/// window it creates, so the caption never offers what the frame cannot do.
#[derive(Clone, Copy)]
pub struct Caption {
    pub bar: TitleBar,
    pub maximizable: bool,
    pub command: fn(CaptionCommand, &mut Window, &mut App),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionCommand {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl CaptionCommand {
    /// The button's accessible name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Minimize => "Minimize window",
            Self::Maximize => "Maximize window",
            Self::Restore => "Restore window",
            Self::Close => "Close window",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Minimize => "caption-minimize",
            Self::Maximize | Self::Restore => "caption-maximize",
            Self::Close => "caption-close",
        }
    }

    fn area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::Maximize | Self::Restore => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Minimize => "caption/minimize.svg",
            Self::Maximize => "caption/maximize.svg",
            Self::Restore => "caption/restore.svg",
            Self::Close => "caption/close.svg",
        }
    }
}

/// The caption buttons, in order, for a window's capability and its actual
/// maximized state. Restore takes Maximize's place while the window is
/// maximized; a window that cannot maximize offers neither.
pub fn caption_commands(maximizable: bool, maximized: bool) -> Vec<CaptionCommand> {
    let size = match (maximizable, maximized) {
        (false, _) => None,
        (true, false) => Some(CaptionCommand::Maximize),
        (true, true) => Some(CaptionCommand::Restore),
    };
    [
        Some(CaptionCommand::Minimize),
        size,
        Some(CaptionCommand::Close),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Every embedded caption glyph by its asset path.
pub(crate) const FILES: [(&str, &[u8]); 4] = [
    (
        "caption/minimize.svg",
        include_bytes!("../assets/caption/minimize.svg"),
    ),
    (
        "caption/maximize.svg",
        include_bytes!("../assets/caption/maximize.svg"),
    ),
    (
        "caption/restore.svg",
        include_bytes!("../assets/caption/restore.svg"),
    ),
    (
        "caption/close.svg",
        include_bytes!("../assets/caption/close.svg"),
    ),
];

/// Feature content in the leading slot of the shared title bar.
pub enum TitleBarLeading {
    Content(AnyElement),
    /// The Library's navigation plane continues into the title bar. The
    /// remaining caption shares the workspace plane without a second divider.
    Sidebar(AnyElement),
}

/// The window's title bar: the optional `leading` feature content, a
/// draggable region that takes the remaining width, and the caption buttons
/// at a fixed trailing position. The leading slot may shrink, never the
/// caption buttons, so long leading content cannot move them; it is not a
/// drag region, so its actions never move the window.
pub fn title_bar(
    caption: &Caption,
    leading: Option<TitleBarLeading>,
    theme: &Theme,
    modality: &FocusModality,
    window: &Window,
) -> Stateful<Div> {
    let c = &theme.colors;
    let height = caption.bar.height();
    modality.set_chrome(height);
    let split = matches!(&leading, Some(TitleBarLeading::Sidebar(_)));
    let (fill, line) = match caption.bar {
        TitleBar::Main => (c.chrome, c.divider),
        TitleBar::Utility => (c.utility_chrome, c.quiet_divider),
    };
    let hit_height = if split { height } else { height - BORDER };
    let buttons = caption_commands(caption.maximizable, window.is_maximized())
        .into_iter()
        .map(|command| caption_button(command, caption.command, hit_height, split, theme));
    div()
        .id("title-bar")
        .debug_selector(|| "title-bar".into())
        .role(Role::TitleBar)
        .flex()
        .flex_none()
        .w_full()
        .h(height)
        .bg(if split { c.canvas } else { fill })
        .when(!split, |bar| bar.border_b(BORDER).border_color(line))
        .children(leading.map(|leading| {
            div()
                .id("title-bar-leading")
                .debug_selector(|| "title-bar-leading".into())
                .flex()
                .h_full()
                .min_w_0()
                .overflow_hidden()
                .child(match leading {
                    TitleBarLeading::Content(content) | TitleBarLeading::Sidebar(content) => {
                        content
                    }
                })
        }))
        .child(
            div()
                .id("title-bar-drag")
                .debug_selector(|| "title-bar-drag".into())
                .flex_1()
                .min_w(MIN_DRAG)
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(
            div()
                .id("caption-buttons")
                .role(Role::Group)
                .aria_label("Window controls")
                .flex()
                .flex_none()
                .h_full()
                .children(buttons),
        )
}

fn caption_button(
    command: CaptionCommand,
    run: fn(CaptionCommand, &mut Window, &mut App),
    height: Pixels,
    split: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let c = &theme.colors;
    // A contrast theme keeps its highlight pair for Close too.
    let (hover, glyph_hover): (Hsla, Hsla) = match command {
        CaptionCommand::Close if !c.contrast => (rgb(CLOSE_HOVER).into(), rgb(CLOSE_GLYPH).into()),
        _ if c.contrast => (c.chrome_hover, c.selected_text),
        _ => (c.chrome_hover, c.text_strong),
    };
    let id = command.id();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .group(id)
        .role(Role::Button)
        .aria_label(command.label())
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            run(command, window, cx);
        })
        .window_control_area(command.area())
        .flex()
        .items_center()
        .justify_center()
        .w(BUTTON_WIDTH)
        .h(height)
        // Align the glyphs with the inset Library wordmark without changing
        // the native caption hit rectangles.
        .when(split, |button| button.pt(px(4.)))
        .hover(move |style| style.bg(hover))
        .child(
            svg()
                .path(command.glyph())
                .size(GLYPH)
                .flex_none()
                .text_color(c.muted)
                .group_hover(id, move |style| style.text_color(glyph_hover)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caption_offers_restore_only_while_maximized_and_neither_without_the_capability() {
        use CaptionCommand::*;
        assert_eq!(caption_commands(true, false), [Minimize, Maximize, Close]);
        assert_eq!(caption_commands(true, true), [Minimize, Restore, Close]);
        assert_eq!(caption_commands(false, false), [Minimize, Close]);
        // A window without the capability never offers it, whatever its
        // reported state.
        assert_eq!(caption_commands(false, true), [Minimize, Close]);
        // Maximize and Restore are one native target with distinct names.
        assert_eq!(Maximize.area(), Restore.area());
        assert_ne!(Maximize.label(), Restore.label());
    }
}
