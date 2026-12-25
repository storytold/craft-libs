//! `craft_platform::autosave`.
#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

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
    second.try_adopt(7, &found[0]).unwrap();
    assert_eq!(second.key(7), key);
    second.write(7, &meta("a.psd", 4), b"third").unwrap();
    assert!(second.leftovers().is_empty(), "adopted copies now belong to the live run");
    second.remove(&found[0]).unwrap();
    assert!(!found[0].path.exists());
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
    store.try_adopt(7, &found[0]).unwrap();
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

// Retrying adoption is idempotent only while the store still owns a copy.
#[test]
fn an_adoption_retry_requires_a_live_owned_copy() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let first = RecoveryStore::open(&dir).unwrap();
    first.write(1, &meta("a.psd", 1), b"first").unwrap();
    drop(first);
    let store = RecoveryStore::open(&dir).unwrap();
    let entry = store.leftovers().pop().unwrap();
    store.try_adopt(7, &entry).unwrap();
    store.try_adopt(7, &entry).unwrap();

    let mut updated = meta("a.psd", 2);
    updated.extension = "pdf".into();
    store.write(7, &updated, b"updated").unwrap();
    std::fs::remove_file(&entry.path).unwrap();
    store.try_adopt(7, &entry).unwrap();

    store.remove(&entry).unwrap();
    assert!(store.try_adopt(7, &entry).is_err(), "deleted snapshot must not be reported as adopted");
}

// Adopting or removing one leftover must not visit unrelated owners.
#[test]
fn revalidating_a_selected_copy_does_not_probe_unrelated_owners() {
    for adopt in [true, false] {
        let scratch = Scratch::new();
        let store = RecoveryStore::open(scratch.0.join("Recovery")).unwrap();
        let dir = store.dir();
        std::fs::write(dir.join("selected.pcraft"), b"selected").unwrap();
        std::fs::write(dir.join("selected.json"), sidecar("selected", None)).unwrap();
        let entry = listed(&store, "selected").unwrap();

        let marker = "instance-stale-1-0.lock";
        std::fs::write(dir.join(marker), b"").unwrap();
        std::fs::write(dir.join("unrelated.pcraft"), b"unrelated").unwrap();
        std::fs::write(dir.join("unrelated.json"), sidecar("unrelated", Some(marker))).unwrap();

        if adopt {
            store.try_adopt(1, &entry).unwrap();
        } else {
            store.remove(&entry).unwrap();
        }
        assert!(dir.join(marker).exists(), "selected revalidation must not probe unrelated owner");
        assert_eq!(std::fs::read(dir.join("unrelated.pcraft")).unwrap(), b"unrelated");
    }
}

// An old in-memory mapping is not proof of present ownership.
#[test]
fn an_adoption_retry_rejects_a_copy_without_its_owner() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let first = RecoveryStore::open(&dir).unwrap();
    first.write(1, &meta("a.psd", 1), b"first").unwrap();
    drop(first);
    let store = RecoveryStore::open(&dir).unwrap();
    let entry = store.leftovers().pop().unwrap();
    store.try_adopt(7, &entry).unwrap();

    let side = dir.join(format!("{}.json", entry.key));
    std::fs::write(&side, sidecar("a.psd", None)).unwrap();
    assert!(store.try_adopt(7, &entry).is_err());
    std::fs::remove_file(side).unwrap();
    assert!(store.try_adopt(7, &entry).is_err());
    assert_eq!(std::fs::read(&entry.path).unwrap(), b"first");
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

