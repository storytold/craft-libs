//! Why a file dialog may never appear on Linux.
//!
//! `rfd` talks to the XDG file-chooser portal through `libdbus-1`, which it loads at runtime, and
//! falls back to `zenity`. When neither works (a minimal window-manager session without a portal
//! backend) it logs the failure and answers "nothing picked", which an app would take for Cancel:
//! the menu item does nothing and says nothing. [`start`] looks for the pieces once, in the
//! background, and [`known_problem`] returns the cause when a dialog came back empty and none of
//! them is there.
//!
//! The probe only ever explains an empty answer; it never stops a dialog from opening. Anything
//! it can't tell counts as present, so a working system never sees the cause.

// Only Linux and the BSDs probe; the types and helpers stay testable on every platform.
#![cfg_attr(
    not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")),
    allow(dead_code)
)]

use std::sync::OnceLock;

/// What the probe found. `None` means it couldn't tell, which counts as present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Findings {
    /// `libdbus-1.so.3` is in the linker cache (`rfd` loads it for the portal).
    libdbus: Option<bool>,
    /// The session bus has the portal's `FileChooser` interface (a portal and a backend for it).
    file_chooser_portal: Option<bool>,
    /// `zenity` is on `PATH` (`rfd`'s fallback).
    zenity: bool,
}

/// The technical cause for `findings`, or `None` when some file dialog should work.
// pc: apps/photocraft/src/file_dialog_probe.rs:30 problem
fn problem(findings: Findings) -> Option<String> {
    let portal = findings.libdbus != Some(false) && findings.file_chooser_portal != Some(false);
    if portal || findings.zenity {
        return None;
    }
    let cause = if findings.libdbus == Some(false) { "libdbus is missing" } else { "no desktop portal offers a file chooser" };
    Some(cause.to_owned())
}

static RESULT: OnceLock<Option<String>> = OnceLock::new();

/// The cause found by [`start`], once it has finished.
// pc: apps/photocraft/src/file_dialog_probe.rs:44 known_problem
pub(crate) fn known_problem() -> Option<String> {
    RESULT.get().cloned().flatten()
}

/// Whether `program` is an executable file in one of the `path` directories.
// pc: apps/photocraft/src/file_dialog_probe.rs:50 on_path
pub(crate) fn on_path(program: &str, path: &std::ffi::OsStr) -> bool {
    std::env::split_paths(path).any(|dir| dir.join(program).is_file())
}

/// Looks for the file dialog backends on a helper thread (the portal call can take a moment).
/// Runs once per process, and only on Linux and the BSDs.
// pc: apps/photocraft/src/file_dialog_probe.rs:56 start
pub(crate) fn start() {
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    {
        use std::sync::Once;
        static STARTED: Once = Once::new();
        STARTED.call_once(|| {
            let spawned = std::thread::Builder::new().name("file dialog probe".into()).spawn(|| {
                let findings = Findings {
                    libdbus: craft_platform::libs::linker_cache_has("libdbus-1.so.3"),
                    file_chooser_portal: file_chooser_portal(),
                    zenity: std::env::var_os("PATH").is_some_and(|path| on_path("zenity", &path)),
                };
                let _ = RESULT.set(problem(findings));
            });
            if let Err(e) = spawned {
                eprintln!("craft-dialogs: couldn't start the file dialog probe: {e}");
            }
        });
    }
}

/// Whether the portal's `FileChooser` interface is on the session bus: `Some(false)` only when the
/// bus or the interface is definitely absent, `None` for anything inconclusive (a slow reply).
///
/// Asks the portal object to introspect itself rather than reading the interface's `version`
/// property: xdg-desktop-portal exports `FileChooser` only when a backend offers it, and without
/// one a property read fails with `InvalidArgs` ("No such interface"). The interface list answers
/// the question directly.
// pc: apps/photocraft/src/file_dialog_probe.rs:79 file_chooser_portal
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
fn file_chooser_portal() -> Option<bool> {
    const REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
    let Ok(conn) = zbus::blocking::connection::Builder::session().and_then(|b| b.method_timeout(REPLY_TIMEOUT).build()) else {
        return Some(false);
    };
    let reply = conn.call_method(
        Some("org.freedesktop.portal.Desktop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.DBus.Introspectable"),
        "Introspect",
        &(),
    );
    match reply {
        Ok(message) => message.body().deserialize::<String>().ok().map(|xml| interface_listed(&xml)),
        Err(e) => classify_error(&e),
    }
}

/// Whether introspection XML lists the portal's `FileChooser` interface (not a longer name such as
/// `FileChooser2`).
// pc: apps/photocraft/src/file_dialog_probe.rs:102 interface_listed
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
fn interface_listed(xml: &str) -> bool {
    ["\"", "'"].iter().any(|quote| xml.contains(&format!("<interface name={quote}org.freedesktop.portal.FileChooser{quote}")))
}

/// What a failed call says about the interface: `Some(false)` when the D-Bus error means the
/// service, object or interface isn't there, `None` for anything else (a timeout, a dropped
/// connection, an unknown error), which counts as present.
// pc: apps/photocraft/src/file_dialog_probe.rs:110 classify_error
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
fn classify_error(e: &zbus::Error) -> Option<bool> {
    use zbus::fdo::Error as Fdo;
    // Names a bus daemon or portal answers with when the thing asked about is absent.
    const ABSENT: [&str; 7] =
        ["ServiceUnknown", "NameHasNoOwner", "UnknownObject", "UnknownInterface", "UnknownMethod", "UnknownProperty", "InvalidArgs"];
    match e {
        zbus::Error::FDO(fdo) => matches!(
            **fdo,
            Fdo::ServiceUnknown(_)
                | Fdo::NameHasNoOwner(_)
                | Fdo::UnknownObject(_)
                | Fdo::UnknownInterface(_)
                | Fdo::UnknownMethod(_)
                | Fdo::UnknownProperty(_)
                | Fdo::InvalidArgs(_)
        )
        .then_some(false),
        zbus::Error::MethodError(name, _, _) => ABSENT.iter().any(|n| name.as_str().ends_with(n)).then_some(false),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests;
