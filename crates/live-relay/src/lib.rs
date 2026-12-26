//! A relay behind [`craft_live::Session`].
//!
//! The shared contract leaves the backend to a deployment: ordered submission,
//! opaque scope locks, a durable sequence and a replay tail are named there and
//! provided here. The crate adds only what a transport needs and the contract
//! refuses to name — a versioned wire envelope for `Command`, `Crdt` and
//! `Frame`, an append-only journal, and a relay whose counter comes back from
//! that journal. It opens no socket and parses no payload.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod journal;
mod relay;
mod wire;

pub use journal::{Journal, MemoryJournal};
pub use relay::{Relay, RelayError};
pub use wire::{Envelope, MAGIC, VERSION, WireError};
