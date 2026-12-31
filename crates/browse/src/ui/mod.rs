//! The browsing widgets.
//!
//! - `bin`: `MediaBin`, the project or media panel.
//! - `freebin`: `FreeBin`, the free-layout collection of cards.
//! - `places`: `PlacesTree`, the folder tree.
//! - `compare`: `CompareTile` and the compare arrangements.
//! - `relink`: `LinkList` and `RelinkDialog`.

pub mod bin;
pub mod compare;
pub mod freebin;
pub mod places;
pub mod relink;

pub use bin::{BinEvent, BinMenu, BinMenuOn, BinState, BinWords, MediaBin, MediaBinChrome};
pub use compare::{CompareTile, CompareTileStyle, CompareWords};
pub use freebin::{FreeBin, FreeBinMove, FreeBinOutput, FreeBinStyle, FreePlacement, FreeformCard};
pub use places::{PlacesEvent, PlacesTree, PlacesWords};
pub use relink::{LinkList, LinkListWords, RelinkDialog, RelinkWords, StatusBadge};

/// The stories and trials this crate registers for the integration binary.
#[cfg(feature = "screen-testing")]
pub mod testing {

    #[cfg(feature = "suite")]
    craft_ui::registry!();
}
