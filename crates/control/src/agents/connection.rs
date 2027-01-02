//! The connection file: where an app's control server listens for agents.

use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

/// The connection file in the app's settings folder, present while the app accepts agents.
pub const CONNECTION_FILE: &str = "agent-connection.json";
/// The token file the app keeps in its settings folder for agent connections.
pub const TOKEN_FILE: &str = "agent-control.token";
/// How long [`probe`] waits for a connection to be accepted.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
/// The version of the [`Connection`] file format.
const CONNECTION_VERSION: u32 = 1;
/// The largest connection file read; anything bigger is not one.
const MAX_CONNECTION_BYTES: u64 = 1 << 20;

/// What an app publishes in [`CONNECTION_FILE`]: `{"version", "pid", "port", "tokenFile", "app"}`.
/// Holds no secret: the token stays in its own owner-only file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    /// The file format's version (1).
    pub version: u32,
    /// The app's process id: only that process removes the file.
    pub pid: u32,
    /// The loopback port of the control server.
    pub port: u16,
    /// The file holding the token.
    pub token_file: PathBuf,
    /// The app's version, for diagnostics.
    pub app: String,
}

impl Connection {
    /// This process's connection on `port`, naming `app` (the app's version string).
    pub fn new(port: u16, token_file: PathBuf, app: impl Into<String>) -> Self {
        Self { version: CONNECTION_VERSION, pid: std::process::id(), port, token_file, app: app.into() }
    }

    /// `127.0.0.1:<port>`.
    pub fn addr(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

fn io_error(path: &Path, e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(format!("{}: {e}", path.display()))
}

/// Publishes `c` in `dir` (made if missing), written atomically so a reader never sees half a
/// file.
pub fn write_connection(dir: &Path, c: &Connection) -> std::io::Result<()> {
    std::fs::create_dir_all(dir).map_err(|e| io_error(dir, e))?;
    let path = dir.join(CONNECTION_FILE);
    let text = serde_json::to_string_pretty(c).map_err(|e| io_error(&path, e))?;
    match craft_atomic::atomic_write(&path, text.as_bytes()) {
        // Readers find the connection, so it is published; it does not have to outlive this process.
        Err(e) if craft_atomic::written_but_not_flushed(&e) => Ok(()),
        written => written.map_err(|e| io_error(&path, e)),
    }
}

/// Publishes `c` in `dir` (created if missing) only if the connection file is absent.
/// Returns `true` when published and `false` when the destination already exists.
/// The file is staged beside the destination and hard-linked into place. On a volume without hard
/// links (exFAT, for example) an empty file is created at the destination with create-new, which
/// never replaces an existing file, and the staged file is then renamed over it. A reader sees no
/// file, an empty one (no connection) or the whole connection, never part of one.
pub fn publish_connection_if_absent(dir: &Path, c: &Connection) -> std::io::Result<bool> {
    publish_if_absent_with(dir, c, |from, to| std::fs::hard_link(from, to))
}

/// [`publish_connection_if_absent`] with `link` in place of [`std::fs::hard_link`].
fn publish_if_absent_with(dir: &Path, c: &Connection, link: impl Fn(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<bool> {
    std::fs::create_dir_all(dir).map_err(|e| io_error(dir, e))?;
    let path = dir.join(CONNECTION_FILE);
    let text = serde_json::to_string_pretty(c).map_err(|e| io_error(&path, e))?;
    let temp = dir.join(craft_atomic::temp_name(CONNECTION_FILE));
    match craft_atomic::write_new(&temp, text.as_bytes()) {
        // The staging file exists, so it is linked and removed below as usual.
        Err(e) if craft_atomic::written_but_not_flushed(&e) => {}
        written => written.map_err(|e| io_error(&temp, e))?,
    }
    let published = match link(&temp, &path) {
        // Any entry at the path, a dangling link included, counts as a published file.
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists && std::fs::symlink_metadata(&path).is_ok() => {
            Err(std::io::ErrorKind::AlreadyExists.into())
        }
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => claim_then_rename(&temp, &path),
        other => other,
    };
    let _ = std::fs::remove_file(&temp);
    match published {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(io_error(&path, e)),
    }
}

/// Creates an empty file at `path` with create-new, then renames `staged` over it. The empty file
/// is removed again when the rename fails and it is still empty.
fn claim_then_rename(staged: &Path, path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    // A window that started meanwhile writes its connection over the empty file; that one is kept.
    if !std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == 0) {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(staged, path).inspect_err(|_| {
        if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == 0) {
            let _ = std::fs::remove_file(path);
        }
    })
}

/// How long an empty connection file counts as one being published ([`claim_then_rename`]).
const PUBLISHING: Duration = Duration::from_secs(5);

/// Whether the connection file at `path` is empty and its modification time is less than
/// [`PUBLISHING`] from `now`.
fn being_published(path: &Path, now: SystemTime) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_file()
            && meta.len() == 0
            && meta.modified().is_ok_and(|m| now.duration_since(m).or_else(|_| m.duration_since(now)).is_ok_and(|gap| gap < PUBLISHING))
    })
}

