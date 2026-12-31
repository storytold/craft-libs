//! Reading a list.

use std::fmt;

use serde::Deserialize;
use serde_json::Value;

use crate::entry::{Entry, ModelFile};
use crate::rules::{Problem, entry_problems};

/// The version of the format that this crate reads. A list with new fields keeps the version. A list
/// that an older program would read wrongly gets a higher one.
pub const VERSION: u32 = 1;

/// The largest list that is read.
pub const MAX_LIST_BYTES: usize = 4 << 20;

/// The most entries that a list can have.
pub const MAX_ENTRIES: usize = 2000;

/// A list as it was read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelList {
    /// The entries that follow the rules, in the order of the list.
    pub entries: Vec<Entry>,
    /// The entries that do not, with their reasons.
    pub left_out: Vec<LeftOut>,
}

/// An entry that was left out.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LeftOut {
    /// Its place in the list, from 0.
    pub index: usize,
    /// Its id, when it has one that can be printed.
    pub id: Option<String>,
    /// Why it was left out. There is at least one reason.
    pub reasons: Vec<Problem>,
}

impl LeftOut {
    /// The id, or the place in the list for an entry without a usable one.
    pub fn label(&self) -> String {
        self.id.clone().unwrap_or_else(|| format!("entry {}", self.index.saturating_add(1)))
    }
}

/// Why a whole list could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ListError {
    /// The list is larger than [`MAX_LIST_BYTES`].
    TooLarge {
        /// The size of the list.
        bytes: usize,
    },
    /// The list has more than [`MAX_ENTRIES`] entries.
    TooManyEntries {
        /// The number of entries.
        entries: usize,
    },
    /// The list is not JSON with a version and entries.
    NotAList(String),
    /// The list has a version that this crate cannot read.
    UnknownVersion(u32),
}

impl fmt::Display for ListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { bytes } => write!(f, "the model list has {bytes} bytes, more than {MAX_LIST_BYTES}"),
            Self::TooManyEntries { entries } => write!(f, "the model list has {entries} entries, more than {MAX_ENTRIES}"),
            Self::NotAList(why) => write!(f, "this is not a model list: {why}"),
            Self::UnknownVersion(version) => write!(f, "the model list has version {version}, and this program reads version {VERSION}"),
        }
    }
}

impl std::error::Error for ListError {}

#[derive(Deserialize)]
struct RawList {
    version: u32,
    models: Vec<Value>,
}

impl ModelList {
    /// Reads a list. An entry that breaks a rule goes to [`ModelList::left_out`], and so does one
    /// whose id an earlier entry already has.
    pub fn read(json: &[u8]) -> Result<Self, ListError> {
        if json.len() > MAX_LIST_BYTES {
            return Err(ListError::TooLarge { bytes: json.len() });
        }
        let raw: RawList = serde_json::from_slice(json).map_err(|err| ListError::NotAList(err.to_string()))?;
        if raw.version != VERSION {
            return Err(ListError::UnknownVersion(raw.version));
        }
        if raw.models.len() > MAX_ENTRIES {
            return Err(ListError::TooManyEntries { entries: raw.models.len() });
        }
        let mut list = Self::default();
        let mut ids = std::collections::HashSet::new();
        for (index, value) in raw.models.into_iter().enumerate() {
            let read = Entry::deserialize(&value).map_err(|err| parse_problems(&value, &err)).and_then(|entry| {
                let mut problems = entry_problems(&entry);
                if ids.contains(&entry.id) {
                    problems.push(Problem::of_entry("an earlier entry has the same id"));
                }
                if problems.is_empty() { Ok(entry) } else { Err(problems) }
            });
            match read {
                Ok(entry) => {
                    ids.insert(entry.id.clone());
                    list.entries.push(entry);
                }
                Err(reasons) => list.left_out.push(LeftOut { index, id: printable_id(&value), reasons }),
            }
        }
        Ok(list)
    }

    /// The entry with this id.
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }
}

/// Why `value` is no entry. An error in a file names the file, which the error of the whole entry
/// does not.
fn parse_problems(value: &Value, err: &serde_json::Error) -> Vec<Problem> {
    let files = value.get("files").and_then(Value::as_array).into_iter().flatten().take(crate::MAX_FILES);
    let in_files: Vec<Problem> = files
        .enumerate()
        .filter_map(|(index, file)| {
            let err = ModelFile::deserialize(file).err()?;
            let path = file.get("path").and_then(Value::as_str).filter(|path| is_printable(path));
            let name = path.map_or_else(|| format!("file {}", index.saturating_add(1)), str::to_owned);
            Some(Problem::of_file(&name, short(&err.to_string())))
        })
        .collect();
    if in_files.is_empty() { vec![Problem::of_entry(short(&err.to_string()))] } else { in_files }
}

fn printable_id(value: &Value) -> Option<String> {
    value.get("id").and_then(Value::as_str).filter(|id| is_printable(id)).map(str::to_owned)
}

fn is_printable(text: &str) -> bool {
    !text.is_empty() && text.len() <= 200 && text.bytes().all(|byte| byte.is_ascii_graphic())
}

/// The first 300 characters of a message, which can repeat a long value of the list, on one line.
fn short(text: &str) -> String {
    text.chars().take(300).map(|c| if c.is_control() { ' ' } else { c }).collect()
}