#[test]
fn a_stale_adopter_cannot_discard_another_instances_copy() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");

    // An earlier instance leaves an unsaved recovery copy.
    let original = RecoveryStore::open(&dir).unwrap();
    original.write(1, &meta("poster.psd", 1), b"original recovery").unwrap();

    let key = original.key(1);
    drop(original);

    // Both instances discover the same abandoned copy before
    // either has adopted it.
    let first = RecoveryStore::open(&dir).unwrap();
    let second = RecoveryStore::open(&dir).unwrap();

    let first_entry = first.leftovers().into_iter().find(|entry| entry.key == key).expect("first instance sees the abandoned copy");

    let second_entry = second.leftovers().into_iter().find(|entry| entry.key == key).expect("second instance sees the abandoned copy");

    assert_eq!(first_entry.key, second_entry.key);

    first.try_adopt(7, &first_entry).unwrap();
    let rejected = second.try_adopt(9, &second_entry);

    println!("OWNERSHIP | original={} | first={} | second={}", key, first.key(7), second.key(9),);

    first.write(7, &meta("poster.psd", 2), b"first instance's unsaved changes").unwrap();

    let path = first_entry.path;

    assert_eq!(std::fs::read(&path).unwrap(), b"first instance's unsaved changes",);

    // A second instance must not be able to delete a recovery
    // snapshot belonging to the first live instance.
    let discarded = second.discard(9);

    println!("DISCARD | result={discarded:?}");
    println!("SNAPSHOT | exists={}", path.exists());

    let remaining = std::fs::read(&path).ok();

    assert_eq!(
        remaining.as_deref(),
        Some(b"first instance's unsaved changes".as_slice()),
        "RECOVERY_OWNERSHIP: a stale adopter deleted another live instance's snapshot",
    );

    assert!(rejected.is_err(), "a second instance must not acquire the same recovery entry",);
}

#[test]
fn an_adopted_copy_is_not_offered_to_another_instance() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");

    let original = RecoveryStore::open(&dir).unwrap();
    original.write(1, &meta("poster.psd", 1), b"original recovery").unwrap();

    let key = original.key(1);
    drop(original);

    let first = RecoveryStore::open(&dir).unwrap();
    let second = RecoveryStore::open(&dir).unwrap();

    let entry = listed(&first, &key).unwrap();
    first.try_adopt(7, &entry).unwrap();

    // Ownership must take effect at adoption, not only after
    // the recovered document's next successful autosave.
    assert!(listed(&second, &key).is_none(), "RECOVERY_VISIBILITY: another instance offers an adopted copy",);

    // Exiting without another write must preserve the recovery
    // copy and make it available for recovery again.
    drop(first);

    let recovered = listed(&second, &key).unwrap();

    assert_eq!(std::fs::read(&recovered.path).unwrap(), b"original recovery",);
}

#[test]
fn a_stale_recovery_entry_cannot_remove_a_live_copy() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");

    let original = RecoveryStore::open(&dir).unwrap();
    original.write(1, &meta("poster.psd", 1), b"original recovery").unwrap();

    let key = original.key(1);
    drop(original);

    let first = RecoveryStore::open(&dir).unwrap();
    let second = RecoveryStore::open(&dir).unwrap();

    let first_entry = listed(&first, &key).unwrap();
    let stale_entry = listed(&second, &key).unwrap();

    first.try_adopt(7, &first_entry).unwrap();

    first.write(7, &meta("poster.psd", 2), b"new unsaved changes").unwrap();

    // The stale entry was obtained while its original owner
    // was gone, but the copy now belongs to a live instance.
    let result = second.remove(&stale_entry);

    println!("STALE_REMOVE | result={result:?}");

    assert_eq!(
        std::fs::read(&first_entry.path).ok().as_deref(),
        Some(b"new unsaved changes".as_slice()),
        "RECOVERY_REMOVE: stale entry removed another instance's live copy",
    );

    assert!(result.is_err(), "removing another instance's copy must report failure",);
}

