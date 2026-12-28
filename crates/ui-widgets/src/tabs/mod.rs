//! `TabStrip`, `Tab` and `DocumentTabs`.

mod words;

// Tab and the strip rules.
mod rules;
pub(crate) mod tab;

pub use rules::{
    CloseSide, DialogTabLook, DocumentTabLook, FitMode, OverflowMenu, OverflowPlace, PanelTabLook, TabAlign, TabCloseLook, TabKind, TabSpacing,
    TabTitleWidth, TabWidth, TextTabHeight, TextTabLook, close_side,
};
pub use tab::{Tab, TabOutput, TabPartEvent, TabRole, TabShows, TabStyle};
pub use words::TabWords;

pub use rules::DocumentTabHeight;

// The strip and the document tabs.
pub(crate) mod document;
pub(crate) mod strip;

pub use document::{DocumentTab, DocumentTabs, DocumentTabsEvent, DocumentTabsOutput, TabCloses};
pub use strip::{StripEnd, StripLayout, TabEntryKeys, TabEntryLabels, TabMark, TabMarks, TabRoles, TabStrip, TabStripOutput, TabStripStyle, TornOff};
pub use words::StripWords;

mod content_entry;
pub use content_entry::{ContentEntry, ContentEntryFrame};
mod presence;
pub use presence::{TabPresence, TabPresenceFrame};
mod underline;
pub use underline::{SlidingUnderline, UnderlineFrame};
