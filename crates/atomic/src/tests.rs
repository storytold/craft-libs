//! Tests for the atomic save engine.

use super::*;
use std::cell::Cell;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        #[cfg(not(target_arch = "wasm32"))]
        let pid = std::process::id();
        #[cfg(target_arch = "wasm32")]
        let pid = 0;
        let d = std::env::temp_dir().join(format!("craft-atomic-{tag}-{pid}-{}", N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).ok();
        Self(d)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn assert_no_temp(dir: &Path) {
    let leftovers: Vec<_> = std::fs::read_dir(dir)
        .ok()
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".craft_tmp")).collect())
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "temporary files left behind: {leftovers:?}");
}

const ORIGINAL: &[u8] = b"the user's precious original document";

#[derive(Default)]
struct Faulty {
    events: std::cell::RefCell<Vec<&'static str>>,
    creations: std::cell::RefCell<Vec<(PathBuf, NewFilePermissions)>>,
    fail_sync: bool,
    locked_renames: Cell<u32>,
    renames: Cell<u32>,
    permission_error: Option<io::ErrorKind>,
    /// Simulate a share that refuses every rename.
    refuse_renames: bool,
    refuse_hard_links: bool,
    /// The portal entry and the host location it reports.
    portal_names: Option<(PathBuf, PathBuf)>,
    /// Internal recovery copies can have a different name on the host.
    hidden_portal_recovery: bool,
    /// The first lookups of the portal entry report no name, as before the copy into an existing file.
    portal_quiet_lookups: Cell<u32>,
    /// A failed lookup of the portal's name, once the entry is asked for.
    portal_lookup_error: Option<io::ErrorKind>,
    fail_recovery_create: bool,
    #[cfg(unix)]
    remove_after_create: Option<PathBuf>,
    /// Give this file an access control list at the first flush after a refused rename.
    #[cfg(target_os = "macos")]
    share_after_rename: Option<PathBuf>,
    /// Simulate a share that refuses new staging files in this folder.
    refuse_stage_in: Option<PathBuf>,
    /// The kind of that refusal, `PermissionDenied` when unset.
    stage_refusal: Option<io::ErrorKind>,
    /// After a refused rename, this many more flushes work and the next fail.
    syncs_after_rename: Option<u32>,
    syncs_left: Cell<Option<u32>>,
    /// Before refusing a rename, put a file at the name the old content would be copied to.
    plant_old: bool,
    /// Fail the folder flush after the file is in place with this kind.
    sync_dir_error: Option<io::ErrorKind>,
    /// Simulate a network filesystem exposing the same fixed mode on every new file.
    #[cfg(unix)]
    fixed_mode: Option<u32>,
    /// Simulate a filesystem that refuses the stage's group change.
    #[cfg(unix)]
    fail_set_group: bool,
}

/// A file gets a new name on a volume with and without hard links, and never replaces another. Where the renames are
/// refused too, it keeps its name.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_file_gets_a_new_name_without_hard_links_and_never_replaces_another() {
    for (refuse_hard_links, refuse_renames) in [(false, false), (true, false), (true, true)] {
        let works = !refuse_renames;
        let d = TempDir::new("rename-new");
        let (from, to, taken) = (d.0.join("from"), d.0.join("to"), d.0.join("taken"));
        std::fs::write(&from, b"work").unwrap();
        std::fs::write(&taken, b"other").unwrap();
        let fs = Faulty { refuse_hard_links, refuse_renames, ..Default::default() };
        let case = format!("refuse_hard_links: {refuse_hard_links}, refuse_renames: {refuse_renames}");
        assert_eq!(rename_new_custom(&fs, &from, &taken).unwrap_err().kind(), io::ErrorKind::AlreadyExists, "{case}");
        assert_eq!((std::fs::read(&from).unwrap(), std::fs::read(&taken).unwrap()), (b"work".to_vec(), b"other".to_vec()), "{case}");
        assert_eq!(rename_new_custom(&fs, &from, &to).is_ok(), works, "{case}");
        assert_eq!(std::fs::read(if works { &to } else { &from }).unwrap(), b"work", "{case}");
        assert_eq!((from.exists(), to.exists()), (!works, works), "{case}");
        assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 2, "{case}: no other file is left");
    }
}

/// A file system without hard links. With `exclusive`, its other calls are the real ones; otherwise it has no rename
/// that refuses to replace a file, and another program makes a new file at the old name after each rename, or the
/// rename fails with `rename_error`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct NoLinks {
    exclusive: bool,
    rename_error: Option<io::ErrorKind>,
    /// Another program replaces the empty file at the new name with an empty file of its own.
    replaced: Option<PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
impl AtomicFs for NoLinks {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        assert!(!self.exclusive, "no empty file is made where one step does it");
        RealFs.create_new(path, permissions)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        RealFs.sync(file)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if let Some(theirs) = &self.replaced {
            // The first call is refused, as while another program has the file open, and the next one finds their file.
            if theirs.exists() {
                std::fs::rename(theirs, to)?;
            }
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        if let Some(kind) = self.rename_error {
            return Err(io::Error::from(kind));
        }
        RealFs.rename(from, to)?;
        std::fs::write(from, b"newer")
    }
    fn hard_link(&self, _: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
    fn rename_exclusive(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.exclusive { RealFs.rename_exclusive(from, to) } else { Err(io::Error::from(io::ErrorKind::Unsupported)) }
    }
    fn set_permissions(&self, file: &File, permissions: std::fs::Permissions) -> io::Result<()> {
        RealFs.set_permissions(file, permissions)
    }
    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        RealFs.set_group(file, gid)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        RealFs.remove(path)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        RealFs.sync_dir(dir)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[test]
fn a_volume_without_hard_links_renames_in_one_step_where_it_can() {
    let d = TempDir::new("rename-exclusive");
    let (from, to, taken) = (d.0.join("from"), d.0.join("to"), d.0.join("taken"));
    std::fs::write(&from, b"work").unwrap();
    std::fs::write(&taken, b"").unwrap();
    let fs = NoLinks { exclusive: true, ..Default::default() };
    assert_eq!(rename_new_custom(&fs, &from, &taken).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&from).unwrap(), b"work");
    rename_new_custom(&fs, &from, &to).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"work");
    assert!(!from.exists());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_new_file_at_the_old_name_stays_after_a_rename() {
    let d = TempDir::new("rename-old-name");
    let (from, to) = (d.0.join("from"), d.0.join("to"));
    std::fs::write(&from, b"work").unwrap();
    rename_new_custom(&NoLinks::default(), &from, &to).unwrap();
    assert_eq!((std::fs::read(&from).unwrap(), std::fs::read(&to).unwrap()), (b"newer".to_vec(), b"work".to_vec()));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_new_name_on_another_volume_is_an_error_and_leaves_nothing_there() {
    let d = TempDir::new("rename-other-volume");
    let (from, to) = (d.0.join("from"), d.0.join("to"));
    std::fs::write(&from, b"work").unwrap();
    let fs = NoLinks { rename_error: Some(io::ErrorKind::CrossesDevices), ..Default::default() };
    assert_eq!(rename_new_custom(&fs, &from, &to).unwrap_err().kind(), io::ErrorKind::CrossesDevices);
    assert_eq!(std::fs::read(&from).unwrap(), b"work");
    assert!(!to.exists());
}

/// Their empty file has the name when the refused rename is over, so it is not removed.
#[cfg(any(unix, windows))]
#[test]
fn an_empty_file_of_another_program_at_the_new_name_stays() {
    let d = TempDir::new("rename-taken-empty");
    let (from, to, theirs) = (d.0.join("from"), d.0.join("to"), d.0.join("theirs"));
    std::fs::write(&from, b"work").unwrap();
    std::fs::write(&theirs, b"").unwrap();
    let fs = NoLinks { replaced: Some(theirs), ..Default::default() };
    rename_new_custom(&fs, &from, &to).unwrap_err();
    assert_eq!((std::fs::read(&from).unwrap(), std::fs::read(&to).unwrap()), (b"work".to_vec(), Vec::new()));
}

/// Private files on macOS in a folder whose access control list gives every account an entry on new files.
#[cfg(target_os = "macos")]
mod folder_entries {
    use super::*;

    fn shared_folder(tag: &str) -> TempDir {
        let d = TempDir::new(tag);
        let entry = "everyone allow read,file_inherit,directory_inherit";
        let chmod = std::process::Command::new("/bin/chmod").args(["+a", entry]).arg(&d.0).output().unwrap();
        assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
        d
    }

    fn has_entries(path: &Path) -> bool {
        craft_owner_only::has_access_list(path).unwrap()
    }

    /// The list is gone before the callback writes, and the finished file has none, in each write that makes a private
    /// file. An ordinary file keeps the entries, also when it replaces one.
    #[test]
    fn a_private_file_does_not_get_them_and_an_ordinary_file_does() {
        let ordinary = WriteOptions::default();
        let private = ordinary.with_new_file_permissions(NewFilePermissions::Private);
        let replacement = ordinary.with_private_replacement(true);
        for (name, options, exists, expected) in [
            ("private new", private, false, false),
            ("private over an old file", private, true, false),
            ("private replacement", replacement, true, false),
            ("ordinary new", ordinary, false, true),
            ("ordinary over an old file", ordinary, true, true),
        ] {
            for checked in [false, true] {
                let d = shared_folder("folder-entries");
                let path = d.0.join("doc");
                if exists {
                    std::fs::write(&path, b"old").unwrap();
                }
                let while_written = Cell::new(None);
                let fill = |f: &mut File| {
                    let stage = std::fs::read_dir(&d.0)?.flatten().map(|e| e.path()).find(|p| *p != path);
                    while_written.set(stage.map(|p| has_entries(&p)));
                    f.write_all(b"new")
                };
                if checked {
                    options.atomic_write_checked(&path, fill, |_| Ok(())).unwrap();
                } else {
                    options.atomic_write_with(&path, fill).unwrap();
                }
                assert_eq!((while_written.get(), has_entries(&path)), (Some(expected), expected), "{name}, checked: {checked}");
                assert_eq!(std::fs::read(&path).unwrap(), b"new", "{name}, checked: {checked}");
            }
        }
    }

    /// A copy into an existing file would keep that file's entries.
    #[test]
    fn a_private_save_is_not_copied_into_a_file_that_has_them() {
        let private = WriteOptions::default().with_copy_when_refused(true).with_new_file_permissions(NewFilePermissions::Private);
        for shared in [true, false] {
            let d = if shared { shared_folder("folder-entries-existing") } else { TempDir::new("folder-entries-existing") };
            let path = d.0.join("doc");
            std::fs::write(&path, b"old").unwrap();
            let refused = Faulty { refuse_renames: true, ..Default::default() };
            assert_eq!(private.atomic_write_custom(&refused, NO_RETRY, &path, b"new").is_err(), shared);
            assert_eq!(std::fs::read(&path).unwrap(), if shared { b"old" } else { b"new" });
        }
    }

    /// The file gets a list after the rename was refused, while the recovery copies are made.
    #[test]
    fn a_private_save_is_not_copied_into_a_file_that_gets_them_meanwhile() {
        let private = copying().with_new_file_permissions(NewFilePermissions::Private);
        let d = TempDir::new("folder-entries-late");
        let path = d.0.join("doc");
        std::fs::write(&path, b"old").unwrap();
        let fs = Faulty { refuse_renames: true, refuse_hard_links: true, share_after_rename: Some(path.clone()), ..Default::default() };
        private.atomic_write_custom(&fs, NO_RETRY, &path, b"new").unwrap_err();
        assert!(has_entries(&path));
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        let new = names(&d.0).into_iter().find(|name| name.ends_with(".new")).unwrap();
        assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
    }

    /// The folder lets no other folder be made in it, so the created file can't be replaced.
    #[test]
    fn a_new_private_file_that_would_keep_them_is_an_error_that_names_the_new_content() {
        let private = copying().with_new_file_permissions(NewFilePermissions::Private);
        let d = shared_folder("folder-entries-new-refused");
        let chmod = std::process::Command::new("/bin/chmod").args(["+a", "everyone deny add_subdirectory"]).arg(&d.0).output().unwrap();
        assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
        let path = d.0.join("doc");
        let fs = Faulty { refuse_stage_in: Some(std::fs::canonicalize(&d.0).unwrap()), ..Default::default() };
        let e = private.atomic_write_custom(&fs, NO_RETRY, &path, b"new").unwrap_err();
        assert!(!path.exists());
        let kept = e.to_string().split_once("the new content is kept in ").map(|(_, rest)| PathBuf::from(rest.trim_end_matches(')'))).unwrap();
        assert_eq!(std::fs::read(&kept).unwrap(), b"new");
        std::fs::remove_file(kept).unwrap();
    }

    #[test]
    fn recovery_copies_of_an_ordinary_save_do_not_get_them() {
        let d = shared_folder("folder-entries-recovery");
        let path = d.0.join("doc");
        std::fs::write(&path, b"old").unwrap();
        let fs = Faulty { refuse_renames: true, refuse_hard_links: true, syncs_after_rename: Some(2), ..Default::default() };
        copying().atomic_write_custom(&fs, NO_RETRY, &path, b"new").unwrap_err();
        let files = names(&d.0);
        for (extension, content) in [(".old", b"old"), (".new", b"new")] {
            let name = files.iter().find(|name| name.ends_with(extension)).unwrap();
            let copy = d.0.join(name);
            assert_eq!(std::fs::read(&copy).unwrap(), content);
            assert!(!has_entries(&copy), "{}", copy.display());
        }
    }

    #[test]
    fn an_ordinary_save_can_copy_when_recovery_files_keep_folder_entries() {
        let ordinary = copying();
        let private = ordinary.with_new_file_permissions(NewFilePermissions::Private);
        for (options, content) in [(ordinary, b"new"), (private, b"old")] {
            let d = shared_folder("folder-entries-no-subdirectory");
            let path = d.0.join("doc");
            std::fs::write(&path, b"old").unwrap();
            craft_owner_only::remove_access_list(&path).unwrap();
            let fs = Faulty { refuse_renames: true, refuse_hard_links: true, ..Default::default() };
            let saved = options.atomic_write_with_custom(&fs, NO_RETRY, &path, |f| {
                let chmod = std::process::Command::new("/bin/chmod").args(["+a", "everyone deny add_subdirectory"]).arg(&d.0).output()?;
                assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
                f.write_all(b"new")
            });
            if options.new_file_permissions == NewFilePermissions::Private {
                let e = saved.unwrap_err();
                assert!(e.to_string().contains("cannot keep a recovery copy"), "{e}");
            } else {
                saved.unwrap();
            }
            assert_eq!(std::fs::read(&path).unwrap(), content);
        }
    }

    /// The writes that create the destination itself, where a volume refuses links, renames or the stage.
    #[test]
    fn a_private_file_that_is_copied_into_place_does_not_get_them() {
        let ordinary = WriteOptions::default().with_copy_when_refused(true);
        for (options, expected) in [(ordinary.with_new_file_permissions(NewFilePermissions::Private), false), (ordinary, true)] {
            let d = shared_folder("folder-entries-copied");
            let refused = Faulty { refuse_hard_links: true, refuse_renames: true, ..Default::default() };
            let (created, renamed, staged) = (d.0.join("created"), d.0.join("renamed"), d.0.join("staged"));
            options.write_new_custom(&refused, &created, b"new").unwrap();
            options.atomic_write_custom(&refused, NO_RETRY, &renamed, b"new").unwrap();
            let elsewhere = Faulty { refuse_stage_in: Some(std::fs::canonicalize(&d.0).unwrap()), ..Default::default() };
            options.atomic_write_custom(&elsewhere, NO_RETRY, &staged, b"new").unwrap();
            for path in [created, renamed, staged] {
                assert_eq!(std::fs::read(&path).unwrap(), b"new");
                assert_eq!(has_entries(&path), expected, "{}", path.display());
            }
        }
    }
}

impl AtomicFs for Faulty {
    /// Create a real stage, optionally exposing a simulated fixed network mode.
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        self.events.borrow_mut().push("create_new");
        self.creations.borrow_mut().push((path.to_path_buf(), permissions));
        if self.fail_recovery_create && path.extension().is_some_and(|ext| ext == "new") {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "injected: no space for the recovery copy"));
        }
        if self.refuse_stage_in.as_deref().is_some_and(|d| path.parent() == Some(d)) && path.to_string_lossy().ends_with(".craft_tmp") {
            return Err(io::Error::new(self.stage_refusal.unwrap_or(io::ErrorKind::PermissionDenied), "injected: the share refuses new files"));
        }
        let file = RealFs.create_new(path, permissions)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = self.fixed_mode {
                file.set_permissions(std::fs::Permissions::from_mode(mode))?;
            }
            if self.remove_after_create.as_deref() == Some(path) {
                std::fs::remove_file(path)?;
            }
        }
        Ok(file)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        self.events.borrow_mut().push("sync_file");
        if self.fail_sync {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "injected: no space left on device"));
        }
        if let Some(left) = self.syncs_left.get() {
            if left == 0 {
                return Err(io::Error::new(io::ErrorKind::StorageFull, "injected: the flush failed"));
            }
            self.syncs_left.set(Some(left - 1));
        }
        #[cfg(target_os = "macos")]
        if let Some(path) = self.share_after_rename.as_ref().filter(|_| self.renames.get() > 0) {
            let chmod = std::process::Command::new("/bin/chmod").args(["+a", "everyone allow read"]).arg(path).output()?;
            assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
        }
        RealFs.sync(file)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.events.borrow_mut().push("rename");
        self.renames.set(self.renames.get() + 1);
        if self.locked_renames.get() > 0 {
            self.locked_renames.set(self.locked_renames.get() - 1);
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: sharing violation"));
        }
        if self.refuse_renames {
            if self.plant_old {
                std::fs::write(old_path(from), b"an earlier copy")?;
            }
            self.syncs_left.set(self.syncs_after_rename);
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: refused by the share"));
        }
        RealFs.rename(from, to)
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.events.borrow_mut().push("hard_link");
        if self.refuse_hard_links {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "injected: hard links are not supported"));
        }
        RealFs.hard_link(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        self.events.borrow_mut().push("remove");
        RealFs.remove(path)
    }
    fn document_portal_host_path(&self, path: &Path) -> io::Result<Option<PathBuf>> {
        if self.hidden_portal_recovery && path.extension().is_some_and(|extension| extension == "new") {
            self.events.borrow_mut().push("portal_recovery");
            return Ok(Some(PathBuf::from("/host/.xdp-recovery")));
        }
        let Some((target, host)) = self.portal_names.as_ref() else { return Ok(None) };
        if path != target {
            return Ok(None);
        }
        self.events.borrow_mut().push("portal");
        if let Some(kind) = self.portal_lookup_error {
            return Err(io::Error::new(kind, "injected portal lookup failure"));
        }
        if self.portal_quiet_lookups.get() > 0 {
            self.portal_quiet_lookups.set(self.portal_quiet_lookups.get() - 1);
            return Ok(None);
        }
        Ok(Some(host.clone()))
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.events.borrow_mut().push("sync_dir");
        if let Some(kind) = self.sync_dir_error {
            return Err(io::Error::new(kind, "injected folder flush failure"));
        }
        RealFs.sync_dir(dir)
    }
    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        self.events.borrow_mut().push("set_group");
        if self.fail_set_group {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: set_group failed"));
        }
        RealFs.set_group(file, gid)
    }
    /// Record permission restoration, then inject a configured error or delegate the
    /// mode change to the real filesystem.
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        self.events.borrow_mut().push("set_permissions");
        if let Some(kind) = self.permission_error {
            return Err(io::Error::new(kind, "injected permission failure"));
        }
        RealFs.set_permissions(file, perms)
    }
}

const NO_RETRY: RenameRetry = RenameRetry { attempts: 0, first_delay_ms: 0 };

#[test]
fn failed_flush_keeps_original() {
    let d = TempDir::new("write");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).ok();
    let fs = Faulty { fail_sync: true, ..Default::default() };
    let e = atomic_write_custom(&fs, NO_RETRY, &p, &[7u8; 4096]);
    assert!(e.as_ref().is_err_and(|e| !written_but_not_flushed(e)), "{e:?}");
    assert_eq!(e.map_err(|e| e.kind()), Err(io::ErrorKind::StorageFull));
    assert_eq!(std::fs::read(&p).ok(), Some(ORIGINAL.to_vec()));
    assert_eq!(fs.renames.get(), 0);
    assert_no_temp(&d.0);
}

/// A folder flush that fails after the replacement is reported, with the new content already in
/// place and no stage left; a retried save works.
#[test]
fn a_failed_folder_flush_after_a_replacement_is_reported() {
    let d = TempDir::new("dir-flush-replace");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    let fs = Faulty { sync_dir_error: Some(io::ErrorKind::PermissionDenied), ..Default::default() };
    let e = atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(e.to_string().contains("was saved, but its folder could not be flushed"), "{e}");
    assert!(written_but_not_flushed(&e), "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    assert_no_temp(&d.0);
    atomic_write_custom(&Faulty::default(), NO_RETRY, &p, b"retried").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"retried");
}

