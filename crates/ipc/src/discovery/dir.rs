//! Per-user runtime directory. Hand-rolled environment lookups. No `dirs` crate.

use std::path::{Path, PathBuf};

use crate::error::LinkError;

/// The directory that holds instance records, locks, and socket files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeDir {
    path: PathBuf,
}

impl RuntimeDir {
    /// Resolve the directory for this process and create it when it is missing.
    pub fn resolve() -> Result<Self, LinkError> {
        Self::from_resolved_path(runtime_path()?)
    }

    fn from_resolved_path(path: PathBuf) -> Result<Self, LinkError> {
        // LOCALAPPDATA exists on a fresh Windows install, but its Craft namespace does not.
        // Create and validate that single namespace first; do not recursively follow arbitrary
        // missing ancestors. RuntimeDir::at keeps its existing caller-provided-path contract.
        #[cfg(windows)]
        if let Some(parent) = path.parent() {
            ensure_private_dir(parent)?;
        }
        Self::at(path)
    }

    /// Use `path` as the runtime directory. Tests use this so they do not touch
    /// the real `$XDG_RUNTIME_DIR/craft`. A missing directory is created for this user only. One that
    /// exists is refused on Unix unless it is this user's with mode `0700`, and used as it is on
    /// Windows, where the files written in it have an access list of their own. On macOS it also loses
    /// an access control list that allows an account something, and is refused when that fails.
    pub fn at(path: impl Into<PathBuf>) -> Result<Self, LinkError> {
        let path = path.into();
        ensure_private_dir(&path)?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn record_file(&self, app: &str, pid: u32) -> PathBuf {
        self.path.join(format!("{app}-{pid}.json"))
    }

    pub fn lock_file(&self, app: &str, pid: u32) -> PathBuf {
        self.path.join(format!("{app}-{pid}.lock"))
    }

    pub fn socket_file(&self, app: &str, pid: u32) -> PathBuf {
        self.path.join(format!("{app}-{pid}.sock"))
    }

    /// Unix socket endpoint. The path must fit the instance-record limit of 100 bytes.
    pub fn unix_endpoint(&self, app: &str, pid: u32) -> Result<super::Endpoint, LinkError> {
        let path = self.socket_file(app, pid);
        let text = path.to_str().ok_or_else(|| LinkError::Invalid("socket path is not utf-8".into()))?.to_string();
        if text.len() > 100 {
            return Err(LinkError::Invalid(format!("socket path is {} bytes, the record allows 100", text.len())));
        }
        Ok(super::Endpoint::Unix { path: text })
    }
}

/// Set `path` to `mode` (for example `0o600`) and refuse a different result.
/// Unix socket mode cannot be set through `ListenerOptions::set_mode` (it is
/// `pub(crate)` in interprocess 2.4.4). Call this after the socket file exists.
/// On macOS a mode for the owner alone also removes the access control list that `path` got from
/// its folder.
#[cfg(unix)]
pub fn enforce_mode(path: &Path, mode: u32) -> Result<(), LinkError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    let got = std::fs::symlink_metadata(path)?.mode() & 0o777;
    if got != mode {
        return Err(LinkError::Refused { path: path.display().to_string(), reason: format!("mode is {got:o}, want {mode:o}") });
    }
    #[cfg(target_os = "macos")]
    if mode & 0o077 == 0 {
        craft_owner_only::remove_access_list(path)?;
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn current_euid() -> Result<u32, LinkError> {
    #[cfg(target_os = "linux")]
    {
        // The first line has the program's name, whose bytes need not be UTF-8.
        let status = std::fs::read("/proc/self/status")?;
        for line in String::from_utf8_lossy(&status).lines() {
            let Some(rest) = line.strip_prefix("Uid:") else { continue };
            let mut fields = rest.split_whitespace();
            let _real = fields.next();
            let Some(eff) = fields.next() else {
                return Err(LinkError::Io("Uid line is short".into()));
            };
            return eff.parse().map_err(LinkError::io);
        }
        Err(LinkError::Io("no Uid line in /proc/self/status".into()))
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        probe_euid(&std::env::temp_dir())
    }
}

/// The effective uid, read from the owner of a file this process creates in `dir`. The std library
/// has no safe call for the euid and this crate forbids `unsafe`. The file has a random name and is
/// made with `create_new`, which fails on an existing path (a planted file or symlink) instead of
/// opening it, so the probe only ever touches a file it made. The file is removed before the
/// function returns.
#[cfg(any(all(unix, not(target_os = "linux")), all(test, unix)))]
fn probe_euid(dir: &Path) -> Result<u32, LinkError> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut rand = [0u8; 8];
    getrandom::getrandom(&mut rand).map_err(LinkError::io)?;
    let path = dir.join(format!(".craft-uid-{}-{}", std::process::id(), crate::auth::encode_hex(&rand)));
    // file/private-mode: allow(the file stays empty and is removed at once)
    let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    let uid = file.metadata().map(|meta| meta.uid());
    drop(file);
    let _ = std::fs::remove_file(&path);
    Ok(uid?)
}

fn runtime_path() -> Result<PathBuf, LinkError> {
    #[cfg(target_os = "linux")]
    {
        let xdg = std::env::var_os("XDG_RUNTIME_DIR");
        Ok(linux_runtime_path(xdg.as_deref(), current_euid()?))
    }
    #[cfg(target_os = "macos")]
    {
        let tmpdir = std::env::var_os("TMPDIR");
        Ok(macos_runtime_path(tmpdir.as_deref(), current_euid()?))
    }
    #[cfg(windows)]
    {
        let value = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty());
        let Some(value) = value else {
            return Err(LinkError::Refused { path: "%LOCALAPPDATA%".into(), reason: "LOCALAPPDATA is unset".into() });
        };
        let base = PathBuf::from(value);
        if !base.is_absolute() {
            return Err(LinkError::Refused { path: base.display().to_string(), reason: "LOCALAPPDATA is not absolute".into() });
        }
        Ok(base.join("Craft").join("run"))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Err(LinkError::Refused { path: String::new(), reason: "no runtime directory for this platform".into() })
    }
}

