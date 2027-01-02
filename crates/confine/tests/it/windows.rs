//! Windows-specific access checks on local NTFS.

use std::fs::{self, File};
use std::io::Read as _;
use std::os::windows::fs::{symlink_dir, symlink_file};
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Barrier, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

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

/// Other programs drop a period or space at the end of a name, so they could neither open nor delete such a file.
#[test]
fn a_name_that_windows_would_trim_is_refused_and_creates_nothing() {
    let layout = Layout::new();
    let confinement = layout.confinement();
    for name in ["take.", "take ", "folder./take"] {
        let error = refusal(confinement.create(name));
        assert!(error.to_string().contains("period or space"), "{error}");
    }
    assert_eq!(fs::read_dir(&layout.write).expect("write root").count(), 0);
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
/// junction to the outside folder. The reader waits for a junction to be in place before its first attempt,
/// and the swapper holds that junction until the attempt has started, so the first attempt overlaps a live
/// junction. The swapper then keeps swapping while the reader makes the rest of its attempts. Each attempt must
/// either stay inside the write root or be refused: no outside bytes are read and no file is created outside.
/// The waits have a long bound only so that a worker which fails cannot leave the other one waiting forever.
#[test]
fn a_folder_swapped_for_a_junction_while_opening_never_reaches_outside() {
    const ATTEMPTS: usize = 200;
    // Each attempt needs one new junction, so this is more than every attempt uses.
    const MAX_SWAPS: usize = 400;
    // Bounds the loop itself. Failed swaps use up this bound, not MAX_SWAPS, so a swapper that keeps failing stops here.
    const MAX_STEPS: usize = 10_000;

    let layout = Layout::new();
    let sub = layout.write.join("sub");
    make_real_folder(&sub);
    let _link = Junction(sub.clone());
    let start = Barrier::new(2);
    let race = Mutex::new(Race::default());
    let moved = Condvar::new();
    let stop = AtomicBool::new(false);
    let swapping = AtomicBool::new(true);
    let junctions = AtomicUsize::new(0);
    let swapping_attempts = AtomicUsize::new(0);

    thread::scope(|scope| {
        scope.spawn(|| {
            let _done = Done { race: &race, moved: &moved, set: |r| r.swapper_done = true };
            start.wait();
            let mut junction = false;
            for _ in 0..MAX_STEPS {
                if stop.load(Ordering::SeqCst) || junctions.load(Ordering::SeqCst) >= MAX_SWAPS {
                    break;
                }
                if junction {
                    // Clears the flag before the link goes, so no attempt counts a junction that is already gone.
                    lock(&race).junction_live = false;
                    // Removes the link only. Only a successful removal lets the real folder come back.
                    if fs::remove_dir(&sub).is_ok() {
                        junction = false;
                        make_real_folder(&sub);
                    } else {
                        lock(&race).junction_live = true;
                    }
                } else {
                    // Empties the real folder of whatever the reader created in it, so the link can replace it.
                    // Only called while `sub` is real, so these removals never go through a junction.
                    if let Ok(entries) = fs::read_dir(&sub) {
                        for entry in entries.flatten() {
                            let _ = fs::remove_file(entry.path());
                        }
                    }
                    if fs::remove_dir(&sub).is_err() {
                        // The folder is missing or still has entries, so put a real folder back for the next try.
                        make_real_folder(&sub);
                    } else {
                        let line = format!("/d /c mklink /J \"{}\" \"{}\"", sub.display(), layout.outside.display());
                        if Command::new("cmd").raw_arg(line).output().is_ok_and(|out| out.status.success()) {
                            junction = true;
                            junctions.fetch_add(1, Ordering::SeqCst);
                            let seen = {
                                let mut state = lock(&race);
                                state.junction_live = true;
                                state.generation += 1;
                                state.started_on_junction
                            };
                            moved.notify_all();
                            // Hold the junction until the reader has started an attempt on it, or the reader has ended.
                            let state = wait_until(&race, &moved, |r| r.started_on_junction > seen || r.reader_done);
                            assert!(state.started_on_junction > seen || state.reader_done, "no attempt started on the junction in time");
                        } else {
                            make_real_folder(&sub);
                        }
                    }
                }
            }
            swapping.store(false, Ordering::SeqCst);
        });
        scope.spawn(|| {
            let _done = Done { race: &race, moved: &moved, set: |r| r.reader_done = true };
            start.wait();
            let confinement = layout.confinement();
            let mut generation_seen = 0;
            for attempt in 0..ATTEMPTS {
                {
                    // Every attempt waits for a junction made since the last attempt (or the end of the swapper),
                    // so one junction cannot serve all of them.
                    let mut state = wait_until(&race, &moved, |r| (r.junction_live && r.generation > generation_seen) || r.swapper_done);
                    assert!(state.swapper_done || state.generation > generation_seen, "attempt {attempt} waited in vain for a junction");
                    generation_seen = state.generation;
                    if state.junction_live {
                        state.started_on_junction += 1;
                    }
                }
                moved.notify_all();
                let active = swapping.load(Ordering::SeqCst);
                if let Ok(opened) = confinement.open_read("sub/secret.txt") {
                    let mut text = String::new();
                    let mut file: &File = opened.as_file();
                    file.read_to_string(&mut text).expect("read an admitted file");
                    assert_ne!(text, MARKER, "attempt {attempt} read the outside file through a junction");
                }
                let _ = confinement.create(format!("sub/new-{attempt}.txt"));
                assert!(!layout.outside.join(format!("new-{attempt}.txt")).exists(), "attempt {attempt} created outside the root");
                if active && swapping.load(Ordering::SeqCst) {
                    swapping_attempts.fetch_add(1, Ordering::SeqCst);
                }
            }
            stop.store(true, Ordering::SeqCst);
        });
    });

    let started_on_junction = lock(&race).started_on_junction;
    assert!(junctions.load(Ordering::SeqCst) > 0, "the swap never produced a junction, so the race did not run");
    assert!(started_on_junction > 0, "no attempt started while a junction was in place");
    assert!(swapping_attempts.load(Ordering::SeqCst) > 0, "no attempt ran while swapping was active");
    let mut outside: Vec<String> = fs::read_dir(&layout.outside)
        .expect("outside folder")
        .map(|entry| entry.expect("outside entry").file_name().to_string_lossy().into_owned())
        .collect();
    outside.sort();
    assert_eq!(outside, ["secret.txt"], "the outside folder gained or lost a file");
    assert_eq!(fs::read_to_string(layout.marker()).expect("marker"), MARKER);
}

/// What the two workers of the junction race share.
#[derive(Default)]
struct Race {
    junction_live: bool,
    generation: usize,
    started_on_junction: usize,
    reader_done: bool,
    swapper_done: bool,
}

/// Bound on any wait in the junction race. It only stops a worker that failed from leaving the other one
/// waiting forever; a run that hits it fails its assertions.
const RACE_WAIT: Duration = Duration::from_secs(30);

/// Locks the shared state. A poisoned lock is still read: the failed worker reports its own panic.
fn lock(race: &Mutex<Race>) -> MutexGuard<'_, Race> {
    race.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits until `ready` holds for the shared state, or until `RACE_WAIT` passes.
fn wait_until<'a>(race: &'a Mutex<Race>, moved: &Condvar, ready: impl Fn(&Race) -> bool) -> MutexGuard<'a, Race> {
    let deadline = Instant::now() + RACE_WAIT;
    let mut state = lock(race);
    while !ready(&state) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        state = moved.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
    }
    state
}

/// Marks a worker as done when it ends, also when it panics, and wakes the other worker.
struct Done<'a> {
    race: &'a Mutex<Race>,
    moved: &'a Condvar,
    set: fn(&mut Race),
}

impl Drop for Done<'_> {
    /// Sets this worker's flag and wakes the other worker.
    fn drop(&mut self) {
        (self.set)(&mut lock(self.race));
        self.moved.notify_all();
    }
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
