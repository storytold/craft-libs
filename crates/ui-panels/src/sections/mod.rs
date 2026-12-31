//! Sections and title rows: `TitleRow`, `FooterBar`, `Section`, `GroupBox`, `Panel` and the `JumpTabs` over a panel's
//! sections.

pub(crate) mod footer;
pub(crate) mod group_box;
pub(crate) mod jump_tabs;
#[cfg(feature = "suite")]
mod sample;
pub(crate) mod section;
pub(crate) mod stack;
pub(crate) mod title_row;
mod words;

// Panel.
pub(crate) mod panel;

pub use footer::{
    DialogButtonLook, DialogFooterLook, DialogRole, DropAction, DropActionOutput, DropActionStyle, FooterAction, FooterBar, FooterBarStyle,
    FooterButton, FooterDrop, FooterEdge, FooterOutput,
};
pub use group_box::{GroupBox, GroupBoxStyle};
pub use jump_tabs::{JumpSection, JumpTabs, JumpTabsOutput, JumpTabsStyle};
pub use section::{Section, SectionKeyOn, SectionOutput, SectionStyle};
pub use stack::{SectionStack, SectionStackOutput, SectionStackStyle, StackRows, StackSlot};
#[doc(hidden)]
pub use title_row::MenuRows;
pub use title_row::{
    GateLook, HeaderAction, HeaderCommand, HeaderStrength, QuietTitleRow, SectionHeaderLook, TitleActionLook, TitleAlign, TitleOutput, TitleRow,
    TitleRowStyle,
};
pub use words::SectionWords;

pub use panel::{Panel, PanelOutput, PanelStyle};

// Reorderable sections.
mod layout;
pub(crate) mod reorderable;

pub use layout::{SectionEvent, SectionKey, SectionLayout, SectionState};
pub use reorderable::{ReorderableSections, ReorderableSectionsOutput, SectionButton, SectionCommands, SectionSpec};
pub use words::ReorderableWords;
