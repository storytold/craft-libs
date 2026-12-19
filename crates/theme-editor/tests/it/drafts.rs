//! Draft records: written on the timer, read back by the next run with the source, stamp, base and draft they held.

use crate::fixtures::library_session;
use craft_host::{ManualJobs, NoPickFiles};
use craft_settings::{DiskFiles, SettingsFiles};
use craft_theme::edit::{Edit, PinSlot};
use craft_theme::{ColorToken, Mode, Rgba};
use craft_theme_editor::drafts::testing::{Probe, ProbeEvent};
use craft_theme_editor::drafts::{Drafts, INTERVAL};
use craft_theme_editor::{SessionEdit, SessionKey, Sessions, ThemeSession};
use craft_ui::testing::trial;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[trial]
fn a_draft_written_in_one_run_is_restored_in_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    let (edited, saved, id, stamp) = ((***session.draft()).clone(), (***session.saved()).clone(), session.id().clone(), session.stamp());
    {
        let mut drafts = Drafts::open(dir.path()).unwrap();
        let jobs = ManualJobs::new();
        let start = Instant::now();
        drafts.tick(start, &sessions, &jobs);
        drafts.tick(start + INTERVAL, &sessions, &jobs);
        assert_eq!(jobs.run_all(), 1, "the dirty draft is written once");
        drafts.tick(start + INTERVAL, &sessions, &jobs);
        assert_eq!(drafts.take_note(), None, "the write succeeded");
    }
    let mut drafts = Drafts::open(dir.path()).unwrap();
    let restored = drafts.restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1);
    let session = &restored[0];
    assert_eq!(session.id(), &id, "the source");
    assert_eq!(session.stamp(), stamp, "the stamp of the base file");
    assert_eq!(***session.saved(), saved, "the base");
    assert_eq!(***session.draft(), edited, "the draft");
    assert!(session.is_dirty() && session.can_undo(), "the draft is one step over the base");
    let written = session.draft_file().unwrap();
    assert!(written.contains("kept by every write"), "an unknown key of the loaded file survives the write: {written}");
}

/// Holds the write job of `sessions`' one dirty draft in `probe`'s store, runs `change` while that write is running, and
/// returns the first store step after it (`change` waiting for the write, leaving a removal to it, or reaching the
/// store); none when `change` did none of these. The write is let go when `change` waits for it, or else when `change`
/// returns.
fn during_a_write(
    probe: &Probe,
    events: std::sync::mpsc::Receiver<ProbeEvent>,
    drafts: &mut Drafts,
    sessions: &mut Sessions,
    change: impl FnOnce(&mut Drafts, &mut Sessions),
) -> Option<ProbeEvent> {
    let release = probe.hold_next_write();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, sessions, &jobs);
    drafts.tick(start + INTERVAL, sessions, &jobs);
    assert_eq!(jobs.waiting(), 1, "the dirty draft's write is queued");
    // Every thread is let go and joined before an assertion or a panic of `change` ends the trial: the writer closes the
    // probe's events when its job ends, so no receive waits for a step that cannot come, and the write is let go
    // whatever `change` did.
    let (first, seen, outcome, ran) = std::thread::scope(|scope| {
        let release = release;
        let writer = scope.spawn(|| {
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| jobs.run_all()));
            probe.close();
            ran
        });
        let first = events.recv().ok();
        let (seen, outcome) = if matches!(first, Some(ProbeEvent::Writing { .. })) {
            let let_go = release.clone();
            let releaser = scope.spawn(move || {
                let mut first = None;
                while let Ok(step) = events.recv() {
                    first = first.or(Some(step));
                    if matches!(step, ProbeEvent::Waiting { .. }) {
                        let _ = let_go.send(());
                    }
                }
                first
            });
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| change(drafts, sessions)));
            let _ = release.send(());
            (releaser.join().ok().flatten(), Some(outcome))
        } else {
            (None, None)
        };
        drop(release);
        (first, seen, outcome, writer.join().ok())
    });
    let ran = match ran {
        Some(Ok(ran)) => Some(ran),
        Some(Err(panic)) => std::panic::resume_unwind(panic),
        None => None,
    };
    assert!(matches!(first, Some(ProbeEvent::Writing { .. })), "the job's write started: {first:?}");
    if let Some(Err(panic)) = outcome {
        std::panic::resume_unwind(panic);
    }
    assert_eq!(ran, Some(1), "the one write job ran");
    seen
}

