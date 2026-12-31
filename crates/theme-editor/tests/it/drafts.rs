//! Draft records: written on the timer, read back by the next run with the source, stamp, base and draft they held.

use crate::fixtures::library_session;
use craft_host::{FileError, Files, InlineJobs, Jobs, ManualJobs, NoPickFiles, PendingPick, PickId, PickRequest, Picked, WriteIntent};
use craft_settings::{DiskFiles, SettingsFiles};
use craft_theme::edit::{Edit, PinSlot};
use craft_theme::{ColorToken, Mode, Rgba};
use craft_theme_editor::drafts::testing::{Probe, ProbeEvent};
use craft_theme_editor::drafts::{Drafts, INTERVAL};
use craft_theme_editor::{SessionEdit, SessionKey, Sessions, ThemeSession};
use craft_ui::testing::trial;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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

/// The file system, on which no file may be read.
#[derive(Default)]
struct DeniedReads(NoPickFiles);

impl Files for DeniedReads {
    fn pick(&self, request: PickRequest) -> PickId {
        self.0.pick(request)
    }
    fn take_answer(&self, id: PickId) -> Option<Picked> {
        self.0.take_answer(id)
    }
    fn forget(&self, id: PickId) {
        self.0.forget(id);
    }
    fn pending_pick(&self) -> Option<PendingPick> {
        self.0.pending_pick()
    }
    fn read(&self, path: &Path) -> Result<Vec<u8>, FileError> {
        Err(FileError::PermissionDenied(path.to_owned()))
    }
    fn write(&self, path: &Path, bytes: &[u8], intent: WriteIntent) -> Result<bool, FileError> {
        self.0.write(path, bytes, intent)
    }
    fn last_folder(&self, purpose: &str) -> Option<PathBuf> {
        self.0.last_folder(purpose)
    }
    fn save(&self, request: PickRequest, bytes: Vec<u8>) -> PickId {
        self.0.save(request, bytes)
    }
    fn can_pick(&self) -> bool {
        self.0.can_pick()
    }
    fn browser_saves(&self) -> bool {
        self.0.browser_saves()
    }
}

/// A record in the recovery folder that cannot be read is noted and stays for a later restore. One that another window of
/// the app removed since the folder was listed is no fault.
#[trial]
fn a_restore_notes_a_draft_file_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    Drafts::open(dir.path()).unwrap().flush(&sessions);
    let mut drafts = Drafts::open(dir.path()).unwrap();
    assert!(drafts.restore(&DeniedReads::default()).is_empty(), "the record cannot be read");
    assert!(drafts.take_note().is_some(), "the failed read is noted");
    assert!(drafts.restore(&craft_host::ScriptedFiles::default()).is_empty(), "a file service that does not find the record");
    assert_eq!(drafts.take_note(), None, "a record that is gone is not noted");
    assert_eq!(drafts.restore(&NoPickFiles::default()).len(), 1, "a later restore brings the draft back");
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

/// A flush as the app quits waits for a removal that a write job has started for a discard, though nothing asks for that
/// removal any more and the discarded draft's session is closed.
#[trial]
fn a_flush_waits_for_a_removal_that_has_started() {
    let (probe, events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(70, 70, 70) };
    session.edit(SessionEdit::set(pin, "Panel color")).unwrap();
    let key = session.key();
    let (write, removal) = (probe.hold_next_write(), probe.hold_next_discard());
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(jobs.waiting(), 1, "the dirty draft's write is queued");
    // The events are closed when the job or the flush ends, also in a panic, so no receive waits for a step that cannot
    // come, and what is held is let go whatever the discard and the flush did.
    let (steps, ran, left) = std::thread::scope(|scope| {
        let write = write;
        let writer = scope.spawn(|| {
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| jobs.run_all()));
            probe.close();
            ran
        });
        let (started, held) = std::sync::mpsc::channel::<()>();
        let let_go = write.clone();
        let releaser = scope.spawn(move || {
            let (mut steps, mut removal) = (Vec::new(), Some(removal));
            while let Ok(step) = events.recv() {
                match step {
                    ProbeEvent::Writing { .. } | ProbeEvent::Discarding { .. } => {
                        let _ = started.send(());
                    }
                    // The discard's step lets the write go.
                    ProbeEvent::Deferred { .. } => {
                        let _ = let_go.send(());
                    }
                    // The flush's step lets the removal go, and a discard that waits gets both.
                    _ => {
                        let _ = let_go.send(());
                        drop(removal.take());
                    }
                }
                steps.push(step);
            }
            steps
        });
        let left = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = held.recv();
            drafts.discard(key);
            let _ = write.send(());
            let _ = held.recv();
            drafts.flush(&Sessions::default());
            probe.records()
        }));
        probe.close();
        drop(write);
        (releaser.join(), writer.join(), left)
    });
    let left = left.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    assert!(matches!(ran, Ok(Ok(1))), "the one write job ran");
    let steps = steps.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    assert!(
        matches!(steps[..], [ProbeEvent::Writing { .. }, ProbeEvent::Deferred { .. }, ProbeEvent::Discarding { .. }, ..]),
        "the write job makes the removal the discard left to it: {steps:?}"
    );
    assert!(matches!(steps.get(3), Some(ProbeEvent::Waiting { .. })), "the flush waits for the removal: {steps:?}");
    assert_eq!(left, Vec::new(), "the record is removed before the flush returns");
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

/// The settings item of the drafts as the trials read it: the records by key.
#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct SettingsDrafts {
    records: BTreeMap<String, SettingsRecord>,
}

#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct SettingsRecord {
    revision: u64,
    record: String,
}

impl craft_settings::Settings for SettingsDrafts {
    const APP_ID: &'static str = "craft-theme-drafts";
    const SCHEMA_VERSION: u32 = 1;
}

/// The settings item of the drafts kept in `dir` of `files`.
fn settings_item(dir: &Path, files: Arc<dyn SettingsFiles>) -> craft_settings::SettingsStore<SettingsDrafts> {
    let options = craft_settings::OpenOptions::new(craft_settings::Location::Dir(dir.to_path_buf())).files(files);
    craft_settings::SettingsStore::<SettingsDrafts>::open_with(options).0
}

/// The keys of the records the settings item in `dir` holds.
fn settings_keys(dir: &Path) -> Vec<String> {
    settings_item(dir, Arc::new(craft_settings::DiskFiles)).get().records.keys().cloned().collect()
}

/// The key of the record of theme `id`'s file at `path`, with a drive letter in upper case, as the settings item has
/// it, whatever the case of the drive letter of the temporary folder.
fn file_key(id: &str, path: &Path) -> String {
    let mut path = path.to_string_lossy().into_owned();
    if path.as_bytes().get(1) == Some(&b':')
        && let Some(drive) = path.get_mut(..1)
    {
        drive.make_ascii_uppercase();
    }
    format!("{id}:{path}")
}

/// A copy of the library theme at `path`, as a session of that file.
pub(crate) fn file_session(path: &Path) -> ThemeSession {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, crate::fixtures::THEME).unwrap();
    let file = craft_theme::format::parse(crate::fixtures::THEME.as_bytes()).unwrap();
    let stamp = craft_theme_store::FileStamp::of_file(path).expect("the file is stamped");
    ThemeSession::file(file, path, stamp)
}

/// The edit that sets the dark panel color to gray `level`.
pub(crate) fn panel(level: u8) -> SessionEdit {
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color: Rgba::rgb(level, level, level) };
    SessionEdit::set(pin, "Panel colour")
}

/// Writes the drafts of `sessions` on the timer, the way a run does.
pub(crate) fn write_on_the_timer(drafts: &mut Drafts, sessions: &Sessions) -> usize {
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, sessions, &jobs);
    drafts.tick(start + INTERVAL, sessions, &jobs);
    let ran = jobs.run_all();
    drafts.tick(start + INTERVAL, sessions, &jobs);
    assert_eq!(drafts.take_note(), None, "the writes succeeded");
    ran
}

/// The disk, whose writes fail while `failing` is set, and whose next write panics once `panics` is set.
#[derive(Default)]
struct FailingFiles {
    failing: AtomicBool,
    panics: AtomicBool,
}

