//! `craft_platform::watch`: an inline `FileWatch` (no worker thread) for most tests; the digest and
//! comparison tests build a threaded one, which takes digests and compares on threads of its own.
#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]

use std::path::PathBuf;

use craft_host::Wake;

use crate::temp::TempDir;
use crate::watch::*;

fn watcher() -> FileWatch<u32> {
    FileWatch::new(Wake::none()).inline()
}

/// Two looks: the first sees the change, the second sees it unchanged and reports it.
fn settle(watch: &mut FileWatch<u32>) {
    watch.tick();
    watch.tick();
}

fn file(dir: &TempDir, name: &str, content: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, content).unwrap();
    path
}

#[test]
fn a_file_added_to_a_watched_folder_is_reported() {
    let dir = TempDir::new("craft-watch-folder").unwrap();
    let mut watch = watcher();
    watch.set([(1, dir.path().to_path_buf())]);
    settle(&mut watch);
    assert!(watch.take_changes().is_empty());
    file(&dir, "new.txt", "content");
    watch.tick();
    assert!(watch.take_changes().is_empty());
    watch.tick();
    let changes = watch.take_changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].key, 1);
    assert!(changes[0].bytes.is_none());
    settle(&mut watch);
    assert!(watch.take_changes().is_empty());
}

// A file rewritten by another writer is reported once it has stayed the same for SETTLE; the
// version recorded with known_now after the app's own save is never reported.
#[test]
fn another_writer_is_a_change_and_an_own_save_is_not() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "one");
    let mut watch = watcher();
    watch.known_now(1, &path);
    watch.set([(1, path.clone())]);
    settle(&mut watch);
    assert!(watch.take_changes().is_empty());

    std::fs::write(&path, "two!").unwrap();
    watch.tick();
    assert!(watch.take_changes().is_empty(), "reported only after it stays the same");
    watch.tick();
    let changes = watch.take_changes();
    assert_eq!(changes.len(), 1);
    assert_eq!((changes[0].key, changes[0].bytes.clone()), (1, None));
    assert_eq!(changes[0].stamp.len(), 4);

    // The app's own save.
    std::fs::write(&path, "three").unwrap();
    watch.known_now(1, &path);
    watch.set([(1, path)]);
    settle(&mut watch);
    assert!(watch.take_changes().is_empty());
}

// A permission change (or a Finder tag, LaunchServices) moves only the Unix change time. With
// the bytes the app saved still on disk that is no edit, so Save doesn't ask about a change
// nobody made; without the bytes, the digest known_now took stands in for them. Different bytes
// are still a difference.
#[cfg(unix)]
#[test]
fn a_stamp_that_differs_only_in_metadata_is_not_a_content_change() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "saved");
    let mut watch = watcher();
    watch.known_now(1, &path);
    let before = FileStamp::at(&path).unwrap();
    // Past the change time's resolution on every common file system.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode ^ 0o004)).unwrap();
    let after = FileStamp::at(&path).unwrap();
    assert!(after != before && after.metadata_only_change(before), "only the change time moved");

    assert!(!watch.disk_differs(&1, &path, Some(b"saved")));
    assert!(watch.disk_differs(&1, &path, Some(b"other")));
    assert!(!watch.disk_differs(&1, &path, None), "the digest of the saved bytes");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(watch.disk_differs(&1, &link, Some(b"other")), "a link to the file");
    assert!(!watch.disk_differs(&1, &link, None), "the digest of the saved bytes, through a link");

    std::fs::write(&path, "edits").unwrap();
    assert!(watch.disk_differs(&1, &path, Some(b"saved")), "a content edit");
    assert!(watch.disk_differs(&1, &path, None), "a content edit, against the digest");
}

/// Puts `content` at `path` as a new file (a new inode), as a cloud-sync client or a save through
/// a temporary file does. Unix only: Windows may give the new file the old one's creation time.
#[cfg(unix)]
fn replace(path: &std::path::Path, content: &str) {
    let temp = path.with_extension("new");
    std::fs::write(&temp, content).unwrap();
    std::fs::rename(&temp, path).unwrap();
}

