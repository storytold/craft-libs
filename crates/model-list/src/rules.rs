//! The rules that need no connection: those of the reader for one entry, and those for a list that is
//! published.

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::entry::{Entry, Format, License, ModelFile, Source, State};
use crate::list::ModelList;

/// The most files that a model can have.
pub const MAX_FILES: usize = 64;

/// The largest file that an entry can name: 1 TiB.
pub const MAX_FILE_BYTES: u64 = 1 << 40;

/// The longest text in a field.
const MAX_TEXT: usize = 2000;

/// The most items in a list inside an entry, such as its jobs or limits.
const MAX_ITEMS: usize = 300;

/// The most entries of a published list. `.github/workflows/model-list.yml` starts one job for each
/// entry, and GitHub Actions starts at most 256 from one matrix.
const MAX_PUBLISHED: usize = 256;

/// The job types that a published entry can name.
const JOBS: &[&str] = &["segment", "remove-background", "upscale"];

/// The SHA-256 of no bytes, which a failed download can leave in an entry.
const SHA256_OF_NOTHING: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// One thing that is wrong with an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Problem {
    /// The file that it is about, or `None` when it is about the entry.
    pub file: Option<String>,
    /// What is wrong.
    pub text: String,
}

impl Problem {
    pub(crate) fn of_entry(text: impl Into<String>) -> Self {
        Self { file: None, text: text.into() }
    }

    /// A path can come from a list that breaks every rule, so only its first 200 characters are kept,
    /// on one line.
    pub(crate) fn of_file(file: &str, text: impl Into<String>) -> Self {
        let file = file.chars().take(200).map(|c| if c.is_control() { ' ' } else { c }).collect();
        Self { file: Some(file), text: text.into() }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.file {
            Some(file) => write!(f, "{file}: {}", self.text),
            None => f.write_str(&self.text),
        }
    }
}

/// An engine that is shipped, and the formats that it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::exhaustive_structs)]
pub struct Engine<'a> {
    /// The name that entries use.
    pub name: &'a str,
    /// The formats of the files that it reads.
    pub formats: &'a [Format],
}

