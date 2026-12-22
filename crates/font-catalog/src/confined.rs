//! Folders whose fonts are read only from inside them ([`crate::Catalog::set_confined_dirs`]), and the check of an
//! opened font file against them.

use std::fs::File;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::FontFileError;

/// The confined folders. Paths are compared by exact case: a folder on Windows can hold two whose names differ only in
/// case.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Confinement {
    /// Where the folders are: their paths as the catalog was given them, their [`place`]s and their real paths.
    given: Arc<[PathBuf]>,
    /// Their real paths at that time. A file is checked against these, so a folder that is replaced by a link later does
    /// not move them.
    real: Arc<[PathBuf]>,
}

impl Confinement {
    /// Resolves `dirs` now. A folder that doesn't exist yet is resolved through its nearest existing parent.
    pub(crate) fn new(dirs: &[PathBuf]) -> Self {
        Self {
            real: dirs.iter().map(|dir| resolved(dir)).collect(),
            given: dirs.iter().flat_map(|dir| [without_parents(&absolute(dir)), place(dir), resolved(dir)]).collect(),
        }
    }

    /// Whether the file or folder with the real path `real` is inside a confined folder.
    pub(crate) fn holds(&self, real: &Path) -> bool {
        self.real.iter().any(|dir| real.starts_with(dir))
    }

    /// Whether `path` is a confined folder or below one as the folders were given, however it is spelled and wherever it
    /// leads now.
    pub(crate) fn names(&self, path: &Path) -> bool {
        let path = absolute(path);
        let flat = without_parents(&path);
        self.given.iter().any(|dir| flat.starts_with(dir))
            // Up to a `..`: the folder before it needn't hold what follows.
            || path.ancestors().take_while(|at| at.file_name().is_some()).chain(flat.ancestors()).any(|at| {
                // Names first: they tell most paths apart without looking at the disk.
                let mut named = self.given.iter().filter(|dir| same_name(at, dir)).peekable();
                named.peek().is_some() && {
                    let place = place(at);
                    // Names that differ in letter case are one folder when the disk leads both to the same one.
                    named.any(|dir| place.parent() == dir.parent() && (place.file_name() == dir.file_name() || resolved(&place) == resolved(dir)))
                }
            })
    }

    /// Whether `dir` is inside a confined folder, by its path or as it is on disk now.
    pub(crate) fn holds_dir(&self, dir: &Path) -> bool {
        self.names(dir) || self.holds(&resolved(dir))
    }

    /// An error unless `file`, opened by `path`, is inside a confined folder.
    pub(crate) fn check(&self, file: &File, path: &Path) -> io::Result<()> {
        // A path that can't be told now is refused too ([`is_refused`]).
        let real = opened_path(file, path).map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))?;
        if self.holds(&real) { Ok(()) } else { Err(outside()) }
    }
}

/// The confinement a face was found under; `None` for a face found outside every confined folder. `FaceInfo` equality
/// compares the face's metadata, so any two are equal.
#[derive(Clone, Debug, Default)]
pub(crate) struct FoundIn(pub(crate) Option<Confinement>);

impl PartialEq for FoundIn {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `path` with each `..` and the name before it left out.
fn without_parents(path: &Path) -> PathBuf {
    let mut flat = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            flat.pop();
        } else {
            flat.push(part);
        }
    }
    flat
}

/// Where `path` itself is: its name in the real path of the folder holding it. Unlike its real path, it stays when a link
/// takes the place of `path`.
fn place(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => resolved(parent).join(name),
        _ => resolved(path),
    }
}

/// Whether two paths end in the same name, ignoring letter case.
fn same_name(a: &Path, b: &Path) -> bool {
    match (a.file_name(), b.file_name()) {
        (Some(a), Some(b)) => a == b || a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase(),
        _ => false,
    }
}

/// The real path of `path`. The parts that don't exist are kept as they are written.
fn resolved(path: &Path) -> PathBuf {
    let path = absolute(path);
    let mut missing = Vec::new();
    let mut at = path.as_path();
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            return missing.into_iter().rev().fold(real, |real, name| real.join(name));
        }
        let (Some(parent), Some(name)) = (at.parent(), at.file_name()) else { return path };
        missing.push(name);
        at = parent;
    }
}

/// Opens the font file at `path` without waiting for a writer. With a `confinement`, the opened file must be inside its
/// folders, whatever `path` led to before.
pub(crate) fn open_font(path: &Path, confinement: Option<&Confinement>) -> Result<File, FontFileError> {
    let file = crate::scan::open_nonblocking(path)?;
    if !file.metadata()?.is_file() {
        return Err(FontFileError::NotAFont);
    }
    if let Some(confinement) = confinement {
        confinement.check(&file, path)?;
    }
    Ok(file)
}

fn outside() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "the font file is outside the folder it was found in")
}

