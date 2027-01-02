#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

//! Test support shared by the Craft apps and the craft-libs crates. Apps and craft-libs crates
//! take it under `[dev-dependencies]`.
//!
//! `bin` finds the executable of one of the package's binaries from an integration test, also
//! when the test runs from a relocated nextest archive (`bin_path!`), and runs it with a limit on
//! the bytes it may write to stdout and stderr (`bin::run`). It is native only.
//!
//! The source-level platform regression guards detect known platform hazards and lifecycle
//! regressions across Craft applications:
//!
//! * [`guards::predefined_quit`]: flags direct calls to `muda`'s predefined Quit item that bypass
//!   dirty document save prompts and window teardown on macOS.
//! * [`guards::wgsl_float_literals`]: flags WGSL float literals above the finite range of `f32`
//!   (or of `f16` for an `h` suffix), which browser WebGPU compilers reject.
//! * [`guards::std_instant`]: flags uses of `std::time::Instant` in code paths targeting the web,
//!   where `std::time::Instant::now()` panics on `wasm32`.
//! * `guards::rust_sources`: directory crawler collecting `.rs` sources while excluding tests, with
//!   size limits (`guards::rust_sources_with_limits`). It is not built for `wasm32`.
//! * `image` (feature `image`): RGBA8 and gray views, difference statistics, PSNR for `u8` and
//!   `u16` planes, tolerances with an optional 3×3 neighborhood, a difference image, PNG reading
//!   and writing with size limits, golden reference checks and `assert_similar!`.
//!
//! On native targets, the `fixtures` module locates generated test fixtures under `<workspace>/target/fixtures`,
//! generates a missing one into a claimed temporary sibling, publishes it under a per-output lock that
//! keeps a complete file another process published first, and prints the `FIXTURE made`, `cached` and
//! `skipped` lines that FilmCraft's `cargo xtask fixtures` counts.
//!
//! [`rng`] holds two seeded generators for repeatable test input, [`rng::XorShift64`] and
//! [`rng::XorShift64Star`], each with `next`, `below`, `byte` and `fill`.
//!
//! On targets other than `wasm32`, `deadline::with_deadline` runs a test body on its own thread
//! and fails the test when the body still has no result once the limit has passed; a result that
//! arrives before that check is returned. `deadline::wait_until` calls a condition, and when a
//! `deadline::Signal` raise wakes it, checks the condition again until it holds; raises that come
//! during one call of the condition share one recheck. It fails the test when the condition still
//! does not hold at the limit. Both read an optional limit variable that the caller names,
//! `CRAFT_TEST_TIMEOUT_SECS` by default.
//!
//! [`hostile::mutations`] yields a fixed sequence of damaged copies of a valid seed, on every
//! target. On targets other than `wasm32`, `hostile::hammer` runs a parser on the seed, every
//! truncation of it and those copies, one after another on a worker thread with a time limit for
//! each, and fails the test with the case that panicked or did not finish.
//!
//! With the `log` feature, on targets other than `wasm32`, `log::warnings` and `log::records`
//! capture the records the calling thread logs while a closure runs, and `log::capture_global`
//! captures the records every thread logs. One test binary uses one of the two modes.
//!
//! On targets other than `wasm32`, `serial` holds `serial::TestLock`, a lock that a `static`
//! can hold and that the thread holding it can take again, and `serial::gpu_lock`, the one lock
//! for GPU tests. Every GPU test in a process must take this lock, because a test that takes a
//! different lock can run at the same time as one that takes this one.
//!
//! On targets other than `wasm32`, `temp::TempDir` is a new test folder, private to the user on
//! Unix, that is removed with its contents when dropped, also when the test panics. Removal on drop
//! is best effort; `temp::TempDir::close` returns the error. The Unix privacy check reads the mode
//! bits only; it does not read POSIX or NFSv4 access control lists.
//!
//! On targets other than `wasm32`, `port::ReservedPort` holds a loopback TCP port number for one
//! test, which can listen on it, stop and listen again without another test or program getting the
//! number in between.
//!
//! On Linux, `peak_memory::isolated` runs a test again in a process of its own, and
//! `peak_memory::growth` returns how far a call raises the peak of the memory that process has
//! allocated. The test binary installs `peak_memory::PeakAlloc`, which counts it.
//!
//! On targets other than `wasm32`, `waiting::fill_waiting_places` fills the places a local server has
//! for connections that have not signed in and checks that a client with the token is served.
//!
//! `skip` decides what a test does when something it needs is missing (a program, a corpus,
//! the craft-fonts faces): it prints one `SKIPPED:` line and returns, or fails the test when the
//! variable the caller names is `1`. A value other than unset, empty or `1` fails the test as a
//! configuration error. `skip::required` reads such a variable under this rule for any caller.
//! It is not built for `wasm32`. `skip::craft_fonts_cover` needs the `font-coverage` feature.
//!
//! `oracle` finds external oracle programs such as ffmpeg and qpdf, probes their version under a
//! byte limit and a timeout, and caches the result for the process. Its `require_oracle!`,
//! `require_ffmpeg!` and `require_ffprobe!` macros skip or fail the calling test through `skip`
//! when a program is missing. It is not built for `wasm32` or ESP-IDF.
//!
//! With the `contract` feature, on targets other than `wasm32`, `contract` holds suites for every
//! command, every writer and every scene of an app that describes itself once: undo steps and
//! refused parameters, files at the destination of a write, and painted pixels against the
//! reported bounds.
//!
//! With the `corpus` feature, `corpus` (native only) parses pinned-corpus manifests and checks a
//! corpus folder against them: `corpus::Manifest`, `corpus::verify` and the test gate
//! `corpus::pinned`, which skips or fails under the rule of `skip`.
//!
//! With the `prop` feature, on targets other than `wasm32`, `prop::config` returns a proptest
//! configuration with a pinned seed and failure persistence off. `PROPTEST_CASES` and
//! `PROPTEST_RNG_SEED` override the case count and the seed, and `config` panics on a value it cannot
//! parse.
//!
//! With the `mcp` feature, on targets other than `wasm32`, `mcp::McpChild` runs an MCP server as a
//! child process and talks to it over stdin and stdout, with a deadline on every wait and a length
//! limit on every line it reads.
//!
//! Behind the `geom` feature (RFC-0030, decision 5) sit the vector kernel's test helpers:
//! `strategies` (proptest strategies for points, rectangles, polygons, ellipses and whole
//! paths) and `geom` (geometry assertions: approximate equality, curve sampling, Hausdorff
//! distance). That feature alone pulls in `craft-geom`, `kurbo` and `proptest`; the default
//! build depends on no craft-libs crate. The kernel crates take the feature from integration
//! tests under `tests/` only.
//!
//! ### Epistemic Scope: What Source Guards Establish vs What They Cannot
//!
//! Source-level guards provide deterministic syntactic evidence about codebase structure.
//! They establish that checked source files do not contain forbidden symbol names, known invalid
//! literal patterns, or unsafe platform invocations.
//!
//! They do **not** establish runtime correctness, protocol concurrency safety, or platform behavior
//! under foreign host environments. They are lightweight syntactic regression gates designed to complement,
//! rather than replace, platform integration tests and CI execution.
//!
//! ### Test fonts
//!
//! The [`fonts`] module makes test fonts from font bytes the caller supplies:
//! [`fonts::rename_family`] gives a face a family name of the same length, and
//! [`fonts::collection`] builds a TrueType collection from standalone faces.
//!
//! ### Test JPEG files
//!
//! [`jpeg::gray`] makes a baseline JPEG of 8 x 8 gray pixels with three components. The test chooses their sampling
//! factors and the scans that hold them.

