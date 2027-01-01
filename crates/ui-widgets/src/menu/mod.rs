//! Menu presets with `MenuItem` rows, menu-bar keys and mnemonics.

mod alternate;
pub mod bar;
pub(crate) mod edit;
pub(crate) mod icon_row;
pub(crate) mod item;
#[doc(hidden)]
pub mod level;
pub(crate) mod panel;
pub(crate) mod popup;
pub(crate) mod radial;
pub mod search;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod words;

pub use alternate::Alternate;
pub use bar::{MenuBar, MenuBarOutput, MenuBarStyle, MenuHelp, MenuTitle, MenuTitleLook, MenuTitlePad, MenuTitleRole, TitleFaceStyle};
pub(crate) use edit::text_menu;
pub use edit::{EditMenu, EditMenuOutput};
pub use icon_row::{MenuIcon, MenuIconRow, MenuIconRowOutput, MenuIconRowStyle};
pub use item::{
    ContextMenuShortcuts, MenuDetailPlace, MenuGutters, MenuIconScale, MenuIcons, MenuItem, MenuItemOutput, MenuItemStyle, MenuMnemonics,
    MenuShortcut, MenuShortcutType,
};
pub use level::ValueMark;
#[doc(hidden)]
pub use panel::forget_hidden_rows;
pub use panel::{GroupItem, PanelMenu, PanelMenuOutput, PanelRow};
#[doc(hidden)]
pub use popup::entry_rows;
#[doc(hidden)]
pub use popup::layer;
pub(crate) use popup::pick_values_from;
pub use popup::{
    CompanionLayerStyle, Menu, MenuFieldRow, MenuFieldRowOutput, MenuFieldRowStyle, MenuOutput, MenuPick, MenuRow, MenuStep, MenuStyle, menu_rows,
};
pub use radial::{
    BUTTON_IN_CONTROLS, MAX_ITEMS, RADIUS_IN_CONTROLS, RadialItem, RadialMenu, RadialMenuStyle, RadialOutput, RadialRing, RingHit, caption_rect,
    fit_center, hit, nearest_enabled, sector, slot_angle, slot_direction,
};
pub use search::{HelpEntry, SearchIndex, SearchWords, Synonyms, rank};
pub use words::MenuWords;
