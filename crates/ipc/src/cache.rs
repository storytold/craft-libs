//! A private per-user cache directory for Craft Link.
//!
//! Prepared media and other link caches must not sit in a directory that another user can create
//! first. This module picks the directory, creates it `0700`, refuses a symlink, a wrong owner or a
//! loose mode, and writes files `0600` through a temp name and a rename. On Windows new directories
//! and files get an access list of the user and SYSTEM only, and an existing directory is used as it
//! is. It never falls back to `$TMPDIR` or `/tmp`: with no home and no override it returns an error.
//!
//! Order: `CRAFT_LINK_CACHE_DIR` (absolute), `$XDG_CACHE_HOME/artcraft/link`, then
//! `$HOME/.cache/artcraft/link`. A leaf name `sub` is added under the chosen directory.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::LinkError;

/// Environment variable that overrides the cache root.
pub const CACHE_DIR_ENV: &str = "CRAFT_LINK_CACHE_DIR";

/// [`cache_dir_with`] for the process environment.
pub fn private_cache_dir(sub: &str) -> Result<PathBuf, LinkError> {
    cache_dir_with(&cache_env(|key| std::env::var_os(key))?, sub)
}

/// The variables that [`cache_dir_with`] reads, up to the one that gives the root. One that is not
/// Unicode is refused.
fn cache_env(read: impl Fn(&str) -> Option<std::ffi::OsString>) -> Result<BTreeMap<String, String>, LinkError> {
    let mut env = BTreeMap::new();
    for key in [CACHE_DIR_ENV, "XDG_CACHE_HOME", "HOME"] {
        let Some(value) = read(key) else { continue };
        let text = value.into_string().map_err(|value| refused(Path::new(&value), &format!("{key} is not Unicode")))?;
        let gives_root = if key == CACHE_DIR_ENV { !text.is_empty() } else { Path::new(&text).is_absolute() };
        env.insert(key.to_string(), text);
        if gives_root {
            break;
        }
    }
    Ok(env)
}

/// Pick, create and check the cache directory `sub` for `env`.
pub fn cache_dir_with(env: &BTreeMap<String, String>, sub: &str) -> Result<PathBuf, LinkError> {
    if sub.is_empty() || sub.starts_with('.') || !sub.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) {
        return Err(refused(Path::new(sub), "cache name must be letters, digits, dot, dash or underscore"));
    }
    let (base, rest) = base_and_rest(env)?;
    let mut path = base.clone();
    create_base(&path)?;
    for part in rest.iter().map(String::as_str).chain([sub]) {
        path.push(part);
        crate::discovery::ensure_private_dir(&path)?;
    }
    Ok(path)
}

fn base_and_rest(env: &BTreeMap<String, String>) -> Result<(PathBuf, Vec<String>), LinkError> {
    let absolute = |key: &str| env.get(key).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(root) = absolute(CACHE_DIR_ENV) {
        if !root.is_absolute() {
            return Err(refused(&root, "CRAFT_LINK_CACHE_DIR is not absolute"));
        }
        let (Some(parent), Some(leaf)) = (root.parent(), root.file_name().and_then(|name| name.to_str())) else {
            return Err(refused(&root, "CRAFT_LINK_CACHE_DIR has no parent directory"));
        };
        return Ok((parent.to_path_buf(), vec![leaf.to_string()]));
    }
    if let Some(xdg) = absolute("XDG_CACHE_HOME").filter(|path| path.is_absolute()) {
        return Ok((xdg, vec!["artcraft".into(), "link".into()]));
    }
    if let Some(home) = absolute("HOME").filter(|path| path.is_absolute()) {
        return Ok((home.join(".cache"), vec!["artcraft".into(), "link".into()]));
    }
    Err(refused(Path::new(""), "no cache directory: set CRAFT_LINK_CACHE_DIR, XDG_CACHE_HOME or HOME (a shared temp directory is not used)"))
}

/// Create `path` and missing parents for this user only (`0700` on Unix, and without an access
/// control list on macOS). An existing directory is left as it is: it is the user's own `~/.cache` or
/// the parent of the override.
fn create_base(path: &Path) -> Result<(), LinkError> {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            // file/private-mode: allow(`discovery::create_dir` below makes the folders for the user only on Windows)
            builder.mode(0o700);
        }
        builder.create(path)?;
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let missing: Vec<&Path> = path.ancestors().take_while(|dir| !dir.is_dir()).collect();
        for dir in missing.into_iter().rev() {
            match crate::discovery::create_dir(dir) {
                // Another process can create it meanwhile.
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => {}
                made => made?,
            }
        }
    }
    Ok(())
}

