//! Why a command did not run: a short code, the command or tool to use instead, and detail for the person reading.

use std::fmt;

use craft_mcp::roots::AccessError;
use craft_theme::format::FormatErrors;
use craft_theme_store::StoreError;
use serde_json::{Value, json};

/// The refusal codes. Agents read the code, never the detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Code {
    /// Built-in themes take no edits; `theme.new` copies one.
    BuiltinReadOnly,
    /// No theme, command or file of that name.
    NotFound,
    /// The library has a theme with that id.
    IdTaken,
    /// A role source that is no step code, role code, hex colour or `follow`.
    BadSource,
    /// Params the command does not take, or a theme the change would make invalid.
    Invalid,
    /// The theme file changed since it was loaded: another app saved it.
    Conflict,
    /// Another app held the library; retry.
    Busy,
    /// A path outside the automation roots.
    OutsideRoots,
    /// The file is there already.
    Exists,
    /// The theme library was not granted to this session.
    NoLibrary,
    /// A command that takes a path: use the tool that carries it.
    UseTool,
    /// A command that needs the open ThemeCraft window.
    WindowOnly,
}

impl Code {
    /// The code as agents read it: `builtin-read-only`.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::BuiltinReadOnly => "builtin-read-only",
            Code::NotFound => "not-found",
            Code::IdTaken => "id-taken",
            Code::BadSource => "bad-source",
            Code::Invalid => "invalid",
            Code::Conflict => "conflict",
            Code::Busy => "busy",
            Code::OutsideRoots => "outside-roots",
            Code::Exists => "exists",
            Code::NoLibrary => "no-library",
            Code::UseTool => "use-tool",
            Code::WindowOnly => "window-only",
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A refusal: `{"error": code, "next"?, "detail"?, "valid"?}` as JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandError {
    /// What went wrong.
    pub code: Code,
    /// The command or tool to use instead.
    pub next: Option<&'static str>,
    /// The param, path or file error it concerns.
    pub detail: Option<String>,
    /// The values the param accepts, when it takes a closed set.
    pub valid: Vec<String>,
}

impl CommandError {
    /// A refusal with `code` alone.
    pub fn new(code: Code) -> Self {
        CommandError { code, next: None, detail: None, valid: Vec::new() }
    }

    /// An `invalid` refusal naming `detail` (usually the param).
    pub fn invalid(detail: impl Into<String>) -> Self {
        CommandError::new(Code::Invalid).detail(detail)
    }

    /// With the command or tool to use instead.
    pub fn next(mut self, next: &'static str) -> Self {
        self.next = Some(next);
        self
    }

    /// With the values the param accepts.
    pub fn valid(mut self, values: &[&str]) -> Self {
        self.valid = values.iter().map(|value| (*value).to_owned()).collect();
        self
    }

    /// With detail.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// `{"error": code, "next"?, "detail"?}`.
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "error": self.code.as_str() });
        if let Some(next) = self.next {
            out["next"] = json!(next);
        }
        if let Some(detail) = &self.detail {
            out["detail"] = json!(detail);
        }
        if !self.valid.is_empty() {
            out["valid"] = json!(self.valid);
        }
        out
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code.as_str())?;
        if let Some(detail) = &self.detail {
            write!(f, ": {detail}")?;
        }
        if !self.valid.is_empty() {
            write!(f, " (one of: {})", self.valid.join(", "))?;
        }
        if let Some(next) = self.next {
            write!(f, " (next: {next})")?;
        }
        Ok(())
    }
}

impl std::error::Error for CommandError {}

impl From<StoreError> for CommandError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Busy | StoreError::Lost => CommandError::new(Code::Busy),
            StoreError::Changed(id) => CommandError::new(Code::Conflict).detail(id.to_string()),
            StoreError::Conflict { .. } => CommandError::new(Code::Conflict).detail("selection"),
            StoreError::BuiltIn(id) => CommandError::new(Code::BuiltinReadOnly).next("theme.new").detail(id.to_string()),
            StoreError::NotFound(id) => CommandError::new(Code::NotFound).detail(id.to_string()),
            StoreError::IdExists(id) => CommandError::new(Code::IdTaken).detail(id.to_string()),
            StoreError::InUse(id) => CommandError::invalid(format!("in-use: {id}")),
            StoreError::FileName { id } => CommandError::invalid(format!("file-name: {id}")),
            StoreError::Format(errors) => errors.into(),
            StoreError::Selection(error) => CommandError::invalid(format!("selection: {error:?}")),
            StoreError::Io(error) => CommandError::invalid(format!("io: {error}")),
        }
    }
}

impl From<FormatErrors> for CommandError {
    fn from(errors: FormatErrors) -> Self {
        CommandError::invalid(errors.to_string())
    }
}

impl From<AccessError> for CommandError {
    fn from(error: AccessError) -> Self {
        CommandError::new(Code::OutsideRoots).detail(error.to_string())
    }
}