/// A failed folder flush after a new file is created is reported; the file stays.
#[test]
fn a_failed_folder_flush_after_a_new_file_is_reported() {
    let d = TempDir::new("dir-flush-create");
    let p = d.0.join("doc.craft");
    let fs = Faulty { sync_dir_error: Some(io::ErrorKind::Other), ..Default::default() };
    let e = write_new_custom(&fs, &p, b"created").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::Other);
    assert!(e.to_string().contains("may not survive a power loss"), "{e}");
    assert!(written_but_not_flushed(&e), "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"created");
    assert_no_temp(&d.0);
}

/// A file system that can't flush folders counts as flushed.
#[test]
fn an_unsupported_folder_flush_is_success() {
    let d = TempDir::new("dir-flush-unsupported");
    for (n, kind) in [io::ErrorKind::Unsupported, io::ErrorKind::InvalidInput].into_iter().enumerate() {
        let p = d.0.join(format!("doc{n}.craft"));
        let fs = Faulty { sync_dir_error: Some(kind), ..Default::default() };
        atomic_write_custom(&fs, NO_RETRY, &p, b"one").unwrap();
        atomic_write_custom(&fs, NO_RETRY, &p, b"two").unwrap();
        write_new_custom(&fs, &d.0.join(format!("new{n}.craft")), b"three").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
    }
    assert_no_temp(&d.0);
}

/// A folder that can be searched and written but not read can't be opened to flush it, so a save
/// into it succeeds.
#[cfg(unix)]
#[test]
fn a_save_into_a_folder_without_read_permission_succeeds() {
    use std::os::unix::fs::PermissionsExt;
    let d = TempDir::new("dir-flush-unreadable");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o300)).unwrap();
    if std::fs::read_dir(&d.0).is_ok() {
        eprintln!("SKIPPED: root can read a folder whatever its mode is");
        return;
    }
    let replaced = atomic_write_custom(&RealFs, NO_RETRY, &p, b"new");
    let created = write_new_custom(&RealFs, &d.0.join("new.craft"), b"created");
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o755)).unwrap();
    replaced.unwrap();
    created.unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    assert_eq!(std::fs::read(d.0.join("new.craft")).unwrap(), b"created");
}

/// A folder that can't even be searched any more is a failed flush, not one that can't be done.
#[cfg(unix)]
#[test]
fn a_folder_without_any_access_is_a_failed_flush() {
    use std::os::unix::fs::PermissionsExt;
    let d = TempDir::new("dir-flush-no-access");
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&d.0).is_ok() {
        eprintln!("SKIPPED: root can read a folder whatever its mode is");
        return;
    }
    let no_access = RealFs.sync_dir(&d.0).map_err(|e| e.kind());
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o300)).unwrap();
    let search_only = RealFs.sync_dir(&d.0).map_err(|e| e.kind());
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(no_access, Err(io::ErrorKind::PermissionDenied));
    assert_eq!(search_only, Err(io::ErrorKind::Unsupported));
}

#[test]
fn locked_target_rename_is_retried() {
    let d = TempDir::new("locked");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).ok();
    let fs = Faulty { locked_renames: Cell::new(2), ..Default::default() };
    atomic_write_custom(&fs, RenameRetry { attempts: 3, first_delay_ms: 1 }, &p, b"new").ok();
    assert_eq!(std::fs::read(&p).ok(), Some(b"new".to_vec()));
    assert_eq!(fs.renames.get(), 3);
    assert_no_temp(&d.0);
}

/// Matching fixed modes permit byte and streaming replacements under both creation
/// policies without calling a permission operation that the mount rejects.
#[cfg(unix)]
#[test]
fn unchanged_replacement_modes_need_no_chmod() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let d = TempDir::new("fixed-replacement-mode");
    // GVfs SMB reports 0700 regardless of the requested creation mode; also cover a
    // private stage whose normal 0600 mode already matches the original.
    for mode in [0o600, 0o700] {
        for policy in [NewFilePermissions::Private, NewFilePermissions::PlatformDefault] {
            for streaming in [false, true] {
                let p = d.0.join(format!("{mode:o}-{policy:?}-{streaming}"));
                std::fs::write(&p, ORIGINAL)?;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode))?;
                let fs = Faulty { fixed_mode: Some(mode), permission_error: Some(io::ErrorKind::Unsupported), ..Default::default() };
                let options = WriteOptions::default().with_new_file_permissions(policy);
                if streaming {
                    options.atomic_write_with_custom(&fs, NO_RETRY, &p, |f| f.write_all(b"replacement"))?;
                } else {
                    options.atomic_write_custom(&fs, NO_RETRY, &p, b"replacement")?;
                }
                assert_eq!(std::fs::read(&p)?, b"replacement");
                assert_eq!(std::fs::metadata(&p)?.permissions().mode() & 0o7777, mode);
                assert!(!fs.events.borrow().contains(&"set_permissions"));
                assert_eq!(fs.renames.get(), 1);
                assert_no_temp(&d.0);
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn group_bits_are_dropped_when_the_stage_cannot_join_the_replaced_group() -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let d = TempDir::new("group-fallback");
    let file = File::create(d.0.join("stage"))?;
    let gid = file.metadata()?.gid();
    let elsewhere = gid.wrapping_add(1);

    let fs = Faulty { fail_set_group: true, ..Default::default() };
    let mode = adopt_group(&fs, &file, gid, elsewhere, std::fs::Permissions::from_mode(0o640))?.mode();
    assert_eq!(mode & 0o777, 0o600, "group bits are dropped when the group cannot be joined");
    assert!(fs.events.borrow().contains(&"set_group"));

    // No group bits: the group change is never attempted.
    let fs = Faulty { fail_set_group: true, ..Default::default() };
    let mode = adopt_group(&fs, &file, gid, elsewhere, std::fs::Permissions::from_mode(0o600))?.mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(!fs.events.borrow().contains(&"set_group"));

    // A stage already in the replaced file's group keeps its bits untouched.
    let fs = Faulty { fail_set_group: true, ..Default::default() };
    let mode = adopt_group(&fs, &file, gid, gid, std::fs::Permissions::from_mode(0o640))?.mode();
    assert_eq!(mode & 0o777, 0o640);
    assert!(!fs.events.borrow().contains(&"set_group"));

    assert_no_temp(&d.0);
    Ok(())
}

#[test]
fn distinguishes_atomicity_and_durability_order() {
    let d = TempDir::new("durability_order");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).ok();

    let fs = Faulty::default();
    atomic_write_custom(&fs, NO_RETRY, &p, b"durable payload").expect("successful atomic write");

    let events = fs.events.into_inner();
    let sync_file_idx = events.iter().position(|&e| e == "sync_file").expect("file content must be flushed");
    let rename_idx = events.iter().position(|&e| e == "rename").expect("atomic rename must be performed");

    // 1. Content Durability: staging file must be synced to stable media BEFORE pointer switch (rename)
    assert!(
        sync_file_idx < rename_idx,
        "Durability invariant violated: file content must be flushed to stable storage before rename (sync={sync_file_idx}, rename={rename_idx})"
    );

    // 2. Directory Durability: on Unix, parent directory must be synced AFTER rename to commit directory entry
    #[cfg(unix)]
    {
        let sync_dir_idx = events.iter().position(|&e| e == "sync_dir").expect("directory must be flushed on Unix");
        assert!(
            rename_idx < sync_dir_idx,
            "Durability invariant violated: parent directory must be flushed after rename (rename={rename_idx}, sync_dir={sync_dir_idx})"
        );
    }
}

#[test]
fn temp_name_format_is_valid() {
    let name = temp_name("document.craft");
    assert!(name.starts_with(".document.craft."));
    assert!(name.ends_with(".craft_tmp"));
}

#[test]
fn temp_name_keeps_long_non_latin_names_under_the_name_limit() {
    // 62 four-byte characters plus ".json" is a valid 253-byte name.
    let file = format!("{}.json", "\u{1F600}".repeat(62));
    assert_eq!(file.len(), 253);
    let name = temp_name(&file);
    assert!(name.len() <= 255, "{} bytes", name.len());
    assert!(name.starts_with(&format!(".{}.", "\u{1F600}".repeat(TEMP_STEM_BYTES / 4))));
    assert!(name.ends_with(".craft_tmp"));
}

#[test]
fn temp_name_cuts_at_a_character_boundary() {
    // TEMP_STEM_BYTES - 1 ASCII bytes, then a two-byte character that would end one byte past the limit.
    let file = format!("{}\u{e9}tail", "a".repeat(TEMP_STEM_BYTES - 1));
    let name = temp_name(&file);
    assert!(name.starts_with(&format!(".{}.", "a".repeat(TEMP_STEM_BYTES - 1))));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn saves_a_long_non_latin_name() {
    let d = TempDir::new("long-name");
    let p = d.0.join(format!("{}.json", "\u{1F600}".repeat(62)));
    assert!(atomic_write(&p, b"saved").is_ok());
    assert_eq!(std::fs::read(&p).ok(), Some(b"saved".to_vec()));
    assert_no_temp(&d.0);
}

/// What a [`Planting`] filesystem puts at a stage name just before the stage is created there.
#[derive(Clone, Copy, Debug)]
enum Obstacle {
    File,
    Folder,
    /// A link to the file `outside` beside the stage.
    #[cfg(unix)]
    Link,
    /// A link to `missing` beside the stage, which does not exist.
    #[cfg(unix)]
    DanglingLink,
}

/// The real filesystem, except that the first `obstacles.len()` stage names get an obstacle
/// planted at them first, as someone racing the save would.
struct Planting {
    obstacles: Vec<Obstacle>,
    planted: std::cell::RefCell<Vec<PathBuf>>,
}

impl Planting {
    fn new(obstacles: Vec<Obstacle>) -> Self {
        Self { obstacles, planted: Default::default() }
    }

    fn plant(&self, at: &Path) -> io::Result<()> {
        let next = self.planted.borrow().len();
        let Some(&obstacle) = self.obstacles.get(next) else { return Ok(()) };
        match obstacle {
            Obstacle::File => std::fs::write(at, b"PLANTED")?,
            Obstacle::Folder => std::fs::create_dir(at)?,
            #[cfg(unix)]
            Obstacle::Link => std::os::unix::fs::symlink(at.with_file_name("outside"), at)?,
            #[cfg(unix)]
            Obstacle::DanglingLink => std::os::unix::fs::symlink(at.with_file_name("missing"), at)?,
        }
        self.planted.borrow_mut().push(at.to_path_buf());
        Ok(())
    }
}

impl AtomicFs for Planting {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        self.plant(path)?;
        RealFs.create_new(path, permissions)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        RealFs.sync(file)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.rename(from, to)
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.hard_link(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        RealFs.remove(path)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        RealFs.sync_dir(dir)
    }
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        RealFs.set_permissions(file, perms)
    }
    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        RealFs.set_group(file, gid)
    }
}

/// A stage name something already has (a file, a folder, a link, a dangling link) is skipped,
/// never opened: writing through it would put the user's document where the planter chose. With
/// every name taken the save fails and the original is kept.
#[test]
fn a_name_taken_at_the_stage_is_skipped_and_never_written_through() {
    let d = TempDir::new("planted");
    let p = d.0.join("doc.craft");
    let outside = d.0.join("outside");
    std::fs::write(&p, ORIGINAL).unwrap();
    std::fs::write(&outside, b"OUTSIDE").unwrap();

    #[cfg(unix)]
    let obstacles = vec![Obstacle::File, Obstacle::Folder, Obstacle::Link, Obstacle::DanglingLink];
    #[cfg(not(unix))]
    let obstacles = vec![Obstacle::File, Obstacle::Folder];
    let fs = Planting::new(obstacles.clone());
    atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    let planted = fs.planted.into_inner();
    assert_eq!(planted.len(), obstacles.len(), "every obstacle was met");
    for (at, obstacle) in planted.iter().zip(&obstacles) {
        let meta = std::fs::symlink_metadata(at).unwrap();
        match obstacle {
            Obstacle::File => assert_eq!(std::fs::read(at).unwrap(), b"PLANTED", "the planted file is not written"),
            Obstacle::Folder => assert!(meta.is_dir() && std::fs::read_dir(at).unwrap().next().is_none(), "the folder is left empty"),
            #[cfg(unix)]
            Obstacle::Link | Obstacle::DanglingLink => assert!(meta.file_type().is_symlink(), "the link is left as a link"),
        }
    }
    assert_eq!(std::fs::read(&outside).unwrap(), b"OUTSIDE", "nothing was written through a link");
    assert!(!outside.with_file_name("missing").exists(), "a dangling link's file was not created");
    for at in &planted {
        let _ = std::fs::remove_file(at).or_else(|_| std::fs::remove_dir(at));
    }
    assert_no_temp(&d.0);

    // Every name taken: the save is refused and the original kept.
    let fs = Planting::new(vec![Obstacle::File; 64]);
    let e = atomic_write_custom(&fs, NO_RETRY, &p, b"newer").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    for at in fs.planted.into_inner() {
        assert_eq!(std::fs::read(&at).unwrap(), b"PLANTED");
        let _ = std::fs::remove_file(at);
    }
    assert_no_temp(&d.0);
}

/// A name near the 255-byte limit, in four-byte characters, still stages: the temporary name
/// keeps at most 128 bytes of it, cut between characters, and only the target is left.
#[test]
fn a_long_name_stages_and_leaves_only_the_target() {
    let d = TempDir::new("long-name");
    // 2 + 61 × 4 + 4 = 250 bytes, 67 characters: the first 64 characters alone are 247 bytes.
    let name = format!("ab{}.pdf", "\u{1F600}".repeat(61));
    assert_eq!(name.len(), 250);
    let p = d.0.join(&name);
    atomic_write(&p, b"first").unwrap();
    atomic_write(&p, b"second").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"second");
    let left: Vec<_> = std::fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, [std::ffi::OsString::from(&name)], "only the target is left");

    let staged = temp_name(&name);
    assert!(staged.len() <= 255, "{} bytes", staged.len());
    assert!(staged.starts_with(&format!(".ab{}.", "\u{1F600}".repeat(31))), "128 bytes of the name, cut between characters: {staged}");
}

/// Reads the extended attribute `name` of `path`, following no further than the path itself.
#[cfg(target_os = "macos")]
fn xattr(path: &Path, name: &str) -> Option<Vec<u8>> {
    let size = rustix::fs::getxattr_query(path, name).ok()?;
    let mut value = vec![0u8; size.max(1)];
    let len = rustix::fs::getxattr(path, name, &mut value[..]).ok()?;
    value.truncate(len);
    Some(value)
}

/// A save keeps the replaced file's extended attributes (Finder tags, the "Open with" binding,
/// quarantine, binary, empty and resource-fork values), save after save, including one another
/// process sets while the stage is written. Through a symbolic link the link stays and the file it
/// names keeps them. A link swapped in at the target while staging is never read through: its
/// file's attributes stay its own. (`com.apple.provenance` cannot be set by a test; a file that
/// has it saves only because the copy skips it, as macOS refuses writing it.)
#[cfg(target_os = "macos")]
#[test]
fn attributes_set_while_staging_are_kept() {
    use rustix::fs::{XattrFlags, setxattr};
    let d = TempDir::new("xattrs");
    let target = d.0.join("doc.pdf");
    std::fs::write(&target, ORIGINAL).unwrap();
    let attributes: &[(&str, &[u8])] = &[
        ("com.apple.metadata:_kMDItemUserTags", b"<plist version=\"1.0\"><array><string>Craft\n6</string></array></plist>"),
        ("com.apple.LaunchServices.OpenWith", b"bplist00\xd1\x01\x02Wversion\x10\x00"),
        ("com.apple.quarantine", b"0081;5e0d1d05;Craft;"),
        ("com.craft.test.binary", b"\0\xff\x80original\0"),
        ("com.craft.test.empty", b""),
        ("com.apple.ResourceFork", b"\0\xfffork"),
    ];
    for (name, value) in attributes {
        setxattr(&target, *name, value, XattrFlags::empty()).unwrap();
    }
    // What the system stored (quarantine may be normalised): the saved file must hold the same.
    let stored: Vec<_> = attributes.iter().map(|(name, _)| (*name, xattr(&target, name).unwrap())).collect();

    for save in 0..2 {
        atomic_write_with(&target, |f| {
            // Another process tags the original while the new bytes are written.
            setxattr(&target, "com.craft.test.late", format!("late {save}").as_bytes(), XattrFlags::empty())?;
            f.write_all(b"new")
        })
        .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        for (name, value) in &stored {
            assert_eq!(xattr(&target, name).as_ref(), Some(value), "save {save} keeps {name}");
        }
        assert_eq!(xattr(&target, "com.craft.test.late"), Some(format!("late {save}").into_bytes()), "set while staging");
        assert_no_temp(&d.0);
    }

    // Through a link: the link stays, the file it names is replaced and keeps its attributes.
    let link = d.0.join("link.pdf");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    atomic_write(&link, b"through the link").unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link stays a link");
    assert_eq!(std::fs::read(&target).unwrap(), b"through the link");
    for (name, value) in &stored {
        assert_eq!(xattr(&target, name).as_ref(), Some(value), "the linked file keeps {name}");
    }

    // A link put at the target while staging names another file: nothing is read through it.
    let outside = d.0.join("outside.pdf");
    std::fs::write(&outside, b"OUTSIDE").unwrap();
    setxattr(&outside, "com.craft.test.private", b"private", XattrFlags::empty()).unwrap();
    atomic_write_with(&target, |f| {
        std::fs::remove_file(&target)?;
        std::os::unix::fs::symlink(&outside, &target)?;
        f.write_all(b"swapped")
    })
    .unwrap();
    assert_eq!(std::fs::read(&outside).unwrap(), b"OUTSIDE");
    assert_eq!(xattr(&outside, "com.craft.test.private"), Some(b"private".to_vec()));
    assert!(!std::fs::symlink_metadata(&target).unwrap().file_type().is_symlink());
    assert_eq!(xattr(&target, "com.craft.test.private"), None, "the swapped-in link's file lent nothing");
    assert_no_temp(&d.0);
}

/// An attribute past the 16 MiB value bound refuses the save instead of dropping it: the target
/// keeps its bytes and its attribute, and no stage is left.
#[cfg(target_os = "macos")]
#[test]
fn oversized_attributes_refuse_the_save_and_keep_the_target() {
    use rustix::fs::{XattrFlags, getxattr_query, setxattr};
    let d = TempDir::new("xattrs-bound");
    let target = d.0.join("doc.pdf");
    std::fs::write(&target, ORIGINAL).unwrap();
    // Only a resource fork may be this large; the bytes exist only in this temporary file.
    let fork = vec![42u8; 16 * 1024 * 1024 + 1];
    setxattr(&target, "com.apple.ResourceFork", &fork, XattrFlags::empty()).unwrap();
    let e = atomic_write(&target, b"new").unwrap_err();
    assert!(e.to_string().contains("extended attributes"), "{e}");
    assert_eq!(std::fs::read(&target).unwrap(), ORIGINAL);
    assert_eq!(getxattr_query(&target, "com.apple.ResourceFork").unwrap(), fork.len());
    assert_no_temp(&d.0);
}

/// SMB can transiently report a listed attribute as missing. A retry must recover the
/// value or surface the error, and must never mask a denial of access.
#[cfg(target_os = "macos")]
#[test]
fn a_missing_attribute_can_recover_but_cannot_be_skipped() {
    use rustix::io::Errno;

    let bytes = &b"new"[..];
    for (first, second, expected) in [
        (Errno::NOATTR, Ok(bytes), Ok(bytes)),
        (Errno::NOATTR, Err(Errno::NOATTR), Err(Errno::NOATTR)),
        (Errno::NOATTR, Err(Errno::ACCESS), Err(Errno::ACCESS)),
        (Errno::ACCESS, Ok(bytes), Err(Errno::ACCESS)),
    ] {
        let mut reads = [Err(first), second].into_iter();
        let result = read_xattr_value(
            MAX_XATTR_TOTAL_BYTES,
            |buffer| {
                buffer.copy_from_slice(reads.next().unwrap()?);
                Ok(buffer.len())
            },
            || Ok(bytes.len()),
        );
        assert_eq!(result.as_deref().map_err(io::Error::raw_os_error), expected.map_err(|e| Some(e.raw_os_error())));
    }
}

/// If an attribute disappears at the recheck, the old bytes may already be stale.
/// A successful retry must read it again and still reject a growing resource fork.
#[cfg(target_os = "macos")]
#[test]
fn a_missing_recheck_requires_fresh_bytes_and_a_stable_size() {
    for size in [3, 4] {
        let mut reads = [b"old", b"new"].into_iter();
        let mut sizes = [Ok(3), Err(rustix::io::Errno::NOATTR.into()), Ok(size)].into_iter();
        let result = read_xattr_value(
            MAX_XATTR_TOTAL_BYTES,
            |buffer| {
                buffer.copy_from_slice(reads.next().unwrap());
                Ok(buffer.len())
            },
            || sizes.next().unwrap(),
        );
        if size == 3 {
            assert_eq!(result.unwrap(), b"new");
        } else {
            assert!(result.unwrap_err().to_string().contains("changed size"));
        }
    }
}

