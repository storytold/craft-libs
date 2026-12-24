//! Marking a finished picture private, and its file on this computer.
use super::{
    Inner,
    follow::address,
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
    time::Duration,
};

const ATTEMPTS: u32 = 3;
/// The pause after the first failed try. The next one is twice as long.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
/// ArtCraft can ask for a longer pause. Then this call ends.
const LONGEST_PAUSE: Duration = Duration::from_secs(30);
/// How many pictures can have the same time in their names.
const SAME_NAMES: u32 = 10_000;

impl Inner {
    /// Waits after `tries` failed tries, or returns false when there is no other one.
    fn another_try(&self, tries: u32, error: &Error, cancel: &CancelToken) -> Result<bool, Error> {
        let pause = (FIRST_PAUSE * tries).max(Duration::from_secs(error.retry_after_secs.unwrap_or(0)));
        if tries >= ATTEMPTS || pause > LONGEST_PAUSE {
            return Ok(false);
        }
        self.signed.core.clock.pause(pause, Some(cancel));
        cancel.check()?;
        Ok(true)
    }

    /// Asks ArtCraft to show the picture to nobody else, up to three times. A computer without a
    /// connection is an error and not a failed try.
    pub(super) fn mark(&self, id: &JobId, cancel: &CancelToken) -> Result<(), Error> {
        let record = self.records.disk.known(id)?.record;
        let media = record.media.as_deref().ok_or_else(|| Fail::unexpected().error)?;
        let mut tries = 0;
        let private = loop {
            cancel.check()?;
            let Err(fail) = self.mark_once(media) else {
                break Privacy::Private;
            };
            match (fail.status, fail.error.kind) {
                // The answer is the same for an ended session and for a picture of somebody else.
                (Some(401), ErrorKind::Auth) => {
                    self.is_ours(&self.signed.check()?)?;
                    break Privacy::Failed;
                }
                (Some(404), _) => break Privacy::Failed,
                (_, ErrorKind::Internal) => return Err(fail.error),
                (_, ErrorKind::Network) if !fail.lost => return Err(fail.error),
                _ => tries += 1,
            }
            if !self.another_try(tries, &fail.error, cancel)? {
                break Privacy::Failed;
            }
        };
        self.change_run(id, |run| run.marked = true);
        self.records.disk.change(id, |record| {
            record.private = private;
            Ok(())
        })?;
        Ok(())
    }

    fn mark_once(&self, media: &str) -> Result<(), Fail> {
        picture_log_is_safe().map_err(Fail::refused_here)?;
        let body = json!({ "creator_set_visibility": "private" });
        self.signed.core.http.post(&format!("/v1/media_files/visibility/{media}"), &body, Some(&self.signed.session)).map(drop)
    }

    /// Downloads the picture and writes it into `folder`, or into the account's own one. Returns why
    /// there is no file, once that is in the record.
    pub(super) fn save(&self, id: &JobId, address: Option<Secret>, folder: Option<&Path>, cancel: &CancelToken) -> Result<Option<Error>, Error> {
        let record = self.records.disk.known(id)?.record;
        let folder = folder.unwrap_or(&self.records.pictures);
        let result = match self.download(&record, address, cancel) {
            Ok(picture) => {
                let base = format!("Picture {}", local_time(record.pressed_at));
                write_picture(self.records.disk.fs(), folder, &base, &picture).map_err(|error| (SaveProblem::Disk, error))
            }
            Err(error) if matches!(error.kind, ErrorKind::Cancelled | ErrorKind::Auth | ErrorKind::Internal) => return Err(error),
            Err(error) => Err((SaveProblem::Download, error)),
        };
        self.change_run(id, |run| run.saved = true);
        let (file, problem) = match result {
            Ok(file) => (Some(file), None),
            Err(problem) => (None, Some(problem)),
        };
        self.records.disk.change(id, |record| {
            if file.is_some() {
                (record.stage, record.file, record.save_problem) = (Stage::Saved, file, None);
            } else if record.stage != Stage::Saved {
                record.save_problem = problem.as_ref().map(|(why, _)| *why);
            }
            Ok(())
        })?;
        Ok(problem.map(|(_, error)| error))
    }

    fn download(&self, record: &Record, known: Option<Secret>, cancel: &CancelToken) -> Result<PictureFile, Error> {
        let mut tries = 0;
        loop {
            cancel.check()?;
            let result = self.address_of(record, known.as_ref()).and_then(|address| fetch_made(&self.signed.core, &address, cancel));
            let error = match result {
                Ok(picture) => return Ok(picture),
                Err(error) => error,
            };
            tries += 1;
            if !error.may_pass() || !self.another_try(tries, &error, cancel)? {
                return Err(error);
            }
        }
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
