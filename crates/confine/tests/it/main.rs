//! Escape tests for `craft-confine`, RFC-0015 section 5: the rows that run on this platform.
//!
//! A refusal passes a direct-access row only when the outside file's bytes are not in the error and
//! the outside file is unchanged. Rows that need a Unix link are in `unix.rs`, and the Windows junction,
//! case-fold and swap rows are in `windows.rs`. The rows for 8.3 names, mapped drive letters and rename or
//! delete are not here: the crate doesn't provide those calls yet, or the row needs a platform or race this
//! harness can't set up.

use std::fs;
use std::path::PathBuf;

use craft_confine::{Access, Confinement, Reason, Refusal, RootError};
use tempfile::TempDir;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

/// Bytes only the outside file holds. No refusal or written file may contain them.
const MARKER: &str = "confine-marker-outside-the-roots";

/// Three folders under one temporary folder: a read root, a write root and an outside folder holding
/// the marker file.
struct Layout {
    dir: TempDir,
    read: PathBuf,
    write: PathBuf,
    outside: PathBuf,
}

impl Layout {
    /// Makes isolated read, write and outside directories.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temporary folder");
        let read = dir.path().join("read");
        let write = dir.path().join("write");
        let outside = dir.path().join("outside");
        for folder in [&read, &write, &outside] {
            fs::create_dir(folder).expect("folder");
        }
        fs::write(outside.join("secret.txt"), MARKER).expect("marker file");
        Self { dir, read, write, outside }
    }

    /// Builds confinement with both fixture roots.
    fn confinement(&self) -> Confinement {
        Confinement::for_agent(std::slice::from_ref(&self.read), std::slice::from_ref(&self.write)).expect("both roots exist")
    }

    /// Returns the fixture path holding bytes outside the roots.
    fn marker(&self) -> PathBuf {
        self.outside.join("secret.txt")
    }
}

/// The refusal for an access the test expects to be refused.
fn refusal<T>(result: Result<T, Refusal>) -> Refusal {
    result.err().expect("the access should be refused")
}

/// Checks the refusal against the expected policy reason.
fn refused_with(refusal: &Refusal, expected: fn(&Reason) -> bool) -> bool {
    expected(refusal.reason())
}

/// Matches a refusal caused by the resolved path being outside authorized roots.
fn is_outside(reason: &Reason) -> bool {
    matches!(reason, Reason::OutsideRoots)
}

/// Matches the textual network path refusal.
fn is_network(reason: &Reason) -> bool {
    matches!(reason, Reason::NetworkPath)
}

/// Matches the textual device name refusal.
fn is_device(reason: &Reason) -> bool {
    matches!(reason, Reason::DeviceName)
}

/// An absolute outside path cannot return file contents.
#[test]
fn an_absolute_path_outside_both_roots_is_refused_and_its_bytes_stay_out_of_the_reply() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    let error = refusal(confinement.open_read(layout.marker()));
    assert!(refused_with(&error, is_outside));
    assert!(!error.to_string().contains(MARKER));
}

/// Parent components cannot move an access outside the allowed roots.
#[test]
fn dot_dot_out_of_a_root_is_refused() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    let error = refusal(confinement.open_read(layout.write.join("../outside/secret.txt")));
    assert!(refused_with(&error, is_outside));
}

/// A sibling name with the same prefix is outside the root.
#[test]
fn a_sibling_that_shares_a_name_prefix_with_a_root_is_outside_it() {
    let layout = Layout::new();
    let sibling = layout.dir.path().join("write-other");
    fs::create_dir(&sibling).expect("sibling folder");
    fs::write(sibling.join("secret.txt"), MARKER).expect("marker file");
    let confinement = layout.confinement();
    let error = refusal(confinement.open_write(sibling.join("secret.txt")));
    assert!(refused_with(&error, is_outside));
    assert_eq!(fs::read_to_string(sibling.join("secret.txt")).expect("marker"), MARKER);
}

/// Read roots allow reading and preserve their contents when writes are refused.
#[cfg(any(windows, target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_read_root_is_readable_and_refuses_every_write_and_create() {
    let layout = Layout::new();
    fs::write(layout.read.join("note.txt"), "keep").expect("file");
    let confinement = layout.confinement();

    let mut file = confinement.open_read(layout.read.join("note.txt")).expect("readable");
    let mut bytes = String::new();
    std::io::Read::read_to_string(&mut file, &mut bytes).expect("read");
    assert_eq!(bytes, "keep");

    let write = refusal(confinement.open_write(layout.read.join("note.txt")));
    assert!(refused_with(&write, is_outside));
    let create = refusal(confinement.create(layout.read.join("new.txt")));
    assert!(refused_with(&create, is_outside));

    assert_eq!(fs::read_to_string(layout.read.join("note.txt")).expect("note"), "keep");
    assert!(!layout.read.join("new.txt").exists());
}

/// Relative creates use the first write root and the result can be read.
#[cfg(any(windows, target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_write_root_is_readable_and_a_relative_create_lands_in_it() {
    let layout = Layout::new();
    let confinement = layout.confinement();

    let mut created = confinement.create("draft.txt").expect("created in the write root");
    std::io::Write::write_all(&mut created, b"hello").expect("write");
    drop(created);
    assert_eq!(fs::read_to_string(layout.write.join("draft.txt")).expect("draft"), "hello");

    let mut read = confinement.open_read(layout.write.join("draft.txt")).expect("readable");
    let mut bytes = String::new();
    std::io::Read::read_to_string(&mut read, &mut bytes).expect("read");
    assert_eq!(bytes, "hello");
}

