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
    DialogButtonLook, DialogFooterLook, DialogRole, DropAction, DropActionOutput, DropActionStyle, FooterAction, FooterBar, FooterButton, FooterDrop,
    FooterEdge, FooterOutput,
};
pub use group_box::{GroupBox, GroupBoxStyle};
<<<<<<< HEAD
pub use jump_tabs::{JumpSection, JumpTabs, JumpTabsOutput};
pub use section::{Section, SectionOutput, SectionStyle};
pub use stack::{SectionStack, SectionStackOutput, SectionStackStyle, StackRows, StackSlot};
#[doc(hidden)]
pub use title_row::MenuRows;
pub use title_row::{GateLook, HeaderAction, HeaderCommand, HeaderStrength, QuietTitleRow, TitleOutput, TitleRow, TitleRowStyle};
=======
pub use section::{Section, SectionKeyOn, SectionOutput, SectionStyle};
pub use stack::{SectionStack, SectionStackOutput, SectionStackStyle, StackRows, StackSlot};
#[doc(hidden)]
pub use title_row::MenuRows;
pub use title_row::{
    HeaderAction, HeaderCommand, HeaderStrength, QuietTitleRow, SectionHeaderLook, TitleAlign, TitleOutput, TitleRow, TitleRowStyle,
};
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
pub use words::SectionWords;

pub use panel::{Panel, PanelOutput, PanelStyle};

// Reorderable sections.
mod layout;
pub(crate) mod reorderable;

pub use layout::{SectionEvent, SectionKey, SectionLayout, SectionState};
pub use reorderable::{ReorderableSections, ReorderableSectionsOutput, SectionButton, SectionCommands, SectionSpec};
pub use words::ReorderableWords;
