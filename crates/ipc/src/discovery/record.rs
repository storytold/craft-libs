//! Instance records. A live process holds `<app>-<pid>.lock`. `scan` deletes
//! the record, the socket, and the lock when `try_lock` acquires that file.
//! Only the holder of the lock deletes files of an instance.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::auth::{self, is_lower_hex};
use crate::error::LinkError;
use crate::wire::PROTOCOL_MAX;

use super::RuntimeDir;

/// Where clients connect. Serialized with an internal `kind` tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Endpoint {
    Unix { path: String },
    Pipe { name: String },
    Tcp { port: u16 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Protocol {
    pub link: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands_schema: Option<String>,
    #[serde(default, flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocInfo {
    pub doc_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, flatten)]
    pub extra: Map<String, Value>,
}

/// One running app. Unknown JSON fields are kept in `extra`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct InstanceRecord {
    pub v: u32,
    pub app: String,
    pub app_version: String,
    pub pid: u32,
    pub instance: String,
    pub endpoint: Endpoint,
    pub token: String,
    pub started: u64,
    pub protocol: Protocol,
    pub docs: Vec<DocInfo>,
    #[serde(default, flatten)]
    pub extra: Map<String, Value>,
}

impl std::fmt::Debug for InstanceRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstanceRecord")
            .field("v", &self.v)
            .field("app", &self.app)
            .field("app_version", &self.app_version)
            .field("pid", &self.pid)
            .field("instance", &self.instance)
            .field("endpoint", &self.endpoint)
            .field("token", &"redacted")
            .field("started", &self.started)
            .field("protocol", &self.protocol)
            .field("docs", &self.docs)
            .finish_non_exhaustive()
    }
}

impl InstanceRecord {
    pub fn new(app: &str, app_version: &str, pid: u32, endpoint: Endpoint) -> Result<Self, LinkError> {
        let record = Self {
            v: 1,
            app: app.to_string(),
            app_version: app_version.to_string(),
            pid,
            instance: auth::random_uuid()?,
            endpoint,
            token: auth::generate_token()?,
            started: unix_now()?,
            protocol: Protocol { link: PROTOCOL_MAX, commands_schema: None, extra: Map::new() },
            docs: Vec::new(),
            extra: Map::new(),
        };
        record.validate()?;
        Ok(record)
    }

    pub fn validate(&self) -> Result<(), LinkError> {
        if self.v != 1 {
            return Err(LinkError::Invalid(format!("record v is {}, want 1", self.v)));
        }
        if !valid_app_name(&self.app) {
            return Err(LinkError::Invalid(format!("app {:?} does not match the record pattern", self.app)));
        }
        if self.app_version.is_empty() {
            return Err(LinkError::Invalid("app_version is empty".into()));
        }
        if self.pid < 1 {
            return Err(LinkError::Invalid("pid must be >= 1".into()));
        }
        if !valid_uuid(&self.instance) {
            return Err(LinkError::Invalid("instance is not a uuid".into()));
        }
        if self.token.len() != 64 || !is_lower_hex(&self.token) {
            return Err(LinkError::Invalid("token must be 64 lowercase hex characters".into()));
        }
        if self.protocol.link < 1 {
            return Err(LinkError::Invalid("protocol.link must be >= 1".into()));
        }
        if let Some(schema) = &self.protocol.commands_schema {
            let Some(hex) = schema.strip_prefix("sha256:") else {
                return Err(LinkError::Invalid("commands_schema must start with sha256:".into()));
            };
            if hex.len() != 64 || !is_lower_hex(hex) {
                return Err(LinkError::Invalid("commands_schema digest is not 64 lowercase hex characters".into()));
            }
        }
        match &self.endpoint {
            Endpoint::Unix { path } => {
                if path.len() > 100 || path.is_empty() || path.contains('\0') || !Path::new(path).is_absolute() {
                    return Err(LinkError::Invalid("unix endpoint path must be absolute and at most 100 bytes".into()));
                }
            }
            Endpoint::Pipe { name } => {
                if !name.starts_with("craft-") || name.contains('/') || name.contains('\\') {
                    return Err(LinkError::Invalid("pipe name must start with craft-".into()));
                }
            }
            Endpoint::Tcp { port } => {
                if *port < 1 {
                    return Err(LinkError::Invalid("tcp port must be >= 1".into()));
                }
            }
        }
        for doc in &self.docs {
            if doc.doc_id.is_empty() || doc.title.is_empty() {
                return Err(LinkError::Invalid("doc_id and title are required".into()));
            }
        }
        self.check_caps()?;
        self.check_tcp_port()?;
        Ok(())
    }

    /// Roles and optional verbs from the optional `caps` field (stored in
    /// `extra`, so the struct shape and old struct literals stay valid).
    /// Empty when the field is absent or malformed. [`Self::validate`] rejects
    /// a malformed field.
    pub fn caps(&self) -> Vec<String> {
        self.extra
            .get("caps")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    }

    /// Add `cap` to `caps` when it is not there yet.
    pub fn add_cap(&mut self, cap: &str) -> Result<(), LinkError> {
        if !valid_cap(cap) {
            return Err(LinkError::Invalid(format!("cap {cap:?} must match [a-z][a-z0-9._-]{{0,63}}")));
        }
        let mut caps = self.caps();
        if !caps.iter().any(|c| c == cap) {
            caps.push(cap.to_string());
        }
        self.extra.insert("caps".to_string(), Value::from(caps));
        Ok(())
    }

    /// Loopback TCP control port, when the app opened one (`--control <port>`). Stored in
    /// `extra`. The record also contains the token that the TCP listener requires. It is written with mode
    /// `0600` on Unix and with an access list of the user and SYSTEM only on Windows.
    pub fn tcp_port(&self) -> Option<u16> {
        self.extra.get("tcp_port").and_then(Value::as_u64).and_then(|port| u16::try_from(port).ok()).filter(|port| *port >= 1)
    }

    /// Publish the TCP control port in the record.
    pub fn set_tcp_port(&mut self, port: u16) {
        self.extra.insert("tcp_port".to_string(), Value::from(port));
    }

    fn check_tcp_port(&self) -> Result<(), LinkError> {
        match self.extra.get("tcp_port") {
            None => Ok(()),
            Some(value) if value.as_u64().is_some_and(|port| (1..=65535).contains(&port)) => Ok(()),
            Some(_) => Err(LinkError::Invalid("tcp_port must be an integer from 1 to 65535".into())),
        }
    }

    fn check_caps(&self) -> Result<(), LinkError> {
        let Some(value) = self.extra.get("caps") else {
            return Ok(());
        };
        let Some(list) = value.as_array() else {
            return Err(LinkError::Invalid("caps must be an array of strings".into()));
        };
        let mut seen = BTreeSet::new();
        for item in list {
            let Some(cap) = item.as_str().filter(|c| valid_cap(c)) else {
                return Err(LinkError::Invalid("each cap must match [a-z][a-z0-9._-]{0,63}".into()));
            };
            if !seen.insert(cap) {
                return Err(LinkError::Invalid(format!("cap {cap:?} is listed twice")));
            }
        }
        Ok(())
    }
}