/// A value read must fill the size first queried and keep it in a second query: a growing
/// resource fork returns the prefix that fits instead of an error. Complete values, empty and
/// binary, are kept as read even when the first query reports a missing attribute.
#[cfg(target_os = "macos")]
#[test]
fn an_attribute_read_must_fill_its_size_and_keep_it() {
    for bytes in [&b""[..], &b"\0\xffB"[..]] {
        let mut sizes = [Err(rustix::io::Errno::NOATTR.into()), Ok(bytes.len()), Ok(bytes.len())].into_iter();
        let value = read_xattr_value(
            MAX_XATTR_TOTAL_BYTES,
            |buffer| {
                buffer[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            },
            || sizes.next().unwrap(),
        )
        .unwrap();
        assert_eq!(value, bytes);
    }
    // A short read, a size that grew after the read, a prefix of a grown value.
    for (before, read_len, after) in [(3, 2, 3), (3, 3, 4), (0, 1, 1), (3, 2, 2)] {
        let mut sizes = [before, after].into_iter();
        let e = read_xattr_value(MAX_XATTR_TOTAL_BYTES, |_| Ok(read_len), || Ok(sizes.next().unwrap())).unwrap_err();
        assert!(e.to_string().contains("changed size"), "{before} {read_len} {after}: {e}");
    }
    let mut sizes = [Ok(3), Err(io::Error::new(io::ErrorKind::PermissionDenied, "recheck refused"))].into_iter();
    let e = read_xattr_value(MAX_XATTR_TOTAL_BYTES, |_| Ok(3), || sizes.next().unwrap()).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
}

/// A saved document is the same document: it keeps its creation date. A new file gets its own.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_replaced_files_creation_date_is_kept() {
    #[cfg(target_os = "macos")]
    use std::os::macos::fs::FileTimesExt;
    #[cfg(windows)]
    use std::os::windows::fs::FileTimesExt;
    let d = TempDir::new("created");
    let target = d.0.join("doc.pdf");
    std::fs::write(&target, ORIGINAL).unwrap();
    // 2020-01-02 03:04:05 UTC.
    let then = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_577_934_245);
    let file = OpenOptions::new().write(true).open(&target).unwrap();
    file.set_times(std::fs::FileTimes::new().set_created(then)).unwrap();
    drop(file);
    assert_eq!(std::fs::metadata(&target).unwrap().created().unwrap(), then, "the fixture's date is set");
    atomic_write(&target, b"new").unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    assert_eq!(std::fs::metadata(&target).unwrap().created().unwrap(), then, "the saved file keeps its creation date");
    let fresh = d.0.join("new.pdf");
    atomic_write(&fresh, b"new").unwrap();
    assert!(std::fs::metadata(&fresh).unwrap().created().unwrap() > then, "a new file has a date of its own");
}

/// Private saves and copies of old content are for the user and SYSTEM only. Ordinary documents can be shared.
#[cfg(windows)]
#[test]
fn private_files_are_for_the_user_only_and_shared_documents_stay_shared() {
    use craft_owner_only::{current_user_sid, foreign_access, sddl_of};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const HIDDEN: u32 = 0x2;
    let d = TempDir::new("private_windows");
    // The Users group may read what is created here.
    let icacls = std::process::Command::new("icacls").arg(&d.0).args(["/grant", "*S-1-5-32-545:(OI)(CI)R"]).output().unwrap();
    assert!(icacls.status.success(), "{}", String::from_utf8_lossy(&icacls.stderr));
    let me = current_user_sid().unwrap();
    let others = |path: &Path| foreign_access(&sddl_of(path).unwrap(), &me);
    let users = |path: &Path| sddl_of(path).unwrap().contains(";S-1-5-32-545)");

    let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    let (settings, hidden, recovery) = (d.0.join("settings.toml"), d.0.join("hidden.toml"), d.0.join("recovery.bin"));
    std::fs::write(&settings, ORIGINAL).unwrap();
    OpenOptions::new().write(true).create_new(true).attributes(HIDDEN).open(&hidden).unwrap().write_all(ORIGINAL).unwrap();
    assert!(users(&settings) && users(&hidden));
    for path in [&settings, &hidden, &d.0.join("new.toml")] {
        let mut staged = None;
        private
            .atomic_write_with(path, |file| {
                staged = craft_owner_only::sddl_of_file(file).map(|sddl| foreign_access(&sddl, &me)).ok();
                file.write_all(b"new")
            })
            .unwrap();
        assert_eq!((staged, others(path)), (Some(None), None), "{}", path.display());
        assert_eq!(std::fs::read(path).unwrap(), b"new");
    }
    assert_eq!(std::fs::metadata(&hidden).unwrap().file_attributes() & HIDDEN, HIDDEN);
    private.write_new(&recovery, b"new").unwrap();
    assert_eq!(others(&recovery), None);

    let (document, copied) = (d.0.join("doc.pdf"), d.0.join("copied.pdf"));
    for bytes in [b"first".as_slice(), b"second"] {
        atomic_write(&document, bytes).unwrap();
        assert!(users(&document));
    }
    let replaced = d.0.join("replaced.bin");
    let replacing = WriteOptions::default().with_private_replacement(true);
    replacing.atomic_write(&replaced, b"first").unwrap();
    assert!(users(&replaced), "a new file has the permissions asked for");
    replacing.atomic_write(&replaced, b"second").unwrap();
    assert_eq!(others(&replaced), None);
    let refusing = Faulty { refuse_stage_in: Some(d.0.clone()), ..Default::default() };
    copying().atomic_write_custom(&refusing, NO_RETRY, &copied, b"new").unwrap();
    assert!(users(&copied));
    // The recovery copy of an ordinary save uses the folder's access list.
    let fs = Faulty { refuse_renames: true, refuse_hard_links: true, syncs_after_rename: Some(2), ..Default::default() };
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &document, b"new").unwrap_err();
    let creations = fs.creations.borrow();
    let (new, permissions) = creations.iter().find(|(path, _)| path.extension().is_some_and(|ext| ext == "new")).unwrap();
    assert_eq!(*permissions, NewFilePermissions::PlatformDefault);
    let old = old_path(new);
    let message = e.to_string();
    assert!(message.contains(&*new.to_string_lossy()) && message.contains(&*old.to_string_lossy()), "{e}");
    assert_eq!(std::fs::read(new).unwrap(), b"new");
    assert!(users(new));
    assert_eq!(std::fs::read(&old).unwrap(), b"second");
    assert_eq!(others(&old), None);
    assert!(users(&document));
    std::fs::remove_file(old).unwrap();
    // Private content is not copied into a file that others can read.
    let private_copy = copying().with_new_file_permissions(NewFilePermissions::Private);
    let missing = d.0.join("private-copy.bin");
    private_copy.atomic_write_custom(&refusing, NO_RETRY, &missing, b"private").unwrap();
    assert_eq!(std::fs::read(&missing).unwrap(), b"private");
    assert_eq!(others(&missing), None);
    for refusing in [refusing, Faulty { refuse_renames: true, ..Default::default() }] {
        assert!(private_copy.atomic_write_custom(&refusing, NO_RETRY, &copied, b"private").is_err());
        assert_eq!(std::fs::read(&copied).unwrap(), b"new");
    }
    // Without hard links and renames the content goes into the empty private file, and not into one that took its name.
    for (name, swapped) in [("placed.bin", false), ("swapped.bin", true)] {
        let mut fs = Hooked::new(Faulty { refuse_renames: true, refuse_hard_links: true, ..Default::default() });
        fs.renaming = Box::new(move |_, target| {
            if swapped {
                std::fs::remove_file(target).unwrap();
                std::fs::write(target, b"").unwrap();
            }
            None
        });
        let placed = d.0.join(name);
        assert_eq!(private.write_new_custom(&fs, &placed, b"private").is_err(), swapped);
        assert_eq!(others(&placed).is_some(), swapped);
        assert_eq!(std::fs::read(&placed).unwrap(), if swapped { b"".as_slice() } else { b"private" });
    }
}

/// A hidden or system file stays hidden or system, and its stage already is while written; a
/// plain file stays plain though the stage's name starts with a dot; a new file gets neither.
/// Through a symbolic link the file it names is the replaced file and keeps its attributes.
#[cfg(windows)]
#[test]
fn hidden_and_system_attributes_are_kept() {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    let d = TempDir::new("attributes");
    let kept = |p: &Path| std::fs::metadata(p).unwrap().file_attributes() & (HIDDEN | SYSTEM);
    let plant = |p: &Path, attributes: u32| {
        let mut fixture = OpenOptions::new().write(true).create_new(true).attributes(attributes).open(p).unwrap();
        fixture.write_all(ORIGINAL).unwrap();
    };
    for (i, keep) in [0, HIDDEN, SYSTEM, HIDDEN | SYSTEM].into_iter().enumerate() {
        let target = d.0.join(format!("doc{i}.pdf"));
        plant(&target, keep);
        assert_eq!(kept(&target), keep, "the fixture has attributes {keep:#x}");
        let mut staged = u32::MAX;
        atomic_write_with(&target, |f| {
            staged = f.metadata()?.file_attributes() & (HIDDEN | SYSTEM);
            f.write_all(b"new")
        })
        .unwrap();
        assert_eq!(staged, keep, "the stage has the target's attributes before it is flushed");
        assert_eq!(kept(&target), keep, "the saved file keeps attributes {keep:#x}");
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }
    let fresh = d.0.join("new.pdf");
    atomic_write(&fresh, b"new").unwrap();
    assert_eq!(kept(&fresh), 0, "a new file is neither hidden nor system");

    let referent = d.0.join("referent.pdf");
    plant(&referent, HIDDEN);
    let link = d.0.join("link.pdf");
    if let Err(e) = std::os::windows::fs::symlink_file(&referent, &link) {
        eprintln!("skipped the link case: creating a symbolic link needs Developer Mode or administrator rights ({e})");
        return;
    }
    atomic_write(&link, b"through the link").unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link stays a link");
    assert_eq!(std::fs::read(&referent).unwrap(), b"through the link");
    assert_eq!(kept(&referent), HIDDEN, "the file the link names stays hidden");
    assert_no_temp(&d.0);
}

#[cfg(target_arch = "wasm32")]
#[test]
fn wasm_atomic_write_returns_unsupported() {
    let err = atomic_write(Path::new("dummy.craft"), b"data").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Unsupported);
}

#[cfg(target_arch = "wasm32")]
#[test]
fn wasm_sweep_temp_files_returns_unsupported() {
    let err = sweep_temp_files(Path::new("scenes"), std::time::Duration::ZERO).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Unsupported);
}

/// Writes the file `name` in `dir` and dates its modification time `age` in the past.
#[cfg(not(target_arch = "wasm32"))]
fn leftover(dir: &Path, name: &str, age: std::time::Duration) -> io::Result<PathBuf> {
    let p = dir.join(name);
    std::fs::write(&p, b"interrupted save")?;
    File::options().write(true).open(&p)?.set_modified(std::time::SystemTime::now() - age)?;
    Ok(p)
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn sweep_removes_only_old_staging_files() -> io::Result<()> {
    let d = TempDir::new("sweep_old");
    let other = std::process::id().wrapping_add(1);
    let hour = std::time::Duration::from_secs(3600);
    let orphan = leftover(&d.0, &format!(".scene.json.{other}-0.craft_tmp"), 2 * hour)?;
    // A process id the system reused for this process does not protect an old orphan.
    let same_pid = leftover(&d.0, &temp_name("scene.json"), 2 * hour)?;
    let recent = leftover(&d.0, &format!(".scene.json.{other}-1.craft_tmp"), std::time::Duration::ZERO)?;
    let document = leftover(&d.0, "scene.json", 2 * hour)?;

    assert_eq!(sweep_temp_files(&d.0, hour)?, 2);
    assert!(!orphan.exists() && !same_pid.exists());
    assert!(recent.exists() && document.exists());
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn sweep_keeps_files_it_did_not_name_and_folders() -> io::Result<()> {
    let d = TempDir::new("sweep_lookalike");
    let other = std::process::id().wrapping_add(1);
    let old = std::time::Duration::from_secs(7200);
    let orphan = leftover(&d.0, &format!(".a.b.{other}-7.craft_tmp"), old)?;
    let kept = [
        leftover(&d.0, "notes.craft_tmp", old)?,
        leftover(&d.0, &format!("scene.json.{other}-7.craft_tmp"), old)?,
        leftover(&d.0, ".scene.json.12-x.craft_tmp", old)?,
        leftover(&d.0, ".scene.json.-3.craft_tmp", old)?,
        leftover(&d.0, ".12-3.craft_tmp", old)?,
        leftover(&d.0, &format!(".scene.json.{other}-7.craft_tmp.bak"), old)?,
        leftover(&d.0, ".scene.json.99999999999-7.craft_tmp", old)?,
        // temp_name writes the process id and the counter without leading zeros.
        leftover(&d.0, ".scene.json.012-0.craft_tmp", old)?,
        leftover(&d.0, ".scene.json.12-03.craft_tmp", old)?,
        // temp_name keeps at most TEMP_STEM_BYTES bytes of the destination's name.
        leftover(&d.0, &format!(".{}.{other}-7.craft_tmp", "s".repeat(TEMP_STEM_BYTES + 1)), old)?,
    ];
    // The longest stem temp_name writes, in ASCII and in two-byte characters.
    let longest = leftover(&d.0, &temp_name(&"s".repeat(200)), old)?;
    let longest_wide = leftover(&d.0, &temp_name(&"é".repeat(100)), old)?;
    let folder = d.0.join(format!(".scene.json.{other}-8.craft_tmp"));
    std::fs::create_dir(&folder)?;

    assert_eq!(sweep_temp_files(&d.0, std::time::Duration::ZERO)?, 3);
    assert!(!orphan.exists() && !longest.exists() && !longest_wide.exists());
    assert!(kept.iter().all(|p| p.exists()), "a file without the staging name was removed");
    assert!(folder.is_dir());
    Ok(())
}

/// The names in `dir`, sorted.
#[cfg(not(target_arch = "wasm32"))]
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// The options that copy into the file where its folder refuses the stage or the rename.
#[cfg(not(target_arch = "wasm32"))]
fn copying() -> WriteOptions {
    WriteOptions::default().with_copy_when_refused(true)
}

#[cfg(target_os = "linux")]
#[test]
fn portal_checks_the_host_name_after_renaming() -> io::Result<()> {
    let d = TempDir::new("portal_rename");
    let target = d.0.join("edit.psd");
    let unrelated = d.0.join(".xdp-reported");
    std::fs::write(&target, ORIGINAL)?;
    std::fs::write(&unrelated, b"separate entry")?;
    let fs = Faulty { portal_names: Some((target.clone(), unrelated.clone())), ..Default::default() };

    let err = atomic_write_custom(&fs, NO_RETRY, &target, b"new content").unwrap_err();
    assert!(err.to_string().contains("document portal"), "{err}");
    assert!(!read_only_location(&err));
    assert!(err.to_string().contains(&unrelated.display().to_string()), "{err}");
    assert_eq!(std::fs::read(&target)?, b"new content");
    assert_eq!(std::fs::read(&unrelated)?, b"separate entry");
    let events = fs.events.borrow();
    let rename = events.iter().position(|event| *event == "rename").unwrap();
    let check = events.iter().position(|event| *event == "portal").unwrap();
    let flush = events.iter().position(|event| *event == "sync_dir").unwrap();
    assert!(rename < check && check < flush);
    assert!(!events.contains(&"remove"));

    let granted = Faulty { portal_names: Some((target.clone(), PathBuf::from("/host/edit.psd"))), ..Default::default() };
    atomic_write_custom(&granted, NO_RETRY, &target, b"granted")?;
    assert_eq!(std::fs::read(&target)?, b"granted");
    atomic_write_custom(&Faulty::default(), NO_RETRY, &target, b"no attribute")?;
    assert_eq!(std::fs::read(&target)?, b"no attribute");
    assert_no_temp(&d.0);

    // The checked writers in a folder named like a portal mount. The stage carries the attribute the
    // portal would set, which the rename or the link keeps.
    {
        use rustix::fs::XattrFlags;
        use std::os::unix::fs::MetadataExt;
        const NAME: &str = "user.document-portal.host-path";
        let uid = std::fs::metadata("/proc/self")?.uid();
        let mount = PathBuf::from(format!("/run/user/{uid}/doc/craft-atomic-{}", std::process::id()));
        let made = std::fs::create_dir_all(&mount);
        let mount = TempDir(mount);
        let probe = mount.0.join("probe");
        let usable = made.and_then(|()| std::fs::write(&probe, b"x")).is_ok()
            && rustix::fs::lsetxattr(&probe, NAME, b"/host/probe", XattrFlags::empty()).is_ok();
        if usable {
            let reported = |value: Option<&'static str>| {
                move |f: &mut File| {
                    if let Some(value) = value {
                        rustix::fs::fsetxattr(&*f, NAME, value.as_bytes(), XattrFlags::empty())?;
                    }
                    f.write_all(b"checked")
                }
            };
            let target = mount.0.join("edit.psd");
            let err = atomic_write_checked(&target, reported(Some("/host/.xdp-staging")), |_| Ok(())).unwrap_err();
            assert!(err.to_string().contains("document portal"), "{err}");
            assert!(err.to_string().contains(&target.display().to_string()), "{err}");
            assert!(err.to_string().contains("/host/.xdp-staging"), "{err}");
            assert!(!read_only_location(&err));
            assert_eq!(std::fs::read(&target)?, b"checked");
            atomic_write_checked(&target, reported(Some("/host/edit.psd")), |_| Ok(()))?;
            atomic_write_checked(&target, reported(None), |_| Ok(()))?;

            let created = mount.0.join("created.psd");
            let err = write_new_checked(&created, reported(Some("/host/.xdp-staging")), |_| Ok(())).unwrap_err();
            assert!(err.to_string().contains("document portal"), "{err}");
            assert_eq!(std::fs::read(&created)?, b"checked");
            let granted = mount.0.join("granted.psd");
            write_new_checked(&granted, reported(Some("/host/granted.psd")), |_| Ok(()))?;
        } else {
            eprintln!("skipped: no writable portal-like folder with user attributes here");
        }
    }

    // The lookup the checked writer makes through its open folder reads the name the portal reports.
    {
        use rustix::fs::{Mode, OFlags, XattrFlags};
        let d = TempDir::new("portal_anchored");
        let file = d.0.join("edit.psd");
        std::fs::write(&file, b"x")?;
        let folder = rustix::fs::open(&d.0, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        let name = std::ffi::OsStr::new("edit.psd");
        // No attribute: the file is not in a portal, or the portal is an older one.
        assert_eq!(portal::host_path_through(&folder, name)?, None);
        // A file system that keeps no user attributes cannot show the rest.
        let long = format!("/host/{}/edit.psd", "d".repeat(5000));
        match rustix::fs::lsetxattr(&file, "user.document-portal.host-path", long.as_bytes(), XattrFlags::empty()) {
            Ok(()) => {}
            Err(e) if e == rustix::io::Errno::NOTSUP || e == rustix::io::Errno::NOSPC || e == rustix::io::Errno::TOOBIG => {
                eprintln!("skipped: no user attributes here ({e})");
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        }
        // A value longer than a fixed buffer is read whole.
        assert_eq!(portal::host_path_through(&folder, name)?, Some(PathBuf::from(&long)));
        assert_eq!(portal::host_path_through(&folder, std::ffi::OsStr::new("missing.psd")).unwrap_err().kind(), io::ErrorKind::NotFound);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn portal_copy_refuses_a_hidden_name_and_keeps_recovery_bytes() -> io::Result<()> {
    for existed in [false, true] {
        let d = TempDir::new("portal_copy");
        let target = d.0.join("edit.psd");
        if existed {
            std::fs::write(&target, ORIGINAL)?;
        }
        let fs = Faulty {
            refuse_renames: true,
            refuse_hard_links: true,
            portal_names: Some((target.clone(), PathBuf::from("/host/.xdp-staging"))),
            hidden_portal_recovery: true,
            ..Default::default()
        };
        let err = copying().atomic_write_custom(&fs, NO_RETRY, &target, b"recoverable").unwrap_err();
        assert!(err.to_string().contains("document portal"), "{err}");
        assert!(err.to_string().contains("new content is kept"), "{err}");
        assert_eq!(err.to_string().matches("cannot save").count(), 1, "{err}");
        if existed {
            assert_eq!(std::fs::read(&target)?, ORIGINAL);
        } else {
            assert_eq!(std::fs::read(&target)?, b"recoverable");
        }
        let events = fs.events.borrow();
        assert!(events.contains(&"portal"));
        assert!(!events.contains(&"portal_recovery"));
        let copies = std::fs::read_dir(&d.0)?
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "new"))
            .map(|entry| std::fs::read(entry.path()))
            .collect::<io::Result<Vec<_>>>()?;
        assert_eq!(copies, [b"recoverable".to_vec()]);
    }

    // An existing destination: the check before the copy sees no name, the one after it sees the hidden one.
    {
        let d = TempDir::new("portal_copy_after");
        let target = d.0.join("edit.psd");
        std::fs::write(&target, ORIGINAL)?;
        let fs = Faulty {
            refuse_renames: true,
            refuse_hard_links: true,
            portal_names: Some((target.clone(), PathBuf::from("/host/.xdp-staging"))),
            // The check before the copy sees no name; the one after the copy sees the hidden one.
            portal_quiet_lookups: Cell::new(1),
            ..Default::default()
        };
        let err = copying().atomic_write_custom(&fs, NO_RETRY, &target, b"recoverable").unwrap_err();
        assert!(err.to_string().contains("document portal"), "{err}");
        assert!(err.to_string().contains("new content is kept"), "{err}");
        assert!(err.to_string().contains("the file as it was in"), "{err}");
        assert_eq!(err.to_string().matches("cannot save").count(), 1, "{err}");
        assert!(!read_only_location(&err));
        assert_eq!(fs.events.borrow().iter().filter(|event| **event == "portal").count(), 2);
        assert_eq!(std::fs::read(&target)?, b"recoverable");
        let kept = |extension: &str| {
            std::fs::read_dir(&d.0)?
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|e| e == extension))
                .map(|entry| std::fs::read(entry.path()))
                .collect::<io::Result<Vec<_>>>()
        };
        assert_eq!(kept("new")?, [b"recoverable".to_vec()]);
        assert_eq!(kept("old")?, [ORIGINAL.to_vec()]);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn portal_write_new_preserves_the_name_error_on_link_rename_and_copy() -> io::Result<()> {
    for (refuse_hard_links, refuse_renames) in [(false, false), (true, false), (true, true)] {
        let d = TempDir::new("portal_create");
        let target = d.0.join("edit.psd");
        let portal_names = Some((target.clone(), PathBuf::from("/host/.xdp-staging")));
        let fs = Faulty { refuse_hard_links, refuse_renames, portal_names, ..Default::default() };
        let err = write_new_custom(&fs, &target, b"new content").unwrap_err();
        assert!(err.to_string().contains("document portal"), "{err}");
        assert!(!read_only_location(&err));
        assert_eq!(std::fs::read(&target)?, b"new content");
        assert!(fs.events.borrow().contains(&"sync_dir"));
        assert_no_temp(&d.0);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn portal_refusal_reports_a_failed_folder_flush_without_claiming_success() -> io::Result<()> {
    let d = TempDir::new("portal_flush");
    let target = d.0.join("edit.psd");
    let fs = Faulty {
        portal_names: Some((target.clone(), PathBuf::from("/host/.xdp-staging"))),
        sync_dir_error: Some(io::ErrorKind::StorageFull),
        ..Default::default()
    };
    let err = atomic_write_custom(&fs, NO_RETRY, &target, b"retained content").unwrap_err();
    assert!(err.to_string().contains("document portal"), "{err}");
    assert!(err.to_string().contains("injected folder flush failure"), "{err}");
    assert!(!read_only_location(&err));
    assert!(!written_but_not_flushed(&err));
    assert_eq!(std::fs::read(&target)?, b"retained content");

    // A lookup that fails is not an absent name: the save fails and the bytes stay.
    {
        let d = TempDir::new("portal_lookup");
        let target = d.0.join("edit.psd");
        let fs = Faulty {
            portal_names: Some((target.clone(), PathBuf::from("/host/edit.psd"))),
            portal_lookup_error: Some(io::ErrorKind::PermissionDenied),
            ..Default::default()
        };
        let err = atomic_write_custom(&fs, NO_RETRY, &target, b"retained content").unwrap_err();
        assert!(err.to_string().contains("document portal"), "{err}");
        assert!(err.to_string().contains("injected portal lookup failure"), "{err}");
        assert!(!read_only_location(&err));
        assert_eq!(std::fs::read(&target)?, b"retained content");
    }
    Ok(())
}

/// Without the opt-in, a refused rename fails and leaves the file and its folder as they were.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_refused_rename_fails_without_the_copy_option() {
    let d = TempDir::new("no_rename_strict");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    let fs = Faulty { refuse_renames: true, ..Default::default() };
    let e = atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(read_only_location(&e), "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), ORIGINAL);
    assert_eq!(names(&d.0), ["doc.craft"]);
    let fs = Faulty { refuse_stage_in: Some(d.0.clone()), ..Default::default() };
    assert!(atomic_write_custom(&fs, NO_RETRY, &p, b"new").is_err());
    assert_eq!(std::fs::read(&p).unwrap(), ORIGINAL);
}

/// A folder that refuses the rename (some network shares): the new content, whole in the staging
/// file, is copied into the file itself, and a new file is created. A failed fill never gets as
/// far as the file.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_refused_rename_copies_the_content_into_the_file() {
    let d = TempDir::new("no_rename");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, b"original, and longer").unwrap();
    let fs = Faulty { refuse_renames: true, ..Default::default() };
    copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    copying().atomic_write_custom(&fs, NO_RETRY, &d.0.join("other.craft"), b"other").unwrap();
    assert_eq!(std::fs::read(d.0.join("other.craft")).unwrap(), b"other");
    assert_eq!(names(&d.0), ["doc.craft", "other.craft"], "the staging file and the copy of the old content are removed");
    let r = copying().atomic_write_with_custom(&fs, NO_RETRY, &p, |f| f.write_all(b"half").and(Err(io::Error::other("disk full"))));
    assert!(r.is_err());
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    assert_eq!(names(&d.0), ["doc.craft", "other.craft"]);
}

/// A refused rename where a symbolic link was put at the file's resolved name meanwhile: the file
/// the link names is not written.
#[cfg(unix)]
#[test]
fn a_refused_rename_does_not_write_through_a_link_put_at_the_name() {
    let d = TempDir::new("no_rename_link");
    let p = d.0.join("doc.craft");
    let elsewhere = d.0.join("elsewhere.txt");
    std::fs::write(&p, ORIGINAL).unwrap();
    std::fs::write(&elsewhere, b"someone else's").unwrap();
    struct Swap<'a>(Faulty, &'a Path, &'a Path);
    impl AtomicFs for Swap<'_> {
        fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
            self.0.create_new(path, permissions)
        }
        fn sync(&self, file: &File) -> io::Result<()> {
            self.0.sync(file)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            std::fs::remove_file(self.1)?;
            std::os::unix::fs::symlink(self.2, self.1)?;
            self.0.rename(from, to)
        }
        fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.0.hard_link(from, to)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            self.0.remove(path)
        }
        fn sync_dir(&self, dir: &Path) -> io::Result<()> {
            self.0.sync_dir(dir)
        }
        fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
            self.0.set_permissions(file, perms)
        }
        fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
            self.0.set_group(file, gid)
        }
    }
    let fs = Swap(Faulty { refuse_renames: true, ..Default::default() }, &p, &elsewhere);
    assert!(copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").is_err());
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"someone else's");
}

