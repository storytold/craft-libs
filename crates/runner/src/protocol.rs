//! The requests and replies of the runner protocol, version 1. `PROTOCOL.md` describes them.
//!
//! These types hold only data, and they build for `wasm32`. A reader ignores fields it does not
//! know. The structs are `non_exhaustive`: build one with its `new` and set the optional fields.

use serde::de::{Error as _, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

/// The oldest protocol version that this crate speaks.
pub const PROTOCOL_MIN: u32 = 1;
/// The newest protocol version that this crate speaks.
pub const PROTOCOL_MAX: u32 = 1;
/// A runner lists this capability in the `caps` of its instance record. The client finds a runner by
/// it, whatever the name of the program is.
pub const RUNNER_CAP: &str = "runner";
/// The most clicks in one request.
pub const MAX_CLICKS: usize = 256;
/// The longest description in one request, in bytes.
pub const MAX_DESCRIPTION: usize = 1024;

/// The method names.
pub mod method {
    /// [`CapabilitiesRequest`](super::CapabilitiesRequest) to [`Capabilities`](super::Capabilities).
    pub const CAPABILITIES: &str = "runner.capabilities";
    /// [`JobRequest`](super::JobRequest) to [`JobRef`](super::JobRef).
    pub const JOB_START: &str = "job.start";
    /// [`JobRef`](super::JobRef) to [`JobProgress`](super::JobProgress).
    pub const JOB_PROGRESS: &str = "job.progress";
    /// [`JobRef`](super::JobRef) to `{}`. Ends a job, or releases the result of one that has ended.
    pub const JOB_CANCEL: &str = "job.cancel";
    /// [`JobRef`](super::JobRef) to [`JobResult`](super::JobResult).
    pub const JOB_RESULT: &str = "job.result";
    /// `{}` to [`ModelList`](super::ModelList).
    pub const MODEL_LIST: &str = "model.list";
    /// [`ModelRef`](super::ModelRef) to [`JobRef`](super::JobRef). For a person's action only: scripts
    /// and AI agents must not reach it.
    pub const MODEL_INSTALL: &str = "model.install";
    /// [`ModelRef`](super::ModelRef) to `{}`. For a person's action only: scripts and AI agents must not
    /// reach it.
    pub const MODEL_REMOVE: &str = "model.remove";
}

/// The error codes that the runner methods add to those of `craft-ipc`.
pub mod code {
    /// The two programs have no protocol version in common. `data` is
    /// [`ProtocolUnsupported`](super::ProtocolUnsupported).
    pub const PROTOCOL_UNSUPPORTED: &str = "protocol_unsupported";
    /// The runner cannot do this job now. `runner.capabilities` tells what is missing.
    pub const NOT_READY: &str = "not_ready";
    /// The request is not valid, or names a job type, a job or a model that the runner does not have.
    pub const BAD_PARAMS: &str = "bad_params";
    /// The runner does not have this method.
    pub const UNKNOWN_METHOD: &str = "unknown_method";
}

/// The protocol versions that a program speaks, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolRange {
    /// The oldest version.
    pub min: u32,
    /// The newest version.
    pub max: u32,
}

impl ProtocolRange {
    /// The versions that this crate speaks.
    pub const SUPPORTED: Self = Self { min: PROTOCOL_MIN, max: PROTOCOL_MAX };

    /// The newest version that both programs speak.
    pub fn newest_common(self, other: Self) -> Option<u32> {
        let newest = self.max.min(other.max);
        (newest >= self.min.max(other.min)).then_some(newest)
    }
}

/// The parameters of `runner.capabilities`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CapabilitiesRequest {
    /// The versions that the app speaks.
    pub protocol: ProtocolRange,
}

impl CapabilitiesRequest {
    /// A request from an app that speaks the versions in `protocol`.
    pub const fn new(protocol: ProtocolRange) -> Self {
        Self { protocol }
    }
}

/// The `data` of a [`code::PROTOCOL_UNSUPPORTED`] error: the versions that the runner speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolUnsupported {
    /// The oldest version.
    pub server_min: u32,
    /// The newest version.
    pub server_max: u32,
}

/// A kind of job. A name that this crate does not know becomes [`JobType::Other`], so an older app
/// can read the answers of a newer runner.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
#[non_exhaustive]
pub enum JobType {
    /// Find an object in a picture and give its mask. On the wire `segment`.
    Segment,
    /// A job type that this version of the crate has no request for.
    Other(String),
}

impl JobType {
    /// The name on the wire.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Segment => "segment",
            Self::Other(name) => name,
        }
    }
}

impl From<String> for JobType {
    fn from(name: String) -> Self {
        if name == "segment" { Self::Segment } else { Self::Other(name) }
    }
}

impl From<JobType> for String {
    fn from(job: JobType) -> Self {
        match job {
            JobType::Other(name) => name,
            known => known.as_str().to_string(),
        }
    }
}

