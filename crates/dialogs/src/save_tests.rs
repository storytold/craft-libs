//! `craft_dialogs::save`, with a scripted `Files` and a `FileWatch` that takes digests and compares on threads (no `Wake`).

use craft_ui::testing::trial;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use craft_host::{FileError, FileFilter, Files, PickId, PickRequest, Picked, WriteIntent};
use craft_platform::watch::FileWatch;

use crate::save::{Compare, SaveDocument, SaveFlow, SaveStep, SaveTarget, save_dialog_folder};

/// Records every request; the test answers tickets by hand.
#[derive(Default)]
struct ScriptedFiles {
    requests: Mutex<Vec<(PickId, PickRequest)>>,
    answers: Mutex<HashMap<PickId, Picked>>,
}

impl ScriptedFiles {
    fn answer(&self, id: PickId, picked: Picked) {
        self.answers.lock().unwrap().insert(id, picked);
    }

    fn last_ticket(&self) -> PickId {
        self.requests.lock().unwrap().last().unwrap().0
    }

    fn last_request(&self) -> PickRequest {
        self.requests.lock().unwrap().last().unwrap().1.clone()
    }
}

impl Files for ScriptedFiles {
    fn pick(&self, request: PickRequest) -> PickId {
        let mut requests = self.requests.lock().unwrap();
        let id = PickId(requests.len() as u64 + 1);
        requests.push((id, request));
        id
    }

    fn take_answer(&self, id: PickId) -> Option<Picked> {
        self.answers.lock().unwrap().remove(&id)
    }

    fn forget(&self, id: PickId) {
        self.answers.lock().unwrap().remove(&id);
    }

    fn pending_pick(&self) -> Option<craft_host::PendingPick> {
        None
    }

    fn read(&self, _path: &Path) -> Result<Vec<u8>, FileError> {
        Err(FileError::Unsupported)
    }

    fn write(&self, _path: &Path, _bytes: &[u8], _intent: WriteIntent) -> Result<bool, FileError> {
        Err(FileError::Unsupported)
    }

    fn save(&self, request: PickRequest, _bytes: Vec<u8>) -> PickId {
        self.pick(request)
    }

    fn can_pick(&self) -> bool {
        true
    }

    fn browser_saves(&self) -> bool {
        false
    }

    fn last_folder(&self, _purpose: &str) -> Option<PathBuf> {
        None
    }
}

fn document(path: Option<&Path>, name: &str) -> SaveDocument<u32> {
    SaveDocument {
        key: 7,
        name: name.into(),
        path: path.map(Path::to_path_buf),
        extension: "pdf".into(),
        filters: vec![FileFilter::new("PDF", &["pdf"])],
        purpose: "document".into(),
        saved: None,
        directory: None,
    }
}