/// A refused rename over a file with a second hard link: copying into it would change the other
/// name too, so both stay as they were.
#[cfg(unix)]
#[test]
fn a_refused_rename_does_not_overwrite_a_file_with_two_names() {
    let d = TempDir::new("no_rename_two_names");
    let p = d.0.join("doc.craft");
    let other = d.0.join("other-name.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    std::fs::hard_link(&p, &other).unwrap();
    let fs = Faulty { refuse_renames: true, ..Default::default() };
    assert!(copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").is_err());
    assert_eq!(std::fs::read(&other).unwrap(), ORIGINAL);
    assert_eq!(names(&d.0), ["doc.craft", "other-name.craft"]);
}

/// A refused rename where the file cannot be written either (here a folder of that name): the
/// rename's error, nothing changed and no staging file left.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_refused_rename_over_a_file_that_cannot_be_written_changes_nothing() {
    let d = TempDir::new("no_rename_no_write");
    let p = d.0.join("doc.craft");
    std::fs::create_dir(&p).unwrap();
    let fs = Faulty { refuse_renames: true, ..Default::default() };
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(e.to_string().contains("refused by the share"), "{e}");
    assert!(p.is_dir());
    assert_eq!(names(&d.0), ["doc.craft"]);
}

/// A refused rename and a copy into the file that fails (its flush, after the copy of the old
/// content was flushed): the file is damaged, so the whole new content (renamed so the staging
/// sweep keeps it) and the copy of the old one stay, and the error names both.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_copy_into_the_file_keeps_the_old_content_and_the_new() {
    let d = TempDir::new("no_rename_copy_fails_late");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, b"original").unwrap();
    let fs = Faulty { refuse_renames: true, syncs_after_rename: Some(1), ..Default::default() };
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!read_only_location(&e), "{e}");
    assert_eq!(sweep_temp_files(&d.0, std::time::Duration::ZERO).unwrap(), 0);
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft" && !n.ends_with(".old")).collect();
    let [tmp] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(tmp.ends_with(".new"), "{left:?}");
    let old = old_path(&d.0.join(tmp));
    let message = e.to_string();
    assert!(message.contains(tmp.as_str()) && message.contains(&*old.to_string_lossy()), "{message}");
    assert_eq!((std::fs::read(&old).unwrap(), std::fs::read(d.0.join(tmp)).unwrap()), (b"original".to_vec(), b"new".to_vec()));
    let _ = std::fs::remove_file(old);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_unavailable_recovery_name_leaves_the_destination_unchanged() {
    for original in [Some(ORIGINAL), Some(b"".as_slice()), None] {
        for fail_recovery_create in [false, true] {
            let d = TempDir::new("no_recovery_name");
            let p = d.0.join("doc.craft");
            if let Some(bytes) = original {
                std::fs::write(&p, bytes).unwrap();
            }
            let fs = Faulty {
                refuse_renames: true,
                refuse_hard_links: true,
                fail_recovery_create,
                syncs_after_rename: Some(u32::from(fail_recovery_create)),
                ..Default::default()
            };
            let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
            assert!(!read_only_location(&e), "{e}");
            assert_eq!(std::fs::read(&p).ok().as_deref(), original);
            let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft").collect();
            let [tmp] = left.as_slice() else { panic!("one complete stage: {left:?}") };
            assert!(tmp.ends_with(".craft_tmp"), "{left:?}");
            assert!(e.to_string().contains(tmp.as_str()), "{e}");
            assert_eq!(std::fs::read(d.0.join(tmp)).unwrap(), b"new");
            assert_eq!(sweep_temp_files(&d.0, std::time::Duration::ZERO).unwrap(), 1);
            assert_eq!(std::fs::read(&p).ok().as_deref(), original);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_copied_recovery_file_survives_a_failed_overwrite_without_hard_links() {
    let d = TempDir::new("copied_recovery");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    let fs = Faulty { refuse_renames: true, refuse_hard_links: true, syncs_after_rename: Some(2), ..Default::default() };
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!read_only_location(&e), "{e}");
    assert_eq!(sweep_temp_files(&d.0, std::time::Duration::ZERO).unwrap(), 0);
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft" && !n.ends_with(".old")).collect();
    let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(new.ends_with(".new"), "{left:?}");
    let old = old_path(&d.0.join(new));
    assert!(e.to_string().contains(new.as_str()) && e.to_string().contains(&*old.to_string_lossy()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
    assert_eq!(std::fs::read(&old).unwrap(), ORIGINAL);
    let _ = std::fs::remove_file(old);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_copy_to_a_missing_destination_keeps_the_new_content_outside_the_sweep() {
    let d = TempDir::new("new_copy_recovery");
    let p = d.0.join("doc.craft");
    let fs = Faulty { refuse_renames: true, syncs_after_rename: Some(0), ..Default::default() };
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!p.exists());
    assert!(!read_only_location(&e), "{e}");
    assert_eq!(sweep_temp_files(&d.0, std::time::Duration::ZERO).unwrap(), 0);
    let left = names(&d.0);
    let [new] = left.as_slice() else { panic!("one recovery file: {left:?}") };
    assert!(new.ends_with(".new"), "{left:?}");
    assert!(e.to_string().contains(new.as_str()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
}

#[cfg(unix)]
#[test]
fn a_missing_destination_staged_elsewhere_is_created_private() {
    use std::os::unix::fs::PermissionsExt;

    let d = TempDir::new("new_private_copy");
    let p = d.0.join("doc.craft");
    let fs = Faulty { refuse_stage_in: Some(d.0.clone()), ..Default::default() };
    copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
    let creations = fs.creations.borrow();
    let (_, permissions) = creations.iter().find(|(path, _)| path == &p).unwrap();
    assert_eq!(*permissions, NewFilePermissions::Private);
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o077, 0);
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    assert_eq!(names(&d.0), ["doc.craft"]);
}

#[cfg(unix)]
#[test]
fn a_missing_destination_staged_beside_it_keeps_platform_creation_permissions() {
    use std::os::unix::fs::PermissionsExt;

    for refuse_hard_links in [false, true] {
        let d = TempDir::new("new_default_copy");
        let p = d.0.join("doc.craft");
        let reference = d.0.join("reference");
        RealFs.create_new(&reference, NewFilePermissions::PlatformDefault).unwrap();
        let fs = Faulty { refuse_renames: true, refuse_hard_links, ..Default::default() };
        copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
        let creations = fs.creations.borrow();
        let (_, permissions) = creations.iter().find(|(path, _)| path == &p).unwrap();
        assert_eq!(*permissions, NewFilePermissions::PlatformDefault);
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode(), std::fs::metadata(&reference).unwrap().permissions().mode());
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        assert_eq!(names(&d.0), ["doc.craft", "reference"]);
    }
}

/// A refused rename where a file already has the name the old content would be copied to: that
/// file is left as it is, the file is not overwritten, and the staging file with the new content
/// stays and is named.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_refused_rename_leaves_a_file_already_at_the_backup_name() {
    let d = TempDir::new("no_rename_backup_taken");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, b"original").unwrap();
    let fs = Faulty { refuse_renames: true, plant_old: true, ..Default::default() };
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft" && !n.ends_with(".old")).collect();
    let [tmp] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(e.to_string().contains(tmp.as_str()), "{e}");
    let old = old_path(&d.0.join(tmp));
    assert_eq!(std::fs::read(&old).unwrap(), b"an earlier copy");
    assert_eq!(std::fs::read(d.0.join(tmp)).unwrap(), b"new");
    assert_eq!(std::fs::read(&p).unwrap(), b"original");
    let _ = std::fs::remove_file(old);
}

/// A refused rename where the old content cannot be copied aside (no flush works): the file is
/// left as it was, and the staging file with the whole new content stays and is named.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_copy_aside_keeps_the_file_and_the_staging_file() {
    let d = TempDir::new("no_rename_copy_fails");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, b"original").unwrap();
    let fs = Faulty { refuse_renames: true, syncs_after_rename: Some(0), ..Default::default() };
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft").collect();
    let [tmp] = left.as_slice() else { panic!("one file with the new content: {left:?}") };
    assert!(tmp.ends_with(".new"), "{left:?}");
    assert!(e.to_string().contains(tmp.as_str()), "{e}");
    assert!(!read_only_location(&e), "{e}");
    assert_eq!(std::fs::read(d.0.join(tmp)).unwrap(), b"new");
    assert_eq!(std::fs::read(&p).unwrap(), b"original", "not overwritten without a copy of it");
}

/// [`Faulty`] with a hook run after each file it creates, before each rename (the hook may answer
/// the rename itself) and before each folder flush, and a log of those calls.
#[cfg(not(target_arch = "wasm32"))]
type CreatedHook<'a> = Box<dyn Fn(&Path, &File) + 'a>;
#[cfg(not(target_arch = "wasm32"))]
type RenamingHook<'a> = Box<dyn Fn(&Path, &Path) -> Option<io::Result<()>> + 'a>;

#[cfg(not(target_arch = "wasm32"))]
struct Hooked<'a> {
    inner: Faulty,
    log: std::cell::RefCell<Vec<String>>,
    created: CreatedHook<'a>,
    renaming: RenamingHook<'a>,
    flushing: Box<dyn Fn(&Path) + 'a>,
    /// Called with the name a hard link is about to be given.
    linking: Box<dyn Fn(&Path) + 'a>,
    /// Called after each file flush.
    syncing: Box<dyn Fn(&File) + 'a>,
    /// Called with the name of a file about to be removed.
    removing: Box<dyn Fn(&Path) + 'a>,
    /// This many more folder flushes work and the next fail.
    dir_flushes_left: Cell<Option<u32>>,
    /// Every file flush fails once a file is created at this path.
    fail_syncs_after_creating: Option<PathBuf>,
    syncs_failing: Cell<bool>,
    /// The kind of that failed folder flush.
    dir_flush_error: io::ErrorKind,
    /// Every folder flush fails with `Unsupported`, as on a volume that cannot flush folders.
    unflushable_folders: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> Hooked<'a> {
    fn new(inner: Faulty) -> Self {
        Self {
            inner,
            log: Default::default(),
            created: Box::new(|_, _| ()),
            renaming: Box::new(|_, _| None),
            flushing: Box::new(|_| ()),
            linking: Box::new(|_| ()),
            syncing: Box::new(|_| ()),
            removing: Box::new(|_| ()),
            dir_flushes_left: Cell::new(None),
            fail_syncs_after_creating: None,
            syncs_failing: Cell::new(false),
            dir_flush_error: io::ErrorKind::StorageFull,
            unflushable_folders: false,
        }
    }
    fn index(&self, entry: &str) -> Option<usize> {
        self.log.borrow().iter().position(|e| e == entry)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl AtomicFs for Hooked<'_> {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        let file = self.inner.create_new(path, permissions)?;
        self.log.borrow_mut().push(format!("create {}", path.file_name().unwrap_or_default().to_string_lossy()));
        (self.created)(path, &file);
        if self.fail_syncs_after_creating.as_deref() == Some(path) {
            self.syncs_failing.set(true);
        }
        Ok(file)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        if self.syncs_failing.get() {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "injected: the flush failed"));
        }
        self.inner.sync(file)?;
        (self.syncing)(file);
        Ok(())
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        match (self.renaming)(from, to) {
            Some(r) => r,
            None => self.inner.rename(from, to),
        }
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        (self.linking)(to);
        self.inner.hard_link(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        (self.removing)(path);
        self.inner.remove(path)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.log.borrow_mut().push("sync_dir".to_owned());
        (self.flushing)(dir);
        if self.unflushable_folders {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "injected: folders cannot be flushed"));
        }
        if let Some(left) = self.dir_flushes_left.get() {
            if left == 0 {
                return Err(io::Error::new(self.dir_flush_error, "injected: the folder flush failed"));
            }
            self.dir_flushes_left.set(Some(left - 1));
        }
        self.inner.sync_dir(dir)
    }
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        self.inner.set_permissions(file, perms)
    }
    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        self.inner.set_group(file, gid)
    }
}

/// On Windows the copy of the file as it was goes in the system's temporary folder, not beside the
/// destination, whose folder's access rules it would take.
#[cfg(windows)]
#[test]
fn the_copy_aside_is_kept_in_the_system_temporary_folder_on_windows() {
    let tmp = Path::new(r"C:\share\.doc.craft.1-2.craft_tmp");
    assert_eq!(old_path(tmp), std::env::temp_dir().join(".doc.craft.1-2.old"));
}

/// A refused rename to a missing or empty file: the folder holding the new content is flushed
/// before the file is created or overwritten, so a power loss during the copy leaves that content
/// findable.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_recovery_folder_is_flushed_before_the_file_is_written() {
    for original in [None, Some(b"".as_slice())] {
        let d = TempDir::new("flush_recovery");
        let p = d.0.join("doc.craft");
        if let Some(bytes) = original {
            std::fs::write(&p, bytes).unwrap();
        }
        // The destination's length at the first folder flush. The copy holds the file's lock by
        // then, and on Windows that lock stops other handles from reading it, so the length is read
        // from the file's metadata.
        let at_first_flush = std::cell::RefCell::new(None);
        let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
        fs.flushing = Box::new(|_| {
            if at_first_flush.borrow().is_none() {
                *at_first_flush.borrow_mut() = Some(std::fs::metadata(&p).ok().map(|m| m.len()));
            }
        });
        copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        let log = fs.log.borrow().clone();
        let flushed = fs.index("sync_dir").unwrap_or(usize::MAX);
        match original {
            None => assert!(flushed < fs.index("create doc.craft").unwrap_or(0), "{log:?}"),
            // An empty file has no copy aside, whose flush would come first: the first flush finds
            // it still empty.
            Some(_) => assert_eq!(*at_first_flush.borrow(), Some(Some(0)), "{log:?}"),
        }
    }
}

