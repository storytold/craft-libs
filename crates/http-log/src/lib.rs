//! What the HTTP client `ureq` writes to the log that can hold a credential.
//!
//! At trace level it writes the bytes of requests and answers under [`RAW_TARGET`], with an
//! `Authorization` header among them, and stops hiding addresses while [`ADDRESS_TARGET`] is on.
//!
//! - A crate that sends a credential asks [`records_bytes`], and [`records_addresses`] when an
//!   address is a secret too, right before each request, and does not send it when the answer is
//!   `true`.
//! - An app's logger gives each target no more than [`level_for`]. Only this covers a level raised
//!   while an answer is on its way, and a logger that writes records its `enabled` refuses.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use log::{Level, LevelFilter};

/// Where the HTTP client writes the bytes of requests and answers at trace level.
pub const RAW_TARGET: &str = "ureq_proto::util";

/// Where the HTTP client decides whether to write a whole address. It does so while this target is
/// on at trace level, and hides the path and the query otherwise.
pub const ADDRESS_TARGET: &str = "ureq::util";

/// Whether the installed logger records the bytes of requests and answers.
pub fn records_bytes() -> bool {
    log::log_enabled!(target: RAW_TARGET, Level::Trace)
}

/// Whether the installed logger makes the HTTP client write whole addresses.
pub fn records_addresses() -> bool {
    log::log_enabled!(target: ADDRESS_TARGET, Level::Trace)
}

/// The most verbose level a logger may give `target` when its settings ask for `level`: at most
/// debug for [`RAW_TARGET`], [`ADDRESS_TARGET`] and the modules in them, and `level` for every other
/// target.
pub fn level_for(target: &str, level: LevelFilter) -> LevelFilter {
    let within = |name| target.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with("::"));
    if [RAW_TARGET, ADDRESS_TARGET].into_iter().any(within) { level.min(LevelFilter::Debug) } else { level }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn only_a_log_at_trace_level_records_requests() {
        for (level, recorded) in [(LevelFilter::Debug, false), (LevelFilter::Trace, true)] {
            let (answers, _) = craft_testkit::log::records(level, || (records_bytes(), records_addresses())).unwrap();
            assert_eq!(answers, (recorded, recorded), "{level}");
        }
    }

    #[test]
    fn only_the_two_targets_are_kept_below_trace() {
        for target in [RAW_TARGET, ADDRESS_TARGET, "ureq::util::inner"] {
            assert_eq!(level_for(target, LevelFilter::Trace), LevelFilter::Debug, "{target}");
            assert_eq!(level_for(target, LevelFilter::Warn), LevelFilter::Warn, "{target}");
        }
        for target in ["ureq", "ureq::run", "ureq::utility", "app"] {
            assert_eq!(level_for(target, LevelFilter::Trace), LevelFilter::Trace, "{target}");
        }
    }
}
