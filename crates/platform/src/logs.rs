//! The app's log: `log::` records go to standard error and to a log file a bug report can attach,
//! and [`crash`] writes panics to a crash log.
//!
//! A launch from a desktop menu has no terminal, so without the file every `log::warn!` (a GPU
//! fallback, a lost device, a panicked worker) is gone. The file is `<dir>/<app>.log` in a
//! directory the app chooses (PhotoCraft: `<settings dir>/logs`; FilmCraft: `<data dir>/Logs`,
//! which Help › Reveal Log Files opens). Each start moves the previous log to `<app>.1.log` and
//! that one to `.2`, so the log of a run that crashed survives the next launch. A start while
//! another instance still writes `<app>.log` leaves it alone and writes `<app>-<pid>.log`.
//! On native targets, `AppLogger::log_paths` lists the log of this run and those of earlier runs.
//!
//! Levels: `info` for the app's own crates and for craft-dialogs, whose lines tell how a file
//! dialog ended, `warn` for the rest (wgpu and naga are chatty).
//! `RUST_LOG` replaces that with env_logger-style directives (`debug`, `warn,photocraft_gpu=trace`);
//! a directive ending in `*` matches every target starting with it (`photocraft*=debug`). No
//! directive raises `ureq_proto::util` and `ureq::util` above `debug`. At `trace` the HTTP client
//! writes request bytes under the first, access tokens included, and whole addresses in its other
//! lines because of the second.
//!
//! Records logged before the directory is known are kept (up to [`MAX_PENDING`]) and written
//! once the file is attached. Writing never panics: a file that can't be created or written
//! leaves standard error as the only sink. A record takes the sink lock for one `write_all` of an
//! already formatted line, so a realtime thread that logs never waits on more than one line.
//!
//! ```ignore
//! const NAMES: LogNames = LogNames::new("photocraft");
//! let logger = craft_platform::logs::install(NAMES);
//! logs::crash::install("PhotoCraft", VERSION, None);
//! // after argument parsing, once the settings directory is known:
//! if let (Some(logger), Some(dir)) = (logger, config_dir()) {
//!     match logger.attach_dir(&dir.join("logs")) {
//!         Ok(path) => log::info!("PhotoCraft {version}, log file {}", path.display()),
//!         Err(e) => log::warn!("no log file: {e}"),
//!     }
//!     logs::crash::install("PhotoCraft", VERSION, Some(dir.join("logs")));
//! }
//! ```

pub mod crash;

#[cfg(not(target_arch = "wasm32"))]
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use craft_host::time::SystemTime;
use log::LevelFilter;

/// How many previous logs are kept (`<app>.1.log` … `<app>.<KEEP>.log`), and how many
/// side-by-side instance logs of exited instances.
pub const KEEP: usize = 2;
/// The log file stops growing past this size, with one line saying so (a runaway warning can't
/// fill the disk).
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Records kept in memory until the log file is attached.
pub const MAX_PENDING: usize = 512;
/// Held while one start rotates and prunes the logs, so two starts at once can't interleave, and while
/// [`AppLogger::log_paths`], [`AppLogger::hand_over`] and [`AppLogger::take_back`] look at the other locks or change them.
pub const ROTATE_LOCK: &str = "rotate.lock";

/// The app's log file names, from its lower-case name: `photocraft` gives `photocraft.log`,
/// `photocraft.1.log`, `photocraft-<pid>.log`, the owner lock `photocraft.lock`, and the default
/// filter `warn,photocraft*=info`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogNames {
    stem: &'static str,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code, reason = "the file side is native only"))]
impl LogNames {
    /// Names for the app `stem`, the lower-case app name its crates start with.
    pub const fn new(stem: &'static str) -> Self {
        Self { stem }
    }

    /// The current log file's name: `<stem>.log`.
    pub fn file(&self) -> String {
        // pc: apps/photocraft/src/logging.rs:29
        format!("{}.log", self.stem)
    }

    /// The filter when `RUST_LOG` is unset or blank: `warn,<stem>*=info,craft_dialogs=info`.
    pub fn default_filter(&self) -> String {
        // pc: apps/photocraft/src/logging.rs:37
        format!("warn,{}*=info,craft_dialogs=info", self.stem)
    }

    /// `<stem>.<n>.log`, and [`Self::file`] for `n == 0`.
    fn numbered(&self, n: usize) -> String {
        // pc: apps/photocraft/src/logging.rs:126
        if n == 0 { self.file() } else { format!("{}.{n}.log", self.stem) }
    }

    /// The lock file the instance writing [`Self::file`] holds until it exits: `<stem>.lock`. A
    /// separate file, since Windows locks are mandatory and a locked log couldn't be opened for a
    /// bug report while the app runs.
    fn owner_lock(&self) -> String {
        // pc: apps/photocraft/src/logging.rs:133
        format!("{}.lock", self.stem)
    }

    /// The lock file a run that handed [`Self::file`] over holds while it can still write that log, which is now
    /// [`Self::numbered`]`(n)`: `<stem>.writer.lock`, then `<stem>.<n>.writer.lock`.
    fn writer_lock(&self, n: usize) -> String {
        if n == 0 { format!("{}.writer.lock", self.stem) } else { format!("{}.{n}.writer.lock", self.stem) }
    }

    /// The log of an instance started while another one wrote [`Self::file`]: `<stem>-<pid>.log`.
    fn instance_log(&self, pid: u32) -> String {
        // pc: apps/photocraft/src/logging.rs:138
        format!("{}-{pid}.log", self.stem)
    }

    /// The lock marking [`Self::instance_log`] as in use: `<stem>-<pid>.lock`.
    fn instance_lock(&self, pid: u32) -> String {
        // pc: apps/photocraft/src/logging.rs:143
        format!("{}-{pid}.lock", self.stem)
    }

    /// The marker [`AppLogger::hand_over`] leaves for a replacement with the same pid:
    /// `<stem>-<pid>.restart`. Only a start that finds it appends to [`Self::instance_log`].
    fn restart_marker(&self, pid: u32) -> String {
        format!("{}-{pid}.restart", self.stem)
    }

