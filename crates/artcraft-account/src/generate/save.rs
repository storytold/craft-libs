//! Marking a finished picture private, and its file on this computer.
use super::{
    Inner,
    follow::{LONGEST_ASKED, Tries, address},
    record::{JobId, Privacy, Record, SaveProblem, Stage},
};
use crate::{
    clock::CancelToken,
    error::{Error, ErrorKind},
    http::{Fail, picture_log_is_safe},
    picture::{PictureFile, PictureFormat, fetch_made},
};
use craft_atomic::{AtomicFs, write_new_custom, written_but_not_flushed};
use craft_suite_account::Secret;
use jiff::{Timestamp, tz::TimeZone};
use serde_json::json;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const ATTEMPTS: u32 = 3;
/// The pause after the first failed try. The next one is twice as long.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
/// ArtCraft can ask for a longer pause. Then this call ends, and the next one goes on.
const LONGEST_PAUSE: Duration = Duration::from_secs(30);
/// How many pictures can have the same time in their names.
const SAME_NAMES: u32 = 10_000;

/// What comes after a failed try.
enum Next {
    /// The pause is over.
    Again,
    /// ArtCraft asked for a pause that is too long for this call. Another one goes on with these.
    Later(Tries),
    GiveUp,
}

/// Why there is no file of the picture.
pub(super) struct NoFile {
    why: SaveProblem,
    pub error: Error,
    /// Another call can go on with the tries that are left.
    later: bool,
}

impl Inner {
    /// Decides what comes after `tries` failed tries, and waits when that is another one.
    fn after_try(&self, tries: u32, error: &Error, cancel: &CancelToken) -> Result<Next, Error> {
        let pause = (FIRST_PAUSE * tries).max(Duration::from_secs(error.retry_after_secs.unwrap_or(0)));
        if tries >= ATTEMPTS {
            return Ok(Next::GiveUp);
        }
        let clock = &self.signed.core.clock;
        if pause > LONGEST_PAUSE {
            let not_before = Some(clock.now().saturating_add(pause.min(LONGEST_ASKED)));
            return Ok(if error.may_pass() { Next::Later(Tries { failed: tries, not_before }) } else { Next::GiveUp });
        }
        clock.pause(pause, Some(cancel));
        cancel.check()?;
        Ok(Next::Again)
    }

    /// Asks ArtCraft to show the picture to nobody else, up to three times. A computer without a
    /// connection is an error and not a failed try. A long pause that ArtCraft asks for is an error too,
    /// and the next call goes on with the tries. After a cancel they count from the start, unless ArtCraft
    /// asked for a long pause.
    pub(super) fn mark(&self, id: &JobId, cancel: &CancelToken) -> Result<(), Error> {
        let record = self.records.disk.known(id)?.record;
        let media = record.media.as_deref().ok_or_else(|| Fail::unexpected().error)?;
        let mut tries = Tries { not_before: None, ..self.run_of(id).mark };
        let result = self.try_to_mark(media, &mut tries, cancel);
        // A cancel can come while a request ends with another error. A pause that ArtCraft asked for holds
        // all the same.
        let goes_on = result.is_err() && (tries.not_before.is_some() || !cancel.is_cancelled());
        self.change_run(id, |run| run.mark = if goes_on { tries } else { Tries::default() });
        let private = result?;
        self.records.disk.change(id, |record| {
            record.private = private;
            Ok(())
        })?;
        self.change_run(id, |run| run.marked = true);
        Ok(())
    }