/// A refused rename to a missing file that another writer locks as soon as it is created: the
/// copy waits for the lock and then gives up, leaving that writer's file alone, and the new
/// content stays and is named.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_created_file_is_locked_before_the_copy() {
    let d = TempDir::new("lock_created");
    let p = d.0.join("doc.craft");
    let holder = std::cell::RefCell::new(None);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    fs.created = Box::new(|path, _| {
        if path == p {
            let other = OpenOptions::new().write(true).open(path).unwrap();
            other.try_lock().unwrap();
            *holder.borrow_mut() = Some(other);
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!read_only_location(&e), "{e}");
    // Windows locks are mandatory: let the other writer go before reading the file.
    assert!(holder.borrow_mut().take().is_some());
    assert_eq!(std::fs::read(&p).unwrap(), b"", "the other writer's file is not written");
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft").collect();
    let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(new.ends_with(".new") && e.to_string().contains(new.as_str()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
}

/// A refused rename where the file is moved away and another put at its name while the old
/// content is copied aside: neither is overwritten, and the new content stays and is named.
#[cfg(unix)]
#[test]
fn a_file_replaced_before_the_copy_is_not_overwritten() {
    let d = TempDir::new("replaced_before_copy");
    let p = d.0.join("doc.craft");
    let moved = d.0.join("moved.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    let swapped = Cell::new(false);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    fs.flushing = Box::new(|_| {
        if !swapped.get() && names(&d.0).iter().any(|n| n.ends_with(".old")) {
            swapped.set(true);
            std::fs::rename(&p, &moved).unwrap();
            std::fs::write(&p, b"someone else's").unwrap();
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(swapped.get());
    assert!(!read_only_location(&e), "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"someone else's");
    assert_eq!(std::fs::read(&moved).unwrap(), ORIGINAL);
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n.ends_with(".new") || n.ends_with(".old")).collect();
    let [new] = left.as_slice() else { panic!("only the new content: {left:?}") };
    assert!(e.to_string().contains(new.as_str()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
}

/// A refused rename on a volume without hard links, where another writer could create the
/// recovery name at any moment: the new content never replaces a file at that name.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_recovery_name_never_replaces_another_file() {
    let d = TempDir::new("recovery_no_replace");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    let planted = std::cell::RefCell::new(None);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, refuse_hard_links: true, ..Default::default() });
    // Another writer creates a file at the recovery name just as the new content is given it.
    fs.linking = Box::new(|to| {
        if to.extension().is_some_and(|ext| ext == "new") && planted.borrow().is_none() {
            std::fs::write(to, b"another writer's").unwrap();
            *planted.borrow_mut() = Some(to.to_path_buf());
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!read_only_location(&e), "{e}");
    let at = planted.borrow().clone().expect("the recovery name was given at the hard link");
    assert_eq!(std::fs::read(at).unwrap(), b"another writer's", "the other writer's file was replaced");
    assert_eq!(std::fs::read(&p).unwrap(), ORIGINAL);

    // Another writer's file is already at the recovery name when the stage is made: it stays, and
    // so does the destination.
    let d = TempDir::new("recovery_taken");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    let planted = std::cell::RefCell::new(None);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, refuse_hard_links: true, ..Default::default() });
    fs.created = Box::new(|path, _| {
        if path.extension().is_some_and(|ext| ext == "craft_tmp") {
            let at = path.with_extension("new");
            std::fs::write(&at, b"another writer's").unwrap();
            *planted.borrow_mut() = Some(at);
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!read_only_location(&e), "{e}");
    let at = planted.borrow().clone().unwrap();
    assert_eq!(std::fs::read(at).unwrap(), b"another writer's");
    assert_eq!(std::fs::read(&p).unwrap(), ORIGINAL);
}

/// A folder that takes no staging file but lets the file be written: the content goes through the
/// system's temporary folder, no rename is tried, and nothing is left there. A file that cannot be
/// written either gets the folder's error, and a missing folder is still an error.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_folder_that_refuses_the_staging_file_still_saves() {
    let d = TempDir::new("no_stage");
    let name = format!("refused-stage-{}.craft", std::process::id());
    let p = d.0.join(&name);
    std::fs::write(&p, b"original, and longer").unwrap();
    let fs = Faulty { refuse_stage_in: Some(d.0.clone()), ..Default::default() };
    copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    assert_eq!(fs.renames.get(), 0);
    assert_eq!(names(&d.0), std::slice::from_ref(&name));
    assert!(!names(&std::env::temp_dir()).iter().any(|n| n.contains(&name)), "nothing is left in the system's folder");
    let folder = d.0.join("folder");
    std::fs::create_dir(&folder).unwrap();
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &folder, b"new").unwrap_err();
    assert!(e.to_string().contains("refuses new files"), "{e}");
    assert!(folder.is_dir());
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &d.0.join("absent").join("doc.craft"), b"lost").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::NotFound);
}

/// A refused rename to a missing file that another writer creates first: that file stays as it
/// is, and the new content stays and is named.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_file_created_first_by_another_writer_keeps_the_new_content() {
    let d = TempDir::new("created_first");
    let p = d.0.join("doc.craft");
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    // The folder flush before the file is created is the last step before its creation.
    fs.flushing = Box::new(|_| {
        if !p.exists() {
            std::fs::write(&p, b"someone else's").unwrap();
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"someone else's");
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft").collect();
    let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(new.ends_with(".new") && e.to_string().contains(new.as_str()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
}

#[cfg(unix)]
#[test]
fn a_created_destination_that_disappears_keeps_the_new_content() {
    let d = TempDir::new("removed_after_create");
    let p = std::fs::canonicalize(&d.0).unwrap().join("doc.craft");
    let fs = Faulty { refuse_renames: true, remove_after_create: Some(p.clone()), ..Default::default() };
    let options = copying().with_new_file_permissions(NewFilePermissions::Private);
    let e = options.atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(e.get_ref().is_some_and(|inner| inner.is::<RecoveryError>()), "{e}");
    let left = names(&d.0);
    let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(new.ends_with(".new") && e.to_string().contains(new.as_str()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
}

/// A refused rename to a missing file that another writer writes into as soon as this save
/// creates it: that writer's content is not overwritten, and the new content stays and is named.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_created_file_another_writer_filled_is_not_overwritten() {
    let d = TempDir::new("filled_first");
    let p = d.0.join("doc.craft");
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    fs.created = Box::new(|path, _| {
        if path == p {
            std::fs::write(path, b"longer").unwrap();
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!read_only_location(&e), "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"longer");
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft").collect();
    let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(new.ends_with(".new") && e.to_string().contains(new.as_str()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
}

/// A folder that refuses the staging file with `Unsupported` still saves through the system's
/// temporary folder, as with any other refusal.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_folder_that_refuses_the_staging_file_as_unsupported_still_saves() {
    let d = TempDir::new("no_stage_unsupported");
    let name = format!("unsupported-stage-{}.craft", std::process::id());
    let p = d.0.join(&name);
    std::fs::write(&p, ORIGINAL).unwrap();
    let fs = Faulty { refuse_stage_in: Some(d.0.clone()), stage_refusal: Some(io::ErrorKind::Unsupported), ..Default::default() };
    copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    assert_eq!(names(&d.0), std::slice::from_ref(&name));
}

/// A refused rename where the destination was missing when the save started and another writer
/// created it before the rename was refused: that file is not overwritten, and the new content
/// stays and is named.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_file_created_before_the_refused_rename_is_not_overwritten() {
    let d = TempDir::new("created_before_refusal");
    let p = d.0.join("doc.craft");
    let mut fs = Hooked::new(Faulty::default());
    fs.renaming = Box::new(|_, _| {
        std::fs::write(&p, b"someone else's").unwrap();
        Some(Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: refused by the share")))
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"someone else's");
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft").collect();
    let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(new.ends_with(".new") && e.to_string().contains(new.as_str()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
}

/// A refused rename where another file was put at the destination's name after the save started:
/// that file is not overwritten, and the new content stays and is named.
#[cfg(unix)]
#[test]
fn a_file_replaced_before_the_refused_rename_is_not_overwritten() {
    let d = TempDir::new("replaced_before_refusal");
    let p = d.0.join("doc.craft");
    let other = d.0.join("other");
    std::fs::write(&p, ORIGINAL).unwrap();
    let mut fs = Hooked::new(Faulty::default());
    fs.renaming = Box::new(|_, _| {
        std::fs::write(&other, b"someone else's").unwrap();
        std::fs::rename(&other, &p).unwrap();
        Some(Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: refused by the share")))
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!read_only_location(&e), "{e}");
    assert_eq!(std::fs::read(&p).unwrap(), b"someone else's");
    let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft").collect();
    let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(new.ends_with(".new") && e.to_string().contains(new.as_str()), "{e}");
    assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
}

/// A refused rename where another file takes the destination's name while the copy is flushed:
/// the save fails, that file is left as it is, and the new content stays and is named. Both for
/// an existing destination and for one the save creates.
#[cfg(unix)]
#[test]
fn a_file_replaced_during_the_copy_fails_the_save() {
    use std::os::unix::fs::MetadataExt;

    for existing in [true, false] {
        let d = TempDir::new("replaced_during_copy");
        let p = d.0.join("doc.craft");
        let other = d.0.join("other");
        if existing {
            std::fs::write(&p, ORIGINAL).unwrap();
        }
        let swapped = Cell::new(false);
        let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
        fs.syncing = Box::new(|file| {
            let (Ok(at_name), Ok(flushed)) = (std::fs::symlink_metadata(&p), file.metadata()) else { return };
            if !swapped.get() && at_name.ino() == flushed.ino() && flushed.len() == 3 {
                swapped.set(true);
                std::fs::write(&other, b"someone else's").unwrap();
                std::fs::rename(&other, &p).unwrap();
            }
        });
        let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
        assert!(swapped.get(), "existing: {existing}");
        assert!(!read_only_location(&e), "{e}");
        assert_eq!(std::fs::read(&p).unwrap(), b"someone else's", "existing: {existing}");
        let left: Vec<_> = names(&d.0).into_iter().filter(|n| n.ends_with(".new")).collect();
        let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
        assert!(e.to_string().contains(new.as_str()), "{e}");
        assert_eq!(std::fs::read(d.0.join(new)).unwrap(), b"new");
    }
}

/// A refused rename to a missing file whose folder cannot be flushed after the copy: the save
/// fails, and the new content stays and is named.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_flush_after_creating_the_file_keeps_the_new_content() {
    for kind in [io::ErrorKind::StorageFull, io::ErrorKind::PermissionDenied] {
        let d = TempDir::new("created_unflushed");
        let p = d.0.join("doc.craft");
        let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
        // The recovery folder's flush works; the flush after the copy fails.
        fs.dir_flushes_left.set(Some(1));
        fs.dir_flush_error = kind;
        let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
        assert!(!read_only_location(&e), "{kind:?}: {e}");
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        let left: Vec<_> = names(&d.0).into_iter().filter(|n| n != "doc.craft").collect();
        let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
        assert!(new.ends_with(".new") && e.to_string().contains(new.as_str()), "{e}");
        assert!(written_but_not_flushed(&e), "the file is written, only its folder is not flushed: {e}");
    }
}

/// A refused rename to a missing file whose folder is moved away before the flush after the copy:
/// the file is not at its path, so the save is not reported as written, and the error says where
/// the file and the new content went.
#[cfg(unix)]
#[test]
fn a_folder_moved_before_the_flush_after_creating_the_file_is_not_reported_as_written() {
    let d = TempDir::new("created_moved");
    let folder = d.0.join("in");
    let moved = d.0.join("moved");
    std::fs::create_dir(&folder).unwrap();
    let p = folder.join("doc.craft");
    let flushes = Cell::new(0);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    // The recovery folder's flush works; the folder moves before the flush after the copy.
    fs.flushing = Box::new(|_| {
        flushes.set(flushes.get() + 1);
        if flushes.get() == 2 {
            std::fs::rename(&folder, &moved).unwrap();
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::NotFound, "{e}");
    assert!(!written_but_not_flushed(&e), "the file is not at its path: {e}");
    assert!(!read_only_location(&e), "{e}");
    assert!(!p.exists());
    assert_eq!(std::fs::read(moved.join("doc.craft")).unwrap(), b"new");
    let left: Vec<_> = names(&moved).into_iter().filter(|n| n != "doc.craft").collect();
    let [new] = left.as_slice() else { panic!("the new content: {left:?}") };
    assert!(new.ends_with(".new") && e.to_string().contains(new.as_str()) && e.to_string().contains("moved or removed"), "{e}");
}

/// As above, with the flush after the move failing for another reason: the file is not at its
/// path, so the save is still not reported as written.
#[cfg(unix)]
#[test]
fn a_folder_moved_before_a_failed_flush_is_not_reported_as_written() {
    let d = TempDir::new("created_moved_unflushed");
    let folder = d.0.join("in");
    let moved = d.0.join("moved");
    std::fs::create_dir(&folder).unwrap();
    let p = folder.join("doc.craft");
    let flushes = Cell::new(0);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    fs.dir_flushes_left.set(Some(1));
    fs.dir_flush_error = io::ErrorKind::PermissionDenied;
    fs.flushing = Box::new(|_| {
        flushes.set(flushes.get() + 1);
        if flushes.get() == 2 {
            std::fs::rename(&folder, &moved).unwrap();
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!written_but_not_flushed(&e), "the file is not at its path: {e}");
    assert!(e.to_string().contains("moved or removed"), "{e}");
    assert_eq!(std::fs::read(moved.join("doc.craft")).unwrap(), b"new");
}

/// As above, with only the file removed and its folder in place: the error names the full path of
/// the new content, which stays beside the file's path.
#[cfg(unix)]
#[test]
fn a_file_removed_before_a_failed_flush_names_the_new_content() {
    let d = TempDir::new("created_removed_unflushed");
    let p = d.0.join("doc.craft");
    let flushes = Cell::new(0);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    fs.dir_flushes_left.set(Some(1));
    fs.dir_flush_error = io::ErrorKind::PermissionDenied;
    fs.flushing = Box::new(|_| {
        flushes.set(flushes.get() + 1);
        if flushes.get() == 2 {
            std::fs::remove_file(&p).unwrap();
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!written_but_not_flushed(&e), "the file is not at its path: {e}");
    let text = e.to_string();
    let kept = text.split("kept in ").nth(1).map(str::trim).unwrap_or_default();
    assert!(Path::new(kept).starts_with(&d.0), "{e}");
    assert_eq!(std::fs::read(kept).unwrap(), b"new", "{e}");
}

/// As above, with a file put where a folder above the destination was: the path no longer reaches
/// a folder, and the save is not reported as written.
#[cfg(unix)]
#[test]
fn a_folder_above_replaced_by_a_file_before_the_flush_is_not_reported_as_written() {
    let d = TempDir::new("created_ancestor_file");
    let above = d.0.join("above");
    let folder = above.join("in");
    let moved = d.0.join("moved");
    std::fs::create_dir_all(&folder).unwrap();
    let p = folder.join("doc.craft");
    let flushes = Cell::new(0);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    fs.flushing = Box::new(|_| {
        flushes.set(flushes.get() + 1);
        if flushes.get() == 2 {
            std::fs::rename(&above, &moved).unwrap();
            std::fs::write(&above, b"not a folder").unwrap();
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert!(!written_but_not_flushed(&e), "the file is not at its path: {e}");
    assert!(e.to_string().contains("moved or removed"), "{e}");
    assert_eq!(std::fs::read(moved.join("in").join("doc.craft")).unwrap(), b"new");
}

/// As above, with the new content staged in the system's folder: the new content stays there, so
/// the error names its full path and does not say it went with the folder.
#[cfg(unix)]
#[test]
fn a_folder_moved_before_the_flush_names_new_content_kept_elsewhere() {
    let d = TempDir::new("created_moved_elsewhere");
    let folder = d.0.join("in");
    let moved = d.0.join("moved");
    std::fs::create_dir(&folder).unwrap();
    let p = folder.join("doc.craft");
    let mut fs = Hooked::new(Faulty { refuse_stage_in: Some(folder.clone()), ..Default::default() });
    fs.flushing = Box::new(|dir| {
        if dir == folder.as_path() {
            std::fs::rename(&folder, &moved).unwrap();
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::NotFound, "{e}");
    assert!(!written_but_not_flushed(&e), "the file is not at its path: {e}");
    assert_eq!(std::fs::read(moved.join("doc.craft")).unwrap(), b"new");
    assert_eq!(names(&moved), ["doc.craft"]);
    let text = e.to_string();
    let kept = text.split("kept in ").nth(1).map(str::trim).unwrap_or_default();
    assert!(!kept.is_empty(), "{e}");
    assert_eq!(std::fs::read(kept).unwrap(), b"new", "{e}");
    assert!(!text.contains("went with the folder;") && !text.contains("the new content ("), "{e}");
    let _ = std::fs::remove_file(kept);
}

/// New content staged outside a moved folder is reported gone only when the lookup finds nothing:
/// a lookup that fails for another reason names the path where the content may still be.
#[test]
fn new_content_is_reported_gone_only_when_its_lookup_finds_nothing() {
    let new = Path::new("stage").join("doc.craft.new");
    assert!(staged_elsewhere(Ok(()), &new).starts_with("the new content is kept in "));
    let gone = staged_elsewhere(Err(io::Error::new(io::ErrorKind::NotFound, "injected")), &new);
    assert!(gone.starts_with("the new content is no longer at "), "{gone}");
    let unknown = staged_elsewhere(Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected")), &new);
    assert!(!unknown.contains("no longer at"), "{unknown}");
    assert!(unknown.contains("could not be checked") && unknown.ends_with(&format!("may still be in {}", new.display())), "{unknown}");
}

/// File identities on Windows: the name and the open file are the same file only when the volume
/// serial number and the file index both match.
#[test]
fn file_ids_match_only_on_the_same_volume_and_index() {
    assert!(same_file_id((7, 42), (7, 42)));
    assert!(!same_file_id((7, 42), (7, 43)), "another file on the same volume");
    assert!(!same_file_id((7, 42), (8, 42)), "the same index on another volume");
}

/// A refused rename to a missing file whose copy fails: the file this save created is removed
/// while this save still holds its lock, so another writer cannot fill it first.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_copy_into_a_created_file_is_removed_under_its_lock() {
    let d = TempDir::new("created_failed_copy");
    let p = d.0.join("doc.craft");
    // Whether another handle could lock the file when its removal started.
    let free_at_removal = Cell::new(None);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, ..Default::default() });
    // The flush of the copy into the created file fails.
    fs.fail_syncs_after_creating = Some(p.clone());
    fs.removing = Box::new(|path| {
        if path == p
            && let Ok(other) = OpenOptions::new().write(true).open(path)
        {
            free_at_removal.set(Some(!matches!(other.try_lock(), Err(std::fs::TryLockError::WouldBlock))));
        }
    });
    let e = copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap_err();
    assert_eq!(free_at_removal.get(), Some(false), "the created file is removed while it is locked: {e}");
    assert!(!p.exists(), "{e}");
}

/// A refused rename where hard links fail, on a volume that cannot flush folders: the copies made
/// for recovery are kept, and the file is written, whether it was empty or held content.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn copies_for_recovery_work_on_a_volume_without_folder_flushes() {
    for original in [b"".as_slice(), ORIGINAL] {
        let d = TempDir::new("unflushable_folders");
        let p = d.0.join("doc.craft");
        std::fs::write(&p, original).unwrap();
        let mut fs = Hooked::new(Faulty { refuse_renames: true, refuse_hard_links: true, ..Default::default() });
        fs.unflushable_folders = true;
        copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
    }
}

/// A refused rename over a file its group may read, where hard links fail: the copy of the new
/// content kept for recovery is owner-only, since it need not be in the file's group.
#[cfg(unix)]
#[test]
fn the_copied_new_content_of_an_existing_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let d = TempDir::new("kept_private");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();
    let mode = Cell::new(None);
    let mut fs = Hooked::new(Faulty { refuse_renames: true, refuse_hard_links: true, ..Default::default() });
    // The first folder flush comes once the new content has its name.
    fs.flushing = Box::new(|_| {
        if mode.get().is_none() {
            let new = names(&d.0).into_iter().find(|n| n.ends_with(".new")).expect("the new content");
            mode.set(Some(std::fs::metadata(d.0.join(new)).unwrap().permissions().mode()));
        }
    });
    copying().atomic_write_custom(&fs, NO_RETRY, &p, b"new").unwrap();
    assert_eq!(mode.get().map(|m| m & 0o077), Some(0));
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o640);
}

/// A folder that refuses the staging file, for a file that exists: a callback that widens the
/// stage's mode in the system's folder does not widen the new content kept there.
#[cfg(unix)]
#[test]
fn a_widened_stage_in_the_system_folder_is_made_owner_only_again() {
    use std::os::unix::fs::PermissionsExt;
    let d = TempDir::new("widened_elsewhere");
    let name = format!("widened-{}.craft", std::process::id());
    let p = d.0.join(&name);
    std::fs::write(&p, ORIGINAL).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mode = Cell::new(None);
    let mut fs = Hooked::new(Faulty { refuse_stage_in: Some(d.0.clone()), ..Default::default() });
    // The first folder flush is the system folder's, once the new content has its name there.
    fs.flushing = Box::new(|dir| {
        if mode.get().is_none() {
            let new = names(dir).into_iter().find(|n| n.contains(&name) && n.ends_with(".new")).expect("the new content");
            mode.set(Some(std::fs::metadata(dir.join(new)).unwrap().permissions().mode()));
        }
    });
    copying()
        .atomic_write_with_custom(&fs, NO_RETRY, &p, |f| {
            f.write_all(b"new")?;
            f.set_permissions(std::fs::Permissions::from_mode(0o644))
        })
        .unwrap();
    assert_eq!(mode.get().map(|m| m & 0o077), Some(0));
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
}

/// A write callback that fails with `PermissionDenied`, for example on an input file it reads,
/// does not make the destination look read-only.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_callback_permission_error_is_not_a_read_only_location() {
    let d = TempDir::new("callback_denied");
    let p = d.0.join("doc.craft");
    let e = atomic_write_with(&p, |_| Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: input denied"))).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(!read_only_location(&e), "{e}");
    assert!(!e.to_string().contains("not writable"), "{e}");
}

/// The same for a checked write: a callback's `PermissionDenied` is not the folder's.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_checked_write_callback_permission_error_is_not_a_read_only_location() {
    let d = TempDir::new("checked_callback_denied");
    let p = d.0.join("doc.craft");
    let e = atomic_write_checked(&p, |_| Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: input denied")), |_| Ok(())).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(!read_only_location(&e), "{e}");
    assert!(!e.to_string().contains("not writable"), "{e}");
}

/// On Windows a folder put at the destination's name is not taken for the opened file.
#[cfg(windows)]
#[test]
fn a_folder_at_the_name_is_not_the_opened_file() {
    let d = TempDir::new("folder_at_name");
    let file = d.0.join("other.craft");
    std::fs::write(&file, b"x").unwrap();
    let opened = File::open(&file).unwrap();
    let folder = d.0.join("doc.craft");
    std::fs::create_dir(&folder).unwrap();
    assert!(still_at_name(&folder, &opened).is_err());
}

#[test]
fn read_only_location_uses_the_kind_and_excludes_recovery_errors() {
    for (kind, expected) in [
        (io::ErrorKind::PermissionDenied, true),
        (io::ErrorKind::ReadOnlyFilesystem, true),
        (io::ErrorKind::StorageFull, false),
        (io::ErrorKind::QuotaExceeded, false),
        (io::ErrorKind::NotFound, false),
        (io::ErrorKind::Other, false),
    ] {
        assert_eq!(read_only_location(&io::Error::new(kind, "injected")), expected, "{kind:?}");
        let recovery = io::Error::new(kind, RecoveryError("the new content is kept in a.craft_tmp".into()));
        assert!(!read_only_location(&recovery), "recovery: {kind:?}");
        assert_eq!(recovery.kind(), kind);
        assert_eq!(recovery.to_string(), "the new content is kept in a.craft_tmp");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn sweep_of_a_missing_folder_is_an_error() {
    let d = TempDir::new("sweep_missing");
    let err = sweep_temp_files(&d.0.join("absent"), std::time::Duration::ZERO).err().map(|e| e.kind());
    assert_eq!(err, Some(io::ErrorKind::NotFound));
}

/// The error a check gives for work canceled while the file was written.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct Canceled;

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Display for Canceled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("canceled")
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::error::Error for Canceled {}

/// A check that passes until `cancel` is set, then fails with [`Canceled`]; it counts its calls.
#[cfg(not(target_arch = "wasm32"))]
fn cancel_check<'a>(cancel: &'a Cell<bool>, calls: &'a Cell<u32>) -> impl Fn(&Path) -> io::Result<()> + 'a {
    move |_| {
        calls.set(calls.get() + 1);
        if cancel.get() { Err(io::Error::other(Canceled)) } else { Ok(()) }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_save_canceled_while_it_is_written_keeps_the_original() {
    let d = TempDir::new("checked_cancel");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).ok();
    let (cancel, calls) = (Cell::new(false), Cell::new(0));
    let e = atomic_write_checked(
        &p,
        |f| {
            cancel.set(true);
            f.write_all(b"new content")
        },
        cancel_check(&cancel, &calls),
    );
    assert!(e.err().and_then(|e| e.into_inner()).is_some_and(|e| e.is::<Canceled>()), "the check's error is returned as it is");
    assert_eq!(calls.get(), 2);
    assert_eq!(std::fs::read(&p).ok(), Some(ORIGINAL.to_vec()));
    assert_no_temp(&d.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_refused_check_stops_the_save_before_anything_is_written() {
    let d = TempDir::new("checked_refused");
    let p = d.0.join("doc.craft");
    let (cancel, calls) = (Cell::new(true), Cell::new(0));
    let filled = Cell::new(false);
    let e = atomic_write_checked(
        &p,
        |_| {
            filled.set(true);
            Ok(())
        },
        cancel_check(&cancel, &calls),
    );
    assert!(e.is_err());
    assert!(!filled.get(), "the content was written although the check refused the save");
    assert_eq!(calls.get(), 1);
    assert!(!p.exists());
    assert_no_temp(&d.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_save_canceled_while_the_rename_is_retried_keeps_the_original() {
    let d = TempDir::new("checked_retry");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).ok();
    let fs = Faulty { locked_renames: Cell::new(1), ..Default::default() };
    let (cancel, calls) = (Cell::new(false), Cell::new(0));
    let check = |target: &Path| {
        // Canceled once the first rename has failed on a held file.
        cancel.set(fs.renames.get() > 0);
        cancel_check(&cancel, &calls)(target)
    };
    let e =
        replace_with_options(&fs, RenameRetry { attempts: 3, first_delay_ms: 0 }, &p, WriteOptions::default(), |f| f.write_all(b"new"), Some(&check));
    assert!(e.err().and_then(|e| e.into_inner()).is_some_and(|e| e.is::<Canceled>()), "the check's error is returned as it is");
    assert_eq!(fs.renames.get(), 1);
    assert_eq!(std::fs::read(&p).ok(), Some(ORIGINAL.to_vec()));
    assert_no_temp(&d.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_refused_check_is_not_retried_as_a_held_file() {
    let d = TempDir::new("checked_no_retry");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).ok();
    let fs = Faulty::default();
    let calls = Cell::new(0);
    let check = |_: &Path| {
        calls.set(calls.get() + 1);
        if calls.get() > 1 { Err(io::Error::new(io::ErrorKind::PermissionDenied, "no longer allowed")) } else { Ok(()) }
    };
    let e =
        replace_with_options(&fs, RenameRetry { attempts: 3, first_delay_ms: 0 }, &p, WriteOptions::default(), |f| f.write_all(b"new"), Some(&check));
    assert_eq!(e.map_err(|e| e.to_string()), Err("no longer allowed".to_string()));
    assert_eq!(calls.get(), 2);
    assert_eq!(fs.renames.get(), 0);
    assert_eq!(std::fs::read(&p).ok(), Some(ORIGINAL.to_vec()));
    assert_no_temp(&d.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_new_file_canceled_after_its_hard_link_fails_is_not_created() {
    let d = TempDir::new("checked_new_copy");
    let p = d.0.join("doc.craft");
    let fs = Faulty { refuse_hard_links: true, ..Default::default() };
    let (cancel, calls) = (Cell::new(false), Cell::new(0));
    let check = |target: &Path| {
        // Canceled once the hard link has failed.
        cancel.set(fs.events.borrow().contains(&"hard_link"));
        cancel_check(&cancel, &calls)(target)
    };
    let e = create_with_options(&fs, &p, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check));
    assert!(e.err().and_then(|e| e.into_inner()).is_some_and(|e| e.is::<Canceled>()), "the check's error is returned as it is");
    assert_eq!(calls.get(), 3);
    assert!(!p.exists());
    assert_no_temp(&d.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_checked_new_file_is_renamed_or_copied_where_hard_links_fail() {
    for refuse_renames in [false, true] {
        let d = TempDir::new("checked_new_unlinked");
        let p = d.0.join("doc.craft");
        let fs = Faulty { refuse_hard_links: true, refuse_renames, ..Default::default() };
        let (cancel, calls) = (Cell::new(false), Cell::new(0));
        let check = cancel_check(&cancel, &calls);
        assert!(create_with_options(&fs, &p, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check)).is_ok());
        assert_eq!(calls.get(), 3);
        assert_eq!(std::fs::read(&p).ok(), Some(b"new".to_vec()));
        // Only the copy flushes a second file.
        assert_eq!(fs.events.borrow().iter().filter(|e| **e == "sync_file").count(), if refuse_renames { 2 } else { 1 });
        assert_no_temp(&d.0);
    }
}

/// Where hard links fail, the name holds an empty file until the finished one is renamed over it, so no reader sees a
/// part of it. A file another writer has there first, or fills by then, stays.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_new_file_without_hard_links_is_never_partly_written_and_replaces_nothing() {
    let d = TempDir::new("new_unlinked");
    let p = d.0.join("doc.craft");
    let refusing = || Hooked::new(Faulty { refuse_hard_links: true, ..Default::default() });

    let before_rename = std::cell::RefCell::new(None);
    let mut fs = refusing();
    fs.renaming = Box::new(|from, to| {
        *before_rename.borrow_mut() = Some((std::fs::read(from).ok(), std::fs::read(to).ok()));
        None
    });
    assert!(write_new_custom(&fs, &p, b"new").is_ok());
    assert_eq!(before_rename.take(), Some((Some(b"new".to_vec()), Some(Vec::new()))), "the finished file, then the empty one it replaces");
    assert_eq!(std::fs::read(&p).ok(), Some(b"new".to_vec()));

    std::fs::remove_file(&p).unwrap();
    let mut first = refusing();
    first.linking = Box::new(|to| std::fs::write(to, b"theirs").unwrap());
    let mut filled = refusing();
    filled.created = Box::new(|path, _| {
        if path == p {
            std::fs::write(path, b"theirs").unwrap();
        }
    });
    let mut filled_during_rename = refusing();
    filled_during_rename.renaming = Box::new(|_, to| {
        std::fs::write(to, b"theirs").unwrap();
        Some(Err(io::Error::from(io::ErrorKind::Unsupported)))
    });
    for fs in [first, filled, filled_during_rename] {
        let e = write_new_custom(&fs, &p, b"new").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
        assert_eq!(std::fs::read(&p).ok(), Some(b"theirs".to_vec()));
        std::fs::remove_file(&p).unwrap();
        assert_no_temp(&d.0);
    }
}

#[cfg(unix)]
#[test]
fn a_dangling_link_takes_the_name_before_the_empty_file_is_created() {
    use std::os::unix::fs::symlink;
    let d = TempDir::new("new_unlinked_dangling_link");
    let (link, missing) = (d.0.join("link"), d.0.join("missing"));
    let mut fs = Hooked::new(Faulty { refuse_hard_links: true, ..Default::default() });
    fs.linking = Box::new(|to| symlink(&missing, to).unwrap());
    let e = create_at(&fs, &link, link.clone(), NewFilePermissions::Private, |f| f.write_all(b"new"), None).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
    assert_eq!(std::fs::read_link(&link).unwrap(), missing);
    assert!(!missing.exists());
    assert_no_temp(&d.0);
}

#[cfg(unix)]
#[test]
fn a_new_file_is_not_made_through_a_link_that_is_not_followed() {
    use std::os::unix::fs::symlink;
    let d = TempDir::new("new_no_follow");
    let (link, missing, new) = (d.0.join("link"), d.0.join("missing"), d.0.join("new"));
    let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    symlink(&missing, &link).unwrap();
    assert_eq!(private.write_new_no_follow(&link, b"new").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    std::fs::remove_file(&link).unwrap();
    // The link appears after the first look at the name.
    let late = |f: &mut File| symlink(&missing, &link).and_then(|()| f.write_all(b"new"));
    let e = create_at(&RealFs, &link, link.clone(), NewFilePermissions::Private, late, None).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
    assert!(link.is_symlink() && !missing.exists());
    private.write_new_no_follow(&new, b"new").unwrap();
    assert_eq!(std::fs::read(&new).unwrap(), b"new");
    assert_no_temp(&d.0);
}

/// A volume that never renames over a file reports the empty file as existing: the content is copied into it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_rename_refused_for_the_empty_file_itself_falls_back_to_the_copy() {
    let d = TempDir::new("new_no_replace");
    let p = d.0.join("doc.craft");
    let mut fs = Hooked::new(Faulty { refuse_hard_links: true, ..Default::default() });
    fs.renaming = Box::new(|_, _| Some(Err(io::Error::from(io::ErrorKind::AlreadyExists))));
    write_new_custom(&fs, &p, b"new").unwrap();
    assert_eq!(std::fs::read(&p).ok(), Some(b"new".to_vec()));
    assert_no_temp(&d.0);
}

/// The name can be lost before the copy, when a refused rename removes the empty file, which is then created again, or
/// during it: content copied into a file without the name is not reported as saved, and another file there stays.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_new_file_that_loses_its_name_is_created_again_or_reported() {
    let d = TempDir::new("new_lost_name");
    let (p, other) = (d.0.join("doc.craft"), d.0.join("other"));
    let refusing = || Hooked::new(Faulty { refuse_hard_links: true, refuse_renames: true, ..Default::default() });
    let mut before = refusing();
    before.renaming = Box::new(|_, to| {
        std::fs::remove_file(to).unwrap();
        Some(Err(io::Error::from(io::ErrorKind::Unsupported)))
    });
    write_new_custom(&before, &p, b"new").unwrap();
    assert_eq!(std::fs::read(&p).ok(), Some(b"new".to_vec()));
    std::fs::remove_file(&p).unwrap();

    for replaced in [false, true] {
        let mut during = refusing();
        // The flush of the stage comes before the file exists.
        during.syncing = Box::new(|_| {
            if std::fs::remove_file(&p).is_ok() && replaced {
                std::fs::write(&other, b"theirs").unwrap();
                std::fs::rename(&other, &p).unwrap();
            }
        });
        assert!(write_new_custom(&during, &p, b"new").is_err());
        assert_eq!(std::fs::read(&p).ok(), replaced.then(|| b"theirs".to_vec()));
        assert_no_temp(&d.0);
    }
}

/// The folder can be replaced while the rename is refused: the file is not created again in the replacement.
#[cfg(unix)]
#[test]
fn a_new_file_is_not_created_again_in_a_replacement_of_its_folder() {
    let d = TempDir::new("new_folder_replaced");
    let (dir, moved) = (d.0.join("docs"), d.0.join("moved"));
    std::fs::create_dir(&dir).unwrap();
    let mut fs = Hooked::new(Faulty { refuse_hard_links: true, ..Default::default() });
    fs.renaming = Box::new(|_, _| {
        std::fs::rename(&dir, &moved).unwrap();
        std::fs::create_dir(&dir).unwrap();
        None
    });
    let target = dir.join("doc.craft");
    assert!(create_with_options(&fs, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&|_: &Path| Ok(()))).is_err());
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "nothing is left in the replacement folder");
}

/// A server can mark the dot-named staging file hidden and keep the mark through the rename.
#[cfg(windows)]
#[test]
fn a_new_file_renamed_into_place_is_not_left_hidden() {
    use std::os::windows::fs::MetadataExt as _;
    let d = TempDir::new("new_hidden");
    let p = d.0.join("doc.craft");
    let mut fs = Hooked::new(Faulty { refuse_hard_links: true, ..Default::default() });
    fs.renaming = Box::new(|from, _| {
        assert!(std::process::Command::new("attrib").arg("+h").arg(from).status().unwrap().success());
        None
    });
    write_new_custom(&fs, &p, b"new").unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().file_attributes() & KEPT_ATTRIBUTES, 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_checked_save_that_passes_replaces_the_file() {
    let d = TempDir::new("checked_pass");
    let p = d.0.join("doc.craft");
    std::fs::write(&p, ORIGINAL).ok();
    let (cancel, calls) = (Cell::new(false), Cell::new(0));
    assert!(atomic_write_checked(&p, |f| f.write_all(b"new content"), cancel_check(&cancel, &calls)).is_ok());
    // Twice, or more where a held file makes the rename retry (Windows).
    assert!(calls.get() >= 2);
    assert_eq!(std::fs::read(&p).ok(), Some(b"new content".to_vec()));
    assert_no_temp(&d.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_new_file_canceled_while_it_is_written_is_not_created() {
    let d = TempDir::new("checked_new_cancel");
    let p = d.0.join("doc.craft");
    let (cancel, calls) = (Cell::new(false), Cell::new(0));
    let e = write_new_checked(
        &p,
        |f| {
            cancel.set(true);
            f.write_all(b"new content")
        },
        cancel_check(&cancel, &calls),
    );
    assert!(e.err().and_then(|e| e.into_inner()).is_some_and(|e| e.is::<Canceled>()), "the check's error is returned as it is");
    assert_eq!(calls.get(), 2);
    assert!(!p.exists());
    assert_no_temp(&d.0);
}

#[cfg(unix)]
#[test]
fn the_check_gets_the_target_with_folder_links_resolved() {
    let d = TempDir::new("checked_folder_link");
    let real = d.0.join("real");
    std::fs::create_dir(&real).ok();
    let linked = d.0.join("linked");
    std::os::unix::fs::symlink(&real, &linked).ok();
    let want = std::fs::canonicalize(&real).map(|r| r.join("doc.craft")).ok();
    let seen = std::cell::RefCell::new(Vec::new());
    let check = |target: &Path| {
        seen.borrow_mut().push(target.to_path_buf());
        Ok(())
    };
    assert!(atomic_write_checked(&linked.join("doc.craft"), |f| f.write_all(b"new"), check).is_ok());
    let split = seen.borrow().len();
    assert!(write_new_checked(&linked.join("new.craft"), |f| f.write_all(b"new"), check).is_ok());
    let want_new = want.as_ref().and_then(|w| w.parent()).map(|r| r.join("new.craft"));
    let seen = seen.into_inner();
    assert!(split >= 2 && seen.len() >= split + 2, "{seen:?}");
    assert!(seen[..split].iter().all(|s| Some(s) == want.as_ref()), "{seen:?}");
    assert!(seen[split..].iter().all(|s| Some(s) == want_new.as_ref()), "{seen:?}");
}

/// Points the folder link `link` at `to` while the stage is flushed, between the two checks.
#[cfg(unix)]
struct Repointing {
    link: PathBuf,
    to: PathBuf,
}

#[cfg(unix)]
impl AtomicFs for Repointing {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        RealFs.create_new(path, permissions)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        std::fs::remove_file(&self.link)?;
        std::os::unix::fs::symlink(&self.to, &self.link)?;
        RealFs.sync(file)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.rename(from, to)
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.hard_link(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        RealFs.remove(path)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        RealFs.sync_dir(dir)
    }
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        RealFs.set_permissions(file, perms)
    }
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        RealFs.set_group(file, gid)
    }
}

#[cfg(unix)]
#[test]
fn a_checked_write_writes_to_the_path_it_checked_when_a_folder_link_moves() {
    let d = TempDir::new("checked_link_moves");
    let (checked, other) = (d.0.join("checked"), d.0.join("other"));
    assert!(std::fs::create_dir(&checked).is_ok() && std::fs::create_dir(&other).is_ok());
    let link = d.0.join("linked");
    assert!(std::os::unix::fs::symlink(&checked, &link).is_ok());
    let want = std::fs::canonicalize(&checked).ok();
    let seen = std::cell::RefCell::new(Vec::new());
    let check = |target: &Path| {
        seen.borrow_mut().push(target.to_path_buf());
        Ok(())
    };
    let fs = Repointing { link: link.clone(), to: other.clone() };
    let replaced = replace_with_options(&fs, NO_RETRY, &link.join("doc.craft"), WriteOptions::default(), |f| f.write_all(b"new"), Some(&check));
    assert!(replaced.is_ok(), "{replaced:?}");
    assert!(std::os::unix::fs::symlink(&checked, d.0.join("linked2")).is_ok());
    let fs = Repointing { link: d.0.join("linked2"), to: other.clone() };
    let created =
        create_with_options(&fs, &d.0.join("linked2").join("new.craft"), NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check));
    assert!(created.is_ok(), "{created:?}");
    let seen = seen.into_inner();
    let allowed = want.map(|w| [w.join("doc.craft"), w.join("new.craft")]);
    assert!(seen.iter().all(|s| allowed.as_ref().is_some_and(|a| a.contains(s))), "{seen:?}");
    assert_eq!(std::fs::read(checked.join("doc.craft")).ok(), Some(b"new".to_vec()));
    assert_eq!(std::fs::read(checked.join("new.craft")).ok(), Some(b"new".to_vec()));
    assert!(std::fs::read_dir(&other).map(|mut e| e.next().is_none()).unwrap_or(false), "nothing goes to the folder the link moved to");
    assert_no_temp(&checked);
    assert_no_temp(&other);
}

/// Replaces the resolved folder while the stage is flushed. With `plant` set, puts a file named
/// like the stage in the replacement folder and removes by the path given; otherwise removal goes
/// to the moved folder.
#[cfg(unix)]
struct ReplacingFolder {
    dir: PathBuf,
    moved: PathBuf,
    plant: bool,
    created: std::cell::RefCell<Vec<PathBuf>>,
}

#[cfg(unix)]
impl AtomicFs for ReplacingFolder {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        self.created.borrow_mut().push(path.to_path_buf());
        RealFs.create_new(path, permissions)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        std::fs::rename(&self.dir, &self.moved)?;
        std::fs::create_dir(&self.dir)?;
        if self.plant {
            for path in self.created.borrow().iter() {
                std::fs::write(path, b"someone else's file")?;
            }
        }
        RealFs.sync(file)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.rename(from, to)
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFs.hard_link(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        if self.plant {
            return RealFs.remove(path);
        }
        let relative = path.strip_prefix(&self.dir).map_err(io::Error::other)?;
        RealFs.remove(&self.moved.join(relative))
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        RealFs.sync_dir(dir)
    }
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        RealFs.set_permissions(file, perms)
    }
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        RealFs.set_group(file, gid)
    }
}

#[cfg(unix)]
#[test]
fn a_checked_write_refuses_a_replacement_of_the_resolved_folder() {
    for create in [false, true] {
        let d = TempDir::new("checked_folder_replaced");
        let dir = d.0.join("checked");
        assert!(std::fs::create_dir(&dir).is_ok());
        let dir = std::fs::canonicalize(dir).unwrap();
        let target = dir.join("doc.craft");
        if !create {
            assert!(std::fs::write(&target, ORIGINAL).is_ok());
        }
        let fs = ReplacingFolder { dir: dir.clone(), moved: d.0.join("moved"), plant: false, created: Default::default() };
        let calls = Cell::new(0);
        let check = |_: &Path| {
            calls.set(calls.get() + 1);
            Ok(())
        };
        let result = if create {
            create_with_options(&fs, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check))
        } else {
            replace_with_options(&fs, NO_RETRY, &target, WriteOptions::default(), |f| f.write_all(b"new"), Some(&check))
        };
        assert!(result.as_ref().is_err_and(|e| e.to_string().contains("the folder moved")), "{create}: {result:?}");
        assert_eq!(calls.get(), 1);
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        if create {
            assert!(!fs.moved.join("doc.craft").exists());
        } else {
            assert_eq!(std::fs::read(fs.moved.join("doc.craft")).ok(), Some(ORIGINAL.to_vec()));
        }
        assert_no_temp(&dir);
        // The stage moved with its folder, where its path no longer reaches it, so it stays.
        let moved: Vec<_> = std::fs::read_dir(&fs.moved).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(moved.iter().filter(|p| fs.created.borrow().iter().any(|c| c.file_name() == p.file_name())).count(), 1, "{moved:?}");
        assert_eq!(moved.len(), if create { 1 } else { 2 }, "{moved:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_refused_checked_write_leaves_a_same_named_file_in_the_replacement_folder() {
    for create in [false, true] {
        let d = TempDir::new("checked_folder_planted");
        let dir = d.0.join("checked");
        assert!(std::fs::create_dir(&dir).is_ok());
        let dir = std::fs::canonicalize(dir).unwrap();
        let target = dir.join("doc.craft");
        if !create {
            assert!(std::fs::write(&target, ORIGINAL).is_ok());
        }
        let fs = ReplacingFolder { dir: dir.clone(), moved: d.0.join("moved"), plant: true, created: Default::default() };
        let check = |_: &Path| Ok(());
        let result = if create {
            create_with_options(&fs, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check))
        } else {
            replace_with_options(&fs, NO_RETRY, &target, WriteOptions::default(), |f| f.write_all(b"new"), Some(&check))
        };
        assert!(result.as_ref().is_err_and(|e| e.to_string().contains("the folder moved")), "{create}: {result:?}");
        let created = fs.created.borrow().clone();
        assert_eq!(created.len(), 1, "{created:?}");
        for planted in &created {
            assert_eq!(std::fs::read(planted).ok(), Some(b"someone else's file".to_vec()), "{create}: {planted:?}");
        }
    }
}

/// Fails the flush numbered `fail_at` (from 0) after replacing the resolved folder and putting a
/// file at every path created so far, in the replacement folder. With `no_links`, hard links and
/// renames are unsupported, so a new file is copied.
#[cfg(unix)]
struct FailingInReplacement {
    dir: PathBuf,
    moved: PathBuf,
    fail_at: usize,
    no_links: bool,
    syncs: Cell<usize>,
    created: std::cell::RefCell<Vec<PathBuf>>,
}

#[cfg(unix)]
impl AtomicFs for FailingInReplacement {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        self.created.borrow_mut().push(path.to_path_buf());
        RealFs.create_new(path, permissions)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        let n = self.syncs.get();
        self.syncs.set(n + 1);
        if n != self.fail_at {
            return RealFs.sync(file);
        }
        std::fs::rename(&self.dir, &self.moved)?;
        std::fs::create_dir(&self.dir)?;
        for path in self.created.borrow().iter() {
            std::fs::write(path, b"someone else's file")?;
        }
        Err(io::Error::other("flush failed"))
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.no_links { Err(io::Error::from(io::ErrorKind::Unsupported)) } else { RealFs.rename(from, to) }
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.no_links { Err(io::Error::from(io::ErrorKind::Unsupported)) } else { RealFs.hard_link(from, to) }
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        RealFs.remove(path)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        RealFs.sync_dir(dir)
    }
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        RealFs.set_permissions(file, perms)
    }
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        RealFs.set_group(file, gid)
    }
}

#[cfg(unix)]
#[test]
fn a_failed_checked_write_leaves_files_in_a_replacement_folder() {
    // (replace, fail at, no hard links or renames): a failed stage flush, and a failed flush of a copy.
    for (replace, fail_at, no_links) in [(true, 0, false), (false, 0, false), (false, 1, true)] {
        let d = TempDir::new("checked_failed_planted");
        let dir = d.0.join("checked");
        assert!(std::fs::create_dir(&dir).is_ok());
        let dir = std::fs::canonicalize(dir).unwrap();
        let target = dir.join("doc.craft");
        if replace {
            assert!(std::fs::write(&target, ORIGINAL).is_ok());
        }
        let fs =
            FailingInReplacement { dir: dir.clone(), moved: d.0.join("moved"), fail_at, no_links, syncs: Cell::new(0), created: Default::default() };
        let check = |_: &Path| Ok(());
        let result = if replace {
            replace_with_options(&fs, NO_RETRY, &target, WriteOptions::default(), |f| f.write_all(b"new"), Some(&check))
        } else {
            create_with_options(&fs, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check))
        };
        assert!(result.is_err(), "{fail_at}: {result:?}");
        let created = fs.created.borrow().clone();
        assert_eq!(created.len(), fail_at + 1, "{created:?}");
        for planted in &created {
            assert_eq!(std::fs::read(planted).ok(), Some(b"someone else's file".to_vec()), "{fail_at}: {planted:?}");
        }
    }
}

#[test]
fn a_windows_folder_name_that_windows_trims_is_refused() {
    let resolved = Path::new("tmp").join("a").join("doc.craft");
    for folder in ["a ", "a.", "a. "] {
        let given = Path::new("tmp").join(folder).join("doc.craft");
        let result = refuse_unsaveable(&resolved, &given, true);
        assert!(result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::InvalidInput), "{given:?}: {result:?}");
        assert!(refuse_unsaveable(&resolved, &given, false).is_ok());
    }
    let dotted = Path::new(".").join("..").join("a.b").join("doc.craft");
    assert!(refuse_unsaveable(&dotted, &dotted, true).is_ok());
    assert!(refuse_unsaveable(&resolved, &resolved, true).is_ok());
}

#[test]
fn a_windows_name_is_refused_in_the_given_path_as_well_as_the_resolved_one() {
    let resolved = Path::new("folder").join("real.craft");
    for given in ["doc.", "doc ", "doc.craft:stream", "NUL.craft"] {
        let given = Path::new("folder").join(given);
        let result = refuse_unsaveable(&resolved, &given, true);
        assert!(result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::InvalidInput), "{given:?}: {result:?}");
        let result = refuse_unsaveable(&given, &resolved, true);
        assert!(result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::InvalidInput), "{given:?}: {result:?}");
        assert!(refuse_unsaveable(&resolved, &given, false).is_ok());
    }
    assert!(refuse_unsaveable(&resolved, &resolved, true).is_ok());
}

#[cfg(windows)]
#[test]
fn a_checked_write_refuses_windows_device_names() {
    let d = TempDir::new("checked_device_names");
    let check = |_: &Path| Ok(());
    for name in ["NUL.txt", "con", "COM1.log", "LPT9", "nUl .txt", "CoM1  .log", "lpt9 .txt", "PRN", "AUX", "COM¹.txt", "LPT³"] {
        let path = d.0.join(name);
        let result = checked_target(Some(&check), d.0.clone(), path.clone(), &path);
        assert!(result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::InvalidInput), "{name}: {result:?}");
        let result = WriteOptions::default().write_new_no_follow(&path, b"new");
        assert!(result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::InvalidInput), "{name}: {result:?}");
    }
    for name in ["console.txt", "COM0.log", "COM10.log", "LPT0", "LPT10", "document.NUL"] {
        assert!(checked_target(Some(&check), d.0.clone(), d.0.join(name), &d.0.join(name)).is_ok(), "{name}");
    }
    assert_no_temp(&d.0);
}

#[cfg(unix)]
#[test]
fn a_checked_write_or_create_refuses_a_path_written_as_a_folder() {
    let d = TempDir::new("checked_folder_form");
    let existing = d.0.join("doc.craft");
    assert!(std::fs::write(&existing, ORIGINAL).is_ok());
    let allow = |_: &Path| Ok(());
    for spelled in ["doc.craft/", "doc.craft/.", "new.craft/", "new.craft/."] {
        let p = PathBuf::from(format!("{}/{spelled}", d.0.display()));
        let saved = atomic_write_checked(&p, |f| f.write_all(b"new"), allow);
        let created = write_new_checked(&p, |f| f.write_all(b"new"), allow);
        assert!(saved.is_err() && created.is_err(), "{spelled}: {saved:?} {created:?}");
    }
    assert_eq!(std::fs::read(&existing).ok(), Some(ORIGINAL.to_vec()));
    assert!(!d.0.join("new.craft").exists());
    assert_no_temp(&d.0);
}

#[test]
fn the_check_runs_for_a_bare_file_name_in_the_current_folder() {
    let seen = std::cell::RefCell::new(Vec::new());
    let check = |target: &Path| {
        seen.borrow_mut().push(target.to_path_buf());
        Ok(())
    };
    let d = TempDir::new("checked_bare_name");
    let Ok(before) = std::env::current_dir() else {
        panic!("no current folder");
    };
    assert!(std::env::set_current_dir(&d.0).is_ok());
    let want = std::fs::canonicalize(".").ok();
    let saved = atomic_write_checked(Path::new("doc.craft"), |f| f.write_all(b"new"), check);
    let split = seen.borrow().len();
    let created = write_new_checked(Path::new("new.craft"), |f| f.write_all(b"new"), check);
    let _ = std::env::set_current_dir(before);
    assert!(saved.is_ok(), "{saved:?}");
    assert!(created.is_ok(), "{created:?}");
    let want = want.map(|w| (w.join("doc.craft"), w.join("new.craft")));
    let seen = seen.into_inner();
    assert!(split >= 2 && seen.len() >= split + 2, "{seen:?}");
    assert!(seen[..split].iter().all(|s| want.as_ref().is_some_and(|w| *s == w.0)), "{seen:?}");
    assert!(seen[split..].iter().all(|s| want.as_ref().is_some_and(|w| *s == w.1)), "{seen:?}");
}

#[cfg(unix)]
#[test]
fn the_check_gets_a_file_name_that_is_not_utf8_unchanged() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let d = TempDir::new("checked_bytes_name");
    let name = OsStr::from_bytes(b"doc\xff.craft");
    let new_name = OsStr::from_bytes(b"new\xff.craft");
    let seen = std::cell::RefCell::new(Vec::new());
    let check = |target: &Path| {
        seen.borrow_mut().push(target.file_name().map(OsStr::to_os_string));
        Ok(())
    };
    let saved = atomic_write_checked(&d.0.join(name), |f| f.write_all(b"new"), check);
    let saved_calls = seen.borrow().len();
    let created = write_new_checked(&d.0.join(new_name), |f| f.write_all(b"new"), check);
    let seen = seen.into_inner();
    // APFS refuses file names that are not UTF-8, after the first check of each write.
    if cfg!(target_os = "macos") {
        assert!(saved_calls >= 1 && seen.len() > saved_calls, "{seen:?}");
        assert!(seen[..saved_calls].iter().all(|s| s.as_deref() == Some(name)), "{seen:?}");
        assert!(seen[saved_calls..].iter().all(|s| s.as_deref() == Some(new_name)), "{seen:?}");
        return;
    }
    assert!(saved.is_ok(), "{saved:?}");
    assert!(created.is_ok(), "{created:?}");
    let split = saved_calls;
    assert!(split >= 2 && seen.len() >= split + 2, "{seen:?}");
    assert!(seen[..split].iter().all(|s| s.as_deref() == Some(name)), "{seen:?}");
    assert!(seen[split..].iter().all(|s| s.as_deref() == Some(new_name)), "{seen:?}");
}

/// A folder `root/inside` and a folder `outside` beside `root`, by their real paths.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
fn checked_folders(tag: &str) -> (TempDir, PathBuf, PathBuf) {
    let d = TempDir::new(tag);
    let real = std::fs::canonicalize(&d.0).unwrap();
    let (root, outside) = (real.join("root"), real.join("outside"));
    std::fs::create_dir_all(root.join("inside")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    (d, root, outside)
}

/// Whether this system says where an open folder is now: macOS always, Linux and Android through
/// `/proc/self/fd`, which a chroot may lack.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
fn reports_open_folder_paths() -> bool {
    cfg!(target_vendor = "apple") || (cfg!(any(target_os = "linux", target_os = "android")) && Path::new("/proc/self/fd").is_dir())
}

/// A check that allows paths under `root` only.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
fn under(root: &Path) -> impl Fn(&Path) -> io::Result<()> + '_ {
    move |p: &Path| if p.starts_with(root) { Ok(()) } else { Err(io::Error::other(format!("{} is outside", p.display()))) }
}

/// A folder on the path that is a link to a folder outside when the write starts fails the check,
/// and nothing is written outside.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_refuses_a_folder_that_leads_outside() {
    let (_d, root, outside) = checked_folders("anchored_before");
    std::fs::remove_dir(root.join("inside")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("inside")).unwrap();
    let r = atomic_write_checked(&root.join("inside/doc.txt"), |f| f.write_all(b"new"), under(&root));
    assert!(r.as_ref().is_err_and(|e| e.to_string().contains("is outside")), "{r:?}");
    assert!(std::fs::read_dir(&outside).unwrap().next().is_none(), "nothing is left outside");
}

/// A folder that moves outside while the last check runs fails the save, and the file there keeps
/// its contents.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_fails_when_the_folder_moves_during_the_last_check() {
    let (_d, root, outside) = checked_folders("anchored_during");
    std::fs::write(root.join("inside/doc.txt"), b"old").unwrap();
    let calls = std::cell::Cell::new(0);
    let check = |p: &Path| {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            std::fs::rename(root.join("inside"), outside.join("inside"))?;
        }
        under(&root)(p)
    };
    let r = atomic_write_checked(&root.join("inside/doc.txt"), |f| f.write_all(b"new"), check);
    assert!(r.is_err(), "{r:?}");
    assert_eq!(std::fs::read(outside.join("inside/doc.txt")).unwrap(), b"old");
}

/// A failed checked write removes its temporary file only when that name still holds the file it
/// created: a file put at the temporary name while the content was written stays.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_failed_checked_write_keeps_a_file_put_at_its_temporary_name() {
    let (_d, root, _outside) = checked_folders("anchored_cleanup");
    let inside = root.join("inside");
    let staged = std::cell::RefCell::new(None);
    let r = atomic_write_checked(
        &inside.join("doc.txt"),
        |_| {
            let tmp = std::fs::read_dir(&inside).unwrap().map(|e| e.unwrap().path()).find(|p| !p.ends_with("doc.txt")).unwrap();
            std::fs::write(inside.join("planted"), b"other").unwrap();
            std::fs::rename(inside.join("planted"), &tmp).unwrap();
            *staged.borrow_mut() = Some(tmp);
            Err(io::Error::other("fill failed"))
        },
        under(&root),
    );
    assert!(r.as_ref().is_err_and(|e| e.to_string().contains("fill failed")), "{r:?}");
    let tmp = staged.into_inner().unwrap();
    assert_eq!(std::fs::read(&tmp).unwrap(), b"other", "the file at the temporary name is not removed");
}

/// A folder on the path replaced by a link to a folder outside after it is checked and opened
/// does not redirect the write: the file goes into the folder that was opened.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_stays_in_the_folder_it_opened() {
    let (_d, root, outside) = checked_folders("anchored_after");
    let r = atomic_write_checked(
        &root.join("inside/doc.txt"),
        |f| {
            std::fs::rename(root.join("inside"), root.join("moved"))?;
            std::os::unix::fs::symlink(&outside, root.join("inside"))?;
            f.write_all(b"new")
        },
        under(&root),
    );
    assert!(!outside.join("doc.txt").exists(), "the write followed the replaced folder");
    assert_no_temp(&outside);
    assert_no_temp(&root.join("moved"));
    if !reports_open_folder_paths() {
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("the folder moved")), "{r:?}");
        assert!(!root.join("moved/doc.txt").exists());
        return;
    }
    r.unwrap();
    assert_eq!(std::fs::read(root.join("moved/doc.txt")).unwrap(), b"new");
}

/// A folder moved out of the allowed root while the file is written receives nothing: the move is
/// caught before the rename, the error names the file where the write started, and the temporary
/// file is removed.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_refuses_a_folder_moved_outside_while_it_fills() {
    let (_d, root, outside) = checked_folders("anchored_moved_out");
    let r = atomic_write_checked(
        &root.join("inside/doc.txt"),
        |f| {
            f.write_all(b"new")?;
            std::fs::rename(root.join("inside"), outside.join("inside"))
        },
        under(&root),
    );
    let message = r.unwrap_err().to_string();
    assert!(message.contains(&root.join("inside/doc.txt").display().to_string()), "{message}");
    assert!(message.contains("the folder moved"), "{message}");
    assert!(!message.contains(&outside.display().to_string()), "{message}");
    assert!(std::fs::read_dir(outside.join("inside")).unwrap().next().is_none(), "nothing is left outside");
}

/// A link put at the file's name after the check is replaced by the file, not followed.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_replaces_a_link_put_at_its_name() {
    let (_d, root, outside) = checked_folders("anchored_link");
    std::fs::write(outside.join("other.txt"), b"keep").unwrap();
    let path = root.join("inside/doc.txt");
    let check = under(&root);
    let planted = Cell::new(false);
    atomic_write_checked(
        &path,
        |f| f.write_all(b"new"),
        |p| {
            check(p)?;
            if !planted.replace(true) {
                std::os::unix::fs::symlink(outside.join("other.txt"), &path)?;
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(std::fs::read(outside.join("other.txt")).unwrap(), b"keep");
    assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
}

/// Permissions taken away from the file while the new content is written stay taken away.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_keeps_permissions_changed_while_it_fills() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, root, _) = checked_folders("anchored_mode");
    let path = root.join("inside/doc.txt");
    std::fs::write(&path, b"old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let fill = |f: &mut File| {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        f.write_all(b"new")
    };
    atomic_write_checked(&path, fill, under(&root)).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
}

/// A new file written with the private policy is owner-only before its first byte; one without it is made as any new file.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_makes_a_new_file_with_the_permissions_asked_for() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, root, _) = checked_folders("anchored_new_mode");
    let mode = |m: std::fs::Metadata| m.permissions().mode() & 0o777;
    let ordinary = root.join("ordinary.txt");
    std::fs::write(&ordinary, b"any").unwrap();
    let ordinary = mode(std::fs::metadata(&ordinary).unwrap());
    let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    for (name, options, expected) in [("private.txt", private, 0o600), ("default.txt", WriteOptions::default(), ordinary)] {
        let path = root.join(name);
        let fill = |f: &mut File| {
            assert_eq!(mode(f.metadata()?), expected, "{name} before its first byte");
            f.write_all(b"new")
        };
        options.atomic_write_checked(&path, fill, under(&root)).unwrap();
        assert_eq!(mode(std::fs::metadata(&path).unwrap()), expected, "{name}");
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }
}

/// A private replacement of a file that others can read is owner-only from its first byte on, except for a mode that the
/// callback selects. Its content is never copied into the file that is there.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_private_replacement_does_not_take_the_old_files_mode() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, root, _) = checked_folders("private_replacement");
    let path = root.join("copy.bin");
    let mode = |m: std::fs::Metadata| m.permissions().mode() & 0o777;
    let shared = || {
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    };
    let fill = |f: &mut File| {
        assert_eq!(mode(f.metadata()?), 0o600, "before its first byte");
        f.write_all(b"new")
    };
    let private = WriteOptions::default().with_private_replacement(true);
    for checked in [false, true] {
        shared();
        if checked { private.atomic_write_checked(&path, fill, under(&root)) } else { private.atomic_write_with(&path, fill) }.unwrap();
        assert_eq!(mode(std::fs::metadata(&path).unwrap()), 0o600, "checked: {checked}");
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }

    let selected = |f: &mut File| f.set_permissions(std::fs::Permissions::from_mode(0o640));
    for checked in [false, true] {
        shared();
        if checked { private.atomic_write_checked(&path, selected, under(&root)) } else { private.atomic_write_with(&path, selected) }.unwrap();
        assert_eq!(mode(std::fs::metadata(&path).unwrap()), 0o640, "checked: {checked}");
    }

    for refusing in [Faulty { refuse_renames: true, ..Default::default() }, Faulty { refuse_stage_in: Some(root.clone()), ..Default::default() }] {
        shared();
        assert!(private.with_copy_when_refused(true).atomic_write_custom(&refusing, NO_RETRY, &path, b"new").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_no_temp(&root);
    }
}

#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_keeps_the_mode_of_a_file_created_during_the_callback() {
    use std::os::unix::fs::PermissionsExt as _;
    let (_d, root, _) = checked_folders("private_replacement_new_target");
    let path = root.join("copy.bin");
    let fill = |f: &mut File| {
        f.set_permissions(std::fs::Permissions::from_mode(0o644))?;
        std::fs::write(&path, b"other writer")?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        f.write_all(b"new")
    };
    WriteOptions::default()
        .with_private_replacement(true)
        .with_new_file_permissions(NewFilePermissions::PlatformDefault)
        .atomic_write_checked(&path, fill, under(&root))
        .unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}

/// A path written as a folder is refused, and no file is made under the name before the slash.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_refuses_a_path_written_as_a_folder() {
    let (_d, root, _) = checked_folders("anchored_slash");
    for spelled in ["inside/draft.txt/", "inside/draft.txt/."] {
        let r = atomic_write_checked(&root.join(spelled), |f| f.write_all(b"new"), under(&root));
        assert_eq!(r.map_err(|e| e.kind()), Err(io::ErrorKind::InvalidInput), "{spelled}");
        let link = root.join("inside/link.txt");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(spelled.trim_start_matches("inside/"), &link).unwrap();
        let r = atomic_write_checked(&link, |f| f.write_all(b"new"), under(&root));
        assert_eq!(r.map_err(|e| e.kind()), Err(io::ErrorKind::InvalidInput), "a link to {spelled}");
    }
    assert!(!root.join("inside/draft.txt").exists());
    atomic_write_checked(&root.join("inside/draft.txt"), |f| f.write_all(b"new"), under(&root)).unwrap();
    assert_eq!(std::fs::read(root.join("inside/draft.txt")).unwrap(), b"new");
}

/// On a volume that ignores letter case, a write to `report.txt` where `Report.txt` is stored is
/// checked as `Report.txt`, the name a grant for the file has. (Skipped where the volume keeps
/// letter case apart.)
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_checks_the_stored_name_of_the_file() {
    let (_d, root, _) = checked_folders("anchored_case");
    let stored = root.join("inside/Report.txt");
    std::fs::write(&stored, b"old").unwrap();
    if !root.join("inside/report.txt").exists() {
        eprintln!("SKIPPED: this volume keeps letter case apart");
        return;
    }
    let exact = |p: &Path| if p == stored { Ok(()) } else { Err(io::Error::other(format!("{} is not granted", p.display()))) };
    atomic_write_checked(&root.join("inside/report.txt"), |f| f.write_all(b"new"), exact).unwrap();
    assert_eq!(std::fs::read(&stored).unwrap(), b"new");
    let names: Vec<_> = std::fs::read_dir(root.join("inside")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, vec![std::ffi::OsString::from("Report.txt")]);
}

/// A second hard link to the file whose name differs only in letter case is a different entry: the
/// write checks and replaces the requested name, and the other link keeps the old content.
/// (Skipped where the volume ignores letter case.)
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_replaces_the_requested_hard_link() {
    let (_d, root, _) = checked_folders("anchored_hard_link");
    let stored = root.join("inside/Report.txt");
    let requested = root.join("inside/report.txt");
    std::fs::write(&stored, b"old").unwrap();
    if requested.exists() {
        eprintln!("SKIPPED: this volume ignores letter case");
        return;
    }
    std::fs::hard_link(&stored, &requested).unwrap();
    let exact = |p: &Path| if p == requested { Ok(()) } else { Err(io::Error::other("the other hard link is not granted")) };
    atomic_write_checked(&requested, |f| f.write_all(b"new"), exact).unwrap();
    assert_eq!(std::fs::read(&stored).unwrap(), b"old");
    assert_eq!(std::fs::read(&requested).unwrap(), b"new");
    assert_no_temp(&root.join("inside"));
}

/// On a volume that ignores letter case, a file renamed in letter case while the new content is
/// written is checked and replaced under its new spelling. (Skipped where the volume keeps letter
/// case apart.)
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
#[test]
fn a_checked_write_follows_a_rename_in_letter_case_while_it_fills() {
    let (_d, root, _) = checked_folders("anchored_recase");
    let first = root.join("inside/Report.txt");
    let renamed = root.join("inside/REPORT.txt");
    std::fs::write(&first, b"old").unwrap();
    if !renamed.exists() {
        eprintln!("SKIPPED: this volume keeps letter case apart");
        return;
    }
    let seen = std::cell::RefCell::new(Vec::new());
    let check = |p: &Path| {
        seen.borrow_mut().push(p.to_path_buf());
        Ok(())
    };
    atomic_write_checked(
        &root.join("inside/report.txt"),
        |f| {
            // Through another name: a rename in letter case alone may keep the old spelling.
            let between = root.join("inside/between.txt");
            std::fs::rename(&first, &between)?;
            std::fs::rename(&between, &renamed)?;
            f.write_all(b"new")
        },
        check,
    )
    .unwrap();
    assert_eq!(seen.borrow().last(), Some(&renamed), "{:?}", seen.borrow());
    let names: Vec<_> = std::fs::read_dir(root.join("inside")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, vec![std::ffi::OsString::from("REPORT.txt")]);
    assert_eq!(std::fs::read(&renamed).unwrap(), b"new");
}

/// A socket at the file's name is replaced by the file; its attributes are not read.
#[cfg(target_os = "macos")]
#[test]
fn a_checked_write_replaces_a_socket_at_its_name() {
    // A socket path holds at most 104 bytes, which the usual temporary folder leaves no room for.
    let root = std::fs::canonicalize("/tmp").unwrap().join(format!("ca-sock-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("s");
    let _ = std::fs::remove_file(&path);
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let r = atomic_write_checked(&path, |f| f.write_all(b"new"), under(&root));
    drop(listener);
    let kept = (std::fs::symlink_metadata(&path).map(|m| m.is_file()).ok(), std::fs::read(&path).ok());
    let _ = std::fs::remove_dir_all(&root);
    r.unwrap();
    assert_eq!(kept, (Some(true), Some(b"new".to_vec())));
}

/// The extended attributes and creation date come from the file in the folder that was opened,
/// not from a file now at the folder's old path.
#[cfg(target_os = "macos")]
#[test]
fn a_checked_write_keeps_attributes_in_the_open_folder_after_a_move() {
    use std::os::macos::fs::FileTimesExt;

    use rustix::fs::{XattrFlags, setxattr};

    let (_d, root, outside) = checked_folders("anchored_attributes");
    let target = root.join("inside/doc.txt");
    let moved = root.join("moved/doc.txt");
    let decoy = outside.join("doc.txt");
    std::fs::write(&target, b"old").unwrap();
    std::fs::write(&decoy, b"decoy").unwrap();
    let attribute = "com.craft.test.anchored";
    setxattr(&decoy, attribute, b"outside", XattrFlags::empty()).unwrap();
    let then = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_577_934_245);
    let file = OpenOptions::new().write(true).open(&target).unwrap();
    file.set_times(std::fs::FileTimes::new().set_created(then)).unwrap();
    let created = file.metadata().unwrap().created().unwrap();
    drop(file);
    atomic_write_checked(
        &target,
        |f| {
            std::fs::rename(root.join("inside"), root.join("moved"))?;
            std::os::unix::fs::symlink(&outside, root.join("inside"))?;
            setxattr(&moved, attribute, b"inside", XattrFlags::empty())?;
            f.write_all(b"new")
        },
        under(&root),
    )
    .unwrap();
    assert_eq!(std::fs::read(&moved).unwrap(), b"new");
    assert_eq!(xattr(&moved, attribute), Some(b"inside".to_vec()));
    assert_eq!(std::fs::metadata(&moved).unwrap().created().unwrap(), created);
    assert_eq!(std::fs::read(&decoy).unwrap(), b"decoy");
    assert_eq!(xattr(&decoy, attribute), Some(b"outside".to_vec()));
    assert_no_temp(&root.join("moved"));
    assert_no_temp(&outside);
}

/// A file its owner may write but not read is handled the same way by both writes.
#[cfg(target_os = "macos")]
#[test]
fn checked_and_ordinary_writes_handle_write_only_attributes_the_same_way() {
    use std::os::unix::fs::PermissionsExt;

    use rustix::fs::{XattrFlags, setxattr};

    let d = TempDir::new("anchored_unreadable");
    let ordinary = d.0.join("ordinary.txt");
    let checked = d.0.join("checked.txt");
    let attribute = "com.craft.test.unreadable";
    for has_attribute in [false, true] {
        for path in [&ordinary, &checked] {
            std::fs::write(path, b"old").unwrap();
            if has_attribute {
                setxattr(path, attribute, b"kept", XattrFlags::empty()).unwrap();
            }
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o200)).unwrap();
        }
        let ordinary_result = atomic_write(&ordinary, b"new");
        let checked_result = atomic_write_checked(&checked, |f| f.write_all(b"new"), |_| Ok(()));
        assert_eq!(ordinary_result.as_ref().err().map(io::Error::kind), checked_result.as_ref().err().map(io::Error::kind));
        for path in [&ordinary, &checked] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(std::fs::read(&checked).unwrap(), std::fs::read(&ordinary).unwrap());
        assert_eq!(xattr(&checked, attribute), xattr(&ordinary, attribute));
        assert_no_temp(&d.0);
    }
}

/// A checked folder that can no longer be searched while the file is written reports
/// `PermissionDenied`, which `read_only_location` reads, not "the folder moved".
#[cfg(unix)]
#[test]
fn a_checked_folder_that_cannot_be_searched_keeps_the_error_kind() {
    use std::os::unix::fs::PermissionsExt;
    for create in [false, true] {
        let d = TempDir::new("checked_folder_unsearchable");
        let outer = d.0.join("outer");
        let dir = outer.join("checked");
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let target = std::fs::canonicalize(&dir).unwrap().join("doc.craft");
        let lock = || std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o000));
        let check = |_: &Path| Ok(());
        let fill = |f: &mut File| {
            f.write_all(b"new")?;
            lock()
        };
        let result = if create {
            create_with_options(&RealFs, &target, NewFilePermissions::default(), fill, Some(&check))
        } else {
            replace_with_options(&RealFs, NO_RETRY, &target, WriteOptions::default(), fill, Some(&check))
        };
        // A process that can still search the folder (root) has nothing to report.
        let searchable = std::fs::canonicalize(&dir).is_ok();
        std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o755)).unwrap();
        if searchable {
            eprintln!("SKIPPED: root can search a folder whatever its mode is");
            continue;
        }
        let error = result.err();
        assert_eq!(error.as_ref().map(io::Error::kind), Some(io::ErrorKind::PermissionDenied), "{create}: {error:?}");
        assert!(!target.exists());
    }
}

