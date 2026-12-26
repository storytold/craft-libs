//! What happens when a file cannot be written. The file system can be replaced inside this crate only.
use super::disk::{FileSystem, Kept, Listed, read_again};
use super::record::{Record, Stage};
use super::*;
use crate::{Account, AccountConfig, ArtCraftAccount, Clock};
use craft_atomic::{AtomicFs, NewFilePermissions, RealFs};
use server::{Recorded, Reply, Server};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[allow(dead_code)]
#[path = "../../tests/it/server.rs"]
mod server;

const GENERATE: &str = "/v1/omni_gen/generate/image";

/// A disk that can be full, or lose the changes of a folder.
#[derive(Default)]
struct Trouble {
    full: AtomicBool,
    forgets: AtomicBool,
    /// There is no way to flush a folder.
    unable: AtomicBool,
    /// The folders that were flushed.
    flushed: Mutex<Vec<PathBuf>>,
    /// For each record that was deleted, whether another window could have changed it at that moment.
    deleted_alone: Mutex<Vec<bool>>,
    /// Runs once, while the next file is written.
    during: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Runs once, while the staging file of the next write is there.
    staged: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// No file can be deleted.
    keeps: AtomicBool,
}

struct Disk(Arc<Trouble>);

impl AtomicFs for Disk {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        let during = self.0.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
        if self.0.full.load(Ordering::SeqCst) { Err(io::ErrorKind::StorageFull.into()) } else { RealFs.create_new(path, permissions) }
    }

    fn sync(&self, file: &File) -> io::Result<()> {
        let staged = self.0.staged.lock().unwrap().take();
        if let Some(staged) = staged {
            staged();
        }
        RealFs.sync(file)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.rename(from, to)
    }

    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.hard_link(from, to)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        if self.0.keeps.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if path.extension().is_some_and(|ending| ending == "json") {
            let lock = File::create(path.with_file_name("change.lock"))?;
            self.0.deleted_alone.lock().unwrap().push(lock.try_lock().is_err());
        }
        RealFs.remove(path)
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        if self.0.forgets.load(Ordering::SeqCst) {
            return Err(io::Error::other("no flush"));
        }
        if self.0.unable.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.0.flushed.lock().unwrap().push(dir.to_owned());
        RealFs.sync_dir(dir)
    }

    fn set_permissions(&self, file: &File, permissions: fs::Permissions) -> io::Result<()> {
        RealFs.set_permissions(file, permissions)
    }

    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        RealFs.set_group(file, gid)
    }
}

/// Waits for nothing.
struct Still;

impl Clock for Still {
    fn now(&self) -> Duration {
        Duration::ZERO
    }

    fn pause(&self, _: Duration, _: Option<&CancelToken>) {}
}

struct Desk {
    server: Server,
    trouble: Arc<Trouble>,
    folder: tempfile::TempDir,
    generator: Generator,
    records: Records,
}

fn folders(at: &Path) -> Folders {
    Folders { records: at.join("records"), pictures: at.join("pictures") }
}

fn mira() -> Account {
    Account::new("user_1", "mira")
}

