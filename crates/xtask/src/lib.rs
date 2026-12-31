#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

//! Library for the Craft apps' `cargo xtask` binaries.
//!
//! Each app keeps its own `xtask` binary, its command dispatch, its step list and its app-only
//! commands, and calls this crate with its own policy:
//!
//! - [`runner`]: the gate's step runner. [`runner::run_steps`] runs the steps in order, stops at the
//!   first failure and prints the `ok`, `FAIL` and `skip` summary. [`runner::root`],
//!   [`runner::cargo`], [`runner::run`] and [`runner::nextest_or_test`] build and run the commands.
//! - [`assets`]: the asset attribution check. The app supplies its attribution document, folders
//!   and extra extensions as an [`assets::Policy`]; [`assets::run`] lists the files through Git and
//!   reports each asset without a row.
//! - `layers` (feature `layers`): the crate-layer check. The app supplies its table of packages and
//!   layers as a `layers::Policy`; `layers::check` reports each dependency the policy does not allow,
//!   and `layers::wasm_set` picks the packages the app's wasm step builds.
//! - [`names`]: the display-name scanner. [`names::scan`] looks for the words an app lists in its
//!   Rust string literals, `Cargo.toml` descriptions and text files, and returns what it finds.
//! - `lock` (feature `lock`): a fixed number of slots, held across processes through file locks, so
//!   that gate runs in several checkouts of one machine take turns.
//! - `report` (feature `report`): the per-step JSON report, replaced atomically.
//! - `pins` (feature `pins`): the version, source and features of pinned dependencies, and packages
//!   an app forbids, read from `cargo metadata` (`cargo xtask pdf-deps`).
//! - `fetch` (feature `fetch`): files named in a pinned list, each checked against its SHA-256 before
//!   it is written in place, and tar archives extracted under entry and size limits.
//! - `stats` (feature `stats`): files, lines and tests of Rust per workspace crate (`cargo xtask stats`).
//! - [`icon`]: PNG images packed into a Windows `.ico` ([`icon::ico::pack`]) or a macOS `.icns`
//!   ([`icon::icns::pack`]), with [`icon::png_size`] and readers for an app's test of its committed
//!   icons.
//! - `version` (feature `version`): `cargo xtask version [set X.Y.Z[-pre]]`, which reads and sets the
//!   `[workspace.package]` version of the root `Cargo.toml` and moves the workspace crates' path
//!   dependency pins with it.
//!
//! ```no_run
//! use std::path::Path;
//! use craft_xtask::runner::{self, RunOptions, Step, TestMode};
//!
//! fn ci() -> Result<(), runner::Error> {
//!     // The app's own manifest directory, never this library's.
//!     let root = runner::root(Path::new(env!("CARGO_MANIFEST_DIR")))?;
//!     let mut steps = vec![
//!         Step::new("fmt", |log| {
//!             let mut c = runner::cargo(&root);
//!             c.args(["fmt", "--all", "--", "--check"]);
//!             runner::run(c, log.command("cargo fmt --all -- --check"))
//!         }),
//!         Step::new("test", |log| {
//!             let (c, label) = runner::nextest_or_test(&root, "xtask", TestMode::CargoTest, &["--lib", "--bins", "--tests"])?;
//!             runner::run(c, log.command(&label))
//!         }),
//!     ];
//!     runner::run_steps(&mut steps, &RunOptions::default()).map(|_| ())
//! }
//! ```

pub mod assets;
#[cfg(feature = "fetch")]
pub mod fetch;
pub mod icon;
#[cfg(feature = "layers")]
pub mod layers;
#[cfg(feature = "lock")]
pub mod lock;
pub mod names;
#[cfg(feature = "pins")]
pub mod pins;
#[cfg(feature = "report")]
pub mod report;
pub mod runner;
#[cfg(feature = "stats")]
pub mod stats;
#[cfg(feature = "version")]
pub mod version;

/// Writes one diagnostic line to stderr. A failed write, such as one to a closed pipe, is ignored, so a
/// diagnostic never stops a run.
pub(crate) fn note(line: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// The result of an atomic write, where a file that is in place counts as written: when only its folder could not be
/// flushed, this prints a warning, so the steps after the write still run.
#[cfg(any(feature = "fetch", feature = "report", feature = "version"))]
pub(crate) fn accept_unflushed(written: std::io::Result<()>) -> std::io::Result<()> {
    match written {
        Err(e) if craft_atomic::written_but_not_flushed(&e) => {
            note(format_args!("warning: {e}"));
            Ok(())
        }
        written => written,
    }
}

/// The real file system with every folder flush failing, so every write is in place but reported as not flushed.
#[cfg(all(test, any(feature = "fetch", feature = "report", feature = "version")))]
pub(crate) struct NoDirSync;

#[cfg(all(test, any(feature = "fetch", feature = "report", feature = "version")))]
impl craft_atomic::AtomicFs for NoDirSync {
    fn create_new(&self, path: &std::path::Path, permissions: craft_atomic::NewFilePermissions) -> std::io::Result<std::fs::File> {
        craft_atomic::RealFs.create_new(path, permissions)
    }
    fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
        craft_atomic::RealFs.sync(file)
    }
    fn rename(&self, from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        craft_atomic::RealFs.rename(from, to)
    }
    fn hard_link(&self, from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        craft_atomic::RealFs.hard_link(from, to)
    }
    fn remove(&self, path: &std::path::Path) -> std::io::Result<()> {
        craft_atomic::RealFs.remove(path)
    }
    fn sync_dir(&self, _: &std::path::Path) -> std::io::Result<()> {
        Err(std::io::Error::other("folder flush failed"))
    }
    fn set_permissions(&self, file: &std::fs::File, perms: std::fs::Permissions) -> std::io::Result<()> {
        craft_atomic::RealFs.set_permissions(file, perms)
    }
    #[cfg(unix)]
    fn set_group(&self, file: &std::fs::File, gid: u32) -> std::io::Result<()> {
        craft_atomic::RealFs.set_group(file, gid)
    }
}

/// Keeps the tests that start child processes apart from the tests that check whether a slot is free.
/// A child holds copies of the parent's open files, and so its file locks, until it starts its program.
#[cfg(test)]
pub(crate) fn spawn_guard() -> std::sync::MutexGuard<'static, ()> {
    static GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GUARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
