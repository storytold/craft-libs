//! A family's folder as files move in and out of it. The folder of a family an app made is held
//! open, and each move goes through that handle: when a link or another folder takes its place
//! after it was checked, nothing there is written, replaced or deleted. On Windows no other
//! program can rename or delete the folder while it is held.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use cap_primitives::ambient_authority;
use cap_primitives::fs::{FollowSymlinks, open_ambient_dir, open_dir_nofollow};

/// Run before each move with the path a file or link has and the one it gets; an error stops the
/// move. Tests fail it, or change the disk in it.
pub(super) type BeforeMove<'a> = &'a dyn Fn(&Path, &Path) -> io::Result<()>;

/// A [`BeforeMove`] that lets every move go on.
pub(super) fn go_on(_: &Path, _: &Path) -> io::Result<()> {
    Ok(())
}

/// Where a family's files are.
pub(super) enum Folder {
    /// The folder at this path when a file moves, also through a link: an index's family.
    ByPath(PathBuf),
    /// The folder that was at this path when it was opened: an app's family.
    Held(PathBuf, File),
    /// No folder was at this path: an app's family.
    Missing(PathBuf),
}

impl Folder {
    /// Opens the folder at `path`, which is an error for a link.
    pub(super) fn hold(path: &Path) -> io::Result<Self> {
        let (store, name) = split(path)?;
        match open_dir_nofollow(&open_ambient_dir(store, ambient_authority())?, name) {
            Ok(dir) => Ok(Self::Held(path.to_path_buf(), dir)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::Missing(path.to_path_buf())),
            Err(e) => Err(e),
        }
    }

    pub(super) fn path(&self) -> &Path {
        match self {
            Self::ByPath(path) | Self::Held(path, _) | Self::Missing(path) => path,
        }
    }

    /// Makes the folder if it isn't there, and tells whether it did.
    pub(super) fn create(&mut self) -> io::Result<bool> {
        match self {
            Self::ByPath(path) => {
                let created = !path.is_dir();
                std::fs::create_dir_all(path)?;
                Ok(created)
            }
            Self::Held(..) => Ok(false),
            Self::Missing(path) => {
                std::fs::create_dir(&*path)?;
                *self = Self::hold(path)?;
                Ok(true)
            }
        }
    }

    /// Whether the folder is still the one at its path.
    pub(super) fn in_place(&self) -> bool {
        #[cfg(unix)]
        if let Self::Held(path, dir) = self {
            use std::os::unix::fs::MetadataExt;
            let id = |m: std::fs::Metadata| (m.dev(), m.ino());
            return std::fs::symlink_metadata(path).map(id).ok().is_some_and(|there| dir.metadata().map(id).ok() == Some(there));
        }
        true
    }

    /// An error unless something is at `path`, one of the folder's files. A link there isn't followed.
    pub(super) fn find(&self, path: &Path) -> io::Result<()> {
        match self {
            Self::ByPath(_) => std::fs::symlink_metadata(path).map(drop),
            Self::Held(_, dir) => cap_primitives::fs::stat(dir, split(path)?.1, FollowSymlinks::No).map(drop),
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Whether a folder, or a link to one, is at `path`, one of the folder's files.
    pub(super) fn has_folder(&self, path: &Path) -> bool {
        match self {
            Self::ByPath(_) => path.is_dir(),
            Self::Held(_, dir) => split(path)
                .and_then(|(_, name)| cap_primitives::fs::stat(dir, name, FollowSymlinks::No))
                .is_ok_and(|there| there.is_dir() || (there.is_symlink() && path.is_dir())),
            Self::Missing(_) => false,
        }
    }

    /// Moves the folder's file `from` to the path `to` in another folder.
    pub(super) fn move_out(&self, from: &Path, to: &Path) -> io::Result<()> {
        match self {
            Self::ByPath(_) => std::fs::rename(from, to),
            Self::Held(_, dir) => {
                let (other, name) = split(to)?;
                cap_primitives::fs::rename(dir, split(from)?.1, &open_ambient_dir(other, ambient_authority())?, name)
            }
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Moves `from`, in another folder, to the folder's file `to`.
    pub(super) fn move_in(&self, from: &Path, to: &Path) -> io::Result<()> {
        match self {
            Self::ByPath(_) => std::fs::rename(from, to),
            Self::Held(_, dir) => {
                let (other, name) = split(from)?;
                cap_primitives::fs::rename(&open_ambient_dir(other, ambient_authority())?, name, dir, split(to)?.1)
            }
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Deletes the folder's file at `path`.
    pub(super) fn remove_file(&self, path: &Path) -> io::Result<()> {
        match self {
            Self::ByPath(_) => std::fs::remove_file(path),
            Self::Held(_, dir) => cap_primitives::fs::remove_file(dir, split(path)?.1),
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Deletes the folder if it is empty and still at its path.
    pub(super) fn remove_if_empty(self) {
        if self.in_place() {
            let path = self.path().to_path_buf();
            // Windows doesn't delete a folder that is held open.
            drop(self);
            let _ = std::fs::remove_dir(path);
        }
    }
}

/// The folder and the name of `path`.
fn split(path: &Path) -> io::Result<(&Path, &Path)> {
    path.parent().zip(path.file_name().map(Path::new)).ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

/// Moves what is at `from` back to `to`, where it was. An error when something else is there now,
/// which stays; only an empty folder can give way to a folder made there at the same moment.
pub(super) fn put_back(from: &Path, to: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(from)?.is_file() {
        // Unlike a rename, a hard link never replaces a file.
        std::fs::hard_link(from, to)?;
        let _ = std::fs::remove_file(from);
        return Ok(());
    }
    match std::fs::symlink_metadata(to) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => std::fs::rename(from, to),
        Err(e) => Err(e),
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
    }
}
