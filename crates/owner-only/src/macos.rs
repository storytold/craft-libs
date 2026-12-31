//! Access control lists on macOS.
//!
//! A folder can hold entries that every file and folder created in it gets, and those entries count besides the mode
//! bits: a new file with mode `0600` can still be readable by the accounts they name.

use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use exacl::{AclEntry, AclOption};
use rustix::fs::{AtFlags, Mode, OFlags, chmodat, fstat, mkdirat, openat, renameat, statat, unlinkat};
use rustix::io::Errno;

/// Whether the access control list of the file or folder `path` has entries. A link is read itself and not followed. On a
/// volume that keeps no lists (exFAT, FAT32) the answer is no.
pub fn has_access_list(path: &Path) -> io::Result<bool> {
    match exacl::getfacl(path, AclOption::SYMLINK_ACL) {
        Ok(entries) => Ok(!entries.is_empty()),
        Err(e) if e.kind() == io::ErrorKind::Unsupported => Ok(false),
        Err(e) => Err(e),
    }
}

/// Remove every entry of the access control list of the file or folder `path`, so its mode bits alone decide who can use
/// it. One without a list, or on a volume that keeps none (exFAT, FAT32), stays as it is. Files already in a folder keep
/// theirs. A link is an error of kind [`io::ErrorKind::InvalidInput`].
pub fn remove_access_list(path: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    not_a_link(path, &meta)?;
    remove_from(path, &meta)
}

/// [`remove_access_list`] where an entry of the list allows an account something. The whole list is removed then. A list
/// whose entries only refuse, such as the `everyone deny delete` of the folders in a home folder, gives nobody access and
/// stays. A list that can't be read is removed too. On a volume that keeps no lists (exFAT, FAT32), the file or folder
/// stays as it is. The mode bits do not change.
///
/// `meta` is what [`std::fs::symlink_metadata`] gave for `path` when the caller checked its owner and mode. The call fails
/// when `path` names another file or folder before or after the change.
pub fn remove_access_list_that_allows(path: &Path, meta: &Metadata) -> io::Result<()> {
    not_a_link(path, meta)?;
    remove_where(path, meta, |file| should_remove_access_list(exacl::getfacl(file, AclOption::SYMLINK_ACL)))
}

fn should_remove_access_list(list: io::Result<Vec<AclEntry>>) -> bool {
    match list {
        Ok(entries) => entries.iter().any(|entry| entry.allow),
        Err(e) => e.kind() != io::ErrorKind::Unsupported,
    }
}

/// An error of kind [`io::ErrorKind::InvalidInput`] when `meta`, which describes `path`, is that of a link.
fn not_a_link(path: &Path, meta: &Metadata) -> io::Result<()> {
    if meta.is_symlink() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} is a link", path.display())));
    }
    Ok(())
}

/// [`remove_access_list`] for the open file or folder `file`, wherever it was moved to. The list is changed by the name
/// that `file` has at the time of the call. The call fails when another file has that name before or after the change.
pub fn remove_access_list_of(file: &File) -> io::Result<()> {
    remove_from(&path_of(file)?, &file.metadata()?)
}

/// [`remove_access_list`] for the file or folder `file` that the caller opened at `path`. A link at `path` is followed
/// once, and below `path` means the file it leads to.
/// Another process can remove or rename the other names of the file during the call, as one that has just created it
/// does. The call fails when `path` leads to another file before or after the change. On a volume where a file can't be
/// found by its number, the list is changed by the path, and a file that takes the path between the check and the change
/// can lose its list.
pub fn remove_access_list_opened_at(path: &Path, file: &File) -> io::Result<()> {
    remove_opened_at(path, &file.metadata()?)
}

/// [`remove_access_list_opened_at`] for the file or folder that `meta` describes.
fn remove_opened_at(path: &Path, meta: &Metadata) -> io::Result<()> {
    if std::fs::symlink_metadata(path)?.is_symlink() {
        return remove_from(&std::fs::canonicalize(path)?, meta);
    }
    remove_from(path, meta)
}