/// A discard while the timer's write of the draft is running leaves the removal to that write, which removes the record
/// as it finishes, so the write does not bring back a draft that was saved or dropped.
#[trial]
fn a_discard_during_a_write_leaves_no_record() {
    let (probe, events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    let key = session.key();
    let mut returned_during_the_write = false;
    let seen = during_a_write(&probe, events, &mut drafts, &mut sessions, |drafts, _| {
        drafts.discard(key);
        returned_during_the_write = probe.held() == 1;
    });
    assert!(matches!(seen, Some(ProbeEvent::Deferred { .. })), "the discard leaves the removal to the running write: {seen:?}");
    assert!(returned_during_the_write, "the discard returns while the write is still running");
    assert_eq!(probe.records(), Vec::new(), "the discarded draft has no record");
}

/// A flush makes the removal a discard left to a running write before it returns, as the app quits, though the
/// discarded draft is clean and has nothing to flush.
#[trial]
fn a_flush_makes_the_removal_a_discard_left_to_a_write() {
    let (probe, events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    let key = session.key();
    let mut removed_by_the_flush = false;
    during_a_write(&probe, events, &mut drafts, &mut sessions, |drafts, sessions| {
        let session = sessions.get_mut(key.clone()).unwrap();
        assert!(session.step(craft_behavior::edit_history::Step::Undo) && !session.is_dirty(), "the draft is back to its base");
        drafts.discard(key);
        drafts.flush(sessions);
        removed_by_the_flush = probe.held() == 0 && probe.records().is_empty();
    });
    assert!(removed_by_the_flush, "the write finished and the record was removed before the flush returned");
}

/// A flush as the app quits removes the record of a draft that turned clean after its last write, before the timer's
/// next tick would.
#[trial]
fn a_flush_removes_the_record_of_a_draft_that_turned_clean() {
    let (probe, _events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    let key = session.key();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(jobs.run_all(), 1, "the dirty draft is written");
    assert_eq!(probe.records().len(), 1, "the draft has a record");
    let session = sessions.get_mut(key).unwrap();
    assert!(session.step(craft_behavior::edit_history::Step::Undo) && !session.is_dirty(), "the draft is back to its base");
    drafts.flush(&sessions);
    assert_eq!(probe.records(), Vec::new(), "the clean draft has no record");
}

/// A flush while the timer's write of an older revision is running writes after it, so the record holds the newest
/// edit.
#[trial]
fn a_flush_during_a_write_keeps_the_newest_revision() {
    let (probe, events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    let key = session.key();
    let seen = during_a_write(&probe, events, &mut drafts, &mut sessions, |drafts, sessions| {
        let session = sessions.get_mut(key).unwrap();
        let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(90, 90, 90) };
        session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
        drafts.flush(sessions);
    });
    assert!(matches!(seen, Some(ProbeEvent::Waiting { .. })), "the flush waits for the running write: {seen:?}");
    let revision = sessions.iter().next().unwrap().revision();
    assert_eq!(probe.records().into_iter().map(|(_, kept)| kept).collect::<Vec<_>>(), vec![revision], "the record holds the flushed revision");
}

/// The settings-store records the web keeps drafts in behave as the recovery folder's: written on the timer, restored
/// by the next run, removed by `discard`.
#[trial]
fn drafts_kept_in_the_settings_store_are_saved_restored_and_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    let edited = (***session.draft()).clone();
    let jobs = ManualJobs::new();
    {
        let mut drafts = open();
        let start = Instant::now();
        drafts.tick(start, &sessions, &jobs);
        drafts.tick(start + INTERVAL, &sessions, &jobs);
        assert_eq!(jobs.run_all(), 1, "the dirty draft is written once");
        drafts.tick(start + INTERVAL, &sessions, &jobs);
        assert_eq!(drafts.take_note(), None, "the write succeeded");
    }
    let mut drafts = open();
    let restored = drafts.restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1);
    assert_eq!(***restored[0].draft(), edited, "the draft");
    assert!(restored[0].is_dirty() && restored[0].can_undo(), "the draft is one step over the base");
    drafts.discard(restored[0].key());
    assert!(open().restore(&NoPickFiles::default()).is_empty(), "the record is gone");
}

/// The disk, whose writes fail while `failing` is set.
#[derive(Default)]
struct FailingFiles {
    failing: AtomicBool,
}

impl SettingsFiles for FailingFiles {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        DiskFiles.read_bytes(path)
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(io::Error::other("the storage is full"));
        }
        DiskFiles.write(path, text)
    }

    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        DiskFiles.move_aside(path)
    }

    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        DiskFiles.write_backup(path, text)
    }

    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        DiskFiles.check_writable(dir)
    }
}

