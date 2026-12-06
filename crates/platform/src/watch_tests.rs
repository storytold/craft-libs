//! `craft_platform::watch`, inline (no worker thread).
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
// nobody made; different bytes, or none to compare, are still a difference.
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
    assert!(watch.disk_differs(&1, &path, None), "nothing to compare with");

    std::fs::write(&path, "edits").unwrap();
    assert!(watch.disk_differs(&1, &path, Some(b"saved")), "a content edit");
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
