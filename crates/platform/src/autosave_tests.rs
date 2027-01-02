//! `craft_platform::autosave`.
#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::autosave::*;

/// A fresh folder under the test temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("craft-autosave-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn doc(id: u64, revision: u64, dirty: bool) -> AutosaveDoc {
    AutosaveDoc { id, revision, dirty }
}

fn meta(name: &str, revision: u64) -> RecoveryMeta {
    RecoveryMeta { name: name.into(), original: None, extension: "pcraft".into(), revision, protected: false }
}

#[test]
fn a_document_the_timer_never_tracked_is_never_discarded() {
    let start = Instant::now();
    let interval = Duration::from_secs(1);
    let mut timer = Autosave::new(Some(interval));
    for step in 0..3 {
        assert!(timer.due(start + interval * step, [doc(1, 0, false)]).discard.is_empty());
    }
}

#[test]
fn a_failed_discard_comes_back_at_the_next_interval() {
    let start = Instant::now();
    let interval = Duration::from_secs(2);
    let mut timer = Autosave::new(Some(interval));
    timer.mark_autosaved(1, 1);
    assert_eq!(timer.due(start, [doc(1, 1, false)]).discard, vec![1]);
    timer.discarded(1, Err("failed".into()));
    assert!(timer.deadline().is_some());
    assert!(timer.due(start + interval / 2, [doc(1, 1, false)]).discard.is_empty());
    assert_eq!(timer.due(start + interval, [doc(1, 1, false)]).discard, vec![1]);
    timer.discarded(1, Err("failed".into()));
    let dirty = timer.due(start + interval * 2, [doc(1, 2, true)]);
    assert!(dirty.discard.is_empty());
    assert_eq!(dirty.save, vec![1]);
    assert!(timer.deadline().is_none());
}

#[test]
fn a_forced_pass_retries_writes_and_discards_without_clock_progress() {
    let now = Instant::now();
    let mut timer = Autosave::new(Some(DEFAULT_INTERVAL));
    let docs = [doc(1, 1, true)];
    timer.mark_autosaved(2, 1); // The second document has closed.
    timer.autosave_now();
    let first = timer.due(now, docs);
    assert_eq!(first.save, vec![1]);
    assert_eq!(first.discard, vec![2]);
    timer.finished(1, 1, Err("write failed".into()));
    timer.discarded(2, Err("discard failed".into()));

    assert_eq!(timer.due(now, docs), AutosaveDue::default());
    timer.autosave_now();
    assert_eq!(timer.due(now, docs), first);

    timer.finished(1, 1, Ok(()));
    timer.forget(1);
    timer.discarded(2, Err("still in use".into()));
    timer.autosave_now();
    assert_eq!(timer.due(now, []).discard, vec![2]);
}

// Nothing is due before the interval; then only dirty documents with a new revision and no
// autosave in flight; a failure returns "Autosave failed: …".
#[test]
fn due_picks_dirty_changed_documents_each_interval() {
    let minute = Duration::from_secs(60);
    let t0 = Instant::now();
    let mut timer = Autosave::new(Some(minute));
    let docs = |rev| [doc(1, rev, true), doc(2, 1, false)];
    assert!(timer.due(t0, docs(1)).save.is_empty(), "the first call starts the clock");
    assert_eq!(timer.deadline(), Some(t0 + minute));
    assert!(timer.due(t0 + minute / 2, docs(1)).save.is_empty());
    assert_eq!(timer.due(t0 + minute, docs(1)).save, vec![1]);
    assert!(timer.due(t0 + minute * 2, docs(1)).save.is_empty(), "still in flight");
    assert_eq!(timer.finished(1, 1, Ok(())), None);
    assert!(timer.due(t0 + minute * 3, docs(1)).save.is_empty(), "revision already autosaved");
    assert_eq!(timer.due(t0 + minute * 4, docs(2)).save, vec![1]);
    assert_eq!(timer.finished(1, 2, Err("disk full".into())).as_deref(), Some("Autosave failed: disk full"));
    assert_eq!(timer.due(t0 + minute * 5, docs(2)).save, vec![1], "a failed revision is tried again");
    timer.forget(1);
    assert_eq!(timer.finished(1, 2, Ok(())), None, "a result after forget is ignored");

    // A document that turns clean without a save is handed back for discarding, once.
    let mut timer = Autosave::new(Some(minute));
    timer.due(t0, docs(1));
    assert_eq!(timer.due(t0 + minute, docs(1)).save, vec![1]);
    assert_eq!(timer.finished(1, 1, Ok(())), None);
    let clean = timer.due(t0 + minute * 2, [doc(1, 1, false)]);
    assert_eq!(clean.discard, vec![1]);
    assert!(timer.due(t0 + minute * 3, [doc(1, 1, false)]).discard.is_empty());

    // An old job's result does not complete the new job of the same document.
    let mut timer = Autosave::new(Some(minute));
    timer.due(t0, docs(1));
    assert_eq!(timer.due(t0 + minute, docs(1)).save, vec![1]);
    timer.forget(1);
    assert_eq!(timer.due(t0 + minute * 2, docs(2)).save, vec![1]);
    assert_eq!(timer.finished(1, 1, Err("late".into())), None, "revision 1 is not the one in flight");
    assert!(timer.due(t0 + minute * 3, docs(2)).save.is_empty(), "revision 2 is still in flight");
    assert_eq!(timer.finished(1, 2, Ok(())), None);

    timer.set_interval(None);
    assert!(timer.due(t0 + minute * 9, docs(3)).save.is_empty());
    assert_eq!(timer.deadline(), None);
}