impl SettingsFiles for FailingFiles {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        DiskFiles.read_bytes(path)
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        assert!(!self.panics.swap(false, Ordering::SeqCst), "the write panics");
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

/// A host that drops every job unrun, as when a thread can't start.
struct RefusingJobs;

impl Jobs for RefusingJobs {
    fn spawn(&self, _name: &str, _job: Box<dyn FnOnce() + Send>) {}
}

/// A draft whose write job the host could not start is noted, wakes the host for the next interval and is written then.
#[trial]
fn a_draft_whose_write_could_not_start_is_written_at_the_next_interval() {
    let (probe, _events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    let start = Instant::now();
    drafts.tick(start, &sessions, &RefusingJobs);
    let next = drafts.tick(start + INTERVAL, &sessions, &RefusingJobs);
    assert_eq!(next, Some(start + INTERVAL * 2), "the host wakes to write the draft");
    assert_eq!(drafts.take_note().as_deref(), Some("Autosave failed: the background write did not finish"));
    assert_eq!(probe.records(), Vec::new(), "nothing is written yet");
    let jobs = ManualJobs::new();
    drafts.tick(start + INTERVAL * 2, &sessions, &jobs);
    assert_eq!(jobs.run_all(), 1, "the draft is written again");
    assert_eq!(probe.records().len(), 1, "the draft has a record");
    assert_eq!(drafts.tick(start + INTERVAL * 3, &sessions, &jobs), None, "nothing is left to write");
    assert_eq!(drafts.take_note(), None, "the second write succeeded");
}

/// A write that keeps failing the same way is noted once, though it is tried at every interval, and noted again when it
/// fails another way or after a write or a discard of the draft.
#[trial]
fn a_write_that_keeps_failing_is_noted_once() {
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(FailingFiles::default());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    session.edit(panel(70)).unwrap();
    let key = session.key();
    let start = Instant::now();
    drafts.tick(start, &sessions, &InlineJobs);
    let mut interval = 0;
    let mut note = |drafts: &mut Drafts, sessions: &Sessions, jobs: &dyn Jobs| {
        interval += 1;
        drafts.tick(start + INTERVAL * interval, sessions, jobs);
        drafts.take_note()
    };
    let refused = Some("Autosave failed: the background write did not finish".to_owned());
    assert_eq!(note(&mut drafts, &sessions, &RefusingJobs), refused);
    assert_eq!(note(&mut drafts, &sessions, &RefusingJobs), None, "the same failure");
    files.failing.store(true, Ordering::SeqCst);
    assert!(note(&mut drafts, &sessions, &InlineJobs).is_some_and(|note| note.contains("the storage is full")), "another failure");
    assert_eq!(note(&mut drafts, &sessions, &InlineJobs), None, "the same failure");
    files.failing.store(false, Ordering::SeqCst);
    assert_eq!(note(&mut drafts, &sessions, &InlineJobs), None, "the write succeeded");
    sessions.get_mut(key.clone()).unwrap().edit(panel(80)).unwrap();
    files.failing.store(true, Ordering::SeqCst);
    assert!(note(&mut drafts, &sessions, &InlineJobs).is_some(), "the first failure after a write");
    files.failing.store(false, Ordering::SeqCst);
    drafts.flush(&sessions);
    sessions.get_mut(key.clone()).unwrap().edit(panel(90)).unwrap();
    files.failing.store(true, Ordering::SeqCst);
    assert!(note(&mut drafts, &sessions, &InlineJobs).is_some(), "the first failure after a flush");
    files.failing.store(false, Ordering::SeqCst);
    drafts.discard(key);
    files.failing.store(true, Ordering::SeqCst);
    assert!(note(&mut drafts, &sessions, &InlineJobs).is_some(), "the first failure after a discard");
}

/// A write that fails after its draft was clean in between is noted, also when it says what the last failure said.
#[trial]
fn a_failure_after_the_draft_was_clean_is_noted_again() {
    let (probe, _events) = Probe::new();
    let mut drafts = Drafts::probed(probe);
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    session.edit(panel(70)).unwrap();
    let key = session.key();
    let start = Instant::now();
    drafts.tick(start, &sessions, &RefusingJobs);
    drafts.tick(start + INTERVAL, &sessions, &RefusingJobs);
    assert!(drafts.take_note().is_some(), "the write failed");
    let session = sessions.get_mut(key.clone()).unwrap();
    assert!(session.step(craft_behavior::edit_history::Step::Undo) && !session.is_dirty(), "the draft is back to its base");
    drafts.tick(start + INTERVAL * 2, &sessions, &RefusingJobs);
    assert_eq!(drafts.take_note(), None, "nothing to write");
    sessions.get_mut(key).unwrap().edit(panel(80)).unwrap();
    drafts.tick(start + INTERVAL * 3, &sessions, &RefusingJobs);
    assert!(drafts.take_note().is_some(), "the write of the new edit failed");
}

/// Of two drafts whose writes fail in one tick, the host reads one failure now and the other after the next retry.
#[trial]
fn two_drafts_that_fail_in_one_tick_are_each_noted() {
    let (dir, themes) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let files = Arc::new(FailingFiles::default());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    sessions.open(file_session(&themes.path().join("a.theme"))).edit(panel(70)).unwrap();
    // The first draft's write panics and the second's finds the storage full, at each tick.
    let start = Instant::now();
    drafts.tick(start, &sessions, &InlineJobs);
    files.failing.store(true, Ordering::SeqCst);
    let mut notes = Vec::new();
    for interval in 1..=3 {
        files.panics.store(true, Ordering::SeqCst);
        drafts.tick(start + INTERVAL * interval, &sessions, &InlineJobs);
        notes.push(drafts.take_note());
    }
    assert!(notes[0].as_ref().is_some_and(|note| note.contains("the storage is full")), "{notes:?}");
    assert!(notes[1].as_ref().is_some_and(|note| note.contains("stopped unexpectedly")), "{notes:?}");
    assert_eq!(notes[2], None, "both failures were read");
}

/// The host wakes at the next interval to look at a write that is running, again one interval later while it still runs,
/// and sleeps once the write has reported.
#[trial]
fn the_host_wakes_to_look_at_a_running_write() {
    let (probe, _events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    assert_eq!(drafts.tick(start + INTERVAL, &sessions, &jobs), Some(start + INTERVAL * 2));
    assert_eq!(drafts.tick(start + INTERVAL * 3 / 2, &sessions, &jobs), Some(start + INTERVAL * 2), "a tick in between does not move it");
    assert_eq!(drafts.tick(start + INTERVAL * 2, &sessions, &jobs), Some(start + INTERVAL * 3), "the write still runs");
    assert_eq!(jobs.run_all(), 1, "one write was started");
    assert_eq!(drafts.tick(start + INTERVAL * 3, &sessions, &jobs), None, "nothing is left to look at");
    assert_eq!(drafts.take_note(), None, "the write succeeded");
}

/// The host does not wake for a write that a flush has replaced.
#[trial]
fn the_host_sleeps_after_a_flush_replaced_the_write() {
    let (probe, _events) = Probe::new();
    let mut drafts = Drafts::probed(Arc::clone(&probe));
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(jobs.waiting(), 1, "the dirty draft's write is queued");
    drafts.flush(&sessions);
    assert_eq!(drafts.tick(start + INTERVAL, &sessions, &jobs), None, "the flush wrote the draft");
}

/// A draft whose write panics is noted and written at the next interval.
#[trial]
fn a_draft_whose_write_panics_is_written_at_the_next_interval() {
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(FailingFiles::default());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    let jobs = ManualJobs::new();
    let start = Instant::now();
    drafts.tick(start, &sessions, &jobs);
    let next = drafts.tick(start + INTERVAL, &sessions, &jobs);
    assert_eq!(next, Some(start + INTERVAL * 2), "the host wakes to look at the write");
    files.panics.store(true, Ordering::SeqCst);
    assert_eq!(jobs.run_all(), 1, "the panic does not leave the job");
    assert!(!files.panics.load(Ordering::SeqCst), "the write panicked");
    drafts.tick(start + INTERVAL * 2, &sessions, &jobs);
    assert_eq!(drafts.take_note().as_deref(), Some("Autosave failed: the background write stopped unexpectedly"));
    assert_eq!(jobs.run_all(), 1, "the draft is written again");
    let restored = Drafts::in_settings(dir.path(), Arc::new(DiskFiles)).unwrap().restore(&NoPickFiles::default());
    assert_eq!(restored.len(), 1, "the draft has a record");
}

/// A queued write job that a flush replaced, and that is dropped unrun, reports nothing: the draft's later write job is
/// still the one that is running, so no second one is started beside it.
#[trial]
fn a_replaced_write_that_is_dropped_leaves_the_later_write_running() {
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(FailingFiles::default());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    let (replaced, later) = (ManualJobs::new(), ManualJobs::new());
    let start = Instant::now();
    drafts.tick(start, &sessions, &replaced);
    drafts.tick(start + INTERVAL, &sessions, &replaced);
    assert_eq!(replaced.waiting(), 1, "the dirty draft's write is queued");
    files.failing.store(true, Ordering::SeqCst);
    drafts.flush(&sessions);
    assert!(drafts.take_note().is_some(), "the flush's write failed");
    files.failing.store(false, Ordering::SeqCst);
    drafts.tick(start + INTERVAL * 2, &sessions, &later);
    assert_eq!(later.waiting(), 1, "the draft's later write is queued");
    drop(replaced);
    drafts.tick(start + INTERVAL * 3, &sessions, &later);
    assert_eq!(drafts.take_note(), None, "the replaced write is not a failure");
    assert_eq!(later.waiting(), 1, "no second write is started");
}

/// A library theme and a theme file of the same id keep separate records in the settings store, and the next run
/// restores both, each with its own draft.
#[trial]
fn two_documents_of_one_theme_keep_separate_settings_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let mut sessions = Sessions::default();
    let library = sessions.open(library_session());
    library.edit(panel(70)).unwrap();
    let (library, library_draft) = (library.key(), (***library.draft()).clone());
    let file = sessions.open(file_session(&path));
    file.edit(panel(90)).unwrap();
    let (file, file_draft) = (file.key(), (***file.draft()).clone());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 2, "both drafts are written");
    drop(drafts);
    let restored = Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap().restore(&NoPickFiles::default());
    let mut found: Vec<(SessionKey, craft_theme::ThemeDef)> = restored.iter().map(|session| (session.key(), (***session.draft()).clone())).collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut expected = vec![(library, library_draft), (file, file_draft)];
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(found == expected, "each document's own draft comes back: {:?}", found.iter().map(|(key, _)| key).collect::<Vec<_>>());
}

/// Discarding the draft of one document of a theme leaves the record of the other document of that theme, though the
/// discarded one wrote last.
#[trial]
fn a_settings_discard_keeps_the_record_of_another_document_of_the_theme() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let mut sessions = Sessions::default();
    let library = sessions.open(library_session());
    library.edit(panel(70)).unwrap();
    let library = library.key();
    let file = sessions.open(file_session(&path));
    file.edit(panel(90)).unwrap();
    let file = file.key();
    let mut drafts = open();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 2, "both drafts are written, the file's last");
    drafts.discard(file);
    drop(drafts);
    let restored = open().restore(&NoPickFiles::default());
    assert_eq!(restored.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![library], "the library theme's record is still there");
}

