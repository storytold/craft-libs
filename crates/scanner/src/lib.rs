//! Document acquisition through platform scanner drivers and the [Mopria eSCL protocol](https://mopria.org/mopria-escl-specification).
//! A capability query never starts a job. The caller chooses the source and confirms acquisition separately.
//!
//! The acquisition guard works within one process. Routes that use the same physical device ID with
//! [`Scanner::with_device_id`] or its driver equivalents share a lease and a cooldown after a failed or
//! cancelled job. Check [`Acquisition::check_before_retry`] and [`ScanError::check_before_retry`]
//! for an unconfirmed job before retrying. Another process can still submit a job
//! to that scanner.
//!
//! Opening a Windows scanner that its driver refuses as busy or locked is tried again within a bounded wait, which
//! `windows_scan::WindowsScanner::open_with_busy_wait` sets (30 seconds by default). Only the open is retried: a
//! capability probe, configuration or a submitted job never is. Opening again is not permission to submit a job: a
//! scanner may still refuse with `Resting` or `CheckRequired`.

#![cfg(not(target_arch = "wasm32"))]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod capabilities;
mod client;
pub mod discovery;
mod error;
mod guard;
#[cfg(target_os = "linux")]
pub mod linux_scan;
#[cfg(windows)]
pub mod twain;
#[cfg(windows)]
pub mod windows_scan;

pub use capabilities::{Capabilities, Colour, Deskew, Paper, Settings, Source};
pub use client::{Acquisition, ImageCount, InspectPdf, ScanEvent, Scanner, ScannerOptions};
pub use error::{DeviceCheck, ErrorKind, ScanError, StopOutcome};

#[cfg(test)]
mod tests;