// The deadline wakes the window only while something waits to be autosaved: none when every
// document is clean, autosaved or being written; back on an edit or a failed write.
#[test]
fn the_deadline_is_none_while_nothing_waits_to_be_autosaved() {
    let minute = Duration::from_secs(60);
    let t0 = Instant::now();
    let mut timer = Autosave::new(Some(minute));
    timer.due(t0, [doc(1, 1, false)]);
    assert_eq!(timer.deadline(), None, "a clean document has nothing to save");
    timer.due(t0 + minute / 2, [doc(1, 2, true)]);
    assert!(timer.deadline().is_some(), "an edit brings the deadline back");
    assert_eq!(timer.due(t0 + minute, [doc(1, 2, true)]).save, vec![1]);
    assert_eq!(timer.deadline(), None, "the revision is being written");
    assert_eq!(timer.finished(1, 2, Ok(())), None);
    timer.due(t0 + minute * 2, [doc(1, 2, true)]);
    assert_eq!(timer.deadline(), None, "the revision is autosaved");
    timer.due(t0 + minute * 5 / 2, [doc(1, 3, true)]);
    assert!(timer.deadline().is_some());
    assert_eq!(timer.due(t0 + minute * 3, [doc(1, 3, true)]).save, vec![1]);
    assert!(timer.finished(1, 3, Err("disk full".into())).is_some());
    assert!(timer.deadline().is_some(), "a failed revision is tried again");
}

// An autosave after the recovery folder was removed (a cleaner, the user) makes it again.
#[test]
fn a_write_after_the_folder_was_removed_makes_it_again() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    store.write(1, &meta("a.psd", 1), b"work").unwrap();
    assert_eq!(std::fs::read(dir.join(format!("{}.pcraft", store.key(1)))).unwrap(), b"work");
}

