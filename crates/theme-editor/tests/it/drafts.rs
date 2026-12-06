//! Draft records: written on the timer, read back by the next run with the source, stamp, base and draft they held.

use crate::fixtures::library_session;
use craft_host::{ManualJobs, NoPickFiles};
use craft_theme::edit::{Edit, PinSlot};
use craft_theme::{ColorToken, Mode, Rgba};
use craft_theme_editor::drafts::{Drafts, INTERVAL};
use craft_theme_editor::{SessionEdit, Sessions};
use craft_ui::testing::trial;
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