#[test]
fn concurrent_adopters_cannot_share_a_recovery_key() {
    use std::sync::{Arc, Barrier};

    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");

    let original = RecoveryStore::open(&dir).unwrap();
    original.write(1, &meta("poster.psd", 1), b"original recovery").unwrap();

    let key = original.key(1);
    drop(original);

    let first = RecoveryStore::open(&dir).unwrap();
    let second = RecoveryStore::open(&dir).unwrap();

    let first_entry = listed(&first, &key).unwrap();
    let second_entry = listed(&second, &key).unwrap();

    let barrier = Arc::new(Barrier::new(2));
    let first_barrier = Arc::clone(&barrier);

    let a = std::thread::spawn(move || {
        first_barrier.wait();
        let result = first.try_adopt(7, &first_entry);
        (first, result)
    });

    let b = std::thread::spawn(move || {
        barrier.wait();
        let result = second.try_adopt(7, &second_entry);
        (second, result)
    });

    let (first, first_result) = a.join().unwrap();
    let (second, second_result) = b.join().unwrap();

    println!("CONCURRENT | first={first_result:?} | second={second_result:?}",);

    assert_ne!(first_result.is_ok(), second_result.is_ok(), "exactly one instance must acquire the recovery copy",);

    let (winner, loser) = if first_result.is_ok() { (first, second) } else { (second, first) };

    assert_eq!(winner.key(7), key);
    assert_ne!(loser.key(7), key);
    assert!(listed(&loser, &key).is_none());

    let path = dir.join(format!("{key}.pcraft"));

    winner.write(7, &meta("poster.psd", 2), b"winner's unsaved changes").unwrap();

    loser.write(7, &meta("other.psd", 1), b"loser's independent changes").unwrap();

    assert_eq!(std::fs::read(&path).unwrap(), b"winner's unsaved changes",);

    loser.discard(7).unwrap();

    assert_eq!(std::fs::read(&path).unwrap(), b"winner's unsaved changes",);

    drop(winner);

    let entry = listed(&loser, &key).unwrap();

    loser.try_adopt(9, &entry).unwrap();

    assert_eq!(loser.key(9), key);
    assert_eq!(std::fs::read(&entry.path).unwrap(), b"winner's unsaved changes",);
}

// A copy another instance took is gone for this one (NotFound), while an ownership
// transaction still running is temporary (WouldBlock): callers restoring newest-first
// must be able to tell the two apart, retrying the second instead of falling through
// to an older copy.
#[test]
fn adoption_distinguishes_a_taken_copy_from_ownership_contention() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let original = RecoveryStore::open(&dir).unwrap();
    original.write(1, &meta("poster.psd", 1), b"original recovery").unwrap();
    let key = original.key(1);
    drop(original);

    let first = RecoveryStore::open(&dir).unwrap();
    let second = RecoveryStore::open(&dir).unwrap();
    let first_entry = listed(&first, &key).unwrap();
    let second_entry = listed(&second, &key).unwrap();
    first.try_adopt(7, &first_entry).unwrap();
    let taken = second.try_adopt(7, &second_entry).unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::NotFound, "a taken copy is unavailable, not busy: {taken}");
    drop(first);

    let entry = listed(&second, &key).unwrap();
    let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(".recovery-ownership.lock")).unwrap();
    lock.try_lock().unwrap();
    let busy = second.try_adopt(7, &entry).unwrap_err();
    assert_eq!(busy.kind(), std::io::ErrorKind::WouldBlock, "a running ownership transaction is temporary: {busy}");
    lock.unlock().unwrap();
    drop(lock);
    second.try_adopt(7, &entry).unwrap();
    assert_eq!(second.key(7), key);
}

#[test]
fn failed_adoption_preserves_the_original_recovery_copy() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();

    let key = "orphan";
    let copy = dir.join("orphan.pcraft");

    std::fs::write(&copy, b"recoverable work").unwrap();

    // Simulate an unusable metadata destination without
    // modifying the recovery payload.
    std::fs::create_dir(dir.join("orphan.json")).unwrap();

    let entry = listed(&store, key).unwrap();
    let own_key = store.key(7);

    let result = store.try_adopt(7, &entry);

    println!("FAILED_ADOPTION | result={result:?}");

    assert!(result.is_err());
    assert_eq!(store.key(7), own_key);

    assert_eq!(std::fs::read(&copy).unwrap(), b"recoverable work",);

    store.discard(7).unwrap();

    assert_eq!(std::fs::read(&copy).unwrap(), b"recoverable work",);

    drop(store);

    let next = RecoveryStore::open(&dir).unwrap();

    assert!(listed(&next, key).is_some());
}

