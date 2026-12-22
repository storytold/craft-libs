#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![warn(missing_docs)]

//! The user's font library data for every Craft app, read only: collections and tags with their
//! names, colors and members, favorites, library folders and smart filters, and which installed
//! fonts the members are.
//!
//! [`LibraryReader`] reads the data, and [`LibraryReader::refresh`] reads it again when the file has
//! changed. The data names faces by [`FaceId`]; a [`FaceIndex`] finds them among the fonts of a
//! [`Catalog`](craft_font_catalog::Catalog).
//!
//! ```no_run
//! use craft_font_catalog::Catalog;
//! use craft_font_marks::{FaceIndex, LibraryReader};
//!
//! let reader = LibraryReader::open();
//! let mut index = FaceIndex::new();
//! index.update(Catalog::global());
//! for collection in &reader.library().data.collections {
//!     let members = index.resolve(&collection.members);
//!     println!("{}: {:?}, {} not found", collection.name, members.families(), members.missing.len());
//! }
//! ```

mod data;
mod id;
mod ids;
mod index;
mod installed;
mod reader;
#[cfg(test)]
mod tests;

pub use data::{Collection, Field, FolderEntry, LIBRARY_ID, LibraryData, Op, PALETTE, Rule, SmartFilter, Tag, Time};
pub use id::{BadFaceId, FaceId, FileKey, Sfnt, Stamp, path_bytes};
pub use ids::{BadMarkId, MarkId};
pub use index::{BITS, FAVOURITE_BIT, MarksIndex};
pub use installed::{FaceIndex, InstalledMember, ResolvedMembers};
pub use reader::{Library, LibraryReader, LibraryState, SkippedValue, library_dir};