/// Writes the record of the theme file at `path`, edited to gray `level`, into the settings item in `dir` of `files`
/// under the bare theme id, where earlier versions kept a theme file's record. Returns the file's session key and the
/// theme id.
fn legacy_file_record(dir: &Path, files: Arc<dyn SettingsFiles>, path: &Path, level: u8) -> (SessionKey, String) {
    let mut sessions = Sessions::default();
    let session = sessions.open(file_session(path));
    session.edit(panel(level)).unwrap();
    let (key, id) = (session.key(), session.id().as_str().to_owned());
    let mut drafts = Drafts::in_settings(dir, Arc::clone(&files)).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the file's draft is written");
    drop(drafts);
    let mut item = settings_item(dir, files);
    item.update(|stored| {
        let record = stored.records.remove(&file_key(&id, path)).expect("the file's record is under its key");
        stored.records.insert(id.clone(), record);
    });
    item.flush().unwrap();
    assert!(item.get().records.contains_key(&id), "the record is under the bare id");
    (key, id)
}

/// A theme file's record kept under the bare theme id, as earlier versions kept it, is restored as that file and moved
/// to the file's own key as it is restored, so the run after reads it once more, from there.
#[trial]
fn a_theme_file_s_record_under_the_bare_id_is_moved_to_the_file_s_key() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (key, id) = legacy_file_record(dir.path(), Arc::new(craft_settings::DiskFiles), &path, 90);
    assert_eq!(settings_keys(dir.path()), vec![id.clone()], "only the bare id holds a record");
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let restored = open().restore(&NoPickFiles::default());
    assert_eq!(restored.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![key.clone()], "the record is restored as the file");
    assert_eq!(settings_keys(dir.path()), vec![file_key(&id, &path)], "the record moved to the file's key");
    let again = open().restore(&NoPickFiles::default());
    assert_eq!(again.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![key], "one record, restored as the file");
}

/// A library theme's draft written after a theme file's record under the bare id of that theme was restored, with no
/// write of the file's draft in between, does not replace the file's record: the next run restores both.
#[trial]
fn a_library_draft_keeps_a_restored_file_record_of_the_bare_id() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (file, _) = legacy_file_record(dir.path(), Arc::new(craft_settings::DiskFiles), &path, 90);
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let mut drafts = open();
    let mut sessions = Sessions::default();
    for session in drafts.restore(&NoPickFiles::default()) {
        sessions.open(session);
    }
    let library = sessions.open(library_session());
    library.edit(panel(70)).unwrap();
    let library = library.key();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "only the library theme's draft is written");
    drop(drafts);
    let mut restored: Vec<SessionKey> = open().restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    restored.sort();
    let mut expected = vec![library, file];
    expected.sort();
    assert_eq!(restored, expected, "both records are there");
}

/// A theme file's write in a run that did not restore its record under the bare theme id replaces that record, so
/// the older draft does not come back after the newer one is saved or dropped.
#[trial]
fn a_theme_file_s_write_replaces_its_record_under_the_bare_id() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (_, id) = legacy_file_record(dir.path(), Arc::new(craft_settings::DiskFiles), &path, 90);
    let mut sessions = Sessions::default();
    sessions.open(file_session(&path)).edit(panel(110)).unwrap();
    let mut drafts = Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the newer draft is written");
    assert_eq!(settings_keys(dir.path()), vec![file_key(&id, &path)], "only the file's key holds a record");
}

/// When the restore could not remove a theme file's older record under the bare theme id beside the file's own
/// record, discarding the file's draft removes both, so the older draft does not come back.
#[trial]
fn a_theme_file_s_discard_removes_its_record_under_the_bare_id() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let dir = Path::new("drafts");
    let memory = Arc::new(craft_settings::testing::MemoryFiles::new());
    let files = || -> Arc<dyn SettingsFiles> { Arc::clone(&memory) as Arc<dyn SettingsFiles> };
    let (key, id) = legacy_file_record(dir, files(), &path, 90);
    let legacy = settings_item(dir, files()).get().records.get(&id).cloned().expect("the older record");
    let mut sessions = Sessions::default();
    sessions.open(file_session(&path)).edit(panel(110)).unwrap();
    let mut drafts = Drafts::in_settings(dir, files()).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the newer draft is written");
    drop(drafts);
    let mut item = settings_item(dir, files());
    item.update(|stored| {
        stored.records.insert(id.clone(), legacy);
    });
    item.flush().unwrap();
    assert_eq!(item.get().records.len(), 2, "both forms hold a record of the file");
    drop(item);
    let mut drafts = Drafts::in_settings(dir, files()).unwrap();
    memory.fail_writes(true);
    let restored = drafts.restore(&NoPickFiles::default());
    memory.fail_writes(false);
    assert_eq!(restored.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![key.clone()], "one session, the file's");
    assert_eq!(settings_item(dir, files()).get().records.len(), 2, "the older record could not be removed");
    drafts.discard(key);
    drop(drafts);
    assert!(Drafts::in_settings(dir, files()).unwrap().restore(&NoPickFiles::default()).is_empty(), "no record of the file is left");
}

/// A window of the app that read a theme file's record under the bare theme id before another window restored it,
/// dropped the file's draft and wrote the library theme's draft under that id leaves the library theme's record alone
/// and does not restore the dropped draft.
#[trial]
fn a_window_restoring_late_keeps_the_library_draft_another_window_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (file, _) = legacy_file_record(dir.path(), Arc::new(craft_settings::DiskFiles), &path, 90);
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let mut late = open();
    let mut early = open();
    let mut sessions = Sessions::default();
    for session in early.restore(&NoPickFiles::default()) {
        sessions.open(session);
    }
    early.discard(file.clone());
    sessions.remove(file);
    let library = sessions.open(library_session());
    library.edit(panel(70)).unwrap();
    let library = library.key();
    early.flush(&sessions);
    assert_eq!(early.take_note(), None, "the drafts are written");
    drop(early);
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the late window does not restore the dropped draft");
    drop(late);
    let restored: Vec<SessionKey> = open().restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    assert_eq!(restored, vec![library], "only the library theme's record is there");
}