    /// Goes on after `tries`, and counts the ones that fail there. They say when the next one may be sent
    /// when ArtCraft asked for a long pause.
    fn try_to_mark(&self, media: &str, tries: &mut Tries, cancel: &CancelToken) -> Result<Privacy, Error> {
        loop {
            cancel.check()?;
            let Err(fail) = self.mark_once(media) else {
                return Ok(Privacy::Private);
            };
            match (fail.status, fail.error.kind) {
                // The answer is the same for an ended session and for a picture of somebody else.
                (Some(401), ErrorKind::Auth) => {
                    self.is_ours(&self.signed.check()?)?;
                    return Ok(Privacy::Failed);
                }
                (Some(404), _) => return Ok(Privacy::Failed),
                (_, ErrorKind::Internal) => return Err(fail.error),
                (_, ErrorKind::Network) if !fail.lost => return Err(fail.error),
                // The answer was lost, or there is no connection. In the second case this has none either.
                (_, ErrorKind::Network) => match self.signed.check().and_then(|account| self.is_ours(&account)) {
                    Err(error) if matches!(error.kind, ErrorKind::Network | ErrorKind::Auth | ErrorKind::OtherAccount) => return Err(error),
                    _ => {}
                },
                _ => {}
            }
            tries.failed += 1;
            match self.after_try(tries.failed, &fail.error, cancel)? {
                Next::Again => {}
                Next::Later(waiting) => {
                    *tries = waiting;
                    return Err(fail.error);
                }
                Next::GiveUp => return Ok(Privacy::Failed),
            }
        }
    }

    fn mark_once(&self, media: &str) -> Result<(), Fail> {
        picture_log_is_safe().map_err(Fail::refused_here)?;
        let body = json!({ "creator_set_visibility": "private" });
        self.signed.core.http.post(&format!("/v1/media_files/visibility/{media}"), &body, Some(&self.signed.session)).map(drop)
    }

    /// Downloads the picture and writes it into `folder`, or into the account's own one. Returns why
    /// there is no file, once that is in the record. A picture that was written while its record could
    /// not be changed is not downloaded again, unless the person asks for a new copy.
    pub(super) fn save(
        &self,
        id: &JobId,
        address: Option<Secret>,
        folder: Option<&Path>,
        new_copy: bool,
        cancel: &CancelToken,
    ) -> Result<Option<NoFile>, Error> {
        let record = self.records.disk.known(id)?.record;
        let written = self.run_of(id).file.filter(|file| file.is_file());
        let has_written = written.is_some();
        let result = match written {
            Some(file) if !new_copy => Ok(file),
            _ => self.download_into(&record, address, folder.unwrap_or(&self.records.pictures), cancel)?,
        };
        let (file, problem) = match result {
            Ok(file) => (Some(file), None),
            // A later call knows nothing of the folder or the new copy that the person asked for here.
            Err(problem) => (None, Some(NoFile { later: problem.later && folder.is_none() && !new_copy, ..problem })),
        };
        if file.is_some() {
            self.change_run(id, |run| run.file.clone_from(&file));
        }
        let is_saved = file.is_some();
        let later = problem.as_ref().is_some_and(|problem| problem.later);
        self.records.disk.change(id, |record| {
            if file.is_some() {
                (record.stage, record.file, record.save_problem) = (Stage::Saved, file, None);
            } else if record.stage != Stage::Saved {
                record.save_problem = problem.as_ref().map(|problem| problem.why);
            }
            Ok(())
        })?;
        self.change_run(id, |run| {
            // Without a new copy, the next call puts the one that was written before into the record.
            run.saved = is_saved || !(has_written || later);
            if is_saved {
                run.file = None;
            }
        });
        Ok(problem)
    }

    /// Downloads the picture and writes it into `folder`. The outer error says nothing about the picture:
    /// the call was stopped or could not ask.
    fn download_into(&self, record: &Record, address: Option<Secret>, folder: &Path, cancel: &CancelToken) -> Result<Result<PathBuf, NoFile>, Error> {
        let (error, later) = match self.download(record, address, cancel)? {
            Ok(picture) => {
                let base = format!("Picture {}", local_time(record.pressed_at));
                let written = write_picture(self.records.disk.fs(), folder, &base, &picture);
                return Ok(written.map_err(|error| NoFile { why: SaveProblem::Disk, error, later: false }));
            }
            Err(failed) => failed,
        };
        if matches!(error.kind, ErrorKind::Auth | ErrorKind::Internal) {
            Err(error)
        } else {
            Ok(Err(NoFile { why: SaveProblem::Download, error, later }))
        }
    }