    /// The process id in an instance log's file name; `None` for any other name.
    fn instance_pid(&self, name: &str) -> Option<u32> {
        // pc: apps/photocraft/src/logging.rs:148
        let digits = name.strip_prefix(self.stem)?.strip_prefix('-')?.strip_suffix(".log")?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok()
    }

    /// An earlier run's [`Self::instance_log`] that a start under the same pid moved aside instead
    /// of appending to it: `<stem>-<pid>.<n>.log`, with `n` from 1.
    fn retired_log(&self, pid: u32, n: u32) -> String {
        format!("{}-{pid}.{n}.log", self.stem)
    }

    /// Whether `name` is a [`Self::retired_log`] name.
    fn is_retired_log(&self, name: &str) -> bool {
        let Some(rest) = name.strip_prefix(self.stem).and_then(|r| r.strip_prefix('-')).and_then(|r| r.strip_suffix(".log")) else {
            return false;
        };
        let Some((pid, n)) = rest.split_once('.') else { return false };
        [pid, n].iter().all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    }
}

/// Per-target level filter parsed from env_logger-style directives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    default: LevelFilter,
    directives: Vec<(String, LevelFilter)>,
}

impl Filter {
    /// Parse `spec` (`warn,photocraft*=info`). Unknown levels and empty parts are skipped; a bare
    /// target name turns everything from it on (as env_logger does). Without a bare level,
    /// targets no directive names log errors only. Never panics.
    pub fn parse(spec: &str) -> Self {
        // pc: apps/photocraft/src/logging.rs:49
        let mut f = Self { default: LevelFilter::Error, directives: Vec::new() };
        for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part.split_once('=') {
                Some((name, level)) => {
                    let name = name.trim();
                    if let (false, Some(level)) = (name.is_empty(), parse_level(level)) {
                        f.directives.push((name.to_owned(), level));
                    }
                }
                None => match parse_level(part) {
                    Some(level) => f.default = level,
                    None => f.directives.push((part.to_owned(), LevelFilter::Trace)),
                },
            }
        }
        f
    }

    /// The level for `target`: the most specific matching directive (`a` matches `a` and `a::b`,
    /// not `ab`; `a*` matches every target starting with `a`), else the default. The HTTP client's
    /// targets that can write a credential at trace level get at most debug, whatever a directive
    /// says ([`craft_http_log::level_for`]).
    pub fn level_for(&self, target: &str) -> LevelFilter {
        // pc: apps/photocraft/src/logging.rs:70
        let matching = self.directives.iter().filter(|(name, _)| matches(name, target));
        let level = matching.max_by_key(|(name, _)| name.len()).map_or(self.default, |(_, level)| *level);
        craft_http_log::level_for(target, level)
    }

    /// The most verbose level any target can reach, for `log::set_max_level`.
    pub fn max(&self) -> LevelFilter {
        // pc: apps/photocraft/src/logging.rs:75
        self.directives.iter().map(|(name, level)| craft_http_log::level_for(name, *level)).fold(self.default, Ord::max)
    }
}

fn parse_level(s: &str) -> Option<LevelFilter> {
    s.trim().parse().ok()
}

/// `name` matches `target` itself and its submodules; `name*` matches every target starting with `name`.
fn matches(name: &str, target: &str) -> bool {
    match name.strip_suffix('*') {
        Some(prefix) => target.starts_with(prefix),
        None => target.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with("::")),
    }
}

/// A lock file that is unlocked when dropped; unlocking a file whose lock this process did not
/// take has no effect. Closing the file alone does not release a Unix lock while another copy of
/// its descriptor is open, such as the copy a child process holds while another thread starts it,
/// and a later start in this process would then find the log in use.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct HeldFile(File);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for HeldFile {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Take `file`'s lock without waiting: `Ok(true)` holds it, `Ok(false)` when another holder has it.
#[cfg(not(target_arch = "wasm32"))]
fn try_hold(file: &File) -> std::io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn rotate_locked(dir: &Path, names: LogNames) -> std::io::Result<LogFile> {
    prune_instance_logs(dir, names, None);
    let owner = HeldFile(craft_atomic::open_lock_file(&dir.join(names.owner_lock()))?);
    let state = try_hold(&owner.0);
    if let Ok(false) = state {
        let pid = std::process::id();
        let lock = HeldFile(craft_atomic::open_lock_file(&dir.join(names.instance_lock(pid)))?);
        let state = try_hold(&lock.0);
        // Another logger in this process writes the file. Appending without the lock would let a
        // later start move the file aside, and prune it, while this logger still writes to it.
        if let Ok(false) = state {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "instance log is in use by another logger"));
        }
        let can_retire = state.is_ok();
        let held = state.unwrap_or(false);
        let path = dir.join(names.instance_log(pid));
        // Appended to only after a hand-over under this pid (a Unix `exec` restart), whose run
        // wrote this file. Otherwise, when this start holds the lock, it moves a non-empty file
        // aside to `<stem>-<pid>.<n>.log` and starts a new one: an operating system that reuses the pid of a finished instance
        // must not add a new run to that instance's log, even when that instance ended between
        // its hand-over and its `exec` and left its marker behind. The earlier records are kept
        // when the marker was never written or cannot be checked (no process identity), and
        // when neither a move nor a copy works the new run is appended to the file instead.
        let marker = dir.join(names.restart_marker(pid));
        let trusted_restart = restart_marker_is_ours(&marker);
        let retired = if !trusted_restart && can_retire { retire_instance_log(dir, names, pid, &path) } else { Ok(None) };
        let restart = trusted_restart || !can_retire || retired.is_err();
        if let Ok(Some(archived)) = &retired {
            // Keep the moved-aside logs within KEEP, counting the one just added.
            prune_instance_logs(dir, names, Some(archived));
        }
        let _ = std::fs::remove_file(&marker);
        // Readable as well, so that attaching can see whether the earlier run capped the file.
        // A file that allows writing but not reading is still written, without that check.
        let open = |read: bool| {
            let mut options = OpenOptions::new();
            options.create(true).read(read);
            if restart {
                options.append(true);
            } else {
                options.write(true).truncate(true);
            }
            options.open(&path)
        };
        let file = match open(true) {
            Ok(file) => file,
            Err(_) => open(false)?,
        };
        return Ok(LogFile { path, file, owner: held.then_some(lock), append_fallback: restart && !trusted_restart });
    }
    // This start holds the owner lock (or the file system has no locks).
    let held = state.unwrap_or(false);
    for n in (1..=KEEP).rev() {
        move_log(dir, names, n)?;
    }
    let path = dir.join(names.numbered(0));
    let file = File::create(&path)?;
    Ok(LogFile { path, file, owner: held.then_some(owner), append_fallback: false })
}

