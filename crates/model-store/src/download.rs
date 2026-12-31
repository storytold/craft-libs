//! The installation of a model. A worker process, which is this program with `--download`, gets the files
//! and checks their size and SHA-256. A download that was cut off goes on from where it stopped.

use std::fs::File;
use std::io::{self, Read, Seek as _, SeekFrom, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use sidecraft_guard::{Record, Worker};
use ureq::http::{Response, StatusCode};

use crate::desk::{Desk, Failure, Running};
use crate::lane::{self, ended};
use crate::settings::Settings;
use crate::store::{Model, ModelFile, Store};

/// The argument that makes this program a worker.
pub const ARGUMENT: &str = "--download";

/// The longest list of files, as text.
const LONGEST_HEAD: usize = 256 << 10;
const BLOCK: usize = 64 << 10;
/// The server has to be reached, and has to answer, within this time.
const ANSWER: Duration = Duration::from_secs(30);

/// The kinds of records that a worker gives.
mod kind {
    /// The bytes that are there, 8 bytes.
    pub const THERE: u8 = b't';
    /// Why the files are not complete.
    pub const ERROR: u8 = b'e';
    pub const DONE: u8 = b'd';
}

#[derive(Serialize, Deserialize)]
struct Head {
    https_only: bool,
    files: Vec<ModelFile>,
}

fn failed(text: String) -> Failure {
    Failure { word: "failed", text }
}

/// Downloads a model and makes it an installed one.
pub fn install(desk: &Desk, store: &Store, settings: &Settings, running: &Running, model: &str) -> Result<(), Failure> {
    let model = store.find(model).ok_or_else(|| failed("SideCraft does not have this model.".to_owned()))?;
    if store.is_installed(model) {
        return Ok(());
    }
    let folder = store.prepare(model).map_err(failed)?;
    let total = model.files.iter().fold(0u64, |sum, file| sum.saturating_add(file.bytes));
    let head = Head { https_only: settings.https_only, files: model.files.clone() };
    let limits = settings.download_limits();

    let mut done = false;
    let mut error = None;
    let take = |record: Record| match record.kind {
        kind::THERE => {
            let there = record.bytes.try_into().map_or(0, u64::from_le_bytes);
            desk.share(running.number, (total > 0).then_some(there as f32 / total as f32));
            // another program can fill the disk meanwhile
            if store.is_full() {
                running.stop.store(true, Ordering::Relaxed);
            }
        }
        kind::ERROR => error = Some(String::from_utf8_lossy(&record.bytes).into_owned()),
        kind::DONE => done = true,
        _ => {}
    };
    let input = Box::new(move |to: &mut dyn Write| lane::write_head(to, &head));
    let end = lane::work(ARGUMENT, &folder, running, &limits, input, take);
    if !running.stop.load(Ordering::Relaxed) {
        match ended(desk, running, end, &limits, error, done) {
            Err(failure) if !store.is_full() => return Err(failure),
            // The desk installs the model only if the job is still running.
            Ok(()) if desk.finish(running.number, || finish(store, model).map(|()| None)) => return Ok(()),
            _ => {}
        }
    }
    // the disk is full, or the job was canceled and nobody waits for the rest of the download
    Err(discard(store, model))
}

/// Makes an installed model of the download.
fn finish(store: &Store, model: &Model) -> Result<(), Failure> {
    store.finish(model).map_err(|text| if store.is_full() { discard(store, model) } else { failed(text) })
}

/// Removes the download, and gives the failure for a full disk.
fn discard(store: &Store, model: &Model) -> Failure {
    if let Err(text) = store.discard(model) {
        return failed(text);
    }
    let text = "The disk became full, so the download was stopped and removed.";
    Failure { word: "the disk is full", text: text.to_owned() }
}

/// The worker's side. Its current folder is the one for the download.
pub fn main() -> ExitCode {
    let Some((worker, head)) = Worker::enter_with(|from| lane::read_head::<Head>(from, LONGEST_HEAD)) else {
        return ExitCode::FAILURE;
    };
    let said = match get_all(&worker, &head) {
        Ok(()) => worker.give(kind::DONE, &[]),
        Err(text) => worker.give(kind::ERROR, text.as_bytes()),
    };
    if said.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Tells the server how much is there: after each megabyte, and once a second when the network is slow.
struct Meter<'a> {
    worker: &'a Worker,
    there: u64,
    told: u64,
    at: Instant,
}

impl Meter<'_> {
    fn add(&mut self, bytes: usize) -> io::Result<()> {
        self.there = self.there.saturating_add(bytes as u64);
        if self.there.saturating_sub(self.told) >= 1 << 20 || self.at.elapsed() >= Duration::from_secs(1) {
            self.tell()?;
        }
        Ok(())
    }

    fn tell(&mut self) -> io::Result<()> {
        (self.told, self.at) = (self.there, Instant::now());
        self.worker.give(kind::THERE, &self.there.to_le_bytes())
    }
}