/// Write `bytes` to `<dir>/<name>` with mode `0600`, on macOS also without an access control list and
/// on Windows with an access list of the user and SYSTEM only, whatever `dir` gives others. The file is made under a new temp name (which does not
/// follow a symlink or reuse a file) and renamed into place, so a reader never sees half a file and
/// a planted symlink at `name` is replaced, not followed.
pub fn write_private(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), LinkError> {
    let path = checked_file_path(dir, name)?;
    let mut rand = [0u8; 8];
    getrandom::getrandom(&mut rand).map_err(LinkError::io)?;
    let tmp = dir.join(format!(".{name}.{}.tmp", crate::auth::encode_hex(&rand)));
    let mut file = crate::discovery::create_file(&tmp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = written.and_then(|()| std::fs::rename(&tmp, &path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

/// Read `<dir>/<name>` after checking its file type, ownership, and permissions as described below.
/// An empty name, a name starting with `.`, or a name containing `/`, `\`, or NUL returns `Refused`.
/// A completed check that fails returns `Refused`. If the check cannot be
/// completed because the file is missing, the open fails, or the owner or, on Windows, the access
/// list cannot be read, the result is an I/O error.
///
/// On Unix the open refuses a symlink and does not wait on a FIFO. On Windows the open does not
/// follow a symlink. On both platforms the file type, permissions and bytes come from the same
/// handle. A Windows file whose inherited access list allows other accounts is `Refused` until
/// [`write_private`] writes it again with access for the user and SYSTEM only. On Unix the owner and
/// the mode bits are checked. On macOS the access control list of a file that passes these checks,
/// as an earlier version could leave one, is removed before the read, also when it can't be read. A
/// file whose list can't be removed is `Refused`. If the file is replaced during these checks, the
/// replacement is opened and checked, including an attempt to remove its access control list. The
/// file can be reopened up to 16 times. If it is replaced each time it is opened, the read returns
/// `Refused`.
pub fn read_private(dir: &Path, name: &str) -> Result<Vec<u8>, LinkError> {
    let path = checked_file_path(dir, name)?;
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut file = open_private(&path)?;
        #[cfg(target_os = "macos")]
        {
            file = without_access_list(&path, file, MAX_CACHE_REOPENS)?;
        }
        // `read_to_end` reserves the file's size, and a failed reservation is an error.
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    #[cfg(not(unix))]
    {
        use std::io::Read;
        let meta = std::fs::symlink_metadata(&path)?;
        if !meta.file_type().is_file() {
            return Err(refused(&path, "not a regular file (a symlink is not followed)"));
        }
        let mut file = crate::fsopen::open_read(&path, false)?;
        if !file.metadata()?.is_file() {
            return Err(refused(&path, "not a regular file"));
        }
        #[cfg(windows)]
        if let Some(why) = crate::discovery::why_open_to_others(&file)? {
            return Err(refused(&path, &why));
        }
        // `read_to_end` reserves the file's size, and a failed reservation is an error.
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

fn checked_file_path(dir: &Path, name: &str) -> Result<PathBuf, LinkError> {
    let path = dir.join(name);
    if name.is_empty() || name.contains(['/', '\\', '\0']) || name.starts_with('.') {
        return Err(refused(&path, "file name must be one plain component"));
    }
    Ok(path)
}

/// Opens the file `path` for reading. It must be a regular file of this user without access for group and others.
#[cfg(unix)]
fn open_private(path: &Path) -> Result<std::fs::File, LinkError> {
    use std::os::unix::fs::MetadataExt;
    let file = match crate::fsopen::open_read(path, false) {
        Ok(file) => file,
        // The errno for a symlink in the last component differs between Unix systems.
        Err(_) if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) => {
            return Err(refused(path, "not a regular file (a symlink is not followed)"));
        }
        Err(err) => return Err(err.into()),
    };
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(refused(path, "not a regular file"));
    }
    let euid = crate::discovery::current_euid()?;
    if meta.uid() != euid {
        return Err(refused(path, &format!("owner is {}, euid is {euid}", meta.uid())));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(refused(path, &format!("mode is {:o}, group and others must have no access", meta.mode() & 0o777)));
    }
    Ok(file)
}

/// Maximum number of times to reopen a cache file that was replaced during the checks.
#[cfg(target_os = "macos")]
const MAX_CACHE_REOPENS: usize = 16;

/// Removes the access control list of `file`, which [`open_private`] opened at `path`, and returns
/// the file. If the file is replaced, open and check the replacement up to `reopens` times. Try to
/// remove the access control list after every open, including the last one. Return `Refused` if the
/// file is replaced on that last attempt.
#[cfg(target_os = "macos")]
fn without_access_list(path: &Path, mut file: std::fs::File, mut reopens: usize) -> Result<std::fs::File, LinkError> {
    use std::os::unix::fs::MetadataExt;
    loop {
        let Err(err) = craft_owner_only::remove_access_list_opened_at(path, &file) else { return Ok(file) };
        let opened = file.metadata()?;
        match std::fs::symlink_metadata(path) {
            Ok(now) if (now.dev(), now.ino()) == (opened.dev(), opened.ino()) => {
                return Err(refused(path, &format!("its access control list can't be removed ({err}); remove it with chmod -N")));
            }
            Ok(_) if reopens == 0 => return Err(refused(path, "it was replaced each time it was opened")),
            Err(err) if reopens == 0 => return Err(err.into()),
            _ => {}
        }
        reopens -= 1;
        file = open_private(path)?;
    }
}

fn refused(path: &Path, reason: &str) -> LinkError {
    LinkError::Refused { path: path.display().to_string(), reason: reason.to_string() }
}

#[cfg(test)]
#[test]
#[allow(clippy::unwrap_used)]
fn bad_names_are_refused() {
    let home = craft_testkit::temp::TempDir::new("cache-names").unwrap();
    let env = [("HOME".to_string(), home.path().display().to_string())].into();
    for bad in ["", ".hidden", "a/b", "a\\b", "..", "../x", "x\0y"] {
        assert!(matches!(cache_dir_with(&env, bad), Err(LinkError::Refused { .. })), "{bad:?}");
        assert!(matches!(write_private(home.path(), bad, b"x"), Err(LinkError::Refused { .. })), "{bad:?}");
        assert!(matches!(read_private(home.path(), bad), Err(LinkError::Refused { .. })), "{bad:?}");
    }
    assert!(matches!(cache_dir_with(&env, "a b"), Err(LinkError::Refused { .. })));
}

#[cfg(test)]
#[cfg(windows)]
mod windows_tests {
    use super::*;
    use crate::discovery::{create_shared_dir, open_to_others, share_with_users};

    #[test]
    fn cache_directories_and_files_in_a_shared_folder_are_the_users_alone() {
        let mut rand = [0u8; 4];
        getrandom::getrandom(&mut rand).unwrap();
        let shared = std::env::temp_dir().join(format!("cl-cache-shared-{}", crate::auth::encode_hex(&rand)));
        create_shared_dir(&shared);
        let home = shared.join("home");
        let env: BTreeMap<_, _> = [("HOME".to_string(), home.display().to_string())].into();
        let dir = cache_dir_with(&env, "prepared").unwrap();
        assert_eq!(cache_dir_with(&env, "prepared").unwrap(), dir);
        for made in dir.ancestors().take_while(|made| *made != shared) {
            assert_eq!(open_to_others(made), None, "{}", made.display());
        }

        // A file that has the folder's access list is refused, and written again it is the user's alone.
        let file = shared.join("a.bin");
        std::fs::write(&file, b"one").unwrap();
        assert!(open_to_others(&file).is_some(), "the shared folder hands its access list down");
        let err = read_private(&shared, "a.bin").unwrap_err();
        assert!(matches!(err, LinkError::Refused { .. }), "{err:?}");
        write_private(&shared, "a.bin", b"two").unwrap();
        assert_eq!(open_to_others(&file), None);
        assert_eq!(read_private(&shared, "a.bin").unwrap(), b"two");
        share_with_users(&file);
        let err = read_private(&shared, "a.bin").unwrap_err();
        assert!(matches!(err, LinkError::Refused { .. }), "{err:?}");
        assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 2, "no temp file is left");
        std::fs::remove_dir_all(&shared).unwrap();
    }

    #[test]
    fn read_private_refuses_a_directory_and_a_symlink_to_a_private_file() {
        let tmp = craft_platform::temp::TempDir::new("cl-cache-file-type").unwrap();
        let dir = tmp.path();
        std::fs::create_dir(dir.join("folder")).unwrap();
        assert!(matches!(read_private(dir, "folder"), Err(LinkError::Refused { .. })));

        write_private(dir, "private.bin", b"private").unwrap();
        if let Err(e) = std::os::windows::fs::symlink_file(dir.join("private.bin"), dir.join("link.bin")) {
            eprintln!("skipped the link case: creating a symbolic link needs Developer Mode or administrator rights ({e})");
            return;
        }
        assert!(matches!(read_private(dir, "link.bin"), Err(LinkError::Refused { .. })));
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let mut bytes = [0u8; 4];
        getrandom::getrandom(&mut bytes).unwrap();
        let path = std::env::temp_dir().join(format!("cl-cache-{label}-{}", crate::auth::encode_hex(&bytes)));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    fn env(pairs: &[(&str, &Path)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(key, value)| ((*key).to_string(), value.display().to_string())).collect()
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path).unwrap().mode() & 0o777
    }

    #[test]
    fn a_folder_name_that_is_not_unicode_is_refused_only_when_it_is_read() {
        use std::os::unix::ffi::OsStringExt;
        let bytes = || Some(std::ffi::OsString::from_vec(b"/caf\xe9".to_vec()));
        assert!(matches!(cache_env(|key| (key == "XDG_CACHE_HOME").then(bytes).flatten()), Err(LinkError::Refused { .. })));
        assert!(cache_env(|key| (key == "PATH").then(bytes).flatten()).unwrap().is_empty());
        // The first folder that can be used ends the search. An empty or relative one does not.
        let first = |chosen: &'static str, value: &'static str| cache_env(move |key| if key == chosen { Some(value.into()) } else { bytes() });
        assert_eq!(first(CACHE_DIR_ENV, "/own").unwrap(), env(&[(CACHE_DIR_ENV, Path::new("/own"))]));
        assert!(first(CACHE_DIR_ENV, "").is_err());
        let xdg = |value: &'static str| {
            cache_env(move |key| match key {
                CACHE_DIR_ENV => None,
                "XDG_CACHE_HOME" => Some(value.into()),
                _ => bytes(),
            })
        };
        assert!(xdg("/xdg").is_ok());
        assert!(xdg("xdg").is_err());
    }

    #[test]
    fn home_and_xdg_give_a_0700_chain() {
        let home = scratch("home");
        std::fs::create_dir_all(&home).unwrap();
        let dir = cache_dir_with(&env(&[("HOME", &home)]), "prepared").unwrap();
        assert_eq!(dir, home.join(".cache/artcraft/link/prepared"));
        for part in [".cache/artcraft", ".cache/artcraft/link", ".cache/artcraft/link/prepared"] {
            assert_eq!(mode(&home.join(part)), 0o700, "{part}");
        }
        let xdg = scratch("xdg");
        let dir = cache_dir_with(&env(&[("HOME", &home), ("XDG_CACHE_HOME", &xdg)]), "prepared").unwrap();
        assert_eq!(dir, xdg.join("artcraft/link/prepared"));
        assert_eq!(mode(&dir), 0o700);
        // Same call twice is fine.
        assert_eq!(cache_dir_with(&env(&[("XDG_CACHE_HOME", &xdg)]), "prepared").unwrap(), dir);
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_dir_all(&xdg).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_new_cache_and_its_files_get_no_access_control_list() {
        use craft_owner_only::has_access_list;
        let home = scratch("acl");
        std::fs::create_dir_all(&home).unwrap();
        {
            let _no_lock = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            craft_testkit::temp::share_new_entries(&home).unwrap();
        }
        let dir = cache_dir_with(&env(&[("HOME", &home)]), "prepared").unwrap();
        for part in [".cache", ".cache/artcraft", ".cache/artcraft/link", ".cache/artcraft/link/prepared"] {
            assert!(!has_access_list(&home.join(part)).unwrap(), "{part}");
        }
        write_private(&home, "a.bin", b"cached").unwrap();
        assert!(!has_access_list(&home.join("a.bin")).unwrap());
        assert_eq!(read_private(&home, "a.bin").unwrap_or_default(), b"cached");
        assert!(dir.is_dir() && has_access_list(&home).unwrap());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_existing_cache_override_must_lose_its_allowing_access_control_list() {
        use craft_owner_only::has_access_list;
        let root = scratch("acl-override");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        {
            let _no_lock = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            craft_testkit::temp::share_new_entries(&root).unwrap();
        }
        assert!(has_access_list(&root).unwrap());
        let env = env(&[(CACHE_DIR_ENV, &root)]);
        let flag = |flag: &str| {
            let _no_lock = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&root).status()
        };
        let locked = flag("uchg");
        let refused = cache_dir_with(&env, "prepared");
        let unlocked = flag("nouchg");
        assert!(locked.unwrap().success());
        assert!(unlocked.unwrap().success());
        assert!(matches!(&refused, Err(LinkError::Refused { reason, .. }) if reason.contains("access control list")), "{refused:?}");
        assert!(has_access_list(&root).unwrap());
        assert_eq!(cache_dir_with(&env, "prepared").unwrap(), root.join("prepared"));
        assert!(!has_access_list(&root).unwrap());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A folder whose new files get an access control list, and the file `a.bin` in it with one and mode 0600.
    #[cfg(target_os = "macos")]
    fn cached_with_list(label: &str) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let home = scratch(label);
        std::fs::create_dir_all(&home).unwrap();
        {
            let _no_lock = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            craft_testkit::temp::share_new_entries(&home).unwrap();
        }
        let path = home.join("a.bin");
        std::fs::write(&path, b"cached").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(craft_owner_only::has_access_list(&path).unwrap());
        (home, path)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_existing_file_loses_its_access_control_list_when_it_is_read() {
        let (home, path) = cached_with_list("acl-read");
        assert_eq!(read_private(&home, "a.bin").unwrap(), b"cached");
        assert!(!craft_owner_only::has_access_list(&path).unwrap());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_parent_path_is_refused_and_the_file_keeps_its_access_control_list() {
        let (home, path) = cached_with_list("acl-parent-path");
        let cache = home.join("cache");
        std::fs::create_dir(&cache).unwrap();
        assert!(matches!(read_private(&cache, "../a.bin"), Err(LinkError::Refused { .. })));
        assert!(craft_owner_only::has_access_list(&path).unwrap());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_whose_access_control_list_cannot_be_removed_is_refused() {
        let (home, path) = cached_with_list("acl-locked");
        let flag = |flag: &str| {
            let _no_lock = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&path).status().unwrap().success()
        };
        assert!(flag("uchg"));
        let read = read_private(&home, "a.bin");
        assert!(flag("nouchg"));
        assert!(matches!(&read, Err(LinkError::Refused { reason, .. }) if reason.contains("access control list")), "{read:?}");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_replaced_during_the_read_is_opened_again() {
        use std::io::Read;
        let (home, path) = cached_with_list("acl-replaced");
        let old = open_private(&path).unwrap();
        write_private(&home, "a.bin", b"newer").unwrap();
        let replaced = without_access_list(&path, old.try_clone().unwrap(), 0);
        assert!(matches!(&replaced, Err(LinkError::Refused { reason, .. }) if reason == "it was replaced each time it was opened"), "{replaced:?}");
        let mut bytes = Vec::new();
        without_access_list(&path, old, 1).unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"newer");
        let old = open_private(&path).unwrap();
        std::fs::remove_file(&path).unwrap();

        std::fs::write(&path, b"open to others").unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o640)).unwrap();
        let open = without_access_list(&path, old, 1);
        assert!(matches!(&open, Err(LinkError::Refused { reason, .. }) if reason.contains("mode is 640")), "{open:?}");
        assert!(craft_owner_only::has_access_list(&path).unwrap());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_replacement_loses_its_inherited_access_control_list_when_reopened() {
        use std::io::Read;
        let (home, path) = cached_with_list("acl-replaced-with-list");
        let old = open_private(&path).unwrap();
        let replacement = home.join("replacement.bin");
        std::fs::write(&replacement, b"replacement").unwrap();
        std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        assert!(craft_owner_only::has_access_list(&path).unwrap());

        let mut bytes = Vec::new();
        without_access_list(&path, old, 1).unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"replacement");
        assert!(!craft_owner_only::has_access_list(&path).unwrap());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_removed_cache_path_returns_the_missing_file_error() {
        let (home, path) = cached_with_list("acl-removed");
        let old = open_private(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let missing = std::fs::symlink_metadata(&path).unwrap_err();
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        let expected = LinkError::Io(missing.to_string());

        for reopens in [0, 1] {
            let err = without_access_list(&path, old.try_clone().unwrap(), reopens).unwrap_err();
            assert_eq!(err, expected, "with {reopens} reopens");
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn no_home_means_an_error_not_tmp() {
        let err = cache_dir_with(&BTreeMap::new(), "prepared").unwrap_err();
        assert!(matches!(err, LinkError::Refused { .. }), "{err:?}");
        let relative: BTreeMap<_, _> =
            [("HOME".to_string(), "relative".to_string()), ("XDG_CACHE_HOME".to_string(), "also/relative".to_string())].into();
        assert!(cache_dir_with(&relative, "prepared").is_err());
        let rel_override: BTreeMap<_, _> = [(CACHE_DIR_ENV.to_string(), "cache".to_string())].into();
        assert!(cache_dir_with(&rel_override, "prepared").is_err());
    }

    #[test]
    fn the_override_is_used_and_checked() {
        let root = scratch("override");
        let chosen = root.join("mine");
        let dir = cache_dir_with(&env(&[(CACHE_DIR_ENV, &chosen), ("HOME", Path::new("/nonexistent"))]), "prepared").unwrap();
        assert_eq!(dir, chosen.join("prepared"));
        assert_eq!(mode(&chosen), 0o700);
        // A loose existing directory is refused, not tightened behind the user's back.
        std::fs::set_permissions(&chosen, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(cache_dir_with(&env(&[(CACHE_DIR_ENV, &chosen)]), "prepared").is_err());
        // A symlink is refused.
        let real = root.join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = root.join("link");
        symlink(&real, &link).unwrap();
        assert!(cache_dir_with(&env(&[(CACHE_DIR_ENV, &link)]), "prepared").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_fifo_or_a_missing_file_is_not_read_and_does_not_block() {
        // Forking `mkfifo` while another test holds a discovery lock would hand the child a copy of the lock fd.
        let _spawning = crate::SPAWN_GUARD.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        let home = scratch("fifo");
        std::fs::create_dir_all(&home).unwrap();
        let dir = cache_dir_with(&env(&[("HOME", &home)]), "prepared").unwrap();
        let made = std::process::Command::new("mkfifo").arg("-m").arg("600").arg(dir.join("pipe.bin")).status().map(|s| s.success()).unwrap_or(false);
        assert!(made, "mkfifo failed");
        let (tx, rx) = std::sync::mpsc::channel();
        let reading = dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send((read_private(&reading, "pipe.bin"), read_private(&reading, "absent.bin")));
        });
        let (fifo, absent) = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("a FIFO blocked the read");
        assert!(matches!(fifo, Err(LinkError::Refused { .. })), "{fifo:?}");
        assert!(matches!(absent, Err(LinkError::Io(_))), "{absent:?}");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn files_are_0600_and_symlinks_are_replaced_not_followed() {
        let home = scratch("files");
        std::fs::create_dir_all(&home).unwrap();
        let dir = cache_dir_with(&env(&[("HOME", &home)]), "prepared").unwrap();
        write_private(&dir, "a.bin", b"one").unwrap();
        assert_eq!(mode(&dir.join("a.bin")), 0o600);
        assert_eq!(read_private(&dir, "a.bin").unwrap(), b"one");
        // A symlink planted at the name is replaced. The target keeps its content.
        let victim = home.join("victim");
        std::fs::write(&victim, b"keep").unwrap();
        let planted = dir.join("b.bin");
        symlink(&victim, &planted).unwrap();
        assert!(matches!(read_private(&dir, "b.bin"), Err(LinkError::Refused { .. })), "a symlink is refused, not read");
        write_private(&dir, "b.bin", b"two").unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert_eq!(read_private(&dir, "b.bin").unwrap(), b"two");
        // A loose file is refused on read.
        std::fs::set_permissions(dir.join("a.bin"), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_private(&dir, "a.bin").is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
