//! What this crate does to the names in a folder of the root: list, create, rename, link and
//! remove. The other operations go to [`Dir`] directly.
//!
//! On Windows `cap_std` does these with a path: it reads the path of the open folder back and drops
//! the `\\?\` it starts with. That goes wrong in two ways, so the path is read back here and used
//! whole:
//!
//! - On a network share, also one with a drive letter, the path is `\\?\UNC\server\share\...`, and
//!   what is left is a path relative to the current folder of the process.
//! - Without `\\?\` Windows drops a dot or a space at the end of a name, so a save of `Plan.` would
//!   replace `Plan`. [`Dir`] opens a file by its exact name.

use std::io;
use std::path::Path;

use cap_std::fs::Dir;

#[cfg(not(windows))]
pub(crate) use not_windows::{create_dir_all, entries, hard_link, remove_file, rename};
#[cfg(windows)]
pub(crate) use on_windows::{create_dir_all, entries, hard_link, remove_file, rename};

/// Opens the folder that `rel` is in.
pub(crate) fn parent(dir: &Dir, rel: &Path) -> io::Result<Dir> {
    match rel.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => dir.open_dir(parent),
        _ => dir.open_dir("."),
    }
}

#[cfg(not(windows))]
mod not_windows {
    use super::{Dir, Path, io};

    /// The files and folders in the folder `rel`, or in `dir` when `rel` is empty.
    pub(crate) fn entries(dir: &Dir, rel: &Path) -> io::Result<cap_std::fs::ReadDir> {
        if rel.as_os_str().is_empty() { dir.entries() } else { dir.read_dir(rel) }
    }

    /// Creates the folder `rel` and the ones above it that are missing.
    pub(crate) fn create_dir_all(dir: &Dir, rel: &Path) -> io::Result<()> {
        dir.create_dir_all(rel)
    }

    /// Renames `from` to `to`, and replaces a file there.
    pub(crate) fn rename(dir: &Dir, from: &Path, to: &Path) -> io::Result<()> {
        dir.rename(from, dir, to)
    }

    /// Gives `from` the second name `to`. An error when something is there.
    pub(crate) fn hard_link(dir: &Dir, from: &Path, to: &Path) -> io::Result<()> {
        dir.hard_link(from, dir, to)
    }

    pub(crate) fn remove_file(dir: &Dir, rel: &Path) -> io::Result<()> {
        dir.remove_file(rel)
    }
}

/// The same operations with the whole path of the folder. `cap_std` opens a folder without
/// `FILE_SHARE_DELETE`, so while it is open its path leads to it.
#[cfg(windows)]
mod on_windows {
    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;

    use cap_std::fs::Metadata;
    use winx::file::get_file_path;

    use super::{Dir, Path, io, parent};

    /// A file or folder found by [`entries`].
    pub(crate) struct Item(fs::DirEntry);

    impl Item {
        pub(crate) fn file_name(&self) -> OsString {
            self.0.file_name()
        }

        /// What this is. A link isn't followed.
        pub(crate) fn file_type(&self) -> io::Result<fs::FileType> {
            self.0.file_type()
        }

        /// The metadata of this file, folder or link.
        pub(crate) fn metadata(&self) -> io::Result<Metadata> {
            self.0.metadata().map(Metadata::from_just_metadata)
        }
    }

    /// The files and folders in the folder `rel`, or in `dir` when `rel` is empty.
    pub(crate) fn entries(dir: &Dir, rel: &Path) -> io::Result<impl Iterator<Item = io::Result<Item>>> {
        let folder = dir.open_dir(if rel.as_os_str().is_empty() { Path::new(".") } else { rel })?.into_std_file();
        let read = fs::read_dir(get_file_path(&folder)?)?;
        Ok(read.map(|item| item.map(Item)))
    }

    /// Creates the folder `rel` and the ones above it that are missing.
    pub(crate) fn create_dir_all(dir: &Dir, rel: &Path) -> io::Result<()> {
        if rel.as_os_str().is_empty() {
            return Ok(());
        }
        let create = || match at(dir, rel, fs::create_dir) {
            Err(_) if dir.is_dir(rel) => Ok(()),
            made => made,
        };
        match (create(), rel.parent()) {
            (Err(error), Some(above)) if error.kind() == io::ErrorKind::NotFound => {
                create_dir_all(dir, above)?;
                create()
            }
            (made, _) => made,
        }
    }

    /// Renames `from` to `to`, and replaces a file there.
    pub(crate) fn rename(dir: &Dir, from: &Path, to: &Path) -> io::Result<()> {
        at(dir, from, |from| at(dir, to, |to| fs::rename(from, to)))
    }

    /// Gives `from` the second name `to`. An error when something is there.
    pub(crate) fn hard_link(dir: &Dir, from: &Path, to: &Path) -> io::Result<()> {
        at(dir, from, |from| at(dir, to, |to| fs::hard_link(from, to)))
    }

    pub(crate) fn remove_file(dir: &Dir, rel: &Path) -> io::Result<()> {
        at(dir, rel, fs::remove_file)
    }

    /// Runs `act` with the path of `rel`, and holds the folder it is in open meanwhile. An error for
    /// a device name such as `NUL`: with `\\?\` it would name an ordinary file, which `cap_std` does
    /// not open.
    fn at(dir: &Dir, rel: &Path, act: impl FnOnce(PathBuf) -> io::Result<()>) -> io::Result<()> {
        let name = rel.file_name().filter(|name| !crate::is_windows_reserved_name(&name.to_string_lossy()));
        let name = name.ok_or(io::ErrorKind::InvalidInput)?;
        let folder = parent(dir, rel)?.into_std_file();
        act(get_file_path(&folder)?.join(name))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// `cap_std`'s own calls find `Plan` here, because they drop the start of the folder's path.
    #[test]
    fn a_name_that_ends_with_a_dot_is_not_taken_for_the_name_without_it() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_ambient_dir(root.path(), cap_std::ambient_authority()).unwrap();
        for folder in ["", "Team/Plans."].map(Path::new) {
            create_dir_all(&dir, folder).unwrap();
            let [draft, plan, dotted] = ["draft", "Plan", "Plan."].map(|name| folder.join(name));
            dir.write(&plan, b"another document").unwrap();
            dir.write(&draft, b"first").unwrap();
            hard_link(&dir, &draft, &dotted).unwrap();
            remove_file(&dir, &draft).unwrap();
            dir.write(&draft, b"second").unwrap();
            rename(&dir, &draft, &dotted).unwrap();

            let mut names: Vec<_> = entries(&dir, folder).unwrap().map(|item| item.unwrap().file_name()).collect();
            names.sort();
            assert_eq!(names, ["Plan", "Plan."], "in {}", folder.display());
            assert_eq!(dir.read(&dotted).unwrap(), b"second");
            remove_file(&dir, &dotted).unwrap();
            assert_eq!(dir.read(&plan).unwrap(), b"another document");
        }
    }

    #[test]
    fn a_device_name_makes_no_file_or_folder() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_ambient_dir(root.path(), cap_std::ambient_authority()).unwrap();
        dir.write("draft", b"new").unwrap();
        for name in ["NUL", "com1.txt"].map(Path::new) {
            create_dir_all(&dir, name).unwrap_err();
            create_dir_all(&dir, &name.join("Plans")).unwrap_err();
            rename(&dir, Path::new("draft"), name).unwrap_err();
            hard_link(&dir, Path::new("draft"), name).unwrap_err();
        }
        let names: Vec<_> = entries(&dir, Path::new("")).unwrap().map(|item| item.unwrap().file_name()).collect();
        assert_eq!(names, ["draft"]);
    }
}