fn agent(https_only: bool) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .https_only(https_only)
        .http_status_as_error(false)
        .user_agent(concat!("SideCraft/", env!("CARGO_PKG_VERSION")))
        .timeout_resolve(Some(ANSWER))
        .timeout_connect(Some(ANSWER))
        .timeout_send_request(Some(ANSWER))
        .timeout_recv_response(Some(ANSWER))
        .build();
    ureq::Agent::new_with_config(config)
}

/// Gets the files. An error is a text for a person.
fn get_all(worker: &Worker, head: &Head) -> Result<(), String> {
    let agent = agent(head.https_only);
    let mut meter = Meter { worker, there: 0, told: 0, at: Instant::now() };
    for file in &head.files {
        if !file.is_valid() {
            return Err("The list of files is not valid.".to_owned());
        }
        get(&agent, file, &mut meter)?;
        meter.tell().map_err(|e| unsaved(&e))?;
    }
    Ok(())
}

fn unsaved(e: &io::Error) -> String {
    format!("The download could not be saved: {}.", e.kind())
}

const CUT_OFF: &str = "The download was cut off. Install the model again to go on from there.";

/// Gets what is missing of one file, and checks it. A file that is wrong is removed.
fn get(agent: &ureq::Agent, file: &ModelFile, meter: &mut Meter) -> Result<(), String> {
    let path = Path::new(&file.name);
    let mut out =
        File::options().create(true).truncate(false).read(true).write(true).open(path).map_err(|e| unsaved(&e))?;
    let mut sum = Sha256::new();
    let mut there = add_up(&mut out, &mut sum, meter).map_err(|e| unsaved(&e))?;
    let wrong = |text: &str| {
        let _ = std::fs::remove_file(path);
        Err(text.to_owned())
    };
    if there < file.bytes {
        let mut request = agent.get(&file.url);
        if there > 0 {
            request = request.header("Range", format!("bytes={there}-"));
        }
        let answer = request.call().map_err(|e| format!("The server could not be reached: {e}."))?;
        match length(&answer, there) {
            Answer::Rest(whole) if whole.is_none_or(|whole| whole == file.bytes) => {}
            Answer::Whole(whole) if whole.is_none_or(|whole| whole == file.bytes) => {
                // the server sends all of it again
                out.set_len(0).and_then(|()| out.seek(SeekFrom::Start(0))).map_err(|e| unsaved(&e))?;
                meter.there = meter.there.saturating_sub(there);
                (there, sum) = (0, Sha256::new());
            }
            Answer::Rest(_) | Answer::Whole(_) => return wrong(WRONG_SIZE),
            Answer::Other(status) if status == StatusCode::RANGE_NOT_SATISFIABLE => return wrong(WRONG_SIZE),
            Answer::Other(status) => return Err(format!("The server answered with the error {}.", status.as_u16())),
        }
        // one byte more than expected is enough to see that the file is wrong
        let missing = file.bytes.saturating_sub(there);
        let mut body = answer.into_body().into_reader().take(missing.saturating_add(1));
        let mut block = vec![0u8; BLOCK];
        while there <= file.bytes {
            // the size of the file is known, so an early end and an error are the same thing
            let Ok(n @ 1..) = body.read(&mut block) else { break };
            let part = block.get(..n).unwrap_or_default();
            there = there.saturating_add(n as u64);
            if there > file.bytes {
                return wrong(WRONG_SIZE);
            }
            sum.update(part);
            out.write_all(part).and_then(|()| meter.add(n)).map_err(|e| unsaved(&e))?;
        }
        if there < file.bytes {
            return Err(CUT_OFF.to_owned());
        }
        out.sync_all().map_err(|e| unsaved(&e))?;
    }
    if there > file.bytes {
        return wrong(WRONG_SIZE);
    }
    if file.has_sum(sum) {
        Ok(())
    } else {
        wrong("The downloaded file is not the expected one, because its SHA-256 is different. It was removed.")
    }
}

