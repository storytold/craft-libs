//! What is kept on disk about one picture, and what an app gets to see of it.
use super::model::{ModelId, Settings, Shape, Size};
use craft_suite_account::Secret;
use serde_json::{Value, json};
use std::{
    fmt,
    path::{Path, PathBuf},
};

/// The version this module writes. It leaves a record with a higher one alone.
const VERSION: u64 = 1;
/// The length of a [`JobId`]: 16 random bytes in hexadecimal digits.
const ID_LEN: usize = 32;
/// Longer than any identifier of ArtCraft.
const MAX_TOKEN: usize = 128;
const WEB_PAGE: &str = "https://app.getartcraft.com/media/";

/// Which picture. An app keeps it as text with [`Self::as_str`] and does not show it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(String);

impl JobId {
    /// From the text of [`Self::as_str`].
    pub fn parse(text: &str) -> Option<Self> {
        let valid = text.len() == ID_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        valid.then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A new one, or `None` when the system gives no random numbers.
    pub(super) fn random() -> Option<Self> {
        let mut bytes = [0; ID_LEN / 2];
        getrandom::fill(&mut bytes).ok()?;
        Some(Self(hex(&bytes)))
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// An identifier of ArtCraft that can be a part of an address.
pub(super) fn token(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    let valid = text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    (valid && !text.is_empty() && text.len() <= MAX_TOKEN).then(|| text.to_owned())
}

/// Where a job is. The names are those in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    /// The request may have gone out.
    Sending,
    /// ArtCraft works on it.
    Started,
    /// The picture is made and is not on this computer.
    Finished,
    Saved,
    /// ArtCraft refused the request.
    Refused,
    Failed,
    /// Nobody knows whether it started, and the person goes on without it.
    NewTry,
}

const STAGES: [(Stage, &str); 7] = [
    (Stage::Sending, "sending"),
    (Stage::Started, "started"),
    (Stage::Finished, "finished"),
    (Stage::Saved, "saved"),
    (Stage::Refused, "refused"),
    (Stage::Failed, "failed"),
    (Stage::NewTry, "new_try"),
];
const FAILURES: [(Failure, &str); 3] = [(Failure::Rules, "rules"), (Failure::Refused, "refused"), (Failure::Other, "other")];
const PROBLEMS: [(SaveProblem, &str); 2] = [(SaveProblem::Download, "download"), (SaveProblem::Disk, "disk")];
const PRIVACIES: [(Privacy, &str); 3] = [(Privacy::NotYet, "not_yet"), (Privacy::Private, "yes"), (Privacy::Failed, "failed")];

fn name_of<T: Copy + PartialEq>(names: &[(T, &'static str)], value: T) -> Option<&'static str> {
    names.iter().find(|(known, _)| *known == value).map(|(_, name)| *name)
}

fn value_of<T: Copy>(names: &[(T, &'static str)], name: &str) -> Option<T> {
    names.iter().find(|(_, known)| *known == name).map(|(value, _)| *value)
}

/// Why a job failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Failure {
    /// The model's rules do not allow the description or the picture.
    Rules,
    /// ArtCraft refused the request.
    Refused,
    Other,
}

/// Why a finished picture is not on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SaveProblem {
    /// It could not be downloaded.
    Download,
    /// It was downloaded and could not be written: there is no space or no access.
    Disk,
}

/// Whether other people can see the picture at ArtCraft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Privacy {
    /// They may see it. It is marked private as soon as it is finished.
    NotYet,
    Private,
    /// They may see it, and marking it private did not work.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JobState {
    /// The request is on its way, in this app or in another window.
    Sending,
    /// It is not known whether ArtCraft started the picture and charged for it.
    Unsure,
    Making {
        percent: Option<u8>,
    },
    /// Finished, and not on this computer yet. `why` is set after a try failed.
    Finished {
        why: Option<SaveProblem>,
    },
    Ready {
        file: PathBuf,
    },
    /// The file was saved and is no longer there.
    FileMissing {
        file: PathBuf,
    },
    Failed(Failure),
}

/// One picture the person asked for.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Job {
    pub id: JobId,
    pub description: String,
    pub model_name: String,
    pub settings: Settings,
    /// In credits.
    pub price: u64,
    /// When the person pressed the button, in Unix seconds.
    pub pressed_at: i64,
    pub state: JobState,
    pub private: Privacy,
    /// True until the person pressed Stop Waiting. While it is true for a picture being made, no other
    /// picture can start.
    pub waiting: bool,
    /// The last change is not on disk yet. [`crate::generate::Generator::advance`] tries again.
    pub unsaved: bool,
    media: Option<String>,
}

impl Job {
    /// The page of the picture on the website. Keep it out of logs.
    pub fn web_address(&self) -> Option<Secret> {
        self.media.as_ref().map(|media| Secret::new(format!("{WEB_PAGE}{media}")))
    }
}

/// Leaves out what the person wrote.
impl fmt::Debug for Job {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Job")
            .field("id", &self.id)
            .field("settings", &self.settings)
            .field("price", &self.price)
            .field("state", &self.state)
            .field("private", &self.private)
            .field("waiting", &self.waiting)
            .field("unsaved", &self.unsaved)
            .finish_non_exhaustive()
    }
}

/// The record of one job.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Record {
    pub id: JobId,
    /// The account's identifier.
    pub account: String,
    pub pressed_at: i64,
    /// How many seconds ArtCraft's clock was ahead of this computer's at the press. `None` when ArtCraft
    /// did not say, and in a record of a version that did not keep it.
    pub clock_ahead: Option<i64>,
    pub settings: Settings,
    pub model_name: String,
    pub description: String,
    pub price: u64,
    /// The credits before the request.
    pub balance: u64,
    pub stage: Stage,
    pub job: Option<String>,
    pub media: Option<String>,
    pub file: Option<PathBuf>,
    pub failure: Option<Failure>,
    pub save_problem: Option<SaveProblem>,
    pub private: Privacy,
    /// Since when ArtCraft says that it has no such job, in Unix seconds.
    pub missing_since: Option<i64>,
    pub waiting: bool,
    pub removed: bool,
}

impl Record {
    pub fn to_json(&self) -> String {
        let value = json!({
            "version": VERSION,
            "id": self.id.as_str(),
            "account": self.account,
            "pressed_at": self.pressed_at,
            "clock_ahead": self.clock_ahead,
            "model": self.settings.model.as_str(),
            "model_name": self.model_name,
            "shape": self.settings.shape.as_str(),
            "size": self.settings.size.as_str(),
            "description": self.description,
            "price": self.price,
            "balance": self.balance,
            "stage": name_of(&STAGES, self.stage),
            "job": self.job,
            "media": self.media,
            "file": self.file.as_deref().and_then(Path::to_str),
            "failure": self.failure.and_then(|failure| name_of(&FAILURES, failure)),
            "save_problem": self.save_problem.and_then(|problem| name_of(&PROBLEMS, problem)),
            "private": name_of(&PRIVACIES, self.private),
            "missing_since": self.missing_since,
            "waiting": self.waiting,
            "removed": self.removed,
        });
        format!("{value:#}\n")
    }

