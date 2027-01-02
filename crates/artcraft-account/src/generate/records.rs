//! The pictures one account asked for in one app, and what the person allowed.
use super::{
    disk::{Disk, FileSystem, Kept},
    record::{Job, JobId, Record, Stage, hex},
};
use crate::{
    account::Account,
    error::{Error, ErrorKind},
    suite::SuiteStore,
};
use craft_suite_account::TokenStore;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

/// What the person allowed, and the day of the last notice about low credits.
pub(super) const ACCOUNT_FILE: &str = "account.json";
const ACCOUNT_VERSION: u64 = 1;
/// How many digits of an account's key stand in the name of its pictures folder.
const SHORT_KEY: usize = 8;
const LONGEST_NAME: usize = 40;

/// Where pictures and their records are kept. The app chooses both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    /// Gets one folder for each account with its records, for this person alone.
    pub records: PathBuf,
    /// Gets one folder for each account with its pictures, such as `Pictures/ArtCraft`.
    pub pictures: PathBuf,
}

impl Folders {
    /// The records of `app` in the suite folder, and `pictures`. The name has letters, digits and `-`.
    ///
    /// `None` when this process keeps no suite folder. No picture can be made then.
    pub fn in_suite<S: TokenStore>(store: &SuiteStore<S>, app: &str, pictures: PathBuf) -> Option<Self> {
        let valid = !app.is_empty() && app.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let suite = store.dir().filter(|_| valid)?;
        Some(Self { records: suite.join("generated").join(app), pictures })
    }
}

/// Who asked. An app gives [`Self::Automation`] for a script, a recorded action, a plug-in, a control
/// request, an automation client and injected input. A press through a screen reader is the person's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    Person,
    Automation,
}

/// How long the person allows descriptions to be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Permission {
    /// For one press, and never saved.
    Once,
    Until(SystemTime),
    Always,
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct JobList {
    /// Newest first.
    pub jobs: Vec<Job>,
    /// How many records could not be read. They are left as they are.
    pub unreadable: usize,
}

/// The pictures one account asked for in one app, as they are on disk. Nothing here uses the network.
/// Every call uses the disk and can wait for another call or another window, so none belongs on an
/// interface thread.
///
/// Clones and other handles to the same folder in this process share the changes that are not on
/// disk yet.
#[derive(Clone)]
pub struct Records {
    pub(super) disk: Arc<Disk>,
    /// The account's own pictures folder.
    pub(super) pictures: PathBuf,
}

impl fmt::Debug for Records {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Records").finish_non_exhaustive()
    }
}

impl Records {
    /// Opens the records of `account`, and deletes those of removed rows that did not change for 30 days.
    /// A record that [`Self::unfinished`] lists stays until its work is done, or until [`Self::erase`]
    /// deletes it. This call also deletes the parts of files that a crash left in the middle of a write,
    /// which can hold a description. When another window changes a record at this moment, or a file cannot be
    /// deleted, those parts stay until the next call.
    ///
    /// # Errors
    /// [`ErrorKind::Storage`] when the folder cannot be read. A folder that is not there yet is empty.
    pub fn open(folders: &Folders, account: &Account) -> Result<Self, Error> {
        Self::open_on(folders, account, None)
    }

    /// Like [`Self::open`], with another file system for a test.
    pub(super) fn open_on(folders: &Folders, account: &Account, fs: Option<FileSystem>) -> Result<Self, Error> {
        let key = hex(&Sha256::digest(account.id.as_bytes()));
        let key = key.get(..32).unwrap_or(&key);
        let disk = Disk::open(&folders.records.join(key), &account.id, fs);
        disk.records()?;
        disk.delete_old();
        disk.delete_stopped_writes();
        Ok(Self { disk, pictures: folders.pictures.join(pictures_folder(&account.username, key)) })
    }

    /// The rows to show, newest first. Left out are the rows the person removed and the questions the
    /// person closed with [`Self::allow_new_try`].
    ///
    /// # Errors
    /// [`ErrorKind::Storage`] when the folder cannot be read.
    pub fn jobs(&self) -> Result<JobList, Error> {
        let listed = self.disk.records()?;
        let shown = |kept: &&Kept| !kept.record.removed && kept.record.stage != Stage::NewTry;
        Ok(JobList { jobs: listed.kept.iter().filter(shown).map(|kept| self.disk.job(kept)).collect(), unreadable: listed.unreadable })
    }

    /// One picture, also when its row was removed. `None` when there is none, or when its question was
    /// closed.
    ///
    /// # Errors
    /// [`ErrorKind::Damaged`] for a record that cannot be used, and [`ErrorKind::Storage`].
    pub fn job(&self, id: &JobId) -> Result<Option<Job>, Error> {
        let kept = self.disk.record(id)?.filter(|kept| kept.record.stage != Stage::NewTry);
        Ok(kept.map(|kept| self.disk.job(&kept)))
    }

