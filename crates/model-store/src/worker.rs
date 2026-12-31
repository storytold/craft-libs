//! The worker's side of a download: it gets the files and checks their size and SHA-256.

use std::fs::File;
use std::io::{self, Read, Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use craft_guard::{Worker, read_head};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use ureq::http::{Response, StatusCode};

use crate::model::ModelFile;

/// The longest list of files, as text.
const LONGEST_HEAD: usize = 256 << 10;
const BLOCK: usize = 64 << 10;
/// The server has to be reached, and has to answer, within this time.
const ANSWER: Duration = Duration::from_secs(30);

/// The kinds of records that a worker gives.
pub(crate) mod kind {
    /// The bytes that are there, 8 bytes.
    pub(crate) const THERE: u8 = b't';
    /// Why the files are not complete.
    pub(crate) const ERROR: u8 = b'e';
    pub(crate) const DONE: u8 = b'd';
}

/// What a worker has to do.
#[derive(Serialize, Deserialize)]
pub(crate) struct Head {
    pub(crate) https_only: bool,
    pub(crate) user_agent: String,
    pub(crate) files: Vec<ModelFile>,
}

/// Does the work of [`Store::download`](crate::Store::download) in the process that it started, and gives the
/// exit code for it. Its current folder is the one for the download. A process that nobody watches fails at
/// once.
pub fn download_worker() -> ExitCode {
    let Some((worker, head)) = Worker::enter_with(|from| read_head::<Head>(from, LONGEST_HEAD)) else {
        return ExitCode::FAILURE;
    };
    let said = match get_all(&worker, &head) {
        Ok(()) => worker.give(kind::DONE, &[]),
        Err(text) => worker.give(kind::ERROR, text.as_bytes()),
    };
    if said.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Tells the program how much is there: after each megabyte, and once a second when the network is slow.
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

fn agent(https_only: bool, user_agent: &str) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .https_only(https_only)
        .http_status_as_error(false)
        .user_agent(user_agent)
        .timeout_resolve(Some(ANSWER))
        .timeout_connect(Some(ANSWER))
        .timeout_send_request(Some(ANSWER))
        .timeout_recv_response(Some(ANSWER))
        .build();
    ureq::Agent::new_with_config(config)
}

/// Gets the files. An error is a text for a person.
fn get_all(worker: &Worker, head: &Head) -> Result<(), String> {
    let agent = agent(head.https_only, &head.user_agent);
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
const WRONG_SIZE: &str = "The downloaded file does not have the expected size. It was removed.";
const WRONG_SUM: &str = "The downloaded file is not the expected one, because its SHA-256 is different. It was removed.";

/// Gets what is missing of one file, and checks it. A file that is wrong is removed.
fn get(agent: &ureq::Agent, file: &ModelFile, meter: &mut Meter) -> Result<(), String> {
    let path = Path::new(&file.name);
    let mut out = File::options().create(true).truncate(false).read(true).write(true).open(path).map_err(|e| unsaved(&e))?;
    let mut sum = Sha256::new();
    let mut there = add_up(&mut out, &mut sum, meter).map_err(|e| unsaved(&e))?;
    let wrong = |text: &str| {
        let _ = std::fs::remove_file(path);
        Err(text.to_owned())
    };
    if there < file.bytes {
        // a compressed answer has another size, and a range of it is not one of the file
        let mut request = agent.get(&file.url).header("Accept-Encoding", "identity");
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
                meter.told = meter.told.min(meter.there);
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
    if file.has_sum(sum) { Ok(()) } else { wrong(WRONG_SUM) }
}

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
                Some((part, whole)) if part.split_once('-').is_some_and(|(from, _)| from.parse() == Ok(there)) => Answer::Rest(whole.parse().ok()),
                _ => Answer::Other(StatusCode::PARTIAL_CONTENT),
            }
        }
        other => Answer::Other(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rest_has_to_start_where_the_file_ends() {
        let answer = |status: u16, name: &str, value: &str| Response::builder().status(status).header(name, value).body(()).unwrap();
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
        let error = agent(true, "test").get("http://127.0.0.1:9/").call().unwrap_err();
        assert!(matches!(error, ureq::Error::RequireHttpsOnly(_)), "{error}");
    }
}