fn watch() -> FileWatch<u32> {
    FileWatch::new(craft_host::Wake::none())
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("craft-save-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// After another writer changed the document's own file, Save asks; Replace writes, Save As opens
// the picker, Cancel cancels; a file the app wrote itself (written) never asks.
#[trial]
fn a_file_changed_on_disk_is_asked_about_once() {
    let dir = scratch("changed");
    let file = dir.join("a.pdf");
    std::fs::write(&file, b"one").unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    watch.known_now(7, &file);
    std::fs::write(&file, b"another app wrote more").unwrap();
    let ask = SaveStep::AskChangedOnDisk { key: 7, path: file.clone() };

    assert_eq!(flow.start(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::InPlace), ask);
    assert!(flow.is_busy());
    assert_eq!(flow.replace(), SaveStep::Write { key: 7, path: file.clone(), target: SaveTarget::InPlace, file_type: None });
    flow.written(&mut watch, 7, &file);
    assert_eq!(
        flow.start(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::InPlace),
        SaveStep::Write { key: 7, path: file.clone(), target: SaveTarget::InPlace, file_type: None },
        "the app's own write is no change on disk"
    );
    flow.failed(&7);

    std::fs::write(&file, b"changed again, longer").unwrap();
    assert_eq!(flow.start(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::InPlace), ask);
    assert_eq!(flow.save_elsewhere(&files), SaveStep::Picking);
    let request = files.last_request();
    assert_eq!(request.directory.as_deref(), Some(dir.as_path()));
    let elsewhere = dir.join("b.pdf");
    files.answer(files.last_ticket(), Picked::Saved { path: elsewhere.clone(), file_type: Some(0) });
    assert_eq!(flow.take_pick(&files, &watch), Some(SaveStep::Write { key: 7, path: elsewhere, target: SaveTarget::As, file_type: Some(0) }));
    flow.failed(&7);

    assert_eq!(flow.start(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::InPlace), ask);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    assert!(!flow.is_busy());

    let mut named = document(None, "C");
    named.directory = Some(dir.join("exports"));
    assert_eq!(flow.start(&files, &watch, named, SaveTarget::As), SaveStep::Picking);
    assert_eq!(files.last_request().directory, Some(dir.join("exports")), "the document's directory starts the picker");
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    std::fs::remove_dir_all(dir).ok();
}

/// Puts `bytes` at `path` as a new file (a new inode), as a cloud-sync client does.
#[cfg(unix)]
fn replace(path: &Path, bytes: &[u8]) {
    let temp = path.with_extension("new");
    std::fs::write(&temp, bytes).unwrap();
    std::fs::rename(&temp, path).unwrap();
}

/// The step after `step`: the comparison's answer when the flow is still comparing.
#[cfg(unix)]
fn after_check(flow: &mut SaveFlow<u32>, step: SaveStep<u32>) -> SaveStep<u32> {
    match step {
        SaveStep::Picking => flow.wait_check().expect("a comparison was running"),
        step => step,
    }
}

// The same bytes put back as a new file (a cloud-sync client) save without asking, whether the
// app holds the bytes it saved or the watcher's digest stands in for them; other bytes of the
// same length still ask.
#[cfg(unix)]
#[trial]
fn the_same_bytes_as_a_new_file_save_without_asking() {
    let dir = scratch("same-bytes");
    let file = dir.join("a.pdf");
    std::fs::write(&file, b"saved").unwrap();
    let write = SaveStep::Write { key: 7, path: file.clone(), target: SaveTarget::InPlace, file_type: None };
    let ask = SaveStep::AskChangedOnDisk { key: 7, path: file.clone() };

    // The watcher's digest, taken and compared on the caller's thread.
    let (files, mut inline, mut flow) = (ScriptedFiles::default(), FileWatch::new(craft_host::Wake::none()).inline(), SaveFlow::new());
    inline.known_now(7, &file);
    replace(&file, b"saved");
    assert_eq!(flow.start(&files, &inline, document(Some(&file), "a.pdf"), SaveTarget::InPlace), write);
    flow.failed(&7);
    replace(&file, b"other");
    assert_eq!(flow.start(&files, &inline, document(Some(&file), "a.pdf"), SaveTarget::InPlace), ask);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));

    // The app's bytes, compared on a thread.
    let mut watch = watch();
    let mut saved = document(Some(&file), "a.pdf");
    saved.saved = Some(std::sync::Arc::new(b"other".to_vec()));
    watch.known_now(7, &file);
    replace(&file, b"other");
    let step = flow.start(&files, &watch, saved.clone(), SaveTarget::InPlace);
    assert_eq!(after_check(&mut flow, step), write);
    flow.written(&mut watch, 7, &file);
    replace(&file, b"third");
    let step = flow.start(&files, &watch, saved, SaveTarget::InPlace);
    assert_eq!(after_check(&mut flow, step), ask);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    assert!(flow.wait_check().is_none(), "nothing is being compared");

    // Waiting while the picker is open leaves the picker's save in place.
    assert_eq!(flow.start(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::As), SaveStep::Picking);
    assert!(flow.wait_check().is_none());
    assert!(flow.is_busy(), "the pick is still pending");
    let elsewhere = dir.join("b.pdf");
    files.answer(files.last_ticket(), Picked::Saved { path: elsewhere.clone(), file_type: None });
    assert_eq!(flow.take_pick(&files, &watch), Some(SaveStep::Write { key: 7, path: elsewhere, target: SaveTarget::As, file_type: None }));
    std::fs::remove_dir_all(dir).ok();
}

