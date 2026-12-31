//! What a test needs around the real program: a home of its own, and a host that the program's workers ask
//! for files and for the next step of the stand-in engine. Nothing happens in a worker before the test
//! answers, so no test has to guess how long something takes.

use std::fs::File;
use std::io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use craft_ipc::client::{Client, HelloClient};
use craft_ipc::picture::{Picture, PictureClient, PictureFormat, PictureLayout};
use craft_ipc::{Discovery, ErrorObject, InstanceRecord, RuntimeDir};
use craft_runner::protocol::{Click, Prompt};
use craft_runner::{Program, Runner, RunnerOptions};
use serde_json::{Value, json};
use sidecraft_guard::{Limits, Machine, read_text};

/// Only a test that fails waits this long.
pub const HANG: Duration = Duration::from_secs(60);

pub const RED: [u8; 4] = [255, 0, 0, 255];
pub const CLEAR: [u8; 4] = [0; 4];

/// A request of a worker. The worker waits until the test answers, or until its connection ends.
pub struct Request {
    pub path: String,
    /// The value of the header `Range`.
    pub range: Option<String>,
    stream: TcpStream,
}

impl Request {
    fn read(stream: TcpStream) -> Option<Self> {
        stream.set_read_timeout(Some(HANG)).ok()?;
        let (path, range) = Self::head(&stream)?;
        Some(Self { path, range, stream })
    }

    /// The path and the header `Range` of a request.
    fn head(stream: &TcpStream) -> Option<(String, Option<String>)> {
        let mut lines = BufReader::new(stream.take(16 << 10)).lines();
        let first = lines.next()?.ok()?;
        let path = first.strip_prefix("GET ")?.split(' ').next()?.to_owned();
        let mut range = None;
        for line in lines {
            let line = line.ok()?.to_ascii_lowercase();
            if line.is_empty() {
                return Some((path, range));
            }
            range = line.strip_prefix("range: ").map(str::to_owned).or(range);
        }
        None
    }

    /// Sends `head`, which has a status and headers, and `body`, and closes the connection.
    pub fn send(mut self, head: &str, body: &[u8]) {
        // the worker can have ended already
        let _ = write!(self.stream, "HTTP/1.1 {head}\r\nConnection: close\r\n\r\n");
        let _ = self.stream.write_all(body);
    }

    pub fn answer(self, body: impl AsRef<[u8]>) {
        let body = body.as_ref();
        self.send(&format!("200 OK\r\nContent-Length: {}", body.len()), body);
    }

    /// Waits until the worker has gone.
    pub fn ends_unanswered(mut self) -> bool {
        match self.stream.read(&mut [0; 1]) {
            Ok(n) => n == 0,
            Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
        }
    }
}

pub struct Host {
    pub address: String,
    requests: Receiver<Request>,
    ended: Arc<AtomicBool>,
}

impl Host {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (sender, requests) = sync_channel(16);
        let ended = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&ended);
        std::thread::Builder::new()
            .spawn(move || {
                // the end of the host makes a last connection
                while let Ok((stream, _)) = listener.accept()
                    && !stop.load(Ordering::SeqCst)
                {
                    if let Some(request) = Request::read(stream)
                        && sender.send(request).is_err()
                    {
                        return;
                    }
                }
            })
            .unwrap();
        Self { address, requests, ended }
    }

    /// The next request, which has to be for `path`.
    pub fn next(&self, path: &str) -> Request {
        let request = self.requests.recv_timeout(HANG).unwrap_or_else(|_| panic!("no request for {path}"));
        assert_eq!(request.path, path);
        request
    }

    pub fn has_request(&self) -> bool {
        self.requests.try_recv().is_ok()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address);
    }
}

/// The folder of a user who has nothing yet, and the settings of the program that runs there.
pub struct Home {
    folder: PathBuf,
    settings: OnceLock<Value>,
    pub host: Host,
}

