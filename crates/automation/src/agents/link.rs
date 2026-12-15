//! The link host: the control server an app runs for agents while its settings let them in.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use craft_ui::runtime::motion;
use craft_ui::runtime::windows::WindowHost;
use egui::ViewportId;
use serde::{Serialize, Serializer};

use super::{
    AgentSettings, Connection, TOKEN_FILE, publish_connection_if_absent, read_connection, remove_connection, replace_unreadable_connection,
    write_connection,
};
use crate::control::ControlRequest;
use crate::security;
use crate::server::{self, Listening};

/// How long after a failed start [`AgentLink::sync`] tries again with the same settings, so
/// freeing a taken port is enough. A refused token file is not tried again: see [`AgentLink::sync`].
pub const RETRY: Duration = Duration::from_secs(5);

/// A timed-out token check may recover, but repeating Windows owner-only tools at the port
/// retry cadence would stall the UI every few seconds (photocraft#17006).
const TOKEN_RETRY: Duration = Duration::from_secs(60);

/// How long recovery keeps the refusal of an unchanged token file before checking it again. A
/// change to the file's size, time, mode, attributes or contents is checked at once; a change to a
/// Windows access list alone is seen at this later check.
const REFUSED_RECHECK: Duration = Duration::from_secs(60);

/// Why agents cannot connect, or what the app could not apply. `Display` is the English sentence
/// for logs and `ui.inspect`; the Agents page shows its own words.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkProblem {
    /// Allow Agent Control is off.
    NotAllowed,
    /// The app has no settings folder (no home folder).
    NoSettingsFolder,
    /// The token file could not be read or written.
    TokenFile(String),
    /// A token-file operation exceeded its bounded wait; a later attempt must check it again.
    TokenFileTimeout(String),
    /// The control server could not listen on `port`.
    Listen {
        /// The port asked for (0 is any).
        port: u16,
        /// Why.
        error: String,
    },
    /// The control port setting is outside 0..=65535; nothing listens.
    PortOutOfRange(u32),
    /// The connection file could not be checked or published.
    Publish(String),
    /// The app's own note ([`AgentLink::note`]), such as a folder it could not use.
    App(String),
}

impl fmt::Display for LinkProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowed => f.write_str("Agents can't connect: Allow Agent Control is off in the preferences file."),
            Self::NoSettingsFolder => f.write_str("Agents can't connect: the app has no settings folder (no home folder)."),
            Self::TokenFile(e) | Self::TokenFileTimeout(e) => write!(f, "Agents can't connect: the token file could not be written: {e}"),
            Self::Listen { port, error } => write!(f, "Couldn't listen on 127.0.0.1:{port}: {error}"),
            Self::PortOutOfRange(port) => write!(f, "Agents can't connect: the control port {port} is outside 0 to 65535."),
            Self::Publish(e) => write!(f, "Couldn't publish the agent connection: {e}"),
            Self::App(note) => f.write_str(note),
        }
    }
}

/// Where the link stands, for the Agents page and `ui.inspect`. Serialised as
/// `{"port", "launchFlags", "error"}`, `error` being the problem's `Display` text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentLinkStatus {
    /// The port agents can connect on while the server runs.
    pub port: Option<u16>,
    /// The launch options (`--control`) manage the connection; the settings don't.
    pub launch_flags: bool,
    /// Why agents can't connect, or what could not be applied.
    #[serde(rename = "error", serialize_with = "problem_text")]
    pub problem: Option<LinkProblem>,
}

fn problem_text<S: Serializer>(problem: &Option<LinkProblem>, s: S) -> Result<S::Ok, S::Error> {
    match problem {
        Some(p) => s.collect_str(p),
        None => s.serialize_none(),
    }
}

