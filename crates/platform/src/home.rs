//! User home directory lookup and `~/...` path shortening and expansion.
//!
//! Used by Craft apps when persisting user-scoped paths (such as recent documents) in a
//! portable `~/...` form across machines and operating systems.

use std::path::{Component, Path, PathBuf};

/// Returns the user's home directory from `HOME` or `USERPROFILE`, if set and non-empty.
// wordcraft: crates/ui-egui/src/prefs.rs:466 (`home_dir`)
// craft-browse: crates/browse/src/places/directories.rs:224 (`home`)
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty())).map(PathBuf::from)
}

fn strip_tilde_prefix(path: &str) -> Option<&str> {
    if cfg!(windows) { path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) } else { path.strip_prefix("~/") }
}

fn split_tilde_rest(rest: &str) -> impl Iterator<Item = &str> {
    let is_sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    rest.split(is_sep).filter(|s| !s.is_empty())
}

fn windows_component_eq(a: Component<'_>, b: Component<'_>) -> bool {
    match (a, b) {
        (Component::Prefix(a), Component::Prefix(b)) => a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
        (Component::RootDir, Component::RootDir) | (Component::CurDir, Component::CurDir) | (Component::ParentDir, Component::ParentDir) => true,
        (Component::Normal(a), Component::Normal(b)) => a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase(),
        _ => false,
    }
}

/// Strips `home` from `path` component-by-component, comparing components case-insensitively on
/// Windows. Returns the remaining components when `path` is inside `home` (or empty if equal).
// wordcraft: crates/ui-egui/src/prefs.rs:482 (`strip_home_prefix`)
pub fn strip_home_prefix<'a>(path: &'a Path, home: &Path) -> Option<Vec<Component<'a>>> {
    if cfg!(not(windows)) {
        return path.strip_prefix(home).ok().map(|rel| rel.components().collect());
    }
    let mut path_comps = path.components();
    for h in home.components() {
        let p = path_comps.next()?;
        if !windows_component_eq(h, p) {
            return None;
        }
    }
    Some(path_comps.collect())
}

/// Contracts a path inside `home` to `~/...` with `/` separators for cross-OS profile sync.
/// Existing `~/...` paths have their separators normalized. Paths equal to or outside `home`,
/// containing `..`, or (on Unix) literal backslashes are returned unchanged.
// wordcraft: crates/ui-egui/src/prefs.rs:509 (`contract_recent_path_with`)
pub fn contract_tilde_path_with(path: &str, home: Option<&Path>) -> String {
    if let Some(rest) = strip_tilde_prefix(path) {
        let parts: Vec<_> = split_tilde_rest(rest).collect();
        return if parts.is_empty() { path.to_string() } else { format!("~/{}", parts.join("/")) };
    }
    let Some(home) = home else {
        return path.to_string();
    };
    let Some(rel) = strip_home_prefix(Path::new(path), home) else {
        return path.to_string();
    };
    let mut parts = Vec::new();
    for c in rel {
        match c {
            Component::Normal(s) => {
                let s = s.to_string_lossy();
                if s.contains('\\') {
                    return path.to_string();
                }
                parts.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return path.to_string();
            }
        }
    }
    if parts.is_empty() { path.to_string() } else { format!("~/{}", parts.join("/")) }
}

/// Expands a `~/...` path against `home`; other paths (or entries whose components would replace
/// `home`, such as `..` or a Windows drive prefix) are returned unchanged.
// wordcraft: crates/ui-egui/src/prefs.rs:541 (`expand_recent_path_with`)
pub fn expand_tilde_path_with(path: &str, home: Option<&Path>) -> String {
    let Some(rest) = strip_tilde_prefix(path) else {
        return path.to_string();
    };
    let Some(home) = home else {
        return path.to_string();
    };
    let mut out = home.to_path_buf();
    for part in split_tilde_rest(rest) {
        let mut comps = Path::new(part).components();
        if !matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None)) {
            return path.to_string();
        }
        out.push(part);
    }
    out.to_string_lossy().into_owned()
}

/// [`contract_tilde_path_with`] using [`home_dir`].
pub fn contract_tilde_path(path: &str) -> String {
    contract_tilde_path_with(path, home_dir().as_deref())
}

/// [`expand_tilde_path_with`] using [`home_dir`].
pub fn expand_tilde_path(path: &str) -> String {
    expand_tilde_path_with(path, home_dir().as_deref())
}
