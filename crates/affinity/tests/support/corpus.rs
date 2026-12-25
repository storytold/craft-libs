//! The pinned public corpus: the folder `AFFINITY_CORPUS` names, filled by
//! `scripts/fetch-affinity-corpus.sh`. Every file `corpus.tsv` lists must be there unmodified.
//! Without the variable the corpus tests are skipped, and with `AFFINITY_CORPUS_REQUIRED=1` they
//! fail instead. `craft_testkit::corpus` parses the manifest and checks the folder, with its size
//! limits on the manifest and on each file.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::OnceLock;

use craft_testkit::corpus::Manifest;

/// `sha256  name  license  url` rows. Blank lines and lines whose first character other than a
/// space or a tab is `#` are skipped.
pub const MANIFEST: &str = include_str!("corpus.tsv");

/// The variable that names the corpus folder.
pub const VAR: &str = "AFFINITY_CORPUS";

/// The rows of `manifest`, parsed by [`Manifest::parse`] under its default limits: a SHA-256, a
/// relative `/`-separated name without empty, `.` or `..` parts, listed once, and optional license
/// and URL columns. Every row here must also have a license and an `https://` URL. Several names
/// may share a digest.
pub fn rows(manifest: &str) -> Result<Manifest, String> {
    let parsed = Manifest::parse(manifest).map_err(|e| e.to_string())?;
    for entry in parsed.entries() {
        let (line, name) = (entry.line(), entry.path());
        if entry.license().is_none_or(|license| license.trim().is_empty()) {
            return Err(format!("line {line}: {name}: no license"));
        }
        let url = entry.url().unwrap_or_default();
        if !url.starts_with("https://") || url.len() == "https://".len() {
            return Err(format!("line {line}: {name}: the URL must use https: {url:?}"));
        }
    }
    Ok(parsed)
}

fn manifest() -> &'static Manifest {
    static PARSED: OnceLock<Manifest> = OnceLock::new();
    PARSED.get_or_init(|| rows(MANIFEST).unwrap_or_else(|e| panic!("malformed corpus.tsv: {e}")))
}

/// The names of the pinned files.
pub fn names() -> impl Iterator<Item = &'static str> {
    manifest().names()
}

/// The corpus folder after every listed file has been checked, or `None` when `AFFINITY_CORPUS`
/// is unset.
pub fn pinned() -> Option<PathBuf> {
    let dir = craft_testkit::corpus::pinned(Some(VAR), MANIFEST)?;
    let count = names().filter(|name| name.ends_with(".af")).count();
    assert!(count >= 4, "the pinned manifest must include the four Affinity 3 .af fixtures");
    Some(dir)
}
