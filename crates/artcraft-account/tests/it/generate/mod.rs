//! Making pictures against a stand-in service that counts the paid requests.
mod candidates;
mod files;
mod follow;
mod models;
mod records;
mod send;

use crate::fake::{CHECK, CREDITS, SESSION, TestClock, json, signed_in};
use crate::library::{file, png};
use crate::server::{Recorded, Reply, Server};
use crate::stores::TestStore;
use craft_artcraft_account::generate::{
    Actor, Advanced, Approval, Folders, Generator, Job, JobId, JobState, ModelId, NotSent, Permission, Quote, Records, Settings, Shape, Size,
    Submitted,
};
use craft_artcraft_account::{Account, AccountConfig, ArtCraftAccount, CancelToken, Error, Session};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const GENERATE: &str = "/v1/omni_gen/generate/image";
const MODELS: &str = "/v1/omni_gen/models/image?catalog_version=3";
const COST: &str = "/v1/omni_gen/cost/image";
const JOB: &str = "/v1/jobs/job/needle_job";
const PRIVATE: &str = "/v1/media_files/visibility/needle_media";
const RECENT: &str = "/v1/jobs/session";
const FILE: &str = "/needle/file.png";
/// An identifier for a record that a test writes.
const ID: &str = "00000000000000000000000000000001";

type Answer = Arc<dyn Fn(&Recorded) -> Option<Reply> + Send + Sync>;

/// A service, a folder and a generator for the account `user_1`.
pub struct Studio {
    pub server: Server,
    pub clock: Arc<TestClock>,
    folder: Arc<tempfile::TempDir>,
    account: ArtCraftAccount,
    pub records: Records,
    pub generator: Generator,
    answer: Arc<Mutex<Answer>>,
}

fn mira() -> Account {
    Account::new("user_1", "mira")
}

fn settings() -> Settings {
    Settings { model: ModelId::new("nano_banana_3"), shape: Shape::Square, size: Size::OneK }
}

fn session() -> Session {
    Session::load(&TestStore::holding(Some(SESSION))).unwrap().unwrap()
}

impl Studio {
    pub fn new() -> Self {
        Self::with(|_| {})
    }

    fn with(change: impl FnOnce(&mut AccountConfig)) -> Self {
        let answer: Arc<Mutex<Answer>> = Arc::new(Mutex::new(Arc::new(|_| None)));
        let first = Arc::clone(&answer);
        let server = Server::start(move |request| {
            // An answer can make other requests, so the lock is free while it runs.
            let answer = Arc::clone(&first.lock().unwrap());
            answer(request).unwrap_or_else(|| usual(request))
        });
        let clock = Arc::new(TestClock::default());
        let mut config = AccountConfig::new(server.url.as_str());
        config.clock = clock.clone();
        change(&mut config);
        let folder = Arc::new(tempfile::tempdir().unwrap());
        let account = ArtCraftAccount::new(config).unwrap();
        let records = Records::open(&folders(folder.path()), &mira()).unwrap();
        let generator = account.generator(&session(), &records);
        Self { server, clock, folder, account, records, generator, answer }
    }

    /// Gives `answer` where it has one from now on, and the usual answer elsewhere.
    pub fn answer(&self, answer: impl Fn(&Recorded) -> Option<Reply> + Send + Sync + 'static) {
        *self.answer.lock().unwrap() = Arc::new(answer);
    }

    /// Always gives `answer` for `path`, and the usual answer elsewhere.
    fn always(&self, path: &'static str, answer: impl Fn() -> Reply + Send + Sync + 'static) {
        self.answer(move |request| (request.path == path).then(&answer));
    }

    /// A generator that knows nothing of what was tried, as after a start of the app.
    fn restarted(&self) -> Generator {
        self.account.generator(&session(), &self.records_of(&mira()))
    }

    fn records_of(&self, account: &Account) -> Records {
        Records::open(&folders(self.folder.path()), account).unwrap()
    }

    fn quote(&self) -> Quote {
        self.generator.quote(&settings(), &CancelToken::new()).unwrap()
    }

    pub fn approval(&self) -> Approval {
        self.quote().approve("A red fox", Some(Permission::Once), Actor::Person).unwrap()
    }

    fn submit(&self, approval: Approval) -> Result<Submitted, NotSent> {
        self.generator.submit(approval, &CancelToken::new())
    }

    fn press(&self) -> Result<Submitted, NotSent> {
        self.submit(self.approval())
    }

    pub fn started(&self) -> Job {
        match self.press().unwrap() {
            Submitted::Started(job) => job,
            other => panic!("{other:?}"),
        }
    }

    fn advance(&self, id: &JobId) -> Result<Advanced, Error> {
        self.generator.advance(id, &CancelToken::new())
    }

    fn follow(&self, id: &JobId) -> Job {
        self.generator.follow(id, &CancelToken::new(), &mut |_| {}).unwrap()
    }

    fn asked(&self, path: &str) -> usize {
        self.server.recorded().iter().filter(|request| request.path == path).count()
    }

    fn paid(&self) -> usize {
        self.asked(GENERATE)
    }

