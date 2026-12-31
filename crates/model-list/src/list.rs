//! Reading a list.

use std::collections::{HashMap, HashSet};
use std::fmt;

use serde::Deserialize;
use serde::de::IgnoredAny;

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
    /// The list is not JSON with a version and entries. The text is for people and can change.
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

/// What a list has to have. Reading it checks that the whole text is JSON.
#[derive(Deserialize)]
struct Outline {
    version: u32,
    models: Vec<IgnoredAny>,
}

impl ModelList {
    /// Reads a list. An id belongs to the first entry that follows the rules. Entries that break a
    /// rule or reuse an id go to [`ModelList::left_out`].
    pub fn read(json: &[u8]) -> Result<Self, ListError> {
        if json.len() > MAX_LIST_BYTES {
            return Err(ListError::TooLarge { bytes: json.len() });
        }
        if json.iter().copied().find(|&byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r')) != Some(b'{') {
            return Err(ListError::NotAList("the list must be a JSON object".into()));
        }
        let json = std::str::from_utf8(json).map_err(|err| ListError::NotAList(err.to_string()))?;
        let outline: Outline = serde_json::from_str(json).map_err(|err| ListError::NotAList(err.to_string()))?;
        if outline.version != VERSION {
            return Err(ListError::UnknownVersion(outline.version));
        }
        if outline.models.len() > MAX_ENTRIES {
            return Err(ListError::TooManyEntries { entries: outline.models.len() });
        }
        let models = fields(json).and_then(|fields| parts(fields.get("models")?, '['));
        let models = models.ok_or_else(|| ListError::NotAList("the entries cannot be told apart".into()))?;
        let mut list = Self::default();
        let mut ids = HashSet::new();
        for (index, value) in models.into_iter().enumerate() {
            let entry = match serde_json::from_str::<Entry>(value) {
                Ok(entry) => entry,
                Err(err) => {
                    list.left_out.push(unread_entry(index, value, &err));
                    continue;
                }
            };
            let mut reasons = entry_problems(&entry);
            if ids.contains(&entry.id) {
                reasons.push(Problem::of_entry("an earlier entry has the same id"));
            }
            if reasons.is_empty() {
                ids.insert(entry.id.clone());
                list.entries.push(entry);
            } else {
                let id = is_printable(&entry.id).then_some(entry.id);
                list.left_out.push(LeftOut { index, id, reasons });
            }
        }
        Ok(list)
    }

    /// The entry with this id.
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }
}

/// Names the files that could not be read.
fn unread_entry(index: usize, value: &str, err: &serde_json::Error) -> LeftOut {
    let fields = fields(value);
    let id = fields.as_ref().and_then(|fields| printable(fields.get("id")?));
    let files = fields.as_ref().and_then(|fields| parts(fields.get("files")?, '['));
    let in_files: Vec<Problem> = files
        .into_iter()
        .flatten()
        .take(crate::MAX_FILES)
        .enumerate()
        .filter_map(|(index, file)| {
            let err = serde_json::from_str::<ModelFile>(file).err()?;
            let fields = self::fields(file);
            let path = fields.as_ref().and_then(|fields| printable(fields.get("path")?));
            let name = path.unwrap_or_else(|| format!("file {}", index.saturating_add(1)));
            Some(Problem::of_file(&name, short(&err.to_string())))
        })
        .collect();
    let reasons = if in_files.is_empty() { vec![Problem::of_entry(short(&err.to_string()))] } else { in_files };
    LeftOut { index, id, reasons }
}

fn printable(value: &str) -> Option<String> {
    serde_json::from_str::<String>(value).ok().filter(|text| is_printable(text))
}

/// The fields of a JSON object with the text of each value, or `None` for another kind of value. The last of two fields
/// with one name counts. `json` is valid JSON.
///
/// `serde_json`'s `RawValue` would do this, but its feature `raw_value` changes how every crate in the same build reads a
/// `serde_json::Value`.
fn fields(json: &str) -> Option<HashMap<String, &str>> {
    let field = |part| {
        let mut name = serde_json::Deserializer::from_str(part).into_iter::<String>();
        let text = name.next()?.ok()?;
        let value = part.get(name.byte_offset()..)?.trim_start().strip_prefix(':')?;
        Some((text, value.trim_start()))
    };
    parts(json, '{')?.into_iter().map(field).collect()
}

/// The texts between the commas of a JSON array (`open` is `[`) or object (`{`), or `None` for another kind of value.
/// `json` is valid JSON.
fn parts(json: &str, open: char) -> Option<Vec<&str>> {
    let inside = json.trim().strip_prefix(open)?;
    let mut parts = Vec::new();
    let (mut start, mut depth) = (0_usize, 0_usize);
    let (mut in_string, mut escaped) = (false, false);
    for (at, byte) in inside.bytes().enumerate() {
        if in_string {
            in_string = escaped || byte != b'"';
            escaped = !escaped && byte == b'\\';
            continue;
        }
        let ends = depth == 0 && matches!(byte, b',' | b']' | b'}');
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => depth = depth.saturating_add(1),
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if ends {
            let part = inside.get(start..at)?.trim();
            // `[]` and `{}` have none.
            if !part.is_empty() {
                parts.push(part);
            }
            start = at.saturating_add(1);
        }
    }
    Some(parts)
}

fn is_printable(text: &str) -> bool {
    !text.is_empty() && text.len() <= 200 && text.bytes().all(|byte| byte.is_ascii_graphic())
}

/// The first 300 characters of a message, which can repeat a long value of the list, on one line.
fn short(text: &str) -> String {
    text.chars().take(300).map(|c| if c.is_control() { ' ' } else { c }).collect()
}
