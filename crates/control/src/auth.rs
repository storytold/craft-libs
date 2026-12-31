//! The control channel's per-launch token (docs/control-protocol.md). An app listening for
//! control makes a random token, writes it to a file only the user can read
//! ([`App::token_path`]) and refuses every connection whose first request doesn't carry it, so
//! other users on the same machine (loopback is shared, on Windows across remote-desktop sessions
//! too) can't drive the app. Clients find it with [`App::client_token`]. Next to it, `<port>.pid`
//! names the process that wrote it, so a client refused with a leftover token can say the file is
//! stale.

use std::ffi::OsString;
use std::io::{Error, ErrorKind, Read, Result};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Shortest token accepted from the app's `CONTROL_TOKEN` variable (hex characters).
pub const MIN_TOKEN_LEN: usize = 32;

/// Ports tried from the app's default port upward when it is taken (a second window, another
/// program).
pub const PORT_TRIES: u16 = 16;

/// Which app a control channel belongs to: where its token files live, its environment and its
/// name in messages.
#[derive(Clone, Copy)]
pub struct App {
    /// The app's name in messages ("restart SolidCraft").
    pub name: &'static str,
    /// The per-user data folder; the token files go in its `control` folder.
    pub data_dir: fn() -> Option<PathBuf>,
    /// The app's environment variable `name` (`CONTROL_DIR`, `CONTROL_TOKEN`), with the app's prefix.
    pub env: fn(&str) -> Option<OsString>,
    /// A time in seconds since the Unix epoch, as the app writes UTC times in messages.
    pub utc: fn(u64) -> String,
    /// The port the control channel tries first when the launch gives none. Below the ephemeral
    /// ranges of Linux (32768+) and Windows/macOS (49152+), so the system never hands it to an
    /// outgoing connection.
    pub default_port: u16,
}

/// Where the control channel listens, from the launch's `--control`/environment port and the app's
/// allow-agents setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listen {
    /// Exactly this port (`--control PORT`, the app's `CONTROL_PORT`); no fallback.
    Exact(u16),
    /// The app's [`App::default_port`], or the next free one of [`PORT_TRIES`].
    Default,
}

/// What a launch listens on. An explicit port wins over the app's allow-agents setting
/// (`enabled`), so a scripted launch works with the setting off; with the setting off and no port,
/// nothing listens.
pub fn plan(explicit: Option<u16>, enabled: bool) -> Option<Listen> {
    match explicit {
        Some(port) => Some(Listen::Exact(port)),
        None if enabled => Some(Listen::Default),
        None => None,
    }
}

/// Bind a loopback-only listener on `first`, or on the next free port when it is taken, up to
/// `tries` ports in all.
pub fn bind_with_fallback(first: u16, tries: u16) -> Result<std::net::TcpListener> {
    let mut last = Error::new(ErrorKind::AddrInUse, "no port to try");
    for port in (first..=u16::MAX).take(usize::from(tries.max(1))) {
        match std::net::TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => return Ok(l),
            // In use; Windows reports a port another program holds exclusively as denied.
            Err(e) if matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

impl App {
    /// The folder of the token files: `<data folder>/control` (the app's `CONTROL_DIR` replaces it).
    fn control_dir(&self) -> Option<PathBuf> {
        match (self.env)("CONTROL_DIR").filter(|d| !d.is_empty()) {
            Some(d) => Some(PathBuf::from(d)),
            None => Some((self.data_dir)()?.join("control")),
        }
    }

    /// The token file of the app listening on `port`: `<data folder>/control/<port>.token`
    /// (the app's `CONTROL_DIR` replaces the folder).
    pub fn token_path(&self, port: u16) -> Option<PathBuf> {
        Some(self.control_dir()?.join(format!("{port}.token")))
    }

    /// The discovery file: the port of the most recently started app, so a client with no port
    /// finds it. It holds only the port; the token stays in its own file.
    pub fn current_port_path(&self) -> Option<PathBuf> {
        Some(self.control_dir()?.join("current.port"))
    }

    /// Record `port` as the running app's, readable only by the user like the token files. It fails
    /// as [`App::write_token_file`] does when Windows takes too long to create the file.
    /// On Windows, the previous discovery file stays in place until the new one replaces it.
    pub fn write_current_port(&self, port: u16) -> Result<PathBuf> {
        let path = self.current_port_path().ok_or_else(|| Error::new(ErrorKind::NotFound, "no data folder"))?;
        write_private(&path, &port.to_string(), true)?;
        Ok(path)
    }

    /// The port the discovery file names, if there is one.
    pub fn read_current_port(&self) -> Option<u16> {
        parse_port(&std::fs::read_to_string(self.current_port_path()?).ok().filter(|t| t.len() <= 64)?)
    }

    /// Remove the discovery file (and its process file) at exit, unless a later app has taken it
    /// over: it names another port, or another launch now holds this port's token file. Under
    /// Flatpak every instance has its own loopback, so two windows can listen on the same port
    /// number and write the same file names; the one closing first must leave the other's (#8794).
    /// Run it after [`remove_token_file`], which takes this launch's own token file away first.
    pub fn remove_current_port(&self, port: u16, token: &str) {
        if let (Some(current), Some(file)) = (self.current_port_path(), self.token_path(port)) {
            remove_discovery(&current, &file, port, token);
        }
    }

    /// A token set on purpose with the app's `CONTROL_TOKEN` (test harnesses, sandboxed packages
    /// whose data folder the client can't see), if it is long enough.
    pub fn env_token(&self) -> Option<String> {
        (self.env)("CONTROL_TOKEN").and_then(|v| v.into_string().ok()).map(|t| t.trim().to_string()).filter(|t| t.len() >= MIN_TOKEN_LEN)
    }

    /// The token a client sends to the app on `port`: `explicit` (`--token`), else the app's
    /// `CONTROL_TOKEN`, else the app's token file. `None` when there is none, or when
    /// [`App::try_client_token`] refuses the token file.
    pub fn client_token(&self, port: u16, explicit: Option<&str>) -> Option<ClientToken> {
        self.try_client_token(port, explicit).ok().flatten()
    }

    /// [`App::client_token`], with the reason when the app's token file is refused. On macOS the
    /// access control list of a file that holds a token is removed, since it can let other accounts
    /// read a file that its mode keeps from them. A file whose mode lets others use it keeps its
    /// list.
    ///
    /// # Errors
    /// On macOS, when that list can't be removed. The message names the file and never holds the
    /// token.
    pub fn try_client_token(&self, port: u16, explicit: Option<&str>) -> Result<Option<ClientToken>> {
        if let Some(t) = explicit.map(str::trim).filter(|t| !t.is_empty()) {
            return Ok(Some(ClientToken { token: t.to_string(), file: None, app: *self }));
        }
        if let Some(t) = self.env_token() {
            return Ok(Some(ClientToken { token: t, file: None, app: *self }));
        }
        // Read directly, not through any agent's file scope: the app's own file.
        self.token_path(port).map_or(Ok(None), |path| read_token_file(&path, *self))
    }

    /// Write `token` to `path`, readable and writable only by the user: the folder is made `0700`
    /// and the file `0600` on Unix; on macOS the folder also loses an access control list that allows
    /// an account something, and the call fails when that list can't be removed; on Windows the file is created with an access list of the user
    /// and SYSTEM only and the token is written through the handle that created it
    /// (`create_for_user`), so the file never has its folder's access list. The caller waits up to
    /// 10 seconds for Windows to create the private file. If that wait expires, the call fails with
    /// [`ErrorKind::TimedOut`] and writes no token file. Before creation, the call tries to remove
    /// any token file left by an earlier launch and ignores removal errors. The process file beside
    /// it ([`pid_path`]) records this process, best effort.
    pub fn write_token_file(&self, path: &Path, token: &str) -> Result<()> {
        write_private(path, token, false)
    }
}

/// [`App::write_token_file`]. On Windows, `replace` keeps the discovery file in place until the
/// new file replaces it.
fn write_private(path: &Path, token: &str, replace: bool) -> Result<()> {
    #[cfg(windows)]
    let create = |p: &Path, contents: &[u8]| create_for_user(p, contents, replace);
    #[cfg(not(windows))]
    let create = create_new_file;
    write_token_file_with(path, token, cfg!(windows) && replace, create)
}

fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|p| *p != 0)
}