    /// `None` for anything this version did not write, so that such a file is left alone.
    pub fn from_json(bytes: &[u8]) -> Option<Self> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let field = |name: &str| value.get(name).filter(|value| !value.is_null());
        let text = |name: &str| field(name).and_then(Value::as_str);
        let stage = value_of(&STAGES, text("stage")?)?;
        let record = Self {
            id: JobId::parse(text("id")?)?,
            account: text("account")?.to_owned(),
            pressed_at: field("pressed_at")?.as_i64()?,
            clock_ahead: field("clock_ahead").and_then(Value::as_i64),
            settings: Settings { model: ModelId::new(text("model")?), shape: Shape::named(text("shape")?)?, size: Size::named(text("size")?)? },
            model_name: text("model_name")?.to_owned(),
            description: text("description")?.to_owned(),
            price: field("price")?.as_u64()?,
            balance: field("balance")?.as_u64()?,
            stage,
            job: token(field("job")),
            media: token(field("media")),
            file: text("file").map(PathBuf::from),
            failure: text("failure").and_then(|name| value_of(&FAILURES, name)),
            save_problem: text("save_problem").and_then(|name| value_of(&PROBLEMS, name)),
            private: value_of(&PRIVACIES, text("private")?)?,
            missing_since: field("missing_since").and_then(Value::as_i64),
            waiting: field("waiting")?.as_bool()?,
            removed: field("removed")?.as_bool()?,
        };
        let whole = match stage {
            Stage::Sending | Stage::Refused | Stage::NewTry | Stage::Failed => true,
            Stage::Started => record.job.is_some(),
            Stage::Finished => record.job.is_some() && record.media.is_some(),
            Stage::Saved => record.job.is_some() && record.media.is_some() && record.file.is_some(),
        };
        (field("version")?.as_u64()? == VERSION && whole).then_some(record)
    }