/// [`remove_access_list_opened_at`] where the mode of `file` lets only its owner use it. Any other file keeps its list
/// and the call succeeds: an entry can refuse an account what the mode allows, so removing the list could let more
/// accounts use the file. The mode is the one at the start of the call.
pub fn remove_access_list_if_private(path: &Path, file: &File) -> io::Result<()> {
    let meta = file.metadata()?;
    if meta.mode() & 0o077 != 0 { Ok(()) } else { remove_opened_at(path, &meta) }
}

/// Make the existing file or folder `path`, which the current user must own, private to that user: no permission bits
/// for the group and others, and no access control list. The owner can read and write it afterwards (and search a
/// folder), also when only an entry of the list allowed that before. On a volume that keeps no lists (exFAT, FAT32) only
/// the mode is changed. A link is an error of kind [`io::ErrorKind::InvalidInput`].
///
/// The mode changes first, because an entry of the list can refuse an account what the mode allows. When the list can't
/// be removed after that, the call fails and the file keeps the list with the new mode.
pub fn restrict_to_owner_where_kept(path: &Path) -> io::Result<()> {
    restrict_with(path, remove_from)
}

/// [`restrict_to_owner_where_kept`] with `remove` to remove the list.
fn restrict_with(path: &Path, remove: impl FnOnce(&Path, &Metadata) -> io::Result<()>) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    not_a_link(path, &meta)?;
    let mode = if meta.is_dir() || meta.mode() & 0o100 != 0 { Mode::RWXU } else { Mode::RUSR | Mode::WUSR };
    if meta.mode() & 0o777 != u32::from(mode.as_raw_mode()) {
        // Not through an open file, since the mode or an entry of the list can keep the user from opening it.
        chmodat(rustix::fs::CWD, by_id(path, &meta), mode, AtFlags::SYMLINK_NOFOLLOW)?;
    }
    remove(path, &meta)
}

/// The path that the open file or folder `file` has now.
fn path_of(file: &File) -> io::Result<PathBuf> {
    Ok(PathBuf::from(OsString::from_vec(rustix::fs::getpath(file)?.into_bytes())))
}

/// Whether `path` names the file or folder that `meta` describes. A link is not followed.
fn is_at(path: &Path, meta: &Metadata) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|now| (now.dev(), now.ino()) == (meta.dev(), meta.ino()))
}

/// A path to the file or folder that `meta` describes and `path` names: its `/.vol/<volume>/<file>` path, which a rename
/// does not lead to another file, or `path` on a volume without such paths (exFAT, FAT32, some network shares).
fn by_id(path: &Path, meta: &Metadata) -> PathBuf {
    let id = PathBuf::from(format!("/.vol/{}/{}", meta.dev(), meta.ino()));
    if is_at(&id, meta) { id } else { path.to_path_buf() }
}

/// Create the file `path`, which must not exist yet, with mode `0600`, without an access control list, and open it for
/// writing. The returned file never had a list. An empty file with the folder's list can be at `path` briefly before
/// it is replaced.
pub fn open_new_file_without_list(path: &Path) -> io::Result<File> {
    let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    replace_if_listed(rustix::fs::CWD, path, file)
}

/// Give back `file` when it has no access control list. Otherwise replace it with a new empty file with mode `0600` and
/// without a list, and give that one back, open for writing. `file` must be the new, empty file that `path` names, seen
/// from the open folder `dir`; a file that another program put there or wrote to is not replaced, and the call fails.
/// That is checked right before the rename or the removal. What another program writes between the two is lost.
///
/// The new file never has a list, so nobody can have it open from before the list was gone. It is created in a private
/// folder beside `path` and renamed over `file`. When that fails, `file` is removed where the folder allows it.
pub fn replace_if_listed(dir: BorrowedFd<'_>, path: &Path, file: File) -> io::Result<File> {
    let ours = fstat(&file)?;
    let meta = file.metadata()?;
    // On a volume without paths by id the list is read by name, so the name must hold `file` before and after that.
    let listed = path_of(&file).and_then(|now| {
        let now = by_id(&now, &meta);
        Ok(!is_at(&now, &meta) || has_access_list(&now)? || !is_at(&now, &meta))
    });
    let still_empty = || {
        let now = statat(dir, path, AtFlags::SYMLINK_NOFOLLOW)?;
        if (now.st_dev, now.st_ino, now.st_size) == (ours.st_dev, ours.st_ino, 0) {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("another program wrote {} first", path.display())))
        }
    };
    if !listed.unwrap_or(true) {
        still_empty()?;
        return Ok(file);
    }
    let replaced = create_beside(dir, path, still_empty);
    if replaced.is_err() && still_empty().is_ok() {
        let _ = unlinkat(dir, path, AtFlags::empty());
    }
    replaced
}

