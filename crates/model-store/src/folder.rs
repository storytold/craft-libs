//! The program's folder for this user, and the lock that lets only one SideCraft run for a user.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LOCK: &str = "lock";
const ENDING: &str = "ending";
/// How long a program that starts waits for one that is ending.
const LEAVING: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_millis(50);

/// The folder of this user, which is made when it is missing.
pub fn data() -> io::Result<PathBuf> {
    let folder = place().ok_or_else(|| io::Error::other("the system does not say where programs keep their data"))?;
    create(&folder)?;
    // a person can have moved the folder to another disk, with a link in its place
    restrict(&folder.canonicalize()?)?;
    Ok(folder)
}

/// An absolute path from the environment.
fn variable(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
}

/// Where the folder of this user is, or will be.
#[cfg(windows)]
pub fn place() -> Option<PathBuf> {
    Some(variable("LOCALAPPDATA")?.join("SideCraft"))
}

/// Where the folder of this user is, or will be.
#[cfg(target_os = "macos")]
pub fn place() -> Option<PathBuf> {
    Some(variable("HOME")?.join("Library").join("Application Support").join("SideCraft"))
}

/// Where the folder of this user is, or will be.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn place() -> Option<PathBuf> {
    let data = variable("XDG_DATA_HOME").or_else(|| Some(variable("HOME")?.join(".local").join("share")))?;
    Some(data.join("sidecraft"))
}

/// Makes a folder that only this user can open. One that exists is made private too, and a link is an
/// error. A disk that keeps no access rights, such as one with FAT32, has an ordinary folder.
pub fn make(folder: &Path) -> io::Result<()> {
    create(folder)?;
    restrict(folder)
}

#[cfg(any(windows, target_os = "macos"))]
use craft_owner_only::{create_private_dir_all_where_kept as create, restrict_to_owner_where_kept as restrict};

#[cfg(not(any(windows, target_os = "macos")))]
fn create(folder: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn restrict(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let data = std::fs::symlink_metadata(folder)?;
    if !data.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    if data.permissions().mode() & 0o777 == 0o700 {
        return Ok(());
    }
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).or_else(|e| {
        // a disk with FAT32 refuses this, and every disk does for a folder of another user
        if e.kind() == io::ErrorKind::PermissionDenied && !keeps_modes(folder)? { Ok(()) } else { Err(e) }
    })
}

/// Whether a new folder in this one gets the mode that it was made with.
#[cfg(not(any(windows, target_os = "macos")))]
fn keeps_modes(folder: &Path) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt as _;

    let new = folder.join(format!(".mode-{}", std::process::id()));
    create(&new)?;
    let data = std::fs::symlink_metadata(&new);
    let _ = std::fs::remove_dir(&new);
    Ok(data?.permissions().mode() & 0o077 == 0)
}

/// Held for as long as the program runs. The system releases it when the program ends in any way.
#[derive(Debug)]
pub struct Lock {
    /// The file that is there when the one with the lock is ending.
    leaving: PathBuf,
    file: File,
}

impl Lock {
    /// `None` when another SideCraft runs for this user.
    ///
    /// A SideCraft that is ending still has the lock and serves nobody, so this waits for it. `serves` tells
    /// whether the one with the lock can be found by apps.
    pub fn take(folder: &Path, serves: impl Fn() -> bool) -> io::Result<Option<Self>> {
        let file = craft_atomic::open_lock_file(&folder.join(LOCK))?;
        let leaving = folder.join(ENDING);
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => {
                    let _ = std::fs::remove_file(&leaving);
                    return Ok(Some(Self { leaving, file }));
                }
                Err(TryLockError::Error(e)) => return Err(e),
                Err(TryLockError::WouldBlock) if start.elapsed() > LEAVING || (serves() && !leaving.exists()) => {
                    return Ok(None);
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(LOOK),
            }
        }
    }

    /// Tells a program that starts from now on to wait for the lock, although apps can still find this one.
    pub fn leave(&self) {
        let _ = craft_atomic::open_lock_file(&self.leaving);
    }
}

