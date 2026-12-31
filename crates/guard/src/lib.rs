//! Keeps a program from taking the memory of the computer that it runs on.
//!
//! - [`budget`] works out how much memory a job may use, before anything is loaded.
//! - [`child`] runs work in a process of its own, measures it a few times a second, and ends it when it
//!   goes over its limits.
//! - [`Worker`] is what such a process has. Code that opens a graphics card asks for it. It gives its
//!   parent each [`Record`].
//! - [`write_head`] and [`read_head`] are for the input of a worker.
//! - [`Ledger`], [`elements`] and [`count`] check sizes before they become allocations.
//! - [`free_space`] reads the free space of a disk.
//!
//! The memory is read on Linux, macOS and Windows. Another Unix system gives no reading, so [`Budget::new`]
//! refuses every job there, and [`work`] holds a child only to its time. The crate is empty on other systems,
//! the web among them.
#![cfg(any(unix, windows))]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::arithmetic_side_effects))]

/// Compiles the README's code in the doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

pub mod budget;
pub mod child;
mod disk;
mod head;
mod process;
mod record;
mod size;
mod worker;

pub use budget::{Budget, CardMemory, Machine, Need};
pub use child::{End, Input, Limits, capture, run, work};
pub use disk::free_space;
pub use head::{read_head, write_head};
pub use record::{LONGEST_RECORD, Record, write_record};
pub use size::{Ledger, MAX_ELEMENTS, Refused, count, elements, read_text};
pub use worker::Worker;

/// `bytes` as text, in GB.
pub fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}
