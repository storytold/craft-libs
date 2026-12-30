//! The shared Appearance group of every app's Preferences over the suite selection: [`AppearanceGroup`], its theme
//! list and the [`ThemeThumbnail`] each theme shows.

pub(crate) mod group;
pub(crate) mod list;
#[cfg(feature = "suite")]
pub(crate) mod stories;
pub(crate) mod thumbnail;

pub use group::{AppearanceGroup, AppearanceGroupOutput, AppearanceWords};
pub use list::used_by_words;
pub use thumbnail::{ThemeThumbnail, ThemeThumbnails};