/// What one [`AgentLink::sync`] did, for the app to follow.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct LinkUpdate {
    /// A server started: its requests arrive here. The app drains it as its control channel.
    pub requests: Option<Receiver<ControlRequest>>,
    /// The server that ran stopped: the app drops its control channel.
    pub stopped: bool,
    /// The settings applied or the link's state changed: the app rebuilds what agents may read and
    /// write (its policy, its folders) from [`AgentLink::status`] and the settings.
    pub changed: bool,
}

/// The server while it runs; dropping it stops the server and removes the connection file when
/// the file still names this server.
struct Running {
    server: Listening,
    dir: PathBuf,
    token: String,
    /// The `controlPort` setting it was started for (0 is any).
    port_pref: u32,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Another link in this process may have published its own server since: same pid, other port.
        if read_connection(&self.dir).is_ok_and(|c| c.is_some_and(|c| c.port == self.server.addr.port())) {
            remove_connection(&self.dir, std::process::id());
        }
        log::info!("agent connection on {} stopped", self.server.addr);
    }
}

/// The control server an app runs for agents while its settings let them in, and the connection
/// file the app's `<id>-cli mcp` finds it by. The token stays in the settings folder across
/// launches ([`TOKEN_FILE`]). Dropping the link stops the server and removes the connection file
/// if it still names this link's server.
pub struct AgentLink {
    dir: Option<PathBuf>,
    app: String,
    running: Option<Running>,
    /// The server the launch options started; while it is there, the settings change nothing.
    launch: Option<Listening>,
    /// The settings of the last sync that ran, once one ran.
    applied: Option<Option<AgentSettings>>,
    retry_at: Option<Instant>,
    retry: Duration,
    /// The token a failed start already read and checked, for its retries with the same settings;
    /// cleared once a start succeeds or the settings change. On Windows the check starts `whoami` and PowerShell (`owner_only`), about 300 ms
    /// on the UI thread, which every retry of a taken port would otherwise pay again.
    checked_token: Option<String>,
    /// The token file as the last check that accepted it found it. Recovery ([`Self::republish`])
    /// checks the file's permissions again only when its size, time, mode or attributes, or
    /// contents differ, so the UI thread does not start `whoami` and PowerShell every [`RETRY`].
    /// On Windows a change to the file's access list alone is checked at the next start.
    token_verified: Option<TokenStamp>,
    /// The token file as the last recovery check that refused it found it, the refusal, and when
    /// that check ran; recovery checks that unchanged file again after [`REFUSED_RECHECK`]. Kept apart from
    /// [`Self::token_verified`], so a refused file is never published. The later check sees a
    /// change to a Windows access list alone. On Unix a file open to group or others has no stamp
    /// (see [`stamped`]), so recovery checks it at each retry; that check reads the file's mode and
    /// starts no process. A check that failed for a passing reason (`whoami` did not run) holds the
    /// refusal for at most [`REFUSED_RECHECK`] as well.
    token_refused: Option<(TokenStamp, String, Instant)>,
    /// [`REFUSED_RECHECK`], or a test's replacement.
    refused_recheck: Duration,
    /// How many times recovery checked the token file's permissions, for tests.
    token_checks: u32,
    /// When [`Self::sync`] next checks that the connection file still exists while the server runs.
    check_at: Option<Instant>,
    status: AgentLinkStatus,
}

impl fmt::Debug for AgentLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentLink").field("dir", &self.dir).field("status", &self.status).finish_non_exhaustive()
    }
}

impl AgentLink {
    /// A link that keeps its token and connection file in `settings_dir` and names `app` (the
    /// app's version string) in the connection file. Nothing runs until [`Self::sync`].
    pub fn new(settings_dir: Option<PathBuf>, app: impl Into<String>) -> Self {
        Self {
            dir: settings_dir,
            app: app.into(),
            running: None,
            launch: None,
            applied: None,
            retry_at: None,
            retry: RETRY,
            checked_token: None,
            token_verified: None,
            token_refused: None,
            refused_recheck: REFUSED_RECHECK,
            token_checks: 0,
            check_at: None,
            status: AgentLinkStatus::default(),
        }
    }