/// The reply to `runner.capabilities`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Capabilities {
    /// The version that the two programs use from now on.
    pub protocol: u32,
    /// The job types that the runner has.
    pub jobs: Vec<JobSupport>,
}

impl Capabilities {
    /// The answer of a runner that uses version `protocol` and has these jobs.
    pub const fn new(protocol: u32, jobs: Vec<JobSupport>) -> Self {
        Self { protocol, jobs }
    }

    /// What the runner says about `job`. `None` when it does not have this job type.
    pub fn job(&self, job: &JobType) -> Option<&JobSupport> {
        self.jobs.iter().find(|support| support.job == *job)
    }
}

/// Whether the runner can do one type of job now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JobSupport {
    /// The job type.
    pub job: JobType,
    /// Whether a job can start now.
    pub ready: bool,
    /// What the job still needs. Empty when it is ready.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<Missing>,
}

impl JobSupport {
    /// A job that can start now.
    pub const fn ready(job: JobType) -> Self {
        Self { job, ready: true, missing: Vec::new() }
    }

    /// A job that cannot start before `missing` is there.
    pub const fn missing(job: JobType, missing: Vec<Missing>) -> Self {
        Self { job, ready: false, missing }
    }
}

/// One thing that a job needs and the runner does not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Missing {
    /// What kind of thing it is. `model` is a model that `model.install` can install. An app shows
    /// `message` for a kind that it does not know.
    pub what: String,
    /// Its id, such as the id of the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// A text in English for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Missing {
    /// A thing of the kind `what`, with no id and no text.
    pub fn new(what: impl Into<String>) -> Self {
        Self { what: what.into(), id: None, message: None }
    }

    /// The model with this id.
    pub fn model(id: impl Into<String>) -> Self {
        Self { id: Some(id.into()), ..Self::new("model") }
    }
}

/// The parameters of `job.start`. The field `job` names the job type. A request never names a model
/// or a service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "job", rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobRequest {
    /// See [`JobType::Segment`].
    Segment(SegmentRequest),
}

/// The settings of a `segment` job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SegmentRequest {
    /// The ticket of the picture (`picture.open` of `craft-ipc`).
    pub picture: String,
    /// What to find.
    pub prompt: Prompt,
}

impl SegmentRequest {
    /// Find `prompt` in the picture with this ticket.
    pub fn new(picture: impl Into<String>, prompt: Prompt) -> Self {
        Self { picture: picture.into(), prompt }
    }
}

/// What a `segment` job looks for. A message has exactly one of the kinds. Fields that this version
/// does not know are ignored.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Prompt {
    /// The object that these points mark.
    Clicks(Vec<Click>),
    /// Everything that a short description fits, such as `red car`.
    Description(String),
}

/// The decoder that serde derives for the enum refuses an object with a second field, so this one
/// reads the fields itself.
impl<'de> Deserialize<'de> for Prompt {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(PromptVisitor)
    }
}

struct PromptVisitor;

impl<'de> Visitor<'de> for PromptVisitor {
    type Value = Prompt;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an object with either `clicks` or `description`")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Prompt, A::Error> {
        let mut found = None;
        while let Some(name) = fields.next_key::<String>()? {
            let prompt = match name.as_str() {
                "clicks" => Prompt::Clicks(fields.next_value()?),
                "description" => Prompt::Description(fields.next_value()?),
                _ => {
                    fields.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            if found.replace(prompt).is_some() {
                return Err(A::Error::custom("the prompt has more than one of `clicks` and `description`"));
            }
        }
        found.ok_or_else(|| A::Error::custom("the prompt has neither `clicks` nor `description`"))
    }
}

impl Prompt {
    /// Whether a runner can use this prompt on a picture of `w` by `h` pixels. A list of clicks needs
    /// at least one that includes, at most [`MAX_CLICKS`], and all inside the picture. A description
    /// needs a character that is not a space, and at most [`MAX_DESCRIPTION`] bytes.
    pub fn check(&self, w: u32, h: u32) -> Result<(), PromptError> {
        match self {
            Self::Clicks(clicks) => {
                if clicks.len() > MAX_CLICKS {
                    return Err(PromptError::TooManyClicks);
                }
                if !clicks.iter().any(|click| click.include) {
                    return Err(PromptError::NothingIncluded);
                }
                let inside = |at: f32, side: u32| at >= 0.0 && f64::from(at) <= f64::from(side);
                if clicks.iter().all(|click| inside(click.x, w) && inside(click.y, h)) { Ok(()) } else { Err(PromptError::OutsidePicture) }
            }
            Self::Description(text) if text.trim().is_empty() => Err(PromptError::NoDescription),
            Self::Description(text) if text.len() > MAX_DESCRIPTION => Err(PromptError::LongDescription),
            Self::Description(_) => Ok(()),
        }
    }
}

/// Why [`Prompt::check`] refuses a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PromptError {
    /// There are more than [`MAX_CLICKS`] clicks.
    TooManyClicks,
    /// No click includes a part of the picture.
    NothingIncluded,
    /// A click is not inside the picture, or is not a number.
    OutsidePicture,
    /// The description is empty.
    NoDescription,
    /// The description is longer than [`MAX_DESCRIPTION`] bytes.
    LongDescription,
}