    /// The jobs with work left, newest first: those being made, not saved or not private, also when the
    /// row was removed, and those ArtCraft did not find. It needs no session, so an app can ask when it
    /// starts whether to open one. [`super::Generator::follow`] each job.
    ///
    /// A job that is [`super::JobState::Unsure`] is not listed, since it waits for the person.
    /// [`Self::jobs`] has it.
    ///
    /// While the system does not give the file of a record, it reads again for about half a second. A
    /// record that none of these tries could read is left out, and a later call can list it.
    ///
    /// # Errors
    /// [`ErrorKind::Storage`] when the folder cannot be read.
    pub fn unfinished(&self) -> Result<Vec<JobId>, Error> {
        let listed = self.disk.every_record()?;
        Ok(listed.kept.into_iter().filter(|kept| kept.record.has_work()).map(|kept| kept.record.id).collect())
    }

    /// Takes the row off the list. The picture's file stays.
    ///
    /// # Errors
    /// [`ErrorKind::InvalidRequest`] while the picture is being made, while it is not known whether it
    /// was started, and while a finished one is not private yet. With [`super::Privacy::Failed`] the row
    /// can go, since the person has read that.
    pub fn remove(&self, id: &JobId) -> Result<(), Error> {
        let changed = self.disk.change(id, |record| {
            if record.has_to_stay() {
                return Err(Error::new(ErrorKind::InvalidRequest, "this picture is not done yet, so its row stays"));
            }
            record.removed = true;
            Ok(())
        });
        changed.map(drop)
    }

    /// Deletes the account's records with their descriptions, also those of removed rows and of questions
    /// that were closed, and the parts of files that a crash left in the middle of a write. The pictures and
    /// the saved permission stay. No other window changes a record while files are deleted. One that still has
    /// an unsaved change of a deleted record writes it back only when the picture is not done by that change.
    /// A picture that is started during this call gets its record all the same, and that one stays.
    ///
    /// Without its record a picture that could not be saved cannot be downloaded again, one with
    /// [`super::Privacy::Failed`] cannot be marked private again, and one that ArtCraft did not find is not
    /// looked for again. [`crate::generate::Generator::unfinished`] lists such jobs, so an app
    /// can tell the person before this call. A press that was stopped here is not listed, also when another
    /// window found its picture.
    ///
    /// Returns how many pictures were left out: those for which [`Self::remove`] is refused, those that a
    /// [`crate::generate::Generator`] of any window starts or works on at this moment, and records that
    /// cannot be used, as [`JobList::unreadable`] counts them. With 0 no file here holds a
    /// description from before the call. Another window can still write one back with an unsaved change, as above.
    ///
    /// # Errors
    /// [`ErrorKind::Storage`] when another window holds the records up, and then nothing is deleted. Also
    /// when a file cannot be read or deleted. The others are then deleted all the same, and another call
    /// tries the rest again.
    pub fn erase(&self) -> Result<usize, Error> {
        self.disk.erase()
    }

    /// The person no longer waits for this picture, so another one can start. It is still made, saved
    /// and marked private.
    ///
    /// # Errors
    /// [`ErrorKind::Gone`] when there is no such picture, and [`ErrorKind::Damaged`].
    pub fn stop_waiting(&self, id: &JobId) -> Result<(), Error> {
        let changed = self.disk.change(id, |record| {
            record.waiting = false;
            Ok(())
        });
        changed.map(drop)
    }

    /// Closes the question whether this picture was started, so that another one can start. When that
    /// cannot be written, it holds in this app, and another one asks again, as does this one after a
    /// restart.
    ///
    /// ArtCraft may have made the picture all the same. This module does not look for it again and does
    /// not mark it private, so other people may be able to see it. Tell the person that before the press.
    ///
    /// # Errors
    /// [`ErrorKind::InvalidRequest`] for [`Actor::Automation`], when there is no such question, and
    /// while the request is on its way.
    pub fn allow_new_try(&self, id: &JobId, actor: Actor) -> Result<(), Error> {
        only_a_person(actor)?;
        self.answer(id, |record| {
            record.stage = Stage::NewTry;
            Ok(())
        })?;
        Ok(())
    }

    /// Changes a record whose question is open.
    pub(super) fn answer(&self, id: &JobId, change: impl FnOnce(&mut Record) -> Result<(), Error>) -> Result<Kept, Error> {
        let _lock = self.disk.lock_job_soon(id)?;
        self.disk.change(id, |record| {
            if record.stage != Stage::Sending {
                return Err(Error::new(ErrorKind::InvalidRequest, "there is no open question about this picture"));
            }
            change(record)
        })
    }

