//! Resolves each component through an open directory, then opens the file through the authorized root.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Component, Path, PathBuf, Prefix};

use craft_win32::confine::{ChildAccess, entry_info, final_path, link_target, open_child, open_drive};

use crate::{Access, Reason, resolve::collapse, text};

/// The maximum number of symlink and junction targets visited in one resolution.
const MAX_LINKS: usize = 40;

/// The name of an existing entry or of the first missing component and its remaining suffix.
pub(crate) struct Resolved {
    /// Name suitable for exact comparison with a configured root.
    pub(crate) path: PathBuf,
    /// The entry's handle, when it exists.
    pub(crate) file: Option<File>,
}

/// Resolves a local absolute path, checking link text before walking to its target.
pub(crate) fn resolve(path: &Path, directory: bool, link_allowed: &dyn Fn(&Path) -> bool) -> Result<PathBuf, Reason> {
    resolve_path(path, directory, link_allowed).map(|resolved| resolved.path)
}

/// Resolves a configured root and keeps the directory open, and returns every link target the walk passed through.
pub(crate) fn resolve_root(path: &Path) -> Result<(Resolved, Vec<PathBuf>), Reason> {
    let hops = std::cell::RefCell::new(Vec::new());
    let resolved = resolve_path(path, true, &|hop| {
        hops.borrow_mut().push(hop.to_path_buf());
        true
    })?;
    Ok((resolved, hops.into_inner()))
}

/// Resolves each link only after the caller has accepted its target.
fn resolve_path(path: &Path, hold_leaf: bool, link_allowed: &dyn Fn(&Path) -> bool) -> Result<Resolved, Reason> {
    let mut path = collapse(path).ok_or(Reason::OutsideRoots)?;
    for _ in 0..=MAX_LINKS {
        match walk(&path, hold_leaf)? {
            Walk::Resolved(resolved) => return Ok(resolved),
            Walk::Link(target) if link_allowed(&target) => path = target,
            Walk::Link(_) => return Err(Reason::OutsideRoots),
        }
    }
    Err(Reason::Link)
}

/// Compares absolute disk paths by drive and exact components, independent of verbatim disk spelling.
pub(crate) fn within_disk_path(path: &Path, root: &Path) -> bool {
    let mut path = path.components();
    let mut root = root.components();
    let Some(path_drive) = path.next().and_then(disk_letter) else {
        return false;
    };
    let Some(root_drive) = root.next().and_then(disk_letter) else {
        return false;
    };
    path_drive == root_drive && root.all(|component| path.next() == Some(component))
}

/// The drive letter in a plain or verbatim DOS disk prefix.
fn disk_letter(component: Component<'_>) -> Option<u8> {
    match component {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => Some(drive),
            _ => None,
        },
        _ => None,
    }
}

/// A completed walk or a checked link target at which to restart.
enum Walk {
    Resolved(Resolved),
    Link(PathBuf),
}

/// Looks up a name component by component, without letting Windows follow a reparse point.
fn walk(path: &Path, hold_leaf: bool) -> Result<Walk, Reason> {
    let mut components = path.components();
    let drive = match (components.next(), components.next()) {
        (Some(Component::Prefix(prefix)), Some(Component::RootDir)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
            _ => return Err(Reason::NetworkPath),
        },
        _ => return Err(Reason::DriveRelative),
    };
    let volume =
        open_drive(drive).map_err(|error| if error.kind() == io::ErrorKind::Unsupported { Reason::UnsupportedVolume } else { Reason::Io(error) })?;
    let mut parent_path = local_final_path(&volume)?;
    if parent_path.components().count() != 2 || entry_info(&volume).map_err(Reason::Io)?.reparse {
        return Err(Reason::UnsupportedVolume);
    }
    let mut directories = vec![volume];
    let mut components = components.peekable();
    while let Some(component) = components.next() {
        let parent = directories.last().ok_or(Reason::OutsideRoots)?;
        let name = component.as_os_str();
        let child = match open_child(parent, name, ChildAccess::Inspect) {
            Ok(child) => child,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                parent_path.push(name);
                parent_path.extend(components);
                return Ok(Walk::Resolved(Resolved { path: parent_path, file: None }));
            }
            Err(error) => return Err(Reason::Io(error)),
        };
        let info = entry_info(&child).map_err(Reason::Io)?;
        if info.reparse {
            let target = link_target(&child).map_err(|_| Reason::Link)?;
            return checked_link(&parent_path, target, components).map(Walk::Link);
        }
        let resolved_path = child_path(&parent_path, &child)?;
        if components.peek().is_none() && (!hold_leaf || !info.directory) {
            return Ok(Walk::Resolved(Resolved { path: resolved_path, file: Some(child) }));
        }
        if !info.directory {
            return Err(Reason::NotRegularFile);
        }
        let directory = open_child(parent, name, ChildAccess::Directory).map_err(Reason::Io)?;
        let held = entry_info(&directory).map_err(Reason::Io)?;
        if held.reparse || (held.volume, held.file_index) != (info.volume, info.file_index) || child_path(&parent_path, &directory)? != resolved_path
        {
            return Err(Reason::Link);
        }
        parent_path = resolved_path;
        if components.peek().is_none() {
            return Ok(Walk::Resolved(Resolved { path: parent_path, file: Some(directory) }));
        }
        directories.push(directory);
    }
    Ok(Walk::Resolved(Resolved { path: parent_path, file: directories.pop() }))
}