    /// How many times recovery has checked the token file's permissions.
    #[doc(hidden)]
    pub fn token_checks(&self) -> u32 {
        self.token_checks
    }

    /// The server `--control` started: the status names its port and the launch options, and
    /// [`Self::sync`] changes nothing.
    pub fn from_launch(server: Listening) -> Self {
        let mut link = Self::new(None, String::new());
        link.status = AgentLinkStatus { port: Some(server.addr.port()), launch_flags: true, problem: None };
        link.launch = Some(server);
        link
    }

    /// [`RETRY`] replaced by `delay`, so a test retries at once.
    #[doc(hidden)]
    pub fn retry_after(mut self, delay: Duration) -> Self {
        self.retry = delay;
        self
    }

    /// [`REFUSED_RECHECK`] replaced by `delay`, so a test sees an unchanged refused file checked again.
    #[doc(hidden)]
    pub fn refused_recheck_after(mut self, delay: Duration) -> Self {
        self.refused_recheck = delay;
        self
    }

    /// Brings the server in line with `want` (`None`: agents may not connect): start it, restart it
    /// on another port, stop it, or keep it while other settings change. Does nothing while `want`
    /// equals the last call's and no retry of a failed start is due. A token file refused as it is
    /// (open to others, a damaged token) is replaced by a new one (`fresh_token`). One that still
    /// can't be used (a folder in its place, a folder that can't be written) schedules no retry:
    /// that lasts until someone changes it, and on Windows each check blocks the UI thread for
    /// about 300 ms (`owner_only` starts `whoami` and PowerShell), which a retry every [`RETRY`]
    /// turned into a stall every few seconds (photocraft#17006). A timed-out check is transient:
    /// it leaves the token untouched and schedules a slower retry. Changing the settings tries again.
    pub fn sync(&mut self, want: Option<&AgentSettings>, host: &WindowHost) -> LinkUpdate {
        let mut update = LinkUpdate::default();
        if self.launch.is_some() {
            return update;
        }
        let now = motion::now();
        let retry_due = self.retry_at.is_some_and(|at| now >= at);
        let unchanged = self.applied.as_ref().is_some_and(|applied| applied.as_ref() == want);
        if unchanged && !retry_due {
            update.changed = self.republish(now, host);
            return update;
        }
        // Only a retry with the same settings reuses the token its failed start checked: after a
        // change (agents off and on again, another port) the file may hold another token by now.
        if !unchanged {
            self.checked_token = None;
        }
        let before = (self.status.clone(), self.applied.clone().flatten());
        self.applied = Some(want.cloned());
        self.retry_at = None;
        if !matches!(self.status.problem, Some(LinkProblem::Publish(_))) {
            self.status.problem = None;
        }
        if let Err(problem) = self.apply(want, host, &mut update) {
            self.status.problem = Some(problem);
        } else if update.requests.is_some() || self.running.is_none() {
            self.status.problem = None;
        } else {
            // The server kept running: a connection check that is due runs now, and the next one stays scheduled.
            self.republish(now, host);
        }
        self.status.port = self.running.as_ref().map(|r| r.server.addr.port());
        update.changed = self.status != before.0 || want != before.1.as_ref();
        update
    }

    fn apply(&mut self, want: Option<&AgentSettings>, host: &WindowHost, update: &mut LinkUpdate) -> Result<(), LinkProblem> {
        let Some(want) = want else {
            update.stopped = self.running.take().is_some();
            return Ok(());
        };
        // Allow Agent Control off refuses every control server, this one as `--control`.
        if !want.allow_agent_control {
            update.stopped = self.running.take().is_some();
            return Err(LinkProblem::NotAllowed);
        }
        let Some(dir) = self.dir.clone() else {
            update.stopped = self.running.take().is_some();
            return Err(LinkProblem::NoSettingsFolder);
        };
        if self.running.as_ref().is_some_and(|r| r.port_pref == want.control_port) {
            return Ok(());
        }
        update.stopped = self.running.take().is_some();
        // A setting outside 0..=65535 names no port; a retry would not change that, so none is scheduled.
        let Ok(port) = u16::try_from(want.control_port) else {
            return Err(LinkProblem::PortOutOfRange(want.control_port));
        };
        let result = self.start(&dir, port, want.control_port, host);
        self.started(result, host, update)
    }