/// A theme file's write in a window of the app that read the file's older record under the bare theme id, after
/// another window replaced that record with the library theme's draft, leaves the library theme's record alone.
#[trial]
fn a_file_write_keeps_a_library_draft_another_window_wrote_under_the_bare_id() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (file, _) = legacy_file_record(dir.path(), Arc::new(craft_settings::DiskFiles), &path, 90);
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let mut late = open();
    let mut early = open();
    let mut sessions = Sessions::default();
    for session in early.restore(&NoPickFiles::default()) {
        sessions.open(session);
    }
    early.discard(file.clone());
    sessions.remove(file.clone());
    let library = sessions.open(library_session());
    library.edit(panel(70)).unwrap();
    let library = library.key();
    early.flush(&sessions);
    assert_eq!(early.take_note(), None, "the library draft is written");
    drop(early);
    let mut sessions = Sessions::default();
    sessions.open(file_session(&path)).edit(panel(110)).unwrap();
    assert_eq!(write_on_the_timer(&mut late, &sessions), 1, "the late window writes the file's draft");
    drop(late);
    let mut restored: Vec<SessionKey> = open().restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    restored.sort();
    let mut expected = vec![library, file];
    expected.sort();
    assert_eq!(restored, expected, "the library theme's record is still there");
}

/// A window of the app that read a theme file's record under the bare theme id before another window moved it to the
/// file's key and wrote a newer draft there does not move its older copy over the newer draft or restore it.
#[trial]
fn a_window_restoring_late_keeps_the_newer_draft_another_window_moved() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (key, _) = legacy_file_record(dir.path(), Arc::new(craft_settings::DiskFiles), &path, 90);
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let mut late = open();
    let mut early = open();
    let mut sessions = Sessions::default();
    for session in early.restore(&NoPickFiles::default()) {
        sessions.open(session);
    }
    let session = sessions.get_mut(key.clone()).expect("the file's draft is restored");
    session.edit(panel(110)).unwrap();
    let newer = (***session.draft()).clone();
    early.flush(&sessions);
    assert_eq!(early.take_note(), None, "the newer draft is written");
    drop(early);
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the late window leaves the file's draft to the other");
    drop(late);
    let again = open().restore(&NoPickFiles::default());
    assert_eq!(again.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![key], "one record of the file");
    assert!(***again[0].draft() == newer, "the newer draft is kept");
}

/// Another window's change of the records.
pub(crate) type OtherWindow = Box<dyn FnOnce() + Send>;

/// Settings files in memory that run another window's change of the item once, right after a read of it: in the gap
/// between a window's read of the item and its write. One read of the item, or every backup, can fail.
struct Interleaved {
    memory: Arc<craft_settings::testing::MemoryFiles>,
    /// The other window's change, and how many reads come before the one it runs after.
    next: Mutex<Option<(usize, OtherWindow)>>,
    /// How many reads succeed before the one that fails; none when no read fails.
    reads_before_failure: Mutex<Option<usize>>,
    fail_backups: AtomicBool,
}

impl Interleaved {
    /// Runs `other` after the next read: the one a change decides from.
    fn after_next_read(&self, other: impl FnOnce() + Send + 'static) {
        self.after_read(0, other);
    }

    /// Runs `other` after the second read from now: the one the store makes as it saves a change.
    fn after_second_read(&self, other: impl FnOnce() + Send + 'static) {
        self.after_read(1, other);
    }

    /// Runs `other` after the read that `before` others come before.
    fn after_read(&self, before: usize, other: impl FnOnce() + Send + 'static) {
        *self.next.lock().unwrap() = Some((before, Box::new(other)));
    }

    /// Makes the read after the next `succeed` ones fail.
    fn fail_read_after(&self, succeed: usize) {
        *self.reads_before_failure.lock().unwrap() = Some(succeed);
    }
}

impl SettingsFiles for Interleaved {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        {
            let mut left = self.reads_before_failure.lock().unwrap();
            let now = *left;
            *left = now.and_then(|reads| reads.checked_sub(1));
            if now == Some(0) {
                return Err(io::Error::other("this read fails"));
            }
        }
        let bytes = self.memory.read_bytes(path);
        let next = self.next.lock().unwrap().take();
        match next {
            Some((0, other)) => other(),
            Some((before, other)) => *self.next.lock().unwrap() = Some((before - 1, other)),
            None => {}
        }
        bytes
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.memory.write(path, text)
    }

    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        self.memory.move_aside(path)
    }

    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        if self.fail_backups.load(Ordering::SeqCst) {
            return Err(io::Error::other("backups are failing"));
        }
        self.memory.write_backup(path, text)
    }

    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        self.memory.check_writable(dir)
    }
}

/// The settings item in memory in `DIR` with the record of the theme file at `path` under the bare theme id, the files
/// over it that let a trial run another window's change in a window's read-then-write, and the file's session key.
fn raced_legacy_record(path: &Path) -> (Arc<craft_settings::testing::MemoryFiles>, Arc<Interleaved>, SessionKey) {
    let memory = Arc::new(craft_settings::testing::MemoryFiles::new());
    let (file, _) = legacy_file_record(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>, path, 90);
    let files = interleaved(&memory);
    (memory, files, file)
}

/// The settings files over `memory` that let a trial run another window's change in a window's read-then-write.
fn interleaved(memory: &Arc<craft_settings::testing::MemoryFiles>) -> Arc<Interleaved> {
    Arc::new(Interleaved {
        memory: Arc::clone(memory),
        next: Mutex::default(),
        reads_before_failure: Mutex::default(),
        fail_backups: AtomicBool::new(false),
    })
}

/// Where the raced trials keep the settings item, in memory.
const DIR: &str = "drafts";

/// The drafts in the settings item in memory.
fn in_memory(memory: &Arc<craft_settings::testing::MemoryFiles>) -> Drafts {
    Drafts::in_settings(DIR, Arc::clone(memory) as Arc<dyn SettingsFiles>).unwrap()
}

/// Another window restores the theme file's draft, drops it and writes the library theme's draft under the bare id.
fn drop_the_file_and_write_the_library_draft(
    memory: &Arc<craft_settings::testing::MemoryFiles>,
    file: &SessionKey,
) -> impl FnOnce() + Send + 'static {
    let (memory, file) = (Arc::clone(memory), file.clone());
    move || {
        let mut early = in_memory(&memory);
        let mut sessions = Sessions::default();
        for session in early.restore(&NoPickFiles::default()) {
            sessions.open(session);
        }
        early.discard(file.clone());
        sessions.remove(file);
        sessions.open(library_session()).edit(panel(70)).unwrap();
        early.flush(&sessions);
        assert_eq!(early.take_note(), None, "the other window's library draft is written");
    }
}

/// The sessions the next run restores from the settings item in memory, by key.
fn restored_keys(memory: &Arc<craft_settings::testing::MemoryFiles>) -> Vec<SessionKey> {
    let mut keys: Vec<SessionKey> = in_memory(memory).restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    keys.sort();
    keys
}

/// A window moving a theme file's record from the bare theme id, while another window drops that draft and writes the
/// library theme's draft under the id between the first window's read of the item and its write, keeps the library
/// theme's record and does not restore the dropped draft.
#[trial]
fn a_raced_restore_keeps_the_library_draft_another_window_wrote() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, files, file) = raced_legacy_record(&path);
    let library = library_session().key();
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    files.after_second_read(drop_the_file_and_write_the_library_draft(&memory, &file));
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the late window does not restore the dropped draft");
    drop(late);
    assert_eq!(restored_keys(&memory), vec![library], "only the library theme's record is there");
}

/// A window moving a theme file's record from the bare theme id, while another window moves it, edits the draft and
/// writes the newer draft between the first window's read of the item and its write, keeps the newer draft and does
/// not restore its older copy.
#[trial]
fn a_raced_restore_keeps_the_newer_draft_another_window_wrote() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, files, file) = raced_legacy_record(&path);
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let (sent, newer) = std::sync::mpsc::channel();
    files.after_second_read({
        let (memory, file) = (Arc::clone(&memory), file.clone());
        move || {
            let mut early = in_memory(&memory);
            let mut sessions = Sessions::default();
            for session in early.restore(&NoPickFiles::default()) {
                sessions.open(session);
            }
            let session = sessions.get_mut(file).expect("the other window restores the file's draft");
            session.edit(panel(110)).unwrap();
            sent.send((***session.draft()).clone()).unwrap();
            early.flush(&sessions);
            assert_eq!(early.take_note(), None, "the newer draft is written");
        }
    });
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the late window leaves the file's draft to the other");
    drop(late);
    let newer = newer.recv().expect("the other window ran");
    let again = in_memory(&memory).restore(&NoPickFiles::default());
    assert_eq!(again.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![file], "one record of the file");
    assert!(***again[0].draft() == newer, "the newer draft is kept");
}

