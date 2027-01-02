//! The other end of the link: where an app's `<id>-cli mcp` sends each tool call.
//!
//! [`Live::resolve`] runs before every tool call. It reads the connection file the app publishes
//! while it accepts agents ([`super::write_connection`]), so the app may start, quit or move to another port
//! while the MCP client stays connected, and the client's configuration holds no port and no
//! token:
//!
//! - An app that accepts agents: the call goes to its open window ([`Route::Window`]). The same
//!   port, token and process id keep the window client the app made; any change makes a new one.
//! - No app accepts agents, and the person doesn't let agents use it ([`Consent::allowed`] off, or
//!   [`AgentSettings::allow_agent_control`] off, under which the app doesn't listen either): a
//!   session without a window with only the folders given to the command
//!   ([`LiveConfig::read_roots`], [`LiveConfig::write_root`] and [`LiveConfig::more_write_roots`]),
//!   as `mcp` always worked. The app's own folders are for agents the person let in.
//! - No app accepts agents, but agents are allowed: the closed-app choice decides
//!   ([`LiveConfig::when_closed`], otherwise [`AgentSettings::when_app_closed`]): start the app and
//!   wait until it accepts agents, a headless session with the app's agent folders ([`AgentSettings::folders`], the default agent folder for an empty setting; the command's
//!   folders win), or an error that says what to do.
//!
//! Once headless, the session stays headless: documents don't move under the agent. Only a session
//! that looked up the app's agent folders (even when none could be used) ends when the person stops letting agents in; the next call
//! gets one with the command's folders. A window route is dropped as soon as no app accepts agents.
//! Lookups are
//! serialised, so concurrent calls start the app once: calls that queued while a start was under
//! way and found no window get that start's error rather than starting the app again; a call made
//! after it tries again.
//!
//! The crate has no async runtime: `resolve` blocks (file reads, a loopback probe, and while an
//! app starts, polling), so an async MCP server calls it from its blocking pool. What a window
//! client and a headless session are stays the app's ([`LiveConfig::new`]'s `connect` and
//! `headless`), and so do the tools and the transport. Errors are the tool call's result: words
//! for the agent, and through it the person, naming the app.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::{AgentSettings, Connection, PROBE_TIMEOUT, WhenAppClosed, probe, read_connection};

/// Starts the desktop app; see [`launcher`].
pub type LaunchFn = Box<dyn Fn() -> Result<(), String> + Send + Sync>;
/// What the person allows now, read from the app's settings folder before every call.
pub type ConsentFn = Box<dyn Fn(&Path) -> Consent + Send + Sync>;
/// Makes the app's client for its open window.
pub type ConnectFn<W> = Box<dyn Fn(&Window) -> Result<W, String> + Send + Sync>;
/// Makes the app's headless session with these folders.
pub type HeadlessFn<H> = Box<dyn Fn(&HeadlessFolders) -> Result<H, String> + Send + Sync>;

/// How long a started app gets to accept agents. A first start can take a while (GPU shader
/// caches, a font scan), but MCP clients give a tool call about a minute.
pub const LAUNCH_TIMEOUT: Duration = Duration::from_secs(45);
/// How often a starting app's connection file is looked for.
pub const LAUNCH_POLL: Duration = Duration::from_millis(250);
/// The longest [`LiveConfig::launch_timeout`] used; a longer one is cut to this.
const MAX_LAUNCH_TIMEOUT: Duration = Duration::from_secs(600);
/// The range [`LiveConfig::poll`] is kept in.
const POLL_RANGE: (Duration, Duration) = (Duration::from_millis(1), Duration::from_secs(1));

/// The open window a call goes to: from the connection file, with the token from its token file.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Window {
    /// The loopback port of the app's control server.
    pub port: u16,
    /// The app's process id.
    pub pid: u32,
    /// The control token, as its token file holds it (trimmed).
    pub token: String,
}

impl Window {
    /// `127.0.0.1:<port>`.
    pub fn addr(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

impl fmt::Debug for Window {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never the token: Debug output ends up in logs.
        f.debug_struct("Window").field("port", &self.port).field("pid", &self.pid).finish_non_exhaustive()
    }
}

/// Whether the person lets agents use the app now, and its agent settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Consent {
    /// Agents may use the app: `agents_allowed(mcp_flag(), launcher_allows("<id>"), legacy)`
    /// ([`super::agents_allowed`]), with the suite's `AI-MCP` flag the ArtCraft Launcher's switch.
    /// [`Live`] also requires [`AgentSettings::allow_agent_control`].
    pub allowed: bool,
    /// The app's agent settings (closed-app choice, folders).
    pub settings: AgentSettings,
}

impl Consent {
    /// `allowed` with these settings.
    pub fn new(allowed: bool, settings: AgentSettings) -> Self {
        Self { allowed, settings }
    }
}

/// The folders a headless session may open from and save to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HeadlessFolders {
    /// Folders files may be opened from.
    pub read: Vec<PathBuf>,
    /// The folder files may be saved to: the command's first, otherwise the app's.
    pub write: Option<PathBuf>,
    /// Further folders files may be saved to ([`LiveConfig::more_write_roots`]). They come only
    /// with the command's own [`Self::write`]: the app's write folder stands alone.
    pub more_write: Vec<PathBuf>,
}

impl HeadlessFolders {
    /// Every folder files may be saved to, in the order given: [`Self::write`], then
    /// [`Self::more_write`]. Without [`Self::write`] there are none.
    pub fn write_folders(&self) -> impl Iterator<Item = &Path> {
        let further = if self.write.is_some() { self.more_write.as_slice() } else { &[] };
        self.write.iter().chain(further).map(PathBuf::as_path)
    }
}

/// Where a tool call goes: the app's window client or its headless session.
#[derive(Clone, Debug)]
pub enum Route<W, H> {
    /// The open window.
    Window(W),
    /// A session without a window.
    Headless(H),
}

/// What [`Live`] needs from the app.
#[non_exhaustive]
pub struct LiveConfig<W, H> {
    /// The app's name in messages (`"PhotoCraft"`).
    pub app_name: String,
    /// The app's settings folder: connection file, token file and settings.
    pub config_dir: PathBuf,
    /// Overrides the app's closed-app choice (the CLI's `--when-closed`).
    pub when_closed: Option<WhenAppClosed>,
    /// Folders a headless session may open from (the CLI's read roots); while agents are allowed
    /// they replace the app's read folder.
    pub read_roots: Vec<PathBuf>,
    /// The folder a headless session may save to (the CLI's write root); while agents are allowed
    /// it replaces the app's write folder.
    pub write_root: Option<PathBuf>,
    /// Further folders a headless session may save to, for a CLI whose write root may be given
    /// more than once: its write roots after the first. They belong to [`Self::write_root`] and
    /// are left out while it is `None`, so they never widen the app's own write folder.
    pub more_write_roots: Vec<PathBuf>,
    /// The app's default agent folder, used for an empty folder setting
    /// ([`AgentSettings::folders_with`]); [`super::default_folder`] of `app_name` unless changed.
    pub default_folder: Option<PathBuf>,
    /// Starts the app; `None` when this install can't ([`launcher`] found nothing to start).
    pub launch: Option<LaunchFn>,
    /// How long a started app gets to accept agents ([`LAUNCH_TIMEOUT`]; at most 10 minutes).
    pub launch_timeout: Duration,
    /// How often a starting app is looked for ([`LAUNCH_POLL`]; kept between 1 ms and 1 s).
    pub poll: Duration,
    /// The clock the launch timeout is measured on ([`Instant::now`]).
    #[doc(hidden)]
    pub now: Box<dyn Fn() -> Instant + Send + Sync>,
    /// Waits one poll while a started app is looked for ([`std::thread::sleep`]).
    #[doc(hidden)]
    pub sleep: Box<dyn Fn(Duration) + Send + Sync>,
    /// Called by each [`Live::resolve`] once it has noted how many starts have finished, before it
    /// waits for the lookup.
    #[doc(hidden)]
    pub on_queued: Option<Box<dyn Fn() + Send + Sync>>,
    consent: ConsentFn,
    connect: ConnectFn<W>,
    headless: HeadlessFn<H>,
}