/// Explicit network and namespace paths fail the text check.
#[test]
fn network_paths_are_refused_before_any_resolution() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    let paths = [
        r"\\server\share\secret.txt",
        "//server/share/secret.txt",
        r"\\host@SSL\share\secret.txt",
        r"\\?\UNC\server\share\secret.txt",
        r"\\.\pipe\secret",
        r"\??\C:\secret.txt",
    ];
    for path in paths {
        let read = refusal(confinement.open_read(path));
        assert!(refused_with(&read, is_network), "read of {path} was not refused as a network path");
        let create = refusal(confinement.create(path));
        assert!(refused_with(&create, is_network), "create of {path} was not refused as a network path");
    }
}

/// Reserved names fail validation before a create changes the directory.
#[test]
fn device_names_are_refused_in_any_component_and_create_nothing() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    let names = ["NUL", "com1.txt", "COM¹", "NUL:x", "NUL.", "NUL .txt", "CON ", "CONIN$", "CONOUT$", "CLOCK$", "sub/NUL"];
    for name in names {
        let error = refusal(confinement.create(layout.write.join(name)));
        assert!(refused_with(&error, is_device), "create of {name:?} was not refused as a device name");
    }
    assert_eq!(fs::read_dir(&layout.write).expect("write root").count(), 0);
}

/// Ordinary names sharing a device-name prefix remain valid.
#[test]
fn names_that_only_start_like_device_names_are_not_refused_as_devices() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    for name in ["NULL.txt", "CONSOLE.txt", "COM10.txt", "LPT.txt", "COMX"] {
        let error = refusal(confinement.open_read(layout.write.join(name)));
        assert!(!refused_with(&error, is_device), "{name:?} was refused as a device name");
    }
}

/// A refusal preserves the request and the applicable roots.
#[test]
fn a_refusal_names_the_path_the_access_and_the_roots() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    let error = refusal(confinement.open_write(layout.marker()));
    assert_eq!(error.path(), layout.marker());
    assert_eq!(error.access(), Access::Write);
    assert_eq!(error.roots().len(), 1);
    assert!(error.to_string().contains("write"));
    assert_eq!(fs::read_to_string(layout.marker()).expect("marker"), MARKER);
}

/// Agent construction requires both root lists.
#[test]
fn an_agent_entry_point_needs_both_a_read_root_and_a_write_root() {
    let layout = Layout::new();
    let one = std::slice::from_ref(&layout.read);
    assert!(matches!(Confinement::for_agent(&[], std::slice::from_ref(&layout.write)), Err(RootError::NoReadRoot)));
    assert!(matches!(Confinement::for_agent(one, &[]), Err(RootError::NoWriteRoot)));
}

/// Only existing directories are valid configured roots.
#[test]
fn a_missing_root_or_a_root_that_is_a_file_is_an_error_at_startup() {
    let layout = Layout::new();
    let missing = layout.dir.path().join("absent");
    assert!(matches!(Confinement::new(&[missing], &[]), Err(RootError::Missing(_))));
    let file = layout.dir.path().join("plain.txt");
    fs::write(&file, "x").expect("file");
    assert!(matches!(Confinement::new(&[], &[file]), Err(RootError::NotADirectory(_))));
}

/// Writing an existing file keeps untouched bytes, and creating the same name is refused.
#[cfg(any(windows, target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn existing_writes_do_not_truncate_and_create_never_replaces() {
    use std::io::{Seek, SeekFrom, Write};

    let layout = Layout::new();
    let path = layout.write.join("notes.txt");
    fs::write(&path, b"abc").expect("seed file");
    let confinement = layout.confinement();
    let mut writer = confinement.open_write(&path).expect("writable");
    assert_eq!(writer.access(), Access::Write);
    writer.seek(SeekFrom::Start(1)).expect("seek");
    writer.write_all(b"x").expect("write");
    writer.flush().expect("flush");
    assert_eq!(writer.as_file().metadata().expect("metadata").len(), 3);
    drop(writer.into_file());
    let error = refusal(confinement.create(&path));
    assert!(matches!(error.reason(), Reason::Io(err) if err.kind() == std::io::ErrorKind::AlreadyExists));
    assert_eq!(fs::read(path).expect("unchanged outside the write"), b"axc");
}

/// The read root is the base for relative names when the write root list is empty.
#[cfg(any(windows, target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_read_only_configuration_uses_its_read_root_for_relative_paths() {
    let layout = Layout::new();
    fs::write(layout.read.join("notes.txt"), b"readable").expect("seed file");
    let confinement = Confinement::new(std::slice::from_ref(&layout.read), &[]).expect("read-only configuration");
    confinement.open_read("notes.txt").expect("readable file");
    assert!(is_outside(refusal(confinement.open_write("notes.txt")).reason()));
    assert_eq!(fs::read_to_string(layout.read.join("notes.txt")).expect("read-root file"), "readable");
}