/// Whether `error` is [`Confinement::check`] refusing the opened file, not the system refusing to open it.
pub(crate) fn is_refused(error: &FontFileError) -> bool {
    matches!(error, FontFileError::Io(e) if e.kind() == io::ErrorKind::PermissionDenied && e.raw_os_error().is_none())
}

/// The real path of the open file `file`, as the system names it. On Linux and Android without `/proc`, see
/// [`same_file_path`]. It also decides for a name ending in ` (deleted)`: the system adds that to the name of a file that
/// was removed, and a file or folder can have such a name itself.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn opened_path(file: &File, path: &Path) -> io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    match std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())) {
        Ok(real) if !real.as_os_str().as_encoded_bytes().ends_with(b" (deleted)") => Ok(real),
        _ => same_file_path(file, path),
    }
}

/// The real path of the open file `file`, as the system names it.
#[cfg(target_vendor = "apple")]
fn opened_path(file: &File, _: &Path) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let path = rustix::fs::getpath(file)?;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(path.into_bytes())))
}

/// The real path of the open file `file`, as the system names it, in the form `std::fs::canonicalize` gives.
#[cfg(windows)]
fn opened_path(file: &File, _: &Path) -> io::Result<PathBuf> {
    winx::file::get_file_path(file)
}

/// The real path of the open file `file`: this system doesn't name open files, so see [`same_file_path`].
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android", target_vendor = "apple"))))]
fn opened_path(file: &File, path: &Path) -> io::Result<PathBuf> {
    same_file_path(file, path)
}

#[cfg(not(any(unix, windows)))]
fn opened_path(_: &File, _: &Path) -> io::Result<PathBuf> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The real path `path` has now, when it still leads to the open file `file` (the same device and inode); an error when
/// it leads to another file. The folders of that real path are opened one in the other without following a link, so one
/// that becomes a link meanwhile is an error too.
#[cfg(all(unix, not(target_vendor = "apple")))]
fn same_file_path(file: &File, path: &Path) -> io::Result<PathBuf> {
    use rustix::fs::{AtFlags, Mode, OFlags};
    // Opening a folder with `O_PATH` needs no permission to list it.
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
    let access = OFlags::PATH;
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
    let access = OFlags::RDONLY;
    let flags = access | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let opened = rustix::fs::fstat(file)?;
    let real = std::fs::canonicalize(path)?;
    let (Some(parent), Some(name)) = (real.parent(), real.file_name()) else { return Err(outside()) };
    let mut dir = rustix::fs::open("/", flags, Mode::empty())?;
    for part in parent.components() {
        if let Component::Normal(part) = part {
            dir = rustix::fs::openat(&dir, part, flags, Mode::empty())?;
        }
    }
    let now = rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if (now.st_dev, now.st_ino) == (opened.st_dev, opened.st_ino) { Ok(real) } else { Err(outside()) }
}

#[cfg(test)]
thread_local! {
    /// Run once by this thread's next scan, after it has listed the font folders and before it opens a file.
    pub(crate) static AFTER_WALK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn walked() {
    if let Some(step) = AFTER_WALK.take() {
        step();
    }
}

#[cfg(all(test, unix, not(target_vendor = "apple")))]
mod tests {
    use super::*;

    /// Where the system does not name open files, a path that leads to another file than the opened one is refused.
    #[test]
    fn a_path_that_leads_to_another_file_does_not_name_the_opened_one() {
        let dir = std::env::temp_dir().join(format!("craft-font-catalog-same-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (opened, other) = (dir.join("opened"), dir.join("other"));
        std::fs::write(&opened, b"one").unwrap();
        std::fs::write(&other, b"two").unwrap();
        let file = File::open(&opened).unwrap();
        assert_eq!(same_file_path(&file, &opened).unwrap(), std::fs::canonicalize(&opened).unwrap());
        assert_eq!(same_file_path(&file, &other).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Linux names a removed file by its old path with ` (deleted)` after it, which can be the path of a confined folder.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_removed_file_is_not_taken_for_a_confined_folder_named_like_it() {
        let dir = std::env::temp_dir().join(format!("craft-font-catalog-deleted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("picked (deleted)");
        std::fs::create_dir_all(&folder).unwrap();
        let (outside, link) = (dir.join("picked"), folder.join("Face.ttf"));
        std::fs::write(&outside, b"outside").unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let confinement = Confinement::new(std::slice::from_ref(&folder));
        let file = File::open(&link).unwrap();
        std::fs::remove_file(&outside).unwrap();
        let checked = confinement.check(&file, &link);
        assert_eq!(checked.map_err(|e| e.kind()), Err(io::ErrorKind::PermissionDenied), "the removed file was outside the folder");

        // A file in the folder whose own name ends that way is still read.
        let inside = folder.join("Inside.ttf (deleted)");
        std::fs::write(&inside, b"inside").unwrap();
        confinement.check(&File::open(&inside).unwrap(), &inside).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
