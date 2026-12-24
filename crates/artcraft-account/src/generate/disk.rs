//! The files of one account: a record for each job, the locks, and the stages that could not be
//! written yet.
use super::record::{JobId, Privacy, Record, Stage};
use crate::error::{Error, ErrorKind};
use craft_atomic::{AtomicFs, NewFilePermissions, RealFs, RenameRetry, WriteOptions};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

/// Held by the one window that sends a request for the account.
const SEND_LOCK: &str = "send.lock";
/// Held for the moment in which a file is read, changed and written.
const CHANGE_LOCK: &str = "change.lock";
/// How long to wait for another window to release a lock.
const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(10);
/// More than any record needs.
const MAX_RECORD: u64 = 256 * 1024;
/// How long the record of a removed row is kept after its last change.
const REMOVED_KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub(super) type FileSystem = Arc<dyn AtomicFs + Send + Sync>;

/// Every handle of this process to the same folder shares one of these.
pub(super) struct Disk {
    dir: PathBuf,
    /// The account's identifier.
    account: String,
    fs: FileSystem,
    memory: Mutex<Memory>,
}

#[derive(Default)]
struct Memory {
    /// Records that are newer than their file, since the write failed. `None` is a record that
    /// could not be deleted.
    newer: BTreeMap<JobId, Option<Record>>,
    percent: HashMap<JobId, u8>,
    /// The permission was taken back and the file may still have it.
    forbidden: bool,
}

/// A record and whether it is newer than its file.
#[derive(Clone)]
pub(super) struct Kept {
    pub record: Record,
    pub unsaved: bool,
}

pub(super) struct Listed {
    pub kept: Vec<Kept>,
    pub unreadable: usize,
}