impl<W, H> LiveConfig<W, H> {
    /// The app `app_name` with its settings in `config_dir`: `consent` reads whether agents may
    /// use it, `connect` makes a client for its open window, `headless` a session without one.
    pub fn new(
        app_name: impl Into<String>,
        config_dir: PathBuf,
        consent: impl Fn(&Path) -> Consent + Send + Sync + 'static,
        connect: impl Fn(&Window) -> Result<W, String> + Send + Sync + 'static,
        headless: impl Fn(&HeadlessFolders) -> Result<H, String> + Send + Sync + 'static,
    ) -> Self {
        let app_name = app_name.into();
        Self {
            default_folder: super::default_folder(&app_name),
            app_name,
            config_dir,
            when_closed: None,
            read_roots: Vec::new(),
            write_root: None,
            more_write_roots: Vec::new(),
            launch: None,
            launch_timeout: LAUNCH_TIMEOUT,
            poll: LAUNCH_POLL,
            now: Box::new(Instant::now),
            sleep: Box::new(std::thread::sleep),
            on_queued: None,
            consent: Box::new(consent),
            connect: Box::new(connect),
            headless: Box::new(headless),
        }
    }
}

/// The port, token and process id a window client was made for: a restarted app may keep its
/// port and token, but its old socket is gone.
type WindowKey = (u16, String, u32);
/// The route the last call took.
struct Current<W, H> {
    route: Route<W, H>,
    /// For a window, the key its client was made for.
    key: Option<WindowKey>,
    /// A headless session made from the app's agent settings (whether or not it got a folder
    /// from them): it lasts only while the person lets agents in.
    app_folders: bool,
}

/// Resolves each tool call of one MCP session; see the module docs.
pub struct Live<W, H> {
    cfg: LiveConfig<W, H>,
    /// Serialises lookups, so concurrent calls start the app once; holds the last start's error.
    lookup: Mutex<Option<String>>,
    /// How many starts have finished, read before a call queues for `lookup`.
    finished: AtomicU64,
    current: Mutex<Option<Current<W, H>>>,
}

impl<W: Clone, H: Clone> Live<W, H> {
    /// A session that has not resolved anything yet.
    pub fn new(cfg: LiveConfig<W, H>) -> Self {
        Self { cfg, lookup: Mutex::new(None), finished: AtomicU64::new(0), current: Mutex::new(None) }
    }

    /// The route the last [`Self::resolve`] chose, if any.
    pub fn current(&self) -> Option<Route<W, H>> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|c| c.route.clone())
    }

    fn set(&self, route: Route<W, H>, key: Option<WindowKey>, app_folders: bool) -> Route<W, H> {
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = Some(Current { route: route.clone(), key, app_folders });
        route
    }

    /// The headless session to keep using, if any: one made with the app's folders only while
    /// agents are still `allowed`. A route that may not be kept is dropped.
    fn sticky_headless(&self, allowed: bool) -> Option<Route<W, H>> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        match current.as_ref() {
            Some(c) if matches!(c.route, Route::Headless(_)) && (allowed || !c.app_folders) => Some(c.route.clone()),
            Some(c) if matches!(c.route, Route::Headless(_)) => {
                *current = None;
                None
            }
            _ => None,
        }
    }

    /// Forgets a window route: no app accepts agents any more, so its client is for a socket
    /// that is gone.
    fn drop_window(&self) {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if current.as_ref().is_some_and(|c| matches!(c.route, Route::Window(_))) {
            *current = None;
        }
    }

    /// Where the next tool call goes. Blocks; see the module docs. The error is the tool call's
    /// result.
    pub fn resolve(&self) -> Result<Route<W, H>, String> {
        let queued_at = self.finished.load(Ordering::Acquire);
        if let Some(queued) = &self.cfg.on_queued {
            queued();
        }
        let mut last_failure = self.lookup.lock().unwrap_or_else(PoisonError::into_inner);
        let consent = (self.cfg.consent)(&self.cfg.config_dir);
        // Allow Agent Control off refuses agents, as the app does: it doesn't listen then.
        let allowed = consent.allowed && consent.settings.allow_agent_control;
        if let Some(route) = self.sticky_headless(allowed) {
            return Ok(route);
        }
        if let Some(window) = self.find_app()? {
            return self.use_window(window);
        }
        self.drop_window();
        let app = &self.cfg.app_name;
        // The command's further write folders come with its first, whoever is let in.
        let more_write = if self.cfg.write_root.is_some() { self.cfg.more_write_roots.clone() } else { Vec::new() };
        if !allowed {
            let folders = HeadlessFolders { read: self.cfg.read_roots.clone(), write: self.cfg.write_root.clone(), more_write };
            return self.headless(&folders, false, &format!("{app} can't use the automation roots"));
        }
        match self.cfg.when_closed.unwrap_or(consent.settings.when_app_closed) {
            WhenAppClosed::Error => Err(format!("{app} isn't running: open it, then try again.")),
            WhenAppClosed::Headless => {
                // The app's folders, its default agent folder for an empty setting; only looked up
                // (and the default created) when the command leaves a direction open.
                // A session that looked the app's folders up ends with consent even when none could
                // be used, so it never outlives the person's choice.
                let looked_up = self.cfg.read_roots.is_empty() || self.cfg.write_root.is_none();
                let own = if looked_up { consent.settings.folders_with(self.cfg.default_folder.as_deref()) } else { super::AgentFolders::default() };
                let read = if self.cfg.read_roots.is_empty() { own.read.into_iter().collect() } else { self.cfg.read_roots.clone() };
                let write = self.cfg.write_root.clone().or(own.write);
                let why = format!("{app} isn't running and its agent folders can't be used");
                self.headless(&HeadlessFolders { read, write, more_write }, looked_up, &why)
            }
            WhenAppClosed::Launch => {
                // A start finished while this call waited and the app still isn't there: its answer
                // is this call's too, rather than a second start of an app that may be opening.
                if self.finished.load(Ordering::Acquire) != queued_at
                    && let Some(failure) = last_failure.as_ref()
                {
                    return Err(failure.clone());
                }
                let started = self.launch_and_wait();
                *last_failure = started.as_ref().err().cloned();
                self.finished.fetch_add(1, Ordering::AcqRel);
                started
            }
        }
    }

    /// A headless session with `folders` from now on; `app_folders` when they were looked up in
    /// the app's agent settings. `why` leads its error.
    fn headless(&self, folders: &HeadlessFolders, app_folders: bool, why: &str) -> Result<Route<W, H>, String> {
        let session = (self.cfg.headless)(folders).map_err(|e| format!("{why}: {e}"))?;
        Ok(self.set(Route::Headless(session), None, app_folders))
    }

    /// Starts the app and waits until it accepts agents, at most the launch timeout.
    fn launch_and_wait(&self) -> Result<Route<W, H>, String> {
        let app = &self.cfg.app_name;
        let Some(launch) = &self.cfg.launch else {
            return Err(format!("{app} isn't running, and this install can't start it from here: open {app}, then try again."));
        };
        launch().map_err(|e| format!("couldn't start {app}: {e}"))?;
        let timeout = self.cfg.launch_timeout.min(MAX_LAUNCH_TIMEOUT);
        let started = (self.cfg.now)();
        let deadline = started.checked_add(timeout).unwrap_or(started);
        let poll = self.cfg.poll.clamp(POLL_RANGE.0, POLL_RANGE.1);
        loop {
            (self.cfg.sleep)(poll);
            if let Some(window) = self.find_app()? {
                return self.use_window(window);
            }
            if (self.cfg.now)() >= deadline {
                return Err(format!(
                    "{app} didn't accept agents within {} s of starting. If it's still opening, try again in a moment; otherwise check that AI agents are on in ArtCraft Launcher › Settings › AI agents.",
                    timeout.as_secs()
                ));
            }
        }
    }

    /// The client for `window`: the one made for the same port, token and process, or a new one.
    fn use_window(&self, window: Window) -> Result<Route<W, H>, String> {
        let key: WindowKey = (window.port, window.token.clone(), window.pid);
        {
            let current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(c) = current.as_ref()
                && c.key.as_ref() == Some(&key)
            {
                return Ok(c.route.clone());
            }
        }
        let client = (self.cfg.connect)(&window).map_err(|e| format!("couldn't reach {}'s window: {e}", self.cfg.app_name))?;
        Ok(self.set(Route::Window(client), Some(key), false))
    }

    /// The app accepting agents now: `None` when there is no connection file, or one left by an
    /// app that crashed (nothing listens on its port).
    fn find_app(&self) -> Result<Option<Window>, String> {
        find_window(&self.cfg.config_dir, &self.cfg.app_name)
    }
}