/// Validates the whole link target before making a lookup and keeps the original suffix.
fn checked_link<'a>(parent: &Path, target: PathBuf, suffix: impl Iterator<Item = Component<'a>>) -> Result<PathBuf, Reason> {
    if let Some(reason) = text::refused_by_name(&target) {
        return Err(reason);
    }
    let mut path = if target.is_absolute() { target } else { parent.join(target) };
    path.extend(suffix);
    collapse(&path).ok_or(Reason::OutsideRoots)
}

/// Normalized DOS path, restricted to a local disk spelling.
fn local_final_path(file: &File) -> Result<PathBuf, Reason> {
    let path = final_path(file).map_err(Reason::Io)?;
    match path.components().next() {
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::VerbatimDisk(_)) => Ok(path),
        _ => Err(Reason::NetworkPath),
    }
}

/// The child's actual normalized name, with a parent exactly equal to the held parent's name.
fn child_path(parent: &Path, child: &File) -> Result<PathBuf, Reason> {
    let path = local_final_path(child)?;
    if path.parent() != Some(parent) {
        return Err(Reason::OutsideRoots);
    }
    Ok(path)
}

/// Opens or creates a single leaf beneath held directories. Every directory remains held until the leaf is checked.
pub(crate) fn open_beneath(root: &File, root_path: &Path, relative: &Path, access: Access) -> Result<File, Reason> {
    let mut names = relative
        .components()
        .map(|part| match part {
            Component::Normal(name) => Ok(name.to_os_string()),
            _ => Err(Reason::OutsideRoots),
        })
        .collect::<Result<Vec<OsString>, Reason>>()?;
    let leaf = names.pop().ok_or(Reason::NotRegularFile)?;
    let mut parent = root;
    let mut path = local_final_path(root)?;
    if path != root_path || entry_info(root).map_err(Reason::Io)?.reparse {
        return Err(Reason::OutsideRoots);
    }
    let mut directories = Vec::with_capacity(names.len());
    for name in names {
        let dir = open_child(parent, &name, ChildAccess::Directory).map_err(Reason::Io)?;
        let info = entry_info(&dir).map_err(Reason::Io)?;
        if info.reparse {
            return Err(Reason::Link);
        }
        if !info.directory {
            return Err(Reason::NotRegularFile);
        }
        path = child_path(&path, &dir)?;
        if path.file_name() != Some(name.as_os_str()) {
            return Err(Reason::OutsideRoots);
        }
        directories.push(dir);
        parent = directories.last().ok_or(Reason::OutsideRoots)?;
    }

    let mode = match access {
        Access::Read => ChildAccess::Read,
        Access::Write => ChildAccess::Write,
        Access::Create => ChildAccess::Create,
    };
    let file = open_child(parent, &leaf, mode).map_err(Reason::Io)?;
    let info = entry_info(&file).map_err(Reason::Io)?;
    if info.reparse {
        return Err(Reason::Link);
    }
    if info.directory {
        return Err(Reason::NotRegularFile);
    }
    Reason::require_single_link(info.links)?;
    if child_path(&path, &file)?.file_name() != Some(leaf.as_os_str()) {
        return Err(Reason::OutsideRoots);
    }
    Ok(file)
}
