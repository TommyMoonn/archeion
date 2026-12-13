//! Shared logical geometry (LAY-007–LAY-011, CMP-002, A11Y-005).
//!
//! Values are the design's reference logical pixels at the 16-pixel reference
//! root: starting values, not test constants. Most are rems, so Windows text
//! enlargement, which the host
//! applies as the window's rem size, enlarges controls and spacing with their
//! text and never shrinks a hit area. Saved panel widths stay in logical
//! pixels because they are user geometry, not text-relative.
//!
//! GPUI's own spacing helpers (`p_1`, `gap_2`, …) already form the 4-pixel
//! reference scale (LAY-007); this module names only the roles the design
//! table defines. Window size limits belong to the native frame, and the
//! title bar's own geometry belongs to [`crate::TitleBar`].

use std::ops::RangeInclusive;

use gpui::{Pixels, Rems, px, rems};

/// A length in reference logical pixels that scales with the text size.
pub(crate) const fn reference(pixels: f32) -> Rems {
    rems(pixels / 16.)
}

/// Application density (LAY-009). It changes spacing, never the type scale,
/// control heights or Reader publication settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

impl Density {
    /// The inset between a window's content region and its collection.
    pub const fn content_inset(self) -> Rems {
        match self {
            Self::Comfortable => reference(20.),
            Self::Compact => reference(16.),
        }
    }

    /// The space between adjacent controls.
    pub const fn control_gap(self) -> Rems {
        match self {
            Self::Comfortable => reference(8.),
            Self::Compact => reference(6.),
        }
    }
}

/// Control-size roles (LAY-008, CMP-002). Neighbors align by role.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ControlSize {
    Compact,
    /// Ordinary controls and dialog actions.
    #[default]
    Standard,
    Prominent,
}

impl ControlSize {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Standard, Self::Prominent];

    /// The nominal minimum height and icon-button width. Enlarged text or a
    /// longer label may need more (TYP-015).
    pub const fn height(self) -> Rems {
        match self {
            Self::Compact => reference(32.),
            Self::Standard => reference(36.),
            Self::Prominent => reference(40.),
        }
    }

    /// The square reserved for an icon, whatever the glyph's shape (CMP-004).
    pub const fn icon_slot(self) -> Rems {
        match self {
            Self::Compact => reference(16.),
            Self::Standard => reference(20.),
            Self::Prominent => reference(24.),
        }
    }

    /// The drawn glyph size inside the slot.
    pub const fn glyph(self) -> Rems {
        match self {
            Self::Compact => reference(14.),
            Self::Standard => reference(16.),
            Self::Prominent => reference(20.),
        }
    }
}

/// Structural border thickness. Native rendering may snap it to a device
/// pixel (LAY-011).
pub const BORDER: Pixels = px(1.);

/// The stable gutter reserved by an ordinary vertical scroll area.
pub const SCROLL_GUTTER: Rems = reference(10.);

/// Corner radius roles (LAY-010). Use the smallest that fits; capsules use
/// GPUI's `rounded_full` and only for tags, status markers, switches and
/// progress tracks.
pub mod radius {
    use gpui::Rems;

    use super::reference;

    /// Nested items.
    pub const SMALL: Rems = reference(4.);
    /// Ordinary controls.
    pub const CONTROL: Rems = reference(6.);
    /// A segment inside a segmented control's frame: the control radius less
    /// the frame's inset and border.
    pub const SEGMENT: Rems = reference(2.);
    /// Menus and popovers.
    pub const MENU: Rems = reference(8.);
    pub const DIALOG: Rems = reference(8.);
    /// Established content groups only (DSN-002).
    pub const CARD: Rems = reference(12.);
}

/// Dialog content padding; reduce or reflow it when space is constrained.
pub const DIALOG_PADDING: Rems = reference(24.);
/// The margin that keeps a popup inside the available area (LAY-019).
pub const OVERLAY_INSET: Rems = reference(16.);

/// The logo beside the product name in About and Archive Manager (DSN-007).
pub const ABOUT_LOGO: Rems = reference(64.);
pub const ARCHIVE_MANAGER_LOGO: Rems = reference(68.);

/// The expanded Library sidebar (LAY-003). A usable saved width takes
/// precedence.
pub const SIDEBAR_WIDTH: Pixels = px(248.);
/// The expanded sidebar when the window is too narrow for [`SIDEBAR_WIDTH`].
pub const SIDEBAR_NARROW_WIDTH: Pixels = px(220.);
pub const SIDEBAR_WIDTHS: RangeInclusive<Pixels> = px(200.)..=px(360.);
/// The rail grows with its icon slots, independently of saved geometry.
pub const SIDEBAR_COLLAPSED_WIDTH: Rems = reference(56.);

/// The Book Details panel (LAY-021).
pub const DETAILS_WIDTH: Pixels = px(336.);
pub const DETAILS_WIDTHS: RangeInclusive<Pixels> = px(280.)..=px(480.);
/// The narrowest workspace that docks a pinned details panel. It is in rems
/// so enlarged text needs a wider window before the panel docks.
pub const DETAILS_DOCK_WIDTH: Rems = rems(75.);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn larger_roles_never_shrink_a_glyph_slot_or_hit_area() {
        for pair in ControlSize::ALL.windows(2) {
            let (smaller, larger) = (pair[0], pair[1]);
            assert!(smaller.height().0 < larger.height().0);
            assert!(smaller.icon_slot().0 < larger.icon_slot().0);
            assert!(smaller.glyph().0 < larger.glyph().0);
        }
        for size in ControlSize::ALL {
            assert!(size.glyph().0 <= size.icon_slot().0, "{size:?}");
            assert!(size.icon_slot().0 < size.height().0, "{size:?}");
        }
    }

    #[test]
    fn compact_density_reduces_spacing_only() {
        let (comfortable, compact) = (Density::Comfortable, Density::Compact);
        assert_eq!(Density::default(), comfortable);
        assert!(compact.content_inset().0 < comfortable.content_inset().0);
        assert!(compact.control_gap().0 < comfortable.control_gap().0);
        assert!(compact.control_gap().0 > 0.);
    }

    #[test]
    fn panel_widths_fall_within_their_resize_ranges() {
        assert!(SIDEBAR_WIDTHS.contains(&SIDEBAR_WIDTH));
        assert!(SIDEBAR_WIDTHS.contains(&SIDEBAR_NARROW_WIDTH));
        assert!(SIDEBAR_COLLAPSED_WIDTH.to_pixels(px(16.)) < *SIDEBAR_WIDTHS.start());
        assert!(DETAILS_WIDTHS.contains(&DETAILS_WIDTH));
    }
}