fn valid_cap(cap: &str) -> bool {
    let bytes = cap.as_bytes();
    (1..=64).contains(&bytes.len())
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

/// Holds the lock file for this process. Drop releases the lock and leaves the
/// files in place. [`Discovery::remove`] deletes them. [`Discovery::scan`]
/// deletes them when the holder is gone.
pub struct Discovery {
    dir: PathBuf,
    stem: String,
    record: InstanceRecord,
    lock: File,
}

impl std::fmt::Debug for Discovery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Discovery").field("stem", &self.stem).field("record", &self.record).finish_non_exhaustive()
    }
}

impl Discovery {
    /// Write the record and hold `<app>-<pid>.lock` until drop.
    ///
    /// A scan can hold the lock for a moment, so a lock that is held is tried
    /// again a few times. Then it belongs to a live process, and this returns
    /// [`LinkError::Busy`]. A record of more than 4 MiB of JSON is
    /// [`LinkError::Invalid`], since a scan would not list it.
    ///
    /// A scan deletes a socket whose lock nobody holds, so a socket bound before
    /// this call can be deleted. [`crate::server::Server`] takes the lock before it binds.
    pub fn publish(dir: &RuntimeDir, record: InstanceRecord) -> Result<Self, LinkError> {
        record.validate()?;
        Self::claim(dir, &record.app, record.pid)?.publish(record)
    }

    /// Take the lock of the instance, which makes its files safe from a scan.
    pub(crate) fn claim(dir: &RuntimeDir, app: &str, pid: u32) -> Result<InstanceLock, LinkError> {
        if !valid_app_name(app) {
            return Err(LinkError::Invalid(format!("app {app:?} does not match the record pattern")));
        }
        let stem = format!("{app}-{pid}");
        let lock = take_lock(dir.path(), &stem, TAKE_PAUSE, || {})?;
        Ok(InstanceLock { dir: dir.path().to_path_buf(), stem, lock })
    }

    pub fn record(&self) -> &InstanceRecord {
        &self.record
    }

    /// Delete this process's record, socket, and lock.
    pub fn remove(self) -> Result<(), LinkError> {
        reap_dead(&self.dir, &self.stem, &self.lock)
    }

    /// Live records in `dir`. A lock that `try_lock` acquires belongs to a dead
    /// process: this deletes its record, socket, and lock.
    ///
    /// On macOS a live record loses its access control list if its mode has no group or other
    /// permission bits. A record whose list stays is listed too.
    pub fn scan(dir: &RuntimeDir) -> Result<Vec<InstanceRecord>, LinkError> {
        let mut stems = BTreeSet::new();
        let entries = std::fs::read_dir(dir.path())?;
        for entry in entries {
            let entry = entry?;
            let Some(name) = entry.file_name().into_string().ok() else { continue };
            if let Some(stem) = stem_from_entry(&name) {
                stems.insert(stem);
            }
        }
        let mut live = Vec::new();
        for stem in stems {
            if let Some(record) = settle(dir.path(), &stem, || {})? {
                live.push(record);
            }
        }
        Ok(live)
    }
}

/// The held lock of an instance that has not published its record yet. After a
/// drop, the next [`Discovery::scan`] deletes what is left.
pub(crate) struct InstanceLock {
    dir: PathBuf,
    stem: String,
    lock: File,
}

impl InstanceLock {
    /// Write the record of the instance this lock was taken for.
    pub(crate) fn publish(self, record: InstanceRecord) -> Result<Discovery, LinkError> {
        record.validate()?;
        let Self { dir, stem, lock } = self;
        if stem != format!("{}-{}", record.app, record.pid) {
            return Err(LinkError::Invalid(format!("the record is not the one of {stem}")));
        }
        let bytes = serde_json::to_vec(&record)?;
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return Err(LinkError::Invalid(format!("the record is larger than {MAX_RECORD_BYTES} bytes")));
        }
        let keep = unix_path(&record);
        clear_payload(&dir, &stem, keep.as_deref())?;
        write_atomic(&dir, &stem, &bytes)?;
        Ok(Discovery { dir, stem, record, lock })
    }
}

/// Largest record file. A publish refuses a larger record, and a scan does not list one.
const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;

/// How often [`take_lock`] tries, and the pause after a try that found the lock held or, on Windows, was refused.
const TAKE_TRIES: u32 = 20;
const TAKE_PAUSE: Duration = Duration::from_millis(10);

/// How often [`settle`] opens a lock file, and `without_access_list` a record again, that is replaced meanwhile. The
/// next scan does the rest.
const SETTLE_TRIES: u32 = 3;

fn lock_options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // On Windows these options only open an existing lock file, and `discovery::create_file` makes a new one.
        // file/private-mode: allow(on macOS `make_lock_private` removes the access control list under the lock)
        opts.mode(0o600);
    }
    opts
}

/// Open the lock file at `path`. On Windows a new file gets an access list of the user and SYSTEM only.
/// If a scan removes an existing file before it can be opened, retry creation with that access list.
/// A link or another non-file at the name is an error of kind [`ErrorKind::InvalidInput`].
fn open_lock(path: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    {
        open_lock_with(path, || {})
    }
    #[cfg(not(windows))]
    {
        craft_atomic::open_lock_file_with(&mut lock_options(), path)
    }
}

/// [`open_lock`] on Windows, where `occupied` runs after each create that found a file at the name.
#[cfg(windows)]
fn open_lock_with(path: &Path, mut occupied: impl FnMut()) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    let mut options = lock_options();
    // FILE_FLAG_OPEN_REPARSE_POINT also covers a link placed after the metadata check.
    options.custom_flags(0x0020_0000);
    for _ in 0..SETTLE_TRIES {
        match super::create_file(path) {
            Err(_) if std::fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file()) => {
                return Err(std::io::Error::new(ErrorKind::InvalidInput, "a link or something other than a file has the lock file's name"));
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => occupied(),
            created => return created,
        }
        match craft_atomic::open_existing_lock_file(&mut options, path) {
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            opened => return opened,
        }
    }
    Err(ErrorKind::NotFound.into())
}

/// Take the lock of a starting instance. A scan can take the lock of a file this has only created, and deletes
/// the file then, so the lock counts only while the name still leads to the locked file. `opened` runs after each open,
/// and `pause` follows a try that found the lock held. On Windows a lock file that others can use, which an earlier
/// version or an ended instance left, is deleted under its lock and created again.
fn take_lock(dir: &Path, stem: &str, pause: Duration, opened: impl FnMut()) -> Result<File, LinkError> {
    take_lock_with(dir, stem, pause, open_lock, opened)
}