impl Home {
    /// A home whose program is the product.
    pub fn product() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        // the path of a socket can have only 100 bytes, and the folder of a Mac's user is a long one
        let temporary = if cfg!(unix) { "/tmp".into() } else { std::env::temp_dir() };
        let folder = temporary.join(format!("sc-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join(if cfg!(windows) { "Craft" } else { "" })).unwrap();
        let folder = folder.canonicalize().unwrap();
        // Windows puts a prefix before the canonical path that not each program understands
        let folder = folder.to_str().unwrap().trim_start_matches(r"\\?\").into();
        Self { folder, settings: OnceLock::new(), host: Host::start() }
    }

    /// A home whose program has the stand-in engine. `settings` can use the address of the host.
    pub fn new(settings: impl FnOnce(&str) -> Value) -> Self {
        let home = Self::product();
        let address = format!("http://{}", home.host.address);
        let mut settings = settings(&address);
        settings["host"] = address.into();
        home.settings.set(settings).unwrap();
        home
    }

    pub fn env(&self) -> Vec<(String, String)> {
        let folder = self.folder.to_str().unwrap();
        let mut env: Vec<(String, String)> = ["HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "TMPDIR", "LOCALAPPDATA"]
            .map(|name| (name.to_owned(), folder.to_owned()))
            .to_vec();
        env.push(("NO_PROXY".into(), "127.0.0.1".into()));
        if let Some(settings) = self.settings.get() {
            env.push(("SIDECRAFT_STAND_IN".into(), settings.to_string()));
        }
        env
    }

    /// The folder with the records of the programs that run.
    pub fn run_folder(&self) -> PathBuf {
        self.folder.join(if cfg!(windows) { "Craft/run" } else { "craft" })
    }

    fn runtime(&self) -> RuntimeDir {
        RuntimeDir::at(self.run_folder()).unwrap()
    }

    /// The folder where the program keeps its files.
    pub fn data(&self) -> PathBuf {
        self.folder.join(match std::env::consts::OS {
            "windows" => "SideCraft",
            "macos" => "Library/Application Support/SideCraft",
            _ => "sidecraft",
        })
    }

    /// The program, to be started by the test itself.
    pub fn program(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sidecraft"));
        command.envs(self.env());
        command
    }

    pub fn options(&self) -> RunnerOptions {
        let mut options = RunnerOptions::new("test-app", "1.0.0");
        options.runtime = Some(self.runtime());
        options.program =
            Some(Program { path: env!("CARGO_BIN_EXE_sidecraft").into(), args: Vec::new(), env: self.env() });
        options.progress_interval = Duration::from_millis(5);
        options
    }

    /// An app that starts the program with its first job.
    pub fn app(&self) -> Runner {
        Runner::new(self.options())
    }

    /// The records of the programs that run in this home.
    pub fn records(&self) -> Vec<InstanceRecord> {
        Discovery::scan(&self.runtime()).unwrap()
    }

    /// An app that sends its own messages. Starts the program.
    pub fn wire(&self) -> Wire {
        let app = self.app();
        app.start().wait(HANG).unwrap().unwrap();
        // `app` ends here, and the program goes on for this one
        Wire::connect(&self.runtime())
    }

    /// Waits until no program runs in this home. The program has the lock for as long as it runs.
    pub fn wait_for_end(&self) {
        let Ok(lock) = File::options().write(true).open(self.data().join("lock")) else { return };
        let (sender, ended) = sync_channel(1);
        std::thread::Builder::new()
            .spawn(move || {
                let locked = lock.lock();
                let _ = lock.unlock();
                let _ = sender.send(locked);
            })
            .unwrap();
        ended.recv_timeout(HANG).expect("the program did not end").unwrap();
    }

    pub fn log(&self) -> String {
        read_text(&self.data().join("log.txt"), 1 << 20).unwrap()
    }

    /// What the crashes that are not panics left.
    pub fn crashes(&self) -> String {
        let files = std::fs::read_dir(self.data()).unwrap().map(|entry| entry.unwrap().path());
        let crash = |path: &PathBuf| path.file_name().unwrap().to_str().unwrap().starts_with("crash-");
        files.filter(crash).map(|path| read_text(&path, 1 << 20).unwrap()).collect()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.wait_for_end();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// An app that sends its own messages.
pub struct Wire {
    client: Client,
    pub record: InstanceRecord,
}

impl Wire {
    /// Connects to the program that runs already.
    pub fn connect(runtime: &RuntimeDir) -> Self {
        let record = Discovery::scan(runtime).unwrap().pop().unwrap();
        let mut client = Client::connect(&record).unwrap();
        let identity = HelloClient {
            app: "wire-app".into(),
            app_version: "1.0.0".into(),
            pid: std::process::id(),
            instance: craft_ipc::random_uuid().unwrap(),
            protocol_min: 1,
            protocol_max: 1,
        };
        client.hello(&identity).unwrap();
        let mut wire = Self { client, record };
        wire.call("runner.capabilities", json!({"protocol": {"min": 1, "max": 1}})).unwrap();
        wire
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, ErrorObject> {
        self.client.call_reply(method, params, HANG).unwrap()
    }

    /// The code of the error that the request gets.
    pub fn refused(&mut self, method: &str, params: Value) -> String {
        self.call(method, params).unwrap_err().code
    }

    /// Announces a picture of 2 by 1 pixels.
    pub fn open(&mut self) -> String {
        self.client.picture_open(&layout(), HANG).unwrap().unwrap()
    }

    /// Announces a picture as soon as the program has the memory for it.
    pub fn open_when_there_is_space(&mut self) {
        let start = std::time::Instant::now();
        while start.elapsed() < HANG {
            if self.client.picture_open(&layout(), HANG).unwrap().is_ok() {
                return;
            }
        }
        panic!("the program has no memory for the picture");
    }

    /// The code of the error for one more picture.
    pub fn refused_picture(&mut self) -> String {
        self.client.picture_open(&layout(), HANG).unwrap().unwrap_err().code
    }

    /// Sends a picture of 2 by 1 pixels.
    pub fn picture(&mut self) -> String {
        let ticket = self.open();
        let picture = Picture::new(layout(), pixels()).unwrap();
        let mut bulk = PictureClient::attach(&self.record, &ticket, HANG).unwrap();
        bulk.send(&picture, &AtomicBool::new(false)).unwrap().unwrap();
        ticket
    }

    pub fn close(&mut self, ticket: &str) {
        self.client.picture_close(ticket, HANG).unwrap().unwrap();
    }

    /// Starts a job on a picture.
    pub fn start(&mut self, ticket: &str) -> Result<String, ErrorObject> {
        let params = json!({"job": "segment", "picture": ticket, "prompt": {"description": "a thing"}});
        self.call("job.start", params).map(|job| job["id"].as_str().unwrap().to_owned())
    }

    pub fn cancel(&mut self, job: &str) {
        self.call("job.cancel", json!({"id": job})).unwrap();
    }

    pub fn state(&mut self, job: &str) -> String {
        self.call("job.progress", json!({"id": job})).unwrap()["state"].as_str().unwrap().to_owned()
    }

    /// Repeats a request until its answer is one that the test waits for.
    pub fn until(
        &mut self,
        method: &str,
        params: Value,
        wanted: impl Fn(&Result<Value, ErrorObject>) -> bool,
    ) -> Result<Value, ErrorObject> {
        let start = std::time::Instant::now();
        while start.elapsed() < HANG {
            let answer = self.call(method, params.clone());
            if wanted(&answer) {
                return answer;
            }
        }
        panic!("{method} does not give the expected answer");
    }

    /// The progress of a job after it has ended.
    pub fn ended(&mut self, job: &str) -> Value {
        let ended = |answer: &Result<Value, ErrorObject>| {
            answer.as_ref().is_ok_and(|progress| progress["state"] != "waiting" && progress["state"] != "running")
        };
        self.until("job.progress", json!({"id": job}), ended).unwrap()
    }

    /// The text of a job that failed.
    pub fn failure(&mut self, job: &str) -> String {
        let progress = self.ended(job);
        assert_eq!(progress["state"], "failed");
        progress["error"].as_str().unwrap().to_owned()
    }

    /// Starts to install a model.
    pub fn install(&mut self, model: &str) -> String {
        self.call("model.install", json!({"model": model})).unwrap()["id"].as_str().unwrap().to_owned()
    }

    /// The mask of a job that is done.
    pub fn mask(&self, ticket: &str, job: &str) -> Result<Vec<u8>, String> {
        let mask = PictureLayout::packed(2, 1, PictureFormat::Gray8).unwrap();
        let mut bulk = PictureClient::attach(&self.record, ticket, HANG).unwrap();
        bulk.result(job, &mask, &AtomicBool::new(false)).unwrap().map(Picture::into_pixels)
    }
}

fn layout() -> PictureLayout {
    PictureLayout::packed(2, 1, PictureFormat::Rgba8Premul).unwrap()
}

/// A red pixel and a transparent one.
pub fn pixels() -> Vec<u8> {
    [RED, CLEAR].concat()
}

/// A click on the pixel `x` of the first row.
pub fn click(x: f32) -> Prompt {
    Prompt::Clicks(vec![Click::include(x, 0.0)])
}

/// Limits for a program that a test starts itself.
pub fn limits() -> Limits {
    fn machine() -> Option<Machine> {
        None
    }
    Limits { time: HANG, quiet: HANG, process: 2_000_000_000, device: 0, computer: u64::MAX, machine }
}