// The folder, the one above it that was missing and the copies are the user's alone, also when a write makes the folder
// again.
#[cfg(windows)]
#[test]
fn only_the_user_can_use_the_recovery_folder_and_its_copies() {
    use crate::owner_only::{current_user_sid, foreign_access, sddl_of};
    let scratch = Scratch::new();
    let dir = scratch.0.join("App").join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();
    let me = current_user_sid().unwrap();
    for again in [false, true] {
        if again {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        store.write(1, &meta("a.psd", 1), b"work").unwrap();
        let key = store.key(1);
        for path in [scratch.0.join("App"), dir.clone(), dir.join(format!("{key}.pcraft")), dir.join(format!("{key}.json"))] {
            assert_eq!(foreign_access(&sddl_of(&path).unwrap(), &me), None, "{}", path.display());
        }
    }

    let shared = scratch.0.join("Shared");
    std::fs::create_dir(&shared).unwrap();
    let icacls = std::process::Command::new("icacls").arg(&shared).args(["/grant", "*S-1-5-32-545:(OI)(CI)R"]).output().unwrap();
    assert!(icacls.status.success(), "{}", String::from_utf8_lossy(&icacls.stderr));
    let store = RecoveryStore::open(&shared).unwrap();
    store.write(1, &meta("a.psd", 1), b"work").unwrap();
    assert!(sddl_of(&shared).unwrap().contains(";S-1-5-32-545)"));
    for extension in ["pcraft", "json"] {
        let path = shared.join(format!("{}.{extension}", store.key(1)));
        assert_eq!(foreign_access(&sddl_of(&path).unwrap(), &me), None, "{}", path.display());
    }
}

#[cfg(unix)]
#[test]
fn recovery_copies_and_sidecars_are_private_in_an_existing_folder() {
    use std::os::unix::fs::PermissionsExt as _;

    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = RecoveryStore::open(&dir).unwrap();
    store.write(1, &meta("a.psd", 1), b"work").unwrap();
    for extension in ["pcraft", "json"] {
        let path = dir.join(format!("{}.{extension}", store.key(1)));
        assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

/// In a folder whose access control list gives every new file and folder an entry, the recovery folder, the one above it
/// and the copies get none. A recovery folder that exists keeps its list, and the copies in it get none either.
#[cfg(target_os = "macos")]
#[test]
fn the_recovery_folder_and_its_copies_get_no_access_control_list() {
    use crate::owner_only::has_access_list;
    let scratch = Scratch::new();
    let (shared, dir) = (scratch.0.join("Shared"), scratch.0.join("Shared").join("App").join("Recovery"));
    std::fs::create_dir(&shared).unwrap();
    share(&shared);
    for folder in [&dir, &shared] {
        let store = RecoveryStore::open(folder).unwrap();
        store.write(1, &meta("a.psd", 1), b"work").unwrap();
        for extension in ["pcraft", "json"] {
            assert!(is_private(&folder.join(format!("{}.{extension}", store.key(1)))), "{}", folder.display());
        }
    }
    assert!(is_private(&dir) && is_private(&shared.join("App")));
    assert!(has_access_list(&shared).unwrap());
}

/// Lets other users read `path`.
#[cfg(any(unix, windows))]
fn share(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = if path.is_dir() { 0o755 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(target_os = "macos")]
    {
        let entry = if path.is_dir() { "everyone allow read,file_inherit,directory_inherit" } else { "everyone allow read" };
        let chmod = std::process::Command::new("/bin/chmod").args(["+a", entry]).arg(path).output().unwrap();
        assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
    }
    #[cfg(windows)]
    {
        let entry = if path.is_dir() { "*S-1-5-32-545:(OI)(CI)R" } else { "*S-1-5-32-545:R" };
        let icacls = std::process::Command::new("icacls").arg(path).args(["/grant", entry]).output().unwrap();
        assert!(icacls.status.success(), "{}", String::from_utf8_lossy(&icacls.stderr));
    }
    assert!(!is_private(path));
}

/// Whether no other user has access to `path`.
#[cfg(any(unix, windows))]
fn is_private(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        #[cfg(target_os = "macos")]
        if crate::owner_only::has_access_list(path).unwrap() {
            return false;
        }
        std::fs::metadata(path).unwrap().permissions().mode() & 0o077 == 0
    }
    #[cfg(windows)]
    {
        use crate::owner_only::{current_user_sid, foreign_access, sddl_of};
        foreign_access(&sddl_of(path).unwrap(), &current_user_sid().unwrap()).is_none()
    }
}

// The old folder moves as a whole when there is no new one, and copy by copy when there is one, which keeps its access.
#[cfg(any(unix, windows))]
#[test]
fn copies_that_others_could_read_are_private_after_the_move() {
    for whole in [true, false] {
        let scratch = Scratch::new();
        let (legacy, dir) = (scratch.0.join("old"), scratch.0.join("new").join("Recovery"));
        std::fs::create_dir(&legacy).unwrap();
        share(&legacy);
        let names = ["a.pcraft", "a.json", ".a.craft_tmp"];
        for name in names {
            std::fs::write(legacy.join(name), name).unwrap();
            share(&legacy.join(name));
        }
        if !whole {
            std::fs::create_dir_all(&dir).unwrap();
            share(&dir);
        }
        assert_eq!(adopt_legacy_recovery(&legacy, &dir), dir);
        assert!(!legacy.exists());
        assert_eq!(is_private(&dir), whole);
        for name in names {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), name.as_bytes());
            assert!(is_private(&dir.join(name)), "{name}, whole: {whole}");
        }
    }
}

