//! Lexical normalization before Unix path resolution. Link text is checked before following it.

use std::path::{Component, Path, PathBuf};

/// Collapses parent components without climbing above the path's root.
pub(crate) fn collapse(path: &Path) -> Option<PathBuf> {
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

#[cfg(unix)]
pub(crate) use unix::{resolve, resolve_root};

#[cfg(unix)]
mod unix {
    use std::ffi::OsString;
    use std::os::fd::OwnedFd;
    use std::os::unix::ffi::OsStringExt as _;
    use std::path::{Component, Path, PathBuf};

    use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, openat, readlinkat, statat};
    use rustix::io::Errno;

    use super::collapse;
    use crate::{Reason, text};

    /// A fully resolved path or a checked link target to continue resolving.
    enum Walk {
        Resolved(PathBuf, Option<OwnedFd>),
        Link(PathBuf),
    }

    /// Resolves an access path, retaining missing components for create.
    pub(crate) fn resolve(path: &Path, directory: bool, link_allowed: &dyn Fn(&Path) -> bool) -> Result<PathBuf, Reason> {
        resolve_path(path, directory, link_allowed).map(|(path, _)| path)
    }

    /// Resolves a root and returns its held directory descriptor, and every link target the walk passed
    /// through. Those spellings are the only prefixes accepted later for links on the root's own chain.
    pub(crate) fn resolve_root(path: &Path) -> Result<(PathBuf, OwnedFd, Vec<PathBuf>), Reason> {
        // Collapsing `..` before the walk can widen a root past a link: `/r/alias/..` with `alias` pointing at
        // `/r/narrow/deep` would name `/r`, not `/r/narrow`. A root with a parent step is refused.
        if path.components().any(|part| part == Component::ParentDir) {
            return Err(Reason::OutsideRoots);
        }
        let hops = std::cell::RefCell::new(Vec::new());
        let (path, dir) = resolve_path(path, true, &|hop| {
            hops.borrow_mut().push(hop.to_path_buf());
            true
        })?;
        Ok((path, dir.ok_or_else(|| Reason::Io(std::io::ErrorKind::NotFound.into()))?, hops.into_inner()))
    }

    /// Resolves at most 40 links, refusing cycles and excessive chains.
    fn resolve_path(path: &Path, directory: bool, link_allowed: &dyn Fn(&Path) -> bool) -> Result<(PathBuf, Option<OwnedFd>), Reason> {
        let mut path = collapse(path).ok_or(Reason::OutsideRoots)?;
        for _ in 0..=40 {
            match walk(&path, directory)? {
                Walk::Resolved(path, fd) => return Ok((path, fd)),
                Walk::Link(target) if link_allowed(&target) => path = target,
                Walk::Link(_) => return Err(Reason::OutsideRoots),
            }
        }
        Err(Reason::Link)
    }

    /// Open flags for a directory that is only searched for a name. Searching needs execute
    /// (search) permission on the directory, not read, so a folder with mode `0111` stays usable.
    ///
    /// Linux and FreeBSD use `O_PATH`, which grants no read at all. macOS has no `O_PATH`; its
    /// `O_SEARCH` is defined as `O_EXEC | O_DIRECTORY` in the pinned libc (0.2.190,
    /// `src/unix/bsd/apple/mod.rs`), and rustix does not expose `O_EXEC`, so its bit
    /// (`0x4000_0000`, the same libc file) is written here. Other Unix systems keep a read-only
    /// open, which needs read permission on the directory; that path is not verified.
    #[cfg(target_os = "linux")]
    fn search_only() -> OFlags {
        OFlags::PATH
    }

    /// See the Linux definition: `O_PATH` is available on FreeBSD (libc 0.2.190, `freebsd/mod.rs`).
    #[cfg(target_os = "freebsd")]
    fn search_only() -> OFlags {
        OFlags::PATH
    }

    /// See the parent comment: `O_SEARCH` is `O_EXEC | O_DIRECTORY`, and this directory flag is
    /// already added by the caller.
    #[cfg(target_os = "macos")]
    fn search_only() -> OFlags {
        OFlags::from_bits_retain(0x4000_0000)
    }

    /// Other Unix systems: read-only open, unverified for search-only handles.
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "macos")))]
    fn search_only() -> OFlags {
        OFlags::RDONLY
    }

    /// Uses only single-component, no-follow operations while examining an absolute path.
    fn walk(path: &Path, directory: bool) -> Result<Walk, Reason> {
        let flags = search_only() | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut dir = openat(CWD, "/", flags, Mode::empty()).map_err(io_reason)?;
        let mut parent = PathBuf::from("/");
        let suffix = path.strip_prefix("/").map_err(|_| Reason::OutsideRoots)?;
        let mut components = suffix.iter().peekable();
        while let Some(name) = components.next() {
            let stat = match statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => stat,
                Err(Errno::NOENT) => {
                    parent.push(name);
                    parent.extend(components);
                    return Ok(Walk::Resolved(parent, None));
                }
                Err(error) => return Err(io_reason(error)),
            };
            if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink {
                let target = PathBuf::from(OsString::from_vec(readlinkat(&dir, name, Vec::new()).map_err(io_reason)?.into_bytes()));
                if let Some(reason) = text::refused_by_name(&target) {
                    return Err(reason);
                }
                // `parent` was walked and has no link left in its name, so the parent steps a target starts with go
                // where the kernel goes. After a name that may itself be a link, the kernel resolves a `..` against
                // that link's target, and a lexical collapse can name a different file: such a target is refused.
                let named = target.components().skip_while(|part| matches!(part, Component::ParentDir | Component::CurDir));
                if named.into_iter().any(|part| part == Component::ParentDir) {
                    return Err(Reason::Link);
                }
                let mut next = parent.join(target);
                next.extend(components);
                return Ok(Walk::Link(collapse(&next).ok_or(Reason::OutsideRoots)?));
            }
            parent.push(name);
            if !directory && components.peek().is_none() {
                if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
                    return Err(Reason::NotRegularFile);
                }
                return Ok(Walk::Resolved(parent, None));
            }
            if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
                return Err(Reason::NotRegularFile);
            }
            dir = openat(&dir, name, flags, Mode::empty()).map_err(io_reason)?;
            #[cfg(target_os = "macos")]
            {
                parent = PathBuf::from(OsString::from_vec(rustix::fs::getpath(&dir).map_err(io_reason)?.into_bytes()));
            }
        }
        Ok(Walk::Resolved(parent, Some(dir)))
    }

    /// Converts an error from a descriptor-relative lookup to a refusal.
    fn io_reason(error: Errno) -> Reason {
        Reason::Io(error.into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{Path, collapse};

    /// Normalization removes a parent component and refuses to walk above the filesystem root.
    #[test]
    fn dot_dot_climbs_out_of_a_directory_only_when_it_has_one() {
        assert_eq!(collapse(Path::new("/a/b/../c")).as_deref(), Some(Path::new("/a/c")));
        assert_eq!(collapse(Path::new("/a/../../c")), None);
    }
}