/// The window accepting agents with its settings in `dir`, with the token from its token file;
/// `None` when no app accepts agents there. `app_name` names the app in errors. On macOS the call
/// removes the token file's access control list, and it returns an error when that fails.
pub fn find_window(dir: &Path, app_name: &str) -> Result<Option<Window>, String> {
    let Some(c): Option<Connection> = read_connection(dir).map_err(|e| e.to_string())? else { return Ok(None) };
    if !probe(c.port, PROBE_TIMEOUT) {
        return Ok(None);
    }
    let token = read_token(&c.token_file).map_err(|e| format!("{app_name}'s agent token: {e}"))?;
    Ok(Some(Window { port: c.port, pid: c.pid, token }))
}

/// The largest token file read; a token is far shorter.
const MAX_TOKEN_FILE: u64 = 4096;

/// The token in the token file at `path`, trimmed and otherwise as written: the app's server
/// compares it exactly ([`crate::auth::tokens_match`]). The file must be a regular file of at most
/// [`MAX_TOKEN_FILE`] bytes holding one token (no spaces or control characters in it), and on Unix
/// readable by its owner only: a token others could read is refused rather than used. On macOS the
/// access control list of a file that holds a token is removed, and the token is refused when that fails.
fn read_token(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let shown = |e: &dyn fmt::Display| format!("{}: {e}", path.display());
    // Before opening: opening a FIFO for reading blocks until something writes to it.
    if !std::fs::metadata(path).map_err(|e| shown(&e))?.is_file() {
        return Err(shown(&"not a regular file"));
    }
    let file = std::fs::File::open(path).map_err(|e| shown(&e))?;
    let meta = file.metadata().map_err(|e| shown(&e))?;
    if !meta.is_file() {
        return Err(shown(&"not a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 {
            return Err(shown(&format!("readable by group or others (mode {:o}); restrict it to its owner", meta.mode() & 0o777)));
        }
    }
    let mut text = String::new();
    (&file).take(MAX_TOKEN_FILE + 1).read_to_string(&mut text).map_err(|e| shown(&e))?;
    if text.len() as u64 > MAX_TOKEN_FILE {
        return Err(shown(&format!("larger than {MAX_TOKEN_FILE} bytes")));
    }
    let token = text.trim();
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(shown(&"not a control token"));
    }
    // An earlier version could leave the file with the access control list of its folder.
    #[cfg(target_os = "macos")]
    craft_owner_only::remove_access_list_opened_at(path, &file)
        .map_err(|e| shown(&format!("its access control list can't be removed ({e}); remove it with chmod -N")))?;
    Ok(token.to_owned())
}

/// How to start the desktop app `exe` (its file name without `.exe`) that ships beside the CLI at
/// `cli`: detached and with no standard streams, since the CLI's carry the MCP protocol and the
/// app must outlive the MCP client. `None` where this install can't start it: with no app beside
/// the CLI, inside a Flatpak but outside `/app`, or when `/.flatpak-info` can't identify the
/// Flatpak app to start.
///
/// A CLI with an app file beside it in a Flatpak's `/app` starts that Flatpak through the host
/// (`flatpak-spawn --host flatpak run`), using the CLI's architecture and branch.
/// It names the user's or the system's installation when the CLI runs from its usual folder. For
/// another installation, Flatpak looks for the app. If it finds a different copy than the CLI's in
/// any of these cases, the call returns an error asking the caller to open the app by hand. That
/// check comes just before the start: a sandbox can't see the name of another installation, so a
/// copy the user installs between the two is the one that starts.
///
/// The launcher gives the host up to 10 seconds to find the app. A missing `flatpak-spawn`, a
/// package without `--talk-name=org.freedesktop.Flatpak`, and a removed app are errors that give
/// the reason. The CLI and app run in separate sandboxes, so the package also needs
/// `--share=network` for the CLI to reach the app's loopback port.
/// A start that fails within 2 seconds is an error too.
///
/// An app started through the host or, on Windows, by Explorer does not get the CLI's environment
/// variables; [`launcher_with_env`] passes the ones it needs.
pub fn launcher(cli: &Path, exe: &str) -> Option<LaunchFn> {
    launcher_with_env(cli, exe, &[])
}

/// This works like [`launcher`] and also gives the started app the CLI's values for the environment
/// variables in `names`, such as the one that moves the app's settings folder. When the CLI runs
/// with such a variable, it must pass the value to an app started through the host of a Flatpak or by
/// Explorer. If the CLI does not pass the value, the app uses the settings folder it would use
/// without the variable (the default or a portable folder). The CLI waits for a connection file in
/// the folder the variable names until it times out.
///
/// This function reads the named variables when called to pass their values to a Flatpak app and
/// to choose between Explorer and a direct start on Windows. A Flatpak start includes empty values
/// and leaves out unset variables. An app started directly inherits the CLI's entire environment at
/// the time it starts. The CLI must not change the named variables between this call and the start.
/// Every start returns an error if a name is empty or contains `=` or a NUL character.
///
/// Name only variables the app accepts in its window. A folder has to be an absolute path, because
/// the app may start in another folder than the CLI.
///
/// In a Flatpak the values are command-line arguments, which other programs of the user can read, so
/// name no variable that holds a secret. The app runs in a sandbox of its own, so a folder has to be
/// one that both sandboxes see at the same path: not one in `/tmp`, unless the package shares it.
///
/// On Windows, Explorer starts the app without the CLI's variables. When one of `names` is set, the
/// CLI starts the app directly instead: a client that ends the CLI's process tree then ends the app
/// too. Under a Microsoft Store client the app then runs in the client's container, as the CLI does:
/// Windows keeps files that either one creates under `%APPDATA%` in the client's package. A settings
/// folder outside `%APPDATA%` avoids that.
pub fn launcher_with_env(cli: &Path, exe: &str, names: &[&str]) -> Option<LaunchFn> {
    let passed = match passed_variables(names, |name| std::env::var_os(name)) {
        Ok(passed) => passed,
        Err(e) => return Some(Box::new(move || Err(e.clone()))),
    };
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    // Both sides resolved, so a mount reached through a symlink (`$TMPDIR`) still matches.
    let resolved = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let install = Install {
        platform: Platform::current(),
        home: env("HOME").map(PathBuf::from),
        flatpak_info: if cfg!(target_os = "linux") { flatpak_info(Path::new(FLATPAK_INFO)) } else { None },
        appimage: env("APPIMAGE"),
        appdir: env("APPDIR").map(|d| resolved(Path::new(&d)).into_os_string()),
        system_root: env("SystemRoot"),
        passed,
    };
    let launch = launch_command(&resolved(cli), exe, &install, &|p| p.is_file())?;
    Some(Box::new(move || start(&launch, HOST_CHECK_TIMEOUT, HOST_START_WAIT)))
}