/// [`take_lock`], with `open` opening the lock file.
///
/// On Windows the name of a deleted file can stay until every handle to the file is closed, and opening or creating it
/// is refused until then. A scan can have such a handle, so a refused open there is tried again after `pause`.
fn take_lock_with(
    dir: &Path,
    stem: &str,
    pause: Duration,
    mut open: impl FnMut(&Path) -> std::io::Result<File>,
    mut opened: impl FnMut(),
) -> Result<File, LinkError> {
    let lock_path = dir.join(format!("{stem}.lock"));
    for tries_left in (0..TAKE_TRIES).rev() {
        let lock = match open(&lock_path) {
            Err(err) if cfg!(windows) && err.kind() == ErrorKind::PermissionDenied && tries_left > 0 => {
                std::thread::sleep(pause);
                continue;
            }
            found => found?,
        };
        opened();
        match lock.try_lock() {
            Ok(()) if craft_atomic::is_named_by(&lock_path, &lock) => {
                #[cfg(windows)]
                if super::why_open_to_others(&lock)?.is_some() {
                    std::fs::remove_file(&lock_path)?;
                    continue;
                }
                #[cfg(unix)]
                make_lock_private(&lock, &lock_path)?;
                return Ok(lock);
            }
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => std::thread::sleep(pause),
            Err(TryLockError::Error(err)) => return Err(err.into()),
        }
    }
    Err(LinkError::Busy(format!("{stem} is already live")))
}

pub fn valid_app_name(app: &str) -> bool {
    crate::ids::valid_app_id(app)
}

fn valid_uuid(text: &str) -> bool {
    crate::ids::valid_uuid(text)
}

fn unix_now() -> Result<u64, LinkError> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH).map_err(LinkError::io)?.as_secs())
}

fn stem_from_entry(name: &str) -> Option<String> {
    if let Some(stem) = name.strip_suffix(".json").or_else(|| name.strip_suffix(".lock")).or_else(|| name.strip_suffix(".sock")) {
        return accept_stem(stem);
    }
    let rest = name.strip_prefix('.')?.strip_suffix(".tmp")?;
    let (stem, hex) = rest.rsplit_once('.')?;
    if hex.len() < 2 || !is_lower_hex(hex) {
        return None;
    }
    accept_stem(stem)
}

fn accept_stem(stem: &str) -> Option<String> {
    let (app, pid) = stem.rsplit_once('-')?;
    let pid: u32 = pid.parse().ok()?;
    if pid < 1 || !valid_app_name(app) {
        return None;
    }
    Some(stem.to_string())
}

/// The record of a live instance, or the removal of what a dead one left.
///
/// Only the holder of the instance's lock deletes its files. When there is no lock file, an instance may be starting,
/// so the lock is made and taken here first. `opened` runs after each look for the lock file.
fn settle(dir: &Path, stem: &str, mut opened: impl FnMut()) -> Result<Option<InstanceRecord>, LinkError> {
    let lock_path = dir.join(format!("{stem}.lock"));
    for _ in 0..SETTLE_TRIES {
        let found = craft_atomic::open_existing_lock_file(OpenOptions::new().read(true).write(true), &lock_path);
        opened();
        #[cfg(target_os = "macos")]
        let mut created = false;
        let lock = match found {
            Ok(lock) => lock,
            Err(err) if err.kind() != ErrorKind::NotFound && lock_path.is_file() && !is_deleted(&lock_path) => return Err(err.into()),
            Err(_) if !has_payload(dir, stem)? => return Ok(None),
            Err(_) => match open_lock(&lock_path) {
                Ok(lock) => {
                    #[cfg(target_os = "macos")]
                    {
                        created = true;
                    }
                    lock
                }
                // Something that is no lock file has the name. No instance can take its lock while that is there, and
                // nothing here removes it.
                Err(err) if err.kind() == ErrorKind::InvalidInput => {
                    clear_payload(dir, stem, None)?;
                    return Ok(None);
                }
                // Without the lock the files stay, and the next scan tries again.
                Err(_) => return Ok(None),
            },
        };
        match lock.try_lock() {
            Err(TryLockError::WouldBlock) => return read_live(&dir.join(format!("{stem}.json"))),
            Err(TryLockError::Error(err)) => return Err(err.into()),
            Ok(()) if craft_atomic::is_named_by(&lock_path, &lock) => {
                // The file stays when `reap_dead` fails. One with another name appeared before `open_lock` and is not this
                // scan's.
                #[cfg(target_os = "macos")]
                if created && craft_atomic::is_only_name(&lock_path, &lock) {
                    make_lock_private(&lock, &lock_path)?;
                }
                reap_dead(dir, stem, &lock)?;
                return Ok(None);
            }
            // Another scan deleted the file after it was opened here, and an instance may hold a new one.
            Ok(()) => {}
        }
    }
    Ok(None)
}

/// Whether the instance left a record, a socket or a temp file.
fn has_payload(dir: &Path, stem: &str) -> Result<bool, LinkError> {
    Ok(dir.join(format!("{stem}.json")).exists() || dir.join(format!("{stem}.sock")).exists() || !tmps(dir, stem)?.is_empty())
}

/// The record at `json_path`, or `None` when no valid record is there. The instance may not have
/// published yet, or the holder of the lock is another scan, which has deleted the record.
/// A record that an earlier version wrote on Windows with the directory's access list is still listed.
/// On macOS an owner-only record loses its access control list if it can be removed.
fn read_live(json_path: &Path) -> Result<Option<InstanceRecord>, LinkError> {
    let found = open_record(json_path)?;
    #[cfg(target_os = "macos")]
    let found = without_access_list(json_path, found)?;
    Ok(found.map(|(_, record)| record))
}

/// Removes the access control list of the record that [`open_record`] `found` at `json_path` if its mode lets only
/// its owner use it. When the file was replaced or removed since, what is at the path now is read and used instead, a
/// limited number of times. A list that can't be removed stays: an error would hide the other instances from the scan.
#[cfg(target_os = "macos")]
fn without_access_list(json_path: &Path, found: Option<(File, InstanceRecord)>) -> Result<Option<(File, InstanceRecord)>, LinkError> {
    without_access_list_with(json_path, found, |file| craft_owner_only::remove_access_list_if_private(json_path, file))
}

/// [`without_access_list`] with `remove` for each record it opens, the last one included.
#[cfg(target_os = "macos")]
fn without_access_list_with(
    json_path: &Path,
    mut found: Option<(File, InstanceRecord)>,
    mut remove: impl FnMut(&File) -> std::io::Result<()>,
) -> Result<Option<(File, InstanceRecord)>, LinkError> {
    for opens_left in (0..=SETTLE_TRIES).rev() {
        let Some((file, _)) = &found else { return Ok(None) };
        if remove(file).is_ok() || opens_left == 0 || craft_atomic::is_named_by(json_path, file) {
            break;
        }
        found = open_record(json_path)?;
    }
    Ok(found)
}

