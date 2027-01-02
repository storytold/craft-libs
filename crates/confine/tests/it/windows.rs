//! Windows-specific access checks on local NTFS.

use std::fs::{self, File};
use std::io::Read as _;
use std::os::windows::fs::{symlink_dir, symlink_file};
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use craft_confine::Reason;

use super::{Layout, MARKER, is_outside, refusal};

/// Removes the folder link at the stored path when dropped. `remove_dir` removes a junction itself and
/// never its target, so the outside folder is untouched even when an assertion fails first.
struct Junction(PathBuf);

impl Drop for Junction {
    /// Removes the link, not the folder it points at.
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

/// Makes a real folder with one inside file. Only call this when `folder` is absent, so the write can
/// never go through a junction into the outside folder.
fn make_real_folder(folder: &std::path::Path) {
    if fs::create_dir(folder).is_ok() {
        let _ = fs::write(folder.join("inside.txt"), "inside");
    }
}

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

/// Opens and creates under a folder that another thread keeps swapping between a real folder and a
/// junction to the outside folder. Both workers start together at a barrier, and the reader stops the
/// swapper when it is done. Each attempt must either stay inside the write root or be refused: no outside
/// bytes are read and no file is created outside. The test also requires that attempts ran while swapping
/// was still active and while a junction was in place, so a race that never overlapped cannot pass.
#[test]
fn a_folder_swapped_for_a_junction_while_opening_never_reaches_outside() {
    const ATTEMPTS: usize = 200;
    const MAX_ATTEMPTS: usize = 1000;
    const MAX_SWAPS: usize = 400;

    let layout = Layout::new();
    let sub = layout.write.join("sub");
    make_real_folder(&sub);
    let _link = Junction(sub.clone());
    let start = Barrier::new(2);
    let stop = AtomicBool::new(false);
    let swapping = AtomicBool::new(true);
    let junction_live = AtomicBool::new(false);
    let junctions = AtomicUsize::new(0);
    let swapping_attempts = AtomicUsize::new(0);
    let junction_attempts = AtomicUsize::new(0);

    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            let mut junction = false;
            for _ in 0..MAX_SWAPS {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if junction {
                    // Removes the link only. Only a successful removal lets the real folder come back.
                    if fs::remove_dir(&sub).is_ok() {
                        junction = false;
                        junction_live.store(false, Ordering::SeqCst);
                        make_real_folder(&sub);
                    }
                } else {
                    // Empties the real folder of whatever the reader created in it, so the link can replace it.
                    // Only called while `sub` is real, so these removals never go through a junction.
                    if let Ok(entries) = fs::read_dir(&sub) {
                        for entry in entries.flatten() {
                            let _ = fs::remove_file(entry.path());
                        }
                    }
                    if fs::remove_dir(&sub).is_ok() {
                        let line = format!("/d /c mklink /J \"{}\" \"{}\"", sub.display(), layout.outside.display());
                        if Command::new("cmd").raw_arg(line).output().is_ok_and(|out| out.status.success()) {
                            junction = true;
                            junction_live.store(true, Ordering::SeqCst);
                            junctions.fetch_add(1, Ordering::SeqCst);
                        } else {
                            make_real_folder(&sub);
                        }
                    }
                }
            }
            swapping.store(false, Ordering::SeqCst);
        });
        scope.spawn(|| {
            start.wait();
            let confinement = layout.confinement();
            let mut attempt = 0;
            while attempt < MAX_ATTEMPTS && (attempt < ATTEMPTS || junction_attempts.load(Ordering::SeqCst) == 0) {
                let live = junction_live.load(Ordering::SeqCst);
                let active = swapping.load(Ordering::SeqCst);
                if let Ok(opened) = confinement.open_read("sub/secret.txt") {
                    let mut text = String::new();
                    let mut file: &File = opened.as_file();
                    file.read_to_string(&mut text).expect("read an admitted file");
                    assert_ne!(text, MARKER, "attempt {attempt} read the outside file through a junction");
                }
                let _ = confinement.create(format!("sub/new-{attempt}.txt"));
                assert!(!layout.outside.join(format!("new-{attempt}.txt")).exists(), "attempt {attempt} created outside the root");
                if live {
                    junction_attempts.fetch_add(1, Ordering::SeqCst);
                }
                if active && swapping.load(Ordering::SeqCst) {
                    swapping_attempts.fetch_add(1, Ordering::SeqCst);
                }
                attempt += 1;
            }
            stop.store(true, Ordering::SeqCst);
        });
    });

    assert!(junctions.load(Ordering::SeqCst) > 0, "the swap never produced a junction, so the race did not run");
    assert!(swapping_attempts.load(Ordering::SeqCst) > 0, "no attempt ran while swapping was active");
    assert!(junction_attempts.load(Ordering::SeqCst) > 0, "no attempt started while a junction was in place");
    let mut outside: Vec<String> = fs::read_dir(&layout.outside)
        .expect("outside folder")
        .map(|entry| entry.expect("outside entry").file_name().to_string_lossy().into_owned())
        .collect();
    outside.sort();
    assert_eq!(outside, ["secret.txt"], "the outside folder gained or lost a file");
    assert_eq!(fs::read_to_string(layout.marker()).expect("marker"), MARKER);
}

/// Creates a junction at `link` pointing at `target`, quoting each path so a `&` in a temporary folder
/// name reads as text.
fn make_junction(link: &std::path::Path, target: &std::path::Path) {
    let line = format!("/d /c mklink /J \"{}\" \"{}\"", link.display(), target.display());
    let result = Command::new("cmd").raw_arg(line).output().expect("mklink");
    assert!(result.status.success(), "{result:?}");
}

/// A root reached through two chained junctions accepts absolute paths under its configured spelling,
/// and a junction that is not on that chain still refuses access outside the roots.
#[test]
fn a_root_reached_through_two_chained_junctions_accepts_its_configured_spelling() {
    let layout = Layout::new();
    let real = layout.dir.path().join("real");
    fs::create_dir_all(real.join("project")).expect("real project folder");
    fs::write(real.join("project").join("f.txt"), "kept").expect("file");
    let l2 = layout.dir.path().join("l2");
    let l1 = layout.dir.path().join("l1");
    let root = l1.join("project");
    // Declared after the layout, so the links are removed before the temporary folder.
    let _links = [Junction(l1.clone()), Junction(l2.clone()), Junction(root.join("out"))];
    make_junction(&l2, &real);
    make_junction(&l1, &l2);
    let confinement = craft_confine::Confinement::new(std::slice::from_ref(&root), &[]).expect("root behind two junctions");
    let mut file = confinement.open_read(root.join("f.txt")).expect("absolute path under the configured spelling");
    let mut text = String::new();
    file.read_to_string(&mut text).expect("read");
    assert_eq!(text, "kept");
    make_junction(&root.join("out"), &layout.outside);
    assert!(is_outside(refusal(confinement.open_read(root.join("out").join("secret.txt"))).reason()));
    assert_eq!(fs::read_to_string(layout.marker()).expect("marker"), MARKER);
}