/// `NAME=VALUE` for each of `names` that `env` has a value for, also an empty one. An error for a
/// name no variable can have.
fn passed_variables(names: &[&str], env: impl Fn(&str) -> Option<OsString>) -> Result<Vec<OsString>, String> {
    let mut passed = Vec::new();
    for name in names {
        if name.is_empty() || name.contains(['=', '\0']) {
            return Err(format!("{name:?} is not the name of an environment variable"));
        }
        if let Some(value) = env(name) {
            let mut pair = OsString::from(format!("{name}="));
            pair.push(value);
            passed.push(pair);
        }
    }
    Ok(passed)
}

/// Starts the app detached. A start through the host comes after its question, which gets
/// `check_timeout`, and is watched for a failure for `start_wait`.
fn start(launch: &Launch, check_timeout: Duration, start_wait: Duration) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let Launch { program, args, host_check } = launch;
    let mut c = Command::new(program);
    c.args(args);
    if let Some(check) = host_check {
        let mut asked = Command::new(program);
        // `flatpak-spawn` uses this folder on the host too, where the sandbox's may be missing.
        asked.args(&check.args).current_dir("/").stdin(Stdio::null());
        c.current_dir("/");
        let location = ask_host(asked, check_timeout)?;
        check.same_install(&location)?;
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    detach(&mut c);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let started = if host_check.is_some() { started_on_host(&mut child, start_wait) } else { Ok(()) };
    reap(child);
    started
}

/// How long the host gets to answer whether it has the Flatpak. With [`LAUNCH_TIMEOUT`] and
/// [`HOST_START_WAIT`] it stays under the minute MCP clients give a tool call.
const HOST_CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a start through the host is watched for a failure. Past it the app counts as started.
const HOST_START_WAIT: Duration = Duration::from_secs(2);
/// The most bytes kept of the host's answer, and of its warnings.
const MAX_ANSWER: u64 = 1 << 16;

/// Reads `from` to its end on a thread of its own, so its writer never waits. The receiver gets the
/// first [`MAX_ANSWER`] bytes at the end.
fn read_aside(mut from: std::io::PipeReader) -> std::io::Result<std::sync::mpsc::Receiver<Vec<u8>>> {
    use std::io::Read;
    let (give, text) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("app-start-check".into()).spawn(move || {
        let mut text = Vec::new();
        let _ = from.by_ref().take(MAX_ANSWER).read_to_end(&mut text);
        let _ = std::io::copy(&mut from, &mut std::io::sink());
        let _ = give.send(text);
    })?;
    Ok(text)
}

/// Runs `asked`, the question whether the host can start the Flatpak, and returns its standard
/// output without the final line feed; an error says why the host can't, from both outputs. A
/// question still open after `timeout` is ended.
fn ask_host(mut asked: std::process::Command, timeout: Duration) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("flatpak-spawn: {e}");
    let started = Instant::now();
    // Apart, so a warning is never taken for a part of the answer.
    let (said, output) = std::io::pipe().map_err(failed)?;
    let (warned, errors) = std::io::pipe().map_err(failed)?;
    asked.stdout(output).stderr(errors);
    let spawned = asked.spawn();
    // It holds the pipes' writing ends, which would keep the readers below waiting.
    drop(asked);
    let mut child = spawned.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "it runs as a Flatpak whose runtime has no flatpak-spawn to start it with. Open it yourself, then try again.".to_owned()
        } else {
            failed(e)
        }
    })?;
    let readers = read_aside(said).and_then(|said| Ok((said, read_aside(warned)?)));
    let answered = readers.map_err(failed).and_then(|(said, warned)| {
        let late = || format!("Flatpak on the host didn't answer within {} s. Open it yourself, then try again.", timeout.as_secs());
        let text = said.recv_timeout(timeout).map_err(|_| late())?;
        let warnings = warned.recv_timeout(timeout.saturating_sub(started.elapsed())).map_err(|_| late())?;
        let status = ended_within(&mut child, started, timeout).map_err(failed)?.ok_or_else(late)?;
        Ok((status, text, warnings))
    });
    if answered.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let (status, text, warnings) = answered?;
    let text = String::from_utf8_lossy(&text);
    if status.success() {
        return Ok(text.strip_suffix('\n').unwrap_or(&text).to_owned());
    }
    let said = format!("{}\n{text}", String::from_utf8_lossy(&warnings).trim());
    Err(host_refusal(said.trim(), &status.to_string()))
}

/// The exit status of `child`, or `None` when it still runs `timeout` after `started`. It asks on
/// the calling thread, so the answer never depends on whether another thread could start.
fn ended_within(child: &mut std::process::Child, started: Instant, timeout: Duration) -> std::io::Result<Option<std::process::ExitStatus>> {
    loop {
        match child.try_wait()? {
            None if started.elapsed() < timeout => std::thread::sleep(Duration::from_millis(5)),
            ended => return Ok(ended),
        }
    }
}

/// An error when `child`, the start through the host, failed within `wait`, or can't be watched.
/// One that still runs, or that ended without a failure (a running app took over), has started.
/// The error has the exit status only: the app's output is not read, since the app outlives the
/// CLI and would then write to a closed pipe.
fn started_on_host(child: &mut std::process::Child, wait: Duration) -> Result<(), String> {
    match ended_within(child, Instant::now(), wait) {
        Ok(Some(status)) if !status.success() => Err(format!("Flatpak on the host ended at once ({status}). Open it yourself, then try again.")),
        Ok(_) => Ok(()),
        Err(e) => Err(format!("flatpak-spawn: {e}")),
    }
}

/// Why the host can't start the Flatpak, from what the question wrote (`said`) and its exit
/// `status`.
fn host_refusal(said: &str, status: &str) -> String {
    // The session bus hides a name the sandbox may not talk to, or refuses the call.
    if ["org.freedesktop.DBus.Error.ServiceUnknown", "org.freedesktop.DBus.Error.AccessDenied"].iter().any(|e| said.contains(e)) {
        return "its Flatpak isn't allowed to start programs on the host (the permission --talk-name=org.freedesktop.Flatpak). Open it yourself, then try again."
            .into();
    }
    let why: String = if said.is_empty() { status.to_owned() } else { said.chars().take(MAX_REFUSAL_CHARS).collect() };
    format!("Flatpak on the host can't run it: {why}")
}

/// The most characters of the host's own message shown in an error.
const MAX_REFUSAL_CHARS: usize = 500;

/// The file that describes the Flatpak a process runs in.
const FLATPAK_INFO: &str = "/.flatpak-info";
/// The largest [`FLATPAK_INFO`] read; it is a few kilobytes.
const MAX_FLATPAK_INFO: u64 = 1 << 20;

/// The text of the file at `path` ([`FLATPAK_INFO`]); `None` when there is none, outside a Flatpak.
/// One that can't be read, or is larger than [`MAX_FLATPAK_INFO`], is empty text: a Flatpak that
/// names no app.
fn flatpak_info(path: &Path) -> Option<String> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        file => file,
    };
    let mut text = String::new();
    match file.and_then(|f| f.take(MAX_FLATPAK_INFO + 1).read_to_string(&mut text)) {
        Ok(n) if n as u64 <= MAX_FLATPAK_INFO => Some(text),
        _ => Some(String::new()),
    }
}

/// The trimmed value of `key` in `[section]` of the key file `text`, including `Some("")` for an
/// empty value. A missing key returns `None`.
fn key_file_value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name == section;
        } else if inside
            && let Some((name, value)) = line.split_once('=')
            && name.trim_end() == key
        {
            return Some(value.trim());
        }
    }
    None
}

/// The string that `value` of a key file stands for: `\s`, `\n`, `\t`, `\r` and `\\` are a space, a
/// line feed, a tab, a carriage return and a backslash. `None` for any other escape.
fn unescaped(value: &str) -> Option<String> {
    let mut text = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        text.push(match chars.next()? {
            's' => ' ',
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '\\' => '\\',
            _ => return None,
        });
    }
    Some(text)
}

