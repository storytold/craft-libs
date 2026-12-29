//! Crashes that are not Rust panics, in the app's crash log.
//!
//! `craft_platform::logs::crash` writes each panic to `<dir>/crash-<days since 1970>.log`. A fault in a graphics driver
//! or in a system library can end the process without a panic. [`install`] writes an entry when the system lets it.
//! A missing or short entry does not prove there was no native crash. The disk can be full, or on Windows the crashed
//! thread can hold a lock the writer needs.
//!
//! Native crash entries use the same first line format as panic entries. They go in the same file only when both
//! `install` calls get the same folder. An entry looks like this:
//!
//! ```text
//! === VectorCraft 1.2.3 (unix 1790000000)
//! native crash: SIGSEGV (invalid memory access), code 1, address 0x10 (at 0x7f0a12345678, main thread)
//! in libGLX_vendor.so.0+0x45678
//! ```
//!
//! The last line names the program or library the crashed code is in. On Linux the number after it is the place in that
//! file; on Windows it is the place from the module's start in memory; macOS gives the name alone, and code in the
//! system's shared cache has the cache's name. The line is missing where the system does not tell.
//!
//! | System | What is caught |
//! |---|---|
//! | Linux, FreeBSD, macOS | `SIGSEGV`, `SIGBUS`, `SIGILL`, `SIGFPE`, `SIGTRAP` and `SIGABRT` |
//! | Windows | Exceptions that nothing handles. `abort` and a corrupted heap end the process without one, so they leave no entry. A debugger gets the exceptions instead, so a debugged process leaves no entry either. |
//!
//! The earlier handler or the system takes over after the write attempt. On Linux, FreeBSD and macOS, a fault usually
//! happens again on return. A sent signal or an x86 trap is raised again for the restored action. An abort that a panic
//! causes writes no native entry because the panic hook of `craft_platform::logs::crash` has written the panic. A
//! `SIGABRT` that another process sends during a panic is written, on macOS only when the system still knows the sender.
//!
//! On Linux, FreeBSD and macOS an earlier handler gets its signal back for good with the first crash. One that repairs
//! a memory fault and lets the program go on, as some script engines have, belongs after [`install`]: the repair would
//! be written as a crash, and a later crash would leave no entry.
//!
//! The signal handler and the Windows exception filter take no lock and allocate no memory. On Windows a thread that
//! waits from the start writes the entry. It can need the loader's lock, and the crashed thread gives it two seconds.

#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd", windows))]
mod entry;
#[cfg(any(test, target_os = "linux"))]
mod maps;
#[cfg(any(test, windows))]
#[cfg_attr(test, allow(clippy::expect_used, reason = "tests fail by panicking"))]
mod slot;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[allow(unsafe_code, reason = "signal handlers have no safe binding")]
mod unix;
#[cfg(windows)]
#[allow(unsafe_code, reason = "the exception filter has no safe binding")]
mod windows;

// Only on the processors that the tests have a faulting instruction for.
#[cfg(all(
    test,
    any(target_os = "linux", target_os = "macos", target_os = "freebsd", windows),
    any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64")
))]
#[allow(clippy::expect_used, clippy::panic, unsafe_code, reason = "tests fail by panicking and crash on purpose")]
mod tests;

use std::io;
use std::path::Path;

/// Installs a handler that tries to write native crashes to `crash-<days since 1970>.log` in `dir`. It creates `dir`
/// when it is missing. `app` and `version` go into the entry's first line, as in
/// `craft_platform::logs::crash::install`.
///
/// Make every call on the main thread. Each call notes its thread so the entry can say whether the crash was on the
/// main thread. Call it before anything in the process installs a signal handler of its own, so that such a handler
/// sees its signals first. A later call updates `app`, `version`, `dir` and the recorded thread.
///
/// # Errors
///
/// Returns `InvalidInput` if `app` or `version` contains a control character or the two are too long for the first
/// line. Also returns an error if `dir` can't be created or opened, the system refuses a handler, or the platform is
/// unsupported.
pub fn install(app: &str, version: &str, dir: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
    return unix::install(entry::head(app, version)?, dir);
    #[cfg(windows)]
    return windows::install(entry::head(app, version)?, dir);
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "freebsd", windows)))]
    {
        let _ = (app, version, dir);
        Err(io::ErrorKind::Unsupported.into())
    }
}
