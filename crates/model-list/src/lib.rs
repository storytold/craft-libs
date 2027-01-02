#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::arithmetic_side_effects))]

//! The list of models that a runner can offer for download, and the checks of its entries.
//!
//! - [`ModelList::read`] reads a list. An entry that breaks a rule is left out with its reasons, and
//!   the others stay.
//! - [`BUILT_IN`] is the list of this crate. Every entry in it is a candidate now.
//! - [`list_problems`] has the rules for a list that is published, beyond what the reader asks.
//! - `check` (feature `check`, native only) asks the hosts whether the addresses, sizes, SHA-256 and
//!   license texts are still right, and downloads whole files as a stream that is not stored.
//!
//! README.md describes the fields and the way of an entry from a candidate to one that is shown.

mod entry;
mod list;
mod rules;

#[cfg(all(feature = "check", not(target_arch = "wasm32")))]
pub mod check;

pub use entry::{
    Check, CommercialUse, Converted, Entry, Format, License, LicenseText, Maker, MeasuredMemory, ModelFile, Original, Passed, Source, State,
};
pub use list::{LeftOut, ListError, MAX_ENTRIES, MAX_LIST_BYTES, ModelList, VERSION};
pub use rules::{Engine, MAX_FILE_BYTES, MAX_FILES, Problem, list_problems};

/// The list that this crate has, as JSON for [`ModelList::read`].
pub const BUILT_IN: &str = include_str!("../models.json");

/// The engines that can run an entry of [`BUILT_IN`] that is shown. There is none yet, so no entry
/// can be shown.
pub const ENGINES: &[Engine<'static>] = &[];
