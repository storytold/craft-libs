//! User home directory lookup and `~/...` path shortening and expansion.
//!
//! Used by Craft apps when persisting user-scoped paths (such as recent documents) in a
//! portable `~/...` form across machines and operating systems.

use std::path::{Component, Path, PathBuf};

/// Returns the user's home directory from `HOME` or `USERPROFILE`, if set and non-empty.
/// Windows checks `USERPROFILE` first: there `HOME` is often a mapped network drive or
/// Git for Windows' home, not the profile folder.
// wordcraft: crates/ui-egui/src/prefs.rs (`home_dir`)
pub fn home_dir() -> Option<PathBuf> {
    let var = |key: &str| std::env::var_os(key).filter(|h| !h.is_empty());
    let (first, second) = if cfg!(windows) { ("USERPROFILE", "HOME") } else { ("HOME", "USERPROFILE") };
    var(first).or_else(|| var(second)).map(PathBuf::from)
}

fn strip_tilde_prefix(path: &str) -> Option<&str> {
    if cfg!(windows) { path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) } else { path.strip_prefix("~/") }
}

fn split_tilde_rest(rest: &str) -> impl Iterator<Item = &str> {
    let is_sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    rest.split(is_sep).filter(|s| !s.is_empty())
}

/// Windows-compatible 1-to-1 ordinal case-insensitive comparison: matches `Alice` with `alice`
/// without normalizing multi-character Unicode expansions (`İ` vs `i\u{0307}`, `ß` vs `SS`).
pub(crate) fn windows_ordinal_eq(a: &str, b: &str) -> bool {
    let fold = |c: char| -> char {
        let mut up = c.to_uppercase();
        match (up.next(), up.next()) {
            (Some(mapped), None) => mapped,
            _ => c,
        }
    };
    a.chars().map(fold).eq(b.chars().map(fold))
}

fn windows_component_eq(a: Component<'_>, b: Component<'_>) -> bool {
    match (a, b) {
        (Component::Prefix(a), Component::Prefix(b)) => a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
        (Component::RootDir, Component::RootDir) | (Component::CurDir, Component::CurDir) | (Component::ParentDir, Component::ParentDir) => true,
        (Component::Normal(a), Component::Normal(b)) => windows_ordinal_eq(&a.to_string_lossy(), &b.to_string_lossy()),
        _ => false,
    }
}

/// Strips `home` from `path` component-by-component, comparing components case-insensitively on
/// Windows. Returns the remaining components when `path` is inside `home` (or empty if equal).
// wordcraft: crates/ui-egui/src/prefs.rs (`strip_home_prefix`)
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
// wordcraft: crates/ui-egui/src/prefs.rs (`contract_recent_path_with`)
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
// wordcraft: crates/ui-egui/src/prefs.rs (`expand_recent_path_with`)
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