#[test]
fn recovery_ownership_survives_and_releases_across_processes() {
    const CHILD_DIR: &str = "CRAFT_TEST_RECOVERY_OWNERSHIP_CHILD_DIR";

    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let store = RecoveryStore::open(PathBuf::from(dir)).unwrap();

        let entries = store.leftovers();

        assert!(entries.iter().all(|entry| { entry.meta.name != "parent.psd" }), "the parent process's adopted copy must not be offered",);

        let entry = entries.into_iter().find(|entry| entry.meta.name == "child.psd").expect("child process sees its abandoned copy");

        store.try_adopt(9, &entry).unwrap();

        assert_eq!(std::fs::read(&entry.path).unwrap(), b"child recovery",);

        // Deliberately omit RecoveryStore's normal Drop cleanup.
        // The test process exits and the OS releases its lock.
        std::mem::forget(store);

        println!("PROCESS | child adopted and retained its recovery lock");

        return;
    }

    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");

    let original = RecoveryStore::open(&dir).unwrap();

    original.write(1, &meta("parent.psd", 1), b"parent recovery").unwrap();

    original.write(2, &meta("child.psd", 1), b"child recovery").unwrap();

    let parent_key = original.key(1);
    let child_key = original.key(2);

    drop(original);

    let parent = RecoveryStore::open(&dir).unwrap();
    let entry = listed(&parent, &parent_key).unwrap();

    parent.try_adopt(7, &entry).unwrap();

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "autosave_tests::recovery_ownership_survives_and_releases_across_processes", "--nocapture"])
        .env(CHILD_DIR, &dir)
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    println!("{stdout}");

    assert!(output.status.success(), "child process failed: {stdout}\n{stderr}",);

    assert!(stdout.contains("PROCESS | child adopted"), "the subprocess must actually execute the child trial",);

    // A terminated process no longer owns its recovery copy,
    // even when normal Rust destructors did not run.
    let recovered = listed(&parent, &child_key).unwrap();

    assert_eq!(std::fs::read(&recovered.path).unwrap(), b"child recovery",);

    assert!(listed(&parent, &parent_key).is_none());

    parent.try_adopt(8, &recovered).unwrap();

    assert_eq!(parent.key(8), child_key);
}

#[test]
fn adoption_does_not_make_a_valid_sidecar_unreadable() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();

    let cap = usize::try_from(MAX_SIDECAR).unwrap();

    // Construct a compact, valid legacy sidecar at the read limit.
    // Adding the instance owner would exceed that limit.
    let overhead = sidecar("", None).len();
    let name = "x".repeat(cap - overhead);
    let original = sidecar(&name, None);

    assert_eq!(original.len(), cap);

    let payload = dir.join("legacy.pcraft");
    let metadata = dir.join("legacy.json");

    std::fs::write(&payload, b"recoverable work").unwrap();
    std::fs::write(&metadata, &original).unwrap();

    let entry = listed(&store, "legacy").unwrap();

    assert_eq!(entry.meta.name, name);

    let own_key = store.key(7);
    let result = store.try_adopt(7, &entry);

    println!("SIDECAR_LIMIT | result={result:?}");

    assert!(result.is_err(), "RECOVERY_SIDECAR_LIMIT: adoption accepted unreadable ownership metadata",);

    assert_eq!(store.key(7), own_key);

    assert_eq!(std::fs::read_to_string(&metadata).unwrap(), original,);

    assert_eq!(std::fs::read(&payload).unwrap(), b"recoverable work",);

    assert_eq!(listed(&store, "legacy").unwrap().meta.name, name,);
}

#[test]
fn orphan_discovery_preserves_a_pending_instance_lock() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();

    std::fs::write(dir.join("orphan.pcraft"), b"recoverable work").unwrap();

    // Model an instance between opening its unique lock file
    // and acquiring the OS lock.
    let pending_path = dir.join("instance-pending.lock");

    let pending = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&pending_path).unwrap();

    assert!(listed(&store, "orphan").is_some());

    assert!(pending_path.exists(), "RECOVERY_PENDING_LOCK: discovery removed a pending instance lock",);

    pending.try_lock().unwrap();

    // The newly active instance must now be recognised.
    assert!(listed(&store, "orphan").is_none());

    drop(pending);
}