/// A removal a flush could not make is reported and made again at the timer's next interval.
#[trial]
fn a_removal_that_fails_in_a_flush_is_made_again_on_the_timer() {
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(FailingFiles::default());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let left = || Drafts::in_settings(dir.path(), Arc::new(DiskFiles)).unwrap().restore(&NoPickFiles::default()).len();
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel color")).unwrap();
    let key = session.key();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(jobs.run_all(), 1, "the dirty draft is written");
    let session = sessions.get_mut(key).unwrap();
    assert!(session.step(craft_behavior::edit_history::Step::Undo) && !session.is_dirty(), "the draft is back to its base");
    files.failing.store(true, Ordering::SeqCst);
    drafts.flush(&sessions);
    assert!(drafts.take_note().is_some_and(|note| note.contains("the storage is full")), "the failed removal is reported");
    assert_eq!(left(), 1, "the record is still there");
    files.failing.store(false, Ordering::SeqCst);
    let next = drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(next, Some(start + INTERVAL * 2), "the host wakes for the removal");
    drafts.tick(start + INTERVAL * 2, &sessions, &jobs);
    assert_eq!(left(), 0, "the record is gone");
    assert_eq!(drafts.take_note(), None, "the second removal succeeded");
}

/// A flush as the app quits makes the removal a discard could not make, though the discarded draft's session is closed.
#[trial]
fn a_flush_makes_a_failed_removal_of_a_closed_session_again() {
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(FailingFiles::default());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel color")).unwrap();
    let key = session.key();
    drafts.flush(&sessions);
    assert_eq!(drafts.take_note(), None, "the draft is written");
    files.failing.store(true, Ordering::SeqCst);
    drafts.discard(key);
    files.failing.store(false, Ordering::SeqCst);
    drafts.flush(&Sessions::default());
    let mut next = Drafts::in_settings(dir.path(), Arc::new(DiskFiles)).unwrap();
    assert!(next.restore(&NoPickFiles::default()).is_empty(), "the record is gone");
}