    /// ArtCraft is making the picture as far as this computer knows, and the person waits for it.
    pub fn holds_up_the_next(&self) -> bool {
        self.stage == Stage::Started && self.waiting && self.save_problem.is_none()
    }

    /// The picture is being made, may have been started, or is finished with [`Privacy::NotYet`]. The
    /// person cannot take such a record away, since ArtCraft may have charged for the picture or other
    /// people may be able to see it.
    pub fn has_to_stay(&self) -> bool {
        matches!(self.stage, Stage::Sending | Stage::Started) || self.may_be_seen()
    }

    /// The picture is finished, and other people may be able to see it.
    pub fn may_be_seen(&self) -> bool {
        matches!(self.stage, Stage::Finished | Stage::Saved) && self.private == Privacy::NotYet
    }

    /// There is something left to do without the person.
    pub fn has_work(&self) -> bool {
        match self.stage {
            Stage::Started | Stage::Finished => true,
            Stage::Saved => self.private != Privacy::Private,
            Stage::Failed => self.missing_since.is_some(),
            Stage::Sending | Stage::Refused | Stage::NewTry => false,
        }
    }

    /// How far the job got, to choose between two copies of a record.
    pub fn progress(&self) -> u8 {
        match self.stage {
            Stage::Sending | Stage::NewTry => 0,
            Stage::Started => 1,
            Stage::Refused | Stage::Failed | Stage::Finished => 2,
            Stage::Saved => 3,
        }
    }

    /// `on_its_way` while the request is being sent.
    pub fn state(&self, on_its_way: bool, percent: Option<u8>) -> JobState {
        match self.stage {
            Stage::Sending if on_its_way => JobState::Sending,
            Stage::Sending => JobState::Unsure,
            Stage::Started if self.save_problem.is_none() => JobState::Making { percent },
            Stage::Started | Stage::Finished => JobState::Finished { why: self.save_problem },
            Stage::Saved => {
                let file = self.file.clone().unwrap_or_default();
                if file.is_file() { JobState::Ready { file } } else { JobState::FileMissing { file } }
            }
            Stage::Refused => JobState::Failed(Failure::Refused),
            Stage::Failed | Stage::NewTry => JobState::Failed(self.failure.unwrap_or(Failure::Other)),
        }
    }

    pub fn to_job(&self, state: JobState, unsaved: bool) -> Job {
        Job {
            id: self.id.clone(),
            description: self.description.clone(),
            model_name: self.model_name.clone(),
            settings: self.settings.clone(),
            price: self.price,
            pressed_at: self.pressed_at,
            state,
            private: self.private,
            waiting: self.waiting,
            unsaved,
            media: self.media.clone(),
        }
    }
}