/// A window moving a theme file's record from the bare theme id, while another window restores and discards that
/// draft between the first window's read of the item and its write, does not restore the discarded draft or write it
/// back.
#[trial]
fn a_raced_restore_does_not_bring_back_a_draft_another_window_discarded() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, files, file) = raced_legacy_record(&path);
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    files.after_second_read({
        let memory = Arc::clone(&memory);
        move || {
            let mut early = in_memory(&memory);
            assert_eq!(early.restore(&NoPickFiles::default()).len(), 1, "the other window restores the file's draft");
            early.discard(file);
        }
    });
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the late window does not restore the discarded draft");
    drop(late);
    assert!(restored_keys(&memory).is_empty(), "no record of the file is left");
}

/// A window moving a theme file's record from the bare theme id, when the settings item is damaged between the
/// window's read of it and its write, still restores the draft and writes its record under the file's key.
#[trial]
fn a_restore_writes_the_moved_record_when_the_item_is_damaged_meanwhile() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, files, file) = raced_legacy_record(&path);
    let id = library_session().id().as_str().to_owned();
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    files.after_second_read({
        let memory = Arc::clone(&memory);
        move || memory.put_bytes(Path::new(DIR).join(craft_settings::store::CONFIG_FILE), b"records = [[".to_vec())
    });
    let restored = late.restore(&NoPickFiles::default());
    assert_eq!(restored.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![file.clone()], "the draft is restored");
    drop(late);
    let keys: Vec<String> = settings_item(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>).get().records.keys().cloned().collect();
    assert_eq!(keys, vec![file_key(&id, &path)], "the record is under the file's key");
}

/// A theme file's write that would remove the file's older record under the bare theme id, while another window drops
/// that draft and writes the library theme's draft under the id between the first window's read of the item and its
/// write, keeps the library theme's record beside the file's newer one.
#[trial]
fn a_raced_file_write_keeps_the_library_draft_another_window_wrote() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, files, file) = raced_legacy_record(&path);
    let library = library_session().key();
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let mut sessions = Sessions::default();
    sessions.open(file_session(&path)).edit(panel(110)).unwrap();
    files.after_next_read(drop_the_file_and_write_the_library_draft(&memory, &file));
    assert_eq!(write_on_the_timer(&mut late, &sessions), 1, "the late window writes the file's draft");
    drop(late);
    let mut expected = vec![library, file];
    expected.sort();
    assert_eq!(restored_keys(&memory), expected, "the library theme's record is still there");
}

/// The records of the settings item in memory, by key.
fn records_in(memory: &Arc<craft_settings::testing::MemoryFiles>) -> BTreeMap<String, SettingsRecord> {
    settings_item(Path::new(DIR), Arc::clone(memory) as Arc<dyn SettingsFiles>).get().records.clone()
}

/// A run over `memory` that restored a theme file's record of the bare theme id and could not move it to the file's
/// key: the drafts and the restored sessions.
fn restored_without_the_move(memory: &Arc<craft_settings::testing::MemoryFiles>) -> (Drafts, Sessions) {
    let mut drafts = in_memory(memory);
    let mut sessions = Sessions::default();
    memory.fail_writes(true);
    for session in drafts.restore(&NoPickFiles::default()) {
        sessions.open(session);
    }
    memory.fail_writes(false);
    assert_eq!(sessions.iter().count(), 1, "the file's draft is restored though it did not move");
    (drafts, sessions)
}

/// A theme file's write in a window whose restore could not move the file's record from the bare theme id, after
/// another window moved it, dropped it and wrote the library theme's draft under the id, leaves the library theme's
/// record alone.
#[trial]
fn a_file_write_after_a_failed_move_keeps_the_library_draft_another_window_wrote() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, _, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let library = library_session().key();
    let (mut late, mut sessions) = restored_without_the_move(&memory);
    drop_the_file_and_write_the_library_draft(&memory, &file)();
    sessions.get_mut(file.clone()).unwrap().edit(panel(110)).unwrap();
    assert_eq!(write_on_the_timer(&mut late, &sessions), 1, "the file's draft is written");
    let mut expected = vec![library, file];
    expected.sort();
    assert_eq!(restored_keys(&memory), expected, "the library theme's record is still there");
}

/// A discard of a theme file's draft in a window whose restore could not move the file's record from the bare theme
/// id, after another window wrote the library theme's draft under the id, leaves the library theme's record alone.
#[trial]
fn a_discard_after_a_failed_move_keeps_the_library_draft_another_window_wrote() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, _, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let library = library_session().key();
    let (mut late, _) = restored_without_the_move(&memory);
    drop_the_file_and_write_the_library_draft(&memory, &file)();
    late.discard(file);
    assert_eq!(restored_keys(&memory), vec![library], "the library theme's record is still there");
}

/// A theme file's write in a window whose restore could not move the file's record from the bare theme id, after the
/// item was cleared, writes the file's newer record alone: the older one does not come back under the bare id.
#[trial]
fn a_file_write_after_a_failed_move_does_not_bring_back_the_older_record_of_a_cleared_item() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, _, file) = raced_legacy_record(&path);
    let id = library_session().id().as_str().to_owned();
    let (mut late, mut sessions) = restored_without_the_move(&memory);
    memory.put_bytes(Path::new(DIR).join(craft_settings::store::CONFIG_FILE), Vec::new());
    sessions.get_mut(file).unwrap().edit(panel(110)).unwrap();
    assert_eq!(write_on_the_timer(&mut late, &sessions), 1, "the file's draft is written");
    assert_eq!(records_in(&memory).into_keys().collect::<Vec<_>>(), vec![file_key(&id, &path)], "only the newer record is written");
}

/// A library theme's write in a window whose restore could not move a theme file's record from the bare theme id, after
/// another window dropped that draft, does not write the dropped draft back.
#[trial]
fn a_library_write_after_a_failed_move_does_not_bring_back_a_dropped_file_draft() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, _, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let (mut late, mut sessions) = restored_without_the_move(&memory);
    drop_the_file_and_write_the_library_draft(&memory, &file)();
    let library = sessions.open(library_session());
    library.edit(panel(110)).unwrap();
    let library = library.key();
    assert_eq!(write_on_the_timer(&mut late, &sessions), 1, "the library theme's draft is written");
    assert_eq!(restored_keys(&memory), vec![library], "the dropped draft of the file stays dropped");
}

/// A window that read a theme file's record under the file's key before another window wrote a newer draft there does
/// not restore its older copy, also after a move of another record read the item again.
#[trial]
fn a_window_restoring_late_leaves_a_draft_another_window_changed_under_its_key() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, _, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let (mut sessions, other) = write_the_zinc_draft(&memory);
    let mut late = in_memory(&memory);
    sessions.get_mut(other.clone()).unwrap().edit(panel(110)).unwrap();
    let mut early = in_memory(&memory);
    early.flush(&sessions);
    assert_eq!(early.take_note(), None, "the newer draft is written");
    let newer = records_in(&memory);
    let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    assert_eq!(restored, vec![file], "the draft the other window changed is left to it");
    assert!(records_in(&memory).get("zinc-theme") == newer.get("zinc-theme"), "the newer draft is kept");
    let mut late = in_memory(&memory);
    assert_eq!(late.restore(&NoPickFiles::default()).len(), 2, "unchanged records are restored under their own keys");
}

/// How many reads of the item a change that is written makes: the one it decides from, the store's as it saves, and the
/// checks just before the backup and the write.
const READS: usize = 4;

/// When any one read of the move of a restored record fails, no window has changed the record, so the draft is restored
/// and the next attempt moves the record.
#[trial]
fn a_restore_keeps_the_draft_when_a_read_of_its_move_fails() {
    for succeed in 0..READS {
        let elsewhere = tempfile::tempdir().unwrap();
        let path = elsewhere.path().join("copy.json");
        let (memory, files, file) = raced_legacy_record(&path);
        let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
        files.fail_read_after(succeed);
        let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
        assert_eq!(*files.reads_before_failure.lock().unwrap(), None, "read {succeed} failed");
        assert_eq!(restored, vec![file], "the draft is restored, read {succeed}");
        let own = file_key(library_session().id().as_str(), &path);
        assert_eq!(records_in(&memory).into_keys().collect::<Vec<_>>(), vec![own], "the record moved, read {succeed}");
    }
}

