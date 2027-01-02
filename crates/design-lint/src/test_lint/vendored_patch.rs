//! `vendor/stale-hash`: a file of a vendored copy whose SHA-256 is not the one that the copy's `SOURCE.json` records.
//! `vendor/unlisted-patch`: a patched file of a vendored copy that the copy's `README.craft.md` does not name.
//!
//! `SOURCE.json` has the hash of each file in the package and the one here. The README tells a reader which files differ.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Component, Path};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{STALE_HASH, UNLISTED_PATCH};
use crate::Error;
use crate::report::Finding;
use crate::time_bounds::read_source;

const README: &str = "README.craft.md";
const SOURCES: &str = "SOURCE.json";

/// The findings of the copies in the folders of `<root>/vendor` that have a `SOURCE.json`. Only a copy that also has a
/// `README.craft.md` is checked for patched files that the README does not name.
pub(super) fn check(root: &Path) -> Result<Vec<Finding>, Error> {
    let vendor = root.join("vendor");
    let io_error = |source| Error::Io { path: vendor.clone(), source };
    let entries = match std::fs::read_dir(&vendor) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_error(e)),
    };
    let mut copies: Vec<_> = entries.map(|entry| entry.map(|entry| entry.file_name())).collect::<io::Result<_>>().map_err(io_error)?;
    copies.sort();
    let mut findings = Vec::new();
    for copy in copies {
        let folder = Path::new("vendor").join(copy);
        let (readme, sources) = (folder.join(README), folder.join(SOURCES));
        let mut add = |path: &Path, found: Vec<Finding>| {
            findings.extend(found.into_iter().map(|finding| Finding { path: path.to_owned(), ..finding }));
        };
        if !root.join(&sources).is_file() {
            continue;
        }
        let sources_text = match read(root, &sources)? {
            Some(Ok(text)) => text,
            Some(Err(finding)) => {
                add(&sources, vec![finding]);
                continue;
            }
            None => continue,
        };
        let Some(files) = listed_files(&sources_text).filter(|files| !files.is_empty()) else {
            let message = format!("this {SOURCES} has no list of `files` that can be read");
            add(&sources, vec![Finding::new(STALE_HASH, 1, 1, 1, message)]);
            continue;
        };
        add(&sources, stale(&root.join(&folder), &files)?);
        if !root.join(&readme).is_file() {
            continue;
        }
        match read(root, &readme)? {
            Some(Ok(text)) => add(&readme, unlisted(&text, &files)),
            Some(Err(finding)) => add(&readme, vec![finding]),
            None => {}
        }
    }
    Ok(findings)
}

/// A finding for each entry that does not have the hash of its file in `folder`.
fn stale(folder: &Path, files: &[(usize, Value)]) -> Result<Vec<Finding>, Error> {
    let report = |line: usize, message: String| Finding::new(STALE_HASH, line, 1, line, message);
    let folder = std::fs::canonicalize(folder).map_err(|source| Error::Io { path: folder.to_owned(), source })?;
    let mut findings = Vec::new();
    for (line, file) in files {
        let Some(name) = text(file, "path") else {
            findings.push(report(*line, "an entry of `files` has no `path`".to_owned()));
            continue;
        };
        let message = match text(file, "sha256") {
            None => format!("the entry of `{name}` has no `sha256`, the hash of the file here"),
            Some(_) if !Path::new(name).components().all(|part| matches!(part, Component::Normal(_))) => {
                format!("`{name}` is not a path below the folder of this copy")
            }
            Some(recorded) => match hash_of(&folder, name)? {
                Some(here) if here == recorded => continue,
                Some(here) => format!("the SHA-256 of `{name}` is {here}, and its entry has another `sha256`; record the hash of the file here"),
                None => format!("`{name}` is not a file of this copy; remove its entry or restore the file"),
            },
        };
        findings.push(report(*line, message));
    }
    Ok(findings)
}