// The same bytes put back as a new file change the stamp (a new inode) but not the length; the
// comparison reads the file on a thread and finds no difference against the digest known_now
// took on another. Other bytes of the same length, or the bytes of an older version, are a
// difference.
#[cfg(unix)]
#[test]
fn the_same_bytes_as_a_new_file_are_not_a_change_on_disk() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "saved");
    let mut watch = FileWatch::<u32>::new(Wake::none());
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));

    let before = FileStamp::at(&path).unwrap();
    replace(&path, "saved");
    assert_ne!(FileStamp::at(&path).unwrap(), before, "a new file has a new stamp");

    assert!(!watch.check_disk(&1, &path, None).wait(), "same bytes as the digest");
    assert!(!watch.check_disk(&1, &path, Some(std::sync::Arc::new(b"saved".to_vec()))).wait(), "same bytes as the app's");
    assert!(watch.disk_differs(&1, &path, None), "disk_differs compares only after a metadata change");

    replace(&path, "other");
    assert!(watch.check_disk(&1, &path, None).wait(), "other bytes of the same length");

    // A save records the new version: the old bytes are now the change.
    replace(&path, "newer");
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));
    replace(&path, "saved");
    assert!(watch.check_disk(&1, &path, None).wait(), "the bytes of an older version");
    replace(&path, "newer");
    assert!(!watch.check_disk(&1, &path, None).wait());

    // A closed document has no version to differ from.
    watch.forget(&1);
    replace(&path, "other");
    assert!(!watch.check_disk(&1, &path, None).wait());
}

#[cfg(windows)]
#[test]
fn a_replacement_with_the_same_windows_times_checks_the_bytes() {
    use std::fs::{File, FileTimes};
    use std::os::windows::fs::FileTimesExt as _;

    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "saved");
    let times = std::fs::metadata(&path).unwrap();
    let created = times.created().unwrap();
    let modified = times.modified().unwrap();
    let mut watch = FileWatch::<u32>::new(Wake::none());
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));

    let replace = |content| {
        let temp = file(&dir, "doc.sync", content);
        File::options().write(true).open(&temp).unwrap().set_times(FileTimes::new().set_created(created).set_modified(modified)).unwrap();
        std::fs::rename(temp, &path).unwrap();
        let times = std::fs::metadata(&path).unwrap();
        assert_eq!(times.created().unwrap(), created);
        assert_eq!(times.modified().unwrap(), modified);
    };

    replace("saved");
    assert!(!watch.check_disk(&1, &path, None).wait(), "the same bytes need no Save confirmation");
    replace("other");
    assert!(watch.check_disk(&1, &path, None).wait(), "replacement bytes need Save confirmation even when the file times match");
}

#[cfg(windows)]
#[test]
fn windows_metadata_stamps_still_record_the_open_version() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "saved");
    let stamp = FileStamp::of(&std::fs::metadata(&path).unwrap());
    let mut watch = watcher();
    watch.known_as(1, &path, Some(stamp));
    assert!(watch.wait_for_digest(&1), "a digest can still be recorded from a metadata stamp");
    watch.known_stamp_only_as(2, &path, Some(stamp));
    watch.set([(1, path.clone()), (2, path.clone())]);
    settle(&mut watch);
    assert!(watch.take_changes().is_empty(), "the watcher does not report its own version");
    assert!(!watch.check_stamp(&2, &path).wait(), "an unchanged metadata-only file needs no prompt");
}

// A comparison on its thread wakes the app once it has the answer, so a save waiting for it
// goes on without other input.
#[cfg(unix)]
#[test]
fn a_comparison_wakes_the_app() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "saved");
    let (woken, wakes) = std::sync::mpsc::channel();
    let woken = std::sync::Mutex::new(woken);
    let mut watch = FileWatch::<u32>::new(Wake::new(move || {
        woken.lock().unwrap().send(()).ok();
    }));
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));
    replace(&path, "saved");
    assert!(!watch.check_disk(&1, &path, None).wait());
    // Once the watcher and the comparing threads are gone, the channel holds their wakes or is
    // closed.
    let mut next = watch.check_disk(&1, &path, None);
    drop(watch);
    for _ in 0..2 {
        assert!(wakes.recv().is_ok(), "each comparison woke the app");
    }

    // The answer is in, but another writer changed the file since: that is a difference.
    replace(&path, "other");
    assert_eq!(next.answer(), Some(true), "changed after the comparison");
}