/// Moves `dir` to `moved` right after the file is put in place, before the folder flush.
#[cfg(unix)]
struct MovingAfterPlacement {
    dir: PathBuf,
    moved: PathBuf,
}

#[cfg(unix)]
impl MovingAfterPlacement {
    fn placed(&self, result: io::Result<()>) -> io::Result<()> {
        result?;
        std::fs::rename(&self.dir, &self.moved)
    }
}

#[cfg(unix)]
impl AtomicFs for MovingAfterPlacement {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        RealFs.create_new(path, permissions)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        RealFs.sync(file)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.placed(RealFs.rename(from, to))
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.placed(RealFs.hard_link(from, to))
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        RealFs.remove(path)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        RealFs.sync_dir(dir)
    }
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        RealFs.set_permissions(file, perms)
    }
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        RealFs.set_group(file, gid)
    }
}

/// A checked write whose folder moves after the file is put in place flushes the folder that
/// received the file, through the handle it opened, instead of failing on the folder's old path.
#[cfg(unix)]
#[test]
fn a_checked_write_flushes_the_folder_that_received_the_file() {
    for create in [false, true] {
        let d = TempDir::new("checked_folder_flushed");
        let dir = d.0.join("checked");
        assert!(std::fs::create_dir(&dir).is_ok());
        let dir = std::fs::canonicalize(dir).unwrap();
        let target = dir.join("doc.craft");
        if !create {
            assert!(std::fs::write(&target, ORIGINAL).is_ok());
        }
        let fs = MovingAfterPlacement { dir: dir.clone(), moved: d.0.join("moved") };
        let check = |_: &Path| Ok(());
        let result = if create {
            create_with_options(&fs, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check))
        } else {
            replace_with_options(&fs, NO_RETRY, &target, WriteOptions::default(), |f| f.write_all(b"new"), Some(&check))
        };
        assert!(result.is_ok(), "{create}: {result:?}");
        assert_eq!(std::fs::read(fs.moved.join("doc.craft")).ok(), Some(b"new".to_vec()));
    }
}