#[test]
fn owned_discard_does_not_wait_for_unrelated_ownership_changes() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();

    store.write(1, &meta("poster.psd", 1), b"owned recovery").unwrap();

    let key = store.key(1);

    // Model another instance performing an unrelated
    // ownership transaction.
    let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(".recovery-ownership.lock")).unwrap();

    lock.try_lock().unwrap();

    let result = store.discard(1);

    assert!(result.is_ok(), "RECOVERY_DISCARD_CONTENTION: owned discard failed: {result:?}",);

    assert!(!dir.join(format!("{key}.pcraft")).exists());
    assert!(!dir.join(format!("{key}.json")).exists());

    drop(lock);
}

#[test]
fn oversized_autosave_metadata_preserves_the_previous_snapshot() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();

    store.write(1, &meta("poster.psd", 1), b"previous valid recovery").unwrap();

    let key = store.key(1);
    let payload = dir.join(format!("{key}.pcraft"));
    let sidecar = dir.join(format!("{key}.json"));

    let previous_metadata = std::fs::read(&sidecar).unwrap();

    let oversized_name = "x".repeat(usize::try_from(MAX_SIDECAR).unwrap());

    let result = store.write(1, &meta(&oversized_name, 2), b"new recovery");

    assert!(result.is_err(), "RECOVERY_WRITE_LIMIT: oversized metadata was accepted",);

    assert_eq!(std::fs::read(&payload).unwrap(), b"previous valid recovery",);

    assert_eq!(std::fs::read(&sidecar).unwrap(), previous_metadata,);

    // A later valid autosave must still work.
    store.write(1, &meta("poster.psd", 2), b"new valid recovery").unwrap();

    assert_eq!(std::fs::read(&payload).unwrap(), b"new valid recovery",);

    drop(store);

    let next = RecoveryStore::open(&dir).unwrap();
    let recovered = listed(&next, &key).unwrap();

    assert_eq!(recovered.meta.revision, 2);
}

// A sidecar that is a symbolic link to the copy must not be followed by the ownership
// write: adoption refuses, and the recoverable payload stays byte-identical.
#[cfg(unix)]
#[test]
fn adoption_refuses_a_symlinked_sidecar_without_touching_the_payload() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let first = RecoveryStore::open(&dir).unwrap();
    first.write(1, &meta("a.psd", 1), b"original recovery").unwrap();
    let key = first.key(1);
    drop(first);
    let payload = dir.join(format!("{key}.pcraft"));
    let sidecar = dir.join(format!("{key}.json"));
    std::fs::remove_file(&sidecar).unwrap();
    std::os::unix::fs::symlink(&payload, &sidecar).unwrap();
    let store = RecoveryStore::open(&dir).unwrap();
    let entry = listed(&store, &key).expect("the copy is still offered");
    assert!(store.try_adopt(7, &entry).is_err(), "a symlinked sidecar must not be adopted through");
    assert_eq!(std::fs::read(&payload).unwrap(), b"original recovery");
    assert!(std::fs::symlink_metadata(&sidecar).unwrap().file_type().is_symlink());
}

// The same guard on an autosave write: a planted sidecar link must not turn the
// metadata write into a payload overwrite.
#[cfg(unix)]
#[test]
fn a_write_refuses_a_symlinked_sidecar_without_touching_the_payload() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();
    store.write(1, &meta("a.psd", 1), b"original recovery").unwrap();
    let key = store.key(1);
    let payload = dir.join(format!("{key}.pcraft"));
    let sidecar = dir.join(format!("{key}.json"));
    std::fs::remove_file(&sidecar).unwrap();
    std::os::unix::fs::symlink(&payload, &sidecar).unwrap();
    assert!(store.write(1, &meta("a.psd", 2), b"new recovery").is_err());
    assert_eq!(std::fs::read(&payload).unwrap(), b"original recovery");
}