/// Holds a lock until it is dropped.
pub(super) struct Held(#[allow(dead_code)] File);

/// Somebody else has the lock, or there can be no lock.
pub(super) enum NoLock {
    Held,
    Failed(Error),
}

fn storage(what: &str, error: &io::Error) -> Error {
    Error::new(ErrorKind::Storage, format!("couldn't {what} the records of pictures ({error})"))
}

fn no_such_job() -> Error {
    Error::new(ErrorKind::Gone, "there is no record of this picture")
}

impl Disk {
    /// The files in `dir`. Handles to one folder share what is not on disk yet, also when all of
    /// them were dropped in between.
    pub fn open(dir: &Path, account: &str, fs: Option<FileSystem>) -> Arc<Self> {
        static OPEN: Mutex<BTreeMap<PathBuf, Arc<Disk>>> = Mutex::new(BTreeMap::new());
        let dir = settled(dir);
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        let new = || Self { dir: dir.clone(), account: account.to_owned(), fs: fs.unwrap_or_else(|| Arc::new(RealFs)), memory: Mutex::default() };
        Arc::clone(open.entry(dir.clone()).or_insert_with(|| Arc::new(new())))
    }

    pub fn account(&self) -> &str {
        &self.account
    }

    pub fn fs(&self) -> &dyn AtomicFs {
        &*self.fs
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record_file(&self, id: &JobId) -> PathBuf {
        self.dir.join(format!("{}.json", id.as_str()))
    }

    fn lock_file(&self, id: &JobId) -> PathBuf {
        self.dir.join(format!("{}.lock", id.as_str()))
    }

    fn open_lock(&self, file: &Path) -> io::Result<File> {
        create_private_folder(&self.dir)?;
        OpenOptions::new().read(true).write(true).create(true).truncate(false).open(file)
    }

    fn try_lock(&self, file: &Path) -> Result<Held, NoLock> {
        let failed = |error: io::Error| NoLock::Failed(storage("lock", &error));
        let file = self.open_lock(file).map_err(failed)?;
        match file.try_lock() {
            Ok(()) => Ok(Held(file)),
            Err(TryLockError::WouldBlock) => Err(NoLock::Held),
            Err(TryLockError::Error(error)) => Err(failed(error)),
        }
    }

    /// The right to send a request for this account.
    pub fn lock_sending(&self) -> Result<Held, NoLock> {
        self.try_lock(&self.dir.join(SEND_LOCK))
    }

    /// The right to work on one job.
    pub fn lock_job(&self, id: &JobId) -> Result<Held, NoLock> {
        self.try_lock(&self.lock_file(id))
    }

    /// Whether somebody works on the job now.
    fn is_worked_on(&self, id: &JobId) -> bool {
        // The file is not created here, since reading a list changes nothing.
        File::open(self.lock_file(id)).is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
    }

    /// Like [`Self::lock_job`], for something the person asked for. It waits a moment, since another
    /// window can hold the lock only to look at the job.
    pub fn lock_job_soon(&self, id: &JobId) -> Result<Held, Error> {
        self.lock_soon(&self.lock_file(id)).map_err(|refused| match refused {
            NoLock::Held => Error::new(ErrorKind::InvalidRequest, "another window is working on this picture"),
            NoLock::Failed(error) => error,
        })
    }

    /// Waits a moment for another window's change.
    fn lock_change(&self) -> Result<Held, NoLock> {
        self.lock_soon(&self.dir.join(CHANGE_LOCK))
    }

    fn lock_soon(&self, file: &Path) -> Result<Held, NoLock> {
        let start = Instant::now();
        loop {
            match self.try_lock(file) {
                Err(NoLock::Held) if start.elapsed() < LOCK_WAIT => std::thread::sleep(LOCK_POLL),
                result => return result,
            }
        }
    }

    /// The record in its file. `None` when there is none, and an error when it cannot be read.
    fn read_file(&self, id: &JobId) -> Result<Option<Record>, Error> {
        let bytes = match read_up_to(&self.record_file(id), MAX_RECORD) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(storage("read", &error)),
        };
        let damaged = || Error::new(ErrorKind::Damaged, "the record of this picture cannot be read");
        let ours = |record: &Record| record.id == *id && record.account == self.account;
        bytes.as_deref().and_then(Record::from_json).filter(ours).map(Some).ok_or_else(damaged)
    }

    /// The newest copy of a record.
    fn current(&self, memory: &Memory, id: &JobId) -> Result<Option<Kept>, Error> {
        let on_disk = self.read_file(id);
        Ok(match memory.newer.get(id) {
            Some(None) => None,
            Some(Some(newer)) => Some(newest(newer, on_disk.ok().flatten())),
            None => on_disk?.map(|record| Kept { record, unsaved: false }),
        })
    }

    pub fn record(&self, id: &JobId) -> Result<Option<Kept>, Error> {
        self.current(&self.memory(), id)
    }

    /// The record of a job that has to be there.
    pub fn known(&self, id: &JobId) -> Result<Kept, Error> {
        self.record(id)?.ok_or_else(no_such_job)
    }

    /// Every record, newest first.
    pub fn records(&self) -> Result<Listed, Error> {
        let memory = self.memory();
        let mut ids: Vec<JobId> = memory.newer.keys().cloned().collect();
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => Some(entries),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(storage("list", &error)),
        };
        for entry in entries.into_iter().flatten() {
            let name = entry.map_err(|error| storage("list", &error))?.file_name();
            let id = name.to_str().and_then(|name| JobId::parse(name.strip_suffix(".json")?));
            ids.extend(id.filter(|id| !memory.newer.contains_key(id)));
        }
        let mut listed = Listed { kept: Vec::new(), unreadable: 0 };
        for id in ids {
            match self.current(&memory, &id) {
                Ok(kept) => listed.kept.extend(kept),
                Err(_) => listed.unreadable += 1,
            }
        }
        listed.kept.sort_by(|a, b| (b.record.pressed_at, &b.record.id).cmp(&(a.record.pressed_at, &a.record.id)));
        Ok(listed)
    }

    /// Writes the first record of a job. A record that may not last through a power failure counts as
    /// not written, and is taken away again.
    pub fn create(&self, record: &Record) -> Result<(), Error> {
        let file = self.record_file(&record.id);
        let error = match private().write_new_custom(self.fs(), &file, record.to_json().as_bytes()) {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        if error.kind() != io::ErrorKind::AlreadyExists {
            self.delete(&record.id);
        }
        Err(storage("write", &error))
    }

    /// Keeps a record whose file was lost or damaged, to write it again.
    pub fn keep(&self, record: Record) {
        self.memory().newer.insert(record.id.clone(), Some(record));
    }

    /// Reads the record again, changes it and writes it. A change that cannot be written stays in
    /// memory, and [`Self::write_newer`] writes it later. `change` can refuse, and then nothing changes.
    pub fn change(&self, id: &JobId, change: impl FnOnce(&mut Record) -> Result<(), Error>) -> Result<Kept, Error> {
        let lock = self.lock_change();
        let mut memory = self.memory();
        let before = self.current(&memory, id)?.ok_or_else(no_such_job)?;
        let mut record = before.record.clone();
        change(&mut record)?;
        if record == before.record && !before.unsaved {
            return Ok(before);
        }
        let unsaved = lock.is_err() || self.write(&record).is_err();
        if unsaved {
            memory.newer.insert(id.clone(), Some(record.clone()));
        } else {
            memory.newer.remove(id);
        }
        Ok(Kept { record, unsaved })
    }

    fn write(&self, record: &Record) -> io::Result<()> {
        private().atomic_write_custom(self.fs(), RenameRetry::platform(), &self.record_file(&record.id), record.to_json().as_bytes())
    }

    /// Tries again to write what is only in memory.
    pub fn write_newer(&self) {
        if self.memory().newer.is_empty() {
            return;
        }
        let Ok(_lock) = self.lock_change() else {
            return;
        };
        let mut memory = self.memory();
        let written = |id: &JobId, newer: &Option<Record>| match newer {
            Some(record) => self.write(&newest(record, self.read_file(id).ok().flatten()).record).is_ok(),
            None => self.delete_file(id),
        };
        memory.newer.retain(|id, newer| !written(id, newer));
    }

    /// Deletes the record. One that cannot be deleted counts as deleted in this process.
    pub fn delete(&self, id: &JobId) {
        let mut memory = self.memory();
        if self.delete_file(id) {
            memory.newer.remove(id);
        } else {
            memory.newer.insert(id.clone(), None);
        }
        memory.percent.remove(id);
        drop(memory);
        // The lock file means nothing without the record.
        let _ = fs::remove_file(self.lock_file(id));
    }

    /// Whether the file is gone.
    fn delete_file(&self, id: &JobId) -> bool {
        match self.fs.remove(&self.record_file(id)) {
            Ok(()) => {
                // A record that comes back after a power failure asks a question and sends nothing.
                let _ = self.fs.sync_dir(&self.dir);
                true
            }
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        }
    }

    /// Deletes the records of rows that were removed long ago. The pictures stay.
    pub fn delete_old(&self) {
        let is_old = |record: &Record| {
            let changed = fs::metadata(self.record_file(&record.id)).and_then(|file| file.modified());
            record.removed
                && !record.may_be_seen()
                && changed.is_ok_and(|changed| SystemTime::now().duration_since(changed).is_ok_and(|age| age > REMOVED_KEPT))
        };
        let Ok(listed) = self.records() else {
            return;
        };
        for old in listed.kept.iter().filter(|kept| !kept.unsaved && is_old(&kept.record)) {
            // Another window may be working on it.
            if let Ok(_lock) = self.lock_job(&old.record.id) {
                self.delete(&old.record.id);
            }
        }
    }

    pub fn set_percent(&self, id: &JobId, percent: Option<u8>) {
        let mut memory = self.memory();
        match percent {
            Some(percent) => memory.percent.insert(id.clone(), percent),
            None => memory.percent.remove(id),
        };
    }

    /// The job as an app sees it.
    pub fn job(&self, kept: &Kept) -> super::record::Job {
        let on_its_way = kept.record.stage == Stage::Sending && self.is_worked_on(&kept.record.id);
        self.job_when(kept, on_its_way)
    }

    /// Like [`Self::job`], for a caller that knows whether the request is on its way.
    pub fn job_when(&self, kept: &Kept, on_its_way: bool) -> super::record::Job {
        let percent = self.memory().percent.get(&kept.record.id).copied();
        kept.record.to_job(kept.record.state(on_its_way, percent), kept.unsaved)
    }

    pub fn set_forbidden(&self, forbidden: bool) {
        self.memory().forbidden = forbidden;
    }

    pub fn is_forbidden(&self) -> bool {
        self.memory().forbidden
    }

    /// Reads, changes and writes a small file of this folder. `change` gets no bytes when there is no
    /// file or a damaged one.
    pub fn change_file(&self, name: &str, change: impl FnOnce(Option<Vec<u8>>) -> Result<String, Error>) -> Result<(), Error> {
        let _lock = self.lock_change().map_err(|refused| match refused {
            NoLock::Held => Error::new(ErrorKind::Storage, "another window is changing the records of pictures"),
            NoLock::Failed(error) => error,
        })?;
        let text = change(self.small_file(name)?)?;
        let file = self.dir.join(name);
        private().atomic_write_custom(self.fs(), RenameRetry::platform(), &file, text.as_bytes()).map_err(|error| storage("write", &error))
    }

    /// `None` when there is no such file or it is too large to be one of ours.
    pub fn small_file(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        match read_up_to(&self.dir.join(name), MAX_RECORD) {
            Ok(bytes) => Ok(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(storage("read", &error)),
        }
    }
}

/// `newer` could not be written. Another window may have changed the file since then.
fn newest(newer: &Record, on_disk: Option<Record>) -> Kept {
    let unsaved = |record| Kept { record, unsaved: true };
    let Some(on_disk) = on_disk else {
        return unsaved(newer.clone());
    };
    let mut record = if on_disk.progress() > newer.progress() { on_disk.clone() } else { newer.clone() };
    record.waiting = newer.waiting && on_disk.waiting;
    record.removed = newer.removed || on_disk.removed;
    if newer.private == Privacy::Private || on_disk.private == Privacy::Private {
        record.private = Privacy::Private;
    }
    unsaved(record)
}

fn private() -> WriteOptions {
    WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private)
}

/// The whole file, or `None` when it has more than `limit` bytes.
fn read_up_to(file: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    File::open(file)?.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((u64::try_from(bytes.len()).unwrap_or(u64::MAX) <= limit).then_some(bytes))
}

/// Creates the folder for this person alone.
fn create_private_folder(dir: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// One spelling for each folder, whether it is there yet or not.
fn settled(dir: &Path) -> PathBuf {
    let absolute = std::path::absolute(dir).unwrap_or_else(|_| dir.to_owned());
    for parent in absolute.ancestors() {
        if let (Ok(real), Ok(rest)) = (parent.canonicalize(), absolute.strip_prefix(parent)) {
            return real.join(rest);
        }
    }
    absolute
}
