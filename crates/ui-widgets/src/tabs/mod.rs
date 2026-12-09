//! `TabStrip`, `Tab` and `DocumentTabs`.

mod words;

// Tab and the strip rules.
mod rules;
pub(crate) mod tab;

<<<<<<< HEAD
pub use rules::{CloseSide, DocumentTabLook, FitMode, OverflowMenu, OverflowPlace, PanelTabLook, TabCloseLook, TabKind, TextTabLook, close_side};
pub use tab::{Tab, TabOutput, TabPartEvent, TabRole, TabShows, TabStyle};
=======
pub use rules::{
    CloseSide, DialogTabLook, DocumentTabLook, FitMode, OverflowMenu, OverflowPlace, PanelTabLook, TabAlign, TabCloseLook, TabKind, TabSpacing,
    TabWidth, TextTabLook, close_side,
};
pub use tab::{Tab, TabOutput, TabPartEvent, TabRole, TabStyle};
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
pub use words::TabWords;

// The strip and the document tabs.
pub(crate) mod document;
pub(crate) mod strip;

pub use document::{DocumentTab, DocumentTabs, DocumentTabsEvent, DocumentTabsOutput, TabCloses};
pub use strip::{StripEnd, StripLayout, TabEntryKeys, TabRoles, TabStrip, TabStripOutput, TabStripStyle, TornOff};
pub use words::StripWords;

mod content_entry;
pub use content_entry::{ContentEntry, ContentEntryFrame};
mod presence;
pub use presence::{TabPresence, TabPresenceFrame};
mod underline;
pub use underline::{SlidingUnderline, UnderlineFrame};
