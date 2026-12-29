//! Draft records in browser storage: one item per record, so tabs that keep drafts of different documents do not write
//! over each other's.

use crate::drafts::{OtherWindow, file_session, panel, write_on_the_timer};
use crate::fixtures::{THEME, library_session};
use craft_host::NoPickFiles;
use craft_settings::{Items, testing::MemoryItems};
use craft_theme_editor::drafts::Drafts;
use craft_theme_editor::{SessionKey, Sessions, ThemeSession, ThemeSource};
use craft_ui::testing::trial;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The prefix the trials keep the records under.
const PREFIX: &str = "drafts/records/";

/// Room for every record the trials write.
const ROOM: usize = 1 << 20;

/// One tab's view of `memory` that runs another tab's change once: right before this tab's next change of an item, when
/// this tab has made its last read, or right after its next read. This tab's reads fail while `unreadable` is set, and its
/// listings while `unlisted` is.
struct RacedItems {
    memory: MemoryItems,
    before_change: Mutex<Option<OtherWindow>>,
    after_read: Mutex<Option<OtherWindow>>,
    unreadable: Arc<AtomicBool>,
    unlisted: AtomicBool,
}

impl RacedItems {
    fn over(memory: &MemoryItems) -> Arc<RacedItems> {
        let (before_change, after_read, unreadable) = (Mutex::default(), Mutex::default(), Arc::default());
        Arc::new(RacedItems { memory: memory.clone(), before_change, after_read, unreadable, unlisted: AtomicBool::new(false) })
    }
}

/// Runs the change in `slot`, if there is one. The slot is free while it runs.
fn run(slot: &Mutex<Option<OtherWindow>>) {
    let other = slot.lock().unwrap().take();
    if let Some(other) = other {
        other();
    }
}

impl Items for RacedItems {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        if self.unreadable.load(Ordering::SeqCst) {
            return Err(io::Error::other("this read fails"));
        }
        let text = self.memory.get(key);
        run(&self.after_read);
        text
    }

    fn set(&self, key: &str, value: &str) -> io::Result<()> {
        run(&self.before_change);
        self.memory.set(key, value)
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        run(&self.before_change);
        self.memory.remove(key)
    }

    fn keys(&self, prefix: &str) -> io::Result<Vec<String>> {
        if self.unlisted.load(Ordering::SeqCst) {
            return Err(io::Error::other("this listing fails"));
        }
        self.memory.keys(prefix)
    }
}

/// A tab's drafts over `items`.
fn tab(items: Arc<dyn Items>) -> Drafts {
    Drafts::in_items(PREFIX, items, ROOM).unwrap()
}

/// The sessions a tab opened now restores from `memory`, by key.
fn restored_keys(memory: &MemoryItems) -> Vec<SessionKey> {
    let mut keys: Vec<SessionKey> = tab(Arc::new(memory.clone())).restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    keys.sort();
    keys
}

/// The open documents of a tab: `session`, with the dark panel color at gray `level`.
fn edited(session: ThemeSession, level: u8) -> Sessions {
    let mut sessions = Sessions::default();
    sessions.open(session).edit(panel(level)).unwrap();
    sessions
}

/// Another tab writes its draft of the theme file at `path`.
fn write_the_file_draft(memory: &MemoryItems, path: &Path) -> OtherWindow {
    let (memory, path) = (memory.clone(), path.to_path_buf());
    Box::new(move || {
        let mut other = tab(Arc::new(memory));
        other.flush(&edited(file_session(&path), 90));
        assert_eq!(other.take_note(), None, "the other tab's draft is written");
    })
}

/// The drafts of a library theme and of a theme file with the same id come back in the next page load, each with its own
/// edits, and discarding one leaves the other.
#[trial]
fn drafts_in_browser_items_are_saved_restored_and_discarded() {
    let elsewhere = tempfile::tempdir().unwrap();
    let memory = MemoryItems::new();
    let mut sessions = edited(library_session(), 70);
    sessions.open(file_session(&elsewhere.path().join("copy.json"))).edit(panel(90)).unwrap();
    assert_eq!(write_on_the_timer(&mut tab(Arc::new(memory.clone())), &sessions), 2, "both drafts are written");
    let mut drafts = tab(Arc::new(memory.clone()));
    let restored = drafts.restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 2, "both drafts come back");
    for session in &restored {
        let written = sessions.get(session.key()).expect("a document of the last run");
        assert!(***session.draft() == ***written.draft(), "the draft of {:?}", session.key());
    }
    let (library, file) = (library_session().key(), restored.iter().map(ThemeSession::key).find(|key| *key != library_session().key()).unwrap());
    drafts.discard(library);
    assert_eq!(restored_keys(&memory), vec![file.clone()], "the file's draft is left");
    drafts.discard(file);
    assert!(memory.all().is_empty(), "no item is left: {:?}", memory.all().keys());
}