// A link in the old folder moves as a link, and the file it leads to keeps its access.
#[cfg(unix)]
#[test]
fn a_link_in_the_old_folder_does_not_change_the_file_it_leads_to() {
    let scratch = Scratch::new();
    let (legacy, dir, outside) = (scratch.0.join("old"), scratch.0.join("new"), scratch.0.join("outside.pcraft"));
    std::fs::create_dir(&legacy).unwrap();
    std::fs::write(&outside, b"work").unwrap();
    share(&outside);
    std::os::unix::fs::symlink(&outside, legacy.join("a.pcraft")).unwrap();
    assert_eq!(adopt_legacy_recovery(&legacy, &dir), dir);
    assert_eq!(std::fs::read_link(dir.join("a.pcraft")).unwrap(), outside);
    assert!(!is_private(&outside));
}

#[cfg(any(unix, windows))]
#[test]
fn an_autosave_makes_the_adopted_copy_and_its_sidecar_private() {
    let scratch = Scratch::new();
    let (copy, side) = (scratch.0.join("old.pcraft"), scratch.0.join("old.json"));
    std::fs::write(&copy, b"work").unwrap();
    std::fs::write(&side, sidecar("a.psd", None)).unwrap();
    share(&copy);
    share(&side);
    let store = RecoveryStore::open(&scratch.0).unwrap();
    let entry = listed(&store, "old").unwrap();
    store.adopt(1, &entry);
    store.write(1, &meta("a.psd", 2), b"more").unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), b"more");
    assert!(is_private(&copy) && is_private(&side));
}

// A copy written by a run that is gone is a leftover; one of a live instance (its lock held) is
// not; discard removes copy and sidecar.
#[test]
fn leftovers_skip_live_instances() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let first = RecoveryStore::open(&dir).unwrap();
    first.write(1, &meta("a.psd", 3), b"first").unwrap();
    first.write(2, &meta("b.psd", 1), b"second").unwrap();
    first.discard(2).unwrap();
    assert!(!dir.join(format!("{}.pcraft", first.key(2))).exists());
    assert!(!dir.join(format!("{}.json", first.key(2))).exists());

    let second = RecoveryStore::open(&dir).unwrap();
    assert!(second.leftovers().is_empty(), "the first run is still alive");
    assert!(first.leftovers().is_empty(), "a store never offers its own copies");

    let key = first.key(1);
    drop(first);
    let found = second.leftovers();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].key, key);
    assert_eq!(found[0].meta, meta("a.psd", 3));
    assert_eq!(std::fs::read(&found[0].path).unwrap(), b"first");

    // Recovering adopts the key: the next autosave replaces the copy in place.
    second.adopt(7, &found[0]);
    assert_eq!(second.key(7), key);
    second.write(7, &meta("a.psd", 4), b"third").unwrap();
    assert!(second.leftovers().is_empty(), "adopted copies now belong to the live run");
    second.remove(&found[0]).unwrap();
    assert!(!found[0].path.exists());
}

// A live run can hold a lock file that can be written but not read. Its copies are not offered.
#[cfg(unix)]
#[test]
fn leftovers_skip_a_live_instance_whose_lock_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let first = RecoveryStore::open(&dir).unwrap();
    first.write(1, &meta("a.psd", 3), b"first").unwrap();
    let entries = std::fs::read_dir(&dir).unwrap().map(|entry| entry.unwrap().path());
    let locks: Vec<PathBuf> = entries.filter(|path| path.extension().is_some_and(|e| e == "lock")).collect();
    assert_eq!(locks.len(), 1);
    std::fs::set_permissions(&locks[0], std::fs::Permissions::from_mode(0o222)).unwrap();
    if std::fs::File::open(&locks[0]).is_ok() {
        eprintln!("SKIPPED: root can read a file whatever its mode is");
        return;
    }

    let second = RecoveryStore::open(&dir).unwrap();
    assert!(second.leftovers().is_empty(), "the first run is still alive");
    drop(first);
    assert_eq!(second.leftovers().len(), 1);
}

// A move that ended early can leave an empty file at a copy's name while the copy waits in the old folder.
#[test]
fn an_empty_file_without_a_sidecar_is_not_offered() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();
    for (name, contents) in [("a.pcraft", ""), ("b.pcraft", "work"), ("c.pcraft", ""), ("c.old", "work")] {
        std::fs::write(dir.join(name), contents).unwrap();
    }
    let mut offered: Vec<_> = store.leftovers().into_iter().map(|entry| entry.path).collect();
    offered.sort();
    assert_eq!(offered, [dir.join("b.pcraft"), dir.join("c.old")]);
    assert!(dir.join("a.pcraft").exists(), "the file stays");
}