/// Moves the log [`LogNames::numbered`]`(n - 1)`, when there is one, to the name of number `n`, over the log there. An
/// error leaves both logs as they are.
#[cfg(not(target_arch = "wasm32"))]
fn move_log(dir: &Path, names: LogNames, n: usize) -> std::io::Result<()> {
    let (log, writer) = (dir.join(names.numbered(n - 1)), dir.join(names.writer_lock(n - 1)));
    let moved = dir.join(names.writer_lock(n));
    // The lock of a run that still writes the log goes with it, and goes first: without its lock the log would pass for
    // that of an ended run.
    let held = std::fs::symlink_metadata(&log).is_ok() && is_held(&writer);
    // The run of the log that is there can still write it, so its lock is kept until that log is replaced.
    let aside = dir.join(format!("{}.old", names.writer_lock(n)));
    let replaced = held && std::fs::symlink_metadata(&moved).is_ok_and(|lock| lock.is_file()) && is_held(&moved);
    if replaced {
        std::fs::rename(&moved, &aside)?;
    }
    let put_back = || {
        if replaced {
            let _ = std::fs::rename(&aside, &moved);
        }
    };
    if held {
        std::fs::rename(&writer, &moved).inspect_err(|_| put_back())?;
    }
    match std::fs::rename(&log, dir.join(names.numbered(n))) {
        Ok(()) if held => {
            if replaced {
                let _ = std::fs::remove_file(&aside);
            }
        }
        Ok(()) => {
            // It belongs to the log that was there.
            let _ = std::fs::remove_file(&moved);
        }
        Err(e) => {
            if held {
                let _ = std::fs::rename(&moved, &writer);
                put_back();
            }
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e);
            }
        }
    }
    // One left behind belongs to no log.
    let _ = std::fs::remove_file(&writer);
    Ok(())
}

/// The most [`LogNames::retired_log`] names a start tries for one pid.
#[cfg(not(target_arch = "wasm32"))]
const RETIRED_NAMES: u32 = 1000;

/// Move the non-empty instance log at `path` to the first free [`LogNames::retired_log`] name.
/// Returns the archive path, or `None` for a missing or empty file. A file that cannot be
/// archived or is not a regular file returns an error. The archive's modification time is set
/// to now.
#[cfg(not(target_arch = "wasm32"))]
fn retire_instance_log(dir: &Path, names: LogNames, pid: u32, path: &Path) -> std::io::Result<Option<PathBuf>> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if !m.is_file() => return Err(std::io::Error::other("instance log is not a regular file")),
        Ok(m) if m.len() > 0 => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let Some(free) = (1..=RETIRED_NAMES).map(|n| dir.join(names.retired_log(pid, n))).find(|p| std::fs::symlink_metadata(p).is_err()) else {
        return Err(std::io::Error::other("no free instance log archive name"));
    };
    // A file that cannot be renamed (on Windows, another reader without delete sharing) is
    // copied; the caller then truncates the original.
    if std::fs::rename(path, &free).is_err() {
        copy_aside(path, &free)?;
    }
    // A read-only log is opened for reading, which is enough to set the time where the system allows it.
    let now = std::time::SystemTime::now();
    let touched = File::options().write(true).open(&free).and_then(|f| f.set_modified(now));
    if touched.is_err() {
        let _ = File::open(&free).and_then(|f| f.set_modified(now));
    }
    Ok(Some(free))
}

/// Copy `path` to `free` through `<free>.tmp`. A temporary file left by a run under this pid that
/// stopped during its copy is removed first; [`ROTATE_LOCK`] keeps other starts out meanwhile.
#[cfg(not(target_arch = "wasm32"))]
fn copy_aside(path: &Path, free: &Path) -> std::io::Result<()> {
    let temporary = free.with_extension("log.tmp");
    match std::fs::remove_file(&temporary) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut target = File::options().write(true).create_new(true).open(&temporary)?;
    let copied: std::io::Result<()> = (|| {
        let mut source = File::open(path)?;
        std::io::copy(&mut source, &mut target)?;
        Ok(())
    })();
    drop(target);
    let copied = copied.and_then(|()| std::fs::rename(&temporary, free));
    if copied.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    copied
}

/// How long a restart marker stays valid. An `exec` replacement opens its log within this time;
/// an older marker was left by an instance that ended before its replacement started.
#[cfg(not(target_arch = "wasm32"))]
const RESTART_MARKER_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// The longest restart marker [`restart_marker_is_ours`] reads; a longer one is not ours.
#[cfg(not(target_arch = "wasm32"))]
const RESTART_MARKER_MAX: u64 = 256;

