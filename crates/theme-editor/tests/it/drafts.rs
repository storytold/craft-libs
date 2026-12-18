//! Draft records: written on the timer, read back by the next run with the source, stamp, base and draft they held.

use crate::fixtures::library_session;
use craft_host::{ManualJobs, NoPickFiles};
use craft_theme::edit::{Edit, PinSlot};
use craft_theme::{ColorToken, Mode, Rgba};
use craft_theme_editor::drafts::testing::{Probe, ProbeEvent};
use craft_theme_editor::drafts::{Drafts, INTERVAL};
use craft_theme_editor::{SessionEdit, SessionKey, Sessions, ThemeSession};
use craft_ui::testing::trial;
use std::sync::Arc;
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