/// The valid record at `json_path` and its open file, or `None` when none is there.
fn open_record(json_path: &Path) -> Result<Option<(File, InstanceRecord)>, LinkError> {
    let (file, bytes) = match crate::fsopen::open_and_read_regular(json_path, MAX_RECORD_BYTES) {
        Ok(read) => read,
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::InvalidInput | ErrorKind::FileTooLarge) => return Ok(None),
        // A socket on Unix and a directory on Windows fail at the open, before the type check.
        Err(_) if !json_path.is_file() || is_deleted(json_path) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let record: InstanceRecord = match serde_json::from_slice(&bytes) {
        Ok(record) => record,
        Err(_) => return Ok(None),
    };
    if record.validate().is_err() {
        return Ok(None);
    }
    Ok(Some((file, record)))
}

/// Delete the instance's files. The caller holds `lock`, and the file goes before the lock is released.
fn reap_dead(dir: &Path, stem: &str, lock: &File) -> Result<(), LinkError> {
    clear_payload(dir, stem, None)?;
    remove(&dir.join(format!("{stem}.lock")))?;
    lock.unlock()?;
    Ok(())
}

/// Deletes the file at `path`. One that is deleted already is no error.
fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() == ErrorKind::NotFound || is_deleted(path) => Ok(()),
        removed => removed,
    }
}

/// Whether the file at `path` is deleted, asked after it could not be used. On Windows the name of a deleted file can
/// stay until every handle to the file is closed. It is still listed then, but nothing can open or delete it, and it also
/// refuses the question for its attributes. A file that only its access list closes answers that question here, since the
/// user may list the directory. The last handle can be closed just before the question: then nothing is at the name.
fn is_deleted(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS: a link or a directory is opened itself.
        let asked = OpenOptions::new().access_mode(0).custom_flags(0x0020_0000 | 0x0200_0000).open(path);
        asked.is_err_and(|err| matches!(err.kind(), ErrorKind::PermissionDenied | ErrorKind::NotFound))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

fn unix_path(record: &InstanceRecord) -> Option<PathBuf> {
    match &record.endpoint {
        Endpoint::Unix { path } => Some(PathBuf::from(path)),
        Endpoint::Pipe { .. } | Endpoint::Tcp { .. } => None,
    }
}

/// Remove the json file, temp files, and socket files. `keep` is the socket the
/// caller just bound and is about to publish. Deleting that name would unlist
/// a live listener. The caller holds the instance's lock.
fn clear_payload(dir: &Path, stem: &str, keep: Option<&Path>) -> Result<(), LinkError> {
    let json_path = dir.join(format!("{stem}.json"));
    if let Ok(bytes) = crate::fsopen::read_regular(&json_path, MAX_RECORD_BYTES)
        && let Ok(record) = serde_json::from_slice::<InstanceRecord>(&bytes)
        && let Some(old) = unix_path(&record)
        && keep.is_none_or(|path| path != old.as_path())
    {
        remove_socket_inside(dir, &old);
    }
    let conventional = dir.join(format!("{stem}.sock"));
    if keep.is_none_or(|path| path != conventional.as_path()) {
        remove_socket_inside(dir, &conventional);
    }
    remove(&json_path)?;
    for tmp in tmps(dir, stem)? {
        remove(&tmp)?;
    }
    Ok(())
}

/// The temp files of stopped writes of the instance's record.
fn tmps(dir: &Path, stem: &str) -> Result<Vec<PathBuf>, LinkError> {
    let prefix = format!(".{stem}.");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok() else { continue };
        if name.starts_with(&prefix) && name.ends_with(".tmp") {
            found.push(entry.path());
        }
    }
    Ok(found)
}

#[cfg(unix)]
fn remove_socket_inside(runtime: &Path, candidate: &Path) {
    use std::os::unix::fs::FileTypeExt;
    let Ok(meta) = std::fs::symlink_metadata(candidate) else { return };
    if !meta.file_type().is_socket() {
        return;
    }
    let Some(parent) = candidate.parent() else { return };
    let Ok(parent_real) = std::fs::canonicalize(parent) else { return };
    let Ok(runtime_real) = std::fs::canonicalize(runtime) else { return };
    if parent_real == runtime_real {
        let _ = std::fs::remove_file(candidate);
    }
}

/// Only Unix endpoints leave socket files behind. A named pipe has no file to remove.
#[cfg(not(unix))]
fn remove_socket_inside(runtime: &Path, candidate: &Path) {
    let _ = (runtime, candidate);
}

/// Sets the open lock file to mode 0600 and refuses a different result. A lock file with another name (a hard link)
/// is refused first, so the mode of a file that name leads to stays as it is. On macOS it also removes the access
/// control list that the file got from its folder.
#[cfg(unix)]
fn make_lock_private(lock: &File, path: &Path) -> Result<(), LinkError> {
    use std::os::unix::fs::PermissionsExt;
    let refused = |reason: String| LinkError::Refused { path: path.display().to_string(), reason };
    if !craft_atomic::is_only_name(path, lock) {
        return Err(refused("the lock file was moved or has more than one name".into()));
    }
    lock.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    let got = lock.metadata()?.permissions().mode() & 0o777;
    if got != 0o600 {
        return Err(refused(format!("mode is {got:o}, want 600")));
    }
    #[cfg(target_os = "macos")]
    craft_owner_only::remove_access_list_of(lock)?;
    Ok(())
}