// A program that reads a FIFO waits until another one writes to it.
#[test]
fn what_is_no_file_is_not_offered() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();
    let sidecar = r#"{"name":"b","original":null,"extension":"pcraft","revision":1}"#;
    for (name, contents) in [("b.json", sidecar), ("b.old", "work"), ("c.json", sidecar), ("d.old", "work")] {
        std::fs::write(dir.join(name), contents).unwrap();
    }
    for name in ["a.pcraft", "b.pcraft", "c.pcraft", "d.pcraft"] {
        std::fs::create_dir(dir.join(name)).unwrap();
    }
    #[cfg(unix)]
    {
        assert!(std::process::Command::new("mkfifo").arg(dir.join("e.pcraft")).status().unwrap().success());
        std::os::unix::fs::symlink(dir.join("e.pcraft"), dir.join("f.pcraft")).unwrap();
    }
    let mut offered: Vec<_> = store.leftovers().into_iter().map(|entry| entry.path).collect();
    offered.sort();
    assert_eq!(offered, [dir.join("b.old"), dir.join("d.old")]);
}

// An earlier version locks the file that a link in place of the migration lock names, and can still
// move the old folder. Nothing is moved, and no copy is written to the old folder.
#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_migration_lock_keeps_the_old_folder_unused() {
    let scratch = Scratch::new();
    let (legacy, dir) = (scratch.0.join("old"), scratch.0.join("new").join("Recovery"));
    let (linked, lock) = (scratch.0.join("linked"), scratch.0.join("new").join("recovery-migration.lock"));
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::create_dir_all(scratch.0.join("new")).unwrap();
    std::fs::write(legacy.join("a.pcraft"), b"work").unwrap();
    std::os::unix::fs::symlink(&linked, &lock).unwrap();
    assert_eq!(adopt_legacy_recovery(&legacy, &dir), dir);
    assert_eq!(std::fs::read(legacy.join("a.pcraft")).unwrap(), b"work");
    assert!(!dir.exists() && !linked.exists());

    // Without the link, the next launch moves the folder.
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(adopt_legacy_recovery(&legacy, &dir), dir);
    assert_eq!(std::fs::read(dir.join("a.pcraft")).unwrap(), b"work");
}

// A discard that fails leaves the adopted copy with the document, so the next discard removes it.
#[test]
fn a_failed_discard_keeps_the_adopted_copy() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let first = RecoveryStore::open(&dir).unwrap();
    first.write(1, &meta("a.psd", 3), b"first").unwrap();
    drop(first);
    let store = RecoveryStore::open(&dir).unwrap();
    let found = store.leftovers();
    store.adopt(7, &found[0]);
    // A folder under the copy's key cannot be removed as a file.
    let blocked = dir.join(format!("{}.blocked", found[0].key));
    std::fs::create_dir(&blocked).unwrap();
    assert!(store.discard(7).is_err());
    assert_eq!(store.key(7), found[0].key, "the document still has the copy it adopted");
    std::fs::remove_dir(&blocked).unwrap();
    std::fs::write(&found[0].path, b"first").unwrap();
    store.discard(7).unwrap();
    assert!(!found[0].path.exists(), "the second discard removes the adopted copy");
    assert_ne!(store.key(7), found[0].key, "the next write gets a key of this run");
}

/// The sidecar of an earlier run, as `RecoveryStore::write` lays it out, written by hand.
fn sidecar(name: &str, instance: Option<&str>) -> String {
    serde_json::json!({"name": name, "original": null, "extension": "pcraft", "revision": 1, "instance": instance}).to_string()
}

/// The leftover listed under `key`.
fn listed(store: &RecoveryStore, key: &str) -> Option<RecoveryEntry> {
    store.leftovers().into_iter().find(|e| e.key == key)
}