const WRONG_SIZE: &str = "The downloaded file does not have the expected size. It was removed.";

/// Adds what an earlier download left to `sum`, and gives its length. The file is at its end afterward.
fn add_up(file: &mut File, sum: &mut Sha256, meter: &mut Meter) -> io::Result<u64> {
    let mut block = vec![0u8; BLOCK];
    let mut there = 0u64;
    while let n @ 1.. = file.read(&mut block)? {
        sum.update(block.get(..n).unwrap_or_default());
        there = there.saturating_add(n as u64);
        meter.add(n)?;
    }
    Ok(there)
}

/// What the server sends, with the length of the whole file if it says so.
enum Answer {
    Rest(Option<u64>),
    Whole(Option<u64>),
    Other(StatusCode),
}

/// `there` is where the rest has to start.
fn length<T>(answer: &Response<T>, there: u64) -> Answer {
    let header = |name: &str| answer.headers().get(name).and_then(|value| value.to_str().ok());
    match answer.status() {
        StatusCode::OK => Answer::Whole(header("content-length").and_then(|text| text.parse().ok())),
        StatusCode::PARTIAL_CONTENT => {
            // `bytes 5-9/10`, or `*` in place of the 10
            let range = header("content-range").and_then(|text| text.strip_prefix("bytes ")?.split_once('/'));
            match range {
                Some((part, whole)) if part.split_once('-').is_some_and(|(from, _)| from.parse() == Ok(there)) => {
                    Answer::Rest(whole.parse().ok())
                }
                _ => Answer::Other(StatusCode::PARTIAL_CONTENT),
            }
        }
        other => Answer::Other(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{Place, model, plenty};

    #[test]
    fn a_download_that_fills_the_disk_at_its_end_is_removed() {
        let place = Place::new("full");
        let a = model("a", "a.bin");
        let (free, full) = (place.store(vec![a.clone()], plenty), place.store(vec![a.clone()], |_| Some(0)));
        let parts = free.prepare(&a).unwrap();
        // the last step fails
        std::fs::remove_dir(place.0.join("models")).unwrap();
        assert_eq!(finish(&free, &a).unwrap_err().word, "failed");
        assert!(parts.exists(), "a later try goes on from there");
        assert_eq!(finish(&full, &a).unwrap_err().word, "the disk is full");
        assert!(!parts.exists());
    }

    #[test]
    fn the_rest_has_to_start_where_the_file_ends() {
        let answer = |status: u16, name: &str, value: &str| {
            Response::builder().status(status).header(name, value).body(()).unwrap()
        };
        let rest = answer(206, "Content-Range", "bytes 5-9/10");
        assert!(matches!(length(&rest, 5), Answer::Rest(Some(10))));
        assert!(matches!(length(&rest, 4), Answer::Other(_)));
        assert!(matches!(length(&answer(206, "Content-Range", "bytes 5-9/*"), 5), Answer::Rest(None)));
        assert!(matches!(length(&answer(206, "X", ""), 5), Answer::Other(_)));
        assert!(matches!(length(&answer(200, "Content-Length", "10"), 5), Answer::Whole(Some(10))));
        assert!(matches!(length(&answer(404, "Content-Length", "10"), 5), Answer::Other(StatusCode::NOT_FOUND)));
    }

    #[test]
    fn an_address_without_encryption_is_refused() {
        // nothing is sent, because the scheme is looked at first
        let error = agent(true).get("http://127.0.0.1:9/").call().unwrap_err();
        assert!(matches!(error, ureq::Error::RequireHttpsOnly(_)), "{error}");
    }
}