/// Creates an empty file in a new private folder beside `path` and renames it over `path` once `may_replace` agrees.
fn create_beside(dir: BorrowedFd<'_>, path: &Path, may_replace: impl Fn() -> io::Result<()>) -> io::Result<File> {
    /// The file's name in the private folder.
    const NAME: &str = "new";
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let holder = loop {
        let holder = path.with_file_name(format!(".craft-private-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match mkdirat(dir, &holder, Mode::RWXU) {
            // An ended process with the same id can have left one.
            Err(Errno::EXIST) => {}
            made => break made.map(|()| holder)?,
        }
    };
    let placed = openat(dir, &holder, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())
        .map_err(io::Error::from)
        .and_then(|folder| {
            let folder = File::from(folder);
            remove_from(&path_of(&folder)?, &folder.metadata()?)?;
            let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let file = openat(&folder, NAME, flags, Mode::RUSR | Mode::WUSR)?;
            let renamed = may_replace().and_then(|()| Ok(renameat(&folder, NAME, dir, path)?));
            if renamed.is_err() {
                let _ = unlinkat(&folder, NAME, AtFlags::empty());
            }
            renamed.map(|()| File::from(file))
        });
    let _ = unlinkat(dir, &holder, AtFlags::REMOVEDIR);
    placed
}

/// Removes the list of `path`, which must be the file or folder that `meta` describes before and after the change.
fn remove_from(path: &Path, meta: &Metadata) -> io::Result<()> {
    // A list that can't be read is removed too.
    remove_where(path, meta, |file| has_access_list(file).unwrap_or(true))
}

/// [`remove_from`] where `unwanted` says so. It gets a path that leads to the file or folder that `meta` describes.
fn remove_where(path: &Path, meta: &Metadata, unwanted: impl Fn(&Path) -> bool) -> io::Result<()> {
    let still_there = || {
        if is_at(path, meta) { Ok(()) } else { Err(io::Error::other(format!("{} was replaced while its access was changed", path.display()))) }
    };
    still_there()?;
    let file = by_id(path, meta);
    if unwanted(&file) {
        exacl::setfacl(&[&file], &[], AclOption::SYMLINK_ACL)?;
    }
    still_there()
}

/// Create the folder `dir`, which must not exist yet, with mode `0700` and without the access control list that its
/// parent gives new folders. On a volume that keeps no lists it is a folder with that mode. A folder whose list can't be
/// removed is removed again, and the call fails.
pub fn create_private_dir_where_kept(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(dir)?;
    let private = remove_access_list(dir);
    if private.is_err() {
        let _ = std::fs::remove_dir(dir);
    }
    private
}

/// [`create_private_dir_where_kept`] for `dir` and each folder above it that does not exist yet, as
/// [`std::fs::create_dir_all`] creates them. A folder that exists keeps the access control list it has.
pub fn create_private_dir_all_where_kept(dir: &Path) -> io::Result<()> {
    super::create_dir_all_with(dir, create_private_dir_where_kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    /// A new folder that gives the files and folders created in it an entry for every account.
    fn shared_folder(tag: &str) -> craft_testkit::temp::TempDir {
        let dir = craft_testkit::temp::TempDir::new(tag).unwrap();
        let entry = "everyone allow read,execute,file_inherit,directory_inherit";
        let chmod = std::process::Command::new("/bin/chmod").args(["+a", entry]).arg(dir.path()).output().unwrap();
        assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
        dir
    }

    fn shared(path: &Path) -> bool {
        has_access_list(path).unwrap()
    }

    fn names(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    /// The file that had the list is another one, so a handle to it from before does not read what is written.
    #[test]
    fn a_new_file_with_a_list_is_replaced_by_one_without() {
        use std::io::{Read as _, Write as _};
        let root = shared_folder("access-list-new-file");
        let path = root.path().join("file");
        let listed = File::create(&path).unwrap();
        assert!(shared(&path));
        let mut early = File::open(&path).unwrap();
        let mut file = replace_if_listed(rustix::fs::CWD, &path, listed).unwrap();
        file.write_all(b"work").unwrap();
        assert!(!shared(&path));
        assert_eq!(std::fs::read(&path).unwrap(), b"work");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(early.read_to_end(&mut Vec::new()).unwrap(), 0);
        let made = root.path().join("made");
        let empty = open_new_file_without_list(&made).unwrap();
        let before = empty.metadata().unwrap().ino();
        let mut file = replace_if_listed(rustix::fs::CWD, &made, empty).unwrap();
        assert_eq!(file.metadata().unwrap().ino(), before);
        file.write_all(b"work").unwrap();
        assert!(!shared(&made));
        assert_eq!(open_new_file_without_list(&made).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&made).unwrap(), b"work");
        assert_eq!(names(root.path()), 2, "the private folder is gone");
    }

    #[test]
    fn a_new_file_that_another_program_wrote_or_replaced_stays() {
        let root = shared_folder("access-list-taken");
        let (written, replaced) = (root.path().join("written"), root.path().join("replaced"));
        let file = File::create(&written).unwrap();
        std::fs::write(&written, b"theirs").unwrap();
        assert_eq!(replace_if_listed(rustix::fs::CWD, &written, file).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        let file = File::create(&replaced).unwrap();
        std::fs::rename(&replaced, root.path().join("moved")).unwrap();
        std::fs::write(&replaced, b"theirs").unwrap();
        assert_eq!(replace_if_listed(rustix::fs::CWD, &replaced, file).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        for path in [&written, &replaced] {
            assert_eq!(std::fs::read(path).unwrap(), b"theirs");
        }
        assert_eq!(names(root.path()), 3, "the private folder is gone");
    }

    #[test]
    fn a_file_without_a_list_that_was_moved_away_is_refused() {
        let root = shared_folder("access-list-moved");
        let path = root.path().join("file");
        let file = open_new_file_without_list(&path).unwrap();
        std::fs::rename(&path, root.path().join("moved")).unwrap();
        std::fs::write(&path, b"theirs").unwrap();
        assert_eq!(replace_if_listed(rustix::fs::CWD, &path, file).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
    }

    #[test]
    fn a_private_folder_cannot_be_made_in_a_read_only_folder() {
        let root = shared_folder("access-list-read-only");
        let path = root.path().join("file");
        let file = File::create(&path).unwrap();
        assert!(shared(&path));
        let mode = std::fs::metadata(root.path()).unwrap().permissions();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let result = replace_if_listed(rustix::fs::CWD, &path, file);
        std::fs::set_permissions(root.path(), mode).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(names(root.path()), 1);
        assert!(shared(&path));
    }

    #[test]
    fn a_file_and_a_folder_lose_their_inherited_list_and_nothing_else_does() {
        let root = shared_folder("access-list-removed");
        let (file, folder, other) = (root.path().join("file"), root.path().join("folder"), root.path().join("other"));
        std::fs::create_dir(&folder).unwrap();
        for path in [&file, &other, &folder.join("inside")] {
            std::fs::write(path, b"work").unwrap();
        }
        assert_eq!([&file, &folder, &other].map(|path| shared(path)), [true, true, true]);
        remove_access_list(&file).unwrap();
        remove_access_list(&folder).unwrap();
        // One without a list stays as it is.
        remove_access_list(&folder).unwrap();
        assert_eq!([&file, &folder, &other, &folder.join("inside")].map(|path| shared(path)), [false, false, true, true]);
        assert_eq!(std::fs::read(&file).unwrap(), b"work");
        std::fs::write(folder.join("new"), b"").unwrap();
        assert!(!shared(&folder.join("new")));
    }

    #[test]
    fn an_open_file_loses_its_list_and_another_one_with_its_name_does_not() {
        let root = shared_folder("access-list-open");
        let (name, moved) = (root.path().join("name"), root.path().join("moved"));
        let file = File::create(&name).unwrap();
        std::fs::rename(&name, &moved).unwrap();
        std::fs::write(&name, b"theirs").unwrap();
        assert!(shared(&moved));
        remove_access_list_of(&file).unwrap();
        assert!(!shared(&moved) && shared(&name));

        let gone = File::open(&name).unwrap();
        std::fs::remove_file(&name).unwrap();
        std::fs::write(&name, b"theirs").unwrap();
        assert!(remove_access_list_of(&gone).is_err());
        assert!(shared(&name));
    }

    #[test]
    fn a_file_that_its_mode_opens_to_others_keeps_its_list() {
        let root = shared_folder("access-list-by-mode");
        let path = root.path().join("file");
        let file = File::create(&path).unwrap();
        for mode in [0o644, 0o640, 0o604] {
            file.set_permissions(std::fs::Permissions::from_mode(mode)).unwrap();
            remove_access_list_if_private(&path, &file).unwrap();
            assert!(shared(&path), "{mode:o}");
        }
        file.set_permissions(std::fs::Permissions::from_mode(0o600)).unwrap();
        remove_access_list_if_private(&path, &file).unwrap();
        assert!(!shared(&path));
    }

    #[test]
    fn a_file_opened_by_its_path_or_a_link_loses_its_list_and_a_replacement_does_not() {
        let root = shared_folder("access-list-opened-at");
        let (first, name, link) = (root.path().join("first"), root.path().join("name"), root.path().join("link"));
        std::os::unix::fs::symlink(&name, &link).unwrap();
        for opened in [&name, &link] {
            std::fs::write(&first, b"work").unwrap();
            std::fs::hard_link(&first, &name).unwrap();
            let file = File::open(opened).unwrap();
            // The writer of a new file removes its first name.
            std::fs::remove_file(&first).unwrap();
            assert!(shared(&name));
            remove_access_list_opened_at(opened, &file).unwrap();
            assert!(!shared(&name));

            std::fs::remove_file(&name).unwrap();
            assert_eq!(remove_access_list_opened_at(opened, &file).unwrap_err().kind(), io::ErrorKind::NotFound);
            std::fs::write(&name, b"theirs").unwrap();
            assert!(remove_access_list_opened_at(opened, &file).is_err());
            assert!(shared(&name));
            std::fs::remove_file(&name).unwrap();
        }
    }

    #[test]
    fn a_link_is_refused_and_its_target_keeps_its_list() {
        let root = shared_folder("access-list-link");
        let (target, link) = (root.path().join("target"), root.path().join("link"));
        std::fs::write(&target, b"work").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(remove_access_list(&link).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        let meta = std::fs::symlink_metadata(&link).unwrap();
        assert_eq!(remove_access_list_that_allows(&link, &meta).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(restrict_to_owner_where_kept(&link).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode(), mode);
        assert!(shared(&target));
    }

    #[test]
    fn a_folder_loses_a_list_that_allows_something_and_keeps_one_that_only_refuses() {
        let root = craft_testkit::temp::TempDir::new("access-list-allows").unwrap();
        let dir = root.path().join("folder");
        std::fs::create_dir(&dir).unwrap();
        let add = |entry: &str| {
            let chmod = std::process::Command::new("/bin/chmod").args(["+a", entry]).arg(&dir).output().unwrap();
            assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
        };
        let meta = std::fs::symlink_metadata(&dir).unwrap();
        remove_access_list_that_allows(&dir, &meta).unwrap();
        add("everyone deny delete");
        remove_access_list_that_allows(&dir, &meta).unwrap();
        assert!(shared(&dir));
        add("everyone allow add_file,delete_child");
        // Another folder than the one that was checked keeps its list.
        let other = std::fs::symlink_metadata(root.path()).unwrap();
        assert!(remove_access_list_that_allows(&dir, &other).is_err());
        assert!(shared(&dir));
        remove_access_list_that_allows(&dir, &meta).unwrap();
        assert!(!shared(&dir));
    }

    #[test]
    fn an_unreadable_list_is_removed_on_a_volume_that_keeps_lists() {
        assert!(!should_remove_access_list(Err(io::ErrorKind::Unsupported.into())));
        assert!(should_remove_access_list(Err(io::ErrorKind::PermissionDenied.into())));
    }

    #[test]
    fn a_folder_moved_while_its_list_is_checked_is_refused_even_if_the_list_can_stay() {
        let root = craft_testkit::temp::TempDir::new("access-list-check-moved").unwrap();
        let dir = root.path().join("folder");
        std::fs::create_dir(&dir).unwrap();
        let meta = std::fs::symlink_metadata(&dir).unwrap();
        let result = remove_where(&dir, &meta, |_| {
            std::fs::rename(&dir, root.path().join("moved")).unwrap();
            false
        });
        assert!(result.is_err());
    }

    /// Neither the mode `0044` nor the list lets the owner open the file, and the list refuses everyone else too.
    #[test]
    fn a_file_that_its_owner_cannot_open_becomes_private_before_its_list_goes() {
        let root = craft_testkit::temp::TempDir::new("access-list-restricted").unwrap();
        let (file, folder) = (root.path().join("file"), root.path().join("folder"));
        std::fs::write(&file, b"work").unwrap();
        std::fs::create_dir(&folder).unwrap();
        for path in [&file, &folder] {
            let chmod = std::process::Command::new("/bin/chmod").args(["+a", "everyone deny read"]).arg(path).output().unwrap();
            assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o044)).unwrap();
        }
        let mode = |path: &Path| std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
        let refused = restrict_with(&file, |_, _| Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!((mode(&file), shared(&file)), (0o600, true));
        for path in [&file, &folder] {
            restrict_to_owner_where_kept(path).unwrap();
            assert!(!shared(path), "{}", path.display());
        }
        assert_eq!((mode(&file), mode(&folder)), (0o600, 0o700));
        assert_eq!(std::fs::read(&file).unwrap(), b"work");
    }

    /// The path by id leads to the file itself, also while its name holds a file without a list.
    #[test]
    fn a_list_is_read_from_the_file_and_not_from_its_name() {
        let root = shared_folder("access-list-by-id");
        let (path, clean) = (root.path().join("file"), root.path().join("clean"));
        std::fs::write(&path, b"work").unwrap();
        open_new_file_without_list(&clean).unwrap();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        let file = by_id(&path, &meta);
        std::fs::rename(&path, root.path().join("moved")).unwrap();
        std::fs::rename(&clean, &path).unwrap();
        assert!(!shared(&path));
        assert!(is_at(&file, &meta) && shared(&file));
        assert!(remove_from(&path, &meta).is_err());
        assert!(shared(&root.path().join("moved")));
    }

    #[test]
    fn another_file_at_the_path_keeps_its_list() {
        let root = shared_folder("access-list-replaced");
        let (file, other) = (root.path().join("file"), root.path().join("other"));
        for path in [&file, &other] {
            std::fs::write(path, b"work").unwrap();
        }
        let meta = std::fs::symlink_metadata(&file).unwrap();
        assert!(remove_from(&other, &meta).is_err());
        assert!(shared(&other));
    }

    #[test]
    fn new_private_folders_have_no_list_and_the_one_that_exists_keeps_its_own() {
        let root = shared_folder("access-list-folders");
        let (app, copies) = (root.path().join("app"), root.path().join("app/copies"));
        create_private_dir_all_where_kept(&copies).unwrap();
        create_private_dir_all_where_kept(&copies).unwrap();
        for dir in [&app, &copies] {
            assert!(!shared(dir), "{}", dir.display());
            assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700, "{}", dir.display());
        }
        assert!(shared(root.path()));
        assert_eq!(create_private_dir_where_kept(&copies).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    }
}
