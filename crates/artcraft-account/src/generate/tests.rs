//! What happens when a file cannot be written. The file system can be replaced inside this crate only.
use super::disk::{FileSystem, Kept, LOCK_WAITS, Listed, LockTime, NoLock, read_again};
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

/// What a clock runs once, after its time was asked for so many times.
type Later = (usize, Box<dyn FnOnce() + Send>);

/// Waits for nothing, and moves only when a test moves it.
#[derive(Default)]
struct Still {
    now: Mutex<Duration>,
    later: Mutex<Option<Later>>,
}

impl Clock for Still {
    fn now(&self) -> Duration {
        let mut later = self.later.lock().unwrap();
        if let Some((left, _)) = later.as_mut().filter(|(left, _)| *left > 0) {
            *left -= 1;
        } else if let Some((_, during)) = later.take() {
            drop(later);
            during();
        }
        *self.now.lock().unwrap()
    }

    fn pause(&self, _: Duration, _: Option<&CancelToken>) {}
}

struct Desk {
    server: Server,
    clock: Arc<Still>,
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
        let clock = Arc::new(Still::default());
        config.clock = clock.clone();
        let session = Session::read("session").unwrap();
        let generator = ArtCraftAccount::new(config).unwrap().generator(&session, &records);
        Self { server, clock, trouble, folder, generator, records }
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