/// [`App::remove_current_port`] on given files: `current` is the discovery file, `file` the token
/// file of `port`.
fn remove_discovery(current: &Path, file: &Path, port: u16, token: &str) {
    let named = std::fs::read_to_string(current).ok().filter(|t| t.len() <= 64).and_then(|t| parse_port(&t));
    if named != Some(port) || held_by_another(file, token) {
        return;
    }
    let _ = std::fs::remove_file(current);
    let _ = std::fs::remove_file(pid_path(current));
}

/// A client token and, when it came from a token file, where that file is.
pub struct ClientToken {
    pub token: String,
    pub file: Option<TokenSource>,
    /// The app it is for, named in an explanation.
    pub app: App,
}

/// The token file a client read: its path, when it was written and the process that wrote it.
pub struct TokenSource {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    /// From `<port>.pid`: the writer's process id and, on Linux, its start time.
    pub writer: Option<(u32, Option<u64>)>,
}

impl ClientToken {
    /// The app's `error`, and for a refused token read from a file, which file it was, when it
    /// was written and whether the instance that wrote it has exited. Never the token itself.
    pub fn explain_error(&self, error: &str) -> String {
        let Some(src) = &self.file else { return error.to_string() };
        if !error.starts_with("unauthorized") {
            return error.to_string();
        }
        let written = src
            .modified
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|t| (self.app.utc)(t.as_secs()))
            .unwrap_or_else(|| "at an unknown time".into());
        let age = src.modified.and_then(|t| t.elapsed().ok()).map(|d| format!(" ({} s ago)", d.as_secs())).unwrap_or_default();
        let path = src.path.display();
        let name = self.app.name;
        match src.writer.filter(|(pid, start)| writer_exited(*pid, *start)) {
            Some((pid, _)) => format!(
                "{error}; stale token file from an instance that exited (process {pid}): {path}, written {written}{age}; delete that file or restart {name}"
            ),
            None => format!("{error}; token from {path}, written {written}{age}; if {name} was force-quit, restart it or delete that file"),
        }
    }
}

/// Files bigger than this are not token files.
const MAX_TOKEN_FILE: u64 = 4096;

/// The token in the token file at `path`; `None` when no readable token file is there. On macOS the
/// file loses its access control list, and an error says why that failed.
fn read_token_file(path: &Path, app: App) -> Result<Option<ClientToken>> {
    let Some((file, token)) = open_token(path) else { return Ok(None) };
    // An earlier version could leave the file with the access control list of its folder.
    #[cfg(target_os = "macos")]
    craft_owner_only::remove_access_list_if_private(path, &file).map_err(|e| {
        let text = format!("{}: its access control list can't be removed ({e}); remove it with chmod -N", path.display());
        Error::new(e.kind(), text)
    })?;
    let modified = file.metadata().ok().and_then(|m| m.modified().ok());
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let writer = read_pid_file(&pid_path(&path));
    Ok(Some(ClientToken { token, file: Some(TokenSource { path, modified, writer }), app }))
}

/// The open token file at `path` and the token it holds, trimmed; `None` when there is no readable
/// token file.
fn open_token(path: &Path) -> Option<(std::fs::File, String)> {
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    (&file).take(MAX_TOKEN_FILE + 1).read_to_string(&mut text).ok()?;
    let token = text.trim();
    (text.len() as u64 <= MAX_TOKEN_FILE && !token.is_empty()).then(|| (file, token.to_string()))
}

/// The process file beside the token file `path`: `7878.token` → `7878.pid`.
pub fn pid_path(path: &Path) -> PathBuf {
    path.with_extension("pid")
}

/// `<pid> [<start time>]`; anything else (or no file) is no information.
fn read_pid_file(path: &Path) -> Option<(u32, Option<u64>)> {
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(256).read_to_string(&mut text).ok()?;
    let mut fields = text.split_whitespace();
    let pid = fields.next()?.parse::<u32>().ok().filter(|&pid| pid > 0)?;
    Some((pid, fields.next().and_then(|s| s.parse().ok())))
}

