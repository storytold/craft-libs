//! craft-vba: VBA macros for the craft apps, as an out-of-process add-in.
//!
//! - [`ovba`]: the workbook's VBA project (`vbaProject.bin`, [MS-OVBA]): modules in and out.
//! - [`vba`]: the language ([MS-VBAL]): parser and interpreter.
//! - [`excel`]: Excel's objects over the host's `host/sync` (the craft plugin protocol 1.1).
//! - [`powerpoint`]: PowerPoint's objects over DeckCraft's `host/sync`.
//! - [`word`]: Word's objects over WordCraft's `host/sync`.
//! - [`model`]: which of them a macro sees, by the app running the add-in.
//! - [`plugin`]: the JSON-RPC add-in (`macros/*`).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable, clippy::indexing_slicing)]
#![forbid(unsafe_code)]

extern crate self as craft_vba;

/// The stack macros run with (calls nest up to 200 deep; parsing nests up to 100).
pub const STACK: usize = 256 << 20;

pub mod ado;
pub mod base64;
pub mod com;
pub mod excel;
pub mod host;
pub mod model;
pub mod oforms;
pub mod ovba;
pub mod plugin;
pub mod powerpoint;
pub mod record;
pub mod userforms;
pub mod vba;
pub mod word;

#[cfg(test)]
mod fakedeck;
#[cfg(test)]
mod fakehost;
#[cfg(test)]
mod fakeword;
#[cfg(test)]
mod pptests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod wdtests;