/// Writes the draft of a library theme other than the fixture's, `zinc-theme`, to the item in memory, as another window
/// would. Its record comes after those of the fixture theme.
fn write_the_zinc_draft(memory: &Arc<craft_settings::testing::MemoryFiles>) -> (Sessions, SessionKey) {
    let theme = crate::fixtures::THEME.replace("trial-theme", "zinc-theme");
    let parsed = craft_theme::format::parse(theme.as_bytes()).unwrap();
    let mut sessions = Sessions::default();
    let session = sessions.open(ThemeSession::library(parsed, library_session().stamp().unwrap()));
    session.edit(panel(70)).unwrap();
    let key = session.key();
    in_memory(memory).flush(&sessions);
    (sessions, key)
}

/// An unrelated draft that another window wrote after this one opened the item, and discards between any two reads of
/// this window's move of a record, does not come back with the move.
#[trial]
fn a_raced_restore_does_not_bring_back_an_unrelated_draft_another_window_discarded() {
    // The last read is the check the write follows, with nothing between them.
    for before in 0..READS - 1 {
        let elsewhere = tempfile::tempdir().unwrap();
        let path = elsewhere.path().join("copy.json");
        let (memory, files, file) = raced_legacy_record(&path);
        let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
        let config = Path::new(DIR).join(craft_settings::store::CONFIG_FILE);
        let opened = memory.text(&config).expect("the item");
        // The other window is of an earlier version, so its write leaves the file's record under the bare id.
        let aside = Arc::new(craft_settings::testing::MemoryFiles::new());
        let _ = write_the_zinc_draft(&aside);
        let zinc = records_in(&aside).remove("zinc-theme").expect("the other theme's draft");
        let mut item = settings_item(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>);
        item.update(|stored| {
            stored.records.insert("zinc-theme".to_owned(), zinc);
        });
        item.flush().unwrap();
        files.after_read(before, {
            let memory = Arc::clone(&memory);
            // The item is back to the text this window opened.
            move || memory.put_bytes(config, opened)
        });
        let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
        assert_eq!(restored, vec![file], "the file's draft is restored, read {before}");
        let own = file_key(library_session().id().as_str(), &path);
        assert_eq!(records_in(&memory).into_keys().collect::<Vec<_>>(), vec![own], "the discarded draft stays away, read {before}");
    }
}

/// An unrelated draft that another window writes after the first read of this window's move and discards after the
/// second, so that the item is back to the text of the first, does not come back with the move.
#[trial]
fn a_raced_restore_does_not_keep_a_draft_another_window_wrote_and_discarded_meanwhile() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, files, file) = raced_legacy_record(&path);
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let config = Path::new(DIR).join(craft_settings::store::CONFIG_FILE);
    let opened = memory.text(&config).expect("the item");
    files.after_next_read({
        let (memory, files) = (Arc::clone(&memory), Arc::clone(&files));
        move || {
            let _ = write_the_zinc_draft(&memory);
            files.after_next_read(move || memory.put_bytes(config, opened));
        }
    });
    let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    assert_eq!(restored, vec![file], "the file's draft is restored");
    let own = file_key(library_session().id().as_str(), &path);
    assert_eq!(records_in(&memory).into_keys().collect::<Vec<_>>(), vec![own], "the discarded draft stays away");
}

/// A discard leaves the record another window wrote since, also when that window's edits ended at the same draft.
#[trial]
fn a_discard_keeps_an_equal_draft_another_window_wrote_since() {
    let memory = Arc::new(craft_settings::testing::MemoryFiles::new());
    let (_, zinc) = write_the_zinc_draft(&memory);
    let mut late = in_memory(&memory);
    assert_eq!(late.restore(&NoPickFiles::default()).len(), 1, "the draft is restored");
    let mut item = settings_item(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>);
    item.update(|stored| stored.records.get_mut("zinc-theme").expect("the draft").revision += 2);
    item.flush().unwrap();
    late.discard(zinc);
    assert!(records_in(&memory).contains_key("zinc-theme"), "the other window's record is still there");
}

/// The last draft that is discarded while the item is blank stays discarded, though the item's backup still has it.
#[trial]
fn a_draft_discarded_from_a_blank_item_does_not_come_back_from_the_backup() {
    let config = Path::new(DIR).join(craft_settings::store::CONFIG_FILE);
    for blank in ["", " \n"] {
        let memory = Arc::new(craft_settings::testing::MemoryFiles::new());
        let (_, zinc) = write_the_zinc_draft(&memory);
        let mut drafts = in_memory(&memory);
        let restored: Vec<SessionKey> = drafts.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
        assert_eq!(restored, vec![zinc.clone()], "the draft is restored");
        let text = memory.text(&config).expect("the item");
        memory.put_bytes(craft_settings::recovery::backup_path(&config), text);
        memory.put_bytes(&config, blank);
        drafts.discard(zinc);
        assert_eq!(drafts.take_note(), None, "the removal is written: {blank:?}");
        assert_eq!(restored_keys(&memory), Vec::new(), "the draft stays away: {blank:?}");
    }
}

/// When another window removes the newer of a theme file's two records after this window opened the item, the older one
/// under the bare theme id is restored.
#[trial]
fn a_restore_takes_the_bare_record_when_the_newer_one_was_removed_since_the_open() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, _, file) = raced_legacy_record(&path);
    let own = file_key(library_session().id().as_str(), &path);
    let older = records_in(&memory);
    let newer = {
        let aside = Arc::new(craft_settings::testing::MemoryFiles::new());
        let mut sessions = Sessions::default();
        sessions.open(file_session(&path)).edit(panel(110)).unwrap();
        in_memory(&aside).flush(&sessions);
        records_in(&aside).remove(&own).expect("the newer draft")
    };
    let mut item = settings_item(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>);
    item.update(|stored| {
        stored.records.insert(own.clone(), newer);
    });
    item.flush().unwrap();
    let mut late = in_memory(&memory);
    item.update(|stored| stored.records = older.clone());
    item.flush().unwrap();
    let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    assert_eq!(restored, vec![file], "the older draft is restored");
    assert!(records_in(&memory).get(&own) == older.values().next(), "its record is under the file's key");
}

/// A draft another window discarded is not restored because of a damaged record whose key starts with that draft's key.
#[trial]
fn a_discarded_draft_is_not_restored_for_a_damaged_record_of_a_similar_key() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let memory = Arc::new(craft_settings::testing::MemoryFiles::new());
    let mut sessions = Sessions::default();
    sessions.open(file_session(&path)).edit(panel(70)).unwrap();
    in_memory(&memory).flush(&sessions);
    let mut late = in_memory(&memory);
    let neighbor = format!("{}.extra.json", file_key(library_session().id().as_str(), &path));
    let text = format!("schema_version = 1\n[records.{}]\nrevision = \"none\"\n", serde_json::to_string(&neighbor).unwrap());
    memory.put_bytes(Path::new(DIR).join(craft_settings::store::CONFIG_FILE), text);
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the discarded draft stays discarded");
}

/// A damaged item that was moved aside for a change that then failed does not cost the drafts this window knows: its
/// next change writes them back.
#[trial]
fn a_failed_write_over_a_damaged_item_keeps_the_other_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let files = Arc::new(FailingFiles::default());
    let mut drafts = Drafts::in_settings(dir.path(), Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let mut sessions = Sessions::default();
    let library = sessions.open(library_session());
    library.edit(panel(70)).unwrap();
    let library = library.key();
    let file = sessions.open(file_session(&elsewhere.path().join("copy.json")));
    file.edit(panel(90)).unwrap();
    let file = file.key();
    drafts.flush(&sessions);
    assert_eq!(drafts.take_note(), None, "both drafts are written");
    let config = dir.path().join(craft_settings::store::CONFIG_FILE);
    std::fs::write(&config, "records = [[").unwrap();
    files.failing.store(true, Ordering::SeqCst);
    drafts.discard(file);
    files.failing.store(false, Ordering::SeqCst);
    assert!(!config.exists(), "the damaged item was moved aside and nothing was written");
    drafts.flush(&Sessions::default());
    let restored = Drafts::in_settings(dir.path(), Arc::new(DiskFiles)).unwrap().restore(&NoPickFiles::default());
    assert_eq!(restored.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![library], "only the discarded draft is gone");
}