    fn started(
        &mut self,
        result: Result<(Running, Receiver<ControlRequest>), LinkProblem>,
        host: &WindowHost,
        update: &mut LinkUpdate,
    ) -> Result<(), LinkProblem> {
        match result {
            Ok((running, requests)) => {
                log::info!("agents can connect on {}", running.server.addr);
                self.running = Some(running);
                update.requests = Some(requests);
                self.check_at = Some(motion::now() + self.retry);
                host.repaint_in(ViewportId::ROOT, self.retry.as_secs_f64());
                Ok(())
            }
            Err(problem @ LinkProblem::TokenFile(_)) => {
                log::warn!("{problem}");
                Err(problem)
            }
            Err(problem) => {
                log::warn!("{problem}");
                let delay = if matches!(problem, LinkProblem::TokenFileTimeout(_)) { TOKEN_RETRY } else { self.retry };
                self.retry_at = Some(motion::now() + delay);
                host.repaint_in(ViewportId::ROOT, delay.as_secs_f64());
                Err(problem)
            }
        }
    }

    /// The token from the settings folder (created `0600` when missing), the server, then the
    /// connection file. Any failure leaves nothing running.
    /// A retry of a failed start reuses the token that start checked ([`Self::checked_token`]).
    /// The token file is the link's own, so one refused as it is gets a new token (see
    /// [`fresh_token`]).
    fn start(&mut self, dir: &Path, port: u16, port_pref: u32, host: &WindowHost) -> Result<(Running, Receiver<ControlRequest>), LinkProblem> {
        let token_file = dir.join(TOKEN_FILE);
        // A retry does not read the token file again, so recovery checks that file before trusting it.
        let (token, checked) = match self.checked_token.clone() {
            Some(token) => (token, None),
            None => {
                let (token, stamp) = stamped(&token_file, || fresh_token(&token_file));
                (token?, stamp)
            }
        };
        self.checked_token = Some(token.clone());
        let (requests, server) = server::listen(port, token.clone(), host.clone()).map_err(|e| LinkProblem::Listen { port, error: e.to_string() })?;
        let running = Running { server, dir: dir.to_path_buf(), token, port_pref };
        let connection = Connection::new(running.server.addr.port(), token_file, self.app.clone());
        write_connection(dir, &connection).map_err(|e| LinkProblem::Publish(e.to_string()))?;
        self.checked_token = None;
        self.token_refused = None;
        // A start that read the token file checked it; recovery checks it again only once it changes.
        self.token_verified = checked.filter(|stamp| String::from_utf8_lossy(&stamp.bytes).trim().to_ascii_lowercase() == running.token);
        Ok((running, requests))
    }

