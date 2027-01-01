//! `vendor/unlisted-patch`: a patched file of a vendored copy that the copy's `README.craft.md` does not name.
//!
//! `SOURCE.json` has the hash of each file in the package and the one here. The README tells a reader which files differ.

use std::collections::BTreeSet;
use std::io::{self, ErrorKind};
use std::path::Path;

use serde_json::Value;

use super::UNLISTED_PATCH;
use crate::Error;
use crate::report::Finding;
use crate::time_bounds::read_source;

const README: &str = "README.craft.md";
const SOURCES: &str = "SOURCE.json";

/// The findings of the copies in the folders of `<root>/vendor` that have both files.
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
        if !root.join(&readme).is_file() || !root.join(&sources).is_file() {
            continue;
        }
        let (Some(readme_text), Some(sources_text)) = (read(root, &readme)?, read(root, &sources)?) else { continue };
        let (path, found) = match (readme_text, sources_text) {
            (Ok(readme_text), Ok(sources_text)) => (readme, unlisted(&readme_text, &sources_text)),
            (Err(finding), _) => (readme, vec![finding]),
            (_, Err(finding)) => (sources, vec![finding]),
        };
        findings.extend(found.into_iter().map(|finding| Finding { path: path.clone(), ..finding }));
    }
    Ok(findings)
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
fn unlisted(readme: &str, sources: &str) -> Vec<Finding> {
    // A README that lists the patched files before its first section is complete there. Another one names them in its text.
    let intro = readme.split("\n## ").next().unwrap_or(readme);
    let listed = ["The patched file is", "The patched files are"].iter().find_map(|start| intro.find(start));
    let (line, names) = match listed {
        Some(at) => (intro.get(..at).unwrap_or_default().matches('\n').count() + 1, named_files(intro)),
        None => (1, named_files(readme)),
    };
    let Some(patched) = patched_files(sources) else {
        return vec![Finding::new(UNLISTED_PATCH, 1, 1, 1, format!("the {SOURCES} beside this README has no list of `files` that can be read"))];
    };
    let unnamed = patched.into_iter().filter(|file| !names.iter().any(|name| names_file(name, file)));
    let report = |file: String| {
        let message = format!("{SOURCES} records a local change to `{file}`, and this README does not name that file; add it to the patched files");
        Finding::new(UNLISTED_PATCH, line, 1, line, message)
    };
    unnamed.map(report).collect()
}

/// The files whose hash here differs from the one in the package. A new file has no hash in the package.
fn patched_files(sources: &str) -> Option<Vec<String>> {
    let sources = serde_json::from_str::<Value>(sources).ok()?;
    let files = sources.get("files")?.as_array()?;
    let text = |file: &Value, key: &str| file.get(key).and_then(Value::as_str).map(str::to_owned);
    let patched = |file: &Value| {
        let source = text(file, "source_sha256").or_else(|| text(file, "upstream_sha256"))?;
        text(file, "path").filter(|_| text(file, "sha256").is_some_and(|here| here != source))
    };
    Some(files.iter().filter_map(patched).collect())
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
    use super::{named_files, names_file, unlisted};

    /// The files that an entry with other hashes gives, and the line of the finding.
    fn found(readme: &str) -> Vec<(usize, String)> {
        let sources = r#"{ "files": [
            { "path": "Cargo.lock", "source_sha256": "a", "sha256": "a" },
            { "path": "src/tree/mod.rs", "source_sha256": "a", "sha256": "b" },
            { "path": "src/tree/filter.rs", "upstream_sha256": "a", "sha256": "b" },
            { "path": "src/new.rs", "source_sha256": null, "sha256": "b" }
        ] }"#;
        let file = |message: &str| message.split('`').nth(1).unwrap_or_default().to_owned();
        unlisted(readme, sources).into_iter().map(|finding| (finding.line, file(&finding.message))).collect()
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