/// On Windows a checked write holds its folder, so the folder cannot be renamed while the file is
/// written and the write still reaches it.
#[cfg(windows)]
#[test]
fn a_checked_write_keeps_its_folder_in_place_on_windows() {
    for create in [false, true] {
        let d = TempDir::new("checked_folder_held");
        let dir = d.0.join("checked");
        assert!(std::fs::create_dir(&dir).is_ok());
        let target = std::fs::canonicalize(&dir).unwrap().join("doc.craft");
        if !create {
            assert!(std::fs::write(&target, ORIGINAL).is_ok());
        }
        let moved = Cell::new(None);
        let calls = Cell::new(0);
        let check = |_: &Path| {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                moved.set(Some(std::fs::rename(&dir, d.0.join("moved")).is_ok()));
            }
            Ok(())
        };
        let result = if create {
            create_with_options(&RealFs, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check))
        } else {
            replace_with_options(&RealFs, NO_RETRY, &target, WriteOptions::default(), |f| f.write_all(b"new"), Some(&check))
        };
        assert_eq!(moved.get(), Some(false), "{create}: the folder was renamed");
        assert!(result.is_ok(), "{create}: {result:?}");
        assert_eq!(std::fs::read(&target).ok(), Some(b"new".to_vec()));
        assert_no_temp(&dir);
    }
}