/// A removal a running write made for a discard, and that failed, is made again at the timer's next interval.
#[trial]
fn a_removal_left_to_a_write_that_fails_is_made_again_on_the_timer() {
    let (probe, events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel color")).unwrap();
    let key = session.key();
    probe.fail_next_discard();
    let seen = during_a_write(&probe, events, &mut drafts, &mut sessions, |drafts, _| drafts.discard(key));
    assert!(matches!(seen, Some(ProbeEvent::Deferred { .. })), "the discard leaves the removal to the running write: {seen:?}");
    assert_eq!(probe.records().len(), 1, "the removal failed");
    let jobs = ManualJobs::new();
    drafts.tick(Instant::now() + INTERVAL * 3, &Sessions::default(), &jobs);
    assert_eq!(probe.records(), Vec::new(), "the record is gone");
    assert!(drafts.take_note().is_some(), "the failed removal was reported");
}

/// The host wakes for a removal left to a running write, as that write does not wake it when the removal fails.
#[trial]
fn the_host_wakes_after_a_removal_left_to_a_write() {
    let (probe, events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel color")).unwrap();
    let key = session.key();
    let jobs = ManualJobs::new();
    let mut next = None;
    during_a_write(&probe, events, &mut drafts, &mut sessions, |drafts, sessions| {
        let session = sessions.get_mut(key.clone()).unwrap();
        assert!(session.step(craft_behavior::edit_history::Step::Undo) && !session.is_dirty(), "the draft is back to its base");
        drafts.discard(key);
        next = drafts.tick(Instant::now(), sessions, &jobs);
    });
    assert!(next.is_some(), "the tick while the write runs returns when to look at the removal");
}

/// A flush makes a removal again that a running write made for a discard and that failed while the flush waited.
#[trial]
fn a_flush_makes_a_failed_removal_left_to_a_write_again() {
    let (probe, events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel color")).unwrap();
    let key = session.key();
    probe.fail_next_discard();
    during_a_write(&probe, events, &mut drafts, &mut sessions, |drafts, _| {
        drafts.discard(key);
        drafts.flush(&Sessions::default());
    });
    assert_eq!(probe.records(), Vec::new(), "the record is gone");
}

/// A failed removal is made again after an edit that was undone before it was written.
#[trial]
fn a_failed_removal_is_made_again_after_an_edit_is_undone() {
    let (probe, _events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = || Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin(), "Panel color")).unwrap();
    let key = session.key();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(jobs.run_all(), 1, "the dirty draft is written");
    let undo = |sessions: &mut Sessions| {
        let session = sessions.get_mut(key.clone()).unwrap();
        assert!(session.step(craft_behavior::edit_history::Step::Undo) && !session.is_dirty(), "the draft is back to its base");
    };
    undo(&mut sessions);
    probe.fail_next_discard();
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(probe.records().len(), 1, "the removal failed");
    sessions.get_mut(key.clone()).unwrap().edit(SessionEdit::set(pin(), "Panel color")).unwrap();
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    undo(&mut sessions);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    drafts.tick(start + INTERVAL * 2, &sessions, &jobs);
    assert_eq!(probe.records(), Vec::new(), "the record is gone");
}

/// A write that ends, and whose removal for a discard fails, while the drafts read how the writes and the removals went
/// does not hide the failure: the removal is made again after an edit that was undone before it was written.
#[trial]
fn a_removal_that_fails_while_the_drafts_read_the_results_is_made_again() {
    let (probe, events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = || Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin(), "Panel color")).unwrap();
    let key = session.key();
    let undo = |sessions: &mut Sessions| {
        let session = sessions.get_mut(key.clone()).unwrap();
        assert!(session.step(craft_behavior::edit_history::Step::Undo) && !session.is_dirty(), "the draft is back to its base");
    };
    let release = probe.hold_next_write();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(jobs.waiting(), 1, "the dirty draft's write is queued");
    undo(&mut sessions);
    probe.fail_next_discard();
    let (first, deferred) = std::thread::scope(|scope| {
        let (ended, job_ended) = std::sync::mpsc::channel::<()>();
        let (writer_probe, writer_jobs) = (&probe, &jobs);
        scope.spawn(move || {
            writer_jobs.run_all();
            // The events and the job's end are reported as the channels close, so no receive waits for a step that
            // cannot come.
            writer_probe.close();
            drop(ended);
        });
        let first = events.recv().ok();
        drafts.discard(key.clone());
        let deferred = events.recv().ok();
        let let_go = release.clone();
        probe.during_next_collect(move || {
            let _ = let_go.send(());
            let _ = job_ended.recv();
        });
        drafts.tick(start + INTERVAL, &sessions, &ManualJobs::new());
        let _ = release.send(());
        (first, deferred)
    });
    assert!(matches!(first, Some(ProbeEvent::Writing { .. })), "the job's write started: {first:?}");
    assert!(matches!(deferred, Some(ProbeEvent::Deferred { .. })), "the discard leaves the removal to the running write: {deferred:?}");
    assert_eq!(probe.records().len(), 1, "the removal failed");
    sessions.get_mut(key.clone()).unwrap().edit(SessionEdit::set(pin(), "Panel color")).unwrap();
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    undo(&mut sessions);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    drafts.tick(start + INTERVAL * 2, &sessions, &jobs);
    assert_eq!(probe.records(), Vec::new(), "the record is gone");
}

/// A flush whose write fails while a write job of the draft is queued leaves the draft to the timer: the replaced job
/// writes nothing, and the next interval writes the draft.
#[trial]
fn a_draft_whose_flush_failed_is_written_at_the_next_interval() {
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(FailingFiles::default());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel color")).unwrap();
    let edited = (***session.draft()).clone();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(jobs.waiting(), 1, "the dirty draft's write is queued");
    files.failing.store(true, Ordering::SeqCst);
    drafts.flush(&sessions);
    assert!(drafts.take_note().is_some_and(|note| note.contains("the storage is full")), "the failed write is reported");
    files.failing.store(false, Ordering::SeqCst);
    assert_eq!(jobs.run_all(), 1, "the replaced job runs and writes nothing");
    drafts.tick(start + INTERVAL * 2, &sessions, &jobs);
    assert_eq!(jobs.run_all(), 1, "the draft is written again");
    let restored = Drafts::in_settings(dir.path(), Arc::new(DiskFiles)).unwrap().restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1, "the draft has a record");
    assert_eq!(***restored[0].draft(), edited, "the draft");
}