/// What is wrong with a list that is to be published, each with the id of its entry. `engines` are
/// the engines that are shipped.
///
/// These rules are for the people who write the list. A program that reads a newer list does not
/// apply them, because a newer list can name jobs and engines that the program does not know.
pub fn list_problems(list: &ModelList, engines: &[Engine<'_>]) -> Vec<(String, Problem)> {
    let mut found = Vec::new();
    for left_out in &list.left_out {
        found.extend(left_out.reasons.iter().map(|reason| (left_out.label(), reason.clone())));
    }
    if list.entries.len() > MAX_PUBLISHED {
        let text = format!("the list has {} entries, and its check in CI has a job for each of at most {MAX_PUBLISHED}", list.entries.len());
        found.push(("list".into(), Problem::of_entry(text)));
    }
    let mut names = HashSet::new();
    let mut addresses: HashMap<&str, &ModelFile> = HashMap::new();
    for entry in &list.entries {
        let mut add = |problem| found.push((entry.id.clone(), problem));
        if !names.insert(entry.name.to_lowercase()) {
            add(Problem::of_entry(format!("an earlier entry has the same name `{}`", entry.name)));
        }
        for job in entry.jobs.iter().filter(|job| !JOBS.contains(&job.as_str())) {
            add(Problem::of_entry(format!("`{job}` is no known job type")));
        }
        for file in &entry.files {
            for address in std::iter::once(file.address.as_str()).chain(file.second_address.as_deref()) {
                let first = addresses.entry(address).or_insert(file);
                if (first.bytes, &first.sha256) != (file.bytes, &file.sha256) {
                    add(Problem::of_file(&file.path, "the same address has another size or SHA-256"));
                }
            }
        }
        if entry.state == State::Shown {
            shown_problems(entry, engines).into_iter().for_each(add);
        }
    }
    found
}

/// What an entry still needs before it can be shown.
fn shown_problems(entry: &Entry, engines: &[Engine<'_>]) -> Vec<Problem> {
    let mut found: Vec<Problem> = entry
        .missing_checks()
        .iter()
        .map(|check| Problem::of_entry(format!("it is shown, and the check `{}` has not passed for its revision", check.name())))
        .collect();
    if entry.memory.is_empty() {
        found.push(Problem::of_entry("it is shown without measured memory"));
    }
    match engines.iter().find(|engine| engine.name == entry.engine) {
        None => found.push(Problem::of_entry(format!("it is shown, and no engine that is shipped has the name `{}`", entry.engine))),
        Some(engine) => {
            for file in entry.files.iter().filter(|file| !engine.formats.contains(&file.format)) {
                found.push(Problem::of_file(&file.path, format!("the engine `{}` does not read {}", engine.name, file.format.name())));
            }
        }
    }
    found
}

/// What the reader has against an entry.
pub(crate) fn entry_problems(entry: &Entry) -> Vec<Problem> {
    let mut found = Vec::new();
    let mut need = |holds: bool, text: &str| {
        if !holds {
            found.push(Problem::of_entry(text));
        }
    };
    need(is_name(&entry.id), "`id` needs 1 to 64 lowercase letters, digits, `-` or `.`, with a letter or digit at both ends");
    need(is_text(&entry.name), "`name` is empty, too long or has control characters");
    need(is_text(&entry.maker.name), "`maker` has no usable name");
    need(is_name(&entry.engine), "`engine` is no usable name");
    need((1..=MAX_ITEMS).contains(&entry.jobs.len()), "`jobs` is empty or too long");
    need(entry.jobs.iter().all(|job| is_name(job)), "`jobs` has a name that is not usable");
    need(entry.memory.len() <= MAX_ITEMS, "`memory` is too long");
    need(entry.memory.iter().all(|memory| memory.bytes > 0 && is_text(&memory.on)), "`memory` has a measurement without a size or a description");
    need(entry.passed.len() <= MAX_ITEMS, "`passed` is too long");
    need(entry.passed.iter().all(|passed| is_name(passed.check.name())), "`passed` has a check without a usable name");
    need(entry.passed.iter().all(|passed| is_revision(&passed.revision)), "`passed` has a check without a full revision");
    source_problems(&entry.source, "source", &mut found);
    license_problems(&entry.license, "license", &mut found);
    if let Some(converted) = &entry.converted {
        if !is_text(&converted.by) {
            found.push(Problem::of_entry("`converted` does not name who converted the files"));
        }
        if converted.original.source == entry.source {
            found.push(Problem::of_entry("`converted` names the entry's own files as the original"));
        }
        source_problems(&converted.original.source, "converted.original.source", &mut found);
        license_problems(&converted.original.license, "converted.original.license", &mut found);
    }
    files_problems(entry, &mut found);
    found
}

fn source_problems(source: &Source, field: &str, found: &mut Vec<Problem>) {
    match source {
        Source::HuggingFace { repository, revision } => {
            let part = |part: &str| !part.starts_with('.') && part.len() <= 96 && is_plain(part);
            if !repository.split_once('/').is_some_and(|(owner, name)| part(owner) && part(name)) {
                found.push(Problem::of_entry(format!("`{field}.repository` is not `owner/name`")));
            }
            if !is_revision(revision) {
                found.push(Problem::of_entry(format!("`{field}.revision` is not a full commit id of 40 lowercase hexadecimal digits")));
            }
        }
    }
}

fn license_problems(license: &License, field: &str, found: &mut Vec<Problem>) {
    let mut need = |holds: bool, text: &str| {
        if !holds {
            found.push(Problem::of_entry(format!("`{field}` {text}")));
        }
    };
    need(is_text(&license.name), "has no usable name");
    need(https_host(&license.text.address).is_some(), "has a text without an https address");
    need(is_sha256(&license.text.sha256), "has a text without a SHA-256 of 64 lowercase hexadecimal digits");
    need(license.limits.len() <= MAX_ITEMS && license.limits.iter().all(|limit| is_text(limit)), "has a limit that is empty or too long");
    let countries = &license.excluded_countries;
    let is_code = |code: &String| code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_uppercase());
    need(countries.len() <= MAX_ITEMS && countries.iter().all(is_code), "excludes a country without a two-letter code in capitals");
}

fn files_problems(entry: &Entry, found: &mut Vec<Problem>) {
    if !(1..=MAX_FILES).contains(&entry.files.len()) {
        found.push(Problem::of_entry(format!("it has {} files, and 1 to {MAX_FILES} are allowed", entry.files.len())));
        return;
    }
    // Two names that differ only in capitals are one file on Windows and macOS.
    let paths: Vec<String> = entry.files.iter().map(|file| file.path.to_ascii_lowercase()).collect();
    for (index, (file, path)) in entry.files.iter().zip(&paths).enumerate() {
        let mut need = |holds: bool, text: String| {
            if !holds {
                found.push(Problem::of_file(&file.path, text));
            }
        };
        need(is_safe_path(&file.path), "the path is not a plain relative path that every system can store".into());
        need(!paths.iter().take(index).any(|other| other == path), "the path is there twice".into());
        need(!paths.iter().any(|other| is_inside(other, path)), "the path is a file and a folder".into());
        need((1..=MAX_FILE_BYTES).contains(&file.bytes), format!("the size {} is not between 1 and {MAX_FILE_BYTES}", file.bytes));
        need(is_sha256(&file.sha256), "the SHA-256 is not that of a file, as 64 lowercase hexadecimal digits".into());
        need(file.address == entry.source.address(&file.path), "the address is not the one of the entry's source, revision and path".into());
        if let Some(second) = &file.second_address {
            need(!entry.account_needed, "a file that needs an account cannot have a second address".into());
            let host = https_host(second);
            need(host.is_some(), "the second address is not a plain https address".into());
            // The revision has a place of its own there, so a folder of the repository can have any name.
            if host == Some("huggingface.co") {
                let path = second.strip_prefix("https://huggingface.co/").unwrap_or_default();
                let mut parts = path.split(['?', '#']).next().unwrap_or_default().split('/').skip(2);
                let pinned = parts.next() == Some("resolve") && parts.next().is_some_and(is_revision);
                need(pinned, "the second address on huggingface.co needs a full commit id after `/resolve/`".into());
            } else {
                need(!follows_a_branch(second), "the second address follows a branch or the latest release".into());
            }
            need(*second != file.address, "the second address is the first one".into());
        }
    }
}

/// Whether the address has a part that names a moving version instead of an exact one.
fn follows_a_branch(address: &str) -> bool {
    let path = address.split(['?', '#']).next().unwrap_or_default();
    path.split('/').any(|part| ["main", "master", "head", "latest"].iter().any(|moving| part.eq_ignore_ascii_case(moving)))
}

fn is_inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// The host of a plain https address that has no dot segments in its path.
fn https_host(address: &str) -> Option<&str> {
    if address.len() > MAX_TEXT || !address.bytes().all(|byte| byte.is_ascii_graphic() && byte != b'\\') {
        return None;
    }
    let rest = address.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let path = rest.strip_prefix(host)?.split(['?', '#']).next()?;
    // The client removes these segments before sending the request.
    let has_dot_segment = path.split('/').any(|part| [".", "..", "%2e", ".%2e", "%2e.", "%2e%2e"].iter().any(|dot| part.eq_ignore_ascii_case(dot)));
    (!has_dot_segment && host.contains('.') && host.split('.').all(is_host_part)).then_some(host)
}

fn is_host_part(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn is_name(text: &str) -> bool {
    let end = |byte: Option<&u8>| byte.is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    let bytes = text.as_bytes();
    let known = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.');
    bytes.len() <= 64 && end(bytes.first()) && end(bytes.last()) && bytes.iter().all(known)
}

fn is_text(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_TEXT && !text.chars().any(char::is_control)
}

fn is_hex(text: &str, digits: usize) -> bool {
    text.len() == digits && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_revision(text: &str) -> bool {
    is_hex(text, 40)
}

fn is_sha256(text: &str) -> bool {
    is_hex(text, 64) && text != SHA256_OF_NOTHING && text.bytes().any(|byte| byte != b'0')
}

/// Letters, digits, `.`, `_` and `-`, which mean themselves in an address and in a file name.
fn is_plain(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Whether every system can store a file under `path` inside a folder, and nowhere else.
fn is_safe_path(path: &str) -> bool {
    path.len() <= 200 && path.split('/').all(|part| is_plain(part) && !part.starts_with('.') && !part.ends_with('.') && !is_device(part))
}

/// Whether Windows takes the name for a device, with any ending.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    let numbered = |device: &str| stem.strip_prefix(device).is_some_and(|rest| matches!(rest.as_bytes(), [b'0'..=b'9']));
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}
