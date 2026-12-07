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
pub use controls::{Control, button, group, icon_button, status, switch};
pub use focus::FocusModality;
pub use fonts::{ATKINSON_HYPERLEGIBLE, INTER_VARIABLE, LITERATA, SOURCE_SERIF_4, register_fonts};
pub use icons::{Assets, IconFamily, IconRole, icon};
pub use layout::{ControlSize, Density};
pub use text_input::{TextInput, bind_text_input_keys, text_entry_focused};
pub use theme::Theme;
pub use typography::{DisplayRole, FontRole, ReaderChromeRole, TypeRole, TypeStyle, Typography};