/// Whether the process that wrote a token file is known to be gone: not running, or its id now
/// belongs to a process that started at another time. Unknown counts as running.
fn writer_exited(pid: u32, start: Option<u64>) -> bool {
    process_running(pid) == Some(false) || start.zip(process_start(pid)).is_some_and(|(saved, now)| saved != now)
}

/// Whether process `pid` runs; `None` when that can't be found out.
fn process_running(pid: u32) -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        if !Path::new("/proc/self").exists() {
            return None;
        }
        match std::fs::metadata(format!("/proc/{pid}")) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let output = std::process::Command::new("ps").args(["-p", &pid.to_string(), "-o", "pid="]).output().ok()?;
        if output.status.success() {
            return Some(true);
        }
        (output.status.code() == Some(1) && output.stdout.iter().all(u8::is_ascii_whitespace)).then_some(false)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        if !output.status.success() || output.stdout.is_empty() {
            return None;
        }
        // `"image","pid",…` per process; with no match, a message line without a pid.
        let text = String::from_utf8_lossy(&output.stdout);
        Some(text.lines().any(|line| line.split("\",\"").nth(1).and_then(|s| s.trim_matches('"').parse::<u32>().ok()) == Some(pid)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        None
    }
}

/// Linux: the process's start time (clock ticks after boot), which tells a reused id apart.
fn process_start(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        // The name of the program is in parentheses, and its bytes need not be UTF-8.
        let mut stat = Vec::new();
        std::fs::File::open(format!("/proc/{pid}/stat")).ok()?.take(4096).read_to_end(&mut stat).ok()?;
        String::from_utf8_lossy(&stat).rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// `a == b`, taking the same time wherever they differ. The comparison lives in
/// [`craft_control_protocol`], so this crate and servers built on that crate check tokens alike.
pub use craft_control_protocol::tokens_match;

/// [`App::write_token_file`], with `create` making the new file with its contents, readable only
/// by the user. `replace` means `create` replaces the existing file once the new file is ready.
fn write_token_file_with(path: &Path, token: &str, replace: bool, create: impl FnOnce(&Path, &[u8]) -> Result<()>) -> Result<()> {
    let dir = path.parent().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "no folder"))?;
    create_token_dir(dir)?;
    #[cfg(unix)]
    make_dir_private(dir)?;
    // Only once the folder is private, so an error there leaves the existing file.
    if !replace {
        let _ = std::fs::remove_file(path);
    }
    create(path, format!("{token}\n").as_bytes())?;
    let pid = std::process::id();
    let line = process_start(pid).map_or_else(|| format!("{pid}\n"), |start| format!("{pid} {start}\n"));
    let _ = std::fs::write(pid_path(path), line);
    Ok(())
}