/// `.<app>-<pid>.<random>.tmp`, for this user only since it holds the token, then rename onto `<app>-<pid>.json`.
fn write_atomic(dir: &Path, stem: &str, bytes: &[u8]) -> Result<(), LinkError> {
    let mut rand = [0u8; 8];
    getrandom::getrandom(&mut rand).map_err(LinkError::io)?;
    let tmp = dir.join(format!(".{stem}.{}.tmp", auth::encode_hex(&rand)));
    let final_path = dir.join(format!("{stem}.json"));
    let mut file = super::create_file(&tmp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = written.and_then(|()| std::fs::rename(&tmp, &final_path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> (PathBuf, RuntimeDir) {
        let mut bytes = [0u8; 4];
        getrandom::getrandom(&mut bytes).unwrap();
        let path = std::env::temp_dir().join(format!("cl-{label}-{}", auth::encode_hex(&bytes)));
        let _ = std::fs::remove_dir_all(&path);
        let dir = RuntimeDir::at(&path).unwrap();
        (path, dir)
    }

    #[test]
    fn schema_accepts_a_record_and_rejects_a_bad_token() {
        let (_path, dir) = scratch("schema");
        let endpoint = dir.unix_endpoint("effectcraft", 4242).unwrap();
        let record = InstanceRecord::new("effectcraft", "0.8.3", 4242, endpoint).unwrap();
        let mut value = serde_json::to_value(&record).unwrap();
        value["note"] = Value::String("kept".into());
        let restored: InstanceRecord = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(restored.extra.get("note").and_then(Value::as_str), Some("kept"));
        let schema_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("schemas/instance-record.schema.json");
        let schema: Value = serde_json::from_slice(&std::fs::read(&schema_path).unwrap()).unwrap();
        let validator = jsonschema::options().should_validate_formats(true).build(&schema).unwrap();
        let errors: Vec<_> = validator.iter_errors(&value).map(|err| err.to_string()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        value["token"] = Value::String("nope".into());
        assert!(!validator.is_valid(&value));
        let _ = std::fs::remove_dir_all(dir.path());
    }

    #[test]
    fn scan_keeps_a_held_record_and_drops_it_after_unlock() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("scan");
        let endpoint = dir.unix_endpoint("effectcraft", 4242).unwrap();
        let record = InstanceRecord::new("effectcraft", "0.8.3", 4242, endpoint).unwrap();
        let decoy = dir.socket_file("effectcraft", 4242);
        std::fs::write(&decoy, b"not a socket").unwrap();
        let held = Discovery::publish(&dir, record.clone()).unwrap();
        let live = Discovery::scan(&dir).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].instance, record.instance);
        assert_eq!(live[0].token, record.token);
        drop(held);
        assert!(Discovery::scan(&dir).unwrap().is_empty());
        assert!(!dir.record_file("effectcraft", 4242).exists());
        assert!(!dir.lock_file("effectcraft", 4242).exists());
        assert!(decoy.exists(), "scan must not delete a regular file");
        let _ = std::fs::remove_dir_all(&path);
    }

    #[cfg(unix)]
    #[test]
    fn scan_unlinks_a_dead_socket() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        use interprocess::local_socket::prelude::*;
        use interprocess::local_socket::{GenericFilePath, ListenerOptions};

        let (path, dir) = scratch("sock");
        let endpoint = dir.unix_endpoint("filmcraft", 5151).unwrap();
        let sock = match &endpoint {
            Endpoint::Unix { path } => path.clone(),
            Endpoint::Pipe { .. } | Endpoint::Tcp { .. } => panic!("unix endpoint"),
        };
        let name = Path::new(&sock).to_fs_name::<GenericFilePath>().unwrap();
        let listener = ListenerOptions::new().name(name).reclaim_name(false).create_sync().unwrap();
        crate::discovery::enforce_mode(Path::new(&sock), 0o600).unwrap();
        let record = InstanceRecord::new("filmcraft", "0.9.1", 5151, endpoint).unwrap();
        let held = Discovery::publish(&dir, record).unwrap();
        assert!(Path::new(&sock).exists(), "publish must leave the bound socket in place");
        drop(held);
        assert!(Path::new(&sock).exists(), "dropping the lock must not unlink the socket");
        assert!(Discovery::scan(&dir).unwrap().is_empty());
        assert!(!Path::new(&sock).exists(), "scan removes the socket once the lock is free");
        drop(listener);
        let _ = std::fs::remove_dir_all(&path);
    }

    /// An earlier version can have left a runtime directory that gives its files a list.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_instance_has_no_access_control_list_on_its_files() {
        use craft_owner_only::has_access_list;
        use craft_testkit::temp::share_new_entries;
        use interprocess::local_socket::prelude::*;
        use interprocess::local_socket::{GenericFilePath, ListenerOptions};

        let (path, dir) = scratch("acl");
        {
            let _no_lock = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            share_new_entries(&path).unwrap();
        }
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let new = RuntimeDir::at(path.join("new")).unwrap();
        assert!(!has_access_list(new.path()).unwrap());

        let sock = dir.socket_file("filmcraft", 5152);
        let name = sock.as_path().to_fs_name::<GenericFilePath>().unwrap();
        let listener = ListenerOptions::new().name(name).reclaim_name(false).create_sync().unwrap();
        assert!(has_access_list(&sock).unwrap());
        crate::discovery::enforce_mode(&sock, 0o600).unwrap();
        let record = InstanceRecord::new("filmcraft", "0.9.1", 5152, dir.unix_endpoint("filmcraft", 5152).unwrap()).unwrap();
        let held = Discovery::publish(&dir, record).unwrap();
        for file in [&sock, &dir.lock_file("filmcraft", 5152), &path.join("filmcraft-5152.json")] {
            assert!(!has_access_list(file).unwrap(), "{}", file.display());
        }

        // Only a mode for the owner alone removes a list.
        let shared = path.join("shared");
        std::fs::write(&shared, b"").unwrap();
        crate::discovery::enforce_mode(&shared, 0o644).unwrap();
        assert!(has_access_list(&shared).unwrap());

        // A directory at the record path stops cleanup and leaves the scan's lock file in place.
        std::fs::create_dir(dir.record_file("filmcraft", 5153)).unwrap();
        assert!(Discovery::scan(&dir).is_err());
        assert!(!has_access_list(&dir.lock_file("filmcraft", 5153)).unwrap());

        drop((held, listener));
        let _ = std::fs::remove_dir_all(&path);
    }

    /// An instance of an earlier version can have written its record with the list of its directory.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_live_record_loses_its_access_control_list() {
        use craft_owner_only::has_access_list;
        let run = |program: &str, args: &[&str], file: &Path| {
            let _no_lock = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            assert!(std::process::Command::new(program).args(args).arg(file).status().unwrap().success());
        };
        let share = |file: &Path| {
            run("/bin/chmod", &["+a", "everyone allow read"], file);
            assert!(has_access_list(file).unwrap());
        };
        let publish = |dir: &RuntimeDir| {
            let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
            let record = InstanceRecord::new("filmcraft", "0.9.1", 5154, dir.unix_endpoint("filmcraft", 5154).unwrap()).unwrap();
            Discovery::publish(dir, record).unwrap()
        };
        let (path, dir) = scratch("acl-live");
        let held = publish(&dir);
        let json = dir.record_file("filmcraft", 5154);

        share(&json);
        let live = Discovery::scan(&dir).unwrap();
        assert_eq!(live.iter().map(|record| &record.token).collect::<Vec<_>>(), [&held.record().token]);
        assert!(!has_access_list(&json).unwrap());

        share(&json);
        run("/usr/bin/chflags", &["uchg"], &json);
        let locked = Discovery::scan(&dir);
        run("/usr/bin/chflags", &["nouchg"], &json);
        assert_eq!(locked.unwrap().len(), 1, "a record that keeps its list is listed");
        assert!(has_access_list(&json).unwrap());

        // A record that replaces the opened one is read instead, and one that is gone is no record.
        let old = open_record(&json).unwrap();
        let newer = InstanceRecord::new("filmcraft", "0.9.2", 5154, held.record().endpoint.clone()).unwrap();
        write_atomic(dir.path(), "filmcraft-5154", &serde_json::to_vec(&newer).unwrap()).unwrap();
        share(&json);
        let (_, found) = without_access_list(&json, old).unwrap().unwrap();
        assert_eq!(found.token, newer.token);
        assert!(!has_access_list(&json).unwrap());
        let old = open_record(&json).unwrap();
        std::fs::remove_file(&json).unwrap();
        assert!(without_access_list(&json, old).unwrap().is_none());

        // A record that is replaced at every try: the one that is returned had its try too.
        let replace = || write_atomic(dir.path(), "filmcraft-5154", &serde_json::to_vec(&newer).unwrap()).unwrap();
        let file_number = |file: &File| std::os::unix::fs::MetadataExt::ino(&file.metadata().unwrap());
        replace();
        let mut tried = Vec::new();
        let (last, _) = without_access_list_with(&json, open_record(&json).unwrap(), |file| {
            tried.push(file_number(file));
            replace();
            Err(ErrorKind::PermissionDenied.into())
        })
        .unwrap()
        .unwrap();
        assert_eq!(tried.len(), SETTLE_TRIES as usize + 1);
        assert_eq!(tried.last(), Some(&file_number(&last)));

        let invalid = InstanceRecord { v: 0, ..newer };
        for bytes in [b"{".to_vec(), serde_json::to_vec(&invalid).unwrap()] {
            write_atomic(dir.path(), "filmcraft-5154", &bytes).unwrap();
            share(&json);
            assert!(Discovery::scan(&dir).unwrap().is_empty());
            assert!(has_access_list(&json).unwrap());
        }

        drop(held);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[cfg(unix)]
    #[test]
    fn publish_keeps_the_mode_of_a_file_linked_in_place_of_the_lock() {
        use std::os::unix::fs::PermissionsExt;
        let (path, dir) = scratch("lock-link");
        let (other, lock) = (path.join("other.txt"), path.join("effectcraft-4343.lock"));
        std::fs::write(&other, b"kept").unwrap();
        std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o640)).unwrap();
        let refused_and_kept = || {
            let endpoint = dir.unix_endpoint("effectcraft", 4343).unwrap();
            let record = InstanceRecord::new("effectcraft", "0.8.3", 4343, endpoint).unwrap();
            assert!(Discovery::publish(&dir, record).is_err());
            assert_eq!(std::fs::metadata(&other).unwrap().permissions().mode() & 0o777, 0o640);
        };
        std::os::unix::fs::symlink(&other, &lock).unwrap();
        refused_and_kept();
        std::fs::remove_file(&lock).unwrap();
        std::fs::hard_link(&other, &lock).unwrap();
        refused_and_kept();
        let _ = std::fs::remove_dir_all(&path);
    }

    #[cfg(unix)]
    #[test]
    fn scan_goes_on_past_a_named_pipe_or_a_broken_link_in_place_of_a_lock() {
        // Forking `mkfifo` while another test holds a discovery lock would hand the child a copy of the lock fd.
        let _spawning = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("lock-pipe");
        let made = std::process::Command::new("mkfifo").arg(path.join("effectcraft-4344.lock")).status().is_ok_and(|s| s.success());
        assert!(made, "mkfifo failed");
        // A link to itself cannot be opened.
        let link = path.join("effectcraft-4345.lock");
        std::os::unix::fs::symlink(&link, &link).unwrap();
        let records = [path.join("effectcraft-4344.json"), path.join("effectcraft-4345.json")];
        for json in &records {
            std::fs::write(json, b"{}").unwrap();
        }
        // The scan runs in a thread, so that an open that waits fails the test instead of holding up the run.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(Discovery::scan(&dir).map(|live| live.len()));
        });
        let live = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the scan waited for the named pipe");
        assert_eq!(live.unwrap(), 0);
        assert!(records.iter().all(|json| !json.exists()), "nobody holds the locks, so the records are removed");
        let _ = std::fs::remove_dir_all(&path);
    }

    fn tcp_record(pid: u32) -> InstanceRecord {
        InstanceRecord::new("effectcraft", "0.8.3", pid, Endpoint::Tcp { port: 4242 }).unwrap()
    }

    // The pipe offers a record that names a socket in the folder. A scan or a publish that read it would remove the socket.
    #[cfg(unix)]
    #[test]
    fn a_named_pipe_in_place_of_a_record_is_removed_unread() {
        let (path, dir) = scratch("record-pipe");
        let socket = path.join("kept.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let mut offered = tcp_record(4353);
        offered.endpoint = Endpoint::Unix { path: socket.to_str().unwrap().to_string() };
        let offered = serde_json::to_vec(&offered).unwrap();

        let json = dir.record_file("effectcraft", 4353);
        let live = crate::fsopen::with_offered_pipe(&json, &offered, || Discovery::scan(&dir));
        assert!(live.unwrap().is_empty());
        assert!(!json.exists(), "nobody holds the lock, so the scan removes the pipe");
        assert!(socket.exists(), "the scan read the pipe");

        let record = tcp_record(4353);
        let held = crate::fsopen::with_offered_pipe(&json, &offered, || Discovery::publish(&dir, record.clone())).unwrap();
        assert!(socket.exists(), "the publish read the pipe");
        assert_eq!(serde_json::from_slice::<InstanceRecord>(&std::fs::read(&json).unwrap()).unwrap(), record);
        drop((held, listener));
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn a_live_record_is_listed_up_to_the_size_limit() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("record-size");
        let record = tcp_record(4354);
        let held = Discovery::publish(&dir, record.clone()).unwrap();
        // Spaces after the JSON value leave the record valid.
        let mut bytes = serde_json::to_vec(&record).unwrap();
        bytes.resize(usize::try_from(MAX_RECORD_BYTES).unwrap(), b' ');
        std::fs::write(dir.record_file("effectcraft", 4354), &bytes).unwrap();
        assert_eq!(Discovery::scan(&dir).unwrap(), [record]);
        bytes.push(b' ');
        std::fs::write(dir.record_file("effectcraft", 4354), &bytes).unwrap();
        assert!(Discovery::scan(&dir).unwrap().is_empty());
        drop(held);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn a_directory_in_place_of_a_live_record_is_not_listed() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("record-dir");
        let held = Discovery::publish(&dir, tcp_record(4355)).unwrap();
        let json = dir.record_file("effectcraft", 4355);
        std::fs::remove_file(&json).unwrap();
        std::fs::create_dir(&json).unwrap();
        assert!(Discovery::scan(&dir).unwrap().is_empty());
        drop(held);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn a_record_over_the_size_limit_is_not_published() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("record-large");
        let mut record = tcp_record(4356);
        record.app_version = "1".repeat(usize::try_from(MAX_RECORD_BYTES).unwrap());
        let err = Discovery::publish(&dir, record).unwrap_err();
        assert!(matches!(err, LinkError::Invalid(_)), "{err:?}");
        assert!(!dir.record_file("effectcraft", 4356).exists());
        let _ = std::fs::remove_dir_all(&path);
    }

    // The scan finds no lock file, and the instance publishes before the scan deletes the earlier record.
    #[test]
    fn a_scan_keeps_an_instance_that_publishes_after_no_lock_was_found() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("late-lock");
        std::fs::write(dir.record_file("effectcraft", 4346), b"{}").unwrap();
        let record = tcp_record(4346);
        let mut held = None;
        let live = settle(dir.path(), "effectcraft-4346", || {
            if held.is_none() {
                held = Some(Discovery::publish(&dir, record.clone()).unwrap());
            }
        });
        assert!(dir.record_file("effectcraft", 4346).exists(), "the scan deleted the record of a live instance");
        assert_eq!(live.unwrap().map(|found| found.instance), Some(record.instance));
        drop(held);
        let _ = std::fs::remove_dir_all(&path);
    }

    // The scan opens a dead instance's lock file, which another scan deletes, and a new instance publishes.
    #[test]
    fn a_scan_keeps_an_instance_whose_lock_file_replaced_the_opened_one() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("new-lock");
        drop(Discovery::publish(&dir, tcp_record(4347)).unwrap());
        let record = tcp_record(4347);
        let mut held = None;
        let live = settle(dir.path(), "effectcraft-4347", || {
            if held.is_none() {
                assert!(Discovery::scan(&dir).unwrap().is_empty());
                held = Some(Discovery::publish(&dir, record.clone()).unwrap());
            }
        });
        assert!(dir.record_file("effectcraft", 4347).exists(), "the scan deleted the record of a live instance");
        assert_eq!(live.unwrap().map(|found| found.instance), Some(record.instance));
        drop(held);
        let _ = std::fs::remove_dir_all(&path);
    }

    // The name of a deleted file stays while another program has the file open, and nothing can open or delete it.
    #[cfg(windows)]
    #[test]
    fn a_scan_goes_on_past_deleted_files_whose_names_are_still_there() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("deleted-names");
        let live = Discovery::publish(&dir, tcp_record(4365)).unwrap();
        // A lock file, with and without a record beside it.
        std::fs::write(dir.record_file("effectcraft", 4361), b"{}").unwrap();
        // The record of an instance that holds its lock, and the record and the temp file of one that is gone.
        let ending = Discovery::publish(&dir, tcp_record(4363)).unwrap();
        std::fs::remove_file(dir.record_file("effectcraft", 4363)).unwrap();
        let deleted = [
            dir.lock_file("effectcraft", 4361),
            dir.lock_file("effectcraft", 4362),
            dir.record_file("effectcraft", 4363),
            dir.record_file("effectcraft", 4364),
            path.join(".effectcraft-4364.00ff.tmp"),
        ];
        let listed = deleted.each_ref().map(|name| {
            let _held = open_deleted_file(name);
            Discovery::scan(&dir).map(|found| found.iter().map(|record| record.pid).collect::<Vec<_>>())
        });
        assert_eq!(listed.to_vec(), vec![Ok(vec![4365]); 5]);
        assert_eq!(Discovery::scan(&dir).unwrap(), [live.record().clone()]);
        assert!(!dir.record_file("effectcraft", 4361).exists(), "a later scan removes the record");
        drop((live, ending));
        std::fs::remove_dir_all(&path).unwrap();
    }

    // A file that exists and can't be opened is still an error, so it is not taken for a deleted one.
    #[cfg(windows)]
    #[test]
    fn a_scan_reports_a_lock_file_that_it_may_not_open() {
        let _spawning = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("refused-lock");
        let lock = dir.lock_file("effectcraft", 4366);
        std::fs::write(&lock, b"").unwrap();
        let user = craft_platform::owner_only::current_user_sid().unwrap();
        let icacls = |change: [&str; 2]| {
            let done = std::process::Command::new("icacls").arg(&lock).args(change).output().unwrap();
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        };
        icacls(["/deny", &format!("*{user}:(WD)")]);
        assert!(!is_deleted(&lock));
        assert!(matches!(Discovery::scan(&dir), Err(LinkError::Io(_))));
        icacls(["/remove:d", &format!("*{user}")]);
        assert!(Discovery::scan(&dir).unwrap().is_empty());
        assert!(!lock.exists());
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn a_scan_removes_a_record_without_a_lock_file() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("no-lock");
        std::fs::write(dir.record_file("effectcraft", 4348), b"{}").unwrap();
        let tmp = path.join(".effectcraft-4349.00ff.tmp");
        std::fs::write(&tmp, b"{}").unwrap();
        assert!(Discovery::scan(&dir).unwrap().is_empty());
        assert!(!dir.record_file("effectcraft", 4348).exists() && !tmp.exists());
        for pid in [4348, 4349] {
            assert!(!dir.lock_file("effectcraft", pid).exists(), "the scan leaves no lock file of its own");
        }
        let _ = std::fs::remove_dir_all(&path);
    }

    #[cfg(windows)]
    #[test]
    fn a_scan_removes_an_orphaned_record_and_keeps_a_directory_at_the_lock_name() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("lock-dir");
        let json = dir.record_file("effectcraft", 4348);
        let lock = dir.lock_file("effectcraft", 4348);
        std::fs::write(&json, b"{}").unwrap();
        std::fs::create_dir(&lock).unwrap();
        assert!(Discovery::scan(&dir).unwrap().is_empty());
        assert!(!json.exists());
        assert!(lock.is_dir());
        std::fs::remove_dir_all(&path).unwrap();
    }

    // A scan takes the lock of a file that a starting instance has only created, and deletes the file.
    #[test]
    fn a_starting_instance_holds_the_lock_file_at_the_name() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("unlinked");
        let mut opens = 0;
        let lock = take_lock(dir.path(), "effectcraft-4350", Duration::ZERO, || {
            opens += 1;
            if opens == 1 {
                assert!(Discovery::scan(&dir).unwrap().is_empty());
            }
        })
        .unwrap();
        assert!(craft_atomic::is_named_by(&dir.lock_file("effectcraft", 4350), &lock), "the held file was deleted");
        assert_eq!(opens, 2);
        drop(lock);
        let _ = std::fs::remove_dir_all(&path);
    }

    // A scan holds the lock for a moment while an instance starts.
    #[test]
    fn a_starting_instance_tries_a_held_lock_again() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("held");
        let scanner = craft_atomic::open_lock_file(&dir.lock_file("effectcraft", 4351)).unwrap();
        scanner.try_lock().unwrap();
        let mut opens = 0;
        let lock = take_lock(dir.path(), "effectcraft-4351", Duration::ZERO, || {
            opens += 1;
            if opens == 2 {
                scanner.unlock().unwrap();
            }
        });
        assert!(lock.is_ok(), "{:?}", lock.err());
        drop(lock);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn only_windows_tries_a_refused_lock_file_again_and_the_last_error_is_returned() {
        let (path, dir) = scratch("refused");
        let mut opens = 0;
        let refused = take_lock_with(
            dir.path(),
            "effectcraft-4359",
            Duration::ZERO,
            |_| {
                opens += 1;
                Err(std::io::Error::new(ErrorKind::PermissionDenied, format!("refusal {opens}")))
            },
            || panic!("nothing was opened"),
        );
        let tries = if cfg!(windows) { TAKE_TRIES } else { 1 };
        assert_eq!(opens, tries);
        assert!(matches!(&refused, Err(LinkError::Io(text)) if *text == format!("refusal {tries}")), "{refused:?}");
        std::fs::remove_dir_all(&path).unwrap();
    }

    /// A handle to a new file at `path` that is deleted already, whose name stays until the handle is closed.
    /// `remove_file` would free the name at once on a volume with POSIX deletion.
    #[cfg(windows)]
    fn open_deleted_file(path: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        // GENERIC_WRITE and DELETE, and FILE_FLAG_DELETE_ON_CLOSE.
        let deleting = OpenOptions::new().write(true).create_new(true).access_mode(0x4001_0000).custom_flags(0x0400_0000).open(path).unwrap();
        let held = File::open(path).unwrap();
        drop(deleting);
        held
    }

    // A scan that has the deleted lock file open keeps its name from being created again for a moment.
    #[cfg(windows)]
    #[test]
    fn a_replaced_lock_file_whose_name_is_still_refused_is_created_again() {
        let (path, dir) = scratch("pending-lock");
        crate::discovery::create_shared_dir(&path);
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let lock_path = dir.lock_file("effectcraft", 4360);
        std::fs::write(&lock_path, b"").unwrap();
        assert!(crate::discovery::open_to_others(&lock_path).is_some());
        let mut opens = 0;
        let mut refusals = Vec::new();
        let lock = take_lock_with(
            dir.path(),
            "effectcraft-4360",
            Duration::ZERO,
            |name| {
                opens += 1;
                let scanner = (opens == 2).then(|| open_deleted_file(name));
                let opened = open_lock(name);
                drop(scanner);
                refusals.extend(opened.as_ref().err().map(std::io::Error::kind));
                opened
            },
            || {},
        )
        .unwrap();
        assert_eq!(opens, 3);
        assert_eq!(refusals, [ErrorKind::PermissionDenied]);
        assert!(craft_atomic::is_named_by(&lock_path, &lock));
        assert_eq!(crate::discovery::open_to_others(&lock_path), None);
        drop(lock);
        std::fs::remove_dir_all(&path).unwrap();
    }

    // The server takes the lock, binds, and publishes; a scan in between leaves the socket.
    #[cfg(unix)]
    #[test]
    fn a_scan_keeps_the_socket_of_an_instance_that_has_not_published_yet() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("bound");
        let claim = Discovery::claim(&dir, "effectcraft", 4352).unwrap();
        let sock = dir.socket_file("effectcraft", 4352);
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        assert!(Discovery::scan(&dir).unwrap().is_empty());
        assert!(sock.exists(), "the scan deleted the socket of a starting instance");
        let record = InstanceRecord::new("effectcraft", "0.8.3", 4352, dir.unix_endpoint("effectcraft", 4352).unwrap()).unwrap();
        let held = claim.publish(record).unwrap();
        assert_eq!(Discovery::scan(&dir).unwrap().len(), 1);
        assert!(sock.exists());
        drop((held, listener));
        let _ = std::fs::remove_dir_all(&path);
    }

    #[cfg(windows)]
    #[test]
    fn a_lock_deleted_before_open_is_recreated_with_private_access() {
        let (path, dir) = scratch("deleted-lock");
        crate::discovery::create_shared_dir(&path);
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let lock = dir.lock_file("effectcraft", 4357);
        std::fs::write(&lock, b"").unwrap();
        assert!(crate::discovery::open_to_others(&lock).is_some());
        let mut attempts = 0;
        let file = open_lock_with(&lock, || {
            attempts += 1;
            if attempts == 1 {
                std::fs::remove_file(&lock).unwrap();
            }
        })
        .unwrap();
        assert_eq!(attempts, 1);
        assert_eq!(crate::discovery::open_to_others(&lock), None);
        drop(file);
        std::fs::remove_dir_all(&path).unwrap();
    }

    // A runtime directory from an earlier version can have an access list that lets other accounts read what is in it.
    #[cfg(windows)]
    #[test]
    fn a_record_and_its_lock_in_a_shared_directory_are_the_users_alone() {
        let (path, dir) = scratch("shared-run");
        crate::discovery::create_shared_dir(&path);
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (json, lock) = (dir.record_file("effectcraft", 4357), dir.lock_file("effectcraft", 4357));
        // What an ended instance left is open to others and is replaced.
        for file in [&json, &lock] {
            std::fs::write(file, b"").unwrap();
            assert!(crate::discovery::open_to_others(file).is_some(), "the shared directory hands its access list down");
        }
        let record = tcp_record(4357);
        let held = Discovery::publish(&dir, record.clone()).unwrap();
        for file in [&json, &lock] {
            assert_eq!(crate::discovery::open_to_others(file), None, "{}", file.display());
        }
        assert_eq!(Discovery::scan(&dir).unwrap(), [record]);
        held.remove().unwrap();
        assert!(!json.exists() && !lock.exists());
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn publish_keeps_the_access_list_of_a_file_linked_in_place_of_the_lock() {
        let (path, dir) = scratch("shared-lock-link");
        crate::discovery::create_shared_dir(&path);
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let other = path.join("other.txt");
        std::fs::write(&other, b"kept").unwrap();
        let lock = dir.lock_file("effectcraft", 4358);
        std::fs::hard_link(&other, &lock).unwrap();
        let held = Discovery::publish(&dir, tcp_record(4358)).unwrap();
        assert_eq!(crate::discovery::open_to_others(&lock), None, "the link is replaced by a lock file of the user's own");
        held.remove().unwrap();
        assert!(crate::discovery::open_to_others(&other).is_some(), "the linked file has its access list still");
        assert_eq!(std::fs::read(&other).unwrap(), b"kept");
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn second_publish_of_a_live_stem_is_busy() {
        let _no_fork = crate::SPAWN_GUARD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, dir) = scratch("busy");
        let endpoint = dir.unix_endpoint("effectcraft", 4242).unwrap();
        let first = InstanceRecord::new("effectcraft", "0.8.3", 4242, endpoint.clone()).unwrap();
        let held = Discovery::publish(&dir, first).unwrap();
        let second = InstanceRecord::new("effectcraft", "0.8.3", 4242, endpoint).unwrap();
        let err = Discovery::publish(&dir, second).unwrap_err();
        assert!(matches!(err, LinkError::Busy(_)), "{err}");
        drop(held);
        let _ = std::fs::remove_dir_all(&path);
    }
}
