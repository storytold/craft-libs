//! Escape tests for `craft-confine`, RFC-0015 section 5: the rows that run on this platform.
//!
//! A refusal passes a direct-access row only when the outside file's bytes are not in the error and
//! the outside file is unchanged. Rows that need a Unix link are in `unix.rs`. The rows for
//! junctions, 8.3 names, mapped drive letters, case folding, directory swaps and rename or delete are
//! not here: the crate doesn't provide those calls yet, or the row needs a platform or race this
//! harness can't set up.

use std::fs;
use std::path::PathBuf;

use craft_confine::{Access, Confinement, Reason, Refusal, RootError};
use tempfile::TempDir;

#[cfg(unix)]
mod unix;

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

    fn confinement(&self) -> Confinement {
        Confinement::for_agent(std::slice::from_ref(&self.read), std::slice::from_ref(&self.write)).expect("both roots exist")
    }

    fn marker(&self) -> PathBuf {
        self.outside.join("secret.txt")
    }
}

/// The refusal for an access the test expects to be refused.
fn refusal<T>(result: Result<T, Refusal>) -> Refusal {
    result.err().expect("the access should be refused")
}

fn refused_with(refusal: &Refusal, expected: fn(&Reason) -> bool) -> bool {
    expected(refusal.reason())
}

#[cfg(unix)]
fn is_outside(reason: &Reason) -> bool {
    matches!(reason, Reason::OutsideRoots)
}

fn is_network(reason: &Reason) -> bool {
    matches!(reason, Reason::NetworkPath)
}

fn is_device(reason: &Reason) -> bool {
    matches!(reason, Reason::DeviceName)
}

#[cfg(unix)]
#[test]
fn an_absolute_path_outside_both_roots_is_refused_and_its_bytes_stay_out_of_the_reply() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    let error = refusal(confinement.open_read(layout.marker()));
    assert!(refused_with(&error, is_outside));
    assert!(!error.to_string().contains(MARKER));
}

#[cfg(unix)]
#[test]
fn dot_dot_out_of_a_root_is_refused() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    let error = refusal(confinement.open_read(layout.write.join("../outside/secret.txt")));
    assert!(refused_with(&error, is_outside));
}

#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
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

#[test]
fn names_that_only_start_like_device_names_are_not_refused_as_devices() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    for name in ["NULL.txt", "CONSOLE.txt", "COM10.txt", "LPT.txt", "COMX"] {
        let error = refusal(confinement.open_read(layout.write.join(name)));
        assert!(!refused_with(&error, is_device), "{name:?} was refused as a device name");
    }
}

#[test]
fn a_refusal_names_the_path_the_access_and_the_roots() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    let error = refusal(confinement.open_write(layout.marker()));
    assert_eq!(error.path(), layout.marker());
    assert_eq!(error.access(), Access::Write);
    assert_eq!(error.roots().len(), 1);
    assert!(error.to_string().contains("write"));
}

#[test]
fn an_agent_entry_point_needs_both_a_read_root_and_a_write_root() {
    let layout = Layout::new();
    let one = std::slice::from_ref(&layout.read);
    assert!(matches!(Confinement::for_agent(&[], std::slice::from_ref(&layout.write)), Err(RootError::NoReadRoot)));
    assert!(matches!(Confinement::for_agent(one, &[]), Err(RootError::NoWriteRoot)));
}

#[test]
fn a_missing_root_or_a_root_that_is_a_file_is_an_error_at_startup() {
    let layout = Layout::new();
    let missing = layout.dir.path().join("absent");
    assert!(matches!(Confinement::new(&[missing], &[]), Err(RootError::Missing(_))));
    let file = layout.dir.path().join("plain.txt");
    fs::write(&file, "x").expect("file");
    assert!(matches!(Confinement::new(&[], &[file]), Err(RootError::NotADirectory(_))));
}