// A save that may not read its file compares stamps only: an empty file that became one zero byte asks, though
// the bytes the app passed (`[0]`) match it, and so does the document's own file picked after Save As.
#[trial]
fn a_stamp_only_save_asks_about_any_change_without_reading() {
    let dir = scratch("stamp-only");
    let file = dir.join("a.pdf");
    std::fs::write(&file, b"").unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), FileWatch::new(craft_host::Wake::none()).inline(), SaveFlow::new());
    watch.known_now(7, &file);
    let mut unread = document(Some(&file), "a.pdf");
    unread.saved = Some(std::sync::Arc::new(vec![0]));
    let write = SaveStep::Write { key: 7, path: file.clone(), target: SaveTarget::InPlace, file_type: None };
    let ask = SaveStep::AskChangedOnDisk { key: 7, path: file.clone() };

    assert_eq!(flow.start_comparing(&files, &watch, unread.clone(), SaveTarget::InPlace, Compare::StampOnly), write, "an unchanged stamp writes");
    flow.failed(&7);
    std::fs::write(&file, [0u8]).unwrap();
    assert_eq!(flow.start(&files, &watch, unread.clone(), SaveTarget::InPlace), write, "comparing bytes finds the same byte");
    flow.failed(&7);
    assert_eq!(flow.start_comparing(&files, &watch, unread.clone(), SaveTarget::InPlace, Compare::StampOnly), ask);
    assert_eq!(flow.save_elsewhere(&files), SaveStep::Picking);
    files.answer(files.last_ticket(), Picked::Saved { path: file.clone(), file_type: None });
    assert_eq!(flow.take_pick(&files, &watch), Some(ask.clone()), "the own file picked after Save As asks too");
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));

    // The write it finishes records the stamp alone: no digest is read, so the same bytes put
    // back as a new file are a change even to a save that compares bytes.
    assert_eq!(flow.start_comparing(&files, &watch, unread.clone(), SaveTarget::InPlace, Compare::StampOnly), ask);
    assert!(matches!(flow.replace(), SaveStep::Write { .. }));
    flow.written(&mut watch, 7, &file);
    assert_eq!(flow.start_comparing(&files, &watch, unread, SaveTarget::InPlace, Compare::StampOnly), write, "the write is no change");
    flow.failed(&7);
    #[cfg(unix)]
    {
        replace(&file, &[0]);
        assert_eq!(flow.start(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::InPlace), ask, "no digest was taken");
        assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    }

    // A write that finishes after its save was canceled still records only the stamp.
    let late = dir.join("b.pdf");
    std::fs::write(&late, [0u8]).unwrap();
    assert_eq!(flow.start_comparing(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::As, Compare::StampOnly), SaveStep::Picking);
    files.answer(files.last_ticket(), Picked::Saved { path: late.clone(), file_type: None });
    assert_eq!(flow.take_pick(&files, &watch), Some(SaveStep::Write { key: 7, path: late.clone(), target: SaveTarget::As, file_type: None }));
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    flow.written(&mut watch, 7, &late);
    #[cfg(unix)]
    {
        replace(&late, &[0]);
        assert_eq!(
            flow.start(&files, &watch, document(Some(&late), "b.pdf"), SaveTarget::InPlace),
            SaveStep::AskChangedOnDisk { key: 7, path: late.clone() },
            "no digest was taken after cancellation"
        );
        assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    }

    // A canceled Copy keeps the document's recorded file when the write finishes.
    let copy = dir.join("copy.pdf");
    std::fs::write(&copy, [0u8]).unwrap();
    assert_eq!(flow.start_comparing(&files, &watch, document(Some(&late), "b.pdf"), SaveTarget::Copy, Compare::StampOnly), SaveStep::Picking);
    files.answer(files.last_ticket(), Picked::Saved { path: copy.clone(), file_type: None });
    assert_eq!(flow.take_pick(&files, &watch), Some(SaveStep::Write { key: 7, path: copy.clone(), target: SaveTarget::Copy, file_type: None }));
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    flow.written(&mut watch, 7, &copy);
    #[cfg(unix)]
    {
        replace(&late, &[0]);
        assert!(watch.check_disk(&7, &late, None).wait(), "no digest was taken and Copy kept the recorded file");
    }
    std::fs::write(&late, b"changed").unwrap();
    assert!(watch.check_stamp(&7, &late).wait(), "the canceled Copy did not become the document's recorded file");
    std::fs::remove_dir_all(dir).ok();
}

// Tc-9 (4): Save As onto the document's own file writes the file type the panel picked, straight away or after the
// changed-on-disk question's Replace: the own-file path dropped the pick, so the document saved in its old type.
#[trial]
fn save_as_onto_the_own_file_keeps_the_picked_type() {
    let dir = scratch("own-type");
    let file = dir.join("a.pdf");
    std::fs::write(&file, b"one").unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    watch.known_now(7, &file);
    let write = SaveStep::Write { key: 7, path: file.clone(), target: SaveTarget::As, file_type: Some(1) };
    for changed in [false, true] {
        if changed {
            std::fs::write(&file, b"another app wrote more").unwrap();
        }
        assert_eq!(flow.start(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::As), SaveStep::Picking);
        files.answer(files.last_ticket(), Picked::Saved { path: file.clone(), file_type: Some(1) });
        let step = flow.take_pick(&files, &watch);
        if changed {
            assert_eq!(step, Some(SaveStep::AskChangedOnDisk { key: 7, path: file.clone() }), "a changed file asks first");
            assert_eq!(flow.replace(), write, "Replace writes the picked type");
        } else {
            assert_eq!(step, Some(write.clone()), "the own file writes the picked type");
        }
        flow.written(&mut watch, 7, &file);
    }
    std::fs::remove_dir_all(dir).ok();
}