/// This process's identity as the kernel records it, which an `exec` keeps and a new process
/// under a reused pid does not share: the boot id and the process start time, read from `/proc`
/// on Linux, and the start date and time `ps` reports on other Unix systems. `None` on Windows
/// or when it cannot be read.
#[cfg(not(target_arch = "wasm32"))]
fn process_start() -> Option<String> {
    if cfg!(windows) {
        return None;
    }
    if !cfg!(any(target_os = "linux", target_os = "android")) {
        // A fixed path, time zone and locale, so that the text is the same after an `exec` whose
        // environment differs.
        let out = std::process::Command::new("/bin/ps")
            .args(["-o", "lstart=", "-p", &std::process::id().to_string()])
            .env("TZ", "UTC0")
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let start = String::from_utf8(out.stdout).ok()?;
        let start = start.trim();
        return (out.status.success() && !start.is_empty()).then(|| format!("ps {start}"));
    }
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    // The fields after the command name, which is in parentheses and may hold spaces and bytes that
    // are not UTF-8; the start time is field 22 of the line, the 20th after the name.
    let stat = std::fs::read("/proc/self/stat").ok()?;
    let stat = String::from_utf8_lossy(&stat);
    let rest = stat.get(stat.rfind(')')? + 1..)?;
    let start = rest.split_whitespace().nth(19)?;
    Some(format!("{} {start}", boot.trim()))
}

/// Whether the restart marker at `path` was left by this process before an `exec`, not under the
/// same pid by an earlier process: the marker must hold this process's [`process_start`], at any
/// age. Where that cannot be read, no marker is ours and the log starts over.
#[cfg(not(target_arch = "wasm32"))]
fn restart_marker_is_ours(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = File::open(path) else { return false };
    let Some(identity) = process_start() else { return false };
    let mut recorded = String::new();
    if file.take(RESTART_MARKER_MAX + 1).read_to_string(&mut recorded).is_err()
        || u64::try_from(recorded.len()).unwrap_or(u64::MAX) > RESTART_MARKER_MAX
    {
        return false;
    }
    recorded.trim() == identity
}

/// Whether the restart marker at `path` exists and is younger than [`RESTART_MARKER_AGE`].
#[cfg(not(target_arch = "wasm32"))]
fn marker_is_fresh(path: &Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|at| SystemTime::now().duration_since(at).map_or(true, |age| age < RESTART_MARKER_AGE))
}

/// Whether a running instance holds the lock file at `path`. A missing file means nobody holds it; an unknown lock state
/// counts as held.
#[cfg(not(target_arch = "wasm32"))]
fn is_held(path: &Path) -> bool {
    // Opened only to write, as the instance does: it can hold a lock file that can't be read.
    match craft_atomic::open_existing_lock_file(OpenOptions::new().write(true), path) {
        Ok(lock) => !try_hold(&HeldFile(lock).0).unwrap_or(false),
        // A lock file is there that this process may not open, so its state is unknown.
        Err(e) => e.kind() == std::io::ErrorKind::PermissionDenied,
    }
}

/// Whether the instance `pid` still writes its [`LogNames::instance_log`].
#[cfg(not(target_arch = "wasm32"))]
fn instance_runs(dir: &Path, names: LogNames, pid: u32) -> bool {
    // A restart marker younger than a minute means a Unix `exec` replacement is about to reopen
    // the log; its lock is released until then. An older marker was left by a handover whose
    // replacement never started, and its log is like that of any other ended instance.
    is_held(&dir.join(names.instance_lock(pid))) || marker_is_fresh(&dir.join(names.restart_marker(pid)))
}

/// The logs in `dir` of runs that have ended, without `current`, the last written first.
#[cfg(not(target_arch = "wasm32"))]
fn earlier_logs(dir: &Path, names: LogNames, current: Option<&Path>) -> Vec<PathBuf> {
    // A start meanwhile must not take the look at a lock for an instance that holds it.
    let _guard = rotation_lock(dir);
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut ended: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        let Some(name) = name.to_str().filter(|_| Some(path.as_path()) != current) else { continue };
        let has_ended = if name == names.file() {
            !is_held(&dir.join(names.owner_lock())) && !is_held(&dir.join(names.writer_lock(0)))
        } else if let Some(pid) = names.instance_pid(name) {
            !instance_runs(dir, names, pid)
        } else if let Some(n) = (1..=KEEP).find(|&n| name == names.numbered(n)) {
            !is_held(&dir.join(names.writer_lock(n)))
        } else {
            names.is_retired_log(name)
        };
        if has_ended
            && let Ok(file) = entry.metadata()
            && file.is_file()
        {
            ended.push((file.modified().unwrap_or(craft_host::time::UNIX_EPOCH), path));
        }
    }
    ended.sort_unstable_by(|(a, a_path), (b, b_path)| b.cmp(a).then_with(|| a_path.cmp(b_path)));
    ended.into_iter().map(|(_, path)| path).collect()
}

/// Remove the logs of exited side-by-side instances, all but the newest [`KEEP`]. A log whose
/// lock is held belongs to a running instance and stays. Failures are ignored: pruning only
/// saves disk space.
#[cfg(not(target_arch = "wasm32"))]
fn prune_instance_logs(dir: &Path, names: LogNames, protected: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut finished: Vec<(SystemTime, u32)> = Vec::new();
    // Logs moved aside by `retire_instance_log` belong to finished runs and have no lock.
    let mut retired: Vec<(SystemTime, PathBuf)> = Vec::new();
    // This process's own log is never pruned: after a Unix `exec` restart its lock is released
    // until the replacement reopens the log.
    let own = std::process::id();
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(|n| names.is_retired_log(n)) {
            let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(craft_host::time::UNIX_EPOCH);
            retired.push((modified, entry.path()));
            continue;
        }
        let Some(pid) = entry.file_name().to_str().and_then(|n| names.instance_pid(n)).filter(|&pid| pid != own) else { continue };
        if !instance_runs(dir, names, pid) {
            let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(craft_host::time::UNIX_EPOCH);
            finished.push((modified, pid));
        }
    }
    finished.sort_unstable_by(|a, b| b.cmp(a));
    for &(_, pid) in finished.iter().skip(KEEP) {
        let _ = std::fs::remove_file(dir.join(names.instance_log(pid)));
        let _ = std::fs::remove_file(dir.join(names.instance_lock(pid)));
        let _ = std::fs::remove_file(dir.join(names.restart_marker(pid)));
    }
    retired.sort_unstable_by(|a, b| {
        let a_protected = protected == Some(a.1.as_path());
        let b_protected = protected == Some(b.1.as_path());
        b_protected.cmp(&a_protected).then_with(|| b.cmp(a))
    });
    for (_, path) in retired.iter().skip(KEEP) {
        let _ = std::fs::remove_file(path);
    }
}

