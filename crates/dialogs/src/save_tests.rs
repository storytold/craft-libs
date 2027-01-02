//! `craft_dialogs::save`, with a scripted `Files` and a `FileWatch` that takes digests and compares on threads (no `Wake`).

use craft_ui::testing::trial;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use craft_host::{FileError, FileFilter, Files, PickId, PickRequest, Picked, WriteIntent};
use craft_platform::temp::TempDir;
use craft_platform::watch::{FileStamp, FileWatch};

use crate::save::{Compare, SaveDocument, SaveFlow, SaveStep, SaveTarget, WriteId, save_dialog_folder};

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

// The save panel can name the document's own file by another path: through the parent of a subfolder, a linked folder or
// a link to the file. An unchanged file is written at once, and one that another app changed asks first, whether the
// save compares bytes or stamps. Each step carries the picked path, and the version written there is no later change.
#[trial]
fn the_own_file_picked_by_another_path_is_asked_about() {
    let dir = TempDir::new("craft-save-other-path").unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(home.join("sub")).unwrap();
    let file = home.join("a.pdf");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "the links are made on Unix"))]
    let mut picks = vec![home.join("sub").join("..").join("a.pdf")];
    #[cfg(unix)]
    {
        let (folder, link) = (dir.path().join("linked"), dir.path().join("link.pdf"));
        std::os::unix::fs::symlink(&home, &folder).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        picks.extend([folder.join("a.pdf"), link]);
    }
    // macOS shows the folders of its data volume at two places, and each resolves to itself.
    #[cfg(target_os = "macos")]
    {
        let resolved = std::fs::canonicalize(&home).unwrap();
        let on_volume = Path::new("/System/Volumes/Data").join(resolved.strip_prefix("/").unwrap());
        picks.extend(on_volume.exists().then(|| on_volume.join("a.pdf")));
    }
    for picked in picks {
        for (target, compare) in [(SaveTarget::As, Compare::Bytes), (SaveTarget::As, Compare::StampOnly), (SaveTarget::Copy, Compare::Bytes)] {
            let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
            std::fs::write(&file, b"one").unwrap();
            watch.known_now(7, &file);
            let case = format!("{} {target:?} {compare:?}", picked.display());
            let write = SaveStep::Write { key: 7, path: picked.clone(), target, file_type: Some(1) };
            let pick = |flow: &mut SaveFlow<u32>, watch: &FileWatch<u32>| {
                assert_eq!(flow.start_comparing(&files, watch, document(Some(&file), "a.pdf"), target, compare), SaveStep::Picking, "{case}");
                files.answer(files.last_ticket(), Picked::Saved { path: picked.clone(), file_type: Some(1) });
                flow.take_pick(&files, watch)
            };
            let ask = SaveStep::AskChangedOnDisk { key: 7, path: picked.clone() };
            assert_eq!(pick(&mut flow, &watch), Some(write.clone()), "unchanged: {case}");
            flow.failed(&7);

            // The same bytes as a new file are a change only to a save that compares stamps.
            #[cfg(unix)]
            {
                assert!(watch.wait_for_digest(&7), "{case}");
                replace(&file, b"one");
                let mut step = pick(&mut flow, &watch);
                if compare == Compare::StampOnly {
                    assert_eq!(step, Some(ask.clone()), "the same bytes: {case}");
                    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
                } else {
                    // The comparison runs on a thread and may have finished within the pick.
                    if step == Some(SaveStep::Picking) {
                        step = flow.wait_check();
                    }
                    assert_eq!(step, Some(write.clone()), "the same bytes: {case}");
                    flow.failed(&7);
                }
            }

            std::fs::write(&file, b"another app wrote more").unwrap();
            assert_eq!(pick(&mut flow, &watch), Some(ask), "changed: {case}");
            assert_eq!(flow.replace(), write, "{case}");
            flow.written(&mut watch, 7, &picked);
            if target == SaveTarget::As {
                let saved = flow.start_comparing(&files, &watch, document(Some(&picked), "a.pdf"), SaveTarget::InPlace, compare);
                assert!(matches!(saved, SaveStep::Write { .. }), "the version written is the one recorded: {case}");
            }
        }
    }
}

