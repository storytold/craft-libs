//! Panel and overlay patterns: `Panel`, `Inspector`, `HistoryPanel`, `EventsPanel`, `ModifierKeysPanel`, `CommandPalette` (a centred
//! box, in place under a search box through `PaletteFace::InPlace`, or docked in a panel through `PaletteFace::Docked`) and `Tour`.

mod words;

// Inspector.
pub(crate) mod inspector;

pub use inspector::{Inspector, InspectorEmptyLook};

// History and modifier keys.
pub(crate) mod history;
pub(crate) mod modifier_keys;

// Events.
pub(crate) mod events;

pub use events::{EventsPanel, EventsPanelOutput};
pub use history::{HistoryEvent, HistoryFooter, HistoryKey, HistoryPanel, HistoryPanelOutput, HistoryRow, RedoStepInk};
pub use modifier_keys::ModifierKeysPanel;

// CommandPalette and Tour.
pub(crate) mod palette;
pub(crate) mod tour;

pub use palette::{CommandPalette, PaletteFace, PaletteOutput, PaletteState, PaletteView, RESULTS, SeeAll};
pub use tour::{Tour, TourEvent, TourOutput, TourStep};
pub use words::PanelWords;