#[cfg(not(any(target_arch = "wasm32", target_os = "espidf")))]
pub mod bin;
#[cfg(all(feature = "contract", not(target_arch = "wasm32")))]
pub mod contract;
#[cfg(all(feature = "corpus", not(target_arch = "wasm32")))]
pub mod corpus;
#[cfg(not(target_arch = "wasm32"))]
pub mod deadline;
#[cfg(not(target_arch = "wasm32"))]
pub mod fixtures;
pub mod fonts;
#[cfg(feature = "geom")]
pub mod geom;
pub mod guards;
pub mod hostile;
#[cfg(feature = "image")]
pub mod image;
pub mod jpeg;
#[cfg(all(feature = "log", not(target_arch = "wasm32")))]
pub mod log;
#[cfg(all(feature = "mcp", not(target_arch = "wasm32")))]
pub mod mcp;
#[cfg(not(any(target_arch = "wasm32", target_os = "espidf")))]
pub mod oracle;
#[cfg(target_os = "linux")]
pub mod peak_memory;
#[cfg(not(target_arch = "wasm32"))]
pub mod port;
#[cfg(not(any(target_arch = "wasm32", target_os = "espidf")))]
mod process;
#[cfg(all(feature = "prop", not(target_arch = "wasm32")))]
pub mod prop;
pub mod rng;
pub mod sample_damage;
#[cfg(not(target_arch = "wasm32"))]
pub mod serial;
#[cfg(not(target_arch = "wasm32"))]
pub mod skip;
#[cfg(feature = "geom")]
pub mod strategies;
#[cfg(not(target_arch = "wasm32"))]
pub mod temp;
#[cfg(not(target_arch = "wasm32"))]
pub mod waiting;

#[cfg(not(target_arch = "wasm32"))]
pub use deadline::{DeadlineLimit, Signal, wait_until, with_deadline};
pub use guards::{AsFileSource, Finding, predefined_quit, std_instant, wgsl_float_literals, wgsl_float_literals_in};

#[cfg(not(target_arch = "wasm32"))]
pub use guards::{SourceLimits, rust_sources, rust_sources_with_limits};
#[cfg(not(target_arch = "wasm32"))]
pub use temp::TempDir;
