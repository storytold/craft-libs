use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use std::io::{self, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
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
/// the device lease never outlives it. The leader's exit is not the group's, and neither is the end of its pipes: a
/// helper it started may still hold them, or may have closed them and run on. So the group is killed unless the
/// operation finished cleanly, its pipes at their end and the driver successful; a failed or stopped one has it
/// killed too.
///
/// The leader's exit is seen without reaping it, and it is reaped only after the last signal to its group. Until
/// then its process id, which is the group's, cannot be given to another process, so a signal never reaches a group
/// that reused the number.
pub(super) struct Driver {
    pub(super) child: Child,
    group: Pid,
    drained: bool,
    reaped: bool,
}

impl Driver {
    pub(super) fn new(child: Child) -> Self {
        let group = Pid::from_child(&child);
        Self { child, group, drained: false, reaped: false }
    }

    /// The operation finished cleanly: every output pipe was read to its end and the driver succeeded, with no stop
    /// asked of it, so its group is left alone. A failed or stopped operation is never marked so.
    pub(super) fn drained(&mut self) {
        self.drained = true;
    }

    /// How the leader ended, if it has, leaving it unreaped. A host that ignores SIGCHLD lets the system reap it first:
    /// its status is lost (ECHILD), and so is the group's number, which another process may now hold. It is then
    /// taken as reaped, so no signal goes to that number, and the error says the leader has ended.
    pub(super) fn exited(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.reaped {
            return Ok(None);
        }
        let seen = waitid(WaitId::Pid(self.group), WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT).map_err(|e| {
            if e == rustix::io::Errno::CHILD {
                self.reaped = true;
            }
            io::Error::from(e)
        })?;
        Ok(seen.map(|status| {
            // The status `wait` would give: an exit code in the second byte, else the signal, with 0x80 for a core.
            let raw = match (status.exit_status(), status.terminating_signal()) {
                (Some(code), _) => (code & 0xff) << 8,
                (None, Some(signal)) => signal | if status.dumped() { 0x80 } else { 0 },
                (None, None) => 0,
            };
            ExitStatus::from_raw(raw)
        }))
    }

    /// Send `signal` to the driver's group; nothing once the leader is reaped.
    pub(super) fn signal(&self, signal: Signal) {
        if !self.reaped {
            let _ = kill_process_group(self.group, signal);
        }
    }

    /// Reap the leader, after the last signal to its group.
    pub(super) fn reap(&mut self) {
        if !self.reaped {
            let _ = self.child.wait();
            self.reaped = true;
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        let running = matches!(self.exited(), Ok(None));
        // While a pipe is still open, a helper of the group may hold it.
        if running || !self.drained {
            self.signal(Signal::KILL);
        }
        self.reap();
    }
}

/// Whether `error` says the system reaped the driver before it was seen to exit (ECHILD).
fn lost(error: &io::Error) -> bool {
    error.raw_os_error() == Some(rustix::io::Errno::CHILD.raw_os_error())
}

/// The query's answer once both pipes were read to their end and the driver's end (`seen`) is known; `None` while it
/// still runs. Only a driver seen to succeed gives its output (`data`); one that failed gives the last line of its
/// error output (`tail`). A driver the system reaped first (ECHILD) has ended, but whether it succeeded is lost, and its
/// output does not say: one that could not open the device may print nothing at all. That is an error too.
fn outcome(seen: io::Result<Option<ExitStatus>>, data: &[u8], tail: &[u8]) -> Option<Result<String, ScanError>> {
    let status = match seen {
        Err(e) if lost(&e) => {
            return Some(Err(
                "Could not confirm that the Linux scanner driver succeeded: the system ended it before its result could be read.".into()
            ));
        }
        Err(e) => return Some(Err(e.to_string().into())),
        Ok(seen) => seen?,
    };
    if status.success() {
        return Some(Ok(String::from_utf8_lossy(data).into_owned()));
    }
    let reason = String::from_utf8_lossy(tail);
    let last = reason.lines().rev().map(str::trim).find(|s| !s.is_empty()).unwrap_or("The driver could not inspect the device.");
    Some(Err(format!("SANE: {last}").into()))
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
    let pipes = (driver.child.stdout.take(), driver.child.stderr.take());
    let mut ended = false;
    let result = (|| {
        let mut stdout = pipes.0.ok_or("SANE stdout unavailable.")?;
        let mut stderr = pipes.1.ok_or("SANE stderr unavailable.")?;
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
                && let Some(answer) = outcome(driver.exited(), &data, &tail)
            {
                ended = true;
                return answer;
            }
            if !advanced {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    })();
    if ended && result.is_ok() {
        // Its pipes ended and it succeeded: its group is left alone.
        driver.drained();
    } else {
        // Also when the driver itself has exited: what it started may still hold the pipes, or have closed them and
        // run on after a failure.
        driver.signal(Signal::KILL);
    }
    driver.reap();
    result
}

#[cfg(test)]
pub(super) mod tests {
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
    fn a_driver_seen_to_exit_keeps_its_process_id_until_it_is_reaped() {
        use std::os::unix::process::ExitStatusExt;
        for (script, code, signal) in [("exit 3", Some(3), None), ("kill -9 $$", None, Some(9))] {
            let child = Command::new("/bin/sh").args(["-c", script]).process_group(0).spawn().unwrap();
            let entry = std::path::Path::new("/proc").join(child.id().to_string());
            let mut driver = Driver::new(child);
            let mut status = None;
            for _ in 0..400 {
                status = driver.exited().unwrap();
                if status.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let status = status.expect("the driver exits");
            assert_eq!((status.code(), status.signal()), (code, signal), "{script}");
            // Seen but not reaped: the id, and so the group's, is still taken, and a signal to it reaches no other.
            assert!(entry.exists(), "{script}: the driver was reaped as its exit was seen");
            driver.signal(Signal::KILL);
            driver.reap();
            assert!(!entry.exists(), "{script}: the driver was not reaped");
        }
    }

    #[test]
    fn a_driver_whose_result_the_system_took_is_not_a_successful_query() {
        let reaped = io::Error::from(rustix::io::Errno::CHILD);
        let answer = outcome(Err(reaped), b"", b"scanimage: open of device failed");
        assert!(answer.as_ref().is_some_and(Result::is_err), "a driver of unknown result was read as a successful query: {answer:?}");
        // A driver seen to succeed gives its output; one still running gives nothing yet.
        assert_eq!(outcome(Ok(Some(ExitStatus::from_raw(0))), b"listing", b"").and_then(Result::ok).as_deref(), Some("listing"));
        assert!(outcome(Ok(None), b"", b"").is_none());
    }

    #[test]
    fn a_driver_the_system_reaped_first_is_never_signalled_through_its_old_group_number() {
        // A host that ignores SIGCHLD has the system reap the driver before it is seen to exit; here another wait
        // reaps it first, as the system would, so its group's number is no longer this driver's.
        let child = Command::new("/bin/sh").args(["-c", "exit 0"]).process_group(0).spawn().unwrap();
        let group = Pid::from_child(&child);
        let mut driver = Driver::new(child);
        let reaped = waitid(WaitId::Pid(group), WaitIdOptions::EXITED);
        assert!(reaped.is_ok_and(|seen| seen.is_some()), "the stand-in for the system did not reap the driver");
        let seen = driver.exited();
        assert!(seen.as_ref().is_err_and(lost), "{seen:?}");
        // From here no signal goes to the number, which another process may now hold, and no wait is made.
        assert!(driver.reaped, "the driver still counts its lost group as its own");
        assert!(matches!(driver.exited(), Ok(None)));
    }

    /// Whether process `pid` still runs: present and not a zombie waiting to be reaped. Waits a bounded time for the
    /// system to reap one whose parent is gone.
    pub(in crate::linux_scan) fn still_runs(pid: &str) -> bool {
        let stat = std::path::Path::new("/proc").join(pid).join("stat");
        let running = || std::fs::read_to_string(&stat).is_ok_and(|s| s.rsplit(')').next().is_some_and(|rest| !rest.trim_start().starts_with('Z')));
        for _ in 0..200 {
            if !running() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if let Some(helper) = pid.parse().ok().and_then(Pid::from_raw) {
            // A failing test does not leave the helper behind.
            let _ = rustix::process::kill_process(helper, Signal::KILL);
        }
        true
    }

    #[test]
    fn a_failed_query_stops_a_helper_that_closed_its_pipes() {
        let marks = tempfile::tempdir().unwrap();
        let helper_pid = marks.path().join("helper.pid");
        let mut cmd = Command::new("/bin/sh");
        // The driver starts a helper in its group with its pipes closed, records it, and fails.
        cmd.env("HELPER_PID", &helper_pid).args([
            "-c",
            r#"sleep 30 </dev/null >/dev/null 2>&1 & echo $! > "$HELPER_PID.part" && mv "$HELPER_PID.part" "$HELPER_PID"; echo "driver failed" >&2; exit 1"#,
        ]);
        let error = query_command(&mut cmd, &|| false, Duration::from_secs(10)).expect_err("the driver failed");
        assert_eq!(error.message(), "SANE: driver failed");
        let pid = std::fs::read_to_string(&helper_pid).expect("the helper started").trim().to_owned();
        assert!(!still_runs(&pid), "helper {pid} still runs after its driver failed");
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
