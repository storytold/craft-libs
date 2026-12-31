//! Windows-specific access checks on local NTFS.

use std::fs;
use std::os::windows::fs::{symlink_dir, symlink_file};
use std::os::windows::process::CommandExt as _;
use std::process::Command;

use craft_confine::Reason;

use super::{Layout, MARKER, is_outside, refusal};

/// Local symlink targets are accessible through their resolved name.
#[test]
fn a_local_relative_symlink_is_readable() {
    let layout = Layout::new();
    fs::write(layout.write.join("notes.txt"), "inside").expect("inside file");
    symlink_file("notes.txt", layout.write.join("alias.txt")).expect("runner must support Windows symlinks");
    layout.confinement().open_read("alias.txt").expect("read through a file symlink");
}

/// Symlinks do not grant access outside configured roots.
#[test]
fn outside_symlinks_do_not_grant_access() {
    let layout = Layout::new();
    symlink_file(layout.marker(), layout.write.join("alias.txt")).expect("file symlink");
    symlink_dir(&layout.outside, layout.write.join("alias")).expect("directory symlink");
    let confinement = layout.confinement();
    assert!(is_outside(refusal(confinement.open_write("alias.txt")).reason()));
    assert!(is_outside(refusal(confinement.create("alias/new.txt")).reason()));
    assert_eq!(fs::read_to_string(layout.marker()).expect("marker"), MARKER);
    assert!(!layout.outside.join("new.txt").exists());
}

/// A junction outside the write root cannot authorize a new file.
#[test]
fn an_outside_junction_refuses_create() {
    let layout = Layout::new();
    let junction = layout.write.join("junction");
    // Each path is quoted in the raw command line, so `cmd` reads a `&` in a temporary folder name as text.
    let line = format!("/d /c mklink /J \"{}\" \"{}\"", junction.display(), layout.outside.display());
    let result = Command::new("cmd").raw_arg(line).output().expect("mklink");
    assert!(result.status.success(), "{result:?}");
    assert!(refusal(layout.confinement().create("junction/new.txt")).reason().to_string().contains("outside"));
    assert!(!layout.outside.join("new.txt").exists());
}

/// Windows uses the held file's link count for both read and write.
#[test]
fn a_hard_link_refuses_access() {
    let layout = Layout::new();
    fs::hard_link(layout.marker(), layout.write.join("hard.txt")).expect("hard link");
    let confinement = layout.confinement();
    assert!(matches!(refusal(confinement.open_read("hard.txt")).reason(), Reason::HardLink { links: 2 }));
    assert!(matches!(refusal(confinement.open_write("hard.txt")).reason(), Reason::HardLink { links: 2 }));
    assert_eq!(fs::read_to_string(layout.marker()).expect("marker"), MARKER);
}

/// Case-insensitive lookup is allowed when it resolves to the same held root.
#[test]
fn alternate_spelling_uses_the_files_actual_name() {
    let layout = Layout::new();
    fs::write(layout.write.join("Notes.txt"), "inside").expect("inside file");
    let requested = layout.dir.path().join("WRITE").join("NOTES.txt");
    layout.confinement().open_read(requested).expect("read with the name in another case");
}

/// An existing dangling Windows symlink cannot stand in for the requested exclusive create.
#[test]
fn create_requires_the_requested_windows_leaf_to_be_new() {
    let layout = Layout::new();
    let alias = layout.write.join("alias.txt");
    symlink_file("missing.txt", &alias).expect("link to missing file");
    let error = refusal(layout.confinement().create(&alias));
    assert!(matches!(error.reason(), Reason::Io(error) if error.kind() == std::io::ErrorKind::AlreadyExists));
    assert!(!layout.write.join("missing.txt").exists());
    assert!(fs::symlink_metadata(alias).expect("link remains").is_symlink());
}