/// Starts the Flatpak that `info` (the text of [`FLATPAK_INFO`]) describes through the host, on the
/// installation it runs from, with its architecture and branch. An installation other than the user's
/// in `home` and the system's has no name here: Flatpak looks for the app. It may know another copy
/// first, so [`HostCheck::same_install`] always checks that it finds this one. `None` when `info`
/// doesn't name an app and the path of its deployed files, or a name in it isn't one Flatpak allows.
/// The app's sandbox gets none of the CLI's variables but `passed` ([`Install::passed`]).
fn flatpak_launch(info: &str, home: Option<&Path>, passed: &[OsString]) -> Option<Launch> {
    let id = key_file_value(info, "Application", "name").filter(|id| is_flatpak_id(id))?;
    // The app's path on the host. A user's installation outside its usual folder can't be told from in
    // here, where XDG_DATA_HOME points into ~/.var/app.
    let app_path = key_file_value(info, "Instance", "app-path").and_then(unescaped)?;
    // `<installation>/app/<id>/<arch>/<branch>/<commit>/files`: an update changes the commit.
    let deployed = Path::new(&app_path).ancestors().nth(2)?.to_path_buf();
    let mut parts = deployed.iter().rev().map(OsStr::to_str);
    let (path_branch, path_arch) = (parts.next()??, parts.next()??);
    let is_deployment = app_path.starts_with('/') && app_path.ends_with("/files") && parts.next()?? == id && parts.next()?? == "app";
    if !is_deployment {
        return None;
    }
    // Always named, from the path when `info` leaves one out: without a branch `flatpak info` and
    // `flatpak run` could each choose another one.
    let named = |key, in_path| Some(key_file_value(info, "Instance", key).unwrap_or(in_path)).filter(|part| is_ref_part(part));
    let (arch, branch) = (named("arch", path_arch)?, named("branch", path_branch)?);
    let scope = if home.is_some_and(|home| deployed.starts_with(home.join(".local/share/flatpak/app"))) {
        Some("--user")
    } else if app_path.starts_with("/var/lib/flatpak/app/") {
        Some("--system")
    } else {
        None
    };
    let command = |verb: &str| {
        let mut args: Vec<OsString> = ["--host", "flatpak", verb].map(OsString::from).into();
        args.extend(scope.map(OsString::from));
        args.push(format!("--arch={arch}").into());
        args
    };
    let mut args = command("run");
    args.push(format!("--branch={branch}").into());
    args.extend(passed.iter().map(|pair| {
        let mut option = OsString::from("--env=");
        option.push(pair);
        option
    }));
    args.push(id.into());
    // `flatpak info` takes the branch after the id.
    let mut check = command("info");
    // End the host check if the local helper times out. The app started by `run` outlives the CLI.
    check.insert(1, "--watch-bus".into());
    check.push("--show-location".into());
    check.push(id.into());
    check.push(branch.into());
    let host_check = Some(HostCheck { args: check, deployed });
    Some(Launch { program: PathBuf::from("flatpak-spawn"), args, host_check })
}

/// Whether `id` is an application id Flatpak allows: at least three parts of ASCII letters, digits,
/// `_` and `-`, none starting with a digit or `-`, and at most 255 bytes.
fn is_flatpak_id(id: &str) -> bool {
    let part = |p: &str| {
        p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') && p.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
    };
    id.len() <= 255 && id.split('.').count() >= 3 && id.split('.').all(part)
}

/// Whether `part` can be the architecture or branch of a Flatpak: a nonempty string of ASCII
/// letters, digits, `_`, `-` and `.`, starting with neither `-` nor `.`.
fn is_ref_part(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')) && !part.starts_with(['-', '.'])
}

/// Waits for `child` on a thread of its own, so a start helper that exits (`open`, Explorer) or an
/// app that quits before the CLI does is reaped rather than left a zombie until the MCP client
/// ends; the app keeps running on its own either way. Without a thread the child is dropped, as
/// before.
fn reap(mut child: std::process::Child) {
    let _ = std::thread::Builder::new().name("app-start-reaper".into()).spawn(move || {
        let _ = child.wait();
    });
}

/// What [`launch_command`] needs to know about the install, from the environment.
#[derive(Clone, Debug, Default)]
struct Install {
    platform: Platform,
    /// The user's home folder (`HOME`), the same path inside a Flatpak and on the host.
    home: Option<PathBuf>,
    /// The text of [`FLATPAK_INFO`] inside a Flatpak.
    flatpak_info: Option<String>,
    /// The AppImage the running image set (`APPIMAGE`).
    appimage: Option<OsString>,
    /// That image's mount point (`APPDIR`).
    appdir: Option<OsString>,
    /// `%SystemRoot%` (Windows).
    system_root: Option<OsString>,
    /// The variables the app has to get, as `NAME=VALUE` ([`passed_variables`]). An app the CLI
    /// starts directly inherits them.
    passed: Vec<OsString>,
}

/// The platform [`launch_command`] plans for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Platform {
    Windows,
    MacOs,
    #[default]
    Other,
}

impl Platform {
    /// The platform this build runs on.
    fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }
}

/// What starts the app; see [`launch_command`].
#[derive(Clone, Debug, PartialEq, Eq)]
struct Launch {
    program: PathBuf,
    args: Vec<OsString>,
    /// For a start through the host of a Flatpak: the question `program` asks the host first.
    host_check: Option<HostCheck>,
}

/// The question whether the host has the Flatpak the CLI runs from; its answer is the folder the
/// app is deployed in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HostCheck {
    args: Vec<OsString>,
    /// The folder the answer has to be in: the same app may be on several installations.
    deployed: PathBuf,
}

impl HostCheck {
    /// An error when `answer`, the host's, names a copy on another installation. All of it is one
    /// path, which may hold a line feed.
    fn same_install(&self, answer: &str) -> Result<(), String> {
        if Path::new(answer).parent() == Some(self.deployed.as_path()) {
            Ok(())
        } else {
            Err("Flatpak on the host would start the copy on another installation. Open the app yourself, then try again.".into())
        }
    }
}

impl Launch {
    /// `program` with `args`, started without a question first.
    fn new(program: impl Into<PathBuf>, args: Vec<OsString>) -> Self {
        Self { program: program.into(), args, host_check: None }
    }
}

/// The program and arguments that start the app; see [`launcher`].
fn launch_command(cli: &Path, exe: &str, install: &Install, is_file: &dyn Fn(&Path) -> bool) -> Option<Launch> {
    let platform = install.platform;
    // Starting the app beside the CLI inside a Flatpak would tie it to the client's sandbox.
    // Only a CLI with its app beside it in `/app` can start through the host. A CLI on the host can
    // inherit `FLATPAK_ID`, but has no `/.flatpak-info` and follows the ordinary launch path.
    if let Some(info) = &install.flatpak_info {
        let beside_app = cli.starts_with("/app") && is_file(&cli.parent()?.join(exe));
        return if beside_app { flatpak_launch(info, install.home.as_deref(), &install.passed) } else { None };
    }
    // Only when this CLI runs from that image's mount: a process started from another AppImage
    // (an MCP client packaged as one) inherits its `APPIMAGE` too.
    if let (Some(image), Some(mount)) = (&install.appimage, &install.appdir)
        && cli.starts_with(mount)
    {
        // The AppImage's mount point goes away with the CLI; the image itself stays.
        return Some(Launch::new(image, Vec::new()));
    }
    let dir = cli.parent()?;
    if platform == Platform::MacOs
        && dir.ends_with("Contents/MacOS")
        && let Some(bundle) = dir.parent().and_then(Path::parent)
    {
        // A macOS app bundle: LaunchServices starts (or brings forward) the app. `open` passes the
        // CLI's variables on to an app it starts.
        return Some(Launch::new("/usr/bin/open", vec![OsString::from("-a"), bundle.as_os_str().to_os_string()]));
    }
    let app = dir.join(if platform == Platform::Windows { format!("{exe}.exe") } else { exe.to_owned() });
    if !is_file(&app) {
        return None;
    }
    // Explorer passes none of the CLI's variables on; an app started directly inherits them.
    let through_explorer = platform == Platform::Windows && install.passed.is_empty();
    let (program, args) = if through_explorer { windows_launch(&app, install.system_root.as_deref()) } else { (app, Vec::new()) };
    Some(Launch::new(program, args))
}

