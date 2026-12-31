//! Keeps a program from taking the memory of the computer that it runs on.
//!
//! - [`budget`] works out how much memory a job may use, before anything is loaded.
//! - [`child`] runs work in a process of its own, measures it a few times a second, and ends it when it
//!   goes over its limits.
//! - [`Worker`] is what such a process has. Code that opens a graphics card asks for it. It gives its
//!   parent each [`Record`].
//! - [`Ledger`], [`elements`] and [`count`] check sizes before they become allocations.
//! - [`free_space`] reads the free space of a disk.

pub mod budget;
pub mod child;
mod disk;
mod process;
mod record;
mod size;
mod worker;

pub use budget::{Budget, CardMemory, Machine, Need};
pub use child::{End, Input, Limits, capture, run, work};
pub use disk::free_space;
pub use record::{LONGEST_RECORD, Record, write_record};
pub use size::{Ledger, MAX_ELEMENTS, Refused, count, elements, read_text};
pub use worker::Worker;

/// `bytes` as text, in GB.
pub fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}