    /// Downloads the picture, with up to three tries. The inner error says why there is none, and
    /// whether another call goes on with the tries. The outer one is a cancel.
    fn download(&self, record: &Record, known: Option<Secret>, cancel: &CancelToken) -> Result<Result<PictureFile, (Error, bool)>, Error> {
        let mut tries = self.run_of(&record.id).save.failed;
        self.change_run(&record.id, |run| run.save = Tries::default());
        loop {
            cancel.check()?;
            let error = match self.address_of(record, known.as_ref()).and_then(|address| self.fetch(address, cancel)) {
                Ok(picture) => return Ok(Ok(picture)),
                Err(error) => error,
            };
            cancel.check()?;
            tries += 1;
            match if error.may_pass() { self.after_try(tries, &error, cancel)? } else { Next::GiveUp } {
                Next::Again => {}
                Next::Later(tries) => {
                    self.change_run(&record.id, |run| run.save = tries);
                    return Ok(Err((error, true)));
                }
                Next::GiveUp => return Ok(Err((error, false))),
            }
        }
    }

    /// Reads the picture on a thread of its own. After a cancel, a connection that brings nothing more
    /// would otherwise keep the job locked until its time is up.
    fn fetch(&self, address: Secret, cancel: &CancelToken) -> Result<PictureFile, Error> {
        let core = Arc::clone(&self.signed.core);
        cancel.run(move |cancel| fetch_made(&core, &address, cancel))
    }

    /// Asks the job where its picture is, unless that is known. The address is not in the record.
    fn address_of(&self, record: &Record, known: Option<&Secret>) -> Result<Secret, Error> {
        if let Some(known) = known {
            return Ok(known.clone());
        }
        let body = self.job_answer(record).map_err(|fail| fail.error)?;
        address(&body).ok_or_else(|| Fail::unexpected().error)
    }
}

/// Writes the picture under a new name, and never over another file.
fn write_picture(disk: &dyn AtomicFs, folder: &Path, base: &str, picture: &PictureFile) -> Result<PathBuf, Error> {
    let failed = |error: io::Error| Error::new(ErrorKind::Storage, format!("couldn't save the picture ({error})"));
    let folder = std::path::absolute(folder).map_err(failed)?;
    if folder.to_str().is_none() {
        return Err(Error::new(ErrorKind::Storage, "couldn't save the picture in a folder whose name is not Unicode text"));
    }
    fs::create_dir_all(&folder).map_err(failed)?;
    let ending = match picture.format {
        PictureFormat::Png => "png",
        PictureFormat::Jpeg => "jpg",
        PictureFormat::Gif => "gif",
        PictureFormat::WebP => "webp",
    };
    for number in 1..SAME_NAMES {
        let name = if number == 1 { format!("{base}.{ending}") } else { format!("{base} {number}.{ending}") };
        let file = folder.join(name);
        match write_new_custom(disk, &file, &picture.bytes) {
            Ok(()) => return Ok(file),
            // The whole file is there. If a power failure takes it, it can be downloaded again.
            Err(error) if written_but_not_flushed(&error) => return Ok(file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(failed(error)),
        }
    }
    Err(failed(io::ErrorKind::AlreadyExists.into()))
}

/// The person's own date and time, as it can stand in a file name.
fn local_time(second: i64) -> String {
    let time = Timestamp::from_second(second).unwrap_or(Timestamp::UNIX_EPOCH);
    time.to_zoned_datetime(zone(time)).strftime("%Y-%m-%d %H.%M.%S").to_string()
}

#[cfg(not(windows))]
fn zone(_: Timestamp) -> TimeZone {
    TimeZone::system()
}

#[cfg(windows)]
fn zone(at: Timestamp) -> TimeZone {
    let offset = time::OffsetDateTime::from_unix_timestamp(at.as_second()).ok().and_then(|at| time::UtcOffset::local_offset_at(at).ok());
    let offset = offset.and_then(|offset| jiff::tz::Offset::from_seconds(offset.whole_seconds()).ok());
    offset.map_or(TimeZone::UTC, TimeZone::fixed)
}