// A path through a linked folder leads to the recorded file, so its version and its digest count
// there too. The same name in another folder is another file, and so is the path through the link
// once the link leads to another folder.
#[cfg(unix)]
#[test]
fn the_recorded_file_is_compared_through_a_linked_folder() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("craft-watch-test").unwrap();
    let (home, other, folder) = (dir.path().join("home"), dir.path().join("other"), dir.path().join("linked"));
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&other).unwrap();
    symlink(&home, &folder).unwrap();
    let (path, linked, another) = (home.join("doc.txt"), folder.join("doc.txt"), other.join("doc.txt"));
    std::fs::write(&another, "another document").unwrap();
    for (recorded, asked) in [(&path, &linked), (&linked, &path)] {
        std::fs::write(&path, "saved").unwrap();
        let mut watch = watcher();
        watch.known_now(1, recorded);
        // An open file keeps its inode, so no later file gets the recorded one's.
        let _recorded = std::fs::File::open(&path).unwrap();
        assert!(!watch.check_stamp(&1, asked).wait(), "an unchanged file");

        replace(&path, "saved");
        assert!(watch.check_stamp(&1, asked).wait(), "a new file by its stamp");
        assert!(!watch.check_disk(&1, asked, None).wait(), "the same bytes as the digest");

        replace(&path, "other");
        assert!(watch.check_disk(&1, asked, None).wait(), "other bytes of the same length");
        assert!(watch.disk_differs(&1, asked, None));
        assert!(!watch.check_disk(&1, &another, None).wait(), "another file of the same name");
        assert!(!watch.check_stamp(&1, &another).wait());
        assert!(!watch.disk_differs(&1, &another, None));
    }

    let mut watch = watcher();
    watch.known_now(1, &path);
    replace(&path, "newer");
    std::fs::remove_file(&folder).unwrap();
    symlink(&other, &folder).unwrap();
    assert!(!watch.check_disk(&1, &linked, None).wait(), "the link leads to another folder now");
}

// A length that differs from the recorded version's is a difference without reading the file, and
// a file that changed before its digest could be taken has no digest, so any change asks.
#[cfg(unix)]
#[test]
fn a_check_answers_at_once_when_it_need_not_read() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "saved");
    let mut watch = FileWatch::<u32>::new(Wake::none());
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));
    let mut same = watch.check_disk(&1, &path, None);
    assert_eq!(same.answer(), Some(false), "an unchanged stamp");
    replace(&path, "longer bytes");
    let mut longer = watch.check_disk(&1, &path, None);
    assert_eq!(longer.answer(), Some(true), "another length");

    // Recorded with a stamp the file no longer has: no digest.
    let stale = FileStamp::at(&path).unwrap();
    replace(&path, "longer bytez");
    watch.known_as(2, &path, Some(stale));
    assert!(!watch.wait_for_digest(&2), "the file changed before its digest");
    replace(&path, "longer bytes");
    let mut none = watch.check_disk(&2, &path, None);
    assert_eq!(none.answer(), Some(true), "no digest to compare with");
}

// A save the app may not read back records the new version's stamp without a digest: the version
// is not a change, a later edit by another writer is a difference, and with no digest any change
// of stamp is a difference unless the app passes the bytes it wrote.
#[test]
fn a_stamp_only_version_is_recorded_without_a_digest() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "first");
    let mut watch = watcher();
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));

    std::fs::write(&path, "saved!").unwrap();
    watch.known_stamp_only(1, &path);
    assert!(!watch.wait_for_digest(&1), "no digest is taken, and the earlier one is gone");
    assert!(!watch.disk_differs(&1, &path, None), "the version written is the one recorded");
    assert!(!watch.check_disk(&1, &path, None).wait());
    watch.set([(1, path.clone())]);
    settle(&mut watch);
    assert!(watch.take_changes().is_empty(), "the app's own save is not a change");

    // Another length, so the stamp changes on file systems with coarse times too.
    std::fs::write(&path, "edited text").unwrap();
    assert!(watch.disk_differs(&1, &path, None), "another writer's edit");
    assert!(watch.check_disk(&1, &path, None).wait(), "another writer's edit, without the bytes");
    assert!(!watch.check_disk(&1, &path, Some(std::sync::Arc::new(b"edited text".to_vec()))).wait(), "the bytes the app passes");
}

