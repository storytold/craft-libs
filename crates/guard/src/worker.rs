//! The child's side: a process that runs a job.

use std::io::{self, Read};
use std::sync::OnceLock;
use std::time::Duration;

use crate::process::{end_now, size};
use crate::record::write_record;

/// The variable that tells a child its limits: the bytes for the process and for the device.
pub const VARIABLE: &str = "CRAFT_GUARD_WORKER";
/// The exit code of a child that found itself above its limit.
pub const TOO_BIG: i32 = 86;
/// The exit code of a child whose parent has gone.
const ALONE: i32 = 87;

const LOOK: Duration = Duration::from_millis(200);

static ENTERED: OnceLock<Option<Worker>> = OnceLock::new();

/// Shows that this process was started by [`crate::run`] or [`crate::work`], which watch it.
#[derive(Clone, Copy, Debug)]
pub struct Worker {
    device: u64,
}

impl Worker {
    /// `None` in a process that nobody watches.
    ///
    /// The first call starts two threads: one ends this process when its parent has gone, the other
    /// when the process is above its limit.
    pub fn enter() -> Option<Self> {
        *ENTERED.get_or_init(|| Self::start(|_| Ok(())).map(|(worker, ())| worker))
    }

    /// Like [`Worker::enter`], for a process that was started with an input. `read` takes that input, and
    /// no more than it. `None` also when `read` fails, and in a process that has entered already.
    ///
    /// The input stays open while the parent runs, so `read` must know from the input itself where it ends, as
    /// [`read_head`](crate::read_head) does. Reading to the end would wait until the parent ends this process.
    pub fn enter_with<T>(read: impl FnOnce(&mut dyn Read) -> io::Result<T>) -> Option<(Self, T)> {
        let mut input = None;
        let worker = *ENTERED.get_or_init(|| {
            let (worker, given) = Self::start(read)?;
            input = Some(given);
            Some(worker)
        });
        Some((worker?, input?))
    }

    fn start<T>(read: impl FnOnce(&mut dyn Read) -> io::Result<T>) -> Option<(Self, T)> {
        let limits = std::env::var(VARIABLE).ok()?;
        let (process, device) = limits.split_once(' ')?;
        let (process, device): (u64, u64) = (process.parse().ok()?, device.parse().ok()?);
        // the parent writes one byte when its limits hold this process, and the input ends with the parent
        let mut stdin = std::io::stdin().lock();
        stdin.read_exact(&mut [0u8; 1]).ok()?;
        std::thread::Builder::new().spawn(move || end_above(process)).ok()?;
        let input = read(&mut stdin).ok()?;
        drop(stdin);
        std::thread::Builder::new().spawn(end_with_parent).ok()?;
        Some((Self { device }, input))
    }

    /// The most that may be put on the device, in bytes.
    pub fn device_bytes(&self) -> u64 {
        self.device
    }

    /// Gives the parent a record of at most [`LONGEST_RECORD`](crate::LONGEST_RECORD) bytes.
    pub fn give(&self, kind: u8, bytes: &[u8]) -> io::Result<()> {
        write_record(&mut std::io::stdout().lock(), kind, bytes)
    }
}

/// The parent keeps the other end of this process's input open, and writes nothing more to it.
fn end_with_parent() {
    let mut byte = [0u8; 1];
    while matches!(std::io::stdin().read(&mut byte), Ok(1)) {}
    end_now(ALONE)
}

/// Watches for as long as the process lives, and ends it when it is above its limit.
fn end_above(limit: u64) {
    while size(std::process::id()).is_none_or(|bytes| bytes <= limit) {
        std::thread::sleep(LOOK);
    }
    end_now(TOO_BIG)
}