impl std::fmt::Display for PromptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooManyClicks => write!(f, "there are more than {MAX_CLICKS} clicks"),
            Self::NothingIncluded => write!(f, "no click includes a part of the picture"),
            Self::OutsidePicture => write!(f, "a click is outside the picture"),
            Self::NoDescription => write!(f, "the description is empty"),
            Self::LongDescription => write!(f, "the description is longer than {MAX_DESCRIPTION} bytes"),
        }
    }
}

impl std::error::Error for PromptError {}

/// One point of a [`Prompt::Clicks`], in pixels from the top left corner of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Click {
    /// Distance from the left side.
    pub x: f32,
    /// Distance from the top.
    pub y: f32,
    /// `true`: the object is here. `false`: this place does not belong to it.
    pub include: bool,
}

impl Click {
    /// A point that belongs to the object.
    pub const fn include(x: f32, y: f32) -> Self {
        Self { x, y, include: true }
    }

    /// A point that does not belong to the object.
    pub const fn exclude(x: f32, y: f32) -> Self {
        Self { x, y, include: false }
    }
}

/// Names a job: the reply to `job.start` and `model.install`, and the parameters of `job.progress`,
/// `job.cancel` and `job.result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JobRef {
    /// The id that the runner gave the job. Another program cannot guess it.
    pub id: String,
}

impl JobRef {
    /// The job with this id.
    pub fn new(id: impl Into<String>) -> Self {
        Self { id: id.into() }
    }
}

/// Where a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// It waits for its turn.
    Waiting,
    /// The runner works on it.
    Running,
    /// It has ended, and `job.result` gives what it made.
    Done,
    /// It has ended without a result. [`JobProgress::error`] says why.
    Failed,
    /// It was canceled.
    Canceled,
}

/// The reply to `job.progress`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JobProgress {
    /// Where the job is.
    pub state: JobState,
    /// The share that is done, from 0 to 1. Absent when the runner cannot tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fraction: Option<f32>,
    /// Why the job failed, in English for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl JobProgress {
    /// A job in this state, with no fraction and no error.
    pub const fn new(state: JobState) -> Self {
        Self { state, fraction: None, error: None }
    }
}

/// The reply to `job.result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JobResult {
    /// What did the work, and where.
    pub origin: Origin,
    /// What the job made.
    pub output: JobOutput,
}

impl JobResult {
    /// `output`, made by `origin`.
    pub const fn new(origin: Origin, output: JobOutput) -> Self {
        Self { origin, output }
    }
}

/// What did the work of a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Origin {
    /// The model, by the name a person knows it by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The online service. Absent when the work was done on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// Whether the picture, the settings or anything made from them was sent to another computer. A
    /// reply without this field is not valid.
    pub left_computer: bool,
}

impl Origin {
    /// A model that ran on this computer.
    pub fn local(model: impl Into<String>) -> Self {
        Self { model: Some(model.into()), service: None, left_computer: false }
    }

    /// An online service.
    pub fn online(service: impl Into<String>) -> Self {
        Self { model: None, service: Some(service.into()), left_computer: true }
    }
}

/// What a job made. The field `job` names the job type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "job", rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobOutput {
    /// A mask with the size of the picture. The bulk connection of the picture's ticket gives its
    /// pixels: format `gray8`, `w` bytes in a row, and the job's id as the id of the result.
    Segment {
        /// Width in pixels.
        w: u32,
        /// Height in pixels.
        h: u32,
    },
}

/// The reply to `model.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModelList {
    /// The models that the runner has or can install.
    pub models: Vec<ModelInfo>,
}

impl ModelList {
    /// These models.
    pub const fn new(models: Vec<ModelInfo>) -> Self {
        Self { models }
    }
}

/// One model of [`ModelList`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModelInfo {
    /// The id for `model.install` and `model.remove`.
    pub id: String,
    /// The name for a person.
    pub name: String,
    /// Whether it is installed.
    pub installed: bool,
    /// The job types it is for.
    #[serde(default)]
    pub jobs: Vec<JobType>,
    /// The size of the download in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_bytes: Option<u64>,
    /// The name of its license.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

impl ModelInfo {
    /// A model with no job types, download size or license yet.
    pub fn new(id: impl Into<String>, name: impl Into<String>, installed: bool) -> Self {
        Self { id: id.into(), name: name.into(), installed, jobs: Vec::new(), download_bytes: None, license: None }
    }
}

/// The parameters of `model.install` and `model.remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModelRef {
    /// The id of the model.
    pub model: String,
}

impl ModelRef {
    /// The model with this id.
    pub fn new(model: impl Into<String>) -> Self {
        Self { model: model.into() }
    }
}
