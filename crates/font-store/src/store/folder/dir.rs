//! A folder held open, and what is done to the names in it.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use cap_primitives::fs::Metadata;
#[cfg(not(windows))]
use cap_primitives::fs::{DirOptions, FollowSymlinks, OpenOptions};

/// A folder held open. Each name is in the folder that was at the path when it was opened. On
/// Windows no other program can rename or delete the folder or one above it meanwhile, so its path
/// without links leads there; elsewhere the names are looked up in the open folder.
pub(crate) struct Dir {
    path: PathBuf,
    /// The path without links.
    #[cfg(windows)]
    real: PathBuf,
    #[cfg_attr(windows, expect(dead_code, reason = "it keeps the folder at its path"))]
    file: File,
}

/// The path to give the system for `path`. The parent of a relative name is the empty path, which means
/// the current folder and which the system does not find.
pub(super) fn or_here(path: &Path) -> &Path {
    if path.as_os_str().is_empty() { Path::new(".") } else { path }
}

#[cfg(not(windows))]
impl Dir {
    /// Opens the folder at `path`, also through a link.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let file = cap_primitives::fs::open_ambient_dir(or_here(path), cap_primitives::ambient_authority())?;
        Ok(Self { path: path.to_path_buf(), file })
    }

    /// Opens the folder `name`, which is an error for a link.
    pub(crate) fn open_dir(&self, name: &Path) -> io::Result<Self> {
        let file = cap_primitives::fs::open_dir_nofollow(&self.file, name)?;
        Ok(Self { path: self.path.join(name), file })
    }

    /// Whether the folder is still the one at its path.
    #[cfg(unix)]
    pub(in crate::store) fn in_place(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let id = |m: std::fs::Metadata| (m.dev(), m.ino());
        std::fs::symlink_metadata(or_here(&self.path)).map(id).ok().is_some_and(|there| self.file.metadata().map(id).ok() == Some(there))
    }

    /// Whether the folder at `path` is this one or one in it, also through a link.
    #[cfg(unix)]
    pub(super) fn holds(&self, path: &Path) -> io::Result<bool> {
        use std::os::unix::fs::MetadataExt;
        let id = |m: std::fs::Metadata| (m.dev(), m.ino());
        let this = id(self.file.metadata()?);
        Ok(std::fs::canonicalize(or_here(path))?.ancestors().any(|above| std::fs::metadata(above).is_ok_and(|there| id(there) == this)))
    }

    #[cfg(not(unix))]
    pub(in crate::store) fn in_place(&self) -> bool {
        true
    }

    /// This system can't tell, and has no move that needs to know ([`Dir::rename_new`]).
    #[cfg(not(unix))]
    pub(super) fn holds(&self, _path: &Path) -> io::Result<bool> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(in crate::store) fn names(&self) -> io::Result<Vec<OsString>> {
        cap_primitives::fs::read_base_dir(&self.file)?.map(|entry| Ok(entry?.file_name())).collect()
    }

    /// What `name` is. A link isn't followed.
    pub(crate) fn find(&self, name: &Path) -> io::Result<Metadata> {
        cap_primitives::fs::stat(&self.file, name, FollowSymlinks::No)
    }

    /// Opens the file `name` for reading, which is an error for a link.
    pub(super) fn open_file(&self, name: &Path) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.read(true)._cap_fs_ext_follow(FollowSymlinks::No);
        cap_primitives::fs::open(&self.file, name, &options)
    }

    /// Opens the file `name`, which is there, for writing. An error for a link.
    pub(super) fn open_file_to_write(&self, name: &Path) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.write(true)._cap_fs_ext_follow(FollowSymlinks::No);
        cap_primitives::fs::open(&self.file, name, &options)
    }

    /// Makes the file `name` for writing. An error when something is there.
    pub(super) fn create_file(&self, name: &Path) -> io::Result<File> {
        cap_primitives::fs::open(&self.file, name, OpenOptions::new().write(true).create_new(true))
    }

    pub(crate) fn create_dir(&self, name: &Path) -> io::Result<()> {
        cap_primitives::fs::create_dir(&self.file, name, &DirOptions::new())
    }

    /// Moves `name` to `new` in `to`, and replaces a file there.
    pub(crate) fn rename(&self, name: &Path, to: &Self, new: &Path) -> io::Result<()> {
        cap_primitives::fs::rename(&self.file, name, &to.file, new)
    }

    /// Gives `name` the second name `new` in `to`. An error when something is there.
    #[cfg(unix)]
    fn hard_link(&self, name: &Path, to: &Self, new: &Path) -> io::Result<()> {
        #[cfg(test)]
        if super::tests::NO_HARD_LINKS.get() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        cap_primitives::fs::hard_link(&self.file, name, &to.file, new)
    }

    pub(super) fn remove_file(&self, name: &Path) -> io::Result<()> {
        cap_primitives::fs::remove_file(&self.file, name)
    }

    pub(crate) fn remove_dir(&self, name: &Path) -> io::Result<()> {
        cap_primitives::fs::remove_dir(&self.file, name)
    }

    /// Deletes the folder `name` with what is in it.
    pub(crate) fn remove_dir_all(&self, name: &Path) -> io::Result<()> {
        cap_primitives::fs::remove_dir_all(&self.file, name)
    }

    /// Moves `name` to `new` in `to`, where nothing may be. A new name for a file or a link and a new
    /// folder replace nothing, and a folder moves only onto an empty one.
    #[cfg(unix)]
    pub(super) fn rename_new(&self, name: &Path, to: &Self, new: &Path) -> io::Result<()> {
        let there = self.find(name)?;
        if !there.is_dir() && !there.is_symlink() {
            return match self.hard_link(name, to, new) {
                Ok(()) => {
                    // The file is in its place. At worst its second name stays in the temporary folder.
                    let _ = self.remove_file(name);
                    Ok(())
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
                // A file system that has no hard links.
                Err(_) => self.rename_no_replace(name, to, new),
            };
        }
        if there.is_symlink() {
            // A file system that has no hard links to links gets a new link with the same target.
            self.hard_link(name, to, new).or_else(|_| {
                let target = cap_primitives::fs::read_link_contents(&self.file, name)?;
                cap_primitives::fs::symlink_contents(target, &to.file, new)
            })?;
            let _ = self.remove_file(name);
            return Ok(());
        }
        // Nothing with content is lost here: the rename fails when `new` is no longer an empty
        // folder, and so does the removal.
        to.create_dir(new)?;
        self.rename(name, to, new).inspect_err(|_| {
            let _ = to.remove_dir(new);
        })
    }

    /// The system's rename that never replaces. Some file systems don't have it, and `name` stays.
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    fn rename_no_replace(&self, name: &Path, to: &Self, new: &Path) -> io::Result<()> {
        Ok(rustix::fs::renameat_with(&self.file, name, &to.file, new, rustix::fs::RenameFlags::NOREPLACE)?)
    }

    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android", target_vendor = "apple"))))]
    fn rename_no_replace(&self, _name: &Path, _to: &Self, _new: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// This system has no move that never replaces, so `name` stays.
    #[cfg(not(unix))]
    pub(super) fn rename_new(&self, _name: &Path, _to: &Self, _new: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// `cap_primitives` makes a relative path of a folder on a network share, so the names are used
/// with the folder's path here.
#[cfg(windows)]
impl Dir {
    /// Opens the folder at `path`, also through a link.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let at = or_here(path);
        // Some file systems give no such path, and the given one is used there.
        let real = std::fs::canonicalize(at).unwrap_or_else(|_| at.to_path_buf());
        // `FILE_FLAG_BACKUP_SEMANTICS` opens a folder.
        Self::open_with(path.to_path_buf(), real, 0x0200_0000)
    }

    /// Opens the folder `name`, which is an error for a link.
    pub(crate) fn open_dir(&self, name: &Path) -> io::Result<Self> {
        // With `FILE_FLAG_OPEN_REPARSE_POINT` a link itself is opened, which isn't a folder.
        Self::open_with(self.path.join(name), self.real.join(name), 0x0200_0000 | 0x0020_0000)
    }

    fn open_with(path: PathBuf, real: PathBuf, flags: u32) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        // Without `FILE_SHARE_DELETE` the folder can't be renamed or deleted.
        let file = std::fs::OpenOptions::new().read(true).share_mode(0x1 | 0x2).custom_flags(flags).open(&real)?;
        if !file.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Self { path, real, file })
    }

    /// Whether the folder is still the one at its path.
    pub(in crate::store) fn in_place(&self) -> bool {
        true
    }

    /// Whether the folder at `path` is this one or one in it, also through a link.
    pub(super) fn holds(&self, path: &Path) -> io::Result<bool> {
        // As [`Dir::open`] has it, where a file system gives no path without links.
        let path = or_here(path);
        Ok(std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()).starts_with(&self.real))
    }

    pub(in crate::store) fn names(&self) -> io::Result<Vec<OsString>> {
        std::fs::read_dir(&self.real)?.map(|entry| Ok(entry?.file_name())).collect()
    }

    /// What `name` is. A link isn't followed.
    pub(crate) fn find(&self, name: &Path) -> io::Result<Metadata> {
        std::fs::symlink_metadata(self.real.join(name)).map(Metadata::from_just_metadata)
    }

    /// Opens the file `name` for reading, which is an error for a link.
    pub(super) fn open_file(&self, name: &Path) -> io::Result<File> {
        let file = File::open(self.real.join(name))?;
        if self.find(name)?.is_symlink() { Err(io::ErrorKind::InvalidInput.into()) } else { Ok(file) }
    }

    /// Opens the file `name`, which is there, for writing. An error for a link.
    pub(super) fn open_file_to_write(&self, name: &Path) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        // `FILE_FLAG_OPEN_REPARSE_POINT` opens a link itself, not what it leads to.
        let file = std::fs::OpenOptions::new().write(true).custom_flags(0x0020_0000).open(self.real.join(name))?;
        if file.metadata()?.is_symlink() { Err(io::ErrorKind::InvalidInput.into()) } else { Ok(file) }
    }

    /// Makes the file `name` for writing. An error when something is there.
    pub(super) fn create_file(&self, name: &Path) -> io::Result<File> {
        File::create_new(self.real.join(name))
    }

    pub(crate) fn create_dir(&self, name: &Path) -> io::Result<()> {
        std::fs::create_dir(self.real.join(name))
    }

    /// Moves `name` to `new` in `to`, and replaces a file there.
    pub(crate) fn rename(&self, name: &Path, to: &Self, new: &Path) -> io::Result<()> {
        std::fs::rename(self.real.join(name), to.real.join(new))
    }

    pub(super) fn remove_file(&self, name: &Path) -> io::Result<()> {
        std::fs::remove_file(self.real.join(name))
    }

    pub(crate) fn remove_dir(&self, name: &Path) -> io::Result<()> {
        std::fs::remove_dir(self.real.join(name))
    }

    /// Deletes the folder `name` with what is in it.
    pub(crate) fn remove_dir_all(&self, name: &Path) -> io::Result<()> {
        std::fs::remove_dir_all(self.real.join(name))
    }

    /// Moves `name` to `new` in `to`, where nothing may be.
    pub(super) fn rename_new(&self, name: &Path, to: &Self, new: &Path) -> io::Result<()> {
        // A path without links starts with `\\?\`, and can be longer than `MAX_PATH`.
        craft_win32::security::rename_new(&self.real.join(name), &to.real.join(new))
    }
}

impl Dir {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Where the folder is, for an error message.
    pub(in crate::store) fn place(&self) -> String {
        let path = self.path.display();
        if self.in_place() { path.to_string() } else { format!("the folder that was at {path}") }
    }
}