/// While one locked write of a file is between its last check and its rename, a second locked
/// write of that file does not check until the first has renamed, so every check it makes sees
/// the first writer's bytes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_locked_write_checks_only_after_another_writer_of_the_file_renamed() {
    use std::sync::mpsc;
    use std::time::Duration;
    let d = TempDir::new("locked_write");
    let locks = d.0.join("locks");
    let path = d.0.join("doc.craft");
    std::fs::write(&path, ORIGINAL).unwrap();
    assert!(WriteLock::hold(&locks, &path).is_ok(), "the test needs file locks");

    let (in_check, first_checking) = mpsc::channel();
    let first = {
        let (locks, path) = (locks.clone(), path.clone());
        std::thread::spawn(move || {
            let calls = Cell::new(0);
            atomic_write_checked_locked(
                &locks,
                &path,
                |f| f.write_all(b"first"),
                |_| {
                    calls.set(calls.get() + 1);
                    if calls.get() == 2 {
                        let _ = in_check.send(());
                        // Long enough for an unlocked second writer to check, stage and rename meanwhile.
                        std::thread::sleep(Duration::from_millis(300));
                    }
                    Ok(())
                },
            )
        })
    };
    first_checking.recv_timeout(Duration::from_secs(10)).unwrap();
    let second = std::thread::spawn(move || {
        let seen = std::cell::RefCell::new(Vec::new());
        let written = atomic_write_checked_locked(
            &locks,
            &path,
            |f| f.write_all(b"second"),
            |_| {
                seen.borrow_mut().push(std::fs::read(&path).ok());
                Ok(())
            },
        );
        (written, seen.into_inner(), std::fs::read(&path).ok())
    });
    first.join().unwrap().unwrap();
    let (written, seen, last) = second.join().unwrap();
    written.unwrap();
    assert!(
        !seen.is_empty() && seen.iter().all(|s| s.as_deref() == Some(&b"first"[..])),
        "the second writer checked before the first one's rename: {:?}",
        seen.iter().map(|s| s.as_deref().map(String::from_utf8_lossy)).collect::<Vec<_>>()
    );
    assert_eq!(last.as_deref(), Some(&b"second"[..]));
}

/// A link to a file not created yet and that file's own path take the same lock, as both writes
/// replace the same file.
#[cfg(unix)]
#[test]
fn a_dangling_link_and_the_file_it_names_share_a_lock() {
    let d = TempDir::new("lock_dangling_link");
    let locks = d.0.join("locks");
    let doc = d.0.join("doc.craft");
    let alias = d.0.join("alias.craft");
    std::os::unix::fs::symlink("doc.craft", &alias).unwrap();
    drop(WriteLock::hold(&locks, &alias).unwrap());
    drop(WriteLock::hold(&locks, &doc).unwrap());
    assert_eq!(std::fs::read_dir(&locks).unwrap().count(), 1, "the link and its file took different locks");
}

/// Puts a symbolic link to `target` at `link`; `false` where Windows does not let this user create one.
#[cfg(any(unix, windows))]
fn link_to(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    if let Err(e) = std::os::windows::fs::symlink_file(target, link) {
        eprintln!("skipped: creating a symbolic link needs Developer Mode or administrator rights ({e})");
        return false;
    }
    true
}

/// A lock file is opened under its own name only: a link there is refused, and the file it names is neither opened
/// nor created.
#[cfg(any(unix, windows))]
#[test]
fn a_link_in_place_of_a_lock_file_is_refused() {
    let d = TempDir::new("lock_file_link");
    let (other, missing) = (d.0.join("other.txt"), d.0.join("missing.txt"));
    std::fs::write(&other, ORIGINAL).unwrap();
    for (name, target) in [("a.lock", &other), ("b.lock", &missing)] {
        let lock = d.0.join(name);
        if !link_to(target, &lock) {
            return;
        }
        assert_eq!(open_lock_file(&lock).unwrap_err().kind(), io::ErrorKind::InvalidInput, "{name}");
        assert!(std::fs::symlink_metadata(&lock).unwrap().file_type().is_symlink(), "{name} stays a link");
    }
    assert_eq!(std::fs::read(&other).unwrap(), ORIGINAL);
    assert!(!missing.exists(), "the open must not create the file a link names");
}

/// Every Unix system opens a lock file without waiting, so a named pipe put at the name just before the open does not
/// hold it up.
#[cfg(unix)]
#[test]
fn a_lock_file_is_opened_without_waiting() {
    use rustix::fs::{OFlags, fcntl_getfl};
    let d = TempDir::new("lock_file_pipe");
    let (lock, pipe) = (d.0.join("a.lock"), d.0.join("b.lock"));
    let made = open_lock_file(&lock).unwrap();
    assert!(fcntl_getfl(&made).unwrap().contains(OFlags::NONBLOCK));
    let found = open_existing_lock_file(OpenOptions::new().write(true), &lock).unwrap();
    assert!(fcntl_getfl(&found).unwrap().contains(OFlags::NONBLOCK));

    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    // The opens run in a thread, so that one that waits fails the test instead of holding up the run.
    let (sender, opened) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let kinds = [
            open_lock_file(&pipe),
            open_existing_lock_file(OpenOptions::new().write(true), &pipe),
            open_existing_lock_file(OpenOptions::new().read(true), &pipe),
        ]
        .map(|opened| opened.map(drop).map_err(|e| e.kind()));
        let _ = sender.send(kinds);
    });
    let kinds = opened.recv_timeout(std::time::Duration::from_secs(60)).expect("an open waited for the named pipe");
    assert_eq!(kinds, [Err(io::ErrorKind::InvalidInput); 3]);
}

/// The open that only looks at a lock file neither creates nor changes one, and refuses a folder.
#[cfg(any(unix, windows))]
#[test]
fn an_existing_lock_file_is_opened_as_it_is() {
    let d = TempDir::new("lock_file_existing");
    let (lock, link) = (d.0.join("a.lock"), d.0.join("b.lock"));
    let kind = |path: &Path| open_existing_lock_file(OpenOptions::new().write(true), path).unwrap_err().kind();
    assert_eq!(kind(&lock), io::ErrorKind::NotFound);
    assert!(!lock.exists(), "the open must not create the file");
    assert_eq!(kind(&d.0), io::ErrorKind::InvalidInput);
    std::fs::write(&lock, ORIGINAL).unwrap();
    let holder = open_lock_file(&lock).unwrap();
    holder.lock().unwrap();
    let is_held = |path: &Path| {
        let file = open_existing_lock_file(OpenOptions::new().write(true), path).unwrap();
        matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
    };
    assert!(is_held(&lock));
    if link_to(&lock, &link) {
        assert!(is_held(&link), "a lock can be held through a link");
    }
    drop(holder);
    assert_eq!(std::fs::read(&lock).unwrap(), ORIGINAL);
}

/// Opening a lock file that is there keeps its content, and a second name of it is seen.
#[cfg(any(unix, windows))]
#[test]
fn a_lock_file_keeps_its_content_and_shows_its_other_names() {
    let d = TempDir::new("lock_file_names");
    let lock = d.0.join("a.lock");
    assert!(is_only_name(&lock, &open_lock_file(&lock).unwrap()));
    std::fs::write(&lock, ORIGINAL).unwrap();
    let other = d.0.join("other.txt");
    std::fs::hard_link(&lock, &other).unwrap();
    let file = open_lock_file(&lock).unwrap();
    assert!(!is_only_name(&lock, &file));
    assert_eq!(std::fs::read(&lock).unwrap(), ORIGINAL);
    // The open file's one name is now the other one.
    #[cfg(unix)]
    {
        std::fs::remove_file(&lock).unwrap();
        assert!(!is_only_name(&lock, &file));
        assert!(is_only_name(&other, &file));
    }
}

/// A lock file that was replaced under its name is told from the one that is open.
#[cfg(any(unix, windows))]
#[test]
fn a_replaced_lock_file_is_not_the_open_one() {
    let d = TempDir::new("lock_file_replaced");
    let (lock, other, link) = (d.0.join("a.lock"), d.0.join("other.lock"), d.0.join("link.lock"));
    let file = open_lock_file(&lock).unwrap();
    assert!(is_named_by(&lock, &file));
    if link_to(&lock, &link) {
        assert!(is_named_by(&link, &file), "a link leads to the file");
    }
    std::fs::rename(&lock, &other).unwrap();
    assert!(!is_named_by(&lock, &file), "nothing is at the name");
    let replaced = open_lock_file(&lock).unwrap();
    assert!(!is_named_by(&lock, &file), "another file is at the name");
    assert!(is_named_by(&lock, &replaced));
    assert!(is_named_by(&other, &file));
}