#[cfg(target_os = "linux")]
fn linux_runtime_path(xdg: Option<&std::ffi::OsStr>, euid: u32) -> PathBuf {
    if let Some(xdg) = xdg {
        let path = PathBuf::from(xdg);
        if !xdg.is_empty() && path.is_absolute() {
            return path.join("craft");
        }
    }
    PathBuf::from(format!("/tmp/craft-{euid}"))
}

/// `$TMPDIR/craft` when `TMPDIR` is absolute. Otherwise `/tmp/craft-<euid>`, because a shared
/// `/tmp/craft` belongs to the first user who creates it and refuses everyone else.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn macos_runtime_path(tmpdir: Option<&std::ffi::OsStr>, euid: u32) -> PathBuf {
    if let Some(tmpdir) = tmpdir {
        let path = PathBuf::from(tmpdir);
        if !tmpdir.is_empty() && path.is_absolute() {
            return path.join("craft");
        }
    }
    PathBuf::from(format!("/tmp/craft-{euid}"))
}

/// Create the directory `path` for this user only, or check the one that exists: on Unix it must be
/// this user's with mode `0700`. On macOS one that exists loses an access control list that allows an
/// account something, and is refused when that fails. The files in it keep theirs.
pub(crate) fn ensure_private_dir(path: &Path) -> Result<(), LinkError> {
    if is_symlink(path) {
        return Err(LinkError::Refused { path: path.display().to_string(), reason: "runtime directory is a symlink".into() });
    }
    let created = match create_dir(path) {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(err) => return Err(LinkError::io(err)),
    };
    if is_symlink(path) {
        return Err(LinkError::Refused { path: path.display().to_string(), reason: "runtime directory is a symlink".into() });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if created {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        }
        verify_unix_dir(path)?;
    }
    #[cfg(not(unix))]
    {
        let _ = created;
        let meta = std::fs::metadata(path)?;
        if !meta.is_dir() {
            return Err(LinkError::Refused { path: path.display().to_string(), reason: "not a directory".into() });
        }
    }
    Ok(())
}

/// Create the directory `path`, which must not exist, for this user only: mode `0700` on Unix and
/// no access control list on macOS, an access list of the user and SYSTEM only on Windows, which the
/// files created in it inherit.
pub(crate) fn create_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        craft_owner_only::create_private_dir_where_kept(path)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(windows)]
    {
        use craft_platform::owner_only;
        owner_only::create_private_dir(path, &owner_only::current_user_sid()?)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::create_dir(path)
    }
}

/// Create the file `path`, which must not exist, for this user only, whatever its directory gives
/// others, and open it for writing: mode `0600` on Unix and no access control list on macOS, an
/// access list of the user and SYSTEM only on Windows. A symlink at `path` is not followed.
pub(crate) fn create_file(path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(target_os = "macos")]
    {
        craft_owner_only::open_new_file_without_list(path)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
    }
    #[cfg(windows)]
    {
        craft_platform::owner_only::open_new_private_file(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::OpenOptions::new().write(true).create_new(true).open(path)
    }
}