/// The settings store keeps one record per theme, so a library theme and a theme file of the same id write under the
/// same key; discarding the draft of the one that did not write the record last leaves the other's record in place.
#[trial]
fn a_settings_discard_keeps_the_record_another_document_of_the_theme_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    std::fs::write(&path, crate::fixtures::THEME).unwrap();
    let file = craft_theme::format::parse(crate::fixtures::THEME.as_bytes()).unwrap();
    let stamp = craft_theme_store::FileStamp::of_file(&path).expect("the file is stamped");
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let mut sessions = Sessions::default();
    let pin = || Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    let library = sessions.open(library_session());
    library.edit(SessionEdit::set(pin(), "Panel colour")).unwrap();
    let library = library.key();
    let session = sessions.open(ThemeSession::file(file, path.as_path(), stamp));
    session.edit(SessionEdit::set(pin(), "Panel colour")).unwrap();
    let mut drafts = open();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(jobs.run_all(), 2, "both drafts are written, the file's last");
    drafts.discard(library);
    drop(drafts);
    let restored = open().restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1, "the file's record is still there");
    assert_eq!(restored[0].key(), SessionKey::File(Arc::from(path.as_path())), "the record is the file's");
}

/// A theme file's draft comes back as a session of that file, with its stamp, beside the library theme of the same id.
#[trial]
fn a_theme_file_s_draft_is_restored_as_that_file() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    std::fs::write(&path, crate::fixtures::THEME).unwrap();
    let file = craft_theme::format::parse(crate::fixtures::THEME.as_bytes()).unwrap();
    let stamp = craft_theme_store::FileStamp::of_file(&path).expect("the file is stamped");
    let mut sessions = Sessions::default();
    sessions.open(library_session());
    let session = sessions.open(ThemeSession::file(file, path.as_path(), stamp));
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    let edited = (***session.draft()).clone();
    {
        let mut drafts = Drafts::open(dir.path()).unwrap();
        let jobs = ManualJobs::new();
        let start = Instant::now();
        drafts.tick(start, &sessions, &jobs);
        drafts.tick(start + INTERVAL, &sessions, &jobs);
        assert_eq!(jobs.run_all(), 1, "only the dirty file draft is written");
    }
    let restored = Drafts::open(dir.path()).unwrap().restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1);
    let session = &restored[0];
    assert_eq!(session.key(), SessionKey::File(Arc::from(path.as_path())), "the file, not the library theme");
    assert_eq!(session.stamp(), Some(stamp));
    assert_eq!(***session.draft(), edited);
}

/// A theme file that embeds a pack keeps it through a stored draft: the base and the draft are read as shared files.
#[trial]
fn a_theme_file_s_draft_with_an_embedded_pack_is_restored() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("shared.json");
    let mut value: serde_json::Value = serde_json::from_str(crate::fixtures::THEME).unwrap();
    value["icon_pack"] = "rounded".into();
    value["embedded"] = serde_json::json!({
        "icon_pack": {"schema": "craft-icon-pack", "schema_version": 1, "id": "rounded", "version": 1, "icons": {"close": "<svg/>"}}
    });
    let text = value.to_string();
    std::fs::write(&path, &text).unwrap();
    let file = craft_theme::format::parse_shared(text.as_bytes()).unwrap();
    let stamp = craft_theme_store::FileStamp::of_file(&path).expect("the file is stamped");
    let mut sessions = Sessions::default();
    let session = sessions.open(ThemeSession::file(file, path.as_path(), stamp));
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    {
        let mut drafts = Drafts::open(dir.path()).unwrap();
        let jobs = ManualJobs::new();
        let start = Instant::now();
        drafts.tick(start, &sessions, &jobs);
        drafts.tick(start + INTERVAL, &sessions, &jobs);
        assert_eq!(jobs.run_all(), 1);
    }
    let restored = Drafts::open(dir.path()).unwrap().restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1, "the file's draft is restored");
    assert!(restored[0].draft_file().unwrap().contains("\"embedded\""), "the embedded pack is still there");
}