/// The line that ends a file at its size cap.
#[cfg(not(target_arch = "wasm32"))]
fn cap_note(max_bytes: u64) -> String {
    format!("log file reached {max_bytes} bytes; later records go to standard error only\n")
}

/// Whether `file` (`len` bytes long) ends with the line [`cap_note`]`(max_bytes)`, or `None` when
/// the file cannot be read. The file position is restored afterwards.
#[cfg(not(target_arch = "wasm32"))]
fn ends_with_cap_note(file: &File, len: u64, max_bytes: u64) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let note = cap_note(max_bytes);
    let note_len = u64::try_from(note.len()).unwrap_or(u64::MAX);
    // The note and the byte before it, which must be a newline unless the note starts the file. A
    // file shorter than the note is read whole, so an unreadable one still returns `None`.
    let before = len.checked_sub(note_len);
    let start = before.map_or(0, |b| b.saturating_sub(1));
    let mut reader = file;
    let position = reader.stream_position().ok()?;
    let mut tail = Vec::new();
    let read = reader.seek(SeekFrom::Start(start)).is_ok() && reader.take(len - start).read_to_end(&mut tail).is_ok();
    if reader.seek(SeekFrom::Start(position)).is_err() || !read {
        return None;
    }
    let Some(before) = before else { return Some(false) };
    let body = if before == 0 { &tail[..] } else { tail.strip_prefix(b"\n").unwrap_or(&[]) };
    Some(body == note.as_bytes())
}

/// Whether an earlier run's log `file` (`len` bytes long), appended to after it could not be moved
/// aside, can take none of `sink`'s records: it ends with the cap note, or its first kept record
/// (one byte when none is kept) would take it past the size cap.
#[cfg(not(target_arch = "wasm32"))]
fn fallback_is_full(file: &File, len: u64, sink: &Sink) -> bool {
    if ends_with_cap_note(file, len, sink.max_bytes).unwrap_or(len > sink.max_bytes) {
        return true;
    }
    let first = sink.pending.first().map_or(1, |line| u64::try_from(line.len()).unwrap_or(u64::MAX));
    len.saturating_add(first) > sink.max_bytes
}

impl Sink {
    #[cfg(not(target_arch = "wasm32"))]
    fn append(&mut self, line: &str) {
        if self.capped {
            return;
        }
        let Some(file) = self.file.as_mut() else { return };
        let len = u64::try_from(line.len()).unwrap_or(u64::MAX);
        let text = if self.written.saturating_add(len) > self.max_bytes {
            self.capped = true;
            cap_note(self.max_bytes)
        } else {
            self.written = self.written.saturating_add(len);
            line.to_owned()
        };
        // A full disk or a vanished file must not take the app down: drop the file sink and
        // stop keeping lines, since no file will come.
        if file.write_all(text.as_bytes()).is_err() {
            self.file = None;
            self.capped = true;
        }
    }
}

/// `2026-10-08T07:59:17.728Z`: UTC with milliseconds. A clock before 1970 reads as the epoch; a
/// year past 9999 is written in full, without a `+`. The date comes from
/// [`craft_i18n::DateTime::from_unix`], which also converts years past chrono's range.
pub fn timestamp(t: SystemTime) -> String {
    // pc: apps/photocraft/src/logging.rs:96
    let since = t.duration_since(craft_host::time::UNIX_EPOCH).unwrap_or_default();
    let secs = i64::try_from(since.as_secs()).unwrap_or(i64::MAX);
    let at = craft_i18n::DateTime::from_unix(secs, craft_i18n::TimeZone::Utc);
    let (y, m, d) = (at.date.year, at.date.month, at.date.day);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", at.hour, at.minute, at.second, since.subsec_millis())
}

/// One formatted line in the form `<timestamp> <LEVEL> [<thread>] <target>: <message>\n`.
/// A trailing `\n` or `\r\n` of the message is dropped.
///
/// Line breaks and other control characters in the timestamp, thread, target and message are
/// escaped (`\n`, `\u{1b}`). Tabs are kept.
pub fn format_line(ts: &str, level: log::Level, thread: &str, target: &str, message: &str) -> String {
    // pc: apps/photocraft/src/logging.rs:245
    let message = message.strip_suffix('\n').map_or(message, |line| line.strip_suffix('\r').unwrap_or(line));
    format!("{} {level:<5} [{}] {}: {}\n", one_line(ts), one_line(thread), one_line(target), one_line(message))
}

/// `text` with its line breaks and other control characters, but for tabs, written as escapes.
fn one_line(text: &str) -> std::borrow::Cow<'_, str> {
    let escaped = |c: char| (c.is_control() && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}');
    if !text.contains(escaped) {
        return text.into();
    }
    let mut line = String::with_capacity(text.len());
    for c in text.chars() {
        if escaped(c) {
            line.extend(c.escape_default());
        } else {
            line.push(c);
        }
    }
    line.into()
}

/// The log files [`AppLogger::log_paths`] found.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LogPaths {
    /// The log of this run; `None` when it has no file or after [`AppLogger::stderr_only`], and after
    /// [`AppLogger::hand_over`] of `<app>.log` until [`AppLogger::take_back`] returns `true`.
    pub current: Option<PathBuf>,
    /// The logs of runs that have ended, the last written first. A log that was handed over is not here while the run
    /// that wrote it goes on.
    pub earlier: Vec<PathBuf>,
}

/// A log file opened by [`rotate`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct LogFile {
    /// The log file's path.
    pub path: PathBuf,
    /// The open file, for writing.
    pub file: File,
    /// The held lock that marks `path` as in use, until the logger is dropped; `None` where the
    /// file system has no locks.
    owner: Option<HeldFile>,
    /// The new run appends to an earlier run's instance log that could not be moved aside.
    append_fallback: bool,
}