    /// Writes the connection file again when it is missing while the server runs. Two windows that
    /// share a settings folder publish one file, and the window it names removes it when it closes;
    /// the window still open publishes itself again here. Checks at most once per retry interval
    /// ([`RETRY`]) and asks for a repaint for the next check, so an idle window still checks. A
    /// write that fails is shown as [`LinkProblem::Publish`] until a later check publishes the
    /// file. Returns whether the status changed.
    fn republish(&mut self, now: Instant, host: &WindowHost) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        if let Some(at) = self.check_at.filter(|at| now < *at) {
            host.repaint_in(ViewportId::ROOT, (at - now).as_secs_f64());
            return false;
        }
        self.check_at = Some(now + self.retry);
        host.repaint_in(ViewportId::ROOT, self.retry.as_secs_f64());
        let before = self.status.problem.clone();
        let published = match read_connection(&running.dir) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => {
                let token_file = running.dir.join(TOKEN_FILE);
                let found = token_stamp(&token_file);
                let recheck = self.refused_recheck;
                let refused = self
                    .token_refused
                    .as_ref()
                    .filter(|(stamp, _, at)| found.as_ref() == Some(stamp) && now.saturating_duration_since(*at) < recheck);
                let verdict = match (&found, &self.token_verified, refused) {
                    (Some(found), Some(checked), _) if found == checked => Ok(()),
                    // The same refused file: the refusal stands until the file changes or REFUSED_RECHECK passes.
                    (_, _, Some((_, refusal, _))) => Err(refusal.clone()),
                    _ => {
                        self.token_checks += 1;
                        let (verdict, stamp) = stamped(&token_file, || check_token(&token_file, &running.token));
                        // Recovery creates no file, so a stamp with nothing found before the check is not kept.
                        // The stamp must also match the file found before the check: one that went and came back
                        // during the check was not the file checked.
                        let stamp = stamp.filter(|stamp| found.as_ref() == Some(stamp));
                        self.token_verified = stamp.clone().filter(|_| verdict.is_ok());
                        self.token_refused = match (&verdict, stamp) {
                            (Err(refusal), Some(stamp)) => Some((stamp, refusal.clone(), now)),
                            _ => None,
                        };
                        verdict
                    }
                };
                verdict.map_err(std::io::Error::other).and_then(|()| {
                    let connection = Connection::new(running.server.addr.port(), token_file, self.app.clone());
                    let published = publish_connection_if_absent(&running.dir, &connection)?
                        // A file that does not read as a connection (another version, damaged) is replaced, and one
                        // that vanished is published again, without overwriting a connection published since.
                        || (read_connection(&running.dir)?.is_none() && replace_unreadable_connection(&running.dir, &connection)?);
                    if published {
                        log::info!("agent connection on {} published again", running.server.addr);
                    }
                    Ok(())
                })
            }
            Err(e) => Err(e),
        };
        match published {
            Ok(()) if matches!(self.status.problem, Some(LinkProblem::Publish(_))) => self.status.problem = None,
            Ok(()) => {}
            Err(e) => {
                let problem = Some(LinkProblem::Publish(e.to_string()));
                if problem != self.status.problem {
                    log::warn!("{}", LinkProblem::Publish(e.to_string()));
                }
                self.status.problem = problem;
            }
        }
        self.status.problem != before
    }

    /// Where the link stands.
    pub fn status(&self) -> &AgentLinkStatus {
        &self.status
    }

    /// The app reports what it could not apply (a folder it could not use); shown until the next
    /// change.
    pub fn note(&mut self, problem: LinkProblem) {
        self.status.problem = Some(problem);
    }
}

/// A token file's resolved path, size, modification time, permissions (the Unix mode, or the
/// Windows file attributes) and contents, read without starting a process. A change to a Windows
/// access list alone does not change it; a symbolic link pointed at another file does. Its `Debug`
/// leaves the contents out: they are the token.
#[derive(Clone, PartialEq, Eq)]
struct TokenStamp {
    target: Option<std::path::PathBuf>,
    len: u64,
    modified: Option<std::time::SystemTime>,
    permissions: u32,
    bytes: Vec<u8>,
}

impl fmt::Debug for TokenStamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenStamp")
            .field("len", &self.len)
            .field("modified", &self.modified)
            .field("permissions", &self.permissions)
            .finish_non_exhaustive()
    }
}

/// The largest token file [`token_stamp`] reads, as a client reads one.
const TOKEN_STAMP_MAX_BYTES: u64 = 4096;