/// The SHA-256 of the file `name` in lowercase hex, or `None` when `folder` has no such file. `folder` is a path
/// from `std::fs::canonicalize`, whose form on Windows does not depend on the length of the path. A link to a file outside it is not a file of the folder.
fn hash_of(folder: &Path, name: &str) -> Result<Option<String>, Error> {
    use ErrorKind::{InvalidFilename, InvalidInput, NotADirectory, NotFound};
    let path = folder.join(name);
    let io_error = |source| Error::Io { path: path.clone(), source };
    let real = match std::fs::canonicalize(&path) {
        Ok(real) => real,
        Err(e) if matches!(e.kind(), NotFound | NotADirectory | InvalidFilename | InvalidInput) => return Ok(None),
        Err(e) => return Err(io_error(e)),
    };
    if !real.starts_with(folder) || !std::fs::metadata(&real).map_err(io_error)?.is_file() {
        return Ok(None);
    }
    let mut hasher = Sha256::new();
    File::open(&real).and_then(|mut file| io::copy(&mut file, &mut hasher)).map_err(io_error)?;
    Ok(Some(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()))
}

/// The entries of `files` in the text of a `SOURCE.json`, each with the line of its `path`. The line is 1 for an entry
/// without a `path`.
fn listed_files(sources: &str) -> Option<Vec<(usize, Value)>> {
    let Value::Array(files) = serde_json::from_str::<Value>(sources).ok()?.get_mut("files")?.take() else { return None };
    let list = values_of(sources, "files").find(|(_, value)| value.starts_with('['));
    let (first, list) = list.unwrap_or((1, sources));
    // The entries and the lines have the same order, so one pass over the text finds all of them.
    let mut paths = values_of(list, "path").filter_map(|(line, value)| {
        let path = serde_json::Deserializer::from_str(value).into_iter::<String>().next()?.ok()?;
        Some((first + line - 1, path))
    });
    let mut line_of = |file: &Value| {
        let name = text(file, "path")?;
        paths.find(|(_, path)| path == name).map(|(line, _)| line)
    };
    Some(files.into_iter().map(|file| (line_of(&file).unwrap_or(1), file)).collect())
}

/// The line of each `key` in the text of a JSON file, and the text from its value on.
fn values_of<'a>(json: &'a str, key: &str) -> impl Iterator<Item = (usize, &'a str)> {
    let mut parts = json.split_inclusive(&format!("\"{key}\"")).map(str::len).collect::<Vec<_>>().into_iter();
    let (mut line, mut at) = (1, 0);
    std::iter::from_fn(move || {
        let end = at + parts.next()?;
        line += json.get(at..end)?.matches('\n').count();
        at = end;
        Some((line, json.get(end..)?))
    })
    .filter_map(|(line, rest)| Some((line, rest.trim_start().strip_prefix(':')?.trim_start())))
}

/// The text that an entry has under `key`.
fn text<'a>(file: &'a Value, key: &str) -> Option<&'a str> {
    file.get(key).and_then(Value::as_str)
}

/// The text of a file below `root`, or `None` when it does not exist.
fn read(root: &Path, file: &Path) -> Result<Option<Result<String, Finding>>, Error> {
    let path = root.join(file);
    match read_source(&path, "vendored copy's record") {
        Ok(text) => Ok(Some(text)),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(source) => Err(Error::Io { path, source }),
    }
}

/// A finding for each patched file that the README does not name.
fn unlisted(readme: &str, files: &[(usize, Value)]) -> Vec<Finding> {
    // A README that lists the patched files before its first section is complete there. Another one names them in its text.
    let intro = readme.split("\n## ").next().unwrap_or(readme);
    let listed = ["The patched file is", "The patched files are"].iter().find_map(|start| intro.find(start));
    let (line, names) = match listed {
        Some(at) => (intro.get(..at).unwrap_or_default().matches('\n').count() + 1, named_files(intro)),
        None => (1, named_files(readme)),
    };
    let unnamed = patched_files(files).filter(|file| !names.iter().any(|name| names_file(name, file)));
    let report = |file: String| {
        let message = format!("{SOURCES} records a local change to `{file}`, and this README does not name that file; add it to the patched files");
        Finding::new(UNLISTED_PATCH, line, 1, line, message)
    };
    unnamed.map(report).collect()
}

