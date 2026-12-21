use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use std::io::{self, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::{ErrorKind, ScanError, guard::Lease};

/// Reserve a waiter before starting either process. If a thread cannot be created,
/// there is no child to abandon. A normal synchronous reap just drops the sender.
struct Cleanup {
    pid: Pid,
    group: Pid,
    reaped: bool,
    pipe: Option<std::process::ChildStdin>,
    /// The anchor was released and reaped before the hand-over: only what is left of its group is waited for.
    released: bool,
    lease: Option<Lease>,
    /// The worker's share of the scan folder the driver writes into, let go once its whole group has ended. The
    /// caller keeps its own share until it has collected the pages; the last share let go removes the folder.
    folder: Option<std::sync::Arc<SharedFolder>>,
}

/// A share of a scan folder. The last share let go removes the folder, unless the caller took it back to remove it
/// itself; a removal that fails there, once the call that started the scan may have returned, is recorded for
/// [`take_unremoved_scan_folders`].
struct SharedFolder(Option<tempfile::TempDir>);

impl Drop for SharedFolder {
    fn drop(&mut self) {
        if let Some(folder) = self.0.take() {
            let path = folder.path().to_path_buf();
            if let Err(error) = super::transfer::close_folder(folder) {
                UNREMOVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((path, error));
            }
        }
    }
}

static UNREMOVED: std::sync::Mutex<Vec<(std::path::PathBuf, io::Error)>> = std::sync::Mutex::new(Vec::new());

/// Scan folders this process could not remove after the scan that wrote into them had returned, each with the reason,
/// taken from the record so each is reported once. A scan whose driver was still stopping says so in its warning or
/// error and leaves its folder to be removed once the driver's group has ended; a folder named here remains and may
/// contain scanned documents: delete it once [`super::scan_folder_in_use`] says no.
pub fn take_unremoved_scan_folders() -> Vec<(std::path::PathBuf, io::Error)> {
    std::mem::take(&mut *UNREMOVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// Only the cleanup thread blocks these signals. Its child inherits the mask across exec,
/// so even a stop sent immediately after spawn leaves the group leader alive. The driver
/// is launched on the caller's thread and can still receive the graceful interrupt.
fn start_anchor() -> io::Result<Child> {
    use nix::sys::signal::{SigSet, Signal as Sig};

    let mut blocked = SigSet::empty();
    for signal in [Sig::SIGHUP, Sig::SIGINT, Sig::SIGQUIT, Sig::SIGTERM] {
        blocked.add(signal);
    }
    blocked.thread_block()?;
    Command::new("/bin/cat").process_group(0).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

const CLEANUP_GRACE: Duration = Duration::from_millis(200);

type Supervisor = (Child, std::sync::mpsc::Sender<Cleanup>);

fn waiter() -> io::Result<Supervisor> {
    let (send, receive) = std::sync::mpsc::channel::<Cleanup>();
    let (ready, started) = std::sync::mpsc::sync_channel(0);
    std::thread::Builder::new().name("scanner-reap".into()).spawn(move || {
        if let Err(undelivered) = ready.send(start_anchor()) {
            if let Ok(mut anchor) = undelivered.0 {
                // wait closes the input pipe before reaping the child.
                let _ = anchor.wait();
            }
            return;
        }
        if let Ok(job) = receive.recv() {
            let wait = |id| while matches!(waitid(WaitId::Pid(id), WaitIdOptions::EXITED), Err(rustix::io::Errno::INTR)) {};
            if !job.reaped {
                wait(job.pid);
            }
            // A helper the driver started may outlive it and still write into the folder or use the device. The
            // anchor can only be waited for, so the folder and lease are kept until no other member of the group is left.
            let keeps = job.folder.is_some() || job.lease.is_some();
            if !job.released {
                while keeps && group_has_members(job.group) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(job.pipe);
                wait(job.group);
            }
            // The listing can miss a member, so with the anchor reaped the group itself is asked: see [`group_remains`].
            while keeps && group_remains(job.group) {
                std::thread::sleep(Duration::from_millis(50));
            }
            drop(job.folder);
            drop(job.lease);
        }
    })?;
    let anchor = started.recv().map_err(|_| io::Error::other("The scanner cleanup worker stopped during startup."))??;
    Ok((anchor, send))
}

/// Whether a live process other than the group's leader is still in `group`. See [`group_lives`].
fn group_has_members(group: Pid) -> bool {
    group_lives(group, false)
}

/// Whether a live process is still in `group`, its leader counted only if `leader_counts`. See [`group_lives_in`] for
/// how it is told, and when the answer is unknown, which counts as living.
pub(super) fn group_lives(group: Pid, leader_counts: bool) -> bool {
    group_lives_in(std::path::Path::new("/proc"), group, leader_counts)
}

/// [`group_lives`] for the processes listed in `proc`. Each one's group comes from the system (`getpgid`), which needs
/// no access to the process, so another user's process that a restricted /proc (`hidepid`) hides is passed over as
/// not of the group. A member counts as living unless its stat line shows it has ended and waits to be reaped (state
/// `Z`); one whose stat line cannot be read counts as living. Only a listing that shows this process itself shows the
/// others, so one that does not, such as an empty directory where no process filesystem is mounted, leaves the answer
/// unknown, as does a listing that cannot be read or a group the system will not say. What waits on the group is kept
/// while the answer is unknown, not let go.
fn group_lives_in(proc: &std::path::Path, group: Pid, leader_counts: bool) -> bool {
    members_in(proc, group, leader_counts) == Members::Living
}

/// What a process listing shows of a group: a member that lives, or may ([`group_lives_in`] says when that is
/// unknown); members that have all ended and wait to be reaped; or none.
#[derive(PartialEq)]
enum Members {
    Living,
    Reaping,
    Absent,
}

fn members_in(proc: &std::path::Path, group: Pid, leader_counts: bool) -> Members {
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir(proc) else { return Members::Living };
    let (mut seen_self, mut reaping_seen) = (false, false);
    for entry in entries {
        let Ok(entry) = entry else { return Members::Living };
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<i32>().ok()).and_then(Pid::from_raw) else { continue };
        seen_self |= u32::try_from(pid.as_raw_nonzero().get()).is_ok_and(|pid| pid == me);
        if !leader_counts && pid == group {
            continue;
        }
        // nix, not rustix: a kernel thread's group is 0, which rustix's call asserts never comes back.
        match nix::unistd::getpgid(Some(nix::unistd::Pid::from_raw(pid.as_raw_nonzero().get()))) {
            Ok(of) if of.as_raw() == group.as_raw_nonzero().get() => {}
            Ok(_) => continue,
            Err(nix::errno::Errno::ESRCH) => continue,
            Err(_) => return Members::Living,
        }
        match std::fs::read(entry.path().join("stat")) {
            Ok(stat) if reaping(&stat) => reaping_seen = true,
            Err(e) if ended(&e) => {}
            _ => return Members::Living,
        }
    }
    match (seen_self, reaping_seen) {
        (false, _) => Members::Living,
        (true, true) => Members::Reaping,
        (true, false) => Members::Absent,
    }
}

/// Whether a process may still be in `group`, asked once the group's anchor has been reaped, when an empty signal to
/// the group reaches only what is left of it. A listing can miss a member: a restricted /proc (`hidepid=2`) does not
/// list another user's process, and one started while the listing was read may not be in it. The signal reaches
/// those too, so only "no such process" says the group has ended; denied, a member lives under another user. It
/// also reaches a member that has ended and waits to be reaped, which its new parent may never do. So a group whose
/// listed members all wait to be reaped has ended as well, but only where the listing leaves no one out
/// ([`lists_everyone`]): elsewhere such a member keeps the group until it is reaped. Once a group has ended its
/// number can go to a new one, which is then taken for this one. Either way, what waits on the group is kept for
/// longer, never let go early.
fn group_remains(group: Pid) -> bool {
    group_remains_in(std::path::Path::new("/proc"), group)
}

fn group_remains_in(proc: &std::path::Path, group: Pid) -> bool {
    !matches!(rustix::process::test_kill_process_group(group), Err(rustix::io::Errno::SRCH))
        && !(lists_everyone(proc) && members_in(proc, group, true) == Members::Reaping)
}

/// Whether `proc` lists other users' processes as well as this user's; a restricted one (`hidepid=2`) leaves them
/// out. Process 1 tells: where it runs under another user, so that an empty signal to it is denied, and is listed,
/// nothing is left out. Nothing is for root either. Anywhere else that is unknown, and counts as left out.
fn lists_everyone(proc: &std::path::Path) -> bool {
    rustix::process::geteuid().is_root()
        || (matches!(rustix::process::test_kill_process(Pid::INIT), Err(rustix::io::Errno::PERM)) && proc.join("1").exists())
}
/// Whether reading a process's /proc entry failed because the process has ended.
fn ended(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error())
}

/// When process `pid` started, in clock ticks since boot, from its stat line: `Ok(None)` once it has ended, an error
/// when that cannot be told, as where no process filesystem shows this process itself.
pub(super) fn started_at(pid: u32) -> io::Result<Option<u64>> {
    std::fs::metadata(format!("/proc/{}/stat", std::process::id()))?;
    let stat = match std::fs::read(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat,
        Err(e) if ended(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Unreadable process status.");
    let rest = std::str::from_utf8(&stat[stat.iter().rposition(|&b| b == b')').ok_or_else(invalid)? + 1..]).map_err(|_| invalid())?;
    let mut fields = rest.split_ascii_whitespace();
    // The fields after the name: state first, the start time twentieth.
    if fields.next() == Some("Z") {
        return Ok(None);
    }
    fields.nth(18).and_then(|start| start.parse().ok()).map(Some).ok_or_else(invalid)
}

/// Whether a stat line's process has ended and waits to be reaped (state `Z`). The command name in parentheses may
/// hold spaces and parentheses, so the state is the first field after the last `)`.
fn reaping(stat: &[u8]) -> bool {
    stat.iter()
        .rposition(|&b| b == b')')
        .is_some_and(|end| stat[end + 1..].split(u8::is_ascii_whitespace).find(|field| !field.is_empty()) == Some(b"Z"))
}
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

pub(super) struct DriverChild {
    pid: Pid,
    pub(super) stdout: Option<std::fs::File>,
    pub(super) stderr: Option<std::fs::File>,
    #[cfg(test)]
    stdin: Option<std::process::ChildStdin>,
}

impl DriverChild {
    fn spawn(cmd: &mut Command, group: Pid) -> io::Result<Self> {
        use nix::sys::signal::{SigSet, Signal as Sig};
        use std::os::fd::OwnedFd;
        let mut mask = SigSet::thread_get_mask()?;
        if mask.contains(Sig::SIGINT) {
            // Unblocking on even a temporary host thread can deliver a pending
            // process signal to that thread. Change the child's mask at exec.
            mask.remove(Sig::SIGINT);
            return Self::spawn_masked(cmd, group, mask);
        }
        let mut child = cmd.process_group(group.as_raw_nonzero().get()).spawn()?;
        Ok(Self {
            pid: Pid::from_child(&child),
            stdout: child.stdout.take().map(|pipe| OwnedFd::from(pipe).into()),
            stderr: child.stderr.take().map(|pipe| OwnedFd::from(pipe).into()),
            #[cfg(test)]
            stdin: child.stdin.take(),
        })
    }

    fn spawn_masked(cmd: &Command, group: Pid, mask: nix::sys::signal::SigSet) -> io::Result<Self> {
        use nix::spawn::{PosixSpawnAttr, PosixSpawnFileActions, PosixSpawnFlags as Flags, posix_spawnp};
        use std::ffi::{CString, OsStr};
        use std::os::fd::{AsRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;

        let mut attr = PosixSpawnAttr::init()?;
        attr.set_pgroup(nix::unistd::Pid::from_raw(group.as_raw_nonzero().get()))?;
        let mut reset = nix::sys::signal::SigSet::empty();
        reset.add(nix::sys::signal::Signal::SIGINT);
        attr.set_sigdefault(&reset)?;
        attr.set_sigmask(&mask)?;
        attr.set_flags(Flags::POSIX_SPAWN_SETPGROUP | Flags::POSIX_SPAWN_SETSIGMASK | Flags::POSIX_SPAWN_SETSIGDEF)?;
        let mut actions = PosixSpawnFileActions::init()?;
        let null = std::fs::OpenOptions::new().read(true).write(true).open("/dev/null")?;
        let (out, out_write) = std::io::pipe()?;
        let (err, err_write) = std::io::pipe()?;
        let batch = cmd.get_current_dir();
        let stdout = if batch.is_some() { null.as_raw_fd() } else { out_write.as_raw_fd() };
        for (target, fd) in [(0, null.as_raw_fd()), (1, stdout), (2, err_write.as_raw_fd())] {
            actions.add_dup2(fd, target)?;
        }
        let program = CString::new(cmd.get_program().as_bytes())?;
        let mut args = vec![program.clone()];
        for arg in cmd.get_args() {
            // posix_spawnp has no portable chdir action. Give scanimage the
            // absolute batch pattern, escaping literal percent signs in the path.
            if let Some(dir) = batch
                && arg == OsStr::new("--batch=page-%06d.png")
            {
                let dir = std::path::absolute(dir)?;
                // A page path the system cannot open is refused here, before the driver is given it: the file names it
                // makes (the folder, then `/page-000001.png`, with `.part` while the page is written) must stay under
                // PATH_MAX, 4096 bytes on Linux with the NUL.
                if dir.as_os_str().len() + "/page-000001.png.part".len() >= 4096 {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "The scan folder's path is too long for the Linux scanner driver."));
                }
                let mut pattern = b"--batch=".to_vec();
                for &byte in dir.as_os_str().as_bytes() {
                    if byte == b'%' {
                        pattern.push(byte);
                    }
                    pattern.push(byte);
                }
                pattern.extend_from_slice(b"/page-%06d.png");
                args.push(CString::new(pattern)?);
            } else {
                args.push(CString::new(arg.as_bytes())?);
            }
        }
        let mut env = std::env::vars_os().collect::<std::collections::BTreeMap<_, _>>();
        for (name, value) in cmd.get_envs() {
            if let Some(value) = value {
                env.insert(name.into(), value.into());
            } else {
                env.remove(name);
            }
        }
        let vars = env
            .into_iter()
            .map(|(mut key, value)| {
                key.push("=");
                key.push(value);
                CString::new(key.as_bytes())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let pid = posix_spawnp(&program, &actions, &attr, &args, &vars)?;
        Ok(Self {
            pid: Pid::from_raw(pid.as_raw()).ok_or_else(|| io::Error::other("Invalid scanner process ID."))?,
            stdout: batch.is_none().then(|| OwnedFd::from(out).into()),
            stderr: Some(OwnedFd::from(err).into()),
            #[cfg(test)]
            stdin: None,
        })
    }
}

/// A running driver in its own process group. If the work around it ends with it still running, as when a
/// caller's callback panics, stop its process group. If the driver is still stopping after the grace period, or
/// another member of its group outlives a kill, the reserved worker keeps the lease, and a share of the scan folder,
/// until no member of the group is left, one the process listing does not show included; the folder
/// is removed once the caller has collected its pages too. An anchor that does not end when its pipe closes is
/// killed by itself, so that the group can be asked whether a member is left; when none is, the lease and folder
/// stay with the caller. Neither driver exit nor pipe closure ends the group: a
/// helper it started may still hold them, or may have closed them and run on. So the group is killed unless the
/// operation finished cleanly, its pipes at their end and the driver successful; a failed or stopped one has it
/// killed too.
///
/// A separate group leader blocks stop signals and waits for the end of a private pipe.
/// A group's number cannot be given to another process while one of its members lives, and the
/// anchor lives until the last signal to the group, a kill, ends it, or until this closes its pipe once no signal is
/// left to send. So a signal never reaches a group that reused the number, even on a host that ignores SIGCHLD, where
/// the system reaps the driver the moment it exits. The driver's exit is seen without reaping it.
pub(super) struct Driver<'a> {
    cleanup: std::sync::mpsc::Sender<Cleanup>,
    pub(super) lease: Option<&'a mut Option<Lease>>,
    pub(super) child: DriverChild,
    /// The driver's own process id.
    pid: Pid,
    group: Pid,
    anchor: Child,
    drained: bool,
    /// The driver was reaped here, reaped by the system, or handed to the reserved worker.
    reaped: bool,
    /// How the driver ended was seen while it was still unreaped.
    seen: bool,
    /// The anchor was killed or released: the group's number is no longer held, and no signal goes to it.
    ended: bool,
    /// A kill reached the group. Each member ends in time, but one in uninterruptible I/O lives on after the driver.
    killed: bool,
    /// The driver was started to scan. Killed while it still runs, it can leave its job open on the scanner, so the kill
    /// leaves a check that the scanner is idle; a query sends the scanner no job and leaves none.
    pub(super) scanning: bool,
    /// The check such a kill left with the device's lease: see [`Driver::unconfirmed`].
    unconfirmed: Option<crate::DeviceCheck>,
    /// The folder the driver writes into. A driver handed to the reserved worker takes a share of it, so it is removed
    /// only once the group has ended and the caller has let go of its own share, after collecting the pages.
    folder: Option<std::sync::Arc<SharedFolder>>,
}

impl Driver<'_> {
    /// Start `cmd` in a new process group that its anchor leads.
    pub(super) fn spawn(cmd: &mut Command) -> Result<Self, ScanError> {
        Self::spawn_with(cmd, waiter, |_| Ok(()))
    }

    /// Start `cmd` as [`Driver::spawn`] does, once `mark` has recorded the group it will run in. A `mark` that fails
    /// stops the anchor, and `cmd` never starts.
    pub(super) fn spawn_marked(cmd: &mut Command, mark: impl FnOnce(Pid) -> io::Result<()>) -> Result<Self, ScanError> {
        Self::spawn_with(cmd, waiter, mark)
    }

    fn spawn_with(
        cmd: &mut Command,
        reserve: impl FnOnce() -> io::Result<Supervisor>,
        mark: impl FnOnce(Pid) -> io::Result<()>,
    ) -> Result<Self, ScanError> {
        let (mut anchor, cleanup) = reserve().map_err(|e| format!("Could not start the scan supervisor: {e}"))?;
        let group = Pid::from_child(&anchor);
        if let Err(e) = mark(group) {
            drop(anchor.stdin.take());
            let _ = anchor.wait();
            return Err(format!("Could not mark the scan folder for cleanup ({e}), so the scan did not start.").into());
        }
        let child = match DriverChild::spawn(cmd, group) {
            Ok(child) => child,
            Err(e) => {
                drop(anchor.stdin.take());
                let _ = anchor.wait();
                return Err(launch_error(e));
            }
        };
        let pid = child.pid;
        Ok(Self {
            child,
            pid,
            group,
            anchor,
            cleanup,
            lease: None,
            drained: false,
            reaped: false,
            seen: false,
            ended: false,
            killed: false,
            scanning: false,
            unconfirmed: None,
            folder: None,
        })
    }

    /// Keep `folder`, the one the driver writes into, until the driver's group has ended.
    pub(super) fn hold_folder(&mut self, folder: tempfile::TempDir) {
        self.folder = Some(std::sync::Arc::new(SharedFolder(Some(folder))));
    }

    /// Stop and reap the driver, as dropping it does. The folder comes back once no one else holds it: when the driver
    /// was reaped here, even if its anchor went on to the reserved worker, or when the worker it went to is done.
    /// `None` means the worker still waits for the group, and removes the folder once it has ended.
    pub(super) fn finish(mut self) -> Option<tempfile::TempDir> {
        self.stop_and_reap();
        self.folder.take().and_then(|folder| std::sync::Arc::try_unwrap(folder).ok()).and_then(|mut shared| shared.0.take())
    }

    fn stop_and_reap(&mut self) {
        let running = matches!(self.exited(), Ok(None));
        // While a pipe is still open, a helper of the group may hold it; one that closed them may run on. Either way a
        // clean end is no reason to leave the group alone while a member other than the leader lives.
        if running || !self.drained || group_has_members(self.group) {
            let _ = self.signal(Signal::KILL);
        }
        self.reap();
    }

    /// The operation finished cleanly: every output pipe was read to its end and the driver succeeded, with no stop
    /// asked of it, so its group is left alone once no member but its leader is left. A failed or stopped operation is
    /// never marked so.
    pub(super) fn drained(&mut self) {
        self.drained = true;
    }

    /// How the driver ended, if it has, leaving it unreaped. A host that ignores SIGCHLD lets the system reap it first:
    /// its status is lost (ECHILD), and the error says it has ended. The anchor still holds the group's number. How it
    /// ended is lost too unless it was seen before, and a signal from outside may have ended it during its job, so a
    /// scanning driver whose end was never seen leaves the check a kill here would ([`Driver::before_kill`]).
    pub(super) fn exited(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.reaped {
            return Ok(None);
        }
        let seen = waitid(WaitId::Pid(self.pid), WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT).map_err(|e| {
            if e == rustix::io::Errno::CHILD {
                if !self.seen {
                    self.ended_by_signal();
                }
                self.reaped = true;
            }
            io::Error::from(e)
        })?;
        self.seen |= seen.is_some();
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

    /// Send `signal` to the driver's group while its anchor holds the number. A kill ends the anchor too, so it is the
    /// last signal the group gets.
    pub(super) fn signal(&mut self, signal: Signal) -> io::Result<()> {
        self.send(signal, kill_process_group)
    }

    fn send(&mut self, signal: Signal, deliver: impl FnOnce(Pid, Signal) -> rustix::io::Result<()>) -> io::Result<()> {
        if self.ended {
            return Ok(());
        }
        if signal == Signal::KILL {
            self.before_kill();
        }
        let sent = deliver(self.group, signal).map_err(|error| io::Error::other(format!("Could not stop the Linux scanner driver: {error}")));
        if signal != Signal::KILL {
            return sent;
        }
        self.ended = true;
        if sent.is_err() {
            // Undelivered, the kill leaves a helper of the group running even when the driver itself was reaped, and
            // the process listing may not show it: the worker asks the group itself once its anchor is reaped.
            self.hand_off(true)?;
            return sent;
        }
        self.killed = true;
        // Delivery does not guarantee exit: a driver in kernel I/O may still own the device.
        // Leave the status available for acquisition to inspect on the synchronous path.
        let deadline = Instant::now() + CLEANUP_GRACE;
        while !self.reaped {
            match self.exited() {
                Ok(Some(_)) => break,
                // The system reaped the child between delivery and observation. Acquisition
                // cannot poll for a status that will never become available.
                Err(error) if lost(&error) => return Err(error),
                _ => {}
            }
            if Instant::now() >= deadline {
                self.hand_off(true)?;
                return Err(io::Error::new(io::ErrorKind::TimedOut, "The driver is still stopping in the background."));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    /// A scanning driver about to be killed while it still runs may leave its job open on the scanner, and its group's
    /// end does not show that the job ended: its lease is told that the device takes no job until the app has checked
    /// that it is idle. That is done here, before the lease can go to the reserved worker, so every way to the kill
    /// leaves the check: a stop the driver did not obey, a supervision that failed, and an unwind through the caller.
    /// The driver is looked at without being reaped or marked, so the kill goes on as it would have. One seen to have
    /// ended did so by itself and leaves no check; one the system reaped first has lost how it ended, and leaves its
    /// check where that is seen ([`Driver::exited`]), as the kill then does.
    fn before_kill(&mut self) {
        if !self.scanning || self.unconfirmed.is_some() || self.reaped {
            return;
        }
        let seen = waitid(WaitId::Pid(self.pid), WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT);
        if !matches!(seen, Ok(None)) {
            return;
        }
        self.leave_check();
    }

    /// A signal this scan did not send ended the scanning driver, as when the system kills it, or how it ended is
    /// lost: that shows no more of the scanner's job than a kill made here, so it leaves the same check with the
    /// device's lease.
    pub(super) fn ended_by_signal(&mut self) {
        if self.scanning && self.unconfirmed.is_none() {
            self.leave_check();
        }
    }

    fn leave_check(&mut self) {
        let check = crate::DeviceCheck::pending();
        if let Some(lease) = self.lease.as_deref_mut().and_then(Option::as_mut) {
            lease.submitting(&check);
        }
        self.unconfirmed = Some(check);
    }

    /// The check a kill left because the driver still ran ([`Driver::before_kill`]); `None` for a driver that ended by
    /// itself.
    pub(super) fn unconfirmed(&self) -> Option<crate::DeviceCheck> {
        self.unconfirmed.clone()
    }

    /// Give the group to the reserved worker. While the driver or a helper of its group may still run (`pending`), the
    /// lease and a share of the folder go too: the caller keeps its own share to collect the pages. Once only the
    /// anchor is left, they stay with the caller, which can still end the lease cleanly and remove the folder.
    fn hand_off(&mut self, pending: bool) -> io::Result<()> {
        self.give(pending, false)
    }

    /// [`Driver::hand_off`]; `released` says the anchor was released and reaped here first, so the worker waits only
    /// for what is left of the group.
    fn give(&mut self, pending: bool, released: bool) -> io::Result<()> {
        let job = Cleanup {
            pid: self.pid,
            group: self.group,
            reaped: self.reaped,
            pipe: self.anchor.stdin.take(),
            released,
            lease: if pending { self.lease.as_deref_mut().and_then(Option::take) } else { None },
            folder: if pending { self.folder.clone() } else { None },
        };
        // The reserved receiver waits for this one message for the lifetime of the sender.
        if let Err(failed) = self.cleanup.send(job) {
            self.anchor.stdin = failed.0.pipe;
            if let Some(slot) = self.lease.as_deref_mut() {
                *slot = failed.0.lease;
            }
            return Err(io::Error::other("The scanner cleanup worker stopped."));
        }
        self.reaped = true;
        Ok(())
    }

    /// Reap the driver, then release its anchor and reap it: after this no signal goes to the group.
    pub(super) fn reap(&mut self) {
        if self.reaped && self.ended && self.anchor.stdin.is_none() {
            return;
        }
        if !self.reaped {
            while matches!(waitid(WaitId::Pid(self.pid), WaitIdOptions::EXITED), Err(rustix::io::Errno::INTR)) {}
            self.reaped = true;
        }
        self.ended = true;
        // After a kill, a member still in kernel I/O, or one the system did not let this see, may outlive the driver:
        // the lease and a share of the folder then wait for it with the worker, as for a driver still stopping.
        if self.killed && self.anchor.stdin.is_some() {
            // Each member the kill reached ends within moments, and none of them signals it, so they are looked for
            // until the grace period ends.
            let deadline = Instant::now() + CLEANUP_GRACE;
            let mut members = group_has_members(self.group);
            while members && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
                members = group_has_members(self.group);
            }
            if members && self.hand_off(true).is_ok() {
                return;
            }
        }
        drop(self.anchor.stdin.take());
        let mut deadline = Instant::now() + CLEANUP_GRACE;
        let mut stopped = false;
        while matches!(self.anchor.try_wait(), Ok(None)) {
            let now = Instant::now();
            if now >= deadline && stopped {
                // Not even a kill ended it in time: the worker waits for it, and for the group, with the lease and folder.
                let _ = self.hand_off(true);
                return;
            }
            if now >= deadline {
                // Something else holds its pipe open. While it lives the group cannot be asked whether a member is
                // left, so it alone is killed: it is this process's own child, unreaped, so the number is still its.
                let _ = self.anchor.kill();
                stopped = true;
                deadline = now + CLEANUP_GRACE;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // The process listing can miss a member of the group, so with the anchor reaped the group itself is asked
        // ([`group_remains`]). A member that has ended may count until it is reaped, which takes the system a moment.
        // What is left after that keeps the lease and a share of the folder with the worker, as a driver still
        // stopping does.
        let deadline = Instant::now() + CLEANUP_GRACE;
        let mut remains = group_remains(self.group);
        while remains && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            remains = group_remains(self.group);
        }
        if remains {
            let _ = self.give(true, true);
        }
    }
}

impl Drop for Driver<'_> {
    fn drop(&mut self) {
        self.stop_and_reap();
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
    let kind = if busy(last) { ErrorKind::Busy } else { ErrorKind::Other };
    Some(Err(ScanError::new(kind, format!("SANE: {last}"))))
}

/// Whether a scanimage diagnostic says another program holds the device: it could not open it because it is busy.
/// scanimage exits with 1, its code for any failure, so only this message (in the C locale it runs in) says why.
pub(super) fn busy(line: &str) -> bool {
    line.starts_with("scanimage: open of device") && line.ends_with(": Device busy")
}

pub(super) const QUERY_TIMEOUT: Duration = Duration::from_secs(15);

/// Discovery and option inspection never feed paper. Drain both pipes while waiting for the driver.
pub(super) fn query(args: &[String], cancelled: &dyn Fn() -> bool) -> Result<String, ScanError> {
    query_command(command().args(args), cancelled, QUERY_TIMEOUT)
}

/// [`query`] of a device whose slot `lease` holds: a driver still stopping keeps the slot until it has ended.
pub(super) fn query_holding(args: &[String], cancelled: &dyn Fn() -> bool, lease: &mut Option<Lease>) -> Result<String, ScanError> {
    query_with_lease(command().args(args), cancelled, QUERY_TIMEOUT, lease)
}

pub(super) fn query_command(cmd: &mut Command, cancelled: &dyn Fn() -> bool, timeout: Duration) -> Result<String, ScanError> {
    query_with_lease(cmd, cancelled, timeout, &mut None)
}

pub(super) fn query_with_lease(
    cmd: &mut Command,
    cancelled: &dyn Fn() -> bool,
    timeout: Duration,
    lease: &mut Option<Lease>,
) -> Result<String, ScanError> {
    // Cancellation wins over a launch failure, such as scanimage not being installed.
    if cancelled() {
        return Err(ScanError::new(ErrorKind::Cancelled, "Scanner discovery cancelled."));
    }
    // From here on, a panic in `cancelled` still stops and reaps the driver as it unwinds.
    let mut driver = Driver::spawn(cmd.stdout(Stdio::piped()).stderr(Stdio::piped()))?;
    driver.lease = Some(lease);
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
        // Its pipes ended and it succeeded: its group is left alone unless a member other than its leader runs on.
        driver.drained();
    } else {
        // Also when the driver itself has exited: what it started may still hold the pipes, or have closed them and
        // run on after a failure.
        if let Err(stop) = driver.signal(Signal::KILL) {
            return match result {
                Err(error) => Err(ScanError::new(error.kind(), format!("{error} {stop}"))),
                Ok(_) => Err(stop.to_string().into()),
            };
        }
    }
    // As a scan does: a helper of the group that outlived even a clean end is stopped before the group is let go.
    driver.stop_and_reap();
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
    fn a_device_another_program_holds_is_busy_when_inspected_and_other_failures_are_not() {
        let timeout = Duration::from_secs(4);
        for (message, kind) in [
            ("scanimage: open of device test:0 failed: Device busy", ErrorKind::Busy),
            ("scanimage: open of device test:0 failed: Invalid argument", ErrorKind::Other),
        ] {
            let error = run(&format!("echo '{message}' >&2; exit 1"), false, timeout).expect_err(message);
            assert_eq!(error.kind(), kind, "{message}: {error}");
        }
    }

    #[test]
    fn a_driver_seen_to_exit_keeps_its_process_id_until_it_is_reaped() {
        use std::os::unix::process::ExitStatusExt;
        for (script, code, signal) in [("exit 3", Some(3), None), ("kill -9 $$", None, Some(9))] {
            let mut driver = Driver::spawn(Command::new("/bin/sh").args(["-c", script])).unwrap();
            let entry = std::path::Path::new("/proc").join(driver.pid.as_raw_nonzero().get().to_string());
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
            driver.signal(Signal::KILL).unwrap();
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
    fn cleanup_start_failure_leaves_no_driver_to_reap() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("started");
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "echo started > started"]).current_dir(dir.path());
        let result = Driver::spawn_with(&mut command, || Err(io::Error::other("no thread")), |_| Ok(()));
        assert!(result.is_err_and(|e| e.message().contains("no thread")));
        assert!(!marker.exists());
    }

    #[test]
    fn the_driver_starts_only_after_its_group_is_marked() {
        let dir = tempfile::tempdir().unwrap();
        let (mark, seen) = (dir.path().join("mark"), dir.path().join("seen"));
        // The driver copies what it finds of the mark: it is already written, naming the group the driver runs in.
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "cat mark > seen; echo >> seen; cut -d' ' -f5 /proc/$$/stat >> seen"]).current_dir(dir.path());
        let mut driver = Driver::spawn_marked(&mut command, |group| std::fs::write(&mark, group.as_raw_nonzero().get().to_string())).unwrap();
        // Reaping waits for the driver to exit.
        driver.reap();
        let seen = std::fs::read_to_string(&seen).unwrap();
        let mut lines = seen.split_whitespace();
        let (named, ran_in) = (lines.next(), lines.next());
        assert!(named.is_some() && named == ran_in, "the driver started before its group was marked, or in another group: {seen:?}");
    }

    #[test]
    fn a_mark_that_fails_keeps_the_driver_from_starting() {
        let dir = tempfile::tempdir().unwrap();
        let started = dir.path().join("started");
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "echo started > started"]).current_dir(dir.path());
        let result = Driver::spawn_marked(&mut command, |_| Err(io::Error::other("read-only folder")));
        assert!(result.is_err_and(|e| e.message().contains("read-only folder")), "a scan whose folder could not be marked started");
        assert!(!started.exists(), "the driver ran though its folder could not be marked");
    }

    #[test]
    fn masked_driver_keeps_batch_output_in_its_private_directory() {
        std::thread::spawn(|| {
            use nix::sys::signal::{SigSet, Signal as Sig};
            let mut mask = SigSet::empty();
            mask.add(Sig::SIGINT);
            mask.thread_block().unwrap();
            let dir = tempfile::Builder::new().prefix("batch%").tempdir().unwrap();
            let mut cmd = Command::new("/bin/sh");
            cmd.current_dir(dir.path()).env("CHECK_BATCH", "ok").args([
                "-c",
                r#"printf '%s' "$CHECK_BATCH" > "$(printf "${1#--batch=}" 1)""#,
                "test",
                "--batch=page-%06d.png",
            ]);
            let mut driver = Driver::spawn(&mut cmd).unwrap();
            driver.reap();
            assert_eq!(std::fs::read(dir.path().join("page-000001.png")).unwrap(), b"ok");
        })
        .join()
        .unwrap();
    }

    #[test]
    fn pending_interrupt_stays_in_the_host_when_the_driver_starts() {
        // Keep the process-directed pending signal inside a disposable test process.
        const CHILD: &str = "CRAFT_TEST_PENDING_SCAN_INTERRUPT";
        use nix::sys::signal::{SigSet, Signal as Sig, kill};
        if std::env::var_os(CHILD).is_none() {
            std::thread::spawn(|| {
                let mut signals = SigSet::empty();
                signals.add(Sig::SIGINT);
                signals.thread_block().unwrap();
                let result = Command::new(std::env::current_exe().unwrap())
                    .env(CHILD, "1")
                    .args(["--exact", "linux_scan::process::tests::pending_interrupt_stays_in_the_host_when_the_driver_starts"])
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{result:?}");
                assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
            })
            .join()
            .unwrap();
            return;
        }
        let mask = SigSet::thread_get_mask().unwrap();
        assert!(mask.contains(Sig::SIGINT));
        kill(nix::unistd::getpid(), Sig::SIGINT).unwrap();
        let output = query_command(Command::new("/bin/echo").arg("alive"), &|| false, Duration::from_secs(5)).unwrap();
        assert_eq!(output.trim(), "alive");
        assert_eq!(mask, SigSet::thread_get_mask().unwrap());
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let pending = status.lines().find_map(|line| line.strip_prefix("ShdPnd:")).unwrap();
        assert_ne!(u64::from_str_radix(pending.trim(), 16).unwrap() & (1 << (Sig::SIGINT as u32 - 1)), 0);
    }

    #[test]
    fn driver_can_receive_interrupts_even_when_the_caller_blocks_them() {
        std::thread::spawn(|| {
            use nix::sys::signal::{SigSet, Signal as Sig};
            let mut interrupts = SigSet::empty();
            interrupts.add(Sig::SIGINT);
            interrupts.thread_block().unwrap();
            let driver = Driver::spawn(Command::new("/bin/sleep").arg("10")).unwrap();
            assert!(SigSet::thread_get_mask().unwrap().contains(Sig::SIGINT));
            let status = std::fs::read_to_string(format!("/proc/{}/status", driver.pid.as_raw_nonzero().get())).unwrap();
            let mask = status.lines().find_map(|line| line.strip_prefix("SigBlk:")).unwrap();
            assert_eq!(u64::from_str_radix(mask.trim(), 16).unwrap() & (1 << (Sig::SIGINT as u32 - 1)), 0);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_graceful_stop_leaves_the_group_leader_waiting_for_its_pipe() {
        let (mut anchor, _cleanup) = waiter().unwrap();
        let interrupted = kill_process_group(Pid::from_child(&anchor), Signal::INT);
        drop(anchor.stdin.take());
        let status = anchor.wait().unwrap();
        interrupted.unwrap();
        assert!(status.success(), "the interrupt ended the supervisor before its pipe closed: {status}");
    }

    #[test]
    fn a_delivered_kill_can_leave_the_driver_and_lease_pending() {
        let key = "accepted-stop-pending";
        let mut lease = Some(crate::guard::lease(key).unwrap());
        let mut driver = Driver::spawn(Command::new("/bin/cat").stdin(Stdio::piped())).unwrap();
        driver.lease = Some(&mut lease);
        let input = driver.child.stdin.take();
        let group = driver.group;
        // Delivery succeeds, but the stand-in cannot exit until the test releases the input.
        let result = driver.send(Signal::KILL, |_, _| Ok(()));
        let handed_off = driver.anchor.stdin.is_none();
        if !handed_off {
            drop(input);
            panic!("the pending driver was left with the caller");
        }
        assert!(result.is_err_and(|e| e.kind() == io::ErrorKind::TimedOut));
        drop(driver);
        assert!(lease.is_none());
        assert!(crate::guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Busy));
        drop(input);
        assert!(!still_runs(&group.as_raw_nonzero().get().to_string()));
    }

    #[test]
    fn a_pending_driver_keeps_its_folder_until_its_group_ends() {
        let mut driver = Driver::spawn(Command::new("/bin/cat").stdin(Stdio::piped())).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_path_buf();
        driver.hold_folder(folder);
        let input = driver.child.stdin.take();
        let group = driver.group;
        // Delivery succeeds, but the stand-in cannot exit until the test releases the input.
        let _ = driver.send(Signal::KILL, |_, _| Ok(()));
        let kept = driver.finish();
        // The worker has the driver now, and cannot let go of the folder while the driver still waits for its input.
        let pending = path.exists();
        drop(input);
        assert!(kept.is_none(), "the caller got the folder of a driver still stopping");
        assert!(pending, "the folder was removed while its driver was still stopping");
        assert!(!still_runs(&group.as_raw_nonzero().get().to_string()));
        // The worker removes the folder once the group has ended.
        let deadline = Instant::now() + Duration::from_secs(5);
        while path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!path.exists(), "the worker left the folder after the group ended");
    }

    #[test]
    fn a_folder_the_worker_cannot_remove_is_recorded_for_the_app() {
        // Root may remove a read-only folder's files, so only another user can make the removal fail.
        if rustix::process::geteuid().is_root()
            && !craft_testkit::skip::skip("running as root, which can remove the read-only folder", craft_testkit::skip::REQUIRED_VAR)
        {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let mut driver = Driver::spawn(Command::new("/bin/cat").stdin(Stdio::piped())).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_path_buf();
        let locked = path.join("kept");
        std::fs::create_dir(&locked).unwrap();
        std::fs::write(locked.join("page"), b"").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        driver.hold_folder(folder);
        let input = driver.child.stdin.take();
        let _ = driver.send(Signal::KILL, |_, _| Ok(()));
        // The worker holds the last share once the caller lets go of its own, so the removal falls to it.
        assert!(driver.finish().is_none(), "the caller got the folder of a driver still stopping");
        drop(input);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut recorded = Vec::new();
        while !recorded.iter().any(|(left, _): &(std::path::PathBuf, io::Error)| *left == path) && Instant::now() < deadline {
            recorded.extend(take_unremoved_scan_folders());
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir_all(&path);
        assert!(recorded.iter().any(|(left, _)| *left == path), "a folder the worker could not remove went unreported");
    }

    #[test]
    fn a_handed_off_folder_stays_for_collection_after_the_worker_is_done() {
        let key = format!("collect-after-worker-{}", line!());
        let mut lease = Some(crate::guard::lease(&key).unwrap());
        let mut driver = Driver::spawn(Command::new("/bin/cat").stdin(Stdio::piped())).unwrap();
        driver.lease = Some(&mut lease);
        let folder = tempfile::tempdir().unwrap();
        let page = folder.path().join("page-000001.png");
        std::fs::write(&page, b"page").unwrap();
        driver.hold_folder(folder);
        let input = driver.child.stdin.take();
        // Delivery succeeds, but the stand-in cannot exit until the test releases the input, so the worker takes it.
        let _ = driver.send(Signal::KILL, |_, _| Ok(()));
        drop(input);
        // The worker lets go of the lease last, once the driver has ended. A lease ended so may start the device's rest,
        // so only a job still holding the device (`Busy`) counts as held.
        let busy = || crate::guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy);
        let deadline = Instant::now() + Duration::from_secs(5);
        while busy() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!busy(), "the worker kept the lease after the driver ended");
        assert!(page.exists(), "the worker removed the page before the caller collected it");
        let kept = driver.finish();
        assert!(kept.is_some(), "the caller lost the folder once the worker was done");
    }

    #[test]
    fn a_helper_that_outlives_its_driver_keeps_the_lease_with_the_worker() {
        let key = format!("helper-outlives-{}", line!());
        let mut lease = Some(crate::guard::lease(&key).unwrap());
        let (mut driver, input) = driver_with_helper();
        driver.lease = Some(&mut lease);
        let pid = driver.pid;
        // Delivery succeeds, but nothing stops, so the worker takes the driver; then the driver alone ends.
        let _ = driver.send(Signal::KILL, |_, _| Ok(()));
        drop(driver);
        let _ = rustix::process::kill_process(pid, Signal::KILL);
        assert!(!still_runs(&pid.as_raw_nonzero().get().to_string()), "the driver did not end");
        // While the helper runs, the lease stays with the worker. A lease ended may start the device's rest, so only a
        // job still holding the device (`Busy`) counts as held. A worker that does not wait for the helper lets go of
        // the lease within milliseconds of reaping the driver; four of its 50 ms polls are watched for that.
        let busy = || crate::guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy);
        let watch_until = Instant::now() + Duration::from_millis(200);
        let mut held = busy();
        while held && Instant::now() < watch_until {
            std::thread::sleep(Duration::from_millis(10));
            held = busy();
        }
        // The helper reads the test's input, so it ends with it.
        drop(input);
        assert!(held, "the worker let go of the lease while a helper of the group still ran");
        let deadline = Instant::now() + Duration::from_secs(5);
        while busy() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!busy(), "the worker kept the lease after the helper ended");
    }

    #[test]
    fn a_member_that_outlives_a_kill_keeps_the_lease_and_folder_from_the_caller() {
        let key = format!("outlives-kill-{}", line!());
        let mut lease = Some(crate::guard::lease(&key).unwrap());
        let (mut driver, input) = driver_with_helper();
        driver.lease = Some(&mut lease);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_path_buf();
        driver.hold_folder(folder);
        let pid = driver.pid;
        // The kill ends the driver, but the helper lives on, as one in uninterruptible I/O would.
        let stopped = driver.send(Signal::KILL, |_, signal| rustix::process::kill_process(pid, signal));
        assert!(stopped.is_ok(), "{stopped:?}");
        let kept = driver.finish();
        let busy = || crate::guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy);
        let (held, present) = (busy(), path.exists());
        // The helper reads the test's input, so it ends with it.
        drop(input);
        assert!(kept.is_none(), "the caller got the folder while a member of the group still ran");
        assert!(held && present, "the lease or folder was let go while a member of the group still ran");
        let deadline = Instant::now() + Duration::from_secs(5);
        while (busy() || path.exists()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!busy() && !path.exists(), "the worker kept the lease or folder after the group ended");
    }

    #[test]
    fn a_member_left_when_the_anchor_is_released_keeps_the_lease_and_folder_with_the_worker() {
        let key = format!("left-at-release-{}", line!());
        let mut lease = Some(crate::guard::lease(&key).unwrap());
        let (mut driver, input) = driver_with_helper();
        driver.lease = Some(&mut lease);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_path_buf();
        driver.hold_folder(folder);
        // The driver alone ends, and the group is released with no look at the process listing, as after one that
        // did not show the helper: the group itself still says a member is left.
        let _ = rustix::process::kill_process(driver.pid, Signal::KILL);
        driver.reap();
        let kept = driver.finish();
        let busy = || crate::guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy);
        let (held, present) = (busy(), path.exists());
        // The helper reads the test's input, so it ends with it.
        drop(input);
        assert!(kept.is_none(), "the caller got the folder while a member of the group still ran");
        assert!(held && present, "the lease or folder was let go while a member of the group still ran");
        let deadline = Instant::now() + Duration::from_secs(5);
        while (busy() || path.exists()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!busy() && !path.exists(), "the worker kept the lease or folder after the group ended");
    }

    #[test]
    fn a_member_no_listing_shows_keeps_its_group_until_it_has_ended() {
        // A listing that shows this process and no other, as a restricted /proc (`hidepid=2`) gives of another
        // user's processes.
        let proc = tempfile::tempdir().unwrap();
        std::fs::create_dir(proc.path().join(std::process::id().to_string())).unwrap();
        let mut member = Command::new("/bin/cat").process_group(0).stdin(Stdio::piped()).spawn().unwrap();
        let group = Pid::from_raw(i32::try_from(member.id()).unwrap()).unwrap();
        let (listed, hidden) = (group_lives_in(proc.path(), group, true), group_remains_in(proc.path(), group));
        drop(member.stdin.take());
        // Ended and not yet reaped, it still takes a signal. The system's own listing, which leaves no one out, shows
        // that it only waits; the same line in the stand-in, which does not list process 1, shows no such thing,
        // except to root, from whom nothing is left out.
        let _ = waitid(WaitId::Pid(group), WaitIdOptions::EXITED | WaitIdOptions::NOWAIT);
        let entry = proc.path().join(member.id().to_string());
        std::fs::create_dir(&entry).unwrap();
        std::fs::write(entry.join("stat"), format!("{} (cat) Z 1", member.id())).unwrap();
        let waiting = group_remains_in(std::path::Path::new("/proc"), group);
        let waiting_unseen = group_remains_in(proc.path(), group);
        let _ = member.wait();
        let gone = group_remains_in(proc.path(), group);
        assert!(!listed, "the stand-in listing showed the member");
        assert!(hidden, "a member no listing showed did not keep its group");
        assert!(!waiting, "a member that only waits to be reaped kept its group");
        assert!(waiting_unseen || rustix::process::geteuid().is_root(), "a listing that leaves processes out showed a group ended");
        assert!(!gone, "a group with no process left still counted");
    }

    #[test]
    fn a_scanning_driver_whose_status_the_system_took_leaves_the_check_a_kill_would() {
        // Another wait reaps each driver first, as the system does on a host that ignores SIGCHLD. The loss is seen
        // when the driver is looked at, or only at the kill.
        // A status seen before the system took it stays known, and leaves no check.
        for (scanning, looked_at, seen_first) in [(true, true, false), (true, false, false), (false, true, false), (true, true, true)] {
            let key = format!("status-taken-{scanning}-{looked_at}-{seen_first}");
            let mut lease = Some(crate::guard::lease(&key).unwrap());
            let mut driver = Driver::spawn(Command::new("/bin/sh").args(["-c", "exit 0"])).unwrap();
            driver.lease = Some(&mut lease);
            driver.scanning = scanning;
            let deadline = Instant::now() + Duration::from_secs(5);
            while seen_first && !matches!(driver.exited(), Ok(Some(_))) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            let reaped = waitid(WaitId::Pid(driver.pid), WaitIdOptions::EXITED);
            assert!(reaped.is_ok_and(|seen| seen.is_some()), "the stand-in for the system did not reap the driver");
            if looked_at {
                let seen = driver.exited();
                assert!(seen.as_ref().is_err_and(lost), "{seen:?}");
            } else {
                let _ = driver.signal(Signal::KILL);
            }
            assert_eq!(
                driver.unconfirmed().is_some(),
                scanning && !seen_first,
                "scanning {scanning}, looked at {looked_at}, seen first {seen_first}"
            );
        }
    }

    #[test]
    fn a_clean_end_stops_a_helper_that_closed_its_pipes() {
        use std::io::BufRead;
        let mut cmd = Command::new("/bin/sh");
        // The driver starts a helper in its group with its output closed, names it, and succeeds. The helper reads the
        // test's input, so only a stop ends it before the test does.
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).args(["-c", "exec 3<&0; cat <&3 >/dev/null 2>&1 & echo $!"]);
        let mut driver = Driver::spawn(&mut cmd).unwrap();
        let input = driver.child.stdin.take();
        let mut helper = String::new();
        std::io::BufReader::new(driver.child.stdout.take().unwrap()).read_line(&mut helper).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(driver.exited(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        driver.drained();
        drop(driver.finish());
        let stopped = !still_runs(helper.trim());
        drop(input);
        assert!(stopped, "a clean end left helper {} of the group running", helper.trim());
    }

    #[test]
    fn a_process_listing_that_does_not_show_this_process_leaves_the_group_unknown() {
        // No process can have this number (the system's highest is lower), so a real listing shows the group ended.
        let none = Pid::from_raw(i32::MAX).unwrap();
        assert!(!group_lives_in(std::path::Path::new("/proc"), none, true));
        // An empty directory, as where no process filesystem is mounted, cannot show that it ended.
        let empty = tempfile::tempdir().unwrap();
        assert!(group_lives_in(empty.path(), none, true), "an empty process listing counted the group as ended");
    }

    #[test]
    fn an_unreadable_process_counts_as_a_member_only_of_its_own_group() {
        // A listing as a restricted /proc (`hidepid`) gives one: this process, and another whose stat cannot be read.
        let mut other = Command::new("/bin/cat").process_group(0).stdin(Stdio::piped()).spawn().unwrap();
        let proc = tempfile::tempdir().unwrap();
        std::fs::create_dir(proc.path().join(std::process::id().to_string())).unwrap();
        // A directory in place of its stat line cannot be read as one.
        std::fs::create_dir_all(proc.path().join(other.id().to_string()).join("stat")).unwrap();
        let none = Pid::from_raw(i32::MAX).unwrap();
        let theirs = Pid::from_raw(i32::try_from(other.id()).unwrap()).unwrap();
        let (unrelated, member) = (group_lives_in(proc.path(), none, true), group_lives_in(proc.path(), theirs, true));
        drop(other.stdin.take());
        let _ = other.wait();
        assert!(!unrelated, "another group's unreadable process counted as a member");
        assert!(member, "a member whose state cannot be read counted as ended");
    }

    #[test]
    fn another_users_unreadable_process_leaves_a_clean_scan_its_lease() {
        // Needs a running process of another user that /proc lists without letting its stat line be read (`hidepid=1`),
        // named in CRAFT_SCANNER_UNREADABLE_PID; the WSL script for the hidepid checks sets it up.
        let Some(other) = std::env::var("CRAFT_SCANNER_UNREADABLE_PID").ok().and_then(|pid| pid.trim().parse::<u32>().ok()) else {
            craft_testkit::skip::skip("CRAFT_SCANNER_UNREADABLE_PID names no unreadable process of another user", craft_testkit::skip::REQUIRED_VAR);
            return;
        };
        let entry = std::path::Path::new("/proc").join(other.to_string());
        assert!(
            entry.exists() && std::fs::read(entry.join("stat")).is_err(),
            "missing prerequisite: /proc does not list process {other} with its stat line unreadable (mount it with hidepid=1)"
        );
        let key = format!("unreadable-other-{}", line!());
        let mut lease = Some(crate::guard::lease(&key).unwrap());
        let mut driver = Driver::spawn(&mut Command::new("/bin/true")).unwrap();
        driver.lease = Some(&mut lease);
        driver.hold_folder(tempfile::tempdir().unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(driver.exited(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        driver.drained();
        let kept = driver.finish();
        assert!(kept.is_some() && lease.is_some(), "another user's unreadable process kept a clean scan's lease or folder from it");
        // The scan ends its lease cleanly, as acquisition does after a clean scan, so a second scan gets the device at once.
        if let Some(lease) = lease {
            lease.ended(true);
        }
        assert!(crate::guard::lease(&key).is_ok(), "a second scan could not get the device after a clean one");
    }

    #[test]
    fn a_clean_query_stops_a_helper_that_closed_its_pipes() {
        let marks = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("/bin/sh");
        // The driver starts a helper in its group that waits to open a pipe nothing writes to, with its output closed,
        // names it, and succeeds.
        cmd.env("HOLD", marks.path().join("hold")).args(["-c", r#"mkfifo "$HOLD" && { cat "$HOLD" </dev/null >/dev/null 2>&1 & echo $!; }"#]);
        let helper = query_command(&mut cmd, &|| false, Duration::from_secs(10)).expect("the driver succeeded");
        assert!(!still_runs(helper.trim()), "a clean query left helper {} of the group running", helper.trim());
    }

    /// A driver that starts a helper in its group and waits; both read the returned input, so they live until the
    /// test kills them or drops it. The helper has started once the driver says so. A shell without job control gives
    /// a background command `/dev/null` as its input, so the helper is given the pipe through descriptor 3.
    fn driver_with_helper<'a>() -> (Driver<'a>, Option<std::process::ChildStdin>) {
        use std::io::BufRead;
        let mut cmd = Command::new("/bin/sh");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).args(["-c", "exec 3<&0; cat <&3 >/dev/null 2>&1 & echo started; exec cat >/dev/null"]);
        let mut driver = Driver::spawn(&mut cmd).unwrap();
        let input = driver.child.stdin.take();
        let mut said = String::new();
        std::io::BufReader::new(driver.child.stdout.take().unwrap()).read_line(&mut said).unwrap();
        assert_eq!(said.trim(), "started", "the helper did not start");
        (driver, input)
    }

    #[test]
    fn a_slow_anchor_after_a_clean_driver_leaves_the_lease_and_folder_with_the_caller() {
        let key = format!("slow-anchor-{}", line!());
        let mut lease = Some(crate::guard::lease(&key).unwrap());
        let (send, receive) = std::sync::mpsc::channel::<Cleanup>();
        // An anchor that outlasts the grace period after its pipe closes, as the test keeps a copy of the pipe: it is
        // killed by itself, and with no member left nothing goes to the worker. The test takes that period
        // (CLEANUP_GRACE) by design.
        let kept_pipe = std::cell::OnceCell::new();
        let reserve = || {
            use std::os::fd::AsFd;
            let anchor = Command::new("/bin/cat").process_group(0).stdin(Stdio::piped()).stdout(Stdio::null()).spawn()?;
            let _ = kept_pipe.set(anchor.stdin.as_ref().map(|pipe| pipe.as_fd().try_clone_to_owned()).transpose()?);
            Ok((anchor, send))
        };
        let mut driver = Driver::spawn_with(&mut Command::new("/bin/true"), reserve, |_| Ok(())).unwrap();
        driver.lease = Some(&mut lease);
        driver.hold_folder(tempfile::tempdir().unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(driver.exited(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        driver.drained();
        let group = driver.group;
        let kept = driver.finish();
        let ended = rustix::process::test_kill_process_group(group).is_err();
        if !ended {
            let _ = kill_process_group(group, Signal::KILL);
        }
        assert!(ended, "the slow anchor was left running");
        assert!(receive.try_recv().is_err(), "the worker was given a group with no member left");
        assert!(lease.is_some(), "the caller lost the lease of a driver it reaped");
        assert!(kept.is_some(), "the caller lost the folder of a driver it reaped");
    }

    #[test]
    fn a_member_left_behind_a_slow_anchor_keeps_the_lease_and_folder_from_the_caller() {
        use std::io::BufRead;
        let key = format!("slow-anchor-member-{}", line!());
        let mut lease = Some(crate::guard::lease(&key).unwrap());
        let (send, receive) = std::sync::mpsc::channel::<Cleanup>();
        // The anchor outlasts the grace period as above, and the driver leaves a helper in its group, as
        // `driver_with_helper` does. The test takes CLEANUP_GRACE twice by design: for the anchor, then for the helper.
        let kept_pipe = std::cell::OnceCell::new();
        let reserve = || {
            use std::os::fd::AsFd;
            let anchor = Command::new("/bin/cat").process_group(0).stdin(Stdio::piped()).stdout(Stdio::null()).spawn()?;
            let _ = kept_pipe.set(anchor.stdin.as_ref().map(|pipe| pipe.as_fd().try_clone_to_owned()).transpose()?);
            Ok((anchor, send))
        };
        let mut cmd = Command::new("/bin/sh");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).args(["-c", "exec 3<&0; cat <&3 >/dev/null 2>&1 & echo started; exec cat >/dev/null"]);
        let mut driver = Driver::spawn_with(&mut cmd, reserve, |_| Ok(())).unwrap();
        let input = driver.child.stdin.take();
        let mut said = String::new();
        std::io::BufReader::new(driver.child.stdout.take().unwrap()).read_line(&mut said).unwrap();
        assert_eq!(said.trim(), "started", "the helper did not start");
        driver.lease = Some(&mut lease);
        driver.hold_folder(tempfile::tempdir().unwrap());
        // The driver alone ends, and the group is released with no look at the process listing, as after one that
        // did not show the helper.
        let _ = rustix::process::kill_process(driver.pid, Signal::KILL);
        driver.reap();
        let kept = driver.finish();
        let job = receive.try_recv();
        // The helper reads the test's input, so it ends with it.
        drop(input);
        assert!(kept.is_none(), "the caller got the folder while a member of the group still ran");
        assert!(
            job.is_ok_and(|job| job.released && job.lease.is_some() && job.folder.is_some()),
            "the lease and folder did not go to the worker while a member of the group still ran"
        );
    }

    #[test]
    fn a_denied_stop_hands_the_running_driver_to_a_reaper() {
        let key = format!("denied-stop-{}", line!());
        let mut lease = Some(crate::guard::lease(&key).unwrap());
        let mut driver = Driver::spawn(Command::new("/bin/sh").args(["-c", "read -r line"]).stdin(Stdio::piped())).unwrap();
        driver.lease = Some(&mut lease);
        let input = driver.child.stdin.take();
        let group = driver.group;
        let denied = driver.send(Signal::KILL, |_, _| Err(rustix::io::Errno::PERM));
        assert!(denied.is_err());
        assert!(driver.anchor.stdin.is_none());
        drop(driver);
        drop(lease);
        assert!(crate::guard::lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy));
        assert!(rustix::process::test_kill_process_group(group).is_ok());
        drop(input);
        assert!(!still_runs(&group.as_raw_nonzero().get().to_string()));
    }

    #[test]
    fn a_driver_reaped_during_stop_cannot_leave_acquisition_polling() {
        let mut driver = Driver::spawn(&mut Command::new("/bin/true")).unwrap();
        let pid = driver.pid;
        let result = driver.send(Signal::KILL, |group, signal| {
            kill_process_group(group, signal)?;
            waitid(WaitId::Pid(pid), WaitIdOptions::EXITED)?;
            Ok(())
        });
        assert!(result.is_err_and(|error| lost(&error)));
    }

    #[test]
    fn a_driver_the_system_reaped_first_leaves_its_group_number_held_until_the_last_signal() {
        use rustix::process::test_kill_process_group;
        // A host that ignores SIGCHLD has the system reap the driver the moment it exits; here another wait reaps it
        // first, as the system would.
        let mut driver = Driver::spawn(Command::new("/bin/sh").args(["-c", "exit 0"])).unwrap();
        let reaped = waitid(WaitId::Pid(driver.pid), WaitIdOptions::EXITED);
        assert!(reaped.is_ok_and(|seen| seen.is_some()), "the stand-in for the system did not reap the driver");
        let seen = driver.exited();
        assert!(seen.as_ref().is_err_and(lost), "{seen:?}");
        assert!(matches!(driver.exited(), Ok(None)), "a lost driver is waited for again");
        // The group's number is still this driver's, so a stop sent now reaches no other process.
        let group = driver.group;
        assert!(test_kill_process_group(group).is_ok(), "the group's number was let go with the driver");
        driver.signal(Signal::KILL).unwrap();
        driver.reap();
        assert!(test_kill_process_group(group).is_err(), "the group outlived its last signal");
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
