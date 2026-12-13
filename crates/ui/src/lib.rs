//! Shared native presentation and interaction components.

mod brand;
mod chrome;
mod collection;
mod controls;
mod dialog;
mod feedback;
mod focus;
mod fonts;
mod icons;
pub mod layout;
mod loading;
mod menu;
mod motion;
mod overlay;
mod picker;
mod popover;
mod popup;
mod readiness;
mod scroll;
mod segmented;
mod slider;
mod text;
mod text_input;
mod theme;
mod tooltip;
mod typography;

pub use brand::logo;
pub use chrome::{Caption, CaptionCommand, TitleBar, TitleBarLeading, caption_commands, title_bar};
pub use collection::{
    collection_activation, collection_activation_with_modifiers, collection_item, png_image,
    rgba_image, selection_mark,
};
pub use controls::{
    Availability, ButtonVariant, CheckState, Control, FavoritePlacement, RowMark, action_row,
    button, checkbox, compact_icon_label_button, favorite_toggle, group, grouped_icon_button,
    icon_button, icon_label_button, icon_toggle, list_row, nav_item, nav_item_leaving,
    nav_item_with_extent, preference_row, preference_switch, removable_token, status, switch,
};
pub use dialog::{Dialog, Dismiss, Drawer, Request, dialog, drawer};
pub use feedback::{
    Expiry, Operation, Progress, Stage, Tone, empty_state, failure_state, notice, operation,
    page_empty_state, page_failure_state, panel_empty_state, panel_failure_state, status_line,
};
pub use focus::FocusModality;
pub use fonts::{ATKINSON_HYPERLEGIBLE, INTER_VARIABLE, LITERATA, SOURCE_SERIF_4, register_fonts};
pub use icons::{Assets, IconFamily, IconRole, icon};
pub use layout::{ControlSize, Density};
pub use loading::loading;
pub use menu::{Menu, MenuItem, MenuTrigger, context_menu, invokes_context_menu, menu_button};
pub use motion::{EMPHASIZED, PageEntry, STANDARD, ViewEntry, tween};
pub use overlay::region;
pub use picker::{Choice, SearchCopy, search_picker, select};
pub use popover::{Panel, popover};
pub use readiness::{Current, Readiness, Scoped};
pub use scroll::{Scroll, scroll_area};
pub use segmented::{Segment, icon_segmented, segmented};
pub use slider::{SliderRange, slider, splitter};
pub use text_input::{TextInput, TextInputEvent, bind_text_input_keys, text_entry_focused};
pub use theme::{Palette, Theme, ToneColors};
pub use typography::{
    DisplayRole, Extent, FontRole, ReaderChromeRole, TypeRole, TypeStyle, Typography,
};