    /// A press that is stopped while another window has the change lock. Returns the record that stays.
    fn stopped_while_the_lock_is_held(&self) -> PathBuf {
        let (approval, cancel) = (self.approval(), CancelToken::new());
        let stop = cancel.clone();
        *self.trouble.during.lock().unwrap() = Some(Box::new(move || stop.cancel()));
        *self.records.disk.change_held.lock().unwrap() = vec![FOR_LONG; 2];
        assert_eq!(self.generator.submit(approval, &cancel).unwrap_err(), NotSent::Cancelled);
        let mut left = self.files("json");
        assert_eq!(left.len(), 1, "the file stays while the other window has the lock");
        left.remove(0)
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

#[cfg(windows)]
#[test]
fn only_the_person_can_use_the_records_and_their_folders() {
    use craft_owner_only::{current_user_sid, foreign_access, sddl_of};
    let desk = Desk::new(|_| {});
    desk.ready();
    let (top, me) = (desk.folder.path().join("records"), current_user_sid().unwrap());
    let record = desk.files("json").remove(0);
    let folders = record.ancestors().skip(1).take_while(|dir| dir.starts_with(&top));
    let private: Vec<&Path> = std::iter::once(record.as_path()).chain(folders).collect();
    assert!(private.len() > 1 && private.contains(&top.as_path()), "{private:?}");
    for path in private {
        let sddl = sddl_of(path).unwrap();
        assert_eq!(foreign_access(&sddl, &me), None, "{}: {sddl}", path.display());
    }
}

/// In a folder whose access control list gives every new file and folder an entry, the records and their folders get none.
#[cfg(target_os = "macos")]
#[test]
fn the_records_and_their_folders_get_no_access_control_list() {
    let desk = Desk::new(|_| {});
    let shared = desk.folder.path();
    let entry = "everyone allow read,file_inherit,directory_inherit";
    let chmod = std::process::Command::new("/bin/chmod").args(["+a", entry]).arg(shared).output().unwrap();
    assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
    desk.ready();
    let top = shared.join("records");
    let record = desk.files("json").remove(0);
    let folders: Vec<&Path> = record.ancestors().skip(1).take_while(|dir| dir.starts_with(&top)).collect();
    assert!(folders.contains(&top.as_path()), "{folders:?}");
    for path in std::iter::once(record.as_path()).chain(folders) {
        assert!(!craft_owner_only::has_access_list(path).unwrap(), "{}", path.display());
    }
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
fn a_press_that_is_no_longer_good_when_the_connection_is_open_sends_nothing() {
    type Change = fn(&CancelToken, &Records, &Still);
    let changes: [(NotSent, Change); 3] = [
        (NotSent::Cancelled, |cancel, _, _| cancel.cancel()),
        (NotSent::NoPermission, |_, records, _| records.forbid().unwrap()),
        (NotSent::ApprovalTooOld, |_, _, clock| *clock.now.lock().unwrap() = Duration::from_secs(61)),
    ];
    for (expected, change) in changes {
        let desk = Desk::new(|_| {});
        desk.records.allow(Permission::Always, std::time::SystemTime::now(), Actor::Person).unwrap();
        let approval = desk.quote().approve("A red fox", None, Actor::Person).unwrap();
        let cancel = CancelToken::new();
        let (stop, records, clock) = (cancel.clone(), desk.records.clone(), Arc::clone(&desk.clock));
        *desk.trouble.during.lock().unwrap() = Some(Box::new(move || {
            let theirs = Arc::clone(&clock);
            // Once the record is written, the first look at the clock comes before the connection is opened.
            *clock.later.lock().unwrap() = Some((1, Box::new(move || change(&stop, &records, &theirs))));
        }));
        assert_eq!(desk.generator.submit(approval, &cancel).unwrap_err(), expected);
        assert!(desk.clock.later.lock().unwrap().is_none(), "{expected:?}: the clock was asked again");
        let list = desk.records.jobs().unwrap();
        assert_eq!((desk.paid(), list.jobs.len(), list.unreadable), (0, 0, 0), "{expected:?}");
        assert!(desk.after_a_restart().is_empty(), "{expected:?}: no record asks a question later");
        desk.started();
        assert_eq!(desk.paid(), 1, "{expected:?}");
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
    *desk.records.disk.change_held.lock().unwrap() = vec![FOR_LONG];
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

#[cfg(unix)]
#[test]
fn a_named_pipe_in_place_of_a_job_lock_is_not_waited_for() {
    let desk = Desk::new(|_| {});
    desk.ready();
    let record = desk.files("json").remove(0);
    let lock = record.with_file_name(format!("{}.lock", "a".repeat(32)));
    let left = record.with_file_name(craft_atomic::temp_name(&format!("{}.json", "a".repeat(32))));
    fs::write(&left, "A red fox").unwrap();
    assert!(std::process::Command::new("mkfifo").arg(&lock).status().unwrap().success());
    // The calls run in a thread, so that an open that waits fails the test instead of holding up the run.
    let (sender, erased) = std::sync::mpsc::channel();
    let at = folders(desk.folder.path());
    std::thread::spawn(move || {
        let records = Records::open(&at, &mira()).unwrap();
        let _ = sender.send(records.erase().map_err(|error| error.kind));
    });
    let erased = erased.recv_timeout(Duration::from_secs(60)).expect("the open waited for the named pipe");
    assert_eq!(erased.unwrap_err(), ErrorKind::Storage);
    assert!(left.exists());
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
fn erasing_keeps_a_deleted_record_whose_picture_another_window_found() {
    // The picture is still being made, or it is finished and private.
    for (stage, private, left) in [(Stage::Started, Privacy::NotYet, 1), (Stage::Saved, Privacy::Private, 0)] {
        let desk = Desk::new(|_| {});
        let file = desk.stopped_while_the_lock_is_held();
        let asks = Record::from_json(&fs::read(&file).unwrap()).unwrap();
        let is_saved = stage == Stage::Saved;
        let (media, picture) = (is_saved.then(|| "m_1".to_owned()), is_saved.then(|| PathBuf::from("picture.png")));
        let theirs = Record { stage, private, job: Some("job_1".to_owned()), media, file: picture, ..asks };
        fs::write(&file, theirs.to_json()).unwrap();
        assert!(Record::from_json(&fs::read(&file).unwrap()).as_ref() == Some(&theirs), "{stage:?} is a whole record");
        assert!(desk.records.disk.record(&theirs.id).unwrap().is_none(), "it counts as deleted here");
        assert_eq!(desk.records.erase().unwrap(), left, "{stage:?}");
        assert_eq!(file.exists(), left == 1, "{stage:?}");
        let kept = desk.records.disk.record(&theirs.id).unwrap();
        assert_eq!(kept.map(|kept| (kept.record.stage, kept.unsaved)), (left == 1).then_some((stage, false)));
    }
}

#[test]
fn a_deleted_record_whose_picture_another_window_found_holds_up_the_next_press() {
    let desk = Desk::new(|_| {});
    let file = desk.stopped_while_the_lock_is_held();
    let asks = Record::from_json(&fs::read(&file).unwrap()).unwrap();
    let theirs = Record { stage: Stage::Started, waiting: true, job: Some("job_1".to_owned()), ..asks };
    fs::write(&file, theirs.to_json()).unwrap();
    // The other window has the change lock during the whole press, so the press cannot take the deletion back.
    *desk.records.disk.change_held.lock().unwrap() = vec![FOR_LONG; 200];
    assert_eq!(desk.press().unwrap_err(), NotSent::Busy);
    assert_eq!(desk.paid(), 0);
}

#[test]
fn a_record_that_another_window_may_be_changing_is_deleted_by_a_later_call() {
    let desk = Desk::new(|_| {});
    let left = desk.stopped_while_the_lock_is_held();
    assert_eq!(*desk.records.disk.change_waited.lock().unwrap(), LOCK_WAITS, "it waits for as long as a call can");
    assert!(left.with_extension("lock").exists(), "the lock file of the job stays too");
    assert!(desk.records.jobs().unwrap().jobs.is_empty(), "it counts as deleted here");

    // The next press deletes it first.
    let next = desk.started();
    assert!(!left.exists() && !left.with_extension("lock").exists());
    assert_eq!(*desk.trouble.deleted_alone.lock().unwrap(), [true]);
    assert_eq!(desk.after_a_restart().iter().map(|job| &job.id).collect::<Vec<_>>(), [&next.id]);
}

#[test]
fn a_record_that_waits_to_be_deleted_is_kept_when_another_window_found_its_picture() {
    let desk = Desk::new(|_| {});
    let left = desk.stopped_while_the_lock_is_held();
    let asks = Record::from_json(&fs::read(&left).unwrap()).unwrap();
    let theirs = Record { stage: Stage::Started, job: Some("job_1".to_owned()), ..asks };
    fs::write(&left, theirs.to_json()).unwrap();
    // The file is not given for a moment, and the call waits for what it says.
    *desk.records.disk.reads_refused.lock().unwrap() = 3;
    desk.records.disk.write_newer();
    let kept = desk.records.disk.known(&theirs.id).unwrap();
    assert_eq!((kept.record.stage, kept.unsaved), (Stage::Started, false));
}

#[test]
fn a_change_that_could_not_be_written_does_not_bring_back_a_request_that_another_window_deleted() {
    // With a job, the paid picture may be known only here. Without the file alone, no window deleted it, so
    // the question stays open.
    for (has_job, by_a_window, stop_again) in [(false, true, false), (true, true, false), (false, false, false), (false, true, true)] {
        let stays = has_job || !by_a_window;
        let desk = Desk::new(|_| {});
        let disk = &desk.records.disk;
        let started = disk.known(&desk.started().id).unwrap().record;
        let file = desk.files("json").remove(0);
        if !has_job {
            fs::write(&file, Record { stage: Stage::Sending, job: None, ..started.clone() }.to_json()).unwrap();
        }
        desk.trouble.full.store(true, Ordering::SeqCst);
        desk.records.stop_waiting(&started.id).unwrap();
        assert!(disk.known(&started.id).unwrap().unsaved, "the change is only in memory");

        fs::remove_file(&file).unwrap();
        if stop_again {
            desk.records.stop_waiting(&started.id).unwrap();
        }
        if by_a_window {
            fs::remove_file(file.with_extension("lock")).unwrap();
        }
        assert_eq!(desk.records.job(&started.id).unwrap().is_some(), stays);
        assert_eq!(desk.records.jobs().unwrap().jobs.len(), usize::from(stays));
        assert_eq!(desk.records.stop_waiting(&started.id).is_ok(), stays);

        desk.trouble.full.store(false, Ordering::SeqCst);
        disk.write_newer();
        assert_eq!(file.exists(), stays, "has a job: {has_job}, deleted by a window: {by_a_window}");
        assert_eq!(desk.records.jobs().unwrap().jobs.len(), usize::from(stays));
        match desk.press() {
            Err(NotSent::Unanswered(open)) => assert!(!has_job && !by_a_window && open == started.id),
            next => assert!(by_a_window && matches!(next, Ok(Submitted::Started(_)))),
        }
    }
}

#[test]
fn a_paid_picture_whose_record_file_was_lost_stays_known_when_it_is_done() {
    let desk = Desk::new(|_| {});
    let disk = &desk.records.disk;
    let started = disk.known(&desk.started().id).unwrap().record;
    let file = desk.files("json").remove(0);
    desk.trouble.full.store(true, Ordering::SeqCst);
    desk.records.stop_waiting(&started.id).unwrap();
    fs::remove_file(&file).unwrap();
    // The first change finds no file, and the second one ends the job.
    desk.records.stop_waiting(&started.id).unwrap();
    let failed = disk.change(&started.id, |record| {
        record.stage = Stage::Failed;
        Ok(())
    });
    assert!(failed.unwrap().unsaved);
    assert!(desk.records.job(&started.id).unwrap().is_some());

    desk.trouble.full.store(false, Ordering::SeqCst);
    disk.write_newer();
    assert!(file.exists() && !disk.known(&started.id).unwrap().unsaved);
}

#[test]
fn a_lock_on_a_job_does_not_bring_back_a_request_that_another_window_deleted() {
    for soon in [false, true] {
        let desk = Desk::new(|_| {});
        let disk = &desk.records.disk;
        let started = disk.known(&desk.started().id).unwrap().record;
        let file = desk.files("json").remove(0);
        fs::write(&file, Record { stage: Stage::Sending, job: None, ..started.clone() }.to_json()).unwrap();
        desk.trouble.full.store(true, Ordering::SeqCst);
        desk.records.stop_waiting(&started.id).unwrap();
        desk.trouble.full.store(false, Ordering::SeqCst);
        fs::remove_file(&file).unwrap();
        fs::remove_file(file.with_extension("lock")).unwrap();

        if soon {
            let refused = desk.records.allow_new_try(&started.id, Actor::Person).unwrap_err();
            assert_eq!(refused.kind, ErrorKind::Gone);
            assert!(!file.with_extension("lock").exists());

            let refused = desk.records.allow_new_try(&started.id, Actor::Person).unwrap_err();
            assert_eq!(refused.kind, ErrorKind::Gone);
            assert!(!file.with_extension("lock").exists());
        } else {
            assert!(disk.lock_job(&started.id).is_ok());
            assert!(file.with_extension("lock").exists(), "the lock creates its file");
        }
        disk.write_newer();
        assert!(!file.exists(), "waits for the lock: {soon}");
        assert!(desk.records.jobs().unwrap().jobs.is_empty());
    }
}

#[test]
fn a_record_is_deleted_when_there_can_be_no_lock() {
    let desk = Desk::new(|_| {});
    let record = desk.records.disk.known(&desk.started().id).unwrap().record;
    let folder = tempfile::tempdir().unwrap();
    let disk = Records::open(&folders(folder.path()), &mira()).unwrap().disk;
    assert!(disk.lock_sending().is_ok(), "this makes the folder");
    disk.create(&record).unwrap();
    // A folder in the place of the lock file cannot be opened as one.
    let file = files(folder.path(), "json").remove(0);
    fs::create_dir(file.with_file_name("change.lock")).unwrap();
    assert!(matches!(disk.lock_change(&mut LockTime::new()), Err(NoLock::Failed(_))));
    disk.delete(&record.id);
    assert!(!file.exists(), "no other window has the lock");
}

#[test]
fn a_record_that_was_deleted_without_the_lock_and_is_written_back_is_deleted_again() {
    // The other window wrote the record back as it was, or with the picture that it found.
    for found in [false, true] {
        let desk = Desk::new(|_| {});
        let disk = &desk.records.disk;
        let started = disk.known(&desk.started().id).unwrap().record;
        let file = desk.files("json").remove(0);
        *disk.change_failed.lock().unwrap() = u32::MAX;
        disk.delete(&started.id);
        assert!(!file.exists(), "no try could open the lock file");

        *disk.change_failed.lock().unwrap() = 10;
        disk.write_newer();
        assert_eq!(*disk.change_failed.lock().unwrap(), 9, "the lock is asked for once while the file is gone");
        *disk.change_failed.lock().unwrap() = 0;
        *disk.change_held.lock().unwrap() = vec![FOR_LONG];
        disk.write_newer();
        assert!(disk.change_held.lock().unwrap().is_empty(), "the lock was asked for");
        assert!(disk.change_waited.lock().unwrap().is_zero(), "nothing is waited for while the file is gone");

        let theirs = if found { started.clone() } else { Record { stage: Stage::Sending, job: None, ..started.clone() } };
        fs::write(&file, theirs.to_json()).unwrap();
        assert!(disk.record(&started.id).unwrap().is_none(), "it counts as deleted here");
        disk.write_newer();
        assert_eq!(file.exists(), found);
        assert!(disk.record(&started.id).unwrap().map(|kept| kept.record) == found.then_some(theirs), "found: {found}");
    }
}

#[test]
fn a_lock_file_that_cannot_be_opened_for_a_moment_is_opened_again() {
    let desk = Desk::new(|_| {});
    let disk = &desk.records.disk;
    let record = disk.known(&desk.started().id).unwrap().record;
    let file = desk.files("json").remove(0);
    // Another window has the lock all the while, which shows only when the file can be opened.
    *disk.change_failed.lock().unwrap() = 3;
    *disk.change_held.lock().unwrap() = vec![FOR_LONG; 2];
    disk.delete(&record.id);
    assert!(file.exists(), "nothing is deleted while the other window has the lock");
    assert!(disk.record(&record.id).unwrap().is_none(), "it counts as deleted here");

    disk.keep(Record { waiting: !record.waiting, ..record.clone() });
    *disk.change_failed.lock().unwrap() = 3;
    disk.write_newer();
    let kept = disk.known(&record.id).unwrap();
    assert_eq!((kept.record.waiting, kept.unsaved), (!record.waiting, false));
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
    let calls: [fn(&Records, &JobId); 6] = [
        |records, _| records.disk.write_newer(),
        |records, _| {
            // The other window has the lock at the last of the tries, and the file is in use after that too.
            *records.disk.change_held.lock().unwrap() = [vec![FREE; 49], vec![FOR_LONG]].concat();
            *records.disk.reads_refused.lock().unwrap() = 51;
            records.disk.write_newer();
        },
        |records, _| {
            // It has the lock for a second time, right before the last of the tries.
            *records.disk.change_held.lock().unwrap() = [vec![FREE, FOR_LONG], vec![FREE; 47], vec![FOR_LONG]].concat();
            *records.disk.reads_refused.lock().unwrap() = 49;
            records.disk.write_newer();
        },
        |records, _| {
            // After the refused locks, only the last of the 50 new reads gets the file.
            *records.disk.change_held.lock().unwrap() = vec![FREE, FOR_LONG, FOR_LONG];
            *records.disk.reads_refused.lock().unwrap() = 1 + 49;
            records.disk.write_newer();
        },
        |records, id| records.stop_waiting(id).unwrap(),
        |records, id| {
            *records.disk.change_held.lock().unwrap() = [vec![FREE; 48], vec![FOR_LONG]].concat();
            *records.disk.reads_refused.lock().unwrap() = 50;
            records.stop_waiting(id).unwrap();
        },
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
    let refuse = |reads, locks: &[Duration]| {
        *disk.reads_refused.lock().unwrap() = reads;
        *disk.change_held.lock().unwrap() = locks.to_vec();
    };
    // Another window can have the lock at the first try too. With the last ones the lock is not free at any
    // later try.
    let cases = [
        ([vec![FOR_LONG; 1], vec![FREE]], false),
        ([vec![FOR_LONG; 3], vec![FREE]], false),
        ([vec![FREE], vec![FOR_LONG; 1]], false),
        ([vec![FREE], vec![FOR_LONG; 3]], false),
        ([vec![FREE], vec![FOR_LONG; 200]], true),
    ];
    let cases = cases.map(|(locks, unsaved)| (locks.concat(), unsaved));
    for (locks, unsaved) in &cases {
        fs::write(&file, &older).unwrap();
        disk.keep(answered.clone());
        refuse(1000, locks);
        disk.write_newer();
        let asked = locks.len() - disk.change_held.lock().unwrap().len();
        assert_eq!(asked < locks.len(), *unsaved, "asked {asked} times");
        refuse(0, &[]);
        let kept = disk.known(&id).unwrap();
        assert_eq!((kept.record.stage, kept.unsaved), (Stage::Started, *unsaved), "asked {asked} times");
        assert_eq!(fs::read_to_string(&file).unwrap() == older, *unsaved, "nothing is written without the lock");
    }
    disk.write_newer();
    assert!(fs::read_to_string(&file).unwrap().contains("job_1"), "the next call writes it");

    // A change asks for the lock again too, also when the file is given while the lock is refused at once.
    for (locks, unsaved) in &cases {
        let wait = |record: &mut Record| {
            record.waiting = true;
            Ok(())
        };
        disk.change(&id, wait).unwrap();
        refuse(3, locks);
        desk.records.stop_waiting(&id).unwrap();
        refuse(0, &[]);
        let kept = disk.known(&id).unwrap();
        assert_eq!((kept.record.waiting, kept.unsaved), (false, *unsaved), "{} locks", locks.len());
    }
}

/// No other window has the change lock.
const FREE: Duration = Duration::ZERO;
/// Another window has it for most of one wait. Two of these leave half a wait, of which the real locks take
/// a part on a slow computer.
const FOR_MOST: Duration = Duration::from_millis(1500);
/// Another window has it for longer than any wait.
const FOR_LONG: Duration = Duration::MAX;

/// Runs `call` while a record's file is never given and another window has the change lock as in `locks`.
/// Returns how long the call waited for the lock.
fn waited(desk: &Desk, locks: &[Duration], call: impl FnOnce()) -> Duration {
    let disk = &desk.records.disk;
    *disk.reads_refused.lock().unwrap() = 1000;
    *disk.change_held.lock().unwrap() = locks.to_vec();
    *disk.change_waited.lock().unwrap() = Duration::ZERO;
    call();
    *disk.reads_refused.lock().unwrap() = 0;
    disk.change_held.lock().unwrap().clear();
    *disk.change_waited.lock().unwrap()
}

#[test]
fn a_call_that_asks_for_the_lock_at_every_try_does_not_wait_for_it_every_time() {
    let desk = Desk::new(|_| {});
    let id = desk.started().id;
    let disk = &desk.records.disk;
    let answered = disk.known(&id).unwrap().record;
    let file = desk.files("json").remove(0);
    let older = Record { stage: Stage::Sending, job: None, ..answered.clone() }.to_json();

    // After two waits there is too little time for a third one. A lock that is free later is still taken.
    let cases = [(vec![FOR_MOST; 2], false), (vec![FOR_MOST; 5], false), (vec![FOR_MOST; 200], true)];
    for (locks, unsaved) in &cases {
        let unsaved = *unsaved;
        fs::write(&file, &older).unwrap();
        disk.keep(answered.clone());
        assert!(waited(&desk, locks, || disk.write_newer()) <= LOCK_WAITS, "{} locks", locks.len());
        assert_eq!(disk.known(&id).unwrap().unsaved, unsaved);
        assert_eq!(fs::read_to_string(&file).unwrap() == older, unsaved, "nothing is written without the lock");
    }
    disk.write_newer();
    assert!(fs::read_to_string(&file).unwrap().contains("job_1"), "the next call writes it");

    // The change is made to the copy in memory, since the file is not given.
    for (locks, unsaved) in &cases {
        let unsaved = *unsaved;
        disk.keep(Record { waiting: true, ..answered.clone() });
        fs::write(&file, &older).unwrap();
        assert!(waited(&desk, locks, || desk.records.stop_waiting(&id).unwrap()) <= LOCK_WAITS, "{} locks", locks.len());
        let kept = disk.known(&id).unwrap();
        assert_eq!((kept.record.waiting, kept.unsaved), (false, unsaved));
        assert_eq!(fs::read_to_string(&file).unwrap() == older, unsaved, "nothing is written without the lock");
    }
}

#[test]
fn a_wait_for_a_lock_is_taken_from_the_time_of_the_call() {
    let desk = Desk::new(|_| {});
    desk.started();
    let theirs = File::create(desk.files("json").remove(0).with_file_name("change.lock")).unwrap();
    theirs.lock().unwrap();
    let mut time = LockTime(Duration::from_millis(20));
    assert!(matches!(desk.records.disk.lock_change(&mut time), Err(NoLock::Held)));
    assert_eq!(time.0, Duration::ZERO);
    drop(theirs);
    assert!(desk.records.disk.lock_change(&mut time).is_ok(), "a free lock needs no time");
}

#[test]
fn old_records_that_another_window_holds_up_are_deleted_at_a_later_start() {
    let desk = Desk::new(|_| {});
    let disk = &desk.records.disk;
    let kept = disk.known(&desk.started().id).unwrap().record;
    let first = desk.files("json").remove(0);
    let month = Duration::from_secs(31 * 24 * 60 * 60);
    for id in ["a", "b", "c", "d"] {
        let id = JobId::parse(&id.repeat(32)).unwrap();
        disk.create(&Record { id: id.clone(), stage: Stage::Refused, removed: true, ..kept.clone() }).unwrap();
        let file = first.with_file_name(format!("{}.json", id.as_str()));
        File::options().write(true).open(file).unwrap().set_modified(std::time::SystemTime::now() - month).unwrap();
    }
    *disk.change_held.lock().unwrap() = vec![FOR_MOST; 4];
    disk.delete_old();
    assert!(*disk.change_waited.lock().unwrap() <= LOCK_WAITS);
    assert_eq!(desk.files("json").len(), 3, "the lock was given for two of the four");
    disk.change_held.lock().unwrap().clear();
    disk.delete_old();
    assert_eq!(desk.files("json").len(), 1);
    assert_eq!(*desk.trouble.deleted_alone.lock().unwrap(), [true; 4]);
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