/// Give the token file's folder `dir`, or the folder that a link there leads to, mode `0700`. On macOS
/// it also loses an access control list that allows an account something.
#[cfg(unix)]
fn make_dir_private(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // The link is followed once, so both changes are made to the same folder.
    let dir = std::fs::canonicalize(dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    #[cfg(target_os = "macos")]
    remove_dir_access_list(&dir)?;
    Ok(())
}

/// Remove the access control list of the folder `dir`, which is not a link, when it allows an account
/// something. A list that only refuses stays.
#[cfg(target_os = "macos")]
fn remove_dir_access_list(dir: &Path) -> Result<()> {
    let removed = std::fs::symlink_metadata(dir).and_then(|meta| craft_owner_only::remove_access_list_that_allows(dir, &meta));
    removed.map_err(|e| {
        let text = format!("{}: its access control list can't be removed ({e}); remove it with chmod -N", dir.display());
        Error::new(e.kind(), text)
    })
}

/// Create the token file's folder `dir`, and the folders above it, where they don't exist yet. On
/// macOS a new `dir` does not get the access control list that the folder above gives new folders.
fn create_token_dir(dir: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        if dir.is_dir() {
            return Ok(());
        }
        if let Some(above) = dir.parent() {
            std::fs::create_dir_all(above)?;
        }
        match craft_owner_only::create_private_dir_where_kept(dir) {
            // Another launch was faster.
            Err(e) if e.kind() == ErrorKind::AlreadyExists && dir.is_dir() => Ok(()),
            made => made,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Remove a token file this launch wrote, and its process file, while it still holds `token`.
/// Another launch may have written the same file since (a second window on the same port,
/// #8794); its file stays. The process id can't tell the two apart, as every Flatpak instance
/// has the same one, but each launch's token is its own.
pub fn remove_token_file(path: &Path, token: &str) {
    if read_token(path).is_some_and(|held| tokens_match(&held, token.trim())) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(pid_path(path));
    }
}

/// The token a token file holds, trimmed; `None` when there is no readable token file. Only compared
/// with this launch's own token, so the file's access control list stays as it is.
fn read_token(path: &Path) -> Option<String> {
    open_token(path).map(|(_, token)| token)
}

/// Whether the token file at `path` holds a token other than `token`: another launch's.
fn held_by_another(path: &Path, token: &str) -> bool {
    read_token(path).is_some_and(|held| !tokens_match(&held, token.trim()))
}

/// Create `path`, which must not exist yet, holding `contents`: mode `0600` on Unix, and on macOS
/// without the access control list that its folder gives new files. On Windows a file created this
/// way has its folder's access list, so only tests use it there; the token file is made by
/// `create_for_user`.
#[cfg(any(not(windows), test))]
fn create_new_file(path: &Path, contents: &[u8]) -> Result<()> {
    use std::io::Write as _;
    #[cfg(target_os = "macos")]
    let mut f = craft_owner_only::open_new_file_without_list(path)?;
    #[cfg(not(target_os = "macos"))]
    let mut f = {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(path)?
    };
    f.write_all(contents)?;
    f.sync_all()
}

/// How long creating the token file may take on Windows (#6145), where a folder on a network drive
/// or security software can hold it up. Waiting on it without a limit froze the app.
#[cfg(windows)]
const CREATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Windows: create `path` with the current user as owner and an access list of that user and
/// SYSTEM only, given to Windows in the call that creates the file, with `contents` written
/// through that handle, then named `path`.
/// Another account never gets a moment in which the file has its folder's access list and could be
/// opened. [`create_within`] says what happens when the create takes longer than [`CREATE_LIMIT`],
/// and what `replace` changes.
#[cfg(windows)]
fn create_for_user(path: &Path, contents: &[u8], replace: bool) -> Result<()> {
    use craft_platform::owner_only;
    /// How many creates that were not waited for are still running.
    static STUCK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    create_within(path, contents, replace, CREATE_LIMIT, &STUCK, owner_only::create_private_file_for_current_user).0
}

/// The error of a create that wasn't waited for, of kind [`ErrorKind::TimedOut`]. No file is made in
/// its place: one created another way would have its folder's access list.
#[cfg(any(windows, test))]
fn not_waited_for(path: &Path) -> Error {
    Error::new(ErrorKind::TimedOut, format!("creating {} for its user only did not finish in time", path.display()))
}

/// Run `private`, which creates a file holding `contents` for the user alone, on a thread of its
/// own, and wait for it at most `limit`. The thread creates a file of its own beside `path`
/// (`.<name>.<process id>.<count>.tmp`), and the file takes the name `path` only once `private`
/// has finished, so `path` never holds a file that is still being written. With `replace`, a rename
/// replaces any existing file. Without `replace`, see [`place_new`] for how existing files are
/// handled, including on volumes without hard links. If `private` fails or times out, any existing
/// file at `path` stays in place.
/// When the thread hasn't finished in time, the result is the error [`not_waited_for`] makes, the
/// thread removes its file whenever it does finish, and `stuck` counts it until then. While `stuck`
/// counts any thread, no other thread is started and the call fails with that error at once, so a
/// drive that doesn't answer holds at most the threads that were started together. The thread's
/// handle is returned for tests.
#[cfg(any(windows, test))]
fn create_within(
    path: &Path,
    contents: &[u8],
    replace: bool,
    limit: std::time::Duration,
    stuck: &'static std::sync::atomic::AtomicUsize,
    private: impl FnOnce(&Path, &[u8]) -> Result<()> + Send + 'static,
) -> (Result<()>, Option<std::thread::JoinHandle<()>>) {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::sync::{Arc, Mutex, PoisonError};
    /// Numbers the thread's files within this process.
    static COUNT: AtomicU64 = AtomicU64::new(0);
    if stuck.load(Ordering::Acquire) > 0 {
        return (Err(not_waited_for(path)), None);
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let staged = path.with_file_name(format!(".{name}.{}.{}.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let (sender, receiver) = channel();
    // Set under the lock when the caller stops waiting; the thread reads it under the same lock
    // before it reports, so its result is either received or its file is removed.
    let abandoned = Arc::new(Mutex::new(false));
    let (own_file, owned_contents, flag) = (staged.clone(), contents.to_vec(), Arc::clone(&abandoned));
    let spawned = std::thread::Builder::new().name("craft-control-token-file".into()).spawn(move || {
        let made = private(&own_file, &owned_contents);
        let abandoned = flag.lock().unwrap_or_else(PoisonError::into_inner);
        if *abandoned {
            let _ = std::fs::remove_file(&own_file);
            stuck.fetch_sub(1, Ordering::AcqRel);
        } else {
            let _ = sender.send(made);
        }
    });
    let handle = match spawned {
        Ok(handle) => handle,
        Err(e) => return (Err(e), None),
    };
    let made = match receiver.recv_timeout(limit) {
        Ok(made) => made,
        Err(RecvTimeoutError::Disconnected) => Err(Error::other(format!("the thread creating {} stopped", path.display()))),
        Err(RecvTimeoutError::Timeout) => {
            let mut abandoned = abandoned.lock().unwrap_or_else(PoisonError::into_inner);
            match receiver.try_recv() {
                Ok(made) => made,
                Err(_) => {
                    *abandoned = true;
                    stuck.fetch_add(1, Ordering::AcqRel);
                    drop(abandoned);
                    return (Err(not_waited_for(path)), Some(handle));
                }
            }
        }
    };
    let placed = made.and_then(|()| if replace { std::fs::rename(&staged, path) } else { place_new(&staged, path) });
    let _ = std::fs::remove_file(&staged);
    (placed, Some(handle))
}

/// Give the finished file `staged` the name `path`, which must not exist yet: a second launch
/// writing the same token file at the same time gets [`ErrorKind::AlreadyExists`], as a
/// `create_new` there would, instead of replacing the first one's token. The new name is a hard
/// link. On a volume without hard links the file is renamed once `path` is found free; there a
/// launch that puts its file at `path` between that check and the rename has it replaced, as std
/// offers no rename that refuses an existing file without `unsafe`. `staged` is left for the
/// caller to remove.
#[cfg(any(windows, test))]
fn place_new(staged: &Path, path: &Path) -> Result<()> {
    match std::fs::hard_link(staged, path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists || std::fs::symlink_metadata(path).is_ok() => {
            Err(Error::new(ErrorKind::AlreadyExists, format!("{}: {e}", path.display())))
        }
        Err(_) => std::fs::rename(staged, path),
    }
}

/// Removes the token file (path, token) when the app ends, while it still holds that token.
pub struct TokenFile(pub PathBuf, pub String);

impl Drop for TokenFile {
    fn drop(&mut self) {
        remove_token_file(&self.0, &self.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app with no data folder and no environment, whose times read `t<seconds>`.
    const TEST: App = App { name: "TestCraft", data_dir: || None, env: |_| None, utc: |secs| format!("t{secs}"), default_port: 27878 };

    /// #6145: a private create that doesn't finish in time doesn't hold the caller up: the call
    /// fails and no file is made in another way. The file the late create makes is removed when it
    /// finishes and never takes the token file's name, even when a later write has put a file
    /// there. While it runs, the next create starts no thread of its own. A create that finishes in
    /// time puts its file in place unless a file already has the name, and one that fails, also as
    /// timed out by itself, leaves nothing.
    #[test]
    fn a_private_create_that_does_not_finish_in_time_is_not_waited_for() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc::channel;
        use std::time::Duration;
        static STUCK: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("craft-control-create-limit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names = || {
            let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        let path = dir.join("7878.port");
        let (go, wait) = channel::<()>();
        let (made, handle) = create_within(&path, b"7878\n", false, Duration::ZERO, &STUCK, move |p, c| {
            wait.recv().map_err(Error::other)?;
            create_new_file(p, c)
        });
        assert_eq!(STUCK.load(Ordering::Acquire), 1);
        assert_eq!(made.unwrap_err().kind(), ErrorKind::TimedOut);
        assert!(names().is_empty(), "{:?}", names());
        let unused = |_: &Path, _: &[u8]| -> Result<()> { panic!("a second thread was started") };
        let (again, none) = create_within(&path, b"7878\n", false, Duration::from_secs(600), &STUCK, unused);
        assert_eq!(again.unwrap_err().kind(), ErrorKind::TimedOut);
        assert!(none.is_none());
        assert!(names().is_empty(), "{:?}", names());
        // A later write of the same contents, as a retry of the same port would make.
        create_new_file(&path, b"7878\n").unwrap();
        go.send(()).unwrap();
        handle.unwrap().join().unwrap();
        assert_eq!(STUCK.load(Ordering::Acquire), 0);
        assert_eq!(names(), ["7878.port"]);
        assert_eq!(read_token(&path).as_deref(), Some("7878"));
        std::fs::remove_file(&path).unwrap();
        let path = dir.join("quick.token");
        let (made, handle) = create_within(&path, b"quick\n", false, Duration::from_secs(600), &STUCK, create_new_file);
        made.unwrap();
        handle.unwrap().join().unwrap();
        assert_eq!(names(), ["quick.token"]);
        assert_eq!(read_token(&path).as_deref(), Some("quick"));
        // Another launch's file at the name is kept, as `create_new` keeps it.
        let (made, handle) = create_within(&path, b"later\n", false, Duration::from_secs(600), &STUCK, create_new_file);
        assert_eq!(made.unwrap_err().kind(), ErrorKind::AlreadyExists);
        handle.unwrap().join().unwrap();
        assert_eq!(names(), ["quick.token"]);
        assert_eq!(read_token(&path).as_deref(), Some("quick"));
        // With `replace` (the discovery file) the later launch's file takes the name.
        let (made, handle) = create_within(&path, b"later\n", true, Duration::from_secs(600), &STUCK, create_new_file);
        made.unwrap();
        handle.unwrap().join().unwrap();
        assert_eq!(names(), ["quick.token"]);
        assert_eq!(read_token(&path).as_deref(), Some("later"));
        let refused = |_: &Path, _: &[u8]| -> Result<()> { Err(Error::other("refused")) };
        let (made, handle) = create_within(&dir.join("refused.token"), b"other\n", false, Duration::from_secs(600), &STUCK, refused);
        assert!(made.is_err());
        handle.unwrap().join().unwrap();
        assert_eq!(names(), ["quick.token"]);
        // A create that ran out of time by itself, as on a network drive that gave up.
        let ended = |_: &Path, _: &[u8]| -> Result<()> { Err(Error::new(ErrorKind::TimedOut, "the drive did not answer")) };
        let (made, handle) = create_within(&dir.join("ended.token"), b"ended\n", false, Duration::from_secs(600), &STUCK, ended);
        assert_eq!(made.unwrap_err().kind(), ErrorKind::TimedOut);
        handle.unwrap().join().unwrap();
        assert_eq!(names(), ["quick.token"]);
        assert_eq!(STUCK.load(Ordering::Acquire), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file that couldn't be created leaves no process file beside it, and the error goes to the
    /// caller. A created one gets the token and a newline.
    #[test]
    fn a_token_file_that_could_not_be_created_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("craft-control-create-{}", std::process::id()));
        let path = dir.join("7879.token");
        let e = write_token_file_with(&path, "secret-token", false, |_, _| Err(Error::new(ErrorKind::TimedOut, "refused"))).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::TimedOut);
        assert!(!path.exists() && !pid_path(&path).exists());
        write_token_file_with(&path, "secret-token", false, create_new_file).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"secret-token\n");
        assert!(pid_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// In both control folders, a private create leaves no new file if it writes and then fails
    /// or panics, or if it writes after the caller stops waiting. A failed replacement keeps the
    /// old discovery file.
    #[test]
    fn a_failed_private_create_leaves_no_file_in_any_folder() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc::channel;
        use std::time::Duration;
        const LONG: Duration = Duration::from_secs(600);
        // The functions of an `App` hold nothing.
        static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        fn folder(name: &str) -> PathBuf {
            ROOT.get().unwrap().join(name)
        }
        let root = tempfile::tempdir().unwrap();
        ROOT.set(root.path().to_owned()).unwrap();
        let default = App { data_dir: || Some(folder("data")), ..TEST };
        let named = App { env: |name| (name == "CONTROL_DIR").then(|| folder("named").into_os_string()), ..default };
        for (app, expected) in [(default, folder("data").join("control")), (named, folder("named"))] {
            let path = app.token_path(7881).unwrap();
            let discovery = app.current_port_path().unwrap();
            let dir = path.parent().unwrap();
            assert_eq!(dir, expected);
            assert_eq!(discovery.parent().unwrap(), expected);
            let files = || std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name()).collect::<Vec<_>>();
            let assert_empty = |case: &str| {
                let files = files();
                assert!(files.is_empty(), "{case} in {}: {files:?}", dir.display());
            };
            let kinds = [
                ErrorKind::PermissionDenied,
                ErrorKind::NotFound,
                ErrorKind::AlreadyExists,
                ErrorKind::StorageFull,
                ErrorKind::Unsupported,
                ErrorKind::Interrupted,
                ErrorKind::WouldBlock,
                ErrorKind::TimedOut,
                ErrorKind::Other,
            ];
            static STUCK: AtomicUsize = AtomicUsize::new(0);
            for kind in kinds {
                let fails = move |p: &Path, contents: &[u8]| -> Result<()> {
                    create_new_file(p, contents)?;
                    Err(kind.into())
                };
                let made = write_token_file_with(&path, "secret-token", false, |p, c| create_within(p, c, false, LONG, &STUCK, fails).0);
                assert_eq!(made.unwrap_err().kind(), kind);
                assert_empty(&kind.to_string());
            }

            std::fs::write(&discovery, b"7878\n").unwrap();
            let fails = |p: &Path, contents: &[u8]| -> Result<()> {
                create_new_file(p, contents)?;
                Err(ErrorKind::PermissionDenied.into())
            };
            let made = write_token_file_with(&discovery, "7881", true, |p, c| create_within(p, c, true, LONG, &STUCK, fails).0);
            assert_eq!(made.unwrap_err().kind(), ErrorKind::PermissionDenied);
            assert_eq!(files(), ["current.port"]);
            assert_eq!(std::fs::read(&discovery).unwrap(), b"7878\n");
            std::fs::remove_file(&discovery).unwrap();

            static STOPPED: AtomicUsize = AtomicUsize::new(0);
            let (wrote, written) = channel();
            let stops = {
                let wrote = wrote.clone();
                move |p: &Path, contents: &[u8]| -> Result<()> {
                    create_new_file(p, contents)?;
                    wrote.send(()).unwrap();
                    panic!("the create stops")
                }
            };
            write_token_file_with(&path, "secret-token", false, |p, c| create_within(p, c, false, LONG, &STOPPED, stops).0).unwrap_err();
            written.try_recv().expect("the thread made its file before it stopped");
            assert_empty("a stopped thread");

            static LATE: AtomicUsize = AtomicUsize::new(0);
            let (go, wait) = channel::<()>();
            let mut thread = None;
            let late = move |p: &Path, contents: &[u8]| -> Result<()> {
                wait.recv().map_err(Error::other)?;
                create_new_file(p, contents)?;
                wrote.send(()).map_err(Error::other)
            };
            let made = write_token_file_with(&path, "secret-token", false, |p, c| {
                let (made, handle) = create_within(p, c, false, Duration::ZERO, &LATE, late);
                thread = handle;
                made
            });
            assert_eq!(made.unwrap_err().kind(), ErrorKind::TimedOut);
            assert_empty("a create that is still running");
            go.send(()).unwrap();
            thread.unwrap().join().unwrap();
            written.try_recv().expect("the late create made its file");
            assert_empty("a create that finished late");
        }
    }

    #[test]
    fn a_create_timeout_keeps_the_discovery_file_when_replacing_and_removes_the_old_token() {
        let dir = tempfile::tempdir().unwrap();
        let discovery = dir.path().join("current.port");
        let token = dir.path().join("7879.token");
        std::fs::write(&discovery, b"7878\n").unwrap();
        std::fs::write(&token, b"old-token\n").unwrap();
        let timed_out = |_: &Path, _: &[u8]| Err(ErrorKind::TimedOut.into());

        let err = write_token_file_with(&discovery, "7879", true, timed_out).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::TimedOut);
        assert_eq!(std::fs::read(&discovery).unwrap(), b"7878\n");

        let err = write_token_file_with(&token, "new-token", false, timed_out).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::TimedOut);
        assert!(!token.exists());
    }

    /// On Windows the token file is its user's alone from the moment it exists: in a folder that
    /// lets Users read what is created in it, the file has no entry for Users and no other
    /// account's access.
    #[cfg(windows)]
    #[test]
    fn the_token_file_is_private_from_the_start_on_windows() {
        use craft_platform::owner_only;
        let dir = std::env::temp_dir().join(format!("craft-control-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("icacls").arg(&dir).arg("/grant").arg("*S-1-5-32-545:(OI)(CI)R").output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        let path = dir.join("7880.token");
        TEST.write_token_file(&path, "secret-token").unwrap();
        let sddl = owner_only::sddl_of(&path).unwrap();
        assert!(!sddl.contains(";BU)") && !sddl.contains(";S-1-5-32-545)"), "Users must not inherit read access: {sddl}");
        assert_eq!(owner_only::foreign_access(&sddl, &owner_only::current_user_sid().unwrap()), None, "{sddl}");
        assert_eq!(read_token(&path).as_deref(), Some("secret-token"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The preference starts the listener by default, off it doesn't, and a port given on the
    /// command line or in the environment wins over it either way.
    #[test]
    fn the_preference_decides_unless_a_port_is_given() {
        assert_eq!(plan(None, true), Some(Listen::Default));
        assert_eq!(plan(None, false), None);
        assert_eq!(plan(Some(7878), false), Some(Listen::Exact(7878)));
        assert_eq!(plan(Some(7878), true), Some(Listen::Exact(7878)));
    }

    /// A taken port falls through to the next free one, on loopback only; a run of taken ports
    /// is an error, not a hang.
    #[test]
    fn a_taken_port_falls_back_to_the_next_free_one() {
        let first = bind_with_fallback(TEST.default_port, PORT_TRIES).unwrap();
        let a = first.local_addr().unwrap();
        assert!(a.ip().is_loopback() && (TEST.default_port..TEST.default_port + PORT_TRIES).contains(&a.port()), "{a}");
        let second = bind_with_fallback(a.port(), PORT_TRIES).unwrap();
        assert!(second.local_addr().unwrap().port() > a.port());
        assert!(bind_with_fallback(a.port(), 1).is_err());
    }

    #[test]
    fn the_discovery_file_holds_a_port() {
        assert_eq!(parse_port("27879\n"), Some(27879));
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port("70000"), None);
        assert_eq!(parse_port("nope"), None);
        let dir = std::env::temp_dir().join(format!("solidcraft-current-port-{}", std::process::id()));
        let path = dir.join("current.port");
        TEST.write_token_file(&path, "27881").unwrap();
        assert_eq!(parse_port(&std::fs::read_to_string(&path).unwrap()), Some(27881));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A one-line token file (and one with no process file) still reads.
    #[test]
    fn a_token_file_reads_with_and_without_its_process_file() {
        let dir = std::env::temp_dir().join(format!("craft-control-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("7879.token");
        std::fs::write(&path, "legacy-token\n").unwrap();
        let client = read_token_file(&path, TEST).unwrap().unwrap();
        assert_eq!(client.token, "legacy-token");
        let src = client.file.as_ref().unwrap();
        assert_eq!(src.path, std::fs::canonicalize(&path).unwrap());
        assert!(src.modified.is_some() && src.writer.is_none());
        std::fs::write(pid_path(&path), "not a pid\n").unwrap();
        assert!(read_token_file(&path, TEST).unwrap().unwrap().file.unwrap().writer.is_none());
        std::fs::write(&path, "x".repeat(4097)).unwrap();
        assert!(read_token_file(&path, TEST).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refused token's explanation names the app and writes the time as the app does.
    #[test]
    fn an_explanation_names_the_app() {
        let file = Some(TokenSource { path: PathBuf::from("7878.token"), modified: Some(UNIX_EPOCH), writer: None });
        let client = ClientToken { token: "secret-token".into(), file, app: TEST };
        let error = client.explain_error("unauthorized");
        assert!(error.contains("written t0 (") && error.contains("if TestCraft was force-quit"), "{error}");
        assert!(!error.contains("secret-token"), "{error}");
        let explicit = TEST.client_token(0, Some("explicit-token")).unwrap();
        assert!(explicit.token == "explicit-token" && explicit.file.is_none());
        assert_eq!(explicit.explain_error("unauthorized"), "unauthorized");
    }

    /// A process file naming a process that has exited marks the token file stale.
    /// Where the process inspector cannot run (a sandboxed test runner), the exit
    /// is unknown, and the explanation must not claim it.
    #[cfg(any(unix, windows))]
    #[test]
    fn a_token_file_from_an_exited_process_is_stale() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "auth::tests::the_preference_decides_unless_a_port_is_given"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(child.wait().unwrap().success());
        let source = |writer| Some(TokenSource { path: PathBuf::from("7878.token"), modified: None, writer });
        let stale = ClientToken { token: "secret-token".into(), file: source(Some((pid, None))), app: TEST };
        let error = stale.explain_error("unauthorized");
        match process_running(pid) {
            Some(false) => {
                assert!(error.contains(&format!("stale token file from an instance that exited (process {pid}): 7878.token")), "{error}");
            }
            None => assert!(!error.contains("stale") && error.contains("restart it or delete that file"), "{error}"),
            Some(true) => panic!("the reaped child {pid} is reported as running"),
        }
        assert!(!error.contains("secret-token"));
        let live = ClientToken { token: "t".into(), file: source(Some((std::process::id(), process_start(std::process::id())))), app: TEST };
        assert!(!live.explain_error("unauthorized").contains("stale"));
        #[cfg(target_os = "linux")]
        {
            let reused = process_start(std::process::id()).map(|s| s + 1);
            let reused = ClientToken { token: "t".into(), file: source(Some((std::process::id(), reused))), app: TEST };
            assert!(reused.explain_error("unauthorized").contains("stale token file"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_whose_name_is_no_text_has_a_start_time() {
        let pid = std::process::id();
        let start = process_start(pid);
        std::fs::write("/proc/self/comm", b"\xff) 1").unwrap();
        let stat = std::fs::read("/proc/self/stat").unwrap();
        assert!(stat.windows(6).any(|part| part == b"(\xff) 1)"), "the test needs a name that is not UTF-8");
        assert!(start.is_some() && process_start(pid) == start);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_client_removes_the_access_control_list_of_the_token_file_or_refuses_it() {
        use craft_owner_only::has_access_list;
        static CONTROL_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        const FILE_APP: App = App { env: |name| (name == "CONTROL_DIR").then(|| CONTROL_DIR.get().unwrap().clone().into_os_string()), ..TEST };
        const ENV_TOKEN: &str = "an-environment-token-long-enough-to-use";
        let dir = craft_testkit::temp::TempDir::new("control-client-token-list").unwrap();
        craft_testkit::temp::share_new_entries(dir.path()).unwrap();
        CONTROL_DIR.set(dir.path().to_owned()).unwrap();
        let port = TEST.default_port;
        let locked = FILE_APP.token_path(port).unwrap();
        let [read, empty] = ["read", "empty"].map(|name| dir.path().join(name));
        for (path, text) in [(&read, "secret-token\n"), (&locked, "secret-token\n"), (&empty, "\n")] {
            std::fs::write(path, text).unwrap();
            std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
            assert!(has_access_list(path).unwrap());
        }
        assert_eq!(read_token_file(&read, TEST).unwrap().unwrap().token, "secret-token");
        assert!(!has_access_list(&read).unwrap());

        let flag = |flag: &str| std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&locked).status().unwrap().success();
        let app = App { env: |name| if name == "CONTROL_TOKEN" { Some(ENV_TOKEN.into()) } else { (FILE_APP.env)(name) }, ..FILE_APP };
        assert!(flag("uchg"));
        let refused = FILE_APP.try_client_token(port, None).map(|token| token.is_some());
        let explicit = app.try_client_token(port, Some("explicit-token"));
        let env = app.try_client_token(port, None);
        assert!(flag("nouchg"));
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("access control list can't be removed") && !refused.contains("secret-token"), "{refused}");
        assert_eq!(explicit.unwrap().unwrap().token, "explicit-token");
        assert_eq!(env.unwrap().unwrap().token, ENV_TOKEN);
        assert!(has_access_list(&locked).unwrap());

        // A file that holds no token is left as it is.
        assert!(read_token_file(&empty, TEST).unwrap().is_none());
        assert!(has_access_list(&empty).unwrap());
        assert!(read_token_file(&dir.path().join("missing"), TEST).unwrap().is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn writing_the_current_port_removes_the_access_control_list_of_its_folder() {
        use craft_owner_only::has_access_list;
        static CONTROL_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        const FILE_APP: App = App { env: |name| (name == "CONTROL_DIR").then(|| CONTROL_DIR.get().unwrap().clone().into_os_string()), ..TEST };
        let dir = craft_testkit::temp::TempDir::new("control-current-port-list").unwrap();
        craft_testkit::temp::share_new_entries(dir.path()).unwrap();
        assert!(has_access_list(dir.path()).unwrap());
        CONTROL_DIR.set(dir.path().to_owned()).unwrap();

        let port = TEST.default_port;
        assert_eq!(FILE_APP.write_current_port(port).unwrap(), dir.path().join("current.port"));
        assert_eq!(FILE_APP.read_current_port(), Some(port));
        assert!(!has_access_list(dir.path()).unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_token_file_and_its_new_folder_get_no_access_control_list() {
        use craft_owner_only::has_access_list;
        let root = craft_testkit::temp::TempDir::new("control-token-list").unwrap();
        craft_testkit::temp::share_new_entries(root.path()).unwrap();
        let new = root.path().join("app/control");
        let path = new.join("7878.token");
        TEST.write_token_file(&path, "0123456789abcdef0123456789abcdef").unwrap();
        assert_eq!(read_token(&path).as_deref(), Some("0123456789abcdef0123456789abcdef"));
        assert!(!has_access_list(&path).unwrap() && !has_access_list(&new).unwrap());
        // Only the folder for the tokens is private.
        assert!(has_access_list(&root.path().join("app")).unwrap());

        let file = root.path().join("file");
        std::fs::write(&file, b"theirs").unwrap();
        assert_eq!(create_token_dir(&file).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&file).unwrap(), b"theirs");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_existing_token_folder_loses_an_access_control_list_that_allows_something() {
        use craft_owner_only::has_access_list;
        let root = craft_testkit::temp::TempDir::new("control-folder-list").unwrap();
        let run = |program: &str, args: &[&str], path: &Path| {
            assert!(std::process::Command::new(program).args(args).arg(path).status().unwrap().success(), "{program} {args:?}");
        };
        let [plain, linked, refusing, locked] = ["plain", "linked", "refusing", "locked"].map(|name| root.path().join(name));
        for dir in [&plain, &linked, &refusing, &locked] {
            std::fs::create_dir(dir).unwrap();
            let entry = if dir == &refusing { "everyone deny delete" } else { "everyone allow search,add_file,delete_child,file_inherit" };
            run("/bin/chmod", &["+a", entry], dir);
        }
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&linked, &link).unwrap();
        for dir in [&plain, &link, &refusing] {
            let path = dir.join("7878.token");
            TEST.write_token_file(&path, "0123456789abcdef0123456789abcdef").unwrap();
            assert_eq!(read_token(&path).as_deref(), Some("0123456789abcdef0123456789abcdef"));
            assert!(!has_access_list(&path).unwrap() && !has_access_list(&pid_path(&path)).unwrap(), "{}", dir.display());
        }
        assert!(!has_access_list(&plain).unwrap() && !has_access_list(&linked).unwrap());
        assert!(has_access_list(&refusing).unwrap(), "a list that only refuses stays");
        // `everyone deny delete` would keep the folder from being removed after the test.
        run("/bin/chmod", &["-N"], &refusing);

        run("/usr/bin/chflags", &["uchg"], &locked);
        let refused = remove_dir_access_list(&locked);
        let mut create_called = false;
        let written = write_token_file_with(&locked.join("7878.token"), "secret-token", false, |_, _| {
            create_called = true;
            Ok(())
        });
        run("/usr/bin/chflags", &["nouchg"], &locked);
        assert!(written.is_err());
        assert!(!create_called);
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("access control list can't be removed") && refused.contains("locked"), "{refused}");
        assert!(has_access_list(&locked).unwrap());
    }

    /// The token file is the user's alone, and a client reads it back.
    #[cfg(unix)]
    #[test]
    fn the_token_file_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("craft-control-auth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("control/7878.token");
        std::fs::create_dir_all(dir.join("control")).unwrap();
        std::fs::write(&path, "stale").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        TEST.write_token_file(&path, "0123456789abcdef0123456789abcdef").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "0123456789abcdef0123456789abcdef");
        let writer = read_token_file(&path, TEST).unwrap().unwrap().file.unwrap().writer;
        assert_eq!(writer.map(|(pid, _)| pid), Some(std::process::id()));
        drop(TokenFile(path.clone(), "0123456789abcdef0123456789abcdef".into()));
        assert!(!path.exists() && !pid_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #8794: under Flatpak two windows can listen on the same port number (each has its own
    /// loopback) and write the same files. The one closing first leaves the other's token, process
    /// and discovery files; the last one takes them all away, `current.pid` too.
    #[test]
    fn a_closing_launch_leaves_another_launchs_files() {
        let dir = std::env::temp_dir().join(format!("craft-control-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (file, current) = (dir.join("27878.token"), dir.join("current.port"));
        let (first, second) = ("a".repeat(64), "b".repeat(64));
        // The first window, then the second on the same port, each writing both files.
        for token in [&first, &second] {
            TEST.write_token_file(&file, token).unwrap();
            TEST.write_token_file(&current, "27878").unwrap();
        }
        // The first closes: the second's files stay.
        remove_token_file(&file, &first);
        remove_discovery(&current, &file, 27878, &first);
        assert_eq!(read_token(&file).as_deref(), Some(second.as_str()));
        assert!(pid_path(&file).exists() && current.exists() && pid_path(&current).exists());
        // Another port named in the discovery file is another app's too.
        remove_discovery(&current, &file, 27879, &second);
        assert!(current.exists());
        // The second closes: nothing of either is left.
        remove_token_file(&file, &format!(" {second}\n"));
        remove_discovery(&current, &file, 27878, &second);
        assert!(!file.exists() && !pid_path(&file).exists() && !current.exists() && !pid_path(&current).exists());
        // With no token file left (removed by hand, or never written), the discovery file of the
        // port still goes; a missing file is no error.
        TEST.write_token_file(&current, "27878").unwrap();
        remove_token_file(&file, &second);
        remove_discovery(&current, &file, 27878, &second);
        assert!(!current.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