/// Another tab's draft that lands between this tab's last read and its write of another document's draft is kept.
#[trial]
fn a_raced_write_keeps_the_draft_another_tab_wrote() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let memory = MemoryItems::new();
    let items = RacedItems::over(&memory);
    let mut late = tab(Arc::clone(&items) as Arc<dyn Items>);
    *items.before_change.lock().unwrap() = Some(write_the_file_draft(&memory, &path));
    late.flush(&edited(library_session(), 70));
    assert_eq!(late.take_note(), None, "this tab's draft is written");
    let mut both = vec![library_session().key(), file_session(&path).key()];
    both.sort();
    assert_eq!(restored_keys(&memory), both, "both tabs' drafts are there");
}

/// Another tab's draft that lands between this tab's last read and its removal of another document's draft is kept.
#[trial]
fn a_raced_discard_keeps_the_draft_another_tab_wrote() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let memory = MemoryItems::new();
    let items = RacedItems::over(&memory);
    let mut late = tab(Arc::clone(&items) as Arc<dyn Items>);
    late.flush(&edited(library_session(), 70));
    *items.before_change.lock().unwrap() = Some(write_the_file_draft(&memory, &path));
    late.discard(library_session().key());
    assert_eq!(restored_keys(&memory), vec![file_session(&path).key()], "only the other tab's draft is there");
}

/// Discarding a draft leaves the newer draft another tab has written for the same document since.
#[trial]
fn a_discard_keeps_the_newer_draft_another_tab_wrote_for_the_document() {
    let memory = MemoryItems::new();
    let mut first = tab(Arc::new(memory.clone()));
    first.flush(&edited(library_session(), 70));
    let newer = edited(library_session(), 110);
    tab(Arc::new(memory.clone())).flush(&newer);
    first.discard(library_session().key());
    let restored = tab(Arc::new(memory)).restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1, "the newer draft is there");
    assert!(***restored[0].draft() == ***newer.iter().next().unwrap().draft(), "with the other tab's edit");
}

/// A tab that restores a draft while another tab discards it does not bring it back.
#[trial]
fn a_raced_restore_leaves_a_draft_another_tab_discarded() {
    let memory = MemoryItems::new();
    tab(Arc::new(memory.clone())).flush(&edited(library_session(), 70));
    let items = RacedItems::over(&memory);
    let mut late = tab(Arc::clone(&items) as Arc<dyn Items>);
    *items.after_read.lock().unwrap() = Some(Box::new({
        let memory = memory.clone();
        move || {
            let mut other = tab(Arc::new(memory));
            assert_eq!(other.restore(&NoPickFiles::default()).len(), 1, "the other tab restores the draft");
            other.discard(library_session().key());
        }
    }));
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the discarded draft is not restored");
    assert!(memory.all().is_empty(), "and its item is not written again");
}