/// Why another account can use the open `file`, or `None` when only this user and SYSTEM can and the
/// user owns it. The file handle needs `READ_CONTROL`.
#[cfg(windows)]
pub(crate) fn why_open_to_others(file: &std::fs::File) -> std::io::Result<Option<String>> {
    use craft_platform::owner_only;
    Ok(owner_only::foreign_access(&owner_only::sddl_of_file(file)?, &owner_only::current_user_sid()?))
}

/// Create the directory `path` and let the Users group read it and, by inheritance, all that is
/// created in it.
#[cfg(test)]
#[cfg(windows)]
pub(crate) fn create_shared_dir(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    share_with_users(path);
}

/// Let the Users group read an existing file or directory, with inheritance for a directory.
#[cfg(test)]
#[cfg(windows)]
pub(crate) fn share_with_users(path: &Path) {
    let grant = if path.is_dir() { "*S-1-5-32-545:(OI)(CI)R" } else { "*S-1-5-32-545:R" };
    let _spawning = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    let ok = std::process::Command::new("icacls").arg(path).arg("/grant").arg(grant).output().unwrap();
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
}

/// Why another account can use the file or directory at `path`, or `None` when it is this user's alone.
#[cfg(test)]
#[cfg(windows)]
pub(crate) fn open_to_others(path: &Path) -> Option<String> {
    use craft_platform::owner_only;
    owner_only::foreign_access(&owner_only::sddl_of(path).unwrap(), &owner_only::current_user_sid().unwrap())
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Refuse `path` unless it is a directory of this user with mode `0700`. On macOS that directory
/// loses an access control list that allows an account something, and is refused when that fails.
#[cfg(unix)]
fn verify_unix_dir(path: &Path) -> Result<(), LinkError> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return Err(LinkError::Refused { path: path.display().to_string(), reason: "not a directory".into() });
    }
    let uid = current_euid()?;
    if meta.uid() != uid {
        return Err(LinkError::Refused { path: path.display().to_string(), reason: format!("owner is {}, euid is {uid}", meta.uid()) });
    }
    let mode = meta.mode() & 0o777;
    if mode != 0o700 {
        return Err(LinkError::Refused { path: path.display().to_string(), reason: format!("mode is {mode:o}, want 700") });
    }
    #[cfg(target_os = "macos")]
    craft_owner_only::remove_access_list_that_allows(path, &meta).map_err(|err| LinkError::Refused {
        path: path.display().to_string(),
        reason: format!("its access control list can't be removed ({err}); remove it with chmod -N"),
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let mut bytes = [0u8; 4];
        getrandom::getrandom(&mut bytes).unwrap();
        let path = std::env::temp_dir().join(format!("cl-{label}-{}", crate::auth::encode_hex(&bytes)));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn creates_0700_and_refuses_a_loose_dir() {
        let path = scratch("dir");
        let dir = RuntimeDir::at(&path).unwrap();
        assert_eq!(dir.path(), path.as_path());
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            assert_eq!(std::fs::symlink_metadata(&path).unwrap().mode() & 0o777, 0o700);
            let loose = scratch("loose");
            std::fs::create_dir(&loose).unwrap();
            std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o755)).unwrap();
            let err = RuntimeDir::at(&loose).unwrap_err();
            assert!(matches!(err, LinkError::Refused { .. }), "{err}");
            let _ = std::fs::remove_dir_all(&loose);
        }
        let _ = std::fs::remove_dir_all(&path);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_existing_dir_loses_an_access_control_list_that_allows_something_or_is_refused() {
        use craft_owner_only::has_access_list;
        let path = scratch("listed");
        RuntimeDir::at(&path).unwrap();
        let run = |program: &str, args: &[&str]| {
            let _no_lock = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            assert!(std::process::Command::new(program).args(args).arg(&path).status().unwrap().success(), "{program} {args:?}");
        };
        run("/bin/chmod", &["+a", "everyone deny delete"]);
        RuntimeDir::at(&path).unwrap();
        assert!(has_access_list(&path).unwrap(), "a list that only refuses stays");

        run("/bin/chmod", &["+a", "everyone allow search,add_file,delete_child"]);
        run("/usr/bin/chflags", &["uchg"]);
        let refused = RuntimeDir::at(&path);
        run("/usr/bin/chflags", &["nouchg"]);
        let refused = refused.unwrap_err();
        assert!(matches!(&refused, LinkError::Refused { reason, .. } if reason.contains("access control list")), "{refused}");
        assert!(has_access_list(&path).unwrap());

        RuntimeDir::at(&path).unwrap();
        assert!(!has_access_list(&path).unwrap());
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let real = scratch("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = scratch("link");
        symlink(&real, &link).unwrap();
        assert!(RuntimeDir::at(&link).is_err());
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&real);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn xdg_fallback_is_pure() {
        assert_eq!(linux_runtime_path(Some(std::ffi::OsStr::new("/run/user/1000")), 5), PathBuf::from("/run/user/1000/craft"));
        assert_eq!(linux_runtime_path(Some(std::ffi::OsStr::new("")), 5), PathBuf::from("/tmp/craft-5"));
        assert_eq!(linux_runtime_path(Some(std::ffi::OsStr::new("relative")), 5), PathBuf::from("/tmp/craft-5"));
        assert_eq!(linux_runtime_path(None, 9), PathBuf::from("/tmp/craft-9"));
    }

    #[cfg(unix)]
    #[test]
    fn macos_fallback_is_per_user() {
        use std::ffi::OsStr;
        assert_eq!(macos_runtime_path(Some(OsStr::new("/var/folders/ab/T")), 5), PathBuf::from("/var/folders/ab/T/craft"));
        assert_eq!(macos_runtime_path(Some(OsStr::new("")), 5), PathBuf::from("/tmp/craft-5"));
        assert_eq!(macos_runtime_path(Some(OsStr::new("relative")), 5), PathBuf::from("/tmp/craft-5"));
        assert_eq!(macos_runtime_path(None, 9), PathBuf::from("/tmp/craft-9"));
        assert_ne!(macos_runtime_path(None, 5), macos_runtime_path(None, 6));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_uid_is_read_for_a_process_whose_name_is_no_text() {
        std::fs::write("/proc/self/comm", b"\xff").unwrap();
        let status = std::fs::read("/proc/self/status").unwrap();
        assert!(status.starts_with(b"Name:\t\xff\n"), "the test needs a name that is not UTF-8");
        let dir = scratch("uid-name");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(current_euid().unwrap(), probe_euid(&dir).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_uid_probe_leaves_a_planted_file_alone_and_cleans_up() {
        use std::os::unix::fs::symlink;
        let dir = scratch("probe");
        std::fs::create_dir_all(&dir).unwrap();
        // The names the probe used to pick: a planted file and a planted symlink must not be opened.
        let planted = dir.join(format!(".craft-uid-{}", std::process::id()));
        std::fs::write(&planted, b"keep me").unwrap();
        let victim = dir.join("victim");
        std::fs::write(&victim, b"keep me too").unwrap();
        let link = dir.join(format!(".craft-uid-{}-0000000000000000", std::process::id()));
        symlink(&victim, &link).unwrap();
        let uid = probe_euid(&dir).unwrap();
        assert_eq!(uid, current_euid().unwrap());
        assert_eq!(std::fs::read(&planted).unwrap(), b"keep me");
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep me too");
        let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names.len(), 3, "the probe file is gone: {names:?}");
        // Two probes do not collide.
        assert_eq!(probe_euid(&dir).unwrap(), uid);
        // A directory that cannot be written is an error, not a guess.
        assert!(probe_euid(&dir.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_fresh_windows_runtime_creates_its_namespace() {
        let base = scratch("fresh-runtime");
        std::fs::create_dir_all(&base).unwrap();
        let path = base.join("Craft").join("run");
        let dir = RuntimeDir::from_resolved_path(path.clone()).unwrap();
        assert_eq!(dir.path(), path);
        assert!(base.join("Craft").is_dir());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_new_runtime_directory_in_a_shared_folder_is_the_users_alone() {
        let base = scratch("shared-base");
        create_shared_dir(&base);
        let plain = base.join("plain");
        std::fs::create_dir(&plain).unwrap();
        assert!(open_to_others(&plain).is_some(), "the shared folder hands its access list down");
        let path = base.join("Craft").join("run");
        RuntimeDir::from_resolved_path(path.clone()).unwrap();
        for dir in [&base.join("Craft"), &path] {
            assert_eq!(open_to_others(dir), None, "{}", dir.display());
        }
        // A directory that is there already is used as it is.
        assert_eq!(RuntimeDir::at(&plain).unwrap().path(), plain);
        assert!(open_to_others(&plain).is_some());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn resolve_points_at_a_private_craft_dir() {
        let dir = RuntimeDir::resolve().unwrap();
        #[cfg(windows)]
        assert!(dir.path().ends_with(Path::new("Craft").join("run")), "{}", dir.path().display());
        #[cfg(unix)]
        assert!(dir.path().ends_with("craft") || dir.path().ends_with(format!("craft-{}", current_euid().unwrap())), "{}", dir.path().display());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(std::fs::symlink_metadata(dir.path()).unwrap().mode() & 0o777, 0o700);
        }
    }
}