    /// The permission to send that is in force at `now`.
    pub fn permission(&self, now: SystemTime) -> Option<Permission> {
        if self.disk.is_forbidden() {
            return None;
        }
        let saved = self.saved().ok()?;
        let permission = saved.get("permission")?;
        match permission.get("kind")?.as_str()? {
            "always" => Some(Permission::Always),
            "until" => {
                let time = |field: &str| permission.get(field)?.as_i64();
                let (from, until, second) = (time("from")?, time("until")?, unix(now));
                (from <= second && second < until).then(|| Permission::Until(from_unix(until)))
            }
            _ => None,
        }
    }

    /// Saves a permission from `now` on. One that ends is not in force either while the computer's
    /// clock shows a time before `now`.
    ///
    /// # Errors
    /// [`ErrorKind::InvalidRequest`] for [`Actor::Automation`] and for [`Permission::Once`], which goes
    /// to [`crate::generate::Quote::approve`]. Neither changes the permission. [`ErrorKind::Storage`] when
    /// it cannot be written. Then no saved permission is in force until the app ends or saves another one.
    pub fn allow(&self, permission: Permission, now: SystemTime, actor: Actor) -> Result<(), Error> {
        only_a_person(actor)?;
        let saved = match permission {
            Permission::Once => return Err(Error::new(ErrorKind::InvalidRequest, "a permission for one time is not saved")),
            Permission::Until(until) => json!({ "kind": "until", "from": unix(now), "until": unix(until) }),
            Permission::Always => json!({ "kind": "always", "from": unix(now) }),
        };
        self.disk.change_permission(false, || self.save("permission", saved))
    }

    /// Takes the saved permission back. An [`crate::generate::Approval`] with [`Permission::Once`] does
    /// not rest on it, and is still good for its one press.
    ///
    /// # Errors
    /// [`ErrorKind::Storage`] when the file cannot be written. No saved permission is in force all the
    /// same, until the app ends or saves another one.
    pub fn forbid(&self) -> Result<(), Error> {
        self.disk.change_permission(true, || self.save("permission", Value::Null))
    }

    /// The day this account last saw the notice about low credits, as the app wrote it.
    pub fn low_told(&self) -> Option<String> {
        self.saved().ok()?.get("low_told")?.as_str().map(str::to_owned)
    }

    /// Keeps the day of the notice about low credits, such as `2026-12-24`.
    ///
    /// # Errors
    /// [`ErrorKind::Storage`] when it cannot be written.
    pub fn set_low_told(&self, day: &str) -> Result<(), Error> {
        self.save("low_told", json!(day))
    }

    fn saved(&self) -> Result<Value, Error> {
        read_saved(self.disk.small_file(ACCOUNT_FILE)?)
    }

    fn save(&self, field: &str, value: Value) -> Result<(), Error> {
        self.disk.change_file(ACCOUNT_FILE, |bytes| {
            let old = read_saved(bytes)?;
            let mut new = json!({ "version": ACCOUNT_VERSION, "permission": old.get("permission"), "low_told": old.get("low_told") });
            if let Some(place) = new.get_mut(field) {
                *place = value;
            }
            Ok(format!("{new:#}\n"))
        })
    }
}

/// A damaged file counts as an empty one. One that a later version wrote is left alone.
fn read_saved(bytes: Option<Vec<u8>>) -> Result<Value, Error> {
    let saved: Value = bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    match saved.get("version").and_then(Value::as_u64) {
        Some(version) if version > ACCOUNT_VERSION => Err(Error::new(ErrorKind::Storage, "a later version of this app wrote the permission")),
        _ => Ok(saved),
    }
}

pub(super) fn only_a_person(actor: Actor) -> Result<(), Error> {
    match actor {
        Actor::Person => Ok(()),
        Actor::Automation => Err(Error::new(ErrorKind::InvalidRequest, "only the person using the app can decide this")),
    }
}

/// Whole Unix seconds.
pub(super) fn unix(time: SystemTime) -> i64 {
    let seconds = |time: std::time::Duration| i64::try_from(time.as_secs()).unwrap_or(i64::MAX);
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => seconds(since),
        Err(before) => -seconds(before.duration()),
    }
}

fn from_unix(second: i64) -> SystemTime {
    let time = std::time::Duration::from_secs(second.unsigned_abs());
    let moved = if second < 0 { UNIX_EPOCH.checked_sub(time) } else { UNIX_EPOCH.checked_add(time) };
    moved.unwrap_or(UNIX_EPOCH)
}

/// A name that works on every disk and tells two accounts apart.
fn pictures_folder(username: &str, key: &str) -> PathBuf {
    let name: String = username.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(LONGEST_NAME).collect();
    let short = key.get(..SHORT_KEY).unwrap_or(key);
    Path::new(&if name.is_empty() { short.to_owned() } else { format!("{name}-{short}") }).to_owned()
}