impl Drop for Lock {
    /// A child that is starting can have a copy of the open file for a moment, and the lock would last as long.
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::store::tests::Place;

    #[test]
    fn a_program_that_ends_makes_place_for_the_next_one() {
        let place = Place::new("lock");
        let folder = &place.0;
        make(folder).unwrap();
        let first = Lock::take(folder, || true).unwrap();
        assert!(first.is_some());
        assert!(Lock::take(folder, || true).unwrap().is_none());
        // the one with the lock is ending: it cannot be found any more, and then its lock goes
        let first = RefCell::new(first);
        let next = Lock::take(folder, || {
            first.borrow_mut().take();
            false
        });
        let next = RefCell::new(next.unwrap());
        // this one says that it is ending, and apps can still find it
        next.borrow().as_ref().unwrap().leave();
        let looks = Cell::new(0);
        let last = Lock::take(folder, || {
            looks.set(looks.get() + 1);
            if looks.get() == 2 {
                next.borrow_mut().take();
            }
            true
        });
        assert!(last.unwrap().is_some());
        assert!(!folder.join(ENDING).exists());
    }

    #[test]
    fn the_lock_goes_with_its_holder_when_a_copy_of_its_file_is_open() {
        let place = Place::new("lockcopy");
        make(&place.0).unwrap();
        let lock = Lock::take(&place.0, || true).unwrap().unwrap();
        let _copy = lock.file.try_clone().unwrap();
        drop(lock);
        assert!(Lock::take(&place.0, || true).unwrap().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_does_not_follow_a_link() {
        let place = Place::new("locklink");
        make(&place.0).unwrap();
        let outside = place.0.join("outside");
        std::os::unix::fs::symlink(&outside, place.0.join(LOCK)).unwrap();
        assert!(Lock::take(&place.0, || true).is_err());
        assert!(!outside.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_others_could_open_becomes_private() {
        use std::os::unix::fs::PermissionsExt as _;

        let place = Place::new("private");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let folder = place.0.join("a");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        make(&folder).unwrap();
        assert_eq!(mode(&folder), 0o700);
        make(&folder.join("b")).unwrap();
        assert_eq!(mode(&folder.join("b")), 0o700);

        // a link could lead to a folder of something else
        let link = place.0.join("link");
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(make(&link).is_err());
        assert_eq!(mode(&folder), 0o755);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_disk_that_keeps_modes_is_known() {
        let place = Place::new("modes");
        make(&place.0).unwrap();
        assert!(keeps_modes(&place.0).unwrap());
        assert_eq!(std::fs::read_dir(&place.0).unwrap().count(), 0);
    }

    /// The temporary folder of a user also lets the group of the administrators in.
    #[cfg(windows)]
    #[test]
    fn a_folder_that_others_could_open_becomes_private() {
        use craft_owner_only::{current_user_sid, foreign_access, sddl_of};

        let place = Place::new("private");
        let me = current_user_sid().unwrap();
        let foreign = |path: &Path| foreign_access(&sddl_of(path).unwrap(), &me);
        let folder = place.0.join("a");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("old.txt"), "a").unwrap();
        assert!(foreign(&folder).is_some());
        make(&folder).unwrap();
        make(&folder.join("b")).unwrap();
        std::fs::write(folder.join("new.txt"), "a").unwrap();
        for path in [&folder, &folder.join("b")] {
            assert_eq!(foreign(path), None, "{}", path.display());
        }
        // the files of a program with administrator rights belong to the group of the administrators, and no
        // other owner is accepted in place of the user
        for path in [&folder.join("old.txt"), &folder.join("new.txt")] {
            let text = sddl_of(path).unwrap().replacen("O:S-1-5-32-544", &format!("O:{me}"), 1);
            assert_eq!(foreign_access(&text, &me), None, "{}", path.display());
        }
    }
}
