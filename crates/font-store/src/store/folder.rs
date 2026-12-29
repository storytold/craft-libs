//! A family's folder as files are read in it and move in and out of it. The folder of a family an
//! app made is held open, and each read and move goes through that handle: when a link or another
//! folder takes its place after it was checked, nothing there is read, written, replaced or
//! deleted. On Windows no other program can rename or delete the folder while it is held.
//!
//! The store's temporary folders are opened here too, and a link in the place of one is an error.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use cap_primitives::fs::Metadata;

mod dir;
pub(crate) use dir::Dir;
use dir::or_here;

/// The names a temporary folder is under in the store: `.staging/<id>` or `.removing/<id>`.
pub(super) const STAGE_NAMES: usize = 2;

use super::os_fonts::file_id;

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
    /// The folder that was at its path when it was opened: an app's family.
    Held(Dir),
    /// No folder was at this path: an app's family.
    Missing(PathBuf),
}

impl Folder {
    /// Opens the folder at `path`, which is an error for a link.
    pub(super) fn hold(path: &Path) -> io::Result<Self> {
        match open_folder(path, 1) {
            Ok(dir) => Ok(Self::Held(dir)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::Missing(path.to_path_buf())),
            Err(e) => Err(e),
        }
    }

    pub(super) fn path(&self) -> &Path {
        match self {
            Self::ByPath(path) | Self::Missing(path) => path,
            Self::Held(dir) => dir.path(),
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
            Self::Held(_) => Ok(false),
            Self::Missing(path) => {
                std::fs::create_dir(&*path)?;
                *self = Self::hold(path)?;
                Ok(true)
            }
        }
    }

    /// Whether the folder is still the one at its path.
    pub(super) fn in_place(&self) -> bool {
        if let Self::Held(dir) = self { dir.in_place() } else { true }
    }

