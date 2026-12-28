//! The files of one account: a record for each job, the locks, and the stages that could not be
//! written yet.
use super::record::{JobId, Privacy, Record, Stage};
use super::records::ACCOUNT_FILE;
use crate::error::{Error, ErrorKind};
use craft_atomic::{AtomicFs, NewFilePermissions, RealFs, RenameRetry, WriteOptions};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File, TryLockError},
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
/// How long one call waits for locks in all, however often it asks for one.
pub(super) const LOCK_WAITS: Duration = LOCK_WAIT.saturating_mul(2);
const LOCK_POLL: Duration = Duration::from_millis(10);
/// How often the records are read until the system gives every one of them, with [`LOCK_POLL`] between.
const READ_TRIES: u32 = 50;
/// How many tries one call makes in all, when the lock is refused between them and the reads start again.
const ALL_TRIES: u32 = 2 * READ_TRIES;
/// A larger file is not read, and a larger record is not written.
const MAX_RECORD: u64 = 256 * 1024;
/// How long the record of a removed row is kept after its last change. One with work left stays longer.
const REMOVED_KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub(super) type FileSystem = Arc<dyn AtomicFs + Send + Sync>;

/// Every handle of this process to the same folder shares one of these.
pub(super) struct Disk {
    dir: PathBuf,
    /// The account's identifier.
    account: String,
    fs: FileSystem,
    memory: Mutex<Memory>,
    /// Held while the permission changes.
    permission: Mutex<()>,
    /// How many of the next reads of a record fail, as while another program has the file.
    #[cfg(test)]
    pub reads_refused: Mutex<u32>,
    /// How long another window has the change lock at each of the next requests for it, the next one first.
    /// No time passes for it. It is free for the requests after the last entry.
    #[cfg(test)]
    pub change_held: Mutex<Vec<Duration>>,
    /// The sum of what the requests waited for [`Self::change_held`].
    #[cfg(test)]
    pub change_waited: Mutex<Duration>,
    /// How many of the next requests for the change lock fail, as while another program has the lock file.
    #[cfg(test)]
    pub change_failed: Mutex<u32>,
    /// How often a call found a lock held and waited for it.
    #[cfg(test)]
    pub waits: std::sync::atomic::AtomicU32,
}

#[derive(Default)]
struct Memory {
    /// Records that are newer than their file, since the write failed. `None` is a record that could not
    /// be deleted, or that was deleted without the lock, so another window can write it back.
    newer: BTreeMap<JobId, Option<Newer>>,
    percent: HashMap<JobId, u8>,
    /// The last change of the permission failed. The file may still have an old one.
    forbidden: bool,
    /// How many calls are taking the permission back.
    taking_back: usize,
}

/// A record that could not be written.
struct Newer {
    record: Record,
    /// What the file had when it was last read for a change. `None` when it had no usable record.
    from: Option<Record>,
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
    /// Why the system did not give one of the unreadable files. What that record says is not known, and
    /// a later try can work. `None` when each of them was read and cannot be used.
    pub not_read: Option<Error>,
    /// The jobs whose file the system did not give.
    pub unread: Vec<JobId>,
}

/// Holds a lock until it is dropped.
pub(super) struct Held(#[allow(dead_code)] File);

/// Somebody else has the lock, or there can be no lock.
pub(super) enum NoLock {
    Held,
    Failed(Error),
}

/// The time that one call can still wait for locks. With none left, a lock that is not free is refused at once.
pub(super) struct LockTime(pub Duration);

impl LockTime {
    pub fn new() -> Self {
        Self(LOCK_WAITS)
    }

    /// The longest wait for the next lock.
    fn next(&self) -> Duration {
        self.0.min(LOCK_WAIT)
    }

    fn spend(&mut self, waited: Duration) {
        self.0 = self.0.saturating_sub(waited);
    }

    fn is_spent(&self) -> bool {
        self.0.is_zero()
    }
}

fn storage(what: &str, error: &io::Error) -> Error {
    Error::new(ErrorKind::Storage, format!("couldn't {what} the records of pictures ({error})"))
}

fn no_such_job() -> Error {
    Error::new(ErrorKind::Gone, "there is no record of this picture")
}

fn change_refused(refused: NoLock) -> Error {
    match refused {
        NoLock::Held => Error::new(ErrorKind::Storage, "another window is changing the records of pictures"),
        NoLock::Failed(error) => error,
    }
}

/// The job whose record has this file name.
fn job_of(name: &str) -> Option<JobId> {
    JobId::parse(name.strip_suffix(".json")?)
}

/// The name of the file that a staging file with this name was written for, as [`craft_atomic::temp_name`]
/// gives it. `None` for every other file, and for one that does not become a file of this module.
fn staged_for(name: &str) -> Option<&str> {
    let (target, writer) = name.strip_prefix('.')?.strip_suffix(".craft_tmp")?.rsplit_once('.')?;
    let (process, count) = writer.split_once('-')?;
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let is_ours = target == ACCOUNT_FILE || job_of(target).is_some();
    (is_ours && is_number(process) && is_number(count)).then_some(target)
}

/// The file system has no way to flush a folder. That is no failure, as in [`craft_atomic`].
fn cannot_flush(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput)
}