/// Replaces a connection file in `dir` that does not read as a connection (another version,
/// damaged) with `c`. The file is first renamed aside, so a connection another instance publishes
/// in the meantime is not overwritten: one found aside is put back, and `c` is published only if
/// the destination is still absent. A connection found aside whose port no longer answers (its
/// window closed meanwhile, before or after it is put back) is dropped. An empty file created in the last 5 seconds is another
/// instance publishing without hard links, and is left alone. Returns whether `c` was published.
pub fn replace_unreadable_connection(dir: &Path, c: &Connection) -> std::io::Result<bool> {
    replace_unreadable_at(dir, c, SystemTime::now(), |port| probe(port, PROBE_TIMEOUT))
}

/// [`replace_unreadable_connection`] with `now` as the current time and `alive` in place of
/// [`probe`].
fn replace_unreadable_at(dir: &Path, c: &Connection, now: SystemTime, alive: impl Fn(u16) -> bool) -> std::io::Result<bool> {
    let path = dir.join(CONNECTION_FILE);
    if being_published(&path, now) {
        return Ok(false);
    }
    let aside = dir.join(craft_atomic::temp_name(CONNECTION_FILE));
    match std::fs::rename(&path, &aside) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return publish_connection_if_absent(dir, c),
        Err(e) => return Err(io_error(&path, e)),
    }
    if let Some(found) = read_aside(&aside).filter(|found| alive(found.port)) {
        // Another instance published between the check and the rename: its file goes back, and is
        // kept aside on any error rather than deleted.
        let restored = match std::fs::hard_link(&aside, &path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(_) if std::fs::symlink_metadata(&path).is_ok() => Ok(()),
            Err(_) => std::fs::rename(&aside, &path),
        };
        restored.map_err(|e| io_error(&path, e))?;
        let _ = std::fs::remove_file(&aside);
        // Its window may have closed after the probe and found no file to remove: a restored record
        // whose port no longer answers is taken aside again and removed, and `c` is published in its
        // place. A record another instance published since is put back instead.
        if alive(found.port) {
            return Ok(false);
        }
        match std::fs::rename(&path, &aside) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return publish_connection_if_absent(dir, c),
            Err(e) => return Err(io_error(&path, e)),
        }
        if read_aside(&aside).as_ref() != Some(&found) {
            let restored = match std::fs::hard_link(&aside, &path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                Err(_) if std::fs::symlink_metadata(&path).is_ok() => Ok(()),
                Err(_) => std::fs::rename(&aside, &path),
            };
            restored.map_err(|e| io_error(&path, e))?;
            let _ = std::fs::remove_file(&aside);
            return Ok(false);
        }
        std::fs::remove_file(&aside).map_err(|e| io_error(&aside, e))?;
        return publish_connection_if_absent(dir, c);
    }
    let _ = std::fs::remove_file(&aside);
    publish_connection_if_absent(dir, c)
}

/// The connection in the renamed connection file at `path`, read as [`read_connection`] reads one.
fn read_aside(path: &Path) -> Option<Connection> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONNECTION_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice::<Connection>(&bytes).ok().filter(|c| c.version == CONNECTION_VERSION && c.port != 0)
}