/// A library theme's write moves a theme file's record that an earlier version of the app wrote under the bare theme id
/// after this window opened the item, though no document of this run holds it.
#[trial]
fn a_library_write_moves_a_file_record_written_under_the_bare_id_since_the_open() {
    let elsewhere = tempfile::tempdir().unwrap();
    let memory = Arc::new(craft_settings::testing::MemoryFiles::new());
    let mut drafts = in_memory(&memory);
    let (file, _) = legacy_file_record(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>, &elsewhere.path().join("copy.json"), 90);
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the library theme's draft is written");
    let mut expected = vec![library_session().key(), file];
    expected.sort();
    assert_eq!(restored_keys(&memory), expected, "the file's draft is kept beside it");
}

/// A theme file's record under its own key that does not restore does not hide the older one under the bare theme id.
#[trial]
fn a_file_record_under_the_bare_id_is_restored_beside_a_damaged_one_under_the_file_s_key() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, _, file) = raced_legacy_record(&path);
    let own = file_key(library_session().id().as_str(), &path);
    let mut item = settings_item(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>);
    item.update(|stored| {
        stored.records.insert(own.clone(), SettingsRecord { revision: 1, record: "{}".to_owned() });
    });
    item.flush().unwrap();
    let restored: Vec<SessionKey> = in_memory(&memory).restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    assert_eq!(restored, vec![file], "the older record is restored");
    assert_eq!(records_in(&memory).into_keys().collect::<Vec<_>>(), vec![own], "it is under the file's key");
}

/// An item that is damaged or blank before the restore reads it again says nothing about the records, so the draft is
/// restored as this window read it, also when the item has an older backup.
#[trial]
fn a_restore_keeps_the_draft_when_the_item_is_damaged_before_it() {
    let config = Path::new(DIR).join(craft_settings::store::CONFIG_FILE);
    for (text, backup) in [("records = [[", None), ("records = [[", Some("schema_version = 1\n")), ("", None), ("", Some("schema_version = 1\n"))] {
        let elsewhere = tempfile::tempdir().unwrap();
        let path = elsewhere.path().join("copy.json");
        let (memory, _, file) = raced_legacy_record(&path);
        let id = library_session().id().as_str().to_owned();
        let mut late = in_memory(&memory);
        memory.put_bytes(&config, text);
        if let Some(backup) = backup {
            memory.put_bytes(craft_settings::recovery::backup_path(&config), backup);
        }
        let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
        assert_eq!(restored, vec![file], "the draft is restored: {text:?} {backup:?}");
        assert_eq!(records_in(&memory).into_keys().collect::<Vec<_>>(), vec![file_key(&id, &path)], "the record is under the file's key");
    }
}

/// An item whose records do not decode says nothing about them either: the draft is restored, and its record is written
/// in place of what did not decode.
#[trial]
fn a_restore_keeps_the_draft_when_the_item_s_records_do_not_decode() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, _, file) = raced_legacy_record(&path);
    let id = library_session().id().as_str().to_owned();
    let mut late = in_memory(&memory);
    memory.put_bytes(Path::new(DIR).join(craft_settings::store::CONFIG_FILE), b"schema_version = 1\nrecords = 42\n".to_vec());
    let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    assert_eq!(restored, vec![file], "the draft is restored");
    assert_eq!(records_in(&memory).into_keys().collect::<Vec<_>>(), vec![file_key(&id, &path)], "the record is under the file's key");
}

/// One record that does not decode does not hide another window's change of the others: a draft that window changed is
/// left to it, and the record that does not decode is restored as this window read it.
#[trial]
fn a_restore_checks_the_records_beside_one_that_does_not_decode() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, _, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let (_, other) = write_the_zinc_draft(&memory);
    let mut late = in_memory(&memory);
    drop_the_file_and_write_the_library_draft(&memory, &file)();
    let config = Path::new(DIR).join(craft_settings::store::CONFIG_FILE);
    let text = memory.text(&config).expect("the item");
    let (before, record) = text.split_once("[records.zinc-theme]").expect("the other theme's record is a table");
    let record = record.replacen("record = ", "record = 5 # ", 1);
    memory.put_bytes(config, format!("{before}[records.zinc-theme]{record}"));
    let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    assert_eq!(restored, vec![other], "the dropped draft of the file is not restored, and the other theme's is");
    let library = library_session().key();
    assert!(restored_keys(&memory).contains(&library), "the library draft of the other window is kept");
}

/// When another window drops a theme file's draft after a window's read of the item, and the read of the save that
/// moves the record fails, the window does not restore the dropped draft.
#[trial]
fn a_raced_restore_whose_save_cannot_read_the_item_does_not_restore_the_dropped_draft() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, files, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    files.after_second_read(drop_the_file_and_write_the_library_draft(&memory, &file));
    files.fail_read_after(2);
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the late window does not restore the dropped draft");
    assert_eq!(*files.reads_before_failure.lock().unwrap(), None, "the read failed");
    assert_eq!(restored_keys(&memory), vec![library_session().key()], "only the library theme's record is there");
}

/// A change that is refused because another window changed the records leaves the item's backup as that window's save
/// wrote it.
#[trial]
fn a_refused_move_leaves_the_backup_of_the_item() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, files, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    let backup = craft_settings::recovery::backup_path(&Path::new(DIR).join(craft_settings::store::CONFIG_FILE));
    let (sent, kept) = std::sync::mpsc::channel();
    files.after_second_read({
        let (memory, backup) = (Arc::clone(&memory), backup.clone());
        let other = drop_the_file_and_write_the_library_draft(&memory, &file);
        move || {
            other();
            sent.send(memory.text(&backup)).unwrap();
        }
    });
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the move is refused");
    let kept = kept.recv().expect("the other window ran");
    assert!(kept.is_some(), "the other window's save wrote a backup");
    assert!(memory.text(&backup) == kept, "the backup is the other window's");
}

/// A restored record is written under its file's key though this window read an equal record there that another window
/// has removed since.
#[trial]
fn a_move_writes_the_record_another_window_removed_under_the_file_s_key() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, _, file) = raced_legacy_record(&path);
    let key = file_key(library_session().id().as_str(), &path);
    let mut item = settings_item(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>);
    item.update(|stored| {
        let record = stored.records.values().next().cloned().expect("the file's record");
        stored.records.insert(key.clone(), record);
    });
    item.flush().unwrap();
    let mut late = in_memory(&memory);
    item.update(|stored| {
        stored.records.remove(&key);
    });
    item.flush().unwrap();
    let restored: Vec<SessionKey> = late.restore(&NoPickFiles::default()).iter().map(ThemeSession::key).collect();
    assert_eq!(restored, vec![file], "the record under the bare id is restored");
    assert_eq!(records_in(&memory).into_keys().collect::<Vec<_>>(), vec![key], "the record is under the file's key");
}

/// A library theme's write in a window whose restore could not move a theme file's record from the bare theme id, after
/// an earlier version of the app wrote a newer draft of the file there, moves the newer draft to the file's key.
#[trial]
fn a_library_write_after_a_failed_move_keeps_a_newer_file_draft_under_the_bare_id() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (memory, _, file) = raced_legacy_record(&path);
    let (mut late, mut sessions) = restored_without_the_move(&memory);
    let (_, id) = legacy_file_record(Path::new(DIR), Arc::clone(&memory) as Arc<dyn SettingsFiles>, &path, 110);
    let newer = records_in(&memory).remove(&id).expect("the newer draft is under the bare id");
    sessions.open(library_session()).edit(panel(70)).unwrap();
    assert_eq!(write_on_the_timer(&mut late, &sessions), 1, "the library theme's draft is written");
    assert!(records_in(&memory).get(&file_key(&id, &path)) == Some(&newer), "the newer draft is under the file's key");
    late.discard(file.clone());
    let mut expected = vec![library_session().key(), file];
    expected.sort();
    assert_eq!(restored_keys(&memory), expected, "both drafts are restored, also after a discard in this window");
}

/// When another window drops a theme file's draft after a window's read of the item, and the backup of the save that
/// moves the record fails before the write, the window does not restore the dropped draft.
#[trial]
fn a_raced_restore_whose_backup_fails_does_not_restore_the_draft_another_window_dropped() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, files, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let library = library_session().key();
    let mut late = Drafts::in_settings(DIR, Arc::clone(&files) as Arc<dyn SettingsFiles>).unwrap();
    files.after_second_read(drop_the_file_and_write_the_library_draft(&memory, &file));
    files.fail_backups.store(true, Ordering::SeqCst);
    assert!(late.restore(&NoPickFiles::default()).is_empty(), "the late window does not restore the dropped draft");
    assert_eq!(restored_keys(&memory), vec![library], "only the library theme's record is there");
}