/// Open a log file in `dir` (created if missing).
///
/// Normally the previous logs shift up one (`.log` → `.1.log` → … → `.<KEEP>.log`, the oldest
/// dropped) and the file is fresh and empty. While another instance holds the owner lock, the
/// chain is left alone and this start writes `<stem>-<pid>.log`: rotating would move that
/// instance's live log away. It appends to that file only after a hand-over under the same pid
/// (see [`AppLogger::hand_over`]). Otherwise it moves a non-empty file aside to
/// `<stem>-<pid>.<n>.log` first, and appends when that move fails. While another logger in this
/// process holds the file's lock, it returns an error with kind `WouldBlock`. Instance logs of exited instances, and the moved-aside logs, are each pruned to
/// the newest [`KEEP`]. A handed-over log that is still written stays where it is, and this returns the error, when its
/// `<stem>.writer.lock` cannot move with it. On a file system without locks every start rotates. [`ROTATE_LOCK`] serialises two starts at once.
#[cfg(not(target_arch = "wasm32"))]
pub fn rotate(dir: &Path, names: LogNames) -> std::io::Result<LogFile> {
    // pc: apps/photocraft/src/logging.rs:177 (rotate_locked :186, prune_instance_logs :214)
    std::fs::create_dir_all(dir)?;
    let guard = rotation_lock(dir);
    let log = rotate_locked(dir, names);
    drop(guard);
    log
}

/// Takes [`ROTATE_LOCK`] in `dir`. It waits only for the few file operations of another holder; `None` without locking
/// support, and the caller goes on.
#[cfg(not(target_arch = "wasm32"))]
fn rotation_lock(dir: &Path) -> Option<HeldFile> {
    craft_atomic::open_lock_file(&dir.join(ROTATE_LOCK)).ok().filter(|lock| lock.lock().is_ok()).map(HeldFile)
}

/// Where formatted lines go besides standard error: kept in memory until a file is attached,
/// then appended to it until it reaches its size cap.
#[cfg_attr(target_arch = "wasm32", allow(dead_code, reason = "the file side is native only"))]
#[derive(Debug)]
pub struct Sink {
    #[cfg(not(target_arch = "wasm32"))]
    file: Option<File>,
    pending: Vec<String>,
    dropped: usize,
    written: u64,
    max_bytes: u64,
    capped: bool,
}

impl Sink {
    /// An empty sink whose file stops at `max_bytes`.
    pub fn new(max_bytes: u64) -> Self {
        // pc: apps/photocraft/src/logging.rs:262
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            file: None,
            pending: Vec::new(),
            dropped: 0,
            written: 0,
            max_bytes,
            capped: false,
        }
    }

    /// Append `line` to the file, or keep it (up to [`MAX_PENDING`], counting the rest) until
    /// [`Self::attach`].
    pub fn write(&mut self, line: &str) {
        // pc: apps/photocraft/src/logging.rs:267
        if self.capped {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.file.is_some() {
            self.append(line);
            return;
        }
        if self.pending.len() < MAX_PENDING {
            self.pending.push(line.to_owned());
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// Start writing to `file`, counting the bytes it already holds toward `max_bytes`: first the kept lines, then, if any were dropped, the line
    /// `{n} earlier log lines were dropped before the log file was opened\n`. A line that would
    /// take the file past `max_bytes` is replaced by
    /// `log file reached {max_bytes} bytes; later records go to standard error only\n` and nothing
    /// follows it. A file that already ends with that note gets nothing more, and the kept lines
    /// are dropped. A write error drops the file and stops keeping lines (no file will come).
    /// Returns `false` when the file was not installed because it was already capped.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn attach(&mut self, file: File) -> bool {
        // pc: apps/photocraft/src/logging.rs:280
        // A file appended to (a restart's instance log) counts the bytes it already holds.
        self.written = file.metadata().map_or(0, |m| m.len());
        // A file that already ends with the cap note was capped by the run before this one: write
        // nothing more to it, so each restart does not add another note. A file that cannot be
        // read counts as capped once it is past `max_bytes`.
        let capped = ends_with_cap_note(&file, self.written, self.max_bytes).unwrap_or(self.written > self.max_bytes);
        if capped {
            self.pending = Vec::new();
            self.dropped = 0;
            self.capped = true;
            return false;
        }
        // A sink an earlier failed attach switched to standard error only writes to this file.
        self.capped = false;
        self.file = Some(file);
        for line in std::mem::take(&mut self.pending) {
            self.append(&line);
        }
        if self.dropped > 0 {
            let note = format!("{} earlier log lines were dropped before the log file was opened\n", self.dropped);
            self.dropped = 0;
            self.append(&note);
        }
        true
    }

    /// No file will come: drop the kept lines and keep none from now on.
    pub fn close(&mut self) {
        // filmcraft: apps/filmcraft/src/logging.rs:202
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.file = None;
        }
        self.pending = Vec::new();
        self.dropped = 0;
        self.capped = true;
    }
}

/// The installed logger: a [`Filter`], standard error and a [`Sink`].
#[cfg_attr(target_arch = "wasm32", allow(dead_code, reason = "the file side is native only"))]
#[derive(Debug)]
pub struct AppLogger {
    names: LogNames,
    filter: Filter,
    stderr: bool,
    sink: Mutex<Sink>,
    /// The lock marking the attached file as in use (see [`rotate`]); held until exit.
    #[cfg(not(target_arch = "wasm32"))]
    owner: Mutex<Option<HeldLock>>,
    /// Serializes [`Self::attach_dir`], [`Self::log_paths`], [`Self::hand_over`] and [`Self::take_back`]. Taken before
    /// [`ROTATE_LOCK`], and that one before `owner`.
    #[cfg(not(target_arch = "wasm32"))]
    attaching: Mutex<()>,
    /// The directory of the last [`Self::attach_dir`] and the file it opened there.
    #[cfg(not(target_arch = "wasm32"))]
    place: Mutex<Option<(PathBuf, Option<PathBuf>)>>,
}