// A picked file that only looks like the document's own is written without the question, also after another app changed
// the own file: the same name in another folder, a hard link of the file, and a new name after the own file was deleted.
#[trial]
fn another_file_than_the_own_one_is_written_at_once() {
    let dir = TempDir::new("craft-save-other-file").unwrap();
    let (home, elsewhere) = (dir.path().join("home"), dir.path().join("elsewhere"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let file = home.join("a.pdf");
    std::fs::write(&file, b"one").unwrap();
    std::fs::write(elsewhere.join("a.pdf"), b"another document").unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    watch.known_now(7, &file);
    std::fs::write(&file, b"another app wrote more").unwrap();
    let mut written_at_once = |picked: PathBuf| {
        assert_eq!(flow.start(&files, &watch, document(Some(&file), "a.pdf"), SaveTarget::As), SaveStep::Picking);
        files.answer(files.last_ticket(), Picked::Saved { path: picked.clone(), file_type: None });
        let write = SaveStep::Write { key: 7, path: picked, target: SaveTarget::As, file_type: None };
        assert_eq!(flow.take_pick(&files, &watch), Some(write));
        flow.failed(&7);
    };
    written_at_once(elsewhere.join("a.pdf"));
    #[cfg(unix)]
    {
        let links = dir.path().join("links");
        std::fs::create_dir(&links).unwrap();
        for hard in [home.join("hard.pdf"), links.join("a.pdf")] {
            std::fs::hard_link(&file, &hard).unwrap();
            written_at_once(hard);
        }
    }
    std::fs::remove_file(&file).unwrap();
    written_at_once(elsewhere.join("new.pdf"));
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

/// Starts a Save As of a new document with key `key` that picks `path`, up to its write step, and gives the write's id.
fn save_as_write(files: &ScriptedFiles, watch: &FileWatch<u32>, flow: &mut SaveFlow<u32>, key: u32, path: &Path, compare: Compare) -> WriteId {
    save_write(files, watch, flow, key, path, SaveTarget::As, compare)
}

/// [`save_as_write`] with `target`.
fn save_write(
    files: &ScriptedFiles,
    watch: &FileWatch<u32>,
    flow: &mut SaveFlow<u32>,
    key: u32,
    path: &Path,
    target: SaveTarget,
    compare: Compare,
) -> WriteId {
    let mut new = document(None, "New");
    new.key = key;
    assert_eq!(flow.start_comparing(files, watch, new, target, compare), SaveStep::Picking);
    files.answer(files.last_ticket(), Picked::Saved { path: path.to_path_buf(), file_type: None });
    assert_eq!(flow.take_pick(files, watch), Some(SaveStep::Write { key, path: path.to_path_buf(), target, file_type: None }));
    flow.running_write().expect("the write runs")
}

// Two writes canceled before either finishes each keep their own comparison: the first, from a save that may not
// read its file, records the stamp alone when it finishes after the second was canceled.
#[trial]
fn canceled_writes_each_keep_their_comparison() {
    let dir = scratch("canceled-each");
    let (a, b) = (dir.join("a.pdf"), dir.join("b.pdf"));
    std::fs::write(&a, [0u8]).unwrap();
    std::fs::write(&b, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    save_as_write(&files, &watch, &mut flow, 8, &b, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 8 }));
    flow.written(&mut watch, 7, &a);
    assert!(!watch.wait_for_digest(&7), "the first canceled write took no digest");
    flow.written(&mut watch, 8, &b);
    assert!(watch.wait_for_digest(&8), "the second canceled write took a digest");
    std::fs::remove_dir_all(dir).ok();
}

// A canceled write's completion matches that write, not a newer write of the same document: the canceled write
// from a save that may not read its file records the stamp alone, and the newer write keeps the flow busy.
#[trial]
fn a_canceled_write_finishing_beside_a_newer_one_keeps_its_comparison() {
    let dir = scratch("canceled-newer");
    let (a, b) = (dir.join("a.pdf"), dir.join("b.pdf"));
    std::fs::write(&a, [0u8]).unwrap();
    std::fs::write(&b, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    save_as_write(&files, &watch, &mut flow, 7, &b, Compare::Bytes);
    flow.written(&mut watch, 7, &a);
    assert!(flow.is_busy(), "the newer write still runs");
    assert!(!watch.wait_for_digest(&7), "the canceled write took no digest");
    flow.written(&mut watch, 7, &b);
    assert!(!flow.is_busy(), "the newer write freed the flow");
    assert!(watch.wait_for_digest(&7), "the newer write took a digest");
    std::fs::remove_dir_all(dir).ok();
}

// A retry to the same file frees the flow and uses a canceled write's stamp-only comparison once.
// The next save compares bytes.
#[trial]
fn a_retry_to_the_same_file_after_a_cancel_frees_the_flow() {
    let dir = scratch("retry-same");
    let a = dir.join("a.pdf");
    std::fs::write(&a, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    flow.written(&mut watch, 7, &a);
    assert!(!flow.is_busy(), "the retry's write freed the flow");
    assert!(!watch.wait_for_digest(&7), "a write to the file may not read it, so no digest was taken");
    save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    flow.written_comparing(&mut watch, 7, &a, Compare::Bytes);
    assert!(!flow.is_busy(), "the next save freed the flow");
    assert!(watch.wait_for_digest(&7), "the canceled comparison expired after the retry");
    std::fs::remove_dir_all(dir).ok();
}

// An app can abandon a canceled write that never started while a retry runs. The retry compares bytes.
#[trial]
fn an_abandoned_write_does_not_change_the_retry_comparison() {
    let dir = scratch("abandoned-retry");
    let a = dir.join("a.pdf");
    std::fs::write(&a, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let abandoned = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    assert!(!flow.is_busy(), "the canceled save freed the flow");
    save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    flow.abandoned(abandoned);
    flow.abandoned(abandoned);
    assert!(flow.is_busy(), "abandoning the canceled write left the retry running");
    assert!(!watch.wait_for_digest(&7), "abandoning a write left the watcher unchanged");
    flow.written(&mut watch, 7, &a);
    assert!(!flow.is_busy(), "the retry's write freed the flow");
    assert!(watch.wait_for_digest(&7), "the abandoned write did not suppress the retry's digest");
    std::fs::remove_dir_all(dir).ok();
}

// A successful running write reported by id removes canceled writes of the same document to other paths.
// A later legacy completion at a canceled path compares bytes.
#[trial]
fn a_running_write_id_expires_canceled_writes_of_the_document() {
    let dir = scratch("id-expires-canceled");
    let (a, b) = (dir.join("a.pdf"), dir.join("b.pdf"));
    std::fs::write(&a, [0u8]).unwrap();
    std::fs::write(&b, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    let newer = save_as_write(&files, &watch, &mut flow, 7, &b, Compare::StampOnly);
    flow.written_id(&mut watch, newer, 7, &b, Compare::Bytes);
    assert!(!flow.is_busy(), "the newer write freed the flow");
    assert!(!watch.wait_for_digest(&7), "the newer write used its stamp-only comparison");
    save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    flow.written(&mut watch, 7, &a);
    assert!(!flow.is_busy(), "the later write freed the flow");
    assert!(watch.wait_for_digest(&7), "the canceled comparison expired after the id completion");
    std::fs::remove_dir_all(dir).ok();
}

// A result reported with the write's id applies to that write alone, even beside another write of the same
// document to the same file: a canceled stamp-only write leaves the newer write running and takes no digest, and
// the newer write then frees the flow and compares bytes.
#[trial]
fn a_write_id_matches_the_result_to_its_write_on_the_same_file() {
    let dir = scratch("id-same");
    let a = dir.join("a.pdf");
    std::fs::write(&a, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let canceled = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    assert_eq!(flow.running_write(), None, "a canceled write is not running");
    let newer = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    assert_ne!(canceled, newer);
    flow.written_id(&mut watch, canceled, 7, &a, Compare::Bytes);
    assert!(flow.is_busy(), "the newer write still runs");
    assert!(!watch.wait_for_digest(&7), "the canceled write took no digest");
    flow.written_id(&mut watch, newer, 7, &a, Compare::Bytes);
    assert!(!flow.is_busy(), "the newer write freed the flow");
    assert!(watch.wait_for_digest(&7), "the newer write took a digest");
    std::fs::remove_dir_all(dir).ok();
}

// A failure reported with the write's id removes that write alone: a running Copy that fails frees the flow, and a
// canceled Save As of the same document to the same file still records its version when it finishes.
#[trial]
fn a_failed_write_id_leaves_another_write_of_the_document() {
    let dir = scratch("failed-other");
    let a = dir.join("a.pdf");
    std::fs::write(&a, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let save_as = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    let copy = save_write(&files, &watch, &mut flow, 7, &a, SaveTarget::Copy, Compare::Bytes);
    flow.failed_id(copy);
    assert!(!flow.is_busy(), "the failed Copy freed the flow");
    flow.written_id(&mut watch, save_as, 7, &a, Compare::StampOnly);
    assert!(!watch.wait_for_digest(&7), "the Save As kept its target and the app's comparison");
    flow.written_id(&mut watch, copy, 7, &a, Compare::Bytes);
    assert!(!watch.wait_for_digest(&7), "the failed Copy's stale success left the watcher unchanged");
    std::fs::write(&a, [0u8, 1]).unwrap();
    assert!(watch.check_stamp(&7, &a).wait(), "the Save As recorded the file's stamp");
    std::fs::remove_dir_all(dir).ok();
}

// A Copy that succeeds while a canceled Save As of the same document still writes leaves that write
// outstanding: its later success, reported by id, records the document's file.
#[trial]
fn a_copy_success_keeps_a_canceled_write_of_the_document() {
    let dir = scratch("copy-keeps-canceled");
    let (a, b) = (dir.join("a.pdf"), dir.join("b.pdf"));
    std::fs::write(&a, [0u8]).unwrap();
    std::fs::write(&b, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let save_as = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    let copy = save_write(&files, &watch, &mut flow, 7, &b, SaveTarget::Copy, Compare::Bytes);
    flow.written_id(&mut watch, copy, 7, &b, Compare::Bytes);
    assert!(!flow.is_busy(), "the Copy freed the flow");
    assert!(!watch.wait_for_digest(&7), "the Copy did not record its path");
    flow.written_id(&mut watch, save_as, 7, &a, Compare::Bytes);
    assert!(watch.wait_for_digest(&7), "the canceled Save As recorded its version when it finished");
    std::fs::remove_dir_all(dir).ok();
}

// A duplicate Copy success leaves the watcher unchanged and another save of the document running.
#[trial]
fn a_duplicate_copy_success_leaves_the_watcher_and_pending_save_unchanged() {
    let dir = scratch("duplicate-copy");
    let (a, b) = (dir.join("a.pdf"), dir.join("b.pdf"));
    std::fs::write(&a, [0u8]).unwrap();
    std::fs::write(&b, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let copy = save_write(&files, &watch, &mut flow, 7, &a, SaveTarget::Copy, Compare::Bytes);
    flow.written_id(&mut watch, copy, 7, &a, Compare::Bytes);
    assert!(!flow.is_busy(), "the Copy freed the flow");
    assert!(!watch.wait_for_digest(&7), "the Copy did not record its path");
    let newer = save_as_write(&files, &watch, &mut flow, 7, &b, Compare::StampOnly);
    flow.written_id(&mut watch, newer, 7, &b, Compare::Bytes);
    assert!(!flow.is_busy(), "the newer write freed the flow");
    assert!(!watch.wait_for_digest(&7), "the newer write recorded only its stamp");
    let pending = save_as_write(&files, &watch, &mut flow, 7, &b, Compare::Bytes);
    flow.written_id(&mut watch, copy, 7, &a, Compare::Bytes);
    assert!(flow.is_busy(), "the duplicate success left the newer save running");
    assert_eq!(flow.running_write(), Some(pending));
    assert!(!watch.wait_for_digest(&7), "the duplicate Copy success left the baseline unchanged");
    flow.failed_id(pending);
    assert!(!flow.is_busy(), "the pending save's failure freed the flow");
    std::fs::remove_dir_all(dir).ok();
}

// Two Copies of a document to one file, the first canceled while it writes: when the second's success is reported
// first, the first stays a Copy and its late success leaves the watcher unchanged.
#[trial]
fn a_late_canceled_copy_stays_a_copy_after_a_newer_copy() {
    let dir = scratch("late-copy");
    let c = dir.join("c.pdf");
    std::fs::write(&c, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    save_write(&files, &watch, &mut flow, 7, &c, SaveTarget::Copy, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    save_write(&files, &watch, &mut flow, 7, &c, SaveTarget::Copy, Compare::Bytes);
    flow.written(&mut watch, 7, &c);
    assert!(!flow.is_busy(), "the newer Copy freed the flow");
    flow.written(&mut watch, 7, &c);
    assert!(!watch.wait_for_digest(&7), "the late Copy did not record its path as the document's file");
    std::fs::remove_dir_all(dir).ok();
}

/// Starts a save of a new document with key `key` that picks `path`, up to its write step, without taking the
/// write's id, as an app that reports results through `written` does.
fn legacy_write(
    files: &ScriptedFiles,
    watch: &FileWatch<u32>,
    flow: &mut SaveFlow<u32>,
    key: u32,
    path: &Path,
    target: SaveTarget,
    compare: Compare,
) {
    let mut new = document(None, "New");
    new.key = key;
    assert_eq!(flow.start_comparing(files, watch, new, target, compare), SaveStep::Picking);
    files.answer(files.last_ticket(), Picked::Saved { path: path.to_path_buf(), file_type: None });
    assert_eq!(flow.take_pick(files, watch), Some(SaveStep::Write { key, path: path.to_path_buf(), target, file_type: None }));
}

// An app that never takes write ids cancels a Save As before its write started and never reports it. A Copy to the
// same file canceled while it writes is reported through `written`, and stays a Copy: the older, unstarted Save As
// does not take its result.
#[trial]
fn an_unstarted_canceled_save_as_does_not_take_a_later_copy_result() {
    let dir = scratch("unstarted-save-as");
    let a = dir.join("a.pdf");
    std::fs::write(&a, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    legacy_write(&files, &watch, &mut flow, 7, &a, SaveTarget::As, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    legacy_write(&files, &watch, &mut flow, 7, &a, SaveTarget::Copy, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    flow.written(&mut watch, 7, &a);
    assert!(!watch.wait_for_digest(&7), "the Copy's result did not record the file as the document's");
    std::fs::remove_dir_all(dir).ok();
}

// An app that never takes write ids cancels two Copies to one file while both write: each result through `written`
// stays a Copy and leaves the watcher unchanged.
#[trial]
fn two_canceled_legacy_copies_to_one_file_both_stay_copies() {
    let dir = scratch("two-legacy-copies");
    let c = dir.join("c.pdf");
    std::fs::write(&c, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    legacy_write(&files, &watch, &mut flow, 7, &c, SaveTarget::Copy, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    legacy_write(&files, &watch, &mut flow, 7, &c, SaveTarget::Copy, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    flow.written(&mut watch, 7, &c);
    flow.written(&mut watch, 7, &c);
    assert!(!watch.wait_for_digest(&7), "neither Copy recorded its path as the document's file");
    std::fs::remove_dir_all(dir).ok();
}

#[trial]
fn a_replacement_canceled_legacy_save_as_keeps_stamp_only() {
    let dir = scratch("legacy-replacement-stamp-only");
    let a = dir.join("a.pdf");
    std::fs::write(&a, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    legacy_write(&files, &watch, &mut flow, 7, &a, SaveTarget::As, Compare::StampOnly);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    legacy_write(&files, &watch, &mut flow, 7, &a, SaveTarget::As, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    flow.written(&mut watch, 7, &a);
    assert!(!watch.wait_for_digest(&7), "the replacement kept the older canceled write's stamp-only comparison");
    std::fs::remove_dir_all(dir).ok();
}

// An app that takes write ids keeps every canceled write of a document to one file: the first of two canceled
// writes still records its stamp-only version when its result comes after the second was canceled.
#[trial]
fn two_canceled_writes_with_ids_to_one_file_both_stay_outstanding() {
    let dir = scratch("two-canceled-ids");
    let a = dir.join("a.pdf");
    std::fs::write(&a, [0u8]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let first = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    let second = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    assert_eq!(flow.cancel(&files), Some(SaveStep::Cancelled { key: 7 }));
    flow.written_id(&mut watch, first, 7, &a, Compare::Bytes);
    assert!(!watch.wait_for_digest(&7), "the first canceled write kept its stamp-only comparison");
    std::fs::write(&a, [0u8, 1, 2]).unwrap();
    assert!(watch.check_stamp(&7, &a).wait(), "the first canceled write recorded its stamp");
    flow.written_id(&mut watch, second, 7, &a, Compare::Bytes);
    assert!(watch.wait_for_digest(&7), "the second canceled write recorded its version");
    std::fs::remove_dir_all(dir).ok();
}

// A write reported with the stamp the app took after writing records that stamp: a later change of the file is a
// change on disk, even though the stamp was taken before it.
#[trial]
fn a_stamped_write_records_the_given_stamp() {
    let dir = scratch("stamped");
    let a = dir.join("a.pdf");
    std::fs::write(&a, [0u8]).unwrap();
    let stamp = FileStamp::at(&a);
    std::fs::write(&a, [0u8, 1, 2]).unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let id = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    flow.written_id_stamped(&mut watch, id, 7, &a, Compare::StampOnly, stamp);
    assert!(!flow.is_busy(), "the write freed the flow");
    assert!(watch.check_stamp(&7, &a).wait(), "the file no longer has the recorded stamp");
    let id = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::StampOnly);
    flow.written_id_stamped(&mut watch, id, 7, &a, Compare::StampOnly, FileStamp::at(&a));
    assert!(!watch.check_stamp(&7, &a).wait(), "the file has the recorded stamp");
    std::fs::remove_dir_all(dir).ok();
}

// A write reported with the digest of the bytes the app wrote keeps that digest when another app puts the same
// bytes back as a new file before the app reports the write: the next Save does not ask. Other bytes of the same
// length still ask.
#[cfg(unix)]
#[trial]
fn a_write_reported_with_its_digest_saves_without_asking_after_the_same_bytes_return() {
    let dir = scratch("stamped-digest");
    let a = dir.join("a.pdf");
    std::fs::write(&a, b"one").unwrap();
    let (files, mut watch, mut flow) = (ScriptedFiles::default(), watch(), SaveFlow::new());
    let id = save_as_write(&files, &watch, &mut flow, 7, &a, Compare::Bytes);
    std::fs::write(&a, b"two").unwrap();
    let stamp = FileStamp::at(&a);
    replace(&a, b"two");
    flow.written_id_stamped_digest(&mut watch, id, 7, &a, Compare::Bytes, stamp.map(|stamp| (stamp, craft_platform::watch::content_digest(b"two"))));
    assert!(!flow.is_busy(), "the write freed the flow");
    let write = SaveStep::Write { key: 7, path: a.clone(), target: SaveTarget::InPlace, file_type: None };
    let step = flow.start(&files, &watch, document(Some(&a), "a.pdf"), SaveTarget::InPlace);
    assert_eq!(after_check(&mut flow, step), write, "the same bytes as a new file");
    flow.failed(&7);
    replace(&a, b"six");
    let step = flow.start(&files, &watch, document(Some(&a), "a.pdf"), SaveTarget::InPlace);
    assert_eq!(after_check(&mut flow, step), SaveStep::AskChangedOnDisk { key: 7, path: a.clone() }, "other bytes of the same length");
    std::fs::remove_dir_all(dir).ok();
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

// The flow passes on whether nobody was asked about the picked path, while that write runs, also when the path is that of
// the document's own file, which is gone.
#[trial]
fn a_save_as_tells_that_nobody_was_asked_about_its_path() {
    let own = Path::new("/plans/new.pdf");
    for (unasked, path) in [(false, None), (true, None), (false, Some(own)), (true, Some(own))] {
        let picked = Picked::Saved { path: "/plans/new.pdf".into(), file_type: None };
        let files = craft_host::ScriptedFiles::answering([picked]);
        let files = if unasked { files.saving_unasked() } else { files };
        let (mut watch, mut flow) = (watch(), SaveFlow::new());
        assert_eq!(flow.start(&files, &watch, document(path, "new.pdf"), SaveTarget::As), SaveStep::Picking);
        assert!(!flow.write_unasked(), "no write runs yet");
        assert!(matches!(flow.take_pick(&files, &watch), Some(SaveStep::Write { .. })));
        assert_eq!(flow.write_unasked(), unasked);
        flow.written(&mut watch, 7, Path::new("/plans/new.pdf"));
        assert!(!flow.write_unasked(), "the write has ended");
    }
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