/// Two windows that restored one theme file's draft: a discard in one leaves the newer draft the other wrote.
#[trial]
fn a_discard_keeps_the_newer_draft_another_window_wrote() {
    let elsewhere = tempfile::tempdir().unwrap();
    let (memory, _, file) = raced_legacy_record(&elsewhere.path().join("copy.json"));
    let mut late = in_memory(&memory);
    assert_eq!(late.restore(&NoPickFiles::default()).len(), 1, "the first window restores the draft under the file's key");
    let mut early = in_memory(&memory);
    let mut sessions = Sessions::default();
    for session in early.restore(&NoPickFiles::default()) {
        sessions.open(session);
    }
    sessions.get_mut(file.clone()).unwrap().edit(panel(110)).unwrap();
    early.flush(&sessions);
    assert_eq!(early.take_note(), None, "the newer draft is written");
    let newer = records_in(&memory);
    late.discard(file.clone());
    assert!(records_in(&memory) == newer, "the newer draft is still there");
    early.discard(file);
    assert!(records_in(&memory).is_empty(), "the window that wrote it removes it");
}

/// A flush whose removal of a clean draft's record could not be written keeps the document's hold on the record, so
/// the next flush removes it and the undone edits do not come back.
#[trial]
fn a_flush_removes_the_record_an_earlier_flush_could_not() {
    let memory = Arc::new(craft_settings::testing::MemoryFiles::new());
    let mut drafts = in_memory(&memory);
    let mut sessions = Sessions::default();
    let session = sessions.open(library_session());
    session.edit(panel(70)).unwrap();
    let key = session.key();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the draft is written");
    assert!(sessions.get_mut(key).unwrap().step(craft_behavior::edit_history::Step::Undo), "the edit is undone");
    memory.fail_writes(true);
    drafts.flush(&sessions);
    memory.fail_writes(false);
    assert_eq!(records_in(&memory).len(), 1, "the record could not be removed");
    drafts.flush(&sessions);
    assert!(records_in(&memory).is_empty(), "the next flush removes it");
}

/// A theme file's write leaves the library theme's record under the bare id of the same theme.
#[trial]
fn a_theme_file_s_write_keeps_the_library_record_of_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let mut sessions = Sessions::default();
    sessions.open(library_session()).edit(panel(70)).unwrap();
    let id = sessions.iter().next().unwrap().id().as_str().to_owned();
    let mut drafts = Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the library draft is written");
    drop(drafts);
    let mut sessions = Sessions::default();
    sessions.open(file_session(&path)).edit(panel(90)).unwrap();
    let mut drafts = Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the file's draft is written");
    let mut both = vec![id.clone(), file_key(&id, &path)];
    both.sort();
    assert_eq!(settings_keys(dir.path()), both, "the library theme's record stays");
}

/// Two spellings of one theme file's path that name the same file to the session key give one settings key.
#[trial]
fn a_settings_draft_key_is_the_same_for_two_spellings_of_a_path() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let plain = elsewhere.path().join("copy.json");
    let dotted = elsewhere.path().join(".").join("copy.json");
    assert_eq!(SessionKey::File(Arc::from(plain.as_path())), SessionKey::File(Arc::from(dotted.as_path())), "one document");
    let mut sessions = Sessions::default();
    let session = sessions.open(file_session(&dotted));
    session.edit(panel(90)).unwrap();
    let id = session.id().as_str().to_owned();
    let mut drafts = Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the file's draft is written");
    assert_eq!(settings_keys(dir.path()), vec![file_key(&id, &plain)], "the key is the plain spelling");
}

/// When the move of a theme file's record from the bare theme id cannot be written as the record is restored, the
/// library theme's next write under the bare id moves the file's record to the file's key in the same write, so the
/// next run restores both.
#[trial]
fn a_library_draft_moves_a_file_record_its_restore_could_not_move() {
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let dir = Path::new("drafts");
    let memory = Arc::new(craft_settings::testing::MemoryFiles::new());
    let files = || -> Arc<dyn SettingsFiles> { Arc::clone(&memory) as Arc<dyn SettingsFiles> };
    let (file, id) = legacy_file_record(dir, files(), &path, 90);
    let file_draft = {
        let mut restored = Drafts::in_settings(dir, files()).unwrap().restore(&NoPickFiles::default());
        (***restored.remove(0).draft()).clone()
    };
    // Put the record back under the bare id, since the restore above moved it.
    let mut item = settings_item(dir, files());
    item.update(|stored| {
        let record = stored.records.remove(&file_key(&id, &path)).expect("the restore moved the record");
        stored.records.insert(id.clone(), record);
    });
    item.flush().unwrap();
    drop(item);
    let mut drafts = Drafts::in_settings(dir, files()).unwrap();
    let mut sessions = Sessions::default();
    memory.fail_writes(true);
    for session in drafts.restore(&NoPickFiles::default()) {
        sessions.open(session);
    }
    memory.fail_writes(false);
    let library = sessions.open(library_session());
    library.edit(panel(70)).unwrap();
    let (library, library_draft) = (library.key(), (***library.draft()).clone());
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "only the library theme's draft is written");
    drop(drafts);
    let restored = Drafts::in_settings(dir, files()).unwrap().restore(&NoPickFiles::default());
    let mut found: Vec<(SessionKey, craft_theme::ThemeDef)> = restored.iter().map(|session| (session.key(), (***session.draft()).clone())).collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut expected = vec![(library, library_draft), (file, file_draft)];
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(found == expected, "each document's own draft comes back: {:?}", found.iter().map(|(key, _)| key).collect::<Vec<_>>());
}

/// A theme file's record under the bare theme id beside a newer record of the same file under the file's key is
/// dropped as its duplicate: the next run restores the newer draft, and the item keeps only the file's key.
#[trial]
fn a_file_record_under_its_own_key_wins_over_one_under_the_bare_id() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("copy.json");
    let (key, id) = legacy_file_record(dir.path(), Arc::new(craft_settings::DiskFiles), &path, 90);
    let mut sessions = Sessions::default();
    let session = sessions.open(file_session(&path));
    session.edit(panel(110)).unwrap();
    let newer = (***session.draft()).clone();
    let legacy = settings_item(dir.path(), Arc::new(craft_settings::DiskFiles)).get().records.get(&id).cloned().expect("the older record");
    // The newer draft goes under the file's key, then the older record goes back under the bare id beside it, as an
    // earlier version writing in between would leave them.
    let mut drafts = Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    assert_eq!(write_on_the_timer(&mut drafts, &sessions), 1, "the newer draft is written");
    drop(drafts);
    let mut item = settings_item(dir.path(), Arc::new(craft_settings::DiskFiles));
    item.update(|stored| {
        stored.records.insert(id.clone(), legacy);
    });
    item.flush().unwrap();
    drop(item);
    let file_key = file_key(&id, &path);
    let mut both = vec![id.clone(), file_key.clone()];
    both.sort();
    assert_eq!(settings_keys(dir.path()), both, "both forms hold a record of the file");
    let restored = Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap().restore(&NoPickFiles::default());
    assert_eq!(restored.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![key], "one session, the file's");
    assert!(***restored[0].draft() == newer, "the newer draft comes back");
    assert_eq!(settings_keys(dir.path()), vec![file_key], "the older record is gone");
}

/// The key of a theme file's record keeps every character of the file's path: spaces, letters outside ASCII and the
/// folder separators.
#[trial]
fn a_settings_draft_key_keeps_the_characters_of_the_file_s_path() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("my themes").join("thème ünï 主题").join("copy of theme.json");
    let open = || Drafts::in_settings(dir.path(), Arc::new(craft_settings::DiskFiles)).unwrap();
    let mut sessions = Sessions::default();
    let session = sessions.open(file_session(&path));
    session.edit(panel(90)).unwrap();
    let (key, id) = (session.key(), session.id().as_str().to_owned());
    assert_eq!(write_on_the_timer(&mut open(), &sessions), 1, "the file's draft is written");
    assert!(path.to_str().is_some(), "the trial's path is Unicode");
    assert_eq!(settings_keys(dir.path()), vec![file_key(&id, &path)], "the key holds the whole path");
    let restored = open().restore(&NoPickFiles::default());
    assert_eq!(restored.iter().map(ThemeSession::key).collect::<Vec<_>>(), vec![key], "the record is restored as the file at that path");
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