/// How Windows starts the app at `app`: through Explorer, as a double-click would. The app is then
/// no child of the CLI, so it outlives the MCP client ending the CLI's process tree (Claude Code
/// does on Windows), and it runs outside the container of a Microsoft Store client (Claude
/// Desktop): there, new files under `%APPDATA%` land in the client's package, where the app
/// started from the Start menu would never see them. Explorer reads a comma as a separator, so
/// such a path is started directly. (`%WINDIR%` can be empty under a Store client, hence
/// `%SystemRoot%`.)
fn windows_launch(app: &Path, system_root: Option<&OsStr>) -> (PathBuf, Vec<OsString>) {
    if app.to_string_lossy().contains(',') {
        return (app.to_path_buf(), Vec::new());
    }
    let root = system_root.filter(|r| !r.is_empty()).map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    (root.join("explorer.exe"), vec![app.as_os_str().to_os_string()])
}

/// Keeps the app running when the MCP client stops the CLI (and its process group).
fn detach(c: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        c.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(not(any(unix, windows)))]
    let _ = c;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn an_existing_token_file_loses_its_access_control_list_or_is_refused() {
        use craft_owner_only::has_access_list;
        use std::os::unix::fs::PermissionsExt;
        let dir = craft_testkit::temp::TempDir::new("agent-token-list").unwrap();
        craft_testkit::temp::share_new_entries(dir.path()).unwrap();
        let [read, locked] = ["read", "locked"].map(|name| dir.path().join(name));
        for path in [&read, &locked] {
            std::fs::write(path, "secret-token\n").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert!(has_access_list(path).unwrap());
        }
        assert_eq!(read_token(&read).unwrap(), "secret-token");
        assert!(!has_access_list(&read).unwrap());

        let flag = |flag: &str| std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&locked).status().unwrap().success();
        assert!(flag("uchg"));
        let refused = read_token(&locked);
        assert!(flag("nouchg"));
        assert!(refused.unwrap_err().contains("access control list can't be removed"));

        // A file that holds no token is left as it is.
        std::fs::write(&locked, "two words").unwrap();
        assert!(read_token(&locked).unwrap_err().contains("not a control token"));
        assert!(has_access_list(&locked).unwrap());
    }

    fn plan(
        cli: &str,
        platform: Platform,
        flatpak: bool,
        appimage: Option<&str>,
        root: Option<&str>,
        exists: bool,
    ) -> Option<(PathBuf, Vec<OsString>)> {
        // An AppImage's mount is where its CLI runs from.
        let appdir = appimage.map(|_| OsString::from("/tmp/.mount"));
        let flatpak_info = flatpak.then(|| USER_FLATPAK.to_owned());
        let (appimage, system_root) = (appimage.map(OsString::from), root.map(OsString::from));
        let install = Install { platform, flatpak_info, appimage, appdir, system_root, ..Install::default() };
        launch_command(Path::new(cli), "photocraft", &install, &|_| exists).map(|l| (l.program, l.args))
    }

    /// The parts of `/.flatpak-info` that name the app and its install.
    const USER_FLATPAK: &str = "[Application]\nname=ai.storyteller.photocraft\nruntime=runtime/org.freedesktop.Platform/x86_64/25.08\n\n\
        [Instance]\ninstance-id=123\napp-path=/home/a/.local/share/flatpak/app/ai.storyteller.photocraft/x86_64/stable/0f/files\n\
        branch=stable\narch=x86_64\n\n[Session Bus Policy]\nname=other\n";

    /// The arguments of the start and of the question before it, for a CLI in `/app`.
    fn flatpak(info: &str) -> Option<(String, String)> {
        let install = Install { flatpak_info: Some(info.to_owned()), home: Some("/home/a".into()), ..Install::default() };
        let launch = launch_command(Path::new("/app/bin/photocraft-cli"), "photocraft", &install, &|_| true)?;
        assert_eq!(launch.program, Path::new("flatpak-spawn"));
        let words = |args: Vec<OsString>| args.join(OsStr::new(" ")).into_string().unwrap();
        Some((words(launch.args), words(launch.host_check.unwrap().args)))
    }

    #[test]
    fn a_flatpak_starts_through_the_host_from_its_own_installation() {
        let (run, check) = flatpak(USER_FLATPAK).unwrap();
        assert_eq!(run, "--host flatpak run --user --arch=x86_64 --branch=stable ai.storyteller.photocraft");
        assert_eq!(check, "--host --watch-bus flatpak info --user --arch=x86_64 --show-location ai.storyteller.photocraft stable");
        let system = USER_FLATPAK.replace("/home/a/.local/share/", "/var/lib/");
        assert!(flatpak(&system).unwrap().0.starts_with("--host flatpak run --system "));
        // Another installation, and a Flatpak that writes no architecture and branch: the path has them.
        let other =
            "[Instance]\napp-path=/srv/apps/app/ai.storyteller.photocraft/x86_64/stable/0f/files\n[Application]\nname=ai.storyteller.photocraft\n";
        let (run, check) = flatpak(other).unwrap();
        assert_eq!(run, "--host flatpak run --arch=x86_64 --branch=stable ai.storyteller.photocraft");
        assert_eq!(check, "--host --watch-bus flatpak info --arch=x86_64 --show-location ai.storyteller.photocraft stable");
        // Without the installation's name, only the copy the CLI runs from starts, also after an update.
        let deployed_check = |info: &str| flatpak_launch(info, Some(Path::new("/home/a")), &[]).unwrap().host_check.unwrap();
        let check = deployed_check(other);
        assert_eq!(check.same_install("/srv/apps/app/ai.storyteller.photocraft/x86_64/stable/1a"), Ok(()));
        assert!(check.same_install("/mnt/a\n/srv/apps/app/ai.storyteller.photocraft/x86_64/stable/1a").is_err());
        assert!(check.same_install("/var/lib/flatpak/app/ai.storyteller.photocraft/x86_64/stable/0f").is_err());
        assert!(check.same_install("").is_err());
        assert_eq!(check.same_install("/srv/apps/app/ai.storyteller.photocraft/x86_64/stable/active/"), Ok(()));
        assert!(check.same_install("/srv/apps/app/ai.storyteller.photocraft/x86_64/beta/0f").is_err());
        assert!(check.same_install("/srv/apps/app/ai.storyteller.photocraft/x86_64/stable").is_err());
        assert!(check.same_install("/srv/apps/app/ai.storyteller.photocraft/x86_64/stable/0f/files").is_err());
        assert!(check.same_install("/mnt/srv/apps/app/ai.storyteller.photocraft/x86_64/stable/0f").is_err());
        // The user's and the system's copies start, also after an update.
        let users_copy = "/home/a/.local/share/flatpak/app/ai.storyteller.photocraft/x86_64/stable/1a";
        assert_eq!(deployed_check(USER_FLATPAK).same_install(users_copy), Ok(()));
        let systems_copy = "/var/lib/flatpak/app/ai.storyteller.photocraft/x86_64/stable/1a";
        assert_eq!(deployed_check(&system).same_install(systems_copy), Ok(()));
        // Another installation in a folder named like the user's isn't the user's: Flatpak looks for
        // its copy, and the user's own copy doesn't start.
        let archive = USER_FLATPAK.replace("/home/a/", "/srv/archive/");
        assert!(flatpak(&archive).unwrap().0.starts_with("--host flatpak run --arch=x86_64 "));
        assert!(deployed_check(&archive).same_install(users_copy).is_err());
        assert_eq!(deployed_check(&archive).same_install(&users_copy.replace("/home/a/", "/srv/archive/")), Ok(()));
        let no_home = flatpak_launch(USER_FLATPAK, None, &[]).unwrap();
        assert!(!no_home.args.contains(&OsString::from("--user")));
        // A CLI inside the client's Flatpak sandbox but outside `/app` starts nothing.
        let client = plan("/opt/pc/photocraft-cli", Platform::Other, true, None, None, true);
        assert_eq!(client, None);
        let cli_only = plan("/app/bin/photocraft-cli", Platform::Other, true, None, None, false);
        assert_eq!(cli_only, None);
        assert_eq!(plan("/apple/bin/photocraft-cli", Platform::Other, true, None, None, true), None);
        // `/app` on the host, with no `/.flatpak-info`, is a folder like any other.
        let host = plan("/app/bin/photocraft-cli", Platform::Other, false, None, None, true);
        assert_eq!(host, Some((PathBuf::from("/app/bin/photocraft"), Vec::new())));
    }

    #[test]
    fn an_app_path_that_is_no_deployment_of_the_app_starts_nothing() {
        let with_path =
            |path: &str| flatpak(&USER_FLATPAK.replace("/home/a/.local/share/flatpak/app/ai.storyteller.photocraft/x86_64/stable/0f/files", path));
        let whole = "/srv/app/ai.storyteller.photocraft/x86_64/stable/0f/files";
        assert!(with_path(whole).is_some());
        assert_eq!(with_path(&whole[1..]), None, "a relative path");
        assert_eq!(with_path("/srv/build/files"), None, "the folder of a build");
        assert_eq!(with_path("/files"), None);
        assert_eq!(with_path(&whole.replace("/files", "")), None);
        assert_eq!(with_path(&whole.replace("photocraft", "other")), None, "another app's files");
        assert_eq!(with_path(&whole.replace("/app/", "/runtime/")), None);
        // A branch only the path has follows the same rules as one of its own key.
        let odd = USER_FLATPAK.replace("branch=stable\n", "").replace("/stable/", "/--user/");
        assert_eq!(flatpak(&odd), None);
    }

    #[test]
    fn a_missing_flatpak_info_is_no_flatpak_and_an_odd_one_names_no_app() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("info");
        assert_eq!(flatpak_info(&file), None);
        std::fs::write(&file, USER_FLATPAK).unwrap();
        assert_eq!(flatpak_info(&file).as_deref(), Some(USER_FLATPAK));
        std::fs::write(&file, b"[Application]\nname=\xff\n").unwrap();
        assert_eq!(flatpak_info(&file).as_deref(), Some(""), "not UTF-8");
        std::fs::write(&file, "#".repeat(MAX_FLATPAK_INFO as usize + 1)).unwrap();
        assert_eq!(flatpak_info(&file).as_deref(), Some(""), "too large");
        assert_eq!(flatpak_info(dir.path()).as_deref(), Some(""), "a folder");
    }

    #[test]
    fn an_escaped_app_path_is_compared_as_the_path_it_stands_for() {
        // `/.flatpak-info` doubles a backslash; the host's answer has the path itself.
        let check = flatpak_launch(&USER_FLATPAK.replace("/home/a/", r"/home/a\\b/"), None, &[]).unwrap().host_check.unwrap();
        assert_eq!(check.same_install(r"/home/a\b/.local/share/flatpak/app/ai.storyteller.photocraft/x86_64/stable/0f"), Ok(()));
        let check = flatpak_launch(&USER_FLATPAK.replace("/home/a/", r"/home/a\nb/"), None, &[]).unwrap().host_check.unwrap();
        let answer = "/home/a\nb/.local/share/flatpak/app/ai.storyteller.photocraft/x86_64/stable/0f";
        assert_eq!(check.same_install(answer), Ok(()), "a line feed in the path");
        assert_eq!(unescaped(r"\sa\\s\t\n\r"), Some(" a\\s\t\n\r".into()));
        assert_eq!(unescaped(r"/home/a\x"), None);
        assert_eq!(unescaped(r"/home/a\"), None);
    }

    #[test]
    fn a_flatpak_with_names_flatpak_does_not_allow_starts_nothing() {
        assert_eq!(flatpak(""), None);
        assert_eq!(flatpak(&USER_FLATPAK.replace("[Application]", "[Runtime]")), None, "the name of another section");
        assert_eq!(flatpak(&USER_FLATPAK.replace("app-path=", "other-path=")), None, "no path on the host");
        assert_eq!(
            flatpak(&USER_FLATPAK.replace("app-path=/home/a/.local/share/flatpak/app/ai.storyteller.photocraft/x86_64/stable/0f/files", "app-path=")),
            None,
            "empty app path"
        );
        for id in
            ["", "photocraft", "ai.photocraft", "--command=sh", "ai..photocraft", "ai.storyteller.-x", "ai.storyteller.1x", "ai.storyteller.a b"]
        {
            assert_eq!(flatpak(&USER_FLATPAK.replace("ai.storyteller.photocraft\nruntime", &format!("{id}\nruntime"))), None, "{id}");
        }
        let long = format!("ai.storyteller.{}", "x".repeat(255));
        assert!(!is_flatpak_id(&long) && is_flatpak_id(&long[..255]));
        assert_eq!(flatpak(&USER_FLATPAK.replace("branch=stable", "branch=--user")), None);
        assert_eq!(flatpak(&USER_FLATPAK.replace("arch=x86_64", "arch=x86/64")), None);
        assert_eq!(flatpak(&USER_FLATPAK.replace("branch=stable", "branch=")), None);
        assert_eq!(flatpak(&USER_FLATPAK.replace("arch=x86_64", "arch=")), None);
    }

    #[test]
    fn a_host_that_refuses_gives_its_reason() {
        let denied = host_refusal("Portal call failed: org.freedesktop.DBus.Error.ServiceUnknown: x", "exit status: 1");
        assert!(denied.contains("--talk-name=org.freedesktop.Flatpak"), "{denied}");
        assert_eq!(host_refusal("org.freedesktop.DBus.Error.AccessDenied: x", "exit status: 1"), denied);
        assert!(host_refusal("error: app not installed", "exit status: 1").ends_with("error: app not installed"));
        assert!(host_refusal("", "exit status: 1").ends_with("exit status: 1"));
        assert!(host_refusal(&"é".repeat(9000), "").chars().count() < 600);

        let missing = std::process::Command::new("craft-test-no-such-flatpak-spawn");
        let error = ask_host(missing, HOST_CHECK_TIMEOUT).unwrap_err();
        assert!(error.contains("no flatpak-spawn"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn start_checks_the_host_before_running_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("started");
        let deployed = dir.path().join("deployed");
        let mut launch = Launch {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), r#": > "$0"; exit 3"#.into(), marker.clone().into_os_string()],
            host_check: Some(HostCheck { args: vec!["-c".into(), "exit 1".into()], deployed: deployed.clone() }),
        };
        // Generous: every script here ends by itself.
        let wait = Duration::from_secs(300);
        assert!(start(&launch, wait, wait).is_err());
        assert!(!marker.exists());

        let report_location = |path: PathBuf| vec!["-c".into(), r#"printf '%s\n' "$0""#.into(), path.into_os_string()];
        launch.host_check = Some(HostCheck { args: report_location(dir.path().join("other").join("commit")), deployed: deployed.clone() });
        assert!(start(&launch, wait, wait).is_err());
        assert!(!marker.exists());

        launch.host_check = Some(HostCheck { args: report_location(deployed.join("commit")), deployed });
        assert!(start(&launch, wait, wait).is_err());
        assert!(marker.exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_host_answers_refuses_or_stays_silent() {
        // Generous: only a host that stays silent waits this long.
        let wait = Duration::from_secs(300);
        assert_eq!(ask_host(sh("echo a warning >&2; echo /srv/apps"), wait), Ok("/srv/apps".into()));
        assert_eq!(ask_host(sh("printf '/srv/a\\nb\\n\\n'"), wait), Ok("/srv/a\nb\n".into()), "only the final line feed goes");
        // An answer longer than a pipe holds is read to its end, and so are warnings.
        let long = ask_host(sh("head -c 300000 /dev/zero | tr '\\0' x >&2; head -c 300000 /dev/zero | tr '\\0' x"), wait).unwrap();
        assert_eq!(long.len() as u64, MAX_ANSWER);
        let error = ask_host(sh("echo not installed >&2; exit 1"), wait).unwrap_err();
        assert!(error.ends_with(": not installed"), "{error}");
        let error = ask_host(sh("echo here; echo not installed >&2; exit 1"), wait).unwrap_err();
        assert!(error.ends_with(": not installed\nhere"), "{error}");
        // The shell reads until the test closes the pipe, which stays open: the question is ended.
        let (input, held) = std::io::pipe().unwrap();
        let mut waits = sh("read answer");
        waits.stdin(input);
        let error = ask_host(waits, Duration::ZERO).unwrap_err();
        assert!(error.contains("didn't answer"), "{error}");
        drop(held);
    }

    #[cfg(unix)]
    #[test]
    fn a_start_through_the_host_that_fails_at_once_is_an_error() {
        let wait = Duration::from_secs(300);
        let error = started_on_host(&mut sh("exit 3").spawn().unwrap(), wait).unwrap_err();
        assert!(error.contains('3'), "{error}");
        // A running app took over.
        assert_eq!(started_on_host(&mut sh("exit 0").spawn().unwrap(), wait), Ok(()));
        // Still running: the shell reads until the test closes the pipe.
        let (input, held) = std::io::pipe().unwrap();
        let mut waits = sh("read answer");
        waits.stdin(input);
        let mut child = waits.spawn().unwrap();
        assert_eq!(started_on_host(&mut child, Duration::ZERO), Ok(()));
        assert_eq!(child.try_wait().unwrap(), None);
        drop(held);
        child.wait().unwrap();
    }

    #[cfg(unix)]
    fn sh(script: &str) -> std::process::Command {
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn windows_starts_the_app_through_explorer() {
        let app = Path::new(r"C:\Program Files\PhotoCraft\photocraft.exe");
        let (program, args) = windows_launch(app, Some(OsStr::new(r"D:\Win")));
        assert_eq!(program, Path::new(r"D:\Win").join("explorer.exe"));
        assert_eq!(args, [app.as_os_str()]);
        // No usable %SystemRoot%: the default Windows folder.
        let default = Path::new(r"C:\Windows").join("explorer.exe");
        assert_eq!(windows_launch(app, Some(OsStr::new(""))).0, default);
        assert_eq!(windows_launch(app, None).0, default);
        // Explorer would split this path at the comma.
        let comma = Path::new(r"C:\Apps, tools\photocraft.exe");
        assert_eq!(windows_launch(comma, None), (comma.to_path_buf(), Vec::new()));
    }

    #[test]
    fn the_started_app_gets_the_variables_the_app_names() {
        let set = |name: &str| match name {
            "GRID_CONFIG_DIR" => Some(OsString::from("/data/a=b c")),
            "GRID_EMPTY" => Some(OsString::new()),
            _ => None,
        };
        let passed = passed_variables(&["GRID_CONFIG_DIR", "GRID_EMPTY", "GRID_UNSET"], set).unwrap();
        assert_eq!(passed, ["GRID_CONFIG_DIR=/data/a=b c", "GRID_EMPTY="]);
        for name in ["", "GRID_CONFIG_DIR=/data", "GRID\0"] {
            assert!(passed_variables(&[name], set).is_err(), "{name:?}");
            // The start says so, also where there is no app to start.
            let start = launcher_with_env(Path::new("/no-such-folder/photocraft-cli"), "photocraft", &[name]).unwrap();
            assert!(start().unwrap_err().contains("environment variable"), "{name:?}");
        }
        let start = |cli: &str, install: Install| launch_command(Path::new(cli), "photocraft", &install, &|_| true).unwrap();

        // The app's own sandbox, and only the start: `flatpak info` has no such option.
        let flatpak_info = Some(USER_FLATPAK.to_owned());
        let launch = start("/app/bin/photocraft-cli", Install { flatpak_info, passed, ..Install::default() });
        assert_eq!(launch.args[launch.args.len() - 3..], ["--env=GRID_CONFIG_DIR=/data/a=b c", "--env=GRID_EMPTY=", "ai.storyteller.photocraft"]);
        assert!(!launch.host_check.unwrap().args.iter().any(|arg| arg.to_string_lossy().starts_with("--env=")));

        // On Windows the app inherits the CLI's variables when the CLI starts it directly.
        let windows = |name: &str| {
            let passed = passed_variables(&[name], set).unwrap();
            start("/pc/photocraft-cli.exe", Install { platform: Platform::Windows, passed, ..Install::default() })
        };
        assert_eq!(windows("GRID_CONFIG_DIR"), Launch::new("/pc/photocraft.exe", Vec::new()));
        assert_eq!(windows("GRID_EMPTY"), Launch::new("/pc/photocraft.exe", Vec::new()));
        assert_eq!(windows("GRID_UNSET").program, Path::new(r"C:\Windows").join("explorer.exe"));
    }

    #[test]
    fn the_launch_command_fits_the_install() {
        // A Flatpak starts through the host, also with the variables of an AppImage client.
        let (program, _) = plan("/app/bin/photocraft-cli", Platform::Other, true, Some("/x.AppImage"), None, true).unwrap();
        assert_eq!(program, Path::new("flatpak-spawn"));
        // An AppImage starts its image, not the mount point the CLI runs from.
        assert_eq!(
            plan("/tmp/.mount/usr/bin/photocraft-cli", Platform::Other, false, Some("/home/a/P.AppImage"), None, false),
            Some((PathBuf::from("/home/a/P.AppImage"), Vec::new()))
        );
        // Another AppImage's variables (an MCP client packaged as one): the app beside the CLI.
        let client = plan("/opt/pc/photocraft-cli", Platform::Other, false, Some("/home/a/Client.AppImage"), None, true);
        assert_eq!(client, Some((PathBuf::from("/opt/pc/photocraft"), Vec::new())));
        let no_mount = Install { appimage: Some("/home/a/P.AppImage".into()), ..Install::default() };
        assert_eq!(
            launch_command(Path::new("/tmp/.mount/usr/bin/photocraft-cli"), "photocraft", &no_mount, &|_| false),
            None,
            "APPIMAGE without APPDIR"
        );
        // A macOS bundle opens through LaunchServices.
        let (program, args) = plan("/Applications/PhotoCraft.app/Contents/MacOS/photocraft-cli", Platform::MacOs, false, None, None, false).unwrap();
        assert_eq!(program, Path::new("/usr/bin/open"));
        assert_eq!(args, [OsString::from("-a"), OsString::from("/Applications/PhotoCraft.app")]);
        // Beside the CLI, by the app's file name.
        assert_eq!(plan("/opt/pc/photocraft-cli", Platform::Other, false, None, None, true), Some((PathBuf::from("/opt/pc/photocraft"), Vec::new())));
        let (program, args) = plan(r"C:\PC\photocraft-cli.exe", Platform::Windows, false, None, Some(r"C:\Win"), true).unwrap();
        assert_eq!(program, Path::new(r"C:\Win").join("explorer.exe"));
        // The app beside the CLI (on a non-Windows host the backslashes are no separators).
        assert_eq!(args, [Path::new(r"C:\PC\photocraft-cli.exe").parent().unwrap().join("photocraft.exe").into_os_string()]);
        // No app beside the CLI: nothing to start.
        assert_eq!(plan("/opt/pc/photocraft-cli", Platform::Other, false, None, None, false), None);
        assert_eq!(plan("photocraft-cli", Platform::Other, false, None, None, true).map(|p| p.0), Some(PathBuf::from("photocraft")));
    }

    #[test]
    fn a_window_never_shows_its_token() {
        let w = Window { port: 7, pid: 9, token: "ab".repeat(32) };
        assert!(!format!("{w:?}").contains("abab"));
        assert_eq!(w.addr(), "127.0.0.1:7");
    }
}