// A write that finishes for another document (its save was cancelled) leaves a newer save alone.
#[trial]
fn a_late_write_does_not_free_another_save() {
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    assert_eq!(
        flow.start(&files, &watch, document(Some(Path::new("/x/a.pdf")), "a.pdf"), SaveTarget::InPlace),
        SaveStep::Write { key: 7, path: PathBuf::from("/x/a.pdf"), target: SaveTarget::InPlace, file_type: None }
    );
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    let mut other = document(None, "B");
    other.key = 8;
    assert_eq!(flow.start(&files, &watch, other, SaveTarget::As), SaveStep::Picking);
    let ticket = files.last_ticket();

    flow.written(&mut watch, 7, Path::new("/x/a.pdf"));
    assert!(flow.is_busy(), "the pick of the other document is still open");
    files.answer(ticket, Picked::Saved { path: PathBuf::from("/x/b.pdf"), file_type: None });
    assert_eq!(
        flow.take_pick(&files, &watch),
        Some(SaveStep::Write { key: 8, path: PathBuf::from("/x/b.pdf"), target: SaveTarget::As, file_type: None })
    );
    flow.written(&mut watch, 8, Path::new("/x/b.pdf"));
    assert!(!flow.is_busy());
}

// An email attachment's temporary copy (Outlook's cache, Apple Mail's downloads) is no place to
// keep work: Save asks where, as for a new document, and the picker does not start in that folder.
// The paths need not exist: the mail check comes before any look at the disk.
#[trial]
fn mail_attachment_copies_always_ask_where_to_save() {
    let (files, watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    for copy in [
        r"C:\Users\me\AppData\Local\Microsoft\Windows\INetCache\Content.Outlook\AB12CD34\Quote.pdf",
        "/Users/me/Library/Containers/com.apple.mail/Data/Library/Mail Downloads/6F1C2A9E/booking.pdf",
    ] {
        assert_eq!(flow.start(&files, &watch, document(Some(Path::new(copy)), "Quote.pdf"), SaveTarget::InPlace), SaveStep::Picking, "{copy}");
        assert_eq!(files.last_request().directory, None, "{copy}");
        assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    }
    let ordinary = Path::new("/home/me/Documents/Quote.pdf");
    assert_eq!(
        flow.start(&files, &watch, document(Some(ordinary), "Quote.pdf"), SaveTarget::InPlace),
        SaveStep::Write { key: 7, path: ordinary.to_path_buf(), target: SaveTarget::InPlace, file_type: None }
    );
}

// Save As starts in the folder of the document's own file; a new document, a bare name, the root
// and a mail attachment's copy give the picker no folder.
#[trial]
fn the_save_picker_opens_in_the_documents_own_folder() {
    let (files, watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let mut folder_of = |path: Option<&str>| {
        assert_eq!(flow.start(&files, &watch, document(path.map(Path::new), "f.pdf"), SaveTarget::As), SaveStep::Picking);
        let folder = files.last_request().directory;
        flow.cancel(&files);
        assert_eq!(folder, save_dialog_folder(path.map(Path::new)), "the picker starts where save_dialog_folder says");
        folder
    };
    assert_eq!(folder_of(Some("/home/a/plans/f.pdf")), Some(PathBuf::from("/home/a/plans")));
    assert_eq!(folder_of(None), None);
    assert_eq!(folder_of(Some("f.pdf")), None);
    assert_eq!(folder_of(Some("/")), None);
    assert_eq!(folder_of(Some(r"C:\Users\a\AppData\Local\Microsoft\Windows\INetCache\Content.Outlook\AB12\f.pdf")), None);
    assert_eq!(folder_of(Some("/Users/a/Library/Containers/com.apple.mail/Data/Library/Mail Downloads/UUID/f.pdf")), None);
    // Network shares follow the Windows rules for `Path::parent`, which only apply on Windows.
    #[cfg(windows)]
    {
        assert_eq!(folder_of(Some(r"\\server\share\plans\f.pdf")), Some(PathBuf::from(r"\\server\share\plans")));
        assert_eq!(folder_of(Some(r"\\server\share\")), None);
    }
}
