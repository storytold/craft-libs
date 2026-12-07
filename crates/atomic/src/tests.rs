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
    fail_sync: bool,
    locked_renames: Cell<u32>,
    renames: Cell<u32>,
    permission_error: Option<io::ErrorKind>,
    /// Simulate a volume without hard links.
    no_hard_links: bool,
    /// Fail the folder flush after the file is in place with this kind.
    sync_dir_error: Option<io::ErrorKind>,
    /// Simulate a network filesystem exposing the same fixed mode on every new file.
    #[cfg(unix)]
    fixed_mode: Option<u32>,
    /// Simulate a filesystem that refuses the stage's group change.
    #[cfg(unix)]
    fail_set_group: bool,
}

impl AtomicFs for Faulty {
    /// Create a real stage, optionally exposing a simulated fixed network mode.
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        self.events.borrow_mut().push("create_new");
        let file = RealFs.create_new(path, permissions)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = self.fixed_mode {
                file.set_permissions(std::fs::Permissions::from_mode(mode))?;
            }
        }
        Ok(file)
    }
    fn sync(&self, file: &File) -> io::Result<()> {
        self.events.borrow_mut().push("sync_file");
        if self.fail_sync {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "injected: no space left on device"));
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
        RealFs.rename(from, to)
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.events.borrow_mut().push("hard_link");
        if self.no_hard_links {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "injected: no hard links"));
        }
        RealFs.hard_link(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        self.events.borrow_mut().push("remove");
        RealFs.remove(path)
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
        // Running as root: the folder stays readable, so there is nothing to check.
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
        // Running as root: the folder stays readable, so there is nothing to check.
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

/// A value read must fill the size first queried and keep it in a second query: a growing
/// resource fork returns the prefix that fits instead of an error. Complete values, empty and
/// binary, are kept as read.
#[cfg(target_os = "macos")]
#[test]
fn an_attribute_read_must_fill_its_size_and_keep_it() {
    for bytes in [&b""[..], &b"\0\xffB"[..]] {
        let value = read_xattr_value(
            bytes.len(),
            |buffer| {
                buffer[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            },
            || Ok(bytes.len()),
        )
        .unwrap();
        assert_eq!(value, bytes);
    }
    // A short read, a size that grew after the read, a prefix of a grown value.
    for (before, read_len, after) in [(3, 2, 3), (3, 3, 4), (0, 1, 1), (3, 2, 2)] {
        let e = read_xattr_value(before, |_| Ok(read_len), || Ok(after)).unwrap_err();
        assert!(e.to_string().contains("changed size"), "{before} {read_len} {after}: {e}");
    }
    let e = read_xattr_value(3, |_| Ok(3), || Err(io::Error::new(io::ErrorKind::PermissionDenied, "recheck refused"))).unwrap_err();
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
    let e = replace_with_options(
        &fs,
        RenameRetry { attempts: 3, first_delay_ms: 0 },
        &p,
        NewFilePermissions::default(),
        |f| f.write_all(b"new"),
        Some(&check),
    );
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
    let e = replace_with_options(
        &fs,
        RenameRetry { attempts: 3, first_delay_ms: 0 },
        &p,
        NewFilePermissions::default(),
        |f| f.write_all(b"new"),
        Some(&check),
    );
    assert_eq!(e.map_err(|e| e.to_string()), Err("no longer allowed".to_string()));
    assert_eq!(calls.get(), 2);
    assert_eq!(fs.renames.get(), 0);
    assert_eq!(std::fs::read(&p).ok(), Some(ORIGINAL.to_vec()));
    assert_no_temp(&d.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_new_file_canceled_before_its_copy_is_not_created() {
    let d = TempDir::new("checked_new_copy");
    let p = d.0.join("doc.craft");
    let fs = Faulty { no_hard_links: true, ..Default::default() };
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
fn a_checked_new_file_is_copied_where_hard_links_fail() {
    let d = TempDir::new("checked_new_copied");
    let p = d.0.join("doc.craft");
    let fs = Faulty { no_hard_links: true, ..Default::default() };
    let (cancel, calls) = (Cell::new(false), Cell::new(0));
    assert!(create_with_options(&fs, &p, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&cancel_check(&cancel, &calls))).is_ok());
    assert_eq!(calls.get(), 3);
    assert_eq!(std::fs::read(&p).ok(), Some(b"new".to_vec()));
    assert_no_temp(&d.0);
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
    let replaced = replace_with_options(&fs, NO_RETRY, &link.join("doc.craft"), NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check));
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
            replace_with_options(&fs, NO_RETRY, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check))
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
            replace_with_options(&fs, NO_RETRY, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check))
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
/// file at every path created so far, in the replacement folder. With `no_links`, hard links are
/// unsupported, so a new file is copied.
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
        RealFs.rename(from, to)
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
    // (replace, fail at, no hard links): a failed stage flush, and a failed flush of a copy.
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
            replace_with_options(&fs, NO_RETRY, &target, NewFilePermissions::default(), |f| f.write_all(b"new"), Some(&check))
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
        let result = checked_target(Some(&check), d.0.clone(), d.0.join(name), &d.0.join(name));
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
