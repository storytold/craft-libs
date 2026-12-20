//! Turns a path into the resolved path the containment check compares. This only chooses a root and
//! a relative path. It does not make the open safe: the open itself is made beneath the root's
//! descriptor, so a link or directory that changes after this step still can't reach outside.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::Reason;

/// Collapses `..` lexically, then resolves the links of the nearest existing ancestor. The part of
/// the path that doesn't exist yet is kept as given, so a new file can be checked before it exists.
pub(crate) fn resolve(path: &Path) -> Result<PathBuf, Reason> {
    let lexical = collapse(path).ok_or(Reason::OutsideRoots)?;
    existing_prefix(&lexical).map_err(Reason::Io)
}

/// `..` removes the last component. `None` when there is none to remove, so the path climbs above
/// the top of its own path and is outside every root.
fn collapse(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

/// Canonicalizes the longest prefix of `path` that exists and appends the rest unchanged.
fn existing_prefix(path: &Path) -> io::Result<PathBuf> {
    let mut missing: Vec<OsString> = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        match fs::canonicalize(&current) {
            Ok(mut resolved) => {
                resolved.extend(missing.iter().rev());
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(name) = current.file_name().map(OsString::from) else {
                    return Err(error);
                };
                missing.push(name);
                current.pop();
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::collapse;
    use std::path::Path;

    #[test]
    fn dot_dot_climbs_out_of_a_directory_only_when_it_has_one() {
        assert_eq!(collapse(Path::new("/a/b/../c")).as_deref(), Some(Path::new("/a/c")));
        assert_eq!(collapse(Path::new("/a/../../c")), None);
    }
}