/// The connection published in `dir`, if any. A file of another version, with port 0, or one
/// that does not parse (invalid UTF-8 included) counts as none: the app rewrites it when it next
/// starts listening. Anything but a regular file (a FIFO would block the read) or a file over
/// 1 MiB is an error, and left alone.
pub fn read_connection(dir: &Path) -> std::io::Result<Option<Connection>> {
    let path = dir.join(CONNECTION_FILE);
    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(&path, e)),
    };
    if !meta.is_file() {
        return Err(io_error(&path, "not a regular file"));
    }
    if meta.len() > MAX_CONNECTION_BYTES {
        return Err(io_error(&path, format!("larger than {MAX_CONNECTION_BYTES} bytes")));
    }
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(&path, e)),
    };
    Ok(serde_json::from_slice::<Connection>(&bytes).ok().filter(|c| c.version == CONNECTION_VERSION && c.port != 0))
}

/// Removes the connection file in `dir` if process `pid` wrote it (another instance may have
/// published its own since). Errors are ignored: a stale file only fails [`probe`].
pub fn remove_connection(dir: &Path, pid: u32) {
    if let Ok(Some(c)) = read_connection(dir)
        && c.pid == pid
    {
        let _ = std::fs::remove_file(dir.join(CONNECTION_FILE));
    }
}

/// Removes the connection file in `dir` when nothing listens on its port any more (an app that
/// crashed or quit without removing it), or when it does not read as a connection. A live
/// instance's file is kept, and so is anything but a regular file. Errors are ignored.
pub fn remove_stale_connection(dir: &Path) {
    remove_stale_connection_with(dir, |port| probe(port, PROBE_TIMEOUT));
}

/// [`remove_stale_connection`] with `alive` in place of [`probe`], so tests decide liveness
/// deterministically instead of depending on how a dropped listener's port settles.
fn remove_stale_connection_with(dir: &Path, alive: impl Fn(u16) -> bool) {
    let path = dir.join(CONNECTION_FILE);
    let stale = match read_connection(dir) {
        Ok(Some(c)) => !alive(c.port),
        Ok(None) => path.is_file(),
        Err(_) => false,
    };
    if stale {
        let _ = std::fs::remove_file(path);
    }
}

