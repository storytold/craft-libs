//! The clock the Craft crates read: [`Instant`], [`SystemTime`] and [`UNIX_EPOCH`].
//!
//! On native targets and WASI these are `std::time`'s. On `wasm32-unknown-unknown`, where
//! `std::time::Instant::now` and `SystemTime::now` panic, the clock is the page's only with the
//! feature `js`: `web-time`'s, which reads `performance.now()` and `Date.now()`. The binary turns it
//! on, as a browser build does (craft-platform's `browser` turns it on too); a library leaves it to
//! the binary, so a module built for a host without JavaScript (a server-side runtime, an embedded
//! interpreter) imports none.
//!
//! Without `js` on `wasm32-unknown-unknown` there is no clock to read, and time stands still: every
//! [`Instant::now`] is the same instant, so an elapsed time is zero and a deadline in the future
//! never arrives, and [`SystemTime::now`] is the Unix epoch. Code that must make progress there
//! counts its work instead of timing it.

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(all(target_family = "wasm", target_os = "unknown", feature = "js"))]
pub use web_time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(any(test, all(target_family = "wasm", target_os = "unknown", not(feature = "js"))))]
mod still;
#[cfg(test)]
mod still_tests;

#[cfg(all(target_family = "wasm", target_os = "unknown", not(feature = "js")))]
pub use still::{Instant, SystemTime, UNIX_EPOCH};