/// The lock an [`AppLogger`] took with its file.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct HeldLock {
    file: HeldFile,
    /// The log the lock was taken for.
    log: PathBuf,
    /// The [`LogNames::writer_lock`] taken by [`AppLogger::hand_over`] of `<app>.log`.
    writer: Option<HeldFile>,
    /// The owner lock of `<app>.log`, which [`AppLogger::hand_over`] unlocks; an instance lock of
    /// `<app>-<pid>.log` stays held.
    shared: bool,
    /// Unlocked by [`AppLogger::hand_over`] and not yet taken back.
    handed_over: bool,
    /// For an instance log, the restart marker [`AppLogger::hand_over`] writes.
    restart: Option<PathBuf>,
}

impl AppLogger {
    /// A logger for `names` with `filter`, also writing to standard error when `stderr`.
    pub fn new(names: LogNames, filter: Filter, stderr: bool) -> Self {
        // pc: apps/photocraft/src/logging.rs:323
        Self {
            names,
            filter,
            stderr,
            sink: Mutex::new(Sink::new(MAX_FILE_BYTES)),
            #[cfg(not(target_arch = "wasm32"))]
            owner: Mutex::new(None),
            #[cfg(not(target_arch = "wasm32"))]
            attaching: Mutex::new(()),
            #[cfg(not(target_arch = "wasm32"))]
            place: Mutex::new(None),
        }
    }

    /// The log of this run and those of earlier runs, in the directory given to
    /// [`Self::attach_dir`]; none before that. The log of another instance that still runs is left
    /// out. The crash logs are in [`crash::log_paths`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn log_paths(&self) -> LogPaths {
        let _attaching = self.attaching.lock().unwrap_or_else(PoisonError::into_inner);
        let place = self.place.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let Some((dir, mut current)) = place else { return LogPaths::default() };
        // The new instance renames `<app>.log` and makes its own.
        if self.owner.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(|held| held.shared && held.handed_over) {
            current = None;
        }
        let earlier = earlier_logs(&dir, self.names, current.as_deref());
        LogPaths { current, earlier }
    }

    /// Notes `dir` and the log `current` this run has there for [`Self::log_paths`].
    #[cfg(not(target_arch = "wasm32"))]
    fn set_place(&self, dir: &Path, current: Option<&Path>) {
        *self.place.lock().unwrap_or_else(PoisonError::into_inner) = Some((dir.to_owned(), current.map(Path::to_owned)));
    }

    /// Rotate the logs in `dir` and send records to the fresh file; returns its path. An unusable
    /// directory leaves standard error as the only sink ([`Self::stderr_only`]) and returns
    /// `<dir>: <error>`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn attach_dir(&self, dir: &Path) -> Result<PathBuf, String> {
        // pc: apps/photocraft/src/logging.rs:328 with filmcraft: apps/filmcraft/src/logging.rs:244 (stderr_only on error)
        let _attaching = self.attaching.lock().unwrap_or_else(PoisonError::into_inner);
        match rotate(dir, self.names) {
            Ok(LogFile { path, file, owner, append_fallback }) => {
                let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
                let len = file.metadata().map_or(0, |m| m.len());
                if append_fallback && fallback_is_full(&file, len, &sink) {
                    drop(sink);
                    self.give_up(dir);
                    return Err(format!("{}: instance log is full", path.display()));
                }
                let attached = sink.attach(file);
                drop(sink);
                if !attached {
                    self.give_up(dir);
                    return Err(format!("{}: instance log is full", path.display()));
                }
                let shared = path == dir.join(self.names.file());
                let restart = (!shared).then(|| dir.join(self.names.restart_marker(std::process::id())));
                let held = owner.map(|file| HeldLock { file, log: path.clone(), writer: None, shared, handed_over: false, restart });
                *self.owner.lock().unwrap_or_else(PoisonError::into_inner) = held;
                self.set_place(dir, Some(&path));
                Ok(path)
            }
            Err(e) => {
                // This logger holds this directory's instance log lock from an earlier attach: it
                // keeps writing to that file.
                // Directories are compared resolved, so another spelling of the same one matches.
                let resolved = std::fs::canonicalize(dir).ok();
                let attached = resolved.is_some()
                    && self.owner.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(|held| {
                        held.restart.as_deref().and_then(Path::parent).and_then(|held_dir| std::fs::canonicalize(held_dir).ok()) == resolved
                    });
                if !(attached && e.kind() == std::io::ErrorKind::WouldBlock) {
                    self.give_up(dir);
                }
                Err(format!("{}: {e}", dir.display()))
            }
        }
    }

    /// This run has no log file in `dir`. Drops the lock taken with the closed file, so a later attach of its directory
    /// can take it.
    #[cfg(not(target_arch = "wasm32"))]
    fn give_up(&self, dir: &Path) {
        self.sink.lock().unwrap_or_else(PoisonError::into_inner).close();
        *self.owner.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.set_place(dir, None);
    }

    /// No log file this run (no directory, or it can't be used): stop keeping records for one. A file that was attached
    /// gets no more records and is not this run's log in `log_paths` any more.
    pub fn stderr_only(&self) {
        // filmcraft: apps/filmcraft/src/logging.rs:258
        // An attach that is under way would note its file afterwards.
        #[cfg(not(target_arch = "wasm32"))]
        let _attaching = self.attaching.lock().unwrap_or_else(PoisonError::into_inner);
        self.sink.lock().unwrap_or_else(PoisonError::into_inner).close();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((_, current)) = self.place.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            *current = None;
        }
    }

    /// [`rotation_lock`] of the directory with this run's log. [`Self::hand_over`] and [`Self::take_back`] hold it while
    /// they change the locks: a look at a lock in [`Self::log_paths`] of any instance takes it for a moment, which must
    /// not pass for an instance that holds it, and must not fall between two changes.
    #[cfg(not(target_arch = "wasm32"))]
    fn own_rotation_lock(&self) -> Option<HeldFile> {
        let log = self.owner.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|held| held.log.clone())?;
        rotation_lock(log.parent()?)
    }

    /// Hand the log over to a new instance of the app that this one is about to start in its
    /// place (a restart): unlock this instance's owner lock, keeping the log file open and the
    /// sink unchanged. Records keep going to the file if starting the replacement fails; call
    /// [`Self::take_back`] then. When this instance writes `<app>.log`, the new instance's
    /// [`Self::attach_dir`] renames it to `<app>.1.log`, where this instance's later records also
    /// go; `<app>.writer.lock`, renamed with it, keeps it out of [`LogPaths::earlier`] until this
    /// instance exits. When that lock cannot be taken, this instance keeps the owner lock and `<app>.log`, and the new
    /// one writes `<app>-<pid>.log`. An instance writing `<app>-<pid>.log` keeps that log's lock until it exits, so no other
    /// start prunes the log while it is written, and leaves `<app>-<pid>.restart` beside it; a
    /// replacement with the same pid (a Unix `exec`) finds that marker and appends to the log. Any
    /// other start under that pid moves the log aside to `<app>-<pid>.<n>.log`. Call this after
    /// [`Self::attach_dir`] has returned.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn hand_over(&self) {
        let _attaching = self.attaching.lock().unwrap_or_else(PoisonError::into_inner);
        let _rotation = self.own_rotation_lock();
        let mut owner = self.owner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(held) = owner.as_mut() else { return };
        if held.handed_over {
            return;
        }
        if held.shared {
            // Before the unlock, after which a start can move the log and this lock with it.
            let writer = craft_atomic::open_lock_file(&held.log.with_file_name(self.names.writer_lock(0))).ok().map(HeldFile);
            let Some(writer) = writer.filter(|writer| try_hold(&writer.0).unwrap_or(false)) else {
                // Without it the log would pass for that of an ended run once a start has moved it.
                return;
            };
            held.writer = Some(writer);
            let _ = held.file.0.unlock();
        } else if let Some(marker) = &held.restart {
            // Without the marker the replacement moves this log aside to `<app>-<pid>.<n>.log`
            // and starts a new one, so no records are lost.
            // It holds this process's start time where that can be read, which the replacement
            // compares with its own.
            let _ = std::fs::write(marker, process_start().unwrap_or_default());
        }
        held.handed_over = true;
    }

    /// Starting the replacement after [`Self::hand_over`] failed: lock `<app>.log` again, so the
    /// next start writes `<app>-<pid>.log` instead of rotating this instance's live log away, or
    /// remove the restart marker of `<app>-<pid>.log`.
    /// Returns `false` when another instance took the lock in the meantime, also when that one has ended: `<app>.log` is
    /// then its log, and this instance's records keep going to the renamed one.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn take_back(&self) -> bool {
        let _attaching = self.attaching.lock().unwrap_or_else(PoisonError::into_inner);
        let _rotation = self.own_rotation_lock();
        match self.owner.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            Some(held) if held.handed_over && !held.shared => {
                // No replacement came: a later start under this pid must not append.
                if let Some(marker) = &held.restart {
                    let _ = std::fs::remove_file(marker);
                }
                held.handed_over = false;
                true
            }
            Some(held) if held.handed_over => {
                if !try_hold(&held.file.0).unwrap_or(false) {
                    return false;
                }
                // No start moves the log from here on, but one can have done it before.
                let lock = held.log.with_file_name(self.names.writer_lock(0));
                let sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
                let moved = match (&sink.file, &held.writer) {
                    (Some(file), _) => !craft_atomic::is_named_by(&held.log, file),
                    // After a write error only the lock, which moves with the log, can tell.
                    (None, Some(writer)) => !craft_atomic::is_named_by(&lock, &writer.0),
                    (None, None) => false,
                };
                drop(sink);
                if moved {
                    let _ = held.file.0.unlock();
                    return false;
                }
                if held.writer.take().is_some() {
                    let _ = std::fs::remove_file(lock);
                }
                held.handed_over = false;
                true
            }
            _ => true,
        }
    }
}