impl Disk {
    /// The files in `dir`. Handles to one folder share what is not on disk yet, also when all of
    /// them were dropped in between.
    pub fn open(dir: &Path, account: &str, fs: Option<FileSystem>) -> Arc<Self> {
        static OPEN: Mutex<BTreeMap<PathBuf, Arc<Disk>>> = Mutex::new(BTreeMap::new());
        let dir = settled(dir);
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        let new = || Self {
            dir: dir.clone(),
            account: account.to_owned(),
            fs: fs.unwrap_or_else(|| Arc::new(RealFs)),
            memory: Mutex::default(),
            permission: Mutex::default(),
            #[cfg(test)]
            reads_refused: Mutex::default(),
            #[cfg(test)]
            change_held: Mutex::default(),
            #[cfg(test)]
            change_waited: Mutex::default(),
            #[cfg(test)]
            change_failed: Mutex::default(),
            #[cfg(test)]
            waits: std::sync::atomic::AtomicU32::default(),
        };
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
        create_private_folder(self.fs(), &self.dir)?;
        craft_atomic::open_lock_file(file)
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
        self.forget_deleted(id);
        self.try_lock(&self.lock_file(id))
    }

    /// Whether somebody works on the job now.
    fn is_worked_on(&self, id: &JobId) -> bool {
        self.has_worker(id).unwrap_or(false)
    }

