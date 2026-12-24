//! What happens when a file cannot be written. The file system can be replaced inside this crate only.
use super::disk::FileSystem;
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
}

struct Disk(Arc<Trouble>);

impl AtomicFs for Disk {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        if self.0.full.load(Ordering::SeqCst) { Err(io::ErrorKind::StorageFull.into()) } else { RealFs.create_new(path, permissions) }
    }

    fn sync(&self, file: &File) -> io::Result<()> {
        RealFs.sync(file)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.rename(from, to)
    }

    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.hard_link(from, to)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        RealFs.remove(path)
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        if self.0.forgets.load(Ordering::SeqCst) { Err(io::Error::other("no flush")) } else { RealFs.sync_dir(dir) }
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

    fn approval(&self) -> Approval {
        let settings = Settings { model: ModelId::new("nano_banana_3"), shape: Shape::Square, size: Size::OneK };
        let quote = self.generator.quote(&settings, &CancelToken::new()).unwrap();
        quote.approve("A red fox", Some(Permission::Once), Actor::Person).unwrap()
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
    for trouble in [full, |trouble| &trouble.forgets] {
        let desk = Desk::new(|_| {});
        let approval = desk.approval();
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
