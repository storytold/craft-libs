//! Schema migrations and import of older per-app settings files.

use std::path::PathBuf;

use toml_edit::DocumentMut;

use crate::document::{schema_version, set_schema_version};
use crate::error::{MigrateError, SectionError};
use crate::{Settings, SettingsFiles};

/// What [`upgrade`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upgrade {
    /// Already at the current version, or no `schema_version` key (treated as current).
    Current,
    /// Upgraded step by step from this older version.
    Migrated {
        /// The schema version the document had.
        from: u32,
    },
    /// Written by a newer build; the document was left alone.
    Newer {
        /// The schema version the document has.
        file: u32,
    },
}

/// Brings `doc` up to [`Settings::SCHEMA_VERSION`] by calling [`Settings::migrate`] once per step.
///
/// A missing `schema_version` means a hand-written file; it is taken as current and the key is
/// added. A failed step leaves the document as that step left it; callers must not save it.
pub fn upgrade<T: Settings>(doc: &mut DocumentMut) -> Result<Upgrade, MigrateError> {
    let target = T::SCHEMA_VERSION;
    let Some(file) = schema_version(doc) else {
        set_schema_version(doc, target);
        return Ok(Upgrade::Current);
    };
    if file > target {
        return Ok(Upgrade::Newer { file });
    }
    if file == target {
        return Ok(Upgrade::Current);
    }
    for step in file..target {
        T::migrate(step, doc)?;
        set_schema_version(doc, step + 1);
    }
    Ok(Upgrade::Migrated { from: file })
}

/// One import from the older settings files an application used before `config.toml`.
///
/// The application parses it with its own code, so this crate needs no JSON or RON support.
/// The files are read, never renamed or removed, so an older build keeps working after a rollback.
pub struct LegacyFile<T> {
    /// Where the old files live on this platform; the import applies when one of them reads.
    pub paths: Vec<PathBuf>,
    /// Parses one slot per path, in declaration order, into the current settings type. The list names the values the
    /// parse replaced with defaults (`section` holds the key path, e.g. `interface.uiScale`); the
    /// store reports them in [`LoadReport::section_errors`](crate::LoadReport::section_errors), the
    /// same place a `config.toml` load puts its own. An `Err` means the import is unusable and the
    /// next legacy import is tried.
    pub parse: ParseLegacy<T>,
}

/// One ordered legacy path: raw bytes, absence, or a borrowed read error.
pub type LegacyInput<'a> = Result<Option<&'a [u8]>, &'a std::io::Error>;

/// Parses ordered byte, missing-path or read-error slots independently, preserving sibling successes.
/// Returns the imported value and section diagnostics, or why no import is possible.
pub type ParseLegacy<T> = for<'a> fn(&[LegacyInput<'a>]) -> Result<(T, Vec<SectionError>), String>;

/// A legacy file that parsed: its value, the values reset to defaults, and where it was.
pub type Imported<T> = (T, Vec<SectionError>, PathBuf);

impl<T> std::fmt::Debug for LegacyFile<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LegacyFile").field("paths", &self.paths).finish_non_exhaustive()
    }
}

/// Tries each legacy import in order through the store's `files`, using literal supplied paths
/// (including browser keys). Every path keeps its slot, even on absence or read failure.
/// Returns the first import that parses and has a successful read, with its section diagnostics
/// and first readable path. Failed entries append diagnostics to `errors`, even if none imports.
/// Legacy files are read, never renamed or removed.
pub fn import_legacy<T>(files: &dyn SettingsFiles, legacy: &[LegacyFile<T>], errors: &mut Vec<SectionError>) -> Option<Imported<T>> {
    for entry in legacy {
        let reads: Vec<_> = entry.paths.iter().map(|path| files.read_bytes(path)).collect();
        if reads.iter().all(|read| matches!(read, Ok(None))) {
            continue;
        }
        let inputs: Vec<LegacyInput<'_>> = reads.iter().map(|read| read.as_ref().map(|bytes| bytes.as_deref())).collect();
        let first_read = reads.iter().position(|read| matches!(read, Ok(Some(_))));
        match (entry.parse)(&inputs) {
            Ok((value, sections)) => {
                if let Some(index) = first_read {
                    return Some((value, sections, entry.paths[index].clone()));
                }
                errors.extend(sections);
            }
            Err(message) => {
                // A parser-wide failure has no section key; a readable or failed path
                // identifies the import without attributing damage to an absent sibling.
                if let Some(index) = first_read.or_else(|| reads.iter().position(Result::is_err)) {
                    errors.push(SectionError { section: entry.paths[index].display().to_string(), message });
                }
            }
        }
        for (path, read) in entry.paths.iter().zip(&reads) {
            if let Err(error) = read {
                errors.push(SectionError { section: path.display().to_string(), message: error.to_string() });
            }
        }
    }
    None
}