/// A draft whose item cannot be read a second time may have changed since the first read. It is not restored then, with a
/// note, and an unchanged one comes back in a later restore.
#[trial]
fn a_restore_leaves_a_draft_it_cannot_check_to_a_later_one() {
    for discarded in [true, false] {
        let memory = MemoryItems::new();
        tab(Arc::new(memory.clone())).flush(&edited(library_session(), 70));
        let written = memory.all();
        let items = RacedItems::over(&memory);
        let mut late = tab(Arc::clone(&items) as Arc<dyn Items>);
        *items.after_read.lock().unwrap() = Some(Box::new({
            let (memory, unreadable) = (memory.clone(), Arc::clone(&items.unreadable));
            move || {
                if discarded {
                    let mut other = tab(Arc::new(memory));
                    assert_eq!(other.restore(&NoPickFiles::default()).len(), 1, "the other tab restores the draft");
                    other.discard(library_session().key());
                }
                unreadable.store(true, Ordering::SeqCst);
            }
        }));
        assert!(late.restore(&NoPickFiles::default()).is_empty(), "discarded {discarded}: a draft that cannot be checked is not restored");
        assert!(late.take_note().is_some_and(|note| note.contains("this read fails")), "discarded {discarded}: the failed read is noted");
        let left = if discarded { Default::default() } else { written };
        assert_eq!(memory.all(), left, "discarded {discarded}: the storage is as the other tab left it");
        items.unreadable.store(false, Ordering::SeqCst);
        let later = late.restore(&NoPickFiles::default());
        assert_eq!(later.len(), usize::from(!discarded), "discarded {discarded}: a later restore reads the storage again");
    }
}

/// A restore that cannot list the drafts, or cannot read one, says so. The draft stays and comes back in a later restore.
#[trial]
fn a_restore_notes_the_drafts_it_cannot_list_or_read() {
    for listing in [true, false] {
        let memory = MemoryItems::new();
        tab(Arc::new(memory.clone())).flush(&edited(library_session(), 70));
        let written = memory.all();
        let items = RacedItems::over(&memory);
        let mut late = tab(Arc::clone(&items) as Arc<dyn Items>);
        let (fails, error) = if listing { (&items.unlisted, "this listing fails") } else { (&*items.unreadable, "this read fails") };
        fails.store(true, Ordering::SeqCst);
        assert!(late.restore(&NoPickFiles::default()).is_empty(), "{error}: no draft is restored");
        let note = late.take_note();
        assert!(note.as_ref().is_some_and(|note| note.contains(error)), "{error}: the note is {note:?}");
        assert_eq!(memory.all(), written, "{error}: the storage is as it was");
        fails.store(false, Ordering::SeqCst);
        assert_eq!(late.restore(&NoPickFiles::default()).len(), 1, "{error}: a later restore brings the draft back");
        assert_eq!(late.take_note(), None, "{error}: the later restore has nothing to say");
    }
}

/// A draft that would take the records over the limit is not written, with a note, and the other drafts stay.
#[trial]
fn a_draft_over_the_limit_is_noted_and_leaves_the_others() {
    let elsewhere = tempfile::tempdir().unwrap();
    let memory = MemoryItems::new();
    let library = edited(library_session(), 70);
    tab(Arc::new(memory.clone())).flush(&library);
    let before = memory.all();
    let taken: usize = before.iter().map(|(key, text)| key.len() + text.len()).sum();
    let mut drafts = Drafts::in_items(PREFIX, Arc::new(memory.clone()), taken).unwrap();
    drafts.flush(&edited(file_session(&elsewhere.path().join("copy.json")), 90));
    assert!(drafts.take_note().is_some(), "the refused write is noted");
    assert_eq!(memory.all(), before, "the library theme's draft is as it was");
    drafts.flush(&library);
    assert_eq!(drafts.take_note(), None, "a draft that replaces its own record needs room only once");
}

/// A theme file reloaded with another theme id still has one record.
#[trial]
fn a_file_reloaded_with_another_theme_id_leaves_no_older_record() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let memory = MemoryItems::new();
    let mut sessions = edited(file_session(&path), 90);
    let mut drafts = tab(Arc::new(memory.clone()));
    drafts.flush(&sessions);
    let session = sessions.get_mut(SessionKey::File(Arc::from(path.as_path()))).unwrap();
    let stamp = session.stamp().unwrap();
    let renamed = craft_theme::format::parse(THEME.replace("trial-theme", "renamed-theme").as_bytes()).unwrap();
    session.take_disk(renamed, ThemeSource::file(path.as_path(), stamp));
    session.edit(panel(110)).unwrap();
    drafts.flush(&sessions);
    assert_eq!(drafts.take_note(), None, "the draft is written");
    assert_eq!(memory.all().len(), 1, "one record of the file: {:?}", memory.all().keys());
    let restored = tab(Arc::new(memory)).restore(&NoPickFiles::default());
    assert_eq!(restored.iter().map(|session| session.id().as_str()).collect::<Vec<_>>(), vec!["renamed-theme"], "the newer draft");
}