/// A draft whose pack has changes comes back with the pack draft over the pack's saved version, as one undo step with
/// the theme draft.
#[trial]
fn a_pack_draft_is_restored_with_its_theme() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("shared.json");
    let mut value: serde_json::Value = serde_json::from_str(crate::fixtures::THEME).unwrap();
    value["icon_pack"] = "rounded".into();
    value["embedded"] = serde_json::json!({
        "icon_pack": {"schema": "craft-icon-pack", "schema_version": 1, "id": "rounded", "version": 1, "icons": {"close": "<svg/>"}}
    });
    let text = value.to_string();
    std::fs::write(&path, &text).unwrap();
    let file = craft_theme::format::parse_shared(text.as_bytes()).unwrap();
    let stamp = craft_theme_store::FileStamp::of_file(&path).expect("the file is stamped");
    let mut sessions = Sessions::default();
    let session = sessions.open(ThemeSession::file(file, path.as_path(), stamp));
    let edit = craft_theme::icon_pack::PackEdit::SetIcon { name: "search".to_owned(), svg: Arc::from("<svg id='new'/>") };
    session.edit(SessionEdit::pack(edit, "Replace icon")).unwrap();
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel colour")).unwrap();
    let (theme, pack) = ((***session.draft()).clone(), session.pack().as_deref().cloned());
    {
        let mut drafts = Drafts::open(dir.path()).unwrap();
        let jobs = ManualJobs::new();
        let start = Instant::now();
        drafts.tick(start, &sessions, &jobs);
        drafts.tick(start + INTERVAL, &sessions, &jobs);
        assert_eq!(jobs.run_all(), 1);
    }
    let mut restored = Drafts::open(dir.path()).unwrap().restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1, "the draft is restored");
    let session = &mut restored[0];
    assert_eq!((***session.draft()).clone(), theme, "the theme draft");
    assert_eq!(session.pack().as_deref().cloned(), pack, "the pack draft");
    assert!(session.pack_saved().as_ref().is_some_and(|saved| !saved.icons.contains_key("search")), "over the pack's saved version");
    assert!(session.step(craft_behavior::edit_history::Step::Undo));
    assert!(!session.is_dirty(), "one undo step takes both drafts back");
}

/// A draft whose app-icon set and pack both have changes comes back with both drafts over their saved versions, as
/// one undo step with the theme draft.
#[trial]
fn an_app_icon_draft_is_restored_with_its_theme() {
    use craft_theme::app_icons::{AppIconsEdit, Drawing};
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("shared.json");
    let mut value: serde_json::Value = serde_json::from_str(crate::fixtures::THEME).unwrap();
    value["icon_pack"] = "rounded".into();
    value["app_icons"] = "aurora".into();
    value["embedded"] = serde_json::json!({
        "icon_pack": {"schema": "craft-icon-pack", "schema_version": 1, "id": "rounded", "version": 1, "icons": {"close": "<svg/>"}},
        "app_icons": {"schema": "craft-app-icons", "schema_version": 1, "id": "aurora", "version": 1,
            "apps": {"photocraft": {"master": {"svg": "<svg id='lib'/>"}}}}
    });
    let text = value.to_string();
    std::fs::write(&path, &text).unwrap();
    let file = craft_theme::format::parse_shared(text.as_bytes()).unwrap();
    let stamp = craft_theme_store::FileStamp::of_file(&path).expect("the file is stamped");
    let mut sessions = Sessions::default();
    let session = sessions.open(ThemeSession::file(file, path.as_path(), stamp));
    let app = craft_theme::AppId::parse("pdfcraft").unwrap();
    let edit = AppIconsEdit::SetMaster { app: app.clone(), drawing: Drawing::Svg(Arc::from("<svg id='new'/>")) };
    session.edit(SessionEdit::app_icons(edit, "Replace app icon")).unwrap();
    let edit = craft_theme::icon_pack::PackEdit::SetIcon { name: "search".to_owned(), svg: Arc::from("<svg id='new'/>") };
    session.edit(SessionEdit::pack(edit, "Replace icon")).unwrap();
    let (set, pack) = (session.app_icons().as_deref().cloned(), session.pack().as_deref().cloned());
    {
        let mut drafts = Drafts::open(dir.path()).unwrap();
        let jobs = ManualJobs::new();
        let start = Instant::now();
        drafts.tick(start, &sessions, &jobs);
        drafts.tick(start + INTERVAL, &sessions, &jobs);
        assert_eq!(jobs.run_all(), 1);
    }
    let mut restored = Drafts::open(dir.path()).unwrap().restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1, "the draft is restored");
    let session = &mut restored[0];
    assert_eq!(session.app_icons().as_deref().cloned(), set, "the set draft");
    assert_eq!(session.pack().as_deref().cloned(), pack, "the pack draft");
    assert!(session.app_icons_saved().as_ref().is_some_and(|saved| !saved.apps.contains_key(&app)), "over the set's saved version");
    assert!(session.step(craft_behavior::edit_history::Step::Undo));
    assert!(!session.is_dirty(), "one undo step takes every draft back");
}
