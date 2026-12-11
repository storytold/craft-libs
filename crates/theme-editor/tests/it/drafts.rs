//! Draft records: written on the timer, read back by the next run with the source, stamp, base and draft they held.

use crate::fixtures::library_session;
use craft_host::{ManualJobs, NoPickFiles};
use craft_theme::edit::{Edit, PinSlot};
use craft_theme::{ColorToken, Mode, Rgba};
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