// A version recorded with the digest of the bytes the app wrote keeps that digest when another app
// put the same bytes back as a new file before the app recorded it: the file is not read for the
// digest, and the same bytes are not a change on disk. Other bytes of the same length are.
#[cfg(unix)]
#[test]
fn a_digest_of_the_written_bytes_survives_a_rewrite_before_it_is_recorded() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "saved");
    let written = FileStamp::at(&path);
    replace(&path, "saved");
    let mut watch = FileWatch::<u32>::new(Wake::none());
    watch.known_as_digest(1, &path, written, content_digest(b"saved"));
    assert!(watch.wait_for_digest(&1), "the version has the digest the app gave");
    assert!(!watch.check_disk(&1, &path, None).wait(), "the same bytes as a new file");
    replace(&path, "other");
    assert!(watch.check_disk(&1, &path, None).wait(), "other bytes of the same length");

    // Without a stamp the digest is dropped, as with known_as.
    watch.known_as_digest(1, &path, None, content_digest(b"other"));
    assert!(!watch.wait_for_digest(&1), "no version, no digest");
}

// A version read without a stamp (the file was missing when its stamp was taken) drops the digest
// of the version before it: the document no longer holds those bytes, so their return is a
// difference.
#[cfg(unix)]
#[test]
fn a_version_without_a_stamp_drops_the_earlier_digest() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "first");
    let mut watch = FileWatch::<u32>::new(Wake::none());
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));

    replace(&path, "other");
    watch.known_as(1, &path, None);
    assert!(!watch.wait_for_digest(&1), "the earlier digest is gone");
    replace(&path, "first");
    assert!(watch.check_disk(&1, &path, None).wait(), "the earlier bytes under a new stamp");
}

// A comparison compares with the digest of the version recorded when it started. A newer version
// recorded while it runs, whose digest matches the file, does not make the file the same.
#[cfg(unix)]
#[test]
fn a_comparison_keeps_the_digest_it_started_with() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.txt", "first");
    let mut watch = FileWatch::<u32>::new(Wake::none());
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));
    let started = watch.recorded_note(&1);
    assert!(started.is_some());

    replace(&path, "other");
    watch.known_now(1, &path);
    assert!(watch.wait_for_digest(&1));
    assert!(watch.same_bytes_as(&1, &path, None), "the newer version's digest");
    assert!(!watch.same_bytes_as(&1, &path, started), "not the digest the comparison started with");
}

/// The changes the worker (not inline) found, waiting for its wake up to 20 s.
fn wait_for_change(watch: &mut FileWatch<u32>, woken: &std::sync::mpsc::Receiver<()>) -> Vec<Changed<u32>> {
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let changes = watch.take_changes();
        if !changes.is_empty() || std::time::Instant::now() > limit {
            return changes;
        }
        let _ = woken.recv_timeout(std::time::Duration::from_millis(100));
    }
}

// The worker hears a writer that replaces the file (writes a copy and renames it over), as
// editors and scripts save: watching the file alone loses it on inotify and kqueue, where the
// watch follows the old file. It reads the new version whole and wakes the app.
#[test]
fn the_worker_reports_a_file_replaced_by_a_rename() {
    let dir = TempDir::new("craft-watch-test").unwrap();
    let path = file(&dir, "doc.svg", "<svg>one</svg>");
    let (tx, woken) = std::sync::mpsc::channel();
    let wake = Wake::new(move || {
        let _ = tx.send(());
    });
    let complete: Complete = std::sync::Arc::new(|tail: &[u8]| tail.ends_with(b"</svg>"));
    let mut watch = FileWatch::new(wake).read(ReadPolicy::Whole { tail: 64, complete });
    watch.known_now(1, &path);
    watch.set([(1, path.clone())]);

    let copy = file(&dir, "doc.svg.tmp", "<svg>two, longer</svg>");
    std::fs::rename(&copy, &path).unwrap();
    let changes = wait_for_change(&mut watch, &woken);
    assert_eq!(changes.len(), 1, "the replaced file is reported once");
    assert_eq!(changes[0].bytes.as_deref().map(Vec::as_slice), Some(&b"<svg>two, longer</svg>"[..]));
}