/// Whether something accepts connections on loopback `port` within `timeout`; port 0 never does.
pub fn probe(port: u16, timeout: Duration) -> bool {
    port != 0 && TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), timeout).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_hard_links(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "hard links are not supported"))
    }

    /// On a volume without hard links the connection is still published when absent, an existing
    /// one is kept, and no temporary file stays behind.
    #[test]
    fn publishing_if_absent_works_without_hard_links() {
        let dir = tempfile::tempdir().unwrap();
        let first = Connection::new(7878, dir.path().join(TOKEN_FILE), "first");
        assert!(publish_if_absent_with(dir.path(), &first, no_hard_links).unwrap());
        assert_eq!(read_connection(dir.path()).unwrap(), Some(first.clone()));
        let other = Connection::new(7979, dir.path().join(TOKEN_FILE), "other");
        assert!(!publish_if_absent_with(dir.path(), &other, no_hard_links).unwrap());
        assert_eq!(read_connection(dir.path()).unwrap(), Some(first));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "temporary files are removed");
    }

    /// An unreadable file is replaced; a connection published in its place before the replacement
    /// is kept; a missing file is published.
    #[test]
    fn replacing_an_unreadable_connection_keeps_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONNECTION_FILE);
        let mine = Connection::new(7878, dir.path().join(TOKEN_FILE), "mine");
        std::fs::write(&path, b"invalid connection").unwrap();
        assert!(replace_unreadable_connection(dir.path(), &mine).unwrap());
        assert_eq!(read_connection(dir.path()).unwrap(), Some(mine.clone()));

        let reserved = craft_testkit::port::ReservedPort::new().unwrap();
        let live = reserved.listen().unwrap();
        let newer = Connection { pid: mine.pid.wrapping_add(1), ..Connection::new(reserved.port(), dir.path().join(TOKEN_FILE), "newer") };
        write_connection(dir.path(), &newer).unwrap();
        assert!(!replace_unreadable_connection(dir.path(), &mine).unwrap());
        assert_eq!(read_connection(dir.path()).unwrap(), Some(newer.clone()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing stays aside");

        // The newer window closed while its file was aside: the stale record is not put back.
        // Liveness is decided by the injected probe here, because a dropped listener's port can
        // keep answering briefly on macOS and that timing is not what this test guards.
        drop(live);
        assert!(replace_unreadable_at(dir.path(), &mine, SystemTime::now(), |_| false).unwrap());
        assert_eq!(read_connection(dir.path()).unwrap(), Some(mine.clone()));

        std::fs::remove_file(&path).unwrap();
        assert!(replace_unreadable_connection(dir.path(), &mine).unwrap());
        assert_eq!(read_connection(dir.path()).unwrap(), Some(mine));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "temporary files are removed");
    }

    /// A new empty connection file is another instance publishing without hard links: it is left
    /// for that instance to fill. An empty file older than that is replaced.
    #[test]
    fn replacing_leaves_a_connection_being_published() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONNECTION_FILE);
        let mine = Connection::new(7878, dir.path().join(TOKEN_FILE), "mine");
        std::fs::File::create(&path).unwrap();
        let created = std::fs::metadata(&path).unwrap().modified().unwrap();
        let never = |_: u16| false;
        assert!(!replace_unreadable_at(dir.path(), &mine, created + PUBLISHING / 2, never).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"", "the empty file is left in place");

        assert!(replace_unreadable_at(dir.path(), &mine, created + PUBLISHING * 2, never).unwrap());
        assert_eq!(read_connection(dir.path()).unwrap(), Some(mine));
    }

    /// Stale removal keeps a live instance's file and removes a dead one's, with liveness
    /// decided by the injected probe rather than a real port's settling behaviour.
    #[test]
    fn removing_a_stale_connection_keeps_a_live_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONNECTION_FILE);
        let live = Connection::new(7878, dir.path().join(TOKEN_FILE), "live");
        write_connection(dir.path(), &live).unwrap();
        remove_stale_connection_with(dir.path(), |_| true);
        assert_eq!(read_connection(dir.path()).unwrap(), Some(live));
        remove_stale_connection_with(dir.path(), |_| false);
        assert!(!path.exists(), "a dead instance's file is removed");
        remove_stale_connection_with(dir.path(), |_| false);
        assert!(!path.exists(), "a missing file stays missing");
    }

    /// A connection found aside whose window closes after it answered, before it is put back, is
    /// not left in place: the restored record is removed and `c` is published.
    #[test]
    fn a_connection_whose_window_closes_during_the_restore_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let mine = Connection::new(7878, dir.path().join(TOKEN_FILE), "mine");
        let closing = Connection { pid: mine.pid.wrapping_add(1), ..Connection::new(7979, dir.path().join(TOKEN_FILE), "closing") };
        write_connection(dir.path(), &closing).unwrap();
        let probes = std::cell::Cell::new(0);
        let answers_once = |_: u16| {
            probes.set(probes.get() + 1);
            probes.get() == 1
        };
        assert!(replace_unreadable_at(dir.path(), &mine, SystemTime::now(), answers_once).unwrap());
        assert_eq!(read_connection(dir.path()).unwrap(), Some(mine));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing stays aside");
    }

    /// Without hard links, a dangling link at the connection path counts as a published file and
    /// is not followed.
    #[cfg(unix)]
    #[test]
    fn publishing_without_hard_links_does_not_follow_a_dangling_link() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere.json");
        std::os::unix::fs::symlink(&target, dir.path().join(CONNECTION_FILE)).unwrap();
        let c = Connection::new(7878, dir.path().join(TOKEN_FILE), "c");
        assert!(!publish_if_absent_with(dir.path(), &c, no_hard_links).unwrap());
        assert!(!target.exists(), "the link target is not created");
    }
}
