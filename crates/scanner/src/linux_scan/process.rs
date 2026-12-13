use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, kill_process_group};
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::{ErrorKind, ScanError};

pub(super) fn command() -> Command {
    let mut c = Command::new("scanimage");
    c.env("LC_ALL", "C").stdin(Stdio::null());
    c
}

pub(super) fn launch_error(err: io::Error) -> ScanError {
    if err.kind() == io::ErrorKind::NotFound {
        ScanError::new(ErrorKind::NotInstalled, "Install scanimage (sane-utils or sane-backends) to use Linux scanner drivers.")
    } else {
        format!("Could not start scanimage: {err}").into()
    }
}

pub(super) fn nonblocking(pipe: &impl std::os::fd::AsFd) -> io::Result<()> {
    Ok(fcntl_setfl(pipe, fcntl_getfl(pipe)? | OFlags::NONBLOCK)?)
}

pub(super) fn chunk(pipe: &mut impl Read, buf: &mut [u8]) -> io::Result<Option<usize>> {
    match pipe.read(buf) {
        Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => Ok(None),
        result => result.map(Some),
    }
}

/// A running driver in its own process group. If the work around it ends with it still running, as when a
/// caller's callback panics, its process group is killed and it is reaped here, so it never runs unsupervised and
/// the device lease never outlives it. The leader's exit is not the group's: until its output pipes are read to
/// their end, a helper it started may still hold them and run, so the group is killed then too. A driver whose
/// pipes ended and that was reaped is left alone.
pub(super) struct Driver {
    pub(super) child: Child,
    pub(super) group: Pid,
    drained: bool,
}

impl Driver {
    pub(super) fn new(child: Child) -> Self {
        let group = Pid::from_child(&child);
        Self { child, group, drained: false }
    }

    /// Every output pipe was read to its end: no process of the group still holds one.
    pub(super) fn drained(&mut self) {
        self.drained = true;
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        let running = matches!(self.child.try_wait(), Ok(None));
        // While a pipe is still open, a helper of the group may hold it, which also keeps the group's id taken.
        if running || !self.drained {
            let _ = kill_process_group(self.group, Signal::KILL);
        }
        if running {
            let _ = self.child.wait();
        }
    }
}

pub(super) const QUERY_TIMEOUT: Duration = Duration::from_secs(15);

/// Discovery and option inspection never feed paper. Drain both pipes while waiting for the driver.
pub(super) fn query(args: &[String], cancelled: &dyn Fn() -> bool) -> Result<String, ScanError> {
    query_command(command().args(args), cancelled, QUERY_TIMEOUT)
}