// Recording ownership is not an edit: an adopted copy that was never rewritten keeps
// the time it was saved, so it cannot outrank a genuinely newer leftover.
#[test]
fn adoption_does_not_change_when_the_copy_was_saved() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let first = RecoveryStore::open(&dir).unwrap();
    first.write(1, &meta("a.psd", 1), b"first").unwrap();
    let key = first.key(1);
    drop(first);
    let saved = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let sidecar = std::fs::OpenOptions::new().write(true).open(dir.join(format!("{key}.json"))).unwrap();
    sidecar.set_modified(saved).unwrap();
    drop(sidecar);
    let store = RecoveryStore::open(&dir).unwrap();
    let entry = listed(&store, &key).expect("leftover");
    assert_eq!(entry.saved, saved);
    store.try_adopt(7, &entry).unwrap();
    drop(store);
    let observer = RecoveryStore::open(&dir).unwrap();
    assert_eq!(listed(&observer, &key).expect("leftover again").saved, saved);
}
#[test]
fn reserved_extensions_do_not_collide_with_the_sidecar() {
    for ext in ["json", "lock"] {
        let scratch = Scratch::new();
        let dir = scratch.0.join("Recovery");
        let store = RecoveryStore::open(&dir).unwrap();
        let mut m = meta("a.psd", 1);
        m.extension = ext.into();
        store.write(1, &m, b"document bytes").unwrap();
        let key = store.key(1);
        assert_eq!(std::fs::read(dir.join(format!("{key}.bin"))).unwrap(), b"document bytes");
    }
}
// `json` and `lock` are reserved in any case (`sanitize_extension`): a legacy payload
// under a differently-cased `.JSON` name is not a copy to offer, because on a
// case-insensitive folder recording ownership through `<key>.json` would replace
// that very file. It stays untouched instead.
#[test]
fn a_differently_cased_reserved_extension_is_not_a_leftover() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("legacy.JSON"), b"payload, not a sidecar").unwrap();
    std::fs::write(dir.join("held.LOCK"), b"payload, not a lock").unwrap();
    let store = RecoveryStore::open(&dir).unwrap();
    assert!(store.leftovers().is_empty(), "{:?}", store.leftovers());
    assert_eq!(std::fs::read(dir.join("legacy.JSON")).unwrap(), b"payload, not a sidecar");
    assert_eq!(std::fs::read(dir.join("held.LOCK")).unwrap(), b"payload, not a lock");
}

#[cfg(unix)]
#[test]
fn a_write_refuses_a_symlinked_copy_without_touching_its_target() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let store = RecoveryStore::open(&dir).unwrap();
    store.write(1, &meta("a.psd", 1), b"original").unwrap();
    let key = store.key(1);
    let sentinel = scratch.0.join("sentinel");
    std::fs::write(&sentinel, b"sentinel").unwrap();
    let copy = dir.join(format!("{key}.pcraft"));
    std::fs::remove_file(&copy).unwrap();
    std::os::unix::fs::symlink(&sentinel, &copy).unwrap();
    assert!(store.write(1, &meta("a.psd", 2), b"new").is_err());
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"sentinel");
}
#[cfg(unix)]
#[test]
fn adoption_refuses_a_hardlinked_sidecar() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("Recovery");
    let first = RecoveryStore::open(&dir).unwrap();
    first.write(1, &meta("a.psd", 1), b"original recovery").unwrap();
    let key = first.key(1);
    drop(first);
    let payload = dir.join(format!("{key}.pcraft"));
    let sidecar = dir.join(format!("{key}.json"));
    std::fs::remove_file(&sidecar).unwrap();
    std::fs::hard_link(&payload, &sidecar).unwrap();
    let store = RecoveryStore::open(&dir).unwrap();
    let entry = listed(&store, &key).expect("copy");
    assert!(store.try_adopt(7, &entry).is_err());
}
