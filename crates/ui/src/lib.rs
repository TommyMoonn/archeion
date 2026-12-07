//! Shared native presentation and interaction components.

mod brand;
mod controls;
mod focus;
mod fonts;
mod icons;
pub mod layout;
mod text;
mod text_input;
mod theme;
mod typography;

pub use brand::logo;
pub use controls::{
    Availability, ButtonVariant, CheckState, Control, button, checkbox, group, icon_button,
    icon_toggle, list_row, selection_mark, status, switch,
};
pub use focus::FocusModality;
pub use fonts::{ATKINSON_HYPERLEGIBLE, INTER_VARIABLE, LITERATA, SOURCE_SERIF_4, register_fonts};
pub use icons::{Assets, IconFamily, IconRole, icon};
pub use layout::{ControlSize, Density};
pub use text_input::{TextInput, TextInputEvent, bind_text_input_keys, text_entry_focused};
pub use theme::{Palette, Theme};
pub use typography::{DisplayRole, FontRole, ReaderChromeRole, TypeRole, TypeStyle, Typography};
