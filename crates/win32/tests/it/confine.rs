//! A folder held for name lookups must not be renamed while the handle is open, because the held
//! handle has to block a rename that would move an ancestor under the walk.

use std::ffi::OsStr;
use std::fs;
use std::fs::File;
use std::path::PathBuf;

use craft_win32::confine::{ChildAccess, open_child};

/// A folder opened with `ChildAccess::Directory` can't be renamed until the handle is released.
#[test]
fn a_held_directory_cannot_be_renamed_while_open() {
    let base = std::env::temp_dir().join(format!("craft-win32-held-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("held")).expect("folder");
    let parent = File::open(&base).expect("parent handle");

    let held = open_child(&parent, OsStr::new("held"), ChildAccess::Directory).expect("held directory");
    let moved: PathBuf = base.join("moved");
    assert!(fs::rename(base.join("held"), &moved).is_err(), "a held directory was renamed");

    drop(held);
    fs::rename(base.join("held"), &moved).expect("rename after the handle is released");
    drop(parent);
    let _ = fs::remove_dir_all(&base);
}