fn query_command(cmd: &mut Command, cancelled: &dyn Fn() -> bool, timeout: Duration) -> Result<String, ScanError> {
    // Cancellation wins over a launch failure, such as scanimage not being installed.
    if cancelled() {
        return Err(ScanError::new(ErrorKind::Cancelled, "Scanner discovery cancelled."));
    }
    let child = cmd.process_group(0).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(launch_error)?;
    // From here on, a panic in `cancelled` still stops and reaps the driver as it unwinds.
    let mut driver = Driver::new(child);
    let child = &mut driver.child;
    let mut ended = false;
    let result = (|| {
        let mut stdout = child.stdout.take().ok_or("SANE stdout unavailable.")?;
        let mut stderr = child.stderr.take().ok_or("SANE stderr unavailable.")?;
        nonblocking(&stdout).and_then(|()| nonblocking(&stderr)).map_err(|e| e.to_string())?;
        let deadline = Instant::now() + timeout;
        let (mut data, mut tail) = (Vec::new(), Vec::new());
        let (mut out_done, mut err_done) = (false, false);
        let mut buf = [0u8; 4096];
        loop {
            if cancelled() {
                return Err(ScanError::new(ErrorKind::Cancelled, "Scanner discovery cancelled."));
            }
            if Instant::now() >= deadline {
                return Err(ScanError::new(ErrorKind::Offline, "The Linux scanner driver timed out."));
            }
            let mut advanced = false;
            if !out_done && let Some(n) = chunk(&mut stdout, &mut buf).map_err(|e| e.to_string())? {
                out_done = n == 0;
                advanced = n > 0;
                if data.len() + n > 512 * 1024 {
                    return Err(ScanError::new(ErrorKind::Limit, "SANE returned too much device information."));
                }
                data.extend_from_slice(&buf[..n]);
            }
            if !err_done && let Some(n) = chunk(&mut stderr, &mut buf).map_err(|e| e.to_string())? {
                err_done = n == 0;
                advanced |= n > 0;
                tail.drain(..(tail.len() + n).saturating_sub(8192));
                tail.extend_from_slice(&buf[..n]);
            }
            if out_done
                && err_done
                && let Some(status) = child.try_wait().map_err(|e| e.to_string())?
            {
                ended = true;
                if status.success() {
                    return Ok(String::from_utf8_lossy(&data).into_owned());
                }
                let reason = String::from_utf8_lossy(&tail);
                return Err(format!(
                    "SANE: {}",
                    reason.lines().rev().map(str::trim).find(|s| !s.is_empty()).unwrap_or("The driver could not inspect the device.")
                )
                .into());
            }
            if !advanced {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    })();
    if ended {
        driver.drained();
    } else if result.is_err() {
        // Also when the driver itself has exited: what it started may still hold the pipes.
        let _ = kill_process_group(driver.group, Signal::KILL);
        let _ = driver.child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(script: &str, stop: bool, timeout: Duration) -> Result<String, ScanError> {
        query_command(Command::new("/bin/sh").args(["-c", script]), &|| stop, timeout)
    }
    #[test]
    fn noisy_stderr_preserves_output_and_the_final_error() {
        let timeout = Duration::from_secs(4);
        assert_eq!(run("head -c 600000 /dev/zero >&2; printf devices", false, timeout).unwrap(), "devices");
        let reason = run("head -c 600000 /dev/zero >&2; printf '\\nfinal driver error\\n\\n' >&2; exit 1", false, timeout).unwrap_err();
        assert_eq!(reason.message(), "SANE: final driver error");
        assert_eq!(run("head -c 600000 /dev/zero", false, timeout).unwrap_err().kind(), ErrorKind::Limit);
    }
    #[test]
    fn cancellation_wins_over_a_missing_scanimage() {
        let result = query_command(&mut Command::new("craft-scanner-test-no-such-program"), &|| true, Duration::from_secs(1));
        assert_eq!(result.unwrap_err().kind(), ErrorKind::Cancelled);
    }

    #[test]
    fn a_panicking_cancel_check_leaves_no_query_driver_running() {
        let marks = tempfile::tempdir().unwrap();
        let pid_file = marks.path().join("driver.pid");
        let mut cmd = Command::new("/bin/sh");
        cmd.env("DRIVER_PID", &pid_file).args(["-c", "echo $$ > \"$DRIVER_PID.part\" && mv \"$DRIVER_PID.part\" \"$DRIVER_PID\"; exec sleep 60"]);
        let calls = std::cell::Cell::new(0);
        let cancelled = || {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                return false;
            }
            // Wait for the driver to say it runs (a handshake, capped), then fail as a host's callback might.
            for _ in 0..500 {
                if pid_file.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the host's cancel check failed");
        };
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| query_command(&mut cmd, &cancelled, Duration::from_secs(30))));
        assert!(unwound.is_err(), "the callback's panic reaches the caller");
        let pid = std::fs::read_to_string(&pid_file).expect("the driver started").trim().to_owned();
        // A process that was killed but not reaped still has its /proc entry.
        assert!(!std::path::Path::new("/proc").join(&pid).exists(), "driver {pid} is still running or was not reaped");
    }

    #[test]
    fn cancellation_and_timeout_reap_the_child_and_its_pipes() {
        assert_eq!(run("exec sleep 10", true, Duration::from_secs(2)).unwrap_err().kind(), ErrorKind::Cancelled);
        assert!(run("sleep 10 & exit 0", false, Duration::from_millis(100)).unwrap_err().message().contains("timed out"));
        assert!(run("exec sleep 10", false, Duration::from_millis(50)).unwrap_err().message().contains("timed out"));
    }
}