/// The stamp of the regular file at `path` of at most 4 KiB, or `None`. A symbolic link is followed,
/// as [`security::read_token_file`] follows it, so a refused link target keeps its refusal too.
fn token_stamp(path: &Path) -> Option<TokenStamp> {
    use std::io::Read;
    // Before opening: opening a FIFO for reading blocks until something writes to it.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    // A link must resolve, so a link pointed at another file changes the stamp; a regular file keeps
    // its stamp even where its parent folders cannot be queried.
    let target = std::fs::canonicalize(path).ok();
    if target.is_none() && std::fs::symlink_metadata(path).ok()?.is_symlink() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok().filter(|meta| meta.is_file() && meta.len() <= TOKEN_STAMP_MAX_BYTES)?;
    let mut bytes = Vec::new();
    file.take(TOKEN_STAMP_MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > TOKEN_STAMP_MAX_BYTES {
        return None;
    }
    #[cfg(unix)]
    let permissions = std::os::unix::fs::MetadataExt::mode(&meta);
    #[cfg(windows)]
    let permissions = std::os::windows::fs::MetadataExt::file_attributes(&meta);
    #[cfg(not(any(unix, windows)))]
    let permissions = u32::from(meta.permissions().readonly());
    Some(TokenStamp { target, len: meta.len(), modified: meta.modified().ok(), permissions, bytes })
}

/// Runs `check` on the token file at `path` and returns its result with the file's stamp. The
/// stamp is `None` when the file changed while the check ran (a mode widened from `0600` to
/// `0644`, new contents), and on Unix when the stamp's mode is open to group or others, so the
/// next recovery checks the file again. A file that `check` itself created has no stamp before the
/// check, and its stamp is the one read after it.
fn stamped<T>(path: &Path, check: impl FnOnce() -> T) -> (T, Option<TokenStamp>) {
    let before = token_stamp(path);
    let result = check();
    let after = token_stamp(path).filter(|after| before.as_ref().is_none_or(|before| before == after));
    #[cfg(unix)]
    let after = after.filter(|after| after.permissions & 0o077 == 0);
    (result, after)
}

/// Reads and checks `token_file` as a client reads it (a regular file of at most 4 KiB holding a
/// valid token, open to its owner only) and compares the token with `expected`.
fn check_token(token_file: &Path, expected: &str) -> Result<(), String> {
    let token = security::read_token_file(token_file).map_err(|e| e.to_string())?;
    if token.to_ascii_lowercase() != expected {
        return Err("the token file no longer matches the running server".into());
    }
    Ok(())
}

/// The token in `token_file`, created when missing. A regular file the check refuses (one an
/// older app wrote with its folder's access list on Windows, open to Administrators, or a damaged
/// token) is replaced with a new token, once: the token is only this link's secret, and a client
/// reads the new one from the file. Kept, its refusal would keep agents out until someone deleted
/// the file. Anything else in the way (a folder, a link) is reported, not removed.
fn fresh_token(token_file: &Path) -> Result<String, LinkProblem> {
    fresh_token_with(token_file, || security::server_token_classified(token_file))
}

fn token_problem(error: security::TokenFileError) -> LinkProblem {
    if error.kind == Some(std::io::ErrorKind::TimedOut) {
        LinkProblem::TokenFileTimeout(error.error.to_string())
    } else {
        LinkProblem::TokenFile(error.error.to_string())
    }
}

fn fresh_token_with(token_file: &Path, mut read: impl FnMut() -> Result<String, security::TokenFileError>) -> Result<String, LinkProblem> {
    let mut read = || read().map_err(token_problem);
    let problem = match read() {
        Ok(token) => return Ok(token),
        Err(problem) => problem,
    };
    // A slow check says nothing about whether the token is usable. Do not replace it or run
    // another potentially blocking check immediately; the link schedules a later retry.
    if matches!(problem, LinkProblem::TokenFileTimeout(_)) {
        return Err(problem);
    }
    if !std::fs::symlink_metadata(token_file).is_ok_and(|meta| meta.is_file()) {
        return Err(problem);
    }
    log::warn!("{problem}; writing a new token file");
    std::fs::remove_file(token_file).map_err(|e| LinkProblem::TokenFile(format!("{}: {e}", token_file.display())))?;
    read()
}

#[cfg(test)]
pub(crate) mod tests {
    use craft_ui::testing::trial;

    use super::*;

    fn token_error(kind: std::io::ErrorKind) -> security::TokenFileError {
        security::TokenFileError { error: security::AutomationError::Io("token check failed".into()), kind: Some(kind) }
    }

    #[trial]
    fn a_token_timeout_schedules_a_later_retry_without_trusting_the_token() {
        let mut link = AgentLink::new(None, "test");
        let host = WindowHost::of(&egui::Context::default());
        let mut update = LinkUpdate::default();
        let error = link.started(Err(token_problem(token_error(std::io::ErrorKind::TimedOut))), &host, &mut update).unwrap_err();
        assert!(matches!(error, LinkProblem::TokenFileTimeout(_)));
        assert!(
            link.retry_at.is_some_and(|at| at.saturating_duration_since(motion::now()) > RETRY),
            "token checks must not stall the UI at the ordinary port-retry cadence"
        );
        assert!(link.checked_token.is_none() && link.running.is_none() && update.requests.is_none());
    }

    #[trial]
    fn a_permanent_token_failure_still_schedules_no_retry() {
        let mut link = AgentLink::new(None, "test");
        let host = WindowHost::of(&egui::Context::default());
        let mut update = LinkUpdate::default();
        let error = link.started(Err(token_problem(token_error(std::io::ErrorKind::PermissionDenied))), &host, &mut update).unwrap_err();
        assert!(matches!(error, LinkProblem::TokenFile(_)));
        assert!(link.retry_at.is_none());
        assert!(link.checked_token.is_none() && link.running.is_none() && update.requests.is_none());
    }

    #[trial]
    fn a_timeout_does_not_replace_a_token_file_or_retry_it_immediately() {
        let (_dir, path) = token_file();
        let calls = std::cell::Cell::new(0);
        let result = fresh_token_with(&path, || {
            calls.set(calls.get() + 1);
            Err(token_error(std::io::ErrorKind::TimedOut))
        });
        assert_eq!(calls.get(), 1, "a slow owner-only check waits for the scheduled retry");
        assert!(matches!(result, Err(LinkProblem::TokenFileTimeout(_))));
        assert_eq!(std::fs::read(&path).expect("the token was not removed"), b"first\n");
    }

    fn token_file() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::Builder::new().prefix("craft-agents-stamp-").tempdir().expect("a temp dir");
        let path = dir.path().join(TOKEN_FILE);
        std::fs::write(&path, "first\n").expect("token file");
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).expect("owner only");
        (dir, path)
    }

    #[trial]
    fn a_file_unchanged_by_the_check_keeps_its_stamp() {
        let (_dir, path) = token_file();
        let ((), stamp) = stamped(&path, || ());
        assert_eq!(stamp.expect("a stamp").bytes, b"first\n");
    }

    #[trial]
    fn a_stamp_does_not_print_the_token() {
        let (_dir, path) = token_file();
        assert!(!format!("{:?}", token_stamp(&path).expect("a stamp")).contains("first"), "the contents are the token");
    }

    #[trial]
    fn a_file_rewritten_during_the_check_has_no_stamp() {
        let (_dir, path) = token_file();
        let ((), stamp) = stamped(&path, || std::fs::write(&path, "second\n").expect("rewrite"));
        assert_eq!(stamp, None, "the state the check read is not the state stamped");
    }

    #[cfg(unix)]
    #[trial]
    fn a_mode_widened_during_the_check_has_no_stamp() {
        let (_dir, path) = token_file();
        let widen = || std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).expect("chmod");
        let ((), stamp) = stamped(&path, widen);
        assert_eq!(stamp, None, "a 0644 file is never remembered as checked");
    }
}