// The recovery folder is untrusted: a planted sidecar over MAX_SIDECAR is never read whole (its
// copy is still offered, under its key), while one at the cap is read.
#[test]
fn a_sidecar_over_the_size_cap_is_ignored_and_one_under_it_is_read() {
    let scratch = Scratch::new();
    let store = RecoveryStore::open(scratch.0.join("Recovery")).unwrap();
    let cap = usize::try_from(MAX_SIDECAR).unwrap();
    std::fs::write(store.dir().join("big.pcraft"), b"copy").unwrap();
    let oversized = sidecar(&"x".repeat(cap), None);
    assert!(oversized.len() > cap);
    std::fs::write(store.dir().join("big.json"), &oversized).unwrap();
    let entry = listed(&store, "big").unwrap();
    assert_eq!((entry.meta.name.as_str(), entry.meta.revision), ("big", 0), "the oversized sidecar was read");
    assert_eq!(std::fs::read(&entry.path).unwrap(), b"copy");

    let mut at_cap = sidecar("work.pdf", None);
    at_cap.push_str(&" ".repeat(cap - at_cap.len()));
    std::fs::write(store.dir().join("big.json"), &at_cap).unwrap();
    assert_eq!(listed(&store, "big").unwrap().meta.name, "work.pdf");
}

// A copy whose sidecar never got written (a crash between the two writes) or can't be parsed is
// still the user's work: it is offered under its key, and listing deletes nothing.
#[test]
fn an_orphan_copy_and_a_broken_sidecar_are_offered_and_listing_removes_nothing() {
    let scratch = Scratch::new();
    let store = RecoveryStore::open(scratch.0.join("Recovery")).unwrap();
    let files = ["orphan.pdf", "broken.pcraft", "broken.json"];
    for file in files {
        let bytes: &[u8] = if file.ends_with(".json") { b"{\"name\": " } else { b"work" };
        std::fs::write(store.dir().join(file), bytes).unwrap();
    }
    for _ in 0..2 {
        let orphan = listed(&store, "orphan").unwrap();
        assert_eq!((orphan.meta.name.as_str(), orphan.path.file_name().and_then(|n| n.to_str())), ("orphan", Some("orphan.pdf")));
        let broken = listed(&store, "broken").unwrap();
        assert_eq!((broken.meta.name.as_str(), broken.path.file_name().and_then(|n| n.to_str())), ("broken", Some("broken.pcraft")));
    }
    for file in files {
        assert!(store.dir().join(file).exists(), "{file} was removed by listing");
    }
}

// The copy is written before its sidecar. When the sidecar can't be written (here a folder stands
// at its name) the write reports the failure, and the copy stays and is offered after a crash.
#[test]
fn a_failed_sidecar_write_keeps_the_copy_offered() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let crashed = RecoveryStore::open(&dir).unwrap();
    let key = crashed.key(1);
    std::fs::create_dir(dir.join(format!("{key}.json"))).unwrap();
    assert!(crashed.write(1, &meta("a.pdf", 2), b"work").is_err());
    let copy = dir.join(format!("{key}.pcraft"));
    assert_eq!(std::fs::read(&copy).unwrap(), b"work");
    drop(crashed);

    let next = RecoveryStore::open(&dir).unwrap();
    let entry = listed(&next, &key).unwrap();
    assert_eq!(entry.path, copy);
}

// The lock name in a sidecar is untrusted. One that leaves the folder is never opened: here it
// would name a lock another run holds outside the folder, which would hide the copy, so the copy
// is offered as a plain leftover and the outside file is left alone.
#[test]
fn a_sidecar_naming_a_lock_outside_the_folder_is_a_plain_leftover() {
    let scratch = Scratch::new();
    let store = RecoveryStore::open(scratch.0.join("Recovery")).unwrap();
    let outside = scratch.0.join("instance-held.lock");
    let held = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&outside).unwrap();
    held.try_lock().unwrap();
    // Makes the escaping name resolve on every platform, were it ever opened.
    std::fs::create_dir(store.dir().join("instance-x")).unwrap();
    for (key, instance) in [("up", "instance-x/../../instance-held.lock"), ("back", r"instance-x\..\..\instance-held.lock")] {
        std::fs::write(store.dir().join(format!("{key}.pcraft")), b"work").unwrap();
        std::fs::write(store.dir().join(format!("{key}.json")), sidecar("a.pdf", Some(instance))).unwrap();
        let entry = listed(&store, key);
        assert_eq!(entry.map(|e| e.meta.name), Some("a.pdf".to_owned()), "{instance}");
    }
    assert!(outside.exists());
}