    /// Like [`Self::is_worked_on`], with an error when the system does not say it.
    fn has_worker(&self, id: &JobId) -> io::Result<bool> {
        // The file is not created here, since reading a list changes nothing.
        let file = match craft_atomic::open_existing_lock_file(File::options().read(true), &self.lock_file(id)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Like [`Self::lock_job`], for something the person asked for. It waits a moment, since another
    /// window can hold the lock only to look at the job.
    pub fn lock_job_soon(&self, id: &JobId) -> Result<Held, Error> {
        self.forget_deleted(id);
        if !matches!(self.memory().newer.get(id), Some(Some(_))) && self.has_no_files(id) {
            return Err(no_such_job());
        }
        self.lock_soon(&self.lock_file(id), &mut LockTime::new()).map_err(|refused| match refused {
            NoLock::Held => Error::new(ErrorKind::InvalidRequest, "another window is working on this picture"),
            NoLock::Failed(error) => error,
        })
    }

    /// Waits a moment for another window's change. A call that asks more than once passes the same `time`.
    pub fn lock_change(&self, time: &mut LockTime) -> Result<Held, NoLock> {
        #[cfg(test)]
        {
            let mut left = self.change_failed.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                return Err(NoLock::Failed(Error::new(ErrorKind::Storage, "in use")));
            }
            let mut held = self.change_held.lock().unwrap();
            if !held.is_empty() {
                let (held, longest) = (held.remove(0), time.next());
                time.spend(held.min(longest));
                *self.change_waited.lock().unwrap() += held.min(longest);
                if held > longest {
                    return Err(NoLock::Held);
                }
            }
        }
        self.lock_soon(&self.dir.join(CHANGE_LOCK), time)
    }

    fn lock_soon(&self, file: &Path, time: &mut LockTime) -> Result<Held, NoLock> {
        let (start, longest) = (Instant::now(), time.next());
        let result = loop {
            match self.try_lock(file) {
                Err(NoLock::Held) if start.elapsed() < longest => {
                    #[cfg(test)]
                    self.waits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    std::thread::sleep(LOCK_POLL);
                }
                result => break result,
            }
        };
        time.spend(start.elapsed());
        result
    }

    /// The record in its file. `None` when there is none, and an error when it cannot be read.
    fn read_file(&self, id: &JobId) -> Result<Option<Record>, Error> {
        let file = self.record_file(id);
        #[cfg(test)]
        {
            let mut left = self.reads_refused.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                return Err(Error::new(ErrorKind::Storage, "in use"));
            }
        }
        let bytes = match read_up_to(&file, MAX_RECORD) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            // It holds up the next picture, so the person has to know which file it is.
            Err(error) => return Err(Error::new(ErrorKind::Storage, format!("couldn't read the record {} ({error})", file.display()))),
        };
        let damaged = || Error::new(ErrorKind::Damaged, "the record of this picture cannot be read");
        let ours = |record: &Record| record.id == *id && record.account == self.account;
        bytes.as_deref().and_then(Record::from_json).filter(ours).map(Some).ok_or_else(damaged)
    }

    /// The newest copy of a record.
    fn current(&self, memory: &Memory, id: &JobId) -> Result<Option<Kept>, Error> {
        self.newest(memory, id, self.read_file(id))
    }

    /// The records that count as deleted here and whose files have a job, since another window may have found
    /// the picture. A request that costs credits looks at them too.
    pub fn found_after_deletion(&self) -> Vec<Record> {
        let memory = self.memory();
        let deleted = memory.newer.iter().filter(|(_, newer)| newer.is_none());
        let on_disk = deleted.map(|(id, _)| self.read_file(id)).filter(was_found);
        on_disk.filter_map(|record| record.ok().flatten()).collect()
    }

    /// The newest copy of a record whose file has `on_disk`.
    fn newest(&self, memory: &Memory, id: &JobId, on_disk: Result<Option<Record>, Error>) -> Result<Option<Kept>, Error> {
        Ok(match memory.newer.get(id) {
            Some(None) => None,
            Some(Some(newer)) if self.was_deleted(newer) || newer.was_erased(&on_disk) => None,
            Some(Some(newer)) => Some(Kept { record: newer.with(on_disk.ok().flatten().as_ref()), unsaved: true }),
            None => on_disk?.map(|record| Kept { record, unsaved: false }),
        })
    }

    /// Another window deleted the record this change came from, as for a request that was not sent. Then the
    /// lock file of the job is gone too. Without the record alone, the question about the request stays open.
    /// A copy with a job is kept, since the paid picture may be known only here.
    fn was_deleted(&self, newer: &Newer) -> bool {
        newer.from.is_some() && newer.record.job.is_none() && self.has_no_files(&newer.record.id)
    }

    fn has_no_files(&self, id: &JobId) -> bool {
        let is_gone = |file: PathBuf| matches!(fs::exists(file), Ok(false));
        is_gone(self.record_file(id)) && is_gone(self.lock_file(id))
    }

    /// Forgets a change of a record that another window deleted. A lock on the job creates its lock file
    /// again, and [`Self::was_deleted`] could not tell after that.
    fn forget_deleted(&self, id: &JobId) {
        let mut memory = self.memory();
        if matches!(memory.newer.get(id), Some(Some(newer)) if self.was_deleted(newer)) {
            memory.newer.remove(id);
        }
    }

    pub fn record(&self, id: &JobId) -> Result<Option<Kept>, Error> {
        self.current(&self.memory(), id)
    }

    /// The record of a job that has to be there. Like [`Self::every_record`], it waits a little for a file
    /// that the system does not give now, unless a newer copy is in memory.
    pub fn known(&self, id: &JobId) -> Result<Kept, Error> {
        read_soon(|| self.record(id))?.ok_or_else(no_such_job)
    }

    /// The names of the files in the folder. A folder that is not there is empty.
    fn names(&self) -> Result<Vec<String>, Error> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(storage("list", &error)),
        };
        let mut names = Vec::new();
        for entry in entries {
            names.extend(entry.map_err(|error| storage("list", &error))?.file_name().into_string().ok());
        }
        Ok(names)
    }

    /// The jobs that have a record on the disk or in memory, each one once.
    fn ids(&self, memory: &Memory) -> Result<BTreeSet<JobId>, Error> {
        let mut ids: BTreeSet<JobId> = memory.newer.keys().cloned().collect();
        ids.extend(self.names()?.iter().filter_map(|name| job_of(name)));
        Ok(ids)
    }

    /// Every record, newest first.
    pub fn records(&self) -> Result<Listed, Error> {
        let memory = self.memory();
        let mut listed = Listed { kept: Vec::new(), unreadable: 0, not_read: None, unread: Vec::new() };
        for id in self.ids(&memory)? {
            match self.current(&memory, &id) {
                Ok(kept) => listed.kept.extend(kept),
                Err(error) => {
                    listed.unreadable += 1;
                    if error.kind == ErrorKind::Storage {
                        listed.not_read = Some(error);
                        listed.unread.push(id);
                    }
                }
            }
        }
        newest_first(&mut listed.kept);
        Ok(listed)
    }

    /// Like [`Self::records`], for a decision that needs all of them. Another program can keep a file
    /// from being read for a moment, so it waits a little for such a file, as [`read_again`] does.
    pub fn every_record(&self) -> Result<Listed, Error> {
        read_again(|| self.records())
    }

    /// Writes the first record of a job. When its file or the folder cannot be flushed, the record counts
    /// as not written and is taken away again. A file system that has no way to flush a folder is no
    /// failure, as in [`craft_atomic`]. A power failure there can still take a new record.
    pub fn create(&self, record: &Record) -> Result<(), Error> {
        let file = self.record_file(&record.id);
        let text = text_of(record).map_err(|error| storage("write", &error))?;
        // atomic/unflushed: allow(the job starts only once its record lasts)
        let error = match private().write_new_custom(self.fs(), &file, text.as_bytes()) {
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
        self.memory().newer.insert(record.id.clone(), Some(Newer { record, from: None }));
    }

    /// Reads the record again, changes it and writes it. A change that cannot be written stays in
    /// memory, and [`Self::write_newer`] writes it later. `change` can refuse, and then nothing changes.
    pub fn change(&self, id: &JobId, change: impl FnOnce(&mut Record) -> Result<(), Error>) -> Result<Kept, Error> {
        // While the system does not give the file, this waits a little without the locks, which hold up the
        // other calls and windows.
        let (mut all, mut tries, mut time) = (1, 1, LockTime::new());
        let (lock, mut memory, on_disk) = loop {
            let lock = self.lock_change(&mut time).ok();
            let memory = self.memory();
            let on_disk = self.read_file(id);
            let given = !is_not_given(&on_disk);
            // With no time left, another window can have the lock for just this moment, so the tries go on.
            let refused_at_once = lock.is_none() && time.is_spent();
            let waited_enough = lock.is_some() && tries >= READ_TRIES;
            if (given && !refused_at_once) || waited_enough || all >= ALL_TRIES {
                // A file that was not waited for long enough is not written over. The change then stays in
                // memory, as it does without the lock.
                break (lock.filter(|_| given || waited_enough), memory, on_disk);
            }
            // The window that has the lock may be changing the same file, so the reads start again.
            tries = if lock.is_some() { tries + 1 } else { 1 };
            all += 1;
            drop((lock, memory));
            std::thread::sleep(LOCK_POLL);
        };
        let earlier = memory.newer.get(id).and_then(Option::as_ref);
        let from = match &on_disk {
            Ok(Some(record)) => Some(record.clone()),
            // The paid picture may be known only here, so a later change does not count its record as erased.
            Ok(None) if earlier.is_some_and(|newer| newer.record.job.is_some()) => None,
            // What the file had is still known from the change before this one.
            Ok(None) | Err(_) => earlier.and_then(|newer| newer.from.clone()),
        };
        let before = self.newest(&memory, id, on_disk)?.ok_or_else(no_such_job)?;
        let mut record = before.record.clone();
        change(&mut record)?;
        if record == before.record && !before.unsaved {
            return Ok(before);
        }
        let unsaved = lock.is_none() || self.write(&record).is_err();
        if unsaved {
            memory.newer.insert(id.clone(), Some(Newer { record: record.clone(), from }));
        } else {
            memory.newer.remove(id);
        }
        Ok(Kept { record, unsaved })
    }

    fn write(&self, record: &Record) -> io::Result<()> {
        // atomic/unflushed: allow(a change that may not last stays in memory and is written again)
        private().atomic_write_custom(self.fs(), RenameRetry::platform(), &self.record_file(&record.id), text_of(record)?.as_bytes())
    }

    /// Tries again to write what is only in memory.
    pub fn write_newer(&self) {
        // Another window may have brought a job further, so its file is waited for a little, without the
        // locks. One that is still not given is written all the same: the paid job may be known only here,
        // and that is worth more than what another window may have saved during the wait.

        // `None` until the lock was given once, and stands for all jobs.
        let mut unread: Option<Vec<JobId>> = None;
        let mut time = if self.is_only_deleted() { LockTime(Duration::ZERO) } else { LockTime::new() };
        let mut tries = 1;
        for all in 1..=ALL_TRIES {
            match self.write_newer_of(unread.as_deref(), tries >= READ_TRIES, &mut time) {
                Some(left) if left.is_empty() => return,
                Some(left) => (unread, tries) = (Some(left), tries + 1),
                None if self.is_only_deleted() => return,
                // The window that has the lock may be changing the same file, so the reads start again. This
                // try read nothing.
                None => tries = 1,
            }
            if all < ALL_TRIES {
                std::thread::sleep(LOCK_POLL);
            }
        }
        // What is left stays in memory for the next call: nothing is written without the lock.
    }

    /// Whether all that is in memory are deleted records whose files are gone. They are only looked at again
    /// in case another window writes one back, and no call has to wait for the lock for that.
    fn is_only_deleted(&self) -> bool {
        self.memory().newer.iter().all(|(id, newer)| newer.is_none() && matches!(fs::exists(self.record_file(id)), Ok(false)))
    }

    /// Writes what is only in memory, of all jobs or of `only` these. Returns the jobs whose file the
    /// system does not give now. They are left out, but not when this is the `last` try. `None` when
    /// the lock was refused and nothing was written.
    fn write_newer_of(&self, only: Option<&[JobId]>, last: bool, time: &mut LockTime) -> Option<Vec<JobId>> {
        let mut unread = Vec::new();
        if self.memory().newer.is_empty() {
            return Some(unread);
        }
        let _lock = self.lock_change(time).ok()?;
        self.memory().newer.retain(|id, newer| {
            if only.is_some_and(|only| !only.contains(id)) {
                return true;
            }
            let on_disk = self.read_file(id);
            let given = !is_not_given(&on_disk);
            if !last && !given {
                unread.push(id.clone());
                return true;
            }
            let Some(newer) = newer else {
                if was_found(&on_disk) {
                    return false;
                }
                return !given || !self.delete_file(id);
            };
            if self.was_deleted(newer) || newer.was_erased(&on_disk) {
                return false;
            }
            self.write(&newer.with(on_disk.ok().flatten().as_ref())).is_err()
        });
        Some(unread)
    }

    /// Deletes the record. One that cannot be deleted now counts as deleted in this process, and
    /// [`Self::write_newer`] deletes it later. When the app ends before that, the file asks its question
    /// at the next start.
    pub fn delete(&self, id: &JobId) {
        // A file that stays asks a question in the other windows, so this waits for as long as it can.
        let (mut failed, mut time) = (0, LockTime::new());
        let lock = loop {
            match self.lock_change(&mut time) {
                Err(NoLock::Held) if !time.is_spent() => {}
                // Another program can keep the lock file from being opened for a moment.
                Err(NoLock::Failed(_)) if failed + 1 < READ_TRIES => {
                    failed += 1;
                    std::thread::sleep(LOCK_POLL);
                }
                result => break result,
            }
        };
        if matches!(lock, Err(NoLock::Held)) {
            // The window that has the lock may have read the file for a change, and would write it back.
            let mut memory = self.memory();
            memory.newer.insert(id.clone(), None);
            memory.percent.remove(id);
            return;
        }
        // The file goes also when no try could open the lock file. If that never works, the record would ask its
        // question at every start, and the answer could not be written.
        self.delete_now(id);
        if lock.is_err() {
            // Another window may still have the lock and write the file back. `write_newer` then deletes it again.
            self.memory().newer.insert(id.clone(), None);
        }
    }

    /// Like [`Self::delete`], for a caller that asked for the change lock.
    fn delete_now(&self, id: &JobId) {
        let mut memory = self.memory();
        if self.delete_file(id) {
            memory.newer.remove(id);
        } else {
            memory.newer.insert(id.clone(), None);
        }
        memory.percent.remove(id);
    }

    /// Whether the file is gone.
    fn delete_file(&self, id: &JobId) -> bool {
        let gone = match self.fs.remove(&self.record_file(id)) {
            Ok(()) => {
                // A record that comes back after a power failure asks a question and sends nothing.
                let _ = self.fs.sync_dir(&self.dir);
                true
            }
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        };
        if gone {
            // The lock file means nothing without the record.
            let _ = fs::remove_file(self.lock_file(id));
        }
        gone
    }

    /// Deletes every record that does not have to stay and that nobody works on, and what stopped writes
    /// left. Returns how many jobs still have a record. It waits a little for a file that the system does
    /// not give now.
    pub fn erase(&self) -> Result<usize, Error> {
        // A lock would create the folder.
        if self.names()?.is_empty() && self.memory().newer.is_empty() {
            return Ok(0);
        }
        let lock = self.lock_change(&mut LockTime::new()).map_err(change_refused)?;
        let mut erased = self.erase_now(&lock);
        drop(lock);
        for _ in 1..READ_TRIES {
            if erased.is_ok() {
                break;
            }
            std::thread::sleep(LOCK_POLL);
            // The wait for another window can be long, so it comes only once, above.
            if let Ok(lock) = self.try_lock(&self.dir.join(CHANGE_LOCK)) {
                erased = self.erase_now(&lock);
            }
        }
        erased
    }

    /// Like [`Self::erase`], once, for a caller that holds the change lock.
    fn erase_now(&self, change: &Held) -> Result<usize, Error> {
        let (mut left, mut failed) = self.delete_staging(change)?;
        let mut memory = self.memory();
        for id in self.ids(&memory)? {
            let on_disk = self.read_file(&id);
            if is_not_given(&on_disk) {
                // Another window may have brought the job further.
                failed = on_disk.err();
                continue;
            }
            if was_found(&on_disk) && matches!(memory.newer.get(&id), Some(None)) {
                // From here on it is a record like the others.
                memory.newer.remove(&id);
            }
            let has_to_stay = match self.newest(&memory, &id, on_disk) {
                Ok(kept) => kept.is_some_and(|kept| kept.record.has_to_stay()),
                // It was read and cannot be used, so nobody knows whether its picture is done.
                Err(_) => true,
            };
            if has_to_stay {
                left.insert(id);
                continue;
            }
            // Another call may be asking for the picture of this job, or saving it, and needs the record then.
            // `lock_job` would wait for `memory`, which is held here.
            let _job = match self.try_lock(&self.lock_file(&id)) {
                Ok(lock) => lock,
                Err(NoLock::Held) => {
                    left.insert(id);
                    continue;
                }
                Err(NoLock::Failed(error)) => {
                    failed = Some(error);
                    continue;
                }
            };
            if let Err(error) = self.remove_if_there(&self.record_file(&id)) {
                // The record stays as it is, since its job can go on until the next call.
                failed = Some(storage("delete", &error));
                continue;
            }
            memory.newer.remove(&id);
            memory.percent.remove(&id);
            // The lock file means nothing without the record.
            let _ = fs::remove_file(self.lock_file(&id));
        }
        drop(memory);
        // Also when this try deleted nothing, since an earlier one may have failed only here.
        if let Err(error) = self.fs.sync_dir(&self.dir)
            && !cannot_flush(&error)
        {
            failed = Some(storage("delete", &error));
        }
        failed.map_or(Ok(left.len()), Err)
    }

    /// Deletes what stopped writes left. When another window changes a file now, a later start does it.
    pub fn delete_stopped_writes(&self) {
        // Nothing is locked for an ordinary folder.
        let is_needed = self.names().is_ok_and(|names| names.iter().any(|name| staged_for(name).is_some()));
        if is_needed && let Ok(lock) = self.try_lock(&self.dir.join(CHANGE_LOCK)) {
            let _ = self.delete_staging(&lock);
        }
    }

    /// Deletes the staging files that belong to no write. Returns the jobs that somebody works on, whose
    /// first record may be the one being written, and why a file could not be deleted.
    ///
    /// Each write holds the change lock, which the caller has. Only [`Self::create`] does not, and the lock
    /// of its job is held then.
    fn delete_staging(&self, _change: &Held) -> Result<(BTreeSet<JobId>, Option<Error>), Error> {
        let (mut written, mut failed) = (BTreeSet::new(), None);
        for name in self.names()? {
            let Some(target) = staged_for(&name) else {
                continue;
            };
            if let Some(id) = job_of(target) {
                match self.has_worker(&id) {
                    Ok(false) => {}
                    Ok(true) => {
                        written.insert(id);
                        continue;
                    }
                    // Without this file its write would fail, and the picture could not start.
                    Err(error) => {
                        failed = Some(storage("lock", &error));
                        continue;
                    }
                }
            }
            if let Err(error) = self.remove_if_there(&self.dir.join(&name)) {
                failed = Some(storage("delete", &error));
            }
        }
        Ok((written, failed))
    }

    fn remove_if_there(&self, file: &Path) -> io::Result<()> {
        self.fs.remove(file).or_else(|error| if error.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(error) })
    }

    /// Deletes the records of rows that were removed long ago and have no work left. The pictures stay.
    pub fn delete_old(&self) {
        let is_old = |record: &Record| {
            let changed = fs::metadata(self.record_file(&record.id)).and_then(|file| file.modified());
            record.removed
                && !record.has_work()
                && changed.is_ok_and(|changed| SystemTime::now().duration_since(changed).is_ok_and(|age| age > REMOVED_KEPT))
        };
        let Ok(listed) = self.records() else {
            return;
        };
        let mut time = LockTime::new();
        for old in listed.kept.iter().filter(|kept| !kept.unsaved && is_old(&kept.record)) {
            // Another window may be working on it.
            let Ok(_job) = self.lock_job(&old.record.id) else {
                continue;
            };
            // This can wait for the next start, so nothing is deleted without the lock.
            let Ok(_change) = self.lock_change(&mut time) else {
                return;
            };
            self.delete_now(&old.record.id);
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

    /// Runs `save`, which writes another permission. Nothing is allowed after it failed, until another one
    /// works. With `at_once` nothing is allowed while it runs either.
    pub fn change_permission(&self, at_once: bool, save: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
        // Before the wait for another change, which can take as long as the disk does.
        self.memory().taking_back += usize::from(at_once);
        let _alone = self.permission.lock().unwrap_or_else(PoisonError::into_inner);
        let saved = save();
        let mut memory = self.memory();
        // The file says it from here on, also when another window changes it.
        memory.forbidden = saved.is_err();
        memory.taking_back -= usize::from(at_once);
        saved
    }

    pub fn is_forbidden(&self) -> bool {
        let memory = self.memory();
        memory.forbidden || memory.taking_back > 0
    }

    /// Reads, changes and writes a small file of this folder. `change` gets no bytes when there is no
    /// file or a damaged one.
    pub fn change_file(&self, name: &str, change: impl FnOnce(Option<Vec<u8>>) -> Result<String, Error>) -> Result<(), Error> {
        let _lock = self.lock_change(&mut LockTime::new()).map_err(change_refused)?;
        let text = change(self.small_file(name)?)?;
        let file = self.dir.join(name);
        // atomic/unflushed: allow(a permission that was taken back must outlast a power loss)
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

impl Newer {
    /// Another window erased the file this change came from, and the record can go.
    fn was_erased(&self, on_disk: &Result<Option<Record>, Error>) -> bool {
        matches!(on_disk, Ok(None)) && self.from.is_some() && !self.record.has_to_stay()
    }

    /// This record together with what another window wrote into the file since then.
    fn with(&self, on_disk: Option<&Record>) -> Record {
        let newer = &self.record;
        let Some(on_disk) = on_disk else {
            return newer.clone();
        };
        // A file that is still at the stage this record came from is the older one, also when its stage
        // is a later one: a job that failed can go on. It can also fail again, for another reason.
        let place = |record: &Record| (record.stage, record.failure, record.missing_since);
        let moved = self.from.as_ref().is_none_or(|from| place(from) != place(on_disk));
        let mut record = if moved && on_disk.progress() > newer.progress() { on_disk.clone() } else { newer.clone() };
        record.waiting = newer.waiting && on_disk.waiting;
        record.removed = newer.removed || on_disk.removed;
        if newer.private == Privacy::Private || on_disk.private == Privacy::Private {
            record.private = Privacy::Private;
        }
        record
    }
}

/// Reads the records until the system gives all of their files, up to [`READ_TRIES`] times. A record that
/// the last try did not get is listed as an earlier one read it, and `not_read` is set all the same.
pub(super) fn read_again(mut read: impl FnMut() -> Result<Listed, Error>) -> Result<Listed, Error> {
    let mut earlier = BTreeMap::new();
    for _ in 1..READ_TRIES {
        let listed = read()?;
        if listed.not_read.is_none() {
            return Ok(listed);
        }
        earlier.extend(listed.kept.into_iter().map(|kept| (kept.record.id.clone(), kept)));
        std::thread::sleep(LOCK_POLL);
    }
    let mut listed = read()?;
    listed.kept.extend(listed.unread.iter().filter_map(|id| earlier.remove(id)));
    newest_first(&mut listed.kept);
    Ok(listed)
}

fn newest_first(kept: &mut [Kept]) {
    kept.sort_by(|a, b| (b.record.pressed_at, &b.record.id).cmp(&(a.record.pressed_at, &a.record.id)));
}

/// Reads one record until the system gives its file, up to [`READ_TRIES`] times.
fn read_soon<T>(mut read: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
    for _ in 1..READ_TRIES {
        let result = read();
        if !is_not_given(&result) {
            return result;
        }
        std::thread::sleep(LOCK_POLL);
    }
    read()
}

/// The system did not give the file now. What it says is not known, and a later try can work.
fn is_not_given<T>(read: &Result<T, Error>) -> bool {
    read.as_ref().is_err_and(|error| error.kind == ErrorKind::Storage)
}

/// The file has a request with its picture. A record that was deleted here has none, so another window
/// found the picture meanwhile.
fn was_found(on_disk: &Result<Option<Record>, Error>) -> bool {
    matches!(on_disk, Ok(Some(record)) if record.job.is_some() && !record.removed)
}

/// The text of a record's file. A record that is too large to be read again is an error.
fn text_of(record: &Record) -> io::Result<String> {
    let text = record.to_json();
    let fits = u64::try_from(text.len()).is_ok_and(|len| len <= MAX_RECORD);
    if fits { Ok(text) } else { Err(io::ErrorKind::FileTooLarge.into()) }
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

/// Creates one folder for this person alone. On a Windows volume that keeps no access lists it is an ordinary one.
fn create_one_private_folder(dir: &Path) -> io::Result<()> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        craft_owner_only::create_private_dir_where_kept(dir)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir)
    }
}

/// Creates the folder, and those above it that are not there, for this person alone. Each new one is
/// flushed into the folder that holds it, since a power failure could otherwise take the records too.
fn create_private_folder(disk: &dyn AtomicFs, dir: &Path) -> io::Result<()> {
    // A path that is not absolute ends in an empty one.
    let is_named = |dir: &Path| !dir.as_os_str().is_empty();
    let missing: Vec<&Path> = dir.ancestors().take_while(|dir| is_named(dir) && !dir.is_dir()).collect();
    for dir in missing.into_iter().rev() {
        let created = match create_one_private_folder(dir) {
            Ok(()) => true,
            // Another window was faster.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => false,
            Err(error) => return Err(error),
        };
        let parent = dir.parent().filter(|parent| is_named(parent)).unwrap_or(Path::new("."));
        let Err(error) = disk.sync_dir(parent) else {
            continue;
        };
        if !cannot_flush(&error) {
            if created {
                // The next try creates and flushes it again.
                let _ = fs::remove_dir(dir);
            }
            return Err(error);
        }
    }
    Ok(())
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