    fn requests_to(&self, path: &str) -> Vec<Recorded> {
        self.server.recorded().into_iter().filter(|request| request.path == path).collect()
    }

    /// The folder with the records of `user_1`.
    fn dir(&self) -> PathBuf {
        self.records.set_low_told("2026-12-23").unwrap();
        let mut dirs = std::fs::read_dir(self.folder.path().join("records")).unwrap();
        dirs.next().unwrap().unwrap().path()
    }

    /// Writes a record as it stands on the disk after a crash.
    fn write(&self, change: Value) -> JobId {
        let mut record = record();
        record.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let id = record["id"].as_str().unwrap().to_owned();
        std::fs::write(self.dir().join(format!("{id}.json")), record.to_string()).unwrap();
        JobId::parse(&id).unwrap()
    }

    /// The record on the disk.
    fn read(&self, id: &JobId) -> Value {
        serde_json::from_slice(&std::fs::read(self.dir().join(format!("{}.json", id.as_str()))).unwrap()).unwrap()
    }

    /// From the first question for `path` on, the record of `id` cannot be read. The result undoes that
    /// and has to be called. `answer` is given for `path`, and the usual answer elsewhere.
    fn unreadable_during(&self, id: &JobId, path: &'static str, answer: fn() -> Option<Reply>) -> impl FnOnce() {
        let file = self.dir().join(format!("{}.json", id.as_str()));
        let whole = Arc::new(Mutex::new(None));
        let (theirs, kept) = (file.clone(), Arc::clone(&whole));
        self.answer(move |request| {
            if request.path != path {
                return None;
            }
            let bytes = std::fs::read(&theirs).unwrap();
            std::fs::write(&theirs, "{").unwrap();
            kept.lock().unwrap().get_or_insert(bytes);
            answer()
        });
        move || std::fs::write(file, whole.lock().unwrap().take().unwrap()).unwrap()
    }

    fn state(&self, id: &JobId) -> JobState {
        self.records.job(id).unwrap().unwrap().state
    }

    fn pictures(&self) -> Vec<PathBuf> {
        files_in(&self.folder.path().join("pictures"))
    }
}

fn folders(at: &Path) -> Folders {
    Folders { records: at.join("records"), pictures: at.join("pictures") }
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().map(|entry| entry.unwrap().path()) {
        if entry.is_dir() { found.extend(files_in(&entry)) } else { found.push(entry) }
    }
    found.sort();
    found
}

/// A request whose answer never came.
fn record() -> Value {
    json!({
        "version": 1, "id": ID, "account": "user_1", "pressed_at": crate::fake::START,
        "model": "nano_banana_3", "model_name": "Three", "shape": "square", "size": "one_k",
        "description": "A red fox", "price": 5, "balance": 512,
        "stage": "sending", "job": null, "media": null, "file": null,
        "failure": null, "save_problem": null, "private": "not_yet",
        "missing_since": null, "waiting": true, "removed": false,
    })
}

fn model(id: &str) -> Value {
    json!({
        "model": id,
        "full_name": "Three",
        "text_prompt_supported": true,
        "aspect_ratio_options": ["auto", "square", "wide_sixteen_by_nine"],
        "aspect_ratio_default": "square",
        "resolution_options": ["one_k", "two_k"],
        "resolution_default": "one_k",
    })
}

fn model_list(models: &[Value]) -> Reply {
    json(&json!({ "success": true, "models": models, "providers": [] }).to_string())
}

fn price(credits: u64) -> Reply {
    json(&json!({ "success": true, "cost_in_credits": credits, "is_free": false, "is_unlimited": false }).to_string())
}

/// A job as ArtCraft describes it. A finished one has its picture on the same server.
fn job(status: Value, result: Value) -> Reply {
    json(&json!({ "success": true, "state": { "job_token": "needle_job", "status": status, "maybe_result": result } }).to_string())
}

fn making(percent: u64) -> Reply {
    job(json!({ "status": "started", "progress_percentage": percent }), Value::Null)
}

fn finished(address: &str) -> Reply {
    let result = json!({ "entity_type": "media_file", "entity_token": "needle_media", "media_links": { "cdn_url": address } });
    job(json!({ "status": "complete_success", "progress_percentage": 100 }), result)
}

fn usual(request: &Recorded) -> Reply {
    match request.path.as_str() {
        CHECK if request.header("session") == Some(SESSION) => signed_in("mira"),
        MODELS => model_list(&[model("nano_banana_2p1"), model("nano_banana_3")]),
        COST => price(5),
        CREDITS => json(r#"{"success":true,"free_credits":0,"monthly_credits":312,"banked_credits":200,"sum_total_credits":512}"#),
        GENERATE => json(r#"{"success":true,"inference_job_token":"needle_job"}"#),
        JOB => finished(&format!("http://{}{FILE}", request.header("host").unwrap())),
        FILE => file(&png(4, 4)),
        PRIVATE => json(r#"{"success":true}"#),
        RECENT => json(r#"{"success":true,"jobs":[]}"#),
        _ => crate::fake::status(404),
    }
}