impl log::Log for AppLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        // pc: apps/photocraft/src/logging.rs:337
        metadata.level() <= self.filter.level_for(metadata.target())
    }

    /// Format outside the lock (timestamp, level, thread name or `?`, target), write standard
    /// error outside the lock, then the sink; a poisoned lock is taken over, never a panic.
    fn log(&self, record: &log::Record<'_>) {
        // pc: apps/photocraft/src/logging.rs:341
        if !self.enabled(record.metadata()) {
            return;
        }
        let thread = std::thread::current();
        let line =
            format_line(&timestamp(SystemTime::now()), record.level(), thread.name().unwrap_or("?"), record.target(), &record.args().to_string());
        if self.stderr {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
        self.sink.lock().unwrap_or_else(PoisonError::into_inner).write(&line);
    }

    fn flush(&self) {}
}

/// Install the logger for `names` (filter from `RUST_LOG`, else [`LogNames::default_filter`])
/// and set `log`'s max level; `None` when another logger was installed first. Call
/// [`AppLogger::attach_dir`] once the directory is known, after argument parsing, so `--version`
/// and usage errors leave no file behind.
pub fn install(names: LogNames) -> Option<&'static AppLogger> {
    // pc: apps/photocraft/src/logging.rs:358
    static LOGGER: OnceLock<AppLogger> = OnceLock::new();
    let spec = std::env::var("RUST_LOG").ok().filter(|s| !s.trim().is_empty());
    let filter = Filter::parse(spec.as_deref().unwrap_or(&names.default_filter()));
    let max = filter.max();
    let logger = LOGGER.get_or_init(|| AppLogger::new(names, filter, true));
    log::set_logger(logger).ok()?;
    log::set_max_level(max);
    Some(logger)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "logs_tests.rs"]
mod logs_tests;