fn answer(request: &Recorded) -> Reply {
    let body = match request.path.as_str() {
        "/v1/session" => r#"{"success":true,"logged_in":true,"user":{"user_token":"user_1","username":"mira"}}"#.to_owned(),
        path if path.starts_with("/v1/omni_gen/models/image") => {
            let model = r#"{"model":"nano_banana_3","aspect_ratio_options":["square"],"resolution_options":["one_k"]}"#;
            format!(r#"{{"success":true,"models":[{model}]}}"#)
        }
        "/v1/omni_gen/cost/image" => r#"{"success":true,"cost_in_credits":5}"#.to_owned(),
        "/v1/credits/namespace/artcraft" => {
            r#"{"success":true,"free_credits":0,"monthly_credits":0,"banked_credits":512,"sum_total_credits":512}"#.to_owned()
        }
        GENERATE => r#"{"success":true,"inference_job_token":"job_1"}"#.to_owned(),
        "/v1/jobs/job/job_1" => {
            let address = format!("http://{}/picture", request.header("host").unwrap());
            let result = format!(r#"{{"entity_type":"media_file","entity_token":"m_1","media_links":{{"cdn_url":"{address}"}}}}"#);
            format!(r#"{{"success":true,"state":{{"status":{{"status":"complete_success"}},"maybe_result":{result}}}}}"#)
        }
        "/picture" => return Reply::Raw([b"HTTP/1.1 200 OK\r\nContent-Length: 29\r\n\r\n".as_slice(), PNG].concat()),
        _ => r#"{"success":true}"#.to_owned(),
    };
    Reply::Json(200, body)
}

/// The start of a picture with one pixel.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0";

impl Desk {
    /// `during` runs when the paid request arrives.
    fn new(during: impl Fn(&Trouble) + Send + Sync + 'static) -> Self {
        let trouble = Arc::new(Trouble::default());
        let at_the_server = Arc::clone(&trouble);
        let server = Server::start(move |request| {
            if request.path == GENERATE {
                during(&at_the_server);
            }
            answer(request)
        });
        let folder = tempfile::tempdir().unwrap();
        let disk: FileSystem = Arc::new(Disk(Arc::clone(&trouble)));
        let records = Records::open_on(&folders(folder.path()), &mira(), Some(disk)).unwrap();
        let mut config = AccountConfig::new(server.url.as_str());
        config.clock = Arc::new(Still);
        let session = Session::read("session").unwrap();
        let generator = ArtCraftAccount::new(config).unwrap().generator(&session, &records);
        Self { server, trouble, folder, generator, records }
    }

    fn quote(&self) -> Quote {
        let settings = Settings { model: ModelId::new("nano_banana_3"), shape: Shape::Square, size: Size::OneK };
        self.generator.quote(&settings, &CancelToken::new()).unwrap()
    }

    fn approval(&self) -> Approval {
        self.quote().approve("A red fox", Some(Permission::Once), Actor::Person).unwrap()
    }

    fn press(&self) -> Result<Submitted, NotSent> {
        self.generator.submit(self.approval(), &CancelToken::new())
    }

    fn started(&self) -> Job {
        match self.press().unwrap() {
            Submitted::Started(job) => job,
            other => panic!("{other:?}"),
        }
    }

    /// A picture that is saved and private.
    fn ready(&self) -> Job {
        let done = self.advance(&self.started()).job;
        assert!(matches!(done.state, JobState::Ready { .. }) && done.private == Privacy::Private, "{done:?}");
        done
    }

    fn paid(&self) -> usize {
        self.server.recorded().iter().filter(|request| request.path == GENERATE).count()
    }

    fn advance(&self, job: &Job) -> Advanced {
        self.generator.advance(&job.id, &CancelToken::new()).unwrap()
    }

    fn files(&self, ending: &str) -> Vec<PathBuf> {
        files(self.folder.path(), ending)
    }

    /// What another process reads from the same files.
    fn after_a_restart(&self) -> Vec<Job> {
        let copy = tempfile::tempdir().unwrap();
        for file in self.files("json") {
            let to = copy.path().join(file.strip_prefix(self.folder.path()).unwrap());
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(&file, to).unwrap();
        }
        Records::open(&folders(copy.path()), &mira()).unwrap().jobs().unwrap().jobs
    }
}

fn files(dir: &Path, ending: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
        if entry.is_dir() {
            found.extend(files(&entry, ending));
        } else if entry.extension().is_some_and(|theirs| theirs == ending) {
            found.push(entry);
        }
    }
    found
}

#[test]
fn nothing_is_sent_without_a_record_on_the_disk() {
    let full: fn(&Trouble) -> &AtomicBool = |trouble| &trouble.full;
    let forgets: fn(&Trouble) -> &AtomicBool = |trouble| &trouble.forgets;
    for (trouble, has_folder) in [(full, false), (full, true), (forgets, false), (forgets, true)] {
        let desk = Desk::new(|_| {});
        let approval = desk.approval();
        if has_folder {
            assert!(desk.records.disk.lock_sending().is_ok());
        }
        trouble(&desk.trouble).store(true, Ordering::SeqCst);
        let refused = desk.generator.submit(approval, &CancelToken::new()).unwrap_err();
        assert!(matches!(&refused, NotSent::Record(error) if error.kind == ErrorKind::Storage), "{refused:?}");
        assert_eq!(desk.paid(), 0);
        assert!(desk.files("json").is_empty(), "no record is left");
        trouble(&desk.trouble).store(false, Ordering::SeqCst);
        desk.started();
        assert_eq!(desk.paid(), 1);
    }
}

#[test]
fn every_new_folder_is_flushed_into_the_one_above_it() {
    let desk = Desk::new(|_| {});
    let top = desk.folder.path().canonicalize().unwrap();
    let approval = desk.approval();
    desk.trouble.forgets.store(true, Ordering::SeqCst);
    assert!(desk.generator.submit(approval, &CancelToken::new()).is_err());
    assert!(!top.join("records").exists(), "a folder that may not last is made again");

    desk.trouble.forgets.store(false, Ordering::SeqCst);
    desk.started();
    let flushed = desk.trouble.flushed.lock().unwrap().clone();
    assert!(flushed.starts_with(&[top.clone(), top.join("records")]), "{flushed:?}");
}

#[test]
fn a_disk_with_no_way_to_flush_a_folder_can_keep_records() {
    let desk = Desk::new(|_| {});
    desk.trouble.unable.store(true, Ordering::SeqCst);
    let job = desk.started();
    assert_eq!((job.unsaved, desk.files("json").len()), (false, 1));
}

#[test]
fn a_press_that_is_taken_back_while_the_record_is_written_sends_nothing() {
    let now = std::time::SystemTime::now();
    for (expected, cancels) in [(NotSent::Cancelled, true), (NotSent::NoPermission, false)] {
        let desk = Desk::new(|_| {});
        desk.records.allow(Permission::Always, now, Actor::Person).unwrap();
        let approval = desk.quote().approve("A red fox", None, Actor::Person).unwrap();
        let cancel = CancelToken::new();
        let (stop, records) = (cancel.clone(), desk.records.clone());
        *desk.trouble.during.lock().unwrap() = Some(Box::new(move || if cancels { stop.cancel() } else { records.forbid().unwrap() }));
        assert_eq!(desk.generator.submit(approval, &cancel).unwrap_err(), expected);
        assert!(desk.trouble.during.lock().unwrap().is_none(), "it came while the record was written");
        let list = desk.records.jobs().unwrap();
        assert_eq!((desk.paid(), list.jobs.len(), list.unreadable), (0, 0, 0));
        assert!(desk.after_a_restart().is_empty(), "no record asks a question later");
        desk.started();
        assert_eq!(desk.paid(), 1);
    }
}

#[test]
fn a_record_is_deleted_while_no_other_window_can_write_it_back() {
    let desk = Desk::new(|_| {});
    let (approval, cancel) = (desk.approval(), CancelToken::new());
    let stop = cancel.clone();
    *desk.trouble.during.lock().unwrap() = Some(Box::new(move || stop.cancel()));
    assert_eq!(desk.generator.submit(approval, &cancel).unwrap_err(), NotSent::Cancelled);
    assert_eq!(*desk.trouble.deleted_alone.lock().unwrap(), [true]);
}

#[test]
fn erasing_beside_a_change_leaves_no_record() {
    let desk = Desk::new(|_| {});
    let job = desk.ready();
    let (records, erasing) = (desk.records.clone(), Arc::new(Mutex::new(None)));
    let started = Arc::clone(&erasing);
    *desk.trouble.during.lock().unwrap() = Some(Box::new(move || {
        let theirs = records.clone();
        *started.lock().unwrap() = Some(std::thread::spawn(move || theirs.erase()));
        // The record is written after this, so the call above comes while the change has the lock.
        while records.disk.waits.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
    }));
    desk.records.stop_waiting(&job.id).unwrap();
    let erasing = erasing.lock().unwrap().take().unwrap();
    assert_eq!(erasing.join().unwrap().unwrap(), 0);
    assert_eq!(*desk.trouble.deleted_alone.lock().unwrap(), [true]);
    assert_eq!(desk.records.stop_waiting(&job.id).unwrap_err().kind, ErrorKind::Gone);
    assert!(desk.files("json").is_empty());
}

#[test]
fn nothing_is_erased_while_another_window_changes_a_record() {
    let desk = Desk::new(|_| {});
    desk.ready();
    *desk.records.disk.change_refused.lock().unwrap() = vec![true];
    assert_eq!(desk.records.erase().unwrap_err().kind, ErrorKind::Storage);
    assert_eq!((desk.files("json").len(), desk.records.jobs().unwrap().jobs.len()), (1, 1));
    assert_eq!(desk.records.erase().unwrap(), 0);
}

#[test]
fn erasing_beside_a_press_does_not_stop_it() {
    let desk = Desk::new(|_| {});
    let done = desk.ready();
    let (approval, records) = (desk.approval(), desk.records.clone());
    let left = Arc::new(Mutex::new(None));
    let counted = Arc::clone(&left);
    *desk.trouble.staged.lock().unwrap() = Some(Box::new(move || *counted.lock().unwrap() = Some(records.erase().unwrap())));
    let sent = desk.generator.submit(approval, &CancelToken::new()).unwrap();
    let Submitted::Started(job) = sent else { panic!("{sent:?}") };
    assert_eq!(*left.lock().unwrap(), Some(1), "the picture whose record was being written");
    assert!(desk.records.job(&done.id).unwrap().is_none());
    assert_eq!(desk.after_a_restart().iter().map(|job| &job.id).collect::<Vec<_>>(), [&job.id]);
}

#[test]
fn a_record_that_somebody_works_on_is_not_erased() {
    let desk = Desk::new(|_| {});
    let job = desk.ready();
    let left = desk.files("json").remove(0).with_file_name(craft_atomic::temp_name(&format!("{}.json", job.id.as_str())));
    fs::write(&left, "A red fox").unwrap();
    let working = desk.records.disk.lock_job(&job.id).ok().unwrap();
    assert_eq!(desk.records.erase().unwrap(), 1, "both files are of one picture");
    assert!(desk.records.job(&job.id).unwrap().is_some() && left.exists());
    drop(working);
    assert_eq!(desk.records.erase().unwrap(), 0);
    assert!(!left.exists());
}

#[cfg(unix)]
#[test]
fn files_stay_while_nobody_can_say_whether_their_job_is_worked_on() {
    let desk = Desk::new(|_| {});
    desk.ready();
    let record = desk.files("json").remove(0);
    let first = record.with_file_name(format!("{}.lock", "a".repeat(32)));
    let left = record.with_file_name(craft_atomic::temp_name(&format!("{}.json", "a".repeat(32))));
    fs::write(&left, "A red fox").unwrap();
    let locks = [first, record.with_extension("lock")];
    for lock in &locks {
        // A link to itself cannot be opened.
        let _ = fs::remove_file(lock);
        std::os::unix::fs::symlink(lock, lock).unwrap();
    }
    assert_eq!(desk.records.erase().unwrap_err().kind, ErrorKind::Storage);
    assert!(left.exists() && record.exists());
    for lock in &locks {
        fs::remove_file(lock).unwrap();
    }
    assert_eq!(desk.records.erase().unwrap(), 0);
    assert!(!left.exists() && !record.exists());
}

#[test]
fn what_a_stopped_write_left_is_deleted() {
    let desk = Desk::new(|_| {});
    let job = desk.started();
    let dir = desk.files("json").remove(0).parent().unwrap().to_owned();
    let leave = |target: &str| {
        let file = dir.join(craft_atomic::temp_name(target));
        fs::write(&file, "A red fox").unwrap();
        file
    };
    let open = || drop(Records::open(&folders(desk.folder.path()), &mira()).unwrap());
    let erase = || assert_eq!(desk.records.erase().unwrap(), 1, "the picture that is being made");
    let ways: [&dyn Fn(); 2] = [&open, &erase];
    let other = JobId::parse(&"a".repeat(32)).unwrap();
    let foreign = leave("notes.json");
    for delete in ways {
        let left = [leave(&format!("{}.json", job.id.as_str())), leave(&format!("{}.json", other.as_str())), leave("account.json")];
        delete();
        assert!(left.iter().all(|file| !file.exists()), "{left:?}");
        assert!(foreign.exists());
    }

    // It may belong to a write of the window that has the lock.
    let left = leave("account.json");
    let lock = File::create(dir.join("change.lock")).unwrap();
    lock.lock().unwrap();
    open();
    assert!(left.exists());
    drop(lock);

    // Another window writes the first record of a job.
    let first = leave(&format!("{}.json", other.as_str()));
    let working = desk.records.disk.lock_job(&other).ok().unwrap();
    open();
    assert!(first.exists() && !left.exists());
    assert_eq!(desk.records.erase().unwrap(), 2);
    assert!(first.exists());
    drop(working);
    desk.trouble.keeps.store(true, Ordering::SeqCst);
    assert_eq!(desk.records.erase().unwrap_err().kind, ErrorKind::Storage);
    desk.trouble.keeps.store(false, Ordering::SeqCst);
    erase();
    assert!(!first.exists());
}

#[test]
fn erasing_that_did_not_work_says_so_and_can_be_tried_again() {
    let keeps: fn(&Trouble) -> &AtomicBool = |trouble| &trouble.keeps;
    for trouble in [keeps, |trouble| &trouble.forgets] {
        let desk = Desk::new(|_| {});
        desk.ready();
        trouble(&desk.trouble).store(true, Ordering::SeqCst);
        assert_eq!(desk.records.erase().unwrap_err().kind, ErrorKind::Storage);
        trouble(&desk.trouble).store(false, Ordering::SeqCst);
        assert_eq!(desk.records.jobs().unwrap().jobs.len(), desk.files("json").len(), "a file that stays has its row");
        assert_eq!(desk.records.erase().unwrap(), 0);
        assert!(desk.files("json").is_empty());
    }

    let desk = Desk::new(|_| {});
    desk.ready();
    desk.trouble.unable.store(true, Ordering::SeqCst);
    assert_eq!(desk.records.erase().unwrap(), 0, "a disk with no way to flush a folder is no failure");
}

#[test]
fn a_record_that_is_not_given_is_not_erased_unread() {
    let desk = Desk::new(|_| {});
    desk.ready();
    *desk.records.disk.reads_refused.lock().unwrap() = u32::MAX;
    assert_eq!(desk.records.erase().unwrap_err().kind, ErrorKind::Storage);
    assert_eq!(desk.files("json").len(), 1);
    *desk.records.disk.reads_refused.lock().unwrap() = 3;
    assert_eq!(desk.records.erase().unwrap(), 0, "it waits for a file that is in use for a moment");
}

#[test]
fn an_erased_record_that_was_only_in_memory_is_not_written_later() {
    let desk = Desk::new(|_| {});
    let job = desk.ready();
    desk.trouble.full.store(true, Ordering::SeqCst);
    desk.records.stop_waiting(&job.id).unwrap();
    assert!(desk.records.job(&job.id).unwrap().unwrap().unsaved);
    let (file, record) = (desk.files("json").remove(0), desk.records.disk.known(&job.id).unwrap().record);
    assert_eq!(desk.records.erase().unwrap(), 0);
    // One whose file was lost before.
    desk.records.disk.keep(record.clone());
    assert_eq!((desk.files("json").len(), desk.records.jobs().unwrap().jobs.len()), (0, 1));
    assert_eq!(desk.records.erase().unwrap(), 0);
    // One whose file was damaged before. The whole record is known here, so it does not count as unreadable.
    fs::write(&file, "{").unwrap();
    desk.records.disk.keep(record);
    assert_eq!(desk.records.jobs().unwrap().unreadable, 0);
    assert_eq!(desk.records.erase().unwrap(), 0);
    desk.trouble.full.store(false, Ordering::SeqCst);
    desk.records.disk.write_newer();
    assert!(desk.files("json").is_empty() && desk.records.jobs().unwrap().jobs.is_empty());
}

#[test]
fn a_done_record_erased_by_another_window_stays_gone() {
    let desk = Desk::new(|_| {});
    let job = desk.ready();
    desk.trouble.full.store(true, Ordering::SeqCst);
    desk.records.stop_waiting(&job.id).unwrap();
    assert!(desk.records.job(&job.id).unwrap().unwrap().unsaved);

    fs::remove_file(desk.files("json").remove(0)).unwrap();
    desk.trouble.full.store(false, Ordering::SeqCst);
    assert!(desk.records.jobs().unwrap().jobs.is_empty());
    assert_eq!(desk.records.stop_waiting(&job.id).unwrap_err().kind, ErrorKind::Gone);
    desk.records.disk.write_newer();
    assert!(desk.files("json").is_empty() && desk.records.jobs().unwrap().jobs.is_empty());
}

#[test]
fn a_job_that_went_on_is_written_back_after_another_window_erased_it() {
    let desk = Desk::new(|_| {});
    let id = desk.started().id;
    let disk = &desk.records.disk;
    let set = |stage| {
        move |record: &mut Record| {
            record.stage = stage;
            Ok(())
        }
    };
    assert!(!disk.change(&id, set(Stage::Failed)).unwrap().unsaved);
    desk.trouble.full.store(true, Ordering::SeqCst);
    assert!(disk.change(&id, set(Stage::Started)).unwrap().unsaved);

    fs::remove_file(desk.files("json").remove(0)).unwrap();
    let kept = disk.known(&id).unwrap();
    assert_eq!((kept.record.stage, kept.unsaved), (Stage::Started, true));
    desk.trouble.full.store(false, Ordering::SeqCst);
    disk.write_newer();
    assert!(!disk.known(&id).unwrap().unsaved);
    assert!(matches!(desk.after_a_restart().as_slice(), [job] if job.id == id && job.state == JobState::Making { percent: None }));
}

#[test]
fn a_file_that_the_system_does_not_give_at_first_is_read_again() {
    let mut reads = 0;
    let listed = read_again(|| {
        reads += 1;
        let not_read = (reads < 3).then(|| Error::new(ErrorKind::Storage, "in use"));
        Ok(Listed { kept: Vec::new(), unreadable: 0, not_read, unread: Vec::new() })
    });
    assert!(listed.unwrap().not_read.is_none());
    assert_eq!(reads, 3);
}

#[test]
fn a_record_that_an_earlier_try_read_stays_in_the_list() {
    let desk = Desk::new(|_| {});
    let first = desk.records.disk.known(&desk.started().id).unwrap();
    let of = |id: &str, pressed_at| Kept {
        record: Record { id: JobId::parse(&id.repeat(32)).unwrap(), pressed_at, ..first.record.clone() },
        unsaved: false,
    };
    let (older, newer, gone) = (of("a", 1), of("b", 2), of("c", 3));
    let mut reads = 0;
    let listed = read_again(|| {
        reads += 1;
        // The files take turns, and the third record is deleted after the first try.
        let (kept, unread) = if reads == 1 { (vec![newer.clone(), gone.clone()], &older) } else { (vec![older.clone()], &newer) };
        let not_read = Some(Error::new(ErrorKind::Storage, "in use"));
        Ok(Listed { kept, unreadable: 1, not_read, unread: vec![unread.record.id.clone()] })
    })
    .unwrap();
    let ids: Vec<_> = listed.kept.into_iter().map(|kept| kept.record.id).collect();
    assert_eq!(ids, [newer.record.id, older.record.id], "newest first, without the deleted one");
    assert!(listed.not_read.is_some(), "a decision that needs all of them still sees that one is missing");
}

#[test]
fn a_paid_picture_is_not_left_behind_when_its_record_is_not_given_for_a_moment() {
    let desk = Desk::new(|_| {});
    let job = desk.started();
    let refuse = || *desk.records.disk.reads_refused.lock().unwrap() = 3;
    refuse();
    assert_eq!(desk.generator.unfinished().unwrap(), std::slice::from_ref(&job.id));
    refuse();
    desk.records.stop_waiting(&job.id).unwrap();
    refuse();
    let done = desk.advance(&job).job;
    assert!(matches!(done.state, JobState::Ready { .. }), "{done:?}");
    assert_eq!((done.waiting, done.private), (false, Privacy::Private));
}

#[test]
fn what_another_window_wrote_is_kept_when_its_record_is_not_given_for_a_moment() {
    let calls: [fn(&Records, &JobId); 3] = [
        |records, _| records.disk.write_newer(),
        |records, _| {
            // The other window has the lock at the last of the tries, and the file is in use after that too.
            *records.disk.change_refused.lock().unwrap() = [vec![false; 49], vec![true]].concat();
            *records.disk.reads_refused.lock().unwrap() = 51;
            records.disk.write_newer();
        },
        |records, id| records.stop_waiting(id).unwrap(),
    ];
    for (n, call) in calls.into_iter().enumerate() {
        let desk = Desk::new(|trouble| trouble.full.store(true, Ordering::SeqCst));
        let id = desk.started().id;
        let disk = &desk.records.disk;
        let theirs = Record { stage: Stage::Finished, media: Some("m_1".to_owned()), ..disk.known(&id).unwrap().record };
        fs::write(desk.files("json").remove(0), theirs.to_json()).unwrap();
        desk.trouble.full.store(false, Ordering::SeqCst);
        *disk.reads_refused.lock().unwrap() = 3;
        call(&desk.records, &id);
        let kept = disk.known(&id).unwrap();
        assert_eq!((kept.record.stage, kept.unsaved), (Stage::Finished, false), "{n}");
    }
}

#[test]
fn the_answer_to_a_paid_request_is_written_over_a_record_that_is_never_given() {
    let desk = Desk::new(|_| {});
    let id = desk.started().id;
    let disk = &desk.records.disk;
    let answered = disk.known(&id).unwrap().record;
    let file = desk.files("json").remove(0);
    fs::write(&file, Record { stage: Stage::Sending, job: None, ..answered.clone() }.to_json()).unwrap();
    disk.keep(answered);
    *disk.reads_refused.lock().unwrap() = 1000;
    disk.write_newer();
    *disk.reads_refused.lock().unwrap() = 0;
    assert!(fs::read_to_string(&file).unwrap().contains("job_1"));
    assert!(!disk.known(&id).unwrap().unsaved);
}

#[test]
fn a_lock_that_is_refused_between_the_tries_does_not_end_them() {
    let desk = Desk::new(|_| {});
    let id = desk.started().id;
    let disk = &desk.records.disk;
    let answered = disk.known(&id).unwrap().record;
    let file = desk.files("json").remove(0);
    let older = Record { stage: Stage::Sending, job: None, ..answered.clone() }.to_json();
    let refuse = |reads, locks: &[bool]| {
        *disk.reads_refused.lock().unwrap() = reads;
        *disk.change_refused.lock().unwrap() = locks.to_vec();
    };
    for (locks, unsaved) in [(&[false, true][..], false), (&[false, true, true], true)] {
        fs::write(&file, &older).unwrap();
        disk.keep(answered.clone());
        refuse(1000, locks);
        disk.write_newer();
        assert!(disk.change_refused.lock().unwrap().is_empty(), "{locks:?}");
        refuse(0, &[]);
        let kept = disk.known(&id).unwrap();
        assert_eq!((kept.record.stage, kept.unsaved), (Stage::Started, unsaved), "{locks:?}");
        assert_eq!(fs::read_to_string(&file).unwrap() == older, unsaved, "{locks:?}: nothing is written without the lock");
    }
    disk.write_newer();
    assert!(fs::read_to_string(&file).unwrap().contains("job_1"), "the next call writes it");

    // A change asks for the lock once more too. It stays in memory after a second refusal.
    for (locks, unsaved) in [(&[false, true][..], false), (&[false, true, true], true)] {
        let wait = |record: &mut Record| {
            record.waiting = true;
            Ok(())
        };
        disk.change(&id, wait).unwrap();
        refuse(3, locks);
        desk.records.stop_waiting(&id).unwrap();
        let kept = disk.known(&id).unwrap();
        assert_eq!((kept.record.waiting, kept.unsaved), (false, unsaved), "{locks:?}");
    }
}

#[test]
fn a_record_that_is_too_large_to_be_read_again_is_not_paid_for() {
    let desk = Desk::new(|_| {});
    let mut quote = desk.quote();
    quote.limit = 300_000;
    let approval = quote.approve(&"a".repeat(300_000), Some(Permission::Once), Actor::Person).unwrap();
    let refused = desk.generator.submit(approval, &CancelToken::new()).unwrap_err();
    assert!(matches!(&refused, NotSent::Record(error) if error.kind == ErrorKind::Storage), "{refused:?}");
    assert_eq!((desk.paid(), desk.files("json").len()), (0, 0));
}

#[test]
fn a_failed_job_that_goes_on_is_newer_than_its_file() {
    fn set(stage: Stage) -> impl FnOnce(&mut Record) -> Result<(), Error> {
        move |record| {
            record.stage = stage;
            Ok(())
        }
    }
    let desk = Desk::new(|_| {});
    let id = desk.started().id;
    let disk = &desk.records.disk;
    disk.change(&id, set(Stage::Failed)).unwrap();
    desk.trouble.full.store(true, Ordering::SeqCst);
    assert!(disk.change(&id, set(Stage::Started)).unwrap().unsaved);
    let kept = disk.known(&id).unwrap();
    assert_eq!((kept.record.stage, kept.unsaved), (Stage::Started, true));

    // The file cannot be read for a moment, and the next change comes then.
    let file = desk.files("json").remove(0);
    let before = fs::read(&file).unwrap();
    fs::write(&file, "{").unwrap();
    desk.records.stop_waiting(&id).unwrap();
    fs::write(&file, &before).unwrap();
    let kept = disk.known(&id).unwrap();
    assert_eq!((kept.record.stage, kept.record.waiting), (Stage::Started, false));

    // Another window brought the job further.
    let theirs = Record { stage: Stage::Finished, media: Some("m_1".to_owned()), ..kept.record };
    fs::write(&file, theirs.to_json()).unwrap();
    assert_eq!(disk.known(&id).unwrap().record.stage, Stage::Finished);

    // Another window saw the job go on and then fail for good.
    let theirs = Record { stage: Stage::Failed, failure: Some(Failure::Rules), media: None, ..theirs };
    fs::write(&file, theirs.to_json()).unwrap();
    let kept = disk.known(&id).unwrap().record;
    assert_eq!((kept.stage, kept.failure), (Stage::Failed, Some(Failure::Rules)));

    fs::write(&file, before).unwrap();
    desk.trouble.full.store(false, Ordering::SeqCst);
    disk.write_newer();
    assert!(!disk.known(&id).unwrap().unsaved);
    assert!(matches!(desk.after_a_restart().as_slice(), [job] if job.state == JobState::Making { percent: None }));
}

#[test]
fn an_answer_that_cannot_be_written_is_kept_and_written_later() {
    let desk = Desk::new(|trouble| trouble.full.store(true, Ordering::SeqCst));
    let job = desk.started();
    assert!(job.unsaved);
    assert_eq!(job.state, JobState::Making { percent: None });
    assert!(matches!(desk.after_a_restart().as_slice(), [job] if job.state == JobState::Unsure), "the older stage asks");

    let same = Records::open(&folders(desk.folder.path()), &mira()).unwrap();
    assert_eq!(same.jobs().unwrap().jobs, std::slice::from_ref(&job), "another handle sees it");
    assert_eq!(desk.press().unwrap_err(), NotSent::Busy);
    assert_eq!(desk.paid(), 1);

    desk.trouble.full.store(false, Ordering::SeqCst);
    let done = desk.advance(&job).job;
    assert!(!done.unsaved && matches!(done.state, JobState::Ready { .. }), "{done:?}");
    assert_eq!(desk.after_a_restart().first().map(|job| &job.state), Some(&done.state));
    assert_eq!(desk.records.jobs().unwrap().jobs, [done]);
}

#[test]
fn stop_waiting_works_when_it_cannot_be_written() {
    let desk = Desk::new(|trouble| trouble.full.store(true, Ordering::SeqCst));
    let job = desk.started();
    desk.records.stop_waiting(&job.id).unwrap();
    assert!(!desk.records.job(&job.id).unwrap().unwrap().waiting, "kept in memory");
    desk.trouble.full.store(false, Ordering::SeqCst);
    desk.started();
    assert_eq!(desk.paid(), 2);
}

#[test]
fn a_full_disk_leaves_no_part_of_a_picture_and_costs_nothing_more() {
    let desk = Desk::new(|_| {});
    let job = desk.started();
    desk.trouble.full.store(true, Ordering::SeqCst);
    let full = desk.advance(&job);
    assert_eq!((&full.job.state, full.next), (&JobState::Finished { why: Some(SaveProblem::Disk) }, None));
    let account_folder = fs::read_dir(desk.folder.path().join("pictures")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(fs::read_dir(account_folder).unwrap().count(), 0);
    let again = desk.generator.download_again(&job.id, None, &CancelToken::new()).unwrap_err();
    assert_eq!(again.kind, ErrorKind::Storage);

    desk.trouble.full.store(false, Ordering::SeqCst);
    let saved = desk.generator.download_again(&job.id, None, &CancelToken::new()).unwrap();
    let JobState::Ready { file } = saved.state else { panic!("saved") };
    assert_eq!(fs::read(file).unwrap(), PNG);
    assert_eq!(desk.paid(), 1);
}

#[test]
fn a_permission_that_cannot_be_taken_back_on_the_disk_is_taken_back_all_the_same() {
    let desk = Desk::new(|_| {});
    let now = std::time::SystemTime::now();
    desk.records.allow(Permission::Always, now, Actor::Person).unwrap();
    desk.trouble.full.store(true, Ordering::SeqCst);
    assert_eq!(desk.records.forbid().unwrap_err().kind, ErrorKind::Storage);
    assert_eq!(desk.records.permission(now), None);
}

#[test]
fn a_permission_is_in_force_while_another_one_is_saved_and_not_while_it_is_taken_back() {
    let desk = Desk::new(|_| {});
    let now = std::time::SystemTime::now();
    desk.records.allow(Permission::Always, now, Actor::Person).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let look = || {
        let (records, seen) = (desk.records.clone(), Arc::clone(&seen));
        *desk.trouble.during.lock().unwrap() = Some(Box::new(move || seen.lock().unwrap().push(records.permission(now))));
    };
    look();
    desk.records.allow(Permission::Always, now, Actor::Person).unwrap();
    look();
    desk.records.forbid().unwrap();
    assert_eq!(*seen.lock().unwrap(), [Some(Permission::Always), None]);
}

#[test]
fn taking_the_permission_back_does_not_wait_for_one_that_is_being_saved() {
    let desk = Desk::new(|_| {});
    let now = std::time::SystemTime::now();
    desk.records.allow(Permission::Always, now, Actor::Person).unwrap();
    let records = desk.records.clone();
    let (sender, taken_back) = std::sync::mpsc::channel();
    *desk.trouble.during.lock().unwrap() = Some(Box::new(move || {
        let theirs = records.clone();
        let taking_back = std::thread::spawn(move || theirs.forbid());
        // The other permission is written after this, so only the call above can end the loop.
        while records.permission(now).is_some() {
            std::thread::yield_now();
        }
        sender.send(taking_back).unwrap();
    }));
    desk.records.allow(Permission::Always, now, Actor::Person).unwrap();
    assert!(taken_back.recv().unwrap().join().unwrap().is_ok());
    assert_eq!(desk.records.permission(now), None);
}

#[test]
fn a_permission_that_cannot_be_saved_leaves_none_in_force() {
    let desk = Desk::new(|_| {});
    let now = std::time::SystemTime::now();
    desk.records.allow(Permission::Always, now, Actor::Person).unwrap();
    // A full disk keeps the old permission in the file. One that cannot be flushed has the new one there.
    let full: fn(&Trouble) -> &AtomicBool = |trouble| &trouble.full;
    for trouble in [full, |trouble| &trouble.forgets] {
        trouble(&desk.trouble).store(true, Ordering::SeqCst);
        assert_eq!(desk.records.allow(Permission::Always, now, Actor::Person).unwrap_err().kind, ErrorKind::Storage);
        assert_eq!(desk.records.permission(now), None);
        trouble(&desk.trouble).store(false, Ordering::SeqCst);
        assert_eq!(desk.records.permission(now), None, "until one is saved");
        desk.records.allow(Permission::Always, now, Actor::Person).unwrap();
        assert_eq!(desk.records.permission(now), Some(Permission::Always));
    }
}
