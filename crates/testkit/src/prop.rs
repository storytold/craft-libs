//! Proptest configuration for property suites that must repeat the same cases on every run.
//!
//! [`config`] starts from proptest's `Config::default()`, which has already read the `PROPTEST_*`
//! variables, turns failure persistence off, and then:
//!
//! - uses the caller's case count unless `PROPTEST_CASES` is set, and
//! - pins the seed to [`SEED`] unless `PROPTEST_RNG_SEED` is set.
//!
//! The effective case count must be greater than zero. If `PROPTEST_CASES` is unset, `config(0)`
//! panics with a message naming the caller's case count. A set `PROPTEST_CASES` must parse as a
//! nonzero `u32`, and a set `PROPTEST_RNG_SEED` must parse as a `u64`.
//! For any other value, `config` panics with a message that names the variable and its value,
//! and the suite fails. Proptest's own fallback of 256 cases or a random seed is not used, so every
//! run's seed is either [`SEED`] or the number in `PROPTEST_RNG_SEED`.
//!
//! No file under `proptest-regressions/` is read or written. A minimal failure found with other
//! seeds or counts, for example with `PROPTEST_CASES=5000 PROPTEST_RNG_SEED=<n>`, is kept as a named
//! regression test in the suite.

use std::ffi::OsStr;
use std::str::FromStr;

use proptest::test_runner::{Config, RngAlgorithm, RngSeed};

/// The seed [`config`] uses when `PROPTEST_RNG_SEED` is not set.
pub const SEED: u64 = 0x5eed_9a7f;

/// A proptest configuration that runs `cases` cases from [`SEED`] with failure persistence off.
///
/// `PROPTEST_CASES` replaces `cases` and `PROPTEST_RNG_SEED` replaces the seed when either is set.
/// Pass the result to `#![proptest_config(...)]` or to `TestRunner::new`. When `PROPTEST_FORK` or
/// `PROPTEST_TIMEOUT` turns on fork mode, `TestRunner::run` needs `test_name` set to the test's fully
/// qualified name. The named-test form of `proptest!` sets it, and drawing values without `run` does
/// not need it.
///
/// # Panics
///
/// Panics when `cases` is zero and `PROPTEST_CASES` is unset, or when `PROPTEST_CASES` is set to
/// zero or a value that is not a `u32`. Also panics when `PROPTEST_RNG_SEED` is set to a value
/// that is not a `u64`, or `PROPTEST_RNG_ALGORITHM` is set to a value other than `xs`, `cc` or `rc`.
pub fn config(cases: u32) -> Config {
    let mut c = Config { failure_persistence: None, ..Config::default() };
    let cases_var = std::env::var_os("PROPTEST_CASES");
    c.cases = match cases_var.as_deref() {
        None => cases,
        Some(value) => parse_var("PROPTEST_CASES", value, "a u32"),
    };
    if c.cases == 0 {
        reject_zero_cases(cases_var.as_deref());
    }
    c.rng_seed = match std::env::var_os("PROPTEST_RNG_SEED") {
        None => RngSeed::Fixed(SEED),
        Some(value) => RngSeed::Fixed(parse_var("PROPTEST_RNG_SEED", &value, "a u64")),
    };
    if let Some(value) = std::env::var_os("PROPTEST_RNG_ALGORITHM") {
        c.rng_algorithm = parse_rng_algorithm(&value);
    }
    if c.rng_algorithm == RngAlgorithm::PassThrough {
        reject_pass_through();
    }
    c
}

#[allow(clippy::panic)]
fn reject_zero_cases(value: Option<&OsStr>) -> ! {
    match value {
        Some(value) => panic!("PROPTEST_CASES={value:?} must be greater than zero"),
        None => panic!("the caller's case count is zero: config(0) requires a positive case count"),
    }
}

// Proptest falls back to ChaCha with only a warning for a value it does not know.
#[allow(clippy::panic)]
fn parse_rng_algorithm(value: &OsStr) -> RngAlgorithm {
    match value.to_str() {
        Some("xs") => RngAlgorithm::XorShift,
        Some("cc") => RngAlgorithm::ChaCha,
        Some("rc") => RngAlgorithm::Recorder,
        Some("pt") => RngAlgorithm::PassThrough,
        _ => panic!("PROPTEST_RNG_ALGORITHM={value:?} is not a supported RNG algorithm (expected xs, cc or rc)"),
    }
}

// The pass-through generator needs bytes from the caller, so a runner built from it panics later
// with a message that does not name the variable.
#[allow(clippy::panic)]
fn reject_pass_through() {
    panic!("PROPTEST_RNG_ALGORITHM=\"pt\" is not supported: the pass-through generator reads caller-supplied bytes, not a u64 seed");
}

// Failing the calling test is what this function is for.
#[allow(clippy::panic)]
fn parse_var<T: FromStr>(name: &str, value: &OsStr, expected: &str) -> T {
    match value.to_str().and_then(|s| s.parse().ok()) {
        Some(parsed) => parsed,
        None => panic!("{name}={value:?} is not {expected}"),
    }
}