/// The files whose hash here differs from the one in the package. A new file has no hash in the package.
fn patched_files(files: &[(usize, Value)]) -> impl Iterator<Item = String> {
    files.iter().filter_map(|(_, file)| {
        let source = text(file, "source_sha256").or_else(|| text(file, "upstream_sha256"))?;
        text(file, "path").filter(|_| text(file, "sha256").is_some_and(|here| here != source)).map(str::to_owned)
    })
}

/// The names between backticks, with `{a,b}` written out.
fn named_files(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for span in text.split('`').skip(1).step_by(2) {
        // A name can be broken over two lines.
        let span: String = span.split_whitespace().collect();
        match span.split_once('{').and_then(|(start, rest)| Some((start, rest.split_once('}')?))) {
            Some((start, (choices, end))) => names.extend(choices.split(',').map(|choice| format!("{start}{choice}{end}"))),
            None => {
                names.insert(span);
            }
        }
    }
    names
}

/// Whether `name` is the path of `file`, or the end of it after a `/`. One `*` in the name stands for any text.
fn names_file(name: &str, file: &str) -> bool {
    let ends = |path: &str, end: &str| path.strip_suffix(end).is_some_and(|start| start.is_empty() || start.ends_with('/'));
    match name.split_once('*') {
        // `*.rs` alone names no file.
        Some((start, end)) if start.contains('/') && !end.contains('*') => {
            file.strip_suffix(end).is_some_and(|front| front.match_indices(start).any(|(at, _)| at == 0 || front[..at].ends_with('/')))
        }
        Some(_) => false,
        None => !name.is_empty() && ends(file, name),
    }
}

#[cfg(test)]
mod tests {
    use super::{listed_files, named_files, names_file, unlisted};

    /// The files that an entry with other hashes gives, and the line of the finding.
    fn found(readme: &str) -> Vec<(usize, String)> {
        let sources = r#"{ "files": [
            { "path": "Cargo.lock", "source_sha256": "a", "sha256": "a" },
            { "path": "src/tree/mod.rs", "source_sha256": "a", "sha256": "b" },
            { "path": "src/tree/filter.rs", "upstream_sha256": "a", "sha256": "b" },
            { "path": "src/new.rs", "source_sha256": null, "sha256": "b" }
        ] }"#;
        let file = |message: &str| message.split('`').nth(1).unwrap_or_default().to_owned();
        let files = listed_files(sources).expect("the record has a list");
        unlisted(readme, &files).into_iter().map(|finding| (finding.line, file(&finding.message))).collect()
    }

    #[test]
    fn the_list_at_the_top_names_each_patched_file() {
        let table = "\n## Local changes\n\n`src/tree/mod.rs` and `src/tree/filter.rs`\n";
        let readme = |list: &str| format!("# Copy\n\n{list}\n{table}");
        assert_eq!(found(&readme("The patched files are `src/tree/mod.rs` and `src/tree/filter.rs`.")), []);
        assert_eq!(found(&readme("The patched file is `src/tree/mod.rs`.")), [(3, "src/tree/filter.rs".to_owned())]);
        assert_eq!(found(&readme("The patches are listed below.")), []);
        assert_eq!(found("# Copy\n"), [(1, "src/tree/mod.rs".to_owned()), (1, "src/tree/filter.rs".to_owned())]);
    }

    #[test]
    fn a_name_can_be_the_end_of_a_path_and_have_choices() {
        let names = named_files("`tree/{mod,filter}.rs` in `src`, not mod.rs, and `src/a/\nb.rs`");
        assert_eq!(names.iter().map(String::as_str).collect::<Vec<_>>(), ["src", "src/a/b.rs", "tree/filter.rs", "tree/mod.rs"]);
        assert!(names_file("tree/mod.rs", "src/tree/mod.rs"));
        assert!(!names_file("ree/mod.rs", "src/tree/mod.rs"));
        assert!(!names_file("src/mod.rs", "src/tree/mod.rs"));
        assert!(names_file("src/snapshots/a__*.snap", "src/snapshots/a__one.snap"));
        assert!(!names_file("src/snapshots/a__*.snap", "src/snapshots/b__one.snap"));
        assert!(!names_file("*.rs", "src/tree/mod.rs"));
    }
}