    /// What is at `path`, one of the folder's files. A link there isn't followed.
    pub(super) fn find(&self, path: &Path) -> io::Result<Metadata> {
        match self {
            Self::ByPath(_) => std::fs::symlink_metadata(path).map(Metadata::from_just_metadata),
            Self::Held(dir) => dir.find(split(path)?.1),
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// The names of what is in the folder, without the folders there; none when it isn't there.
    pub(super) fn file_names(&self) -> io::Result<Vec<OsString>> {
        match self {
            Self::ByPath(path) => {
                let entries = std::fs::read_dir(path)?.flatten();
                Ok(entries.filter(|e| e.file_type().is_ok_and(|t| !t.is_dir())).map(|e| e.file_name()).collect())
            }
            Self::Held(dir) => {
                let names = dir.names()?.into_iter();
                Ok(names.filter(|name| dir.find(Path::new(name)).is_ok_and(|there| !there.is_dir())).collect())
            }
            Self::Missing(_) => Ok(Vec::new()),
        }
    }

    /// The bytes of the regular file at `path`, one of the folder's files; `None` for a link, a
    /// folder, or a file of more than `most` bytes.
    pub(super) fn read_file(&self, path: &Path, most: u64) -> io::Result<Option<Vec<u8>>> {
        let there = self.find(path)?;
        if !there.is_file() || there.len() > most {
            return Ok(None);
        }
        read_regular(self.open_file(path)?, most)
    }

    fn open_file(&self, path: &Path) -> io::Result<File> {
        match self {
            Self::ByPath(_) => File::open(path),
            Self::Held(dir) => dir.open_file(split(path)?.1),
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// What tells the file at `path`, one of the folder's files, from another one put there later, also
    /// from a copy: its volume, its number there and when it was written. `None` when that can't be read.
    pub(super) fn file_stamp(&self, path: &Path) -> Option<(u64, u64, SystemTime)> {
        #[cfg(unix)]
        {
            use cap_primitives::fs::MetadataExt;
            let there = self.find(path).ok()?;
            Some((there.dev(), there.ino(), there.modified().ok()?.into_std()))
        }
        #[cfg(windows)]
        {
            let file = self.open_file(path).ok()?;
            let there = winapi_util::file::information(&file).ok()?;
            Some((there.volume_serial_number(), there.file_index(), file.metadata().ok()?.modified().ok()?))
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = path;
            None
        }
    }

    /// Whether `a` and `b`, two of the folder's files, are one file, as names that differ only in
    /// case can be.
    pub(super) fn same_file(&self, a: &Path, b: &Path) -> bool {
        #[cfg(unix)]
        if let Self::Held(_) = self {
            use cap_primitives::fs::MetadataExt;
            let id = |path: &Path| self.find(path).map(|m| (m.dev(), m.ino())).ok();
            return id(a).is_some_and(|there| Some(there) == id(b));
        }
        file_id(a).is_some_and(|there| Some(there) == file_id(b))
    }

    /// [`make_again`] for this folder, which is then there.
    pub(super) fn make_again(&mut self, stage: &Dir) -> io::Result<()> {
        match self {
            Self::ByPath(path) => make_again(path, stage),
            Self::Held(dir) => check_outside(dir.path(), stage),
            Self::Missing(path) => {
                make_again(split(path)?.0, stage)?;
                self.create().map(drop)
            }
        }
    }

    /// Whether the file or link at `staged`, in the temporary folder open as `stage`, has the folder's
    /// file `to` as a second name, or for a link another link there with its target, so that nothing is
    /// lost when the staged name goes. A link at `to` isn't followed. Only Unix makes a second name on
    /// the way back ([`Folder::put_in`]). [`Folder::make_again`] comes first: in a folder that leads to
    /// the temporary one, both paths are one name.
    pub(super) fn has_second_name(&self, stage: &Dir, staged: &Path, to: &Path) -> bool {
        #[cfg(unix)]
        {
            use cap_primitives::fs::MetadataExt;
            let (Ok(file), Ok(there)) = (find_staged(stage, staged), self.find(to)) else { return false };
            if file.is_symlink() {
                // [`Dir::rename_new`] makes a new link where links can't have two names.
                return std::fs::read_link(staged).is_ok_and(|target| std::fs::read_link(to).is_ok_and(|there| there == target));
            }
            // The last name of a file never goes.
            file.nlink() > 1 && (file.dev(), file.ino()) == (there.dev(), there.ino())
        }
        #[cfg(not(unix))]
        {
            let _ = (stage, staged, to);
            false
        }
    }

    /// Whether a folder, or a link to one, is at `path`, one of the folder's files.
    pub(super) fn has_folder(&self, path: &Path) -> bool {
        match self {
            Self::ByPath(_) => path.is_dir(),
            Self::Held(_) => self.find(path).is_ok_and(|there| there.is_dir() || (there.is_symlink() && path.is_dir())),
            Self::Missing(_) => false,
        }
    }

    /// Moves the folder's file `from` to the path `to` in the temporary folder open as `stage`.
    pub(super) fn move_out(&self, from: &Path, stage: &Dir, to: &Path) -> io::Result<()> {
        let ((folder, name), (_, staged)) = (split(from)?, split(to)?);
        match self {
            Self::ByPath(_) => Dir::open(folder)?.rename(name, stage, staged),
            Self::Held(dir) => dir.rename(name, stage, staged),
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Moves `from`, in the temporary folder open as `stage`, to the folder's file `to`.
    pub(super) fn move_in(&self, stage: &Dir, from: &Path, to: &Path) -> io::Result<()> {
        let ((_, staged), (folder, name)) = (split(from)?, split(to)?);
        match self {
            Self::ByPath(_) => stage.rename(staged, &Dir::open(folder)?, name),
            Self::Held(dir) => stage.rename(staged, dir, name),
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Moves `from`, in the temporary folder open as `stage`, back to the folder's file `to`, as
    /// [`put_back`] does.
    pub(super) fn put_in(&self, stage: &Dir, from: &Path, to: &Path) -> io::Result<()> {
        let ((_, staged), (folder, name)) = (split(from)?, split(to)?);
        match self {
            Self::ByPath(_) => stage.rename_new(staged, &Dir::open(folder)?, name),
            Self::Held(dir) => stage.rename_new(staged, dir, name),
            Self::Missing(_) => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Deletes the folder's file at `path`.
    pub(super) fn remove_file(&self, path: &Path) -> io::Result<()> {
        match self {
            Self::ByPath(_) => std::fs::remove_file(path),
            Self::Held(dir) => dir.remove_file(split(path)?.1),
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

/// The bytes of `file`; `None` when it isn't a regular file, or has more than `most` bytes.
fn read_regular(file: File, most: u64) -> io::Result<Option<Vec<u8>>> {
    // Something else can have the name since the caller looked.
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    // The file can grow after its size was read.
    file.take(most.saturating_add(1)).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= most).then_some(bytes))
}

/// The folder and the name of `path`.
fn split(path: &Path) -> io::Result<(&Path, &Path)> {
    path.parent().zip(path.file_name().map(Path::new)).ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

/// Opens the folder at `path`, whose last `names` names are the store's: a link at one of them is
/// an error.
pub(super) fn open_folder(path: &Path, names: usize) -> io::Result<Dir> {
    let Some(above) = names.checked_sub(1) else { return Dir::open(path) };
    let (parent, name) = split(path)?;
    open_folder(parent, above)?.open_dir(name)
}

/// Opens the folder at `path`, made if it isn't there. A link at its last name is an error.
pub(super) fn open_or_create_folder(path: &Path) -> io::Result<Dir> {
    let (parent, name) = split(path)?;
    std::fs::create_dir_all(parent)?;
    let parent = Dir::open(parent)?;
    match parent.open_dir(name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        opened => return opened,
    }
    match parent.create_dir(name) {
        // Another process can have made it.
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => parent.open_dir(name),
    }
}

/// Opens the temporary folder at `path` for what happens in it. On Windows it can't be renamed or
/// deleted until it is closed.
pub(super) fn open_stage(path: &Path) -> io::Result<Dir> {
    open_folder(path, STAGE_NAMES)
}

/// What is at `path` in the temporary folder open as `stage`. A link there isn't followed.
pub(super) fn find_staged(stage: &Dir, path: &Path) -> io::Result<Metadata> {
    stage.find(split(path)?.1)
}

/// The bytes of the regular file at `path` in the temporary folder open as `stage`; `None` for a link,
/// a folder, or a file of more than `most` bytes.
pub(super) fn read_staged(stage: &Dir, path: &Path, most: u64) -> io::Result<Option<Vec<u8>>> {
    let name = split(path)?.1;
    let there = stage.find(name)?;
    if !there.is_file() || there.len() > most {
        return Ok(None);
    }
    read_regular(stage.open_file(name)?, most)
}

/// Moves `path`, in the temporary folder open as `stage`, to the same name in the one open as `to`.
pub(super) fn move_between(stage: &Dir, path: &Path, to: &Dir) -> io::Result<()> {
    let name = split(path)?.1;
    stage.rename(name, to, name)
}

/// [`move_between`], but an error when something has the name in `to`. A file can have both names afterwards
/// ([`Dir::rename_new`]).
pub(super) fn move_new_between(stage: &Dir, path: &Path, to: &Dir) -> io::Result<()> {
    let name = split(path)?.1;
    stage.rename_new(name, to, name)
}

/// Gives `name`, in the temporary folder open as `stage`, the name `new` there. An error when something has it.
pub(super) fn rename_staged(stage: &Dir, name: &str, new: &str) -> io::Result<()> {
    stage.rename_new(Path::new(name), stage, Path::new(new))
}

/// Makes the file at `path` in the temporary folder open as `stage`, for writing. An error when
/// something is there.
pub(super) fn create_staged(stage: &Dir, path: &Path) -> io::Result<File> {
    stage.create_file(split(path)?.1)
}

/// Empties the regular file at `path` in the temporary folder open as `stage`. That needs no right to
/// change the folder, which deleting the file does.
pub(super) fn empty_staged(stage: &Dir, path: &Path) -> io::Result<()> {
    let name = split(path)?.1;
    if !stage.find(name)?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    stage.open_file_to_write(name)?.set_len(0)
}

/// Adds `bytes` at the end of the regular file at `path` in the temporary folder open as `stage`. Like
/// [`empty_staged`], that needs no right to change the folder.
pub(super) fn append_staged(stage: &Dir, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = split(path)?.1;
    if !stage.find(name)?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut file = stage.open_file_to_write(name)?;
    file.seek(io::SeekFrom::End(0))?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Deletes the file or the link at `path` in the temporary folder open as `stage`.
pub(super) fn remove_staged(stage: &Dir, path: &Path) -> io::Result<()> {
    let name = split(path)?.1;
    // On Windows a link to a folder is deleted as a folder is.
    stage.remove_file(name).or_else(|_| stage.remove_dir(name))
}

/// Makes the folder at `path` again if it is gone, with those above it, so that something can go back
/// there from the temporary folder open as `stage`. Nothing is made in that folder.
pub(super) fn make_again(path: &Path, stage: &Dir) -> io::Result<()> {
    let path = or_here(path);
    check_outside(path.ancestors().map(or_here).find(|above| above.exists()).unwrap_or(path), stage)?;
    std::fs::create_dir_all(path)
}

/// An error when the folder at `path` leads into the temporary folder open as `stage`, as a link can:
/// what would go back there from the temporary folder is there already, under the same name.
fn check_outside(path: &Path, stage: &Dir) -> io::Result<()> {
    if stage.holds(path)? { Err(io::Error::other("the folder leads into the temporary folder")) } else { Ok(()) }
}

/// Deletes the temporary folder at `path` if nothing is in it.
pub(super) fn remove_empty_stage(path: &Path) -> io::Result<()> {
    let (parent, name) = split(path)?;
    open_folder(parent, STAGE_NAMES - 1)?.remove_dir(name)
}

/// Deletes the temporary folder at `path` with what is in it.
pub(super) fn remove_stage(path: &Path) -> io::Result<()> {
    let (parent, name) = split(path)?;
    open_folder(parent, STAGE_NAMES - 1)?.remove_dir_all(name)
}

/// Deletes the folders in the folder of temporary folders at `path` that `old` is true for, and
/// nothing when a link is in its place. `old` gets that folder, the name in it and what is there.
pub(super) fn sweep_stages(path: &Path, old: impl Fn(&Dir, &Path, &Metadata) -> bool) {
    let Ok(staging) = open_folder(path, STAGE_NAMES - 1) else { return };
    for name in staging.names().unwrap_or_default() {
        let name = Path::new(&name);
        if staging.find(name).is_ok_and(|there| old(&staging, name, &there)) {
            let _ = staging.remove_dir_all(name);
        }
    }
}

/// Moves what is at `from`, in the temporary folder open as `stage`, back to `to`, where it was. An
/// error when something else is there now, which stays, as what is at `from` does; only an empty
/// folder can give way to a folder made there at the same moment.
pub(super) fn put_back(stage: &Dir, from: &Path, to: &Path) -> io::Result<()> {
    put_back_with(stage, from, to, &|| {})
}

/// [`put_back`], running `before` once the folder of `to` is open.
fn put_back_with(stage: &Dir, from: &Path, to: &Path, before: &dyn Fn()) -> io::Result<()> {
    let ((_, staged), (folder, name)) = (split(from)?, split(to)?);
    let folder = Dir::open(folder)?;
    before();
    stage.rename_new(staged, &folder, name)
}

#[cfg(test)]
mod tests;
